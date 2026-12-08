using System.Diagnostics;
using System.Text.Json.Nodes;

using Hex.Core;
using Hex.Core.Projects;

using Horizon.UI.Scripting;

namespace Hex.Dawn;

internal sealed partial class HexDebugging
{
    private readonly Lock queuedHotReloadLock = new();
    private readonly List<(string FilePath, string? Text)> queuedHotReloadEdits = [];
    private readonly Dictionary<string, long> recentHotReloadSaveTicks = new(PlatformPaths.Comparer);
    private readonly SemaphoreSlim hotReloadDetachLock = new(1, 1);
    private DotnetHotReloadSession? debugHotReload;
    private Process? ownedDebugProcess;
    private int reattachingForHotReload;
    private volatile bool detachedByHotReload;
    private int hotReloadTargetPid;
    private DebugSession? detachingSessionForHotReload;

    internal event Action? Resumed;
    internal event Action<bool>? HotReloadDetachChanged;
    internal bool IsDetachedByHotReload => detachedByHotReload;
    internal bool OwnsHotReloadFile(string? path) => !string.IsNullOrWhiteSpace(path) && debugHotReload?.OwnsSourceFile(path) == true;

    internal bool IsHotReloadDetachedAndAlive
    {
        get
        {
            if (!detachedByHotReload)
                return false;
            if (IsOwnedDebugProcessAlive())
                return true;
            int pid = Volatile.Read(ref hotReloadTargetPid);
            if (pid <= 0)
                return false;
            try
            {
                using Process proc = Process.GetProcessById(pid);
                return !proc.HasExited;
            }
            catch
            {
                return false;
            }
        }
    }

    internal void ResetHotReloadDetachState()
    {
        Volatile.Write(ref hotReloadTargetPid, 0);
        if (!detachedByHotReload)
            return;
        detachedByHotReload = false;
        HotReloadDetachChanged?.Invoke(false);
    }

    internal bool IsOwnedDebugProcessAlive()
    {
        Process? proc = Volatile.Read(ref ownedDebugProcess);
        if (proc is null)
            return false;
        try { return !proc.HasExited; }
        catch { return false; }
    }

    private static bool IsCoreClrPostApplyAttachBlocked(string? error) =>
        error is not null && error.Contains("0x80131c69", StringComparison.OrdinalIgnoreCase);

    /// <summary>Kills (when <paramref name="terminate"/> is true) and disposes any direct child target process owned by Hex.</summary>
    internal void CleanupOwnedDebugProcess(bool terminate)
    {
        Process? proc = Interlocked.Exchange(ref ownedDebugProcess, null);
        if (proc is null)
            return;

        if (terminate)
        {
            try
            {
                if (!proc.HasExited)
                    proc.Kill(entireProcessTree: true);
            }
            catch
            {
            }
        }
        try { proc.Dispose(); } catch { }
    }

    /// <summary>
    /// Temporarily detaches an active CoreCLR <see cref="DebugSession"/> without terminating the target process,
    /// invokes <paramref name="applyDelta"/> (allowing <c>MetadataUpdater.ApplyUpdate</c> without <c>ICorDebug</c>),
    /// and immediately re-attaches a fresh <see cref="DebugSession"/> restoring all breakpoints and settings.
    /// </summary>
    internal async Task<JsonObject> RunWithTemporaryDetachAsync(Func<Task<JsonObject>> applyDelta)
    {
        await hotReloadDetachLock.WaitAsync().ConfigureAwait(false);
        try
        {
            DebugSession? current = debugging;
            int pid = current?.ProcessId ?? 0;
            string kind = debuggingKind;
            if (current is null || current.State == DebugState.Ended || kind != DebugSession.CORECLR || pid <= 0)
                return await applyDelta().ConfigureAwait(false);

            string? adapter = Netcoredbg();
            if (adapter is null)
                return await applyDelta().ConfigureAwait(false);

            var snapshotReady = new TaskCompletionSource<(Dictionary<string, IReadOnlyCollection<DebugBreakpoint>> Breakpoints, bool JustMyCode, Dictionary<string, bool> ExceptionPrefs, string[] FunctionBreakpoints)>(TaskCreationOptions.RunContinuationsAsynchronously);
            debugWork.Enqueue(() =>
            {
                try
                {
                    var bp = BreakpointsNow();
                    bool jmc = context.Settings.Values.DebugJustMyCode;
                    var ep = new Dictionary<string, bool>(context.Settings.Values.ExceptionBreakpoints, StringComparer.Ordinal);
                    string[] fb = Volatile.Read(ref activeFunctionBreakpoints);
                    snapshotReady.TrySetResult((bp, jmc, ep, fb));
                }
                catch (Exception ex)
                {
                    snapshotReady.TrySetException(ex);
                }
            });
            context.Wake();

            var snapshot = await snapshotReady.Task.ConfigureAwait(false);

            detachingSessionForHotReload = current;
            Interlocked.Exchange(ref reattachingForHotReload, 1);

            DebugSession? reattached = null;
            bool attachedOk = false;
            try
            {
                bool detached = await current.DetachWithoutTerminatingAsync().ConfigureAwait(false);
                JsonObject result = await applyDelta().ConfigureAwait(false);

                bool processAlive = false;
                try
                {
                    using Process targetProc = Process.GetProcessById(pid);
                    processAlive = !targetProc.HasExited;
                }
                catch
                {
                    processAlive = false;
                }

                string? reattachError = null;
                if (detached && processAlive)
                {
                    int[] delaysMs = [25, 100, 250];
                    for (int attempt = 0; attempt < delaysMs.Length && !attachedOk; attempt++)
                    {
                        await Task.Delay(delaysMs[attempt]).ConfigureAwait(false);
                        reattached?.Dispose();
                        reattached = DebugSession.Start(adapter, ["--interpreter=vscode"], terminateDebuggeeOnStop: false);
                        if (reattached is null)
                        {
                            reattachError = "netcoredbg failed to start";
                            continue;
                        }

                        reattached.JustMyCode = snapshot.JustMyCode;
                        reattached.BreakOnException = filter => snapshot.ExceptionPrefs.GetValueOrDefault(kind + "/" + filter.Id, filter.Default);
                        reattached.InitialFunctionBreakpoints = snapshot.FunctionBreakpoints;
                        var evaluatorLocal = new HexDebugEvaluator(reattached.EvaluateSaying, context.Strings.Said, reattached.Variables);
                        reattached.Evaluates = (expression, frame) => evaluatorLocal.Evaluate(expression, frame.Id, ScopeOf(frame.File));

                        attachedOk = await reattached.Attach(pid, snapshot.Breakpoints, DebugSession.CORECLR).ConfigureAwait(false);
                        if (attachedOk)
                        {
                            var installed = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
                            debugWork.Enqueue(() =>
                            {
                                try
                                {
                                    debugging = reattached;
                                    evaluator = evaluatorLocal;
                                    stoppedOn = null;
                                    stoppedFrames = [];
                                    detachingSessionForHotReload = null;
                                    Interlocked.Exchange(ref reattachingForHotReload, 0);
                                    RefreshAllFileBreakpointMarks();
                                }
                                finally
                                {
                                    installed.TrySetResult();
                                }
                            });
                            context.Wake();
                            await installed.Task.ConfigureAwait(false);
                            current.Dispose();
                            return result;
                        }
                        reattachError = reattached.Failed ?? "attach returned false";
                        // CoreCLR CORDBG_E_ATTACH_NOT_SUPPORTED_AFTER_APPLY_UPDATE (0x80131c69) is permanent for this process;
                        // don't waste retries and keep the hot-reloaded process + hot-reload pipe alive.
                        if (IsCoreClrPostApplyAttachBlocked(reattachError))
                            break;
                    }
                }
                else
                {
                    reattachError = $"detached={detached}, processAlive={processAlive}";
                }

                reattached?.Dispose();
                var cleared = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
                debugWork.Enqueue(() =>
                {
                    try
                    {
                        if (ReferenceEquals(debugging, current))
                            debugging = null;
                        detachingSessionForHotReload = null;
                        Interlocked.Exchange(ref reattachingForHotReload, 0);
                    }
                    finally
                    {
                        cleared.TrySetResult();
                    }
                });
                context.Wake();
                await cleared.Task.ConfigureAwait(false);
                current.Dispose();

                if (!attachedOk)
                {
                    string reason = reattachError ?? "hot reload re-attach failed";
                    bool keepAliveForHotReload = processAlive && IsCoreClrPostApplyAttachBlocked(reason);
                    if (keepAliveForHotReload)
                    {
                        Volatile.Write(ref hotReloadTargetPid, pid);
                        detachedByHotReload = true;
                        debugWork.Enqueue(() =>
                        {
                            AgentExitCode = null;
                            NoteAgentOutput("[HotReload] Debugger detached after in-process MetadataUpdater.ApplyUpdate (CoreCLR 0x80131c69); process and further hot reloads remain active.\n");
                            context.Notices.Say("Hot Reload active · Debugger detached (Restart in Debug for breakpoints)");
                            HotReloadDetachChanged?.Invoke(true);
                        });
                        context.Wake();
                    }
                    else
                    {
                        debugWork.Enqueue(() =>
                        {
                            NoteAgentOutput($"[HotReload] re-attach failed: {reason}\n");
                            context.Notices.Note($"[HotReload] re-attach failed: {reason}", error: true);
                            context.Notices.Say(context.Strings.Said("debugging.attach_failed", ("why", reason)), error: true);
                            EndDebugging();
                        });
                        context.Wake();
                    }
                }

                return result;
            }
            catch
            {
                reattached?.Dispose();
                debugWork.Enqueue(() =>
                {
                    detachingSessionForHotReload = null;
                    Interlocked.Exchange(ref reattachingForHotReload, 0);
                });
                context.Wake();
                throw;
            }
        }
        finally
        {
            hotReloadDetachLock.Release();
        }
    }

    internal void AttachDebugHotReload(
        DotnetHotReloadSession? session,
        string project,
        string assembly,
        string configuration,
        string? framework,
        CancellationToken cancel)
    {
        DisposeDebugHotReload();
        if (session is null || cancel.IsCancellationRequested)
            return;

        debugHotReload = session;
        session.PrepareBaselineFromCsproj(project);

        // Pass CancellationToken.None instead of StartDebugging's short-lived launch CTS (disposed in finally)
        // so project loading runs for the full session lifetime governed by session's internal CTS.
        _ = session.LoadProjectFromCsprojAsync(project, assembly, configuration, framework, CancellationToken.None);
    }

    internal void DisposeDebugHotReload()
    {
        ClearQueuedHotReloadEdits();
        DotnetHotReloadSession? ending = Interlocked.Exchange(ref debugHotReload, null);
        ending?.Dispose();
    }

    private bool CanTriggerHotReload() =>
        (Debugging && debugHotReload is not null) || CanExternalHotReload?.Invoke() == true;

    private void TriggerHotReloadCommand()
    {
        if (Debugging && debugHotReload is { } hr)
        {
            HexDocument current = context.Documents.Current;
            string? path = null;
            string? text = null;
            if (current.Path is { Length: > 0 } currentPath && hr.OwnsSourceFile(currentPath))
            {
                path = currentPath;
                text = current.Modified ? current.Editor.Document.Text : null;
            }
            else if (TryResolveOwnedCSharpCandidate(hr, out string? foundPath, out string? foundText))
            {
                path = foundPath;
                text = foundText;
            }

            if (path is null)
            {
                context.Notices.Say(context.Strings.Said("debugging.hot_reload_noop"));
                return;
            }

            if (DebugStopped)
            {
                QueueHotReloadEdit(path, text);
                return;
            }
            _ = ApplyDebugHotReloadAsync(hr, path, text);
            return;
        }

        if (CanExternalHotReload?.Invoke() == true)
            TriggerExternalHotReload?.Invoke();
    }

    private bool TryResolveOwnedCSharpCandidate(DotnetHotReloadSession hr, out string? path, out string? unsavedText)
    {
        HexDocument? best = null;
        DateTime bestStamp = DateTime.MinValue;
        foreach (HexDocument doc in context.Documents.All)
        {
            if (doc.Path is not { Length: > 0 } p || !hr.OwnsSourceFile(p))
                continue;
            if (doc.Modified)
            {
                path = p;
                unsavedText = doc.Editor.Document.Text;
                return true;
            }
            DateTime stamp = DateTime.MinValue;
            try { stamp = File.GetLastWriteTimeUtc(p); } catch { }
            if (best is null || stamp > bestStamp)
            {
                best = doc;
                bestStamp = stamp;
            }
        }
        if (best?.Path is { Length: > 0 } chosen)
        {
            path = chosen;
            unsavedText = null;
            return true;
        }
        IReadOnlyList<string> dirs = hr.ProjectDirectories;
        if (dirs.Count > 0)
        {
            string? newest = null;
            DateTime newestStamp = DateTime.MinValue;
            try
            {
                for (int i = 0; i < dirs.Count; i++)
                {
                    string dir = dirs[i];
                    if (string.IsNullOrEmpty(dir) || !Directory.Exists(dir))
                        continue;

                    foreach (string candidate in Directory.EnumerateFiles(dir, "*.cs", SearchOption.AllDirectories))
                    {
                        if (!hr.OwnsSourceFile(candidate))
                            continue;
                        DateTime stamp = File.GetLastWriteTimeUtc(candidate);
                        if (newest is null || stamp > newestStamp)
                        {
                            newest = candidate;
                            newestStamp = stamp;
                        }
                    }
                }
            }
            catch
            {
            }
            if (newest is not null)
            {
                path = newest;
                unsavedText = null;
                return true;
            }
        }
        path = null;
        unsavedText = null;
        return false;
    }

    private void OnDocumentSavedHotReload(HexDocument doc)
    {
        if (!Debugging || debugHotReload is not { } hr)
            return;

        if (doc.Path is { Length: > 0 } path && hr.OwnsSourceFile(path))
        {
            string full = Path.GetFullPath(path);
            lock (queuedHotReloadLock)
                recentHotReloadSaveTicks[full] = Stopwatch.GetTimestamp();
            if (DebugStopped)
            {
                QueueHotReloadEdit(full, null);
                return;
            }
            _ = ApplyDebugHotReloadAsync(hr, full, null);
        }
    }

    private void OnWorkspaceFilesChangedHotReload(IReadOnlyList<(string Path, LanguageServerFileChange Change)> changes)
    {
        if (changes.Count == 0 || !Debugging || debugHotReload is not { } hr)
            return;

        long now = Stopwatch.GetTimestamp();
        long dedupWindow = (long)(400.0 * Stopwatch.Frequency / 1000.0);
        bool queuedAny = false;
        for (int i = 0; i < changes.Count; i++)
        {
            var (rawPath, change) = changes[i];
            if (change == LanguageServerFileChange.Deleted || !hr.OwnsSourceFile(rawPath))
                continue;

            string full = Path.GetFullPath(rawPath);
            bool queueForResume;
            lock (queuedHotReloadLock)
            {
                if (recentHotReloadSaveTicks.TryGetValue(full, out long savedAt) && (now - savedAt) < dedupWindow)
                    continue;
                recentHotReloadSaveTicks[full] = now;
                queueForResume = DebugStopped;
                if (queueForResume)
                {
                    AddOrUpdateQueuedHotReloadEditLocked(full, null);
                    queuedAny = true;
                }
            }

            if (!queueForResume)
                _ = ApplyDebugHotReloadAsync(hr, full, null);
        }

        if (queuedAny)
        {
            debugWork.Enqueue(() => context.Notices.Say(context.Strings.Said("debugging.hot_reload_queued")));
            context.Wake();
        }
    }

    internal bool HasQueuedHotReloadEdits()
    {
        lock (queuedHotReloadLock)
            return queuedHotReloadEdits.Count > 0;
    }

    private void AddOrUpdateQueuedHotReloadEditLocked(string fullPath, string? newText)
    {
        for (int i = 0; i < queuedHotReloadEdits.Count; i++)
        {
            if (PlatformPaths.Same(queuedHotReloadEdits[i].FilePath, fullPath))
            {
                queuedHotReloadEdits[i] = (fullPath, newText);
                return;
            }
        }
        queuedHotReloadEdits.Add((fullPath, newText));
    }

    private void QueueHotReloadEdit(string filePath, string? newText)
    {
        string full = Path.GetFullPath(filePath);
        lock (queuedHotReloadLock)
            AddOrUpdateQueuedHotReloadEditLocked(full, newText);

        context.Notices.Say(context.Strings.Said("debugging.hot_reload_queued"));
    }

    private void FlushQueuedHotReloadOnResume()
    {
        if (debugHotReload is not { } hr)
        {
            ClearQueuedHotReloadEdits();
            return;
        }

        List<(string FilePath, string? Text)> batch;
        lock (queuedHotReloadLock)
        {
            if (queuedHotReloadEdits.Count == 0)
                return;
            batch = [.. queuedHotReloadEdits];
            queuedHotReloadEdits.Clear();
        }

        _ = ApplyQueuedDebugHotReloadAsync(hr, batch);
    }

    private async Task ApplyQueuedDebugHotReloadAsync(
        DotnetHotReloadSession hr,
        List<(string FilePath, string? Text)> batch)
    {
        for (int i = 0; i < batch.Count; i++)
        {
            var (path, text) = batch[i];
            await ApplyDebugHotReloadAsync(hr, path, text).ConfigureAwait(false);
        }
    }

    private void ClearQueuedHotReloadEdits()
    {
        lock (queuedHotReloadLock)
            queuedHotReloadEdits.Clear();
    }

    private async Task ApplyDebugHotReloadAsync(DotnetHotReloadSession hr, string filePath, string? newText)
    {
        try
        {
            DotnetHotReloadOutcome outcome = await hr.ApplyFileEditAsync(filePath, newText).ConfigureAwait(false);
            debugWork.Enqueue(() => ReportDebugHotReloadOutcome(outcome));
        }
        catch (OperationCanceledException)
        {
        }
        catch (Exception ex)
        {
            debugWork.Enqueue(() => context.Notices.Say(
                context.Strings.Said("debugging.hot_reload_unavailable", ("why", ex.Message)), error: true));
        }
    }

    private void ReportDebugHotReloadOutcome(DotnetHotReloadOutcome outcome)
    {
        switch (outcome.Kind)
        {
            case DotnetHotReloadOutcomeKind.Applied:
                if (outcome.UpdatedTypes.Count > 0 || outcome.ApplyMs > 0.0)
                    context.Notices.Say(context.Strings.Said("debugging.hot_reload_applied", ("ms", $"{outcome.TotalMs:F0}")));
                else
                    context.Notices.Say(context.Strings.Said("debugging.hot_reload_noop"));
                break;

            case DotnetHotReloadOutcomeKind.CompileError:
                for (int i = 0; i < outcome.Diagnostics.Count; i++)
                {
                    DotnetHotReloadDiagnostic d = outcome.Diagnostics[i];
                    context.Notices.Note($"{d.File}({d.Line},{d.Column}): error {d.Id}: {d.Message}", error: true);
                }
                context.Panels.RefreshProblems();
                context.Notices.Say(context.Strings.Said("debugging.hot_reload_compile_error", ("why", outcome.Reason ?? "syntax error")), error: true);
                break;

            case DotnetHotReloadOutcomeKind.RudeEdit:
                string reason = outcome.Reason ?? "structural edit";
                context.Notices.Notify(
                    context.Strings.Said("debugging.hot_reload_rude_edit", ("why", reason)),
                    error: true,
                    (context.Strings.Said("debugging.hot_reload_restart"), RestartDebugging));
                break;

            case DotnetHotReloadOutcomeKind.Unavailable:
                context.Notices.Say(context.Strings.Said("debugging.hot_reload_unavailable", ("why", outcome.Reason ?? "unavailable")), error: true);
                break;
        }
    }
}
