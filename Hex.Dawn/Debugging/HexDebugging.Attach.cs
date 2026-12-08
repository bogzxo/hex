using System.Globalization;
using Horizon.UI.Scripting;

namespace Hex.Dawn;

internal sealed partial class HexDebugging
{
    private int attachChoice;
    private bool attachingProcess;

    internal void DetachOnClose()
    {
        attachChoice++;
        CancelDebugBuild();
        if (debugging is { TerminatesDebuggeeOnStop: false } external)
        {
            // Scene updates have stopped. Acknowledge detach before process cleanup closes the adapter.
            external.Dispose();
            debugging = null;
        }
        CleanupOwnedDebugProcess(terminate: true);
    }

    private void AttachToProcess()
    {
        if (Debugging) return;
        int choice = ++attachChoice;
        int generation = debugBuildGeneration;
        object workspace = context.Workspace.WatchExpressions;
        bool Current() => choice == attachChoice && generation == debugBuildGeneration && !Debugging && ReferenceEquals(workspace, context.Workspace.WatchExpressions);
        IReadOnlyList<string> roots = context.Workspace.Roots;
        _ = Task.Run(() =>
        {
            IReadOnlyList<HexDebugProcess> processes;
            try { processes = HexDebugProcess.List(roots); }
            catch (Exception) { processes = []; }
            debugWork.Enqueue(() =>
            {
                if (!Current()) return;
                var choices = new List<(string, Action)>
                {
                    (context.Strings.Said("debugging.attach_pid"), () =>
                    {
                        if (!Current()) return;
                        context.Windows.Prompt(context.Strings.Said("debugging.attach"), context.Strings.Said("debugging.attach_pid_text"), "",
                            context.Strings.Said("debugging.attach_action"), string.Empty, text =>
                            {
                                if (!Current()) return;
                                if (int.TryParse(text.Trim(), NumberStyles.None, CultureInfo.InvariantCulture, out int id) && HexDebugProcess.Find(id, roots) is {} process)
                                    AttachProcess(process);
                                else context.Notices.Say(context.Strings.Said("debugging.attach_gone"), error: true);
                            });
                    }),
                    (context.Strings.Said("debugging.attach_refresh"), () => { if (Current()) AttachToProcess(); })
                };
                choices.AddRange(processes.Select(process => (process.Label, (Action)(() => { if (Current()) AttachProcess(process); }))));
                context.Windows.Choose(context.Strings.Said("debugging.attach"), context.Strings.Said("debugging.attach_text"), choices);
            });
        });
    }

    /// <summary>
    /// Thread-safe entry point that marshals <see cref="AttachToProcessId"/> onto the debugger UI work queue
    /// and wakes the UI loop so background callers (such as Horizon preview launches) can attach safely.
    /// </summary>
    internal void RequestAttachToProcessId(int processId, string label, bool terminateOnStop = false, Action<bool>? onDone = null)
    {
        debugWork.Enqueue(() => AttachToProcessId(processId, label, terminateOnStop, onDone));
        context.Wake();
    }

    /// <summary>
    /// Programmatically attaches the .NET debugger (<c>netcoredbg</c>) to an already-running process ID, such as an
    /// embedded Horizon game preview, with <paramref name="terminateOnStop"/> controlling detach vs kill behavior.
    /// </summary>
    internal void AttachToProcessId(int processId, string label, bool terminateOnStop = false, Action<bool>? onDone = null)
    {
        if (Debugging)
        {
            context.Notices.Say(context.Strings.Said("debugging.already_running"));
            onDone?.Invoke(false);
            return;
        }
        if (HexDebugProcess.Find(processId, context.Workspace.Roots) is not { } process)
        {
            context.Notices.Say(context.Strings.Said("debugging.attach_gone"), error: true);
            onDone?.Invoke(false);
            return;
        }
        string displayLabel = string.IsNullOrWhiteSpace(label) ? process.Label : label;
        AttachProcessCore(process, displayLabel, terminateOnStop, onDone, () => AttachToProcessId(processId, label, terminateOnStop, onDone));
    }

    private void AttachProcess(HexDebugProcess process) =>
        AttachProcessCore(process, process.Label, terminateOnStop: false, onDone: null, () => AttachProcess(process));

    private void AttachProcessCore(HexDebugProcess process, string displayLabel, bool terminateOnStop, Action<bool>? onDone, Action retryAfterInstall)
    {
        if (Debugging)
        {
            onDone?.Invoke(false);
            return;
        }
        if (!process.IsCurrent())
        {
            context.Notices.Say(context.Strings.Said("debugging.attach_gone"), error: true);
            onDone?.Invoke(false);
            return;
        }
        if (Netcoredbg() is not {} adapter)
        {
            if (!InstallingFirst(retryAfterInstall))
            {
                context.Notices.Say(NoDebugger, error: true);
                onDone?.Invoke(false);
            }
            return;
        }
        attachChoice++;
        CancelDebugBuild();
        ResetHotReloadDetachState();
        var attempt = new CancellationTokenSource();
        debugBuild = attempt;
        attachingProcess = true;
        building = true;
        restart = null;
        debuggedProject = displayLabel;
        conditionFailures.Clear();
        var breakpointsNow = BreakpointsNow();
        context.Notices.Say(context.Strings.Said("debugging.attaching", ("process", displayLabel)));
        context.Panels.RefreshSide(HexSide.Debug);
        int notified = 0;
        Action<bool>? notifyOnce = onDone is null ? null : ok =>
        {
            if (Interlocked.Exchange(ref notified, 1) == 0)
                onDone(ok);
        };
        _ = Task.Run(async () =>
        {
            DebugSession? session = null;
            try
            {
                attempt.Token.ThrowIfCancellationRequested();
                if (!process.IsCurrent()) throw new InvalidOperationException(context.Strings.Said("debugging.attach_gone"));
                session = DebugSession.Start(adapter, ["--interpreter=vscode"], terminateDebuggeeOnStop: terminateOnStop);
                await StartUnder(session, displayLabel, DebugSession.CORECLR,
                    started => started.Attach(process.Id, breakpointsNow, expectedStartTime: process.Started), attempt.Token, notifyOnce).WaitAsync(attempt.Token);
            }
            catch (OperationCanceledException) when (attempt.IsCancellationRequested)
            {
                if (notifyOnce is not null)
                    debugWork.Enqueue(() => notifyOnce(false));
            }
            catch (Exception error)
            {
                PostBuild(attempt.Token, () =>
                {
                    building = false;
                    attachingProcess = false;
                    if (IsCoreClrPostApplyAttachBlocked(error.Message))
                        context.Notices.Say("Cannot attach debugger after C# hot reload (CoreCLR 0x80131c69) — restart in Debug mode to re-enable breakpoints", error: true);
                    else
                        context.Notices.Say(context.Strings.Said("debugging.attach_failed", ("why", error.Message)), error: true);
                    notifyOnce?.Invoke(false);
                });
            }
            finally
            {
                // Cancellation must close even an adapter whose attach response never arrives and whose queued
                // publication was suppressed. Wait for safe disconnect before closing its transport.
                if (attempt.IsCancellationRequested && session is not null)
                {
                    await session.StopAsync().ConfigureAwait(false);
                    session.Dispose();
                }
                debugWork.Enqueue(() =>
                {
                    if (ReferenceEquals(debugBuild, attempt)) debugBuild = null;
                    attempt.Dispose();
                });
            }
        });
    }
}
