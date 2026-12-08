using System.Diagnostics;
using System.Text.RegularExpressions;

using Hex.Core;
using Hex.Core.Projects;

using Horizon.UI.Components;
using Horizon.UI.Scripting;

namespace Hex.Dawn;

internal sealed partial class HexDebugging
{
    /* Starting and stopping */

    /// <summary>F5, on from where it stopped, or the project built and started under the debugger.</summary>
    internal void DebugOrContinue()
    {
        if (DebugStopped)
        {
            GoOn();
            return;
        }

        if (Debugging)
        {
            context.Notices.Say(context.Strings.Said("debugging.already_running"));
            return;
        }

        // A run task picked beside the Run button that's a dotnet run of a project is that project debugged, the way F5 has it
        if (Tasks?.ChosenRun() is { Task: { } task } && DotnetRunLine.Of(task.Command, task.WorkingFolder()) is { } run)
        {
            DebugRun(run, task.WorkingFolder(), go => Tasks.RunFirstThen(task, go));
            return;
        }

        if (IsPython(context.Documents.Current.Path))
        {
            StartDebuggingPython(context.Documents.Current.Path!);
            return;
        }

        if (IsNativeSource(context.Documents.Current.Path))
        {
            StartDebuggingNative(context.Documents.Current.Path!);
            return;
        }

        // D is built with -g and run under lldb-dap
        if (IsD(context.Documents.Current.Path))
        {
            StartDebuggingD(context.Documents.Current.Path!);
            return;
        }

        if (ProjectsToDebug() is not { Count: > 0 } projects)
        {
            context.Notices.Say(context.Strings.Said("debugging.no_project"), error: true);
            return;
        }

        if (projects.Count == 1)
        {
            StartDebugging(projects[0]);
            return;
        }

        context.Windows.Choose(context.Strings.Said("debugging.which_project"), context.Strings.Said("debugging.which_project_text"),
            [.. projects.Select(project => (context.Workspace.Relative(project), (Action)(() => StartDebugging(project))))]);
    }

    /// <summary>
    /// A project picked to run beside the Run button built and started under the debugger, or said to be going already.
    /// F5 with a project picked debugs it whatever file is on screen.
    /// </summary>
    internal void DebugProject(string project)
    {
        if (Debugging)
            context.Notices.Say(context.Strings.Said("debugging.already_running"));
        else
            StartDebugging(project);
    }

    /// <summary>
    /// A run task's dotnet run debugged, its project with the arguments, the configuration and the launch profile it
    /// says, in the folder the task runs in, once <paramref name="first"/> has done what the task depends on. Said to be
    /// going already while something is.
    /// </summary>
    internal void DebugRun(DotnetRunLine run, string folder, Action<Action> first)
    {
        if (Debugging)
            context.Notices.Say(context.Strings.Said("debugging.already_running"));
        else
            first(() => StartDebugging(run.Project, run, folder));
    }

    /// <summary>
    /// The projects F5 could mean. The project picked beside the Run button when it's a .csproj, the one over the file on
    /// screen first and alone when there is one, the first .csproj going up from its folder, otherwise every one in the
    /// workspace.
    /// </summary>
    private List<string> ProjectsToDebug()
    {
        if (context.Workspace.RunTarget is { Kind: HexRunTarget.PROJECT, Path: var picked } && picked.EndsWith(".csproj", StringComparison.OrdinalIgnoreCase) && File.Exists(picked))
            return [picked];

        if (context.Documents.Current.Path is { } path)
        {
            for (string? folder = Path.GetDirectoryName(Path.GetFullPath(path)); folder is not null; folder = Path.GetDirectoryName(folder))
            {
                string[] here = Directory.GetFiles(folder, "*.csproj");
                if (here.Length > 0)
                    return [here[0]];
                if (context.Workspace.Roots.Any(root => string.Equals(Path.GetFullPath(root).TrimEnd('\\', '/'), folder.TrimEnd('\\', '/'), PlatformPaths.Comparison)))
                    break;
            }
        }

        var found = new List<string>();
        foreach (string root in context.Workspace.Roots)
            FindProjects(root, found, 0);
        return found;
    }

    private static void FindProjects(string folder, List<string> found, int depth)
    {
        if (depth > 5 || found.Count > 40)
            return;

        try
        {
            found.AddRange(Directory.GetFiles(folder, "*.csproj"));
            foreach (string inside in Directory.GetDirectories(folder))
            {
                string name = Path.GetFileName(inside);
                if (name is "bin" or "obj" or "node_modules" || name.StartsWith('.'))
                    continue;
                FindProjects(inside, found, depth + 1);
            }
        }
        catch (Exception)
        {
            // a folder that can't be read has no projects as far as this goes
        }
    }

    /// <summary>
    /// Builds a project, then runs what it made under the debugger with the breakpoints there are, off the editor's
    /// thread. A run task's dotnet run says the arguments, the configuration, the profile and the folder, null for the
    /// project's own (the launch profile picked, the configuration beside the Run button).
    /// </summary>
    internal void StartDebugging(string project, DotnetRunLine? run = null, string? runFolder = null, IReadOnlyDictionary<string, string>? extraEnvironment = null)
    {
        if (Netcoredbg() is not { } debugger)
        {
            if (!InstallingFirst(() => StartDebugging(project, run, runFolder, extraEnvironment)))
                context.Notices.Say(NoDebugger, error: true);
            return;
        }

        SaveAllCode();
        CancelDebugBuild();
        ResetHotReloadDetachState();
        var attempt = new CancellationTokenSource();
        debugBuild = attempt;
        building = true;
        conditionFailures.Clear();
        debuggedProject = project;
        restart = () => StartDebugging(project, run, runFolder, extraEnvironment);
        context.Notices.Note(context.Strings.Said("debugging.building_to_debug", ("project", Path.GetFileName(project))));
        context.Panels.ShowOutput();
        context.Panels.RefreshSide(HexSide.Debug);
        context.Notices.Say(context.Strings.Said("debugging.building", ("project", Path.GetFileName(project))));

        var breakpointsNow = BreakpointsNow();
        string? profile = run?.Profile ?? context.Workspace.LaunchProfileOf(project);
        string configuration = run?.Configuration ?? context.Workspace.Configuration;
        _ = Task.Run(async () =>
        {
            try
            {
                string? framework = run?.Framework;
                DotnetEvaluation? preEvaluated = null;
                if (framework is null)
                {
                    var choice = await DebugFramework(project, configuration, run?.RuntimeOptions, attempt.Token);
                    framework = choice.Selected;
                    preEvaluated = choice.PreEvaluated;
                    if (framework is null && choice.Offered.Count > 1)
                    {
                        ChooseDebugFramework(project, configuration, run, runFolder, extraEnvironment, choice.Offered, attempt.Token);
                        return;
                    }
                }
                else if (string.Equals(configuration, "Debug", StringComparison.OrdinalIgnoreCase) && run?.RuntimeOptions?.Any != true
                    && DotnetProjects.Shared.Known(project) is { OutputFolder.Length: > 0 } known
                    && string.Equals(known.Properties.GetValueOrDefault("TargetFramework"), framework, StringComparison.OrdinalIgnoreCase))
                {
                    preEvaluated = known;
                }
                await BuildAndLaunch(project, debugger, breakpointsNow, profile, configuration, run, runFolder, framework, preEvaluated, extraEnvironment, attempt.Token);
            }
            catch (OperationCanceledException) when (attempt.IsCancellationRequested) { }
            catch (Exception e)
            {
                PostBuild(attempt.Token, () =>
                {
                    building = false;
                    context.Notices.Say(context.Strings.Said("debugging.launch_failed", ("why", e.Message)), error: true);
                });
            }
            finally
            {
                debugWork.Enqueue(() =>
                {
                    if (ReferenceEquals(debugBuild, attempt))
                        debugBuild = null;
                    attempt.Dispose();
                });
            }
        });
    }

    private async Task BuildAndLaunch(string project, string debugger, Dictionary<string, IReadOnlyCollection<DebugBreakpoint>> breakpointsNow, string? picked,
        string configuration, DotnetRunLine? run, string? runFolder, string? framework, DotnetEvaluation? preEvaluated, IReadOnlyDictionary<string, string>? extraEnvironment, CancellationToken cancel)
    {
        string folder = Path.GetDirectoryName(project)!;

        // Hex debugging Hex builds into the folder it runs from, its locked files are moved aside first (HexSelfBuild)
        List<string> moved = [];
        try
        {
            DotnetEvaluation? target = preEvaluated is { OutputFolder.Length: > 0 } ? preEvaluated : null;
            if (target is null)
            {
                var (_, output) = await DotnetCli.Run(folder, DotnetDebugTarget.PropertyArguments(project, configuration, framework, "OutDir,TargetPath", run?.RuntimeOptions), TimeSpan.FromMinutes(2), cancel);
                target = DotnetEvaluation.Parse(project, output);
            }
            if (target.OutputFolder.Length > 0 && HexSelfBuild.IsRunningFolder(target.OutputFolder))
                moved = HexSelfBuild.MoveAside(HexSelfBuild.RunningFolder);
        }
        catch (Exception e) when (e is IOException or InvalidDataException or InvalidOperationException)
        {
            // Not knowing where it builds to, it builds and says what went wrong if it was over Hex
        }

        int built;
        string buildSaid;
        try
        {
            cancel.ThrowIfCancellationRequested();
            (built, buildSaid) = await DotnetCli.Run(folder,
                DotnetDebugTarget.BuildWithPropertiesArguments(project, configuration, framework, "TargetPath,OutDir,RuntimeIdentifier,RunCommand,RunArguments", run?.RuntimeOptions), TimeSpan.FromMinutes(30), cancel);
        }
        finally
        {
            HexSelfBuild.PutBack(moved);
        }
        cancel.ThrowIfCancellationRequested();
        string cleanBuildSaid = DotnetDebugTarget.SplitBuildProperties(project, buildSaid, out DotnetEvaluation? evaluated);
        if (!ReportBuild(cleanBuildSaid, folder, built, Path.GetFileName(project), project, cancel))
            return;

        if (evaluated is null || !evaluated.Properties.ContainsKey("TargetPath"))
        {
            var (_, targetPath) = await DotnetCli.Run(folder, DotnetDebugTarget.PropertyArguments(project, configuration, framework, "TargetPath,RuntimeIdentifier,RunCommand,RunArguments", run?.RuntimeOptions), TimeSpan.FromMinutes(2), cancel);
            evaluated = DotnetEvaluation.Parse(project, targetPath);
        }
        string assembly = evaluated.TargetPath;
        if (!File.Exists(assembly))
        {
            PostBuild(cancel, () =>
            {
                building = false;
                context.Notices.Say(context.Strings.Said("debugging.no_program", ("project", Path.GetFileName(project)), ("program", assembly)), error: true);
            });
            return;
        }

        // With what the launch profile picked says, the one Ctrl+F5 runs it with, and --window for a Hex so it doesn't hand
        // itself to this one
        // A task's dotnet run hands the program what's after its --, runs it in the task's folder, and has no profile with
        // --no-launch-profile, the way dotnet run itself would
        DotnetLaunchProfile? profile = run is { NoProfile: true } ? null : DotnetLaunch.For(project, picked);
        var launchTarget = DotnetDebugTarget.LaunchTarget(evaluated, run?.RuntimeOptions);
        string program = launchTarget.Program == "dotnet" ? LanguageServerProgram.Locate("dotnet") ?? launchTarget.Program : launchTarget.Program;
        List<string> applicationArguments = run?.Arguments is { } given ? [.. given] : DotnetLaunch.ArgumentsFor(assembly, profile, HexSelfBuild.RunningExe);
        List<string> arguments = [.. launchTarget.PrefixArguments, .. applicationArguments];
        string runIn = runFolder ?? profile?.WorkingFolder(project) ?? folder;
        IReadOnlyDictionary<string, string>? environment = run is not null ? run.RuntimeEnvironment(profile) : profile?.RuntimeEnvironment();
        if (extraEnvironment is { Count: > 0 })
        {
            var merged = environment is not null
                ? new Dictionary<string, string>(environment, OperatingSystem.IsWindows() ? StringComparer.OrdinalIgnoreCase : StringComparer.Ordinal)
                : new Dictionary<string, string>(OperatingSystem.IsWindows() ? StringComparer.OrdinalIgnoreCase : StringComparer.Ordinal);
            foreach (var (key, value) in extraEnvironment)
                merged[key] = value;
            environment = merged;
        }
        DotnetHotReloadSession? hotReload = null;
        if (string.Equals(configuration, "Debug", StringComparison.OrdinalIgnoreCase)
            && environment?.ContainsKey(DotnetHotReloadPaths.PIPE_ENVIRONMENT_VARIABLE) != true)
        {
            hotReload = DotnetHotReloadSession.TryCreateDefault();
            if (hotReload is not null)
            {
                hotReload.AroundApplyDeltaAsync = RunWithTemporaryDetachAsync;
                hotReload.StartPipeServer();
                environment = hotReload.BuildEnvironment(environment);
            }
        }
        cancel.ThrowIfCancellationRequested();
        AttachDebugHotReload(hotReload, project, assembly, configuration, framework, cancel);
        if (hotReload is not null)
        {
            // DotnetDebugTarget.LaunchTarget may hand netcoredbg a managed .dll directly (netcoredbg hosts it via dotnet),
            // whereas direct Process.Start on a .dll would invoke the legacy .NET Framework loader on Windows.
            string spawnProgram = program;
            List<string> spawnArguments = arguments;
            if (program.EndsWith(".dll", StringComparison.OrdinalIgnoreCase))
            {
                spawnProgram = LanguageServerProgram.Locate("dotnet") ?? "dotnet";
                spawnArguments = [program, .. arguments];
            }

            var psi = new ProcessStartInfo(spawnProgram)
            {
                WorkingDirectory = runIn,
                UseShellExecute = false,
                RedirectStandardOutput = true,
                RedirectStandardError = true,
                CreateNoWindow = true
            };
            foreach (string arg in spawnArguments)
                psi.ArgumentList.Add(arg);
            if (environment is not null)
            {
                foreach (var (key, value) in environment)
                    psi.Environment[key] = value;
            }
            psi.Environment[DotnetHotReloadPaths.WAIT_FOR_DEBUGGER_ENV] = "1";

            Process child = Process.Start(psi)
                ?? throw new InvalidOperationException($"Could not launch '{program}'.");
            ChildProcesses.Adopt(child);

            CleanupOwnedDebugProcess(terminate: true);
            ownedDebugProcess = child;
            child.EnableRaisingEvents = true;
            child.Exited += (_, _) =>
            {
                debugWork.Enqueue(() =>
                {
                    if (!ReferenceEquals(ownedDebugProcess, child))
                        return;
                    ownedDebugProcess = null;
                    try { child.Dispose(); } catch { }
                    if (Volatile.Read(ref reattachingForHotReload) == 0 && debugging is null)
                        EndDebugging();
                });
                context.Wake();
            };

            _ = PumpOwnedProcessStreamAsync(child, child.StandardOutput);
            _ = PumpOwnedProcessStreamAsync(child, child.StandardError);

            using CancellationTokenRegistration cancelOwned = cancel.Register(() => CleanupOwnedDebugProcess(terminate: true));
            DebugSession? session = DebugSession.Start(debugger, ["--interpreter=vscode"], terminateDebuggeeOnStop: false);
            await StartUnder(
                session,
                Path.GetFileName(assembly),
                DebugSession.CORECLR,
                async started =>
                {
                    bool attached = await started.Attach(child.Id, breakpointsNow, DebugSession.CORECLR).ConfigureAwait(false);
                    if (attached)
                        _ = hotReload.SendContinueStartupAsync(CancellationToken.None);
                    return attached;
                },
                cancel,
                ok =>
                {
                    if (!ok)
                    {
                        CleanupOwnedDebugProcess(terminate: true);
                        DisposeDebugHotReload();
                    }
                });
            return;
        }
        await StartUnder(DebugSession.Start(debugger, ["--interpreter=vscode"]), Path.GetFileName(assembly), DebugSession.CORECLR,
            started => started.Launch(program, arguments, runIn, breakpointsNow, DebugSession.CORECLR, environment: environment), cancel);
    }

    private Task PumpOwnedProcessStreamAsync(Process child, StreamReader reader) => Task.Run(async () =>
    {
        try
        {
            while (await reader.ReadLineAsync().ConfigureAwait(false) is { } line)
            {
                debugWork.Enqueue(() =>
                {
                    if (!ReferenceEquals(ownedDebugProcess, child))
                        return;
                    string clean = line.TrimEnd('\r');
                    context.Notices.Note(clean);
                    NoteAgentOutput(clean);
                });
                context.Wake();
            }
        }
        catch
        {
        }
    });

    /// <summary>
    /// What a build for debugging said, its lines in the output and what it says is wrong in the Problems panel and under
    /// the code the way a build task's is (they were lines in the output nobody looked at), and a build that failed said
    /// so. Whether it built.
    /// </summary>
    private bool ReportBuild(string said, string folder, int built, string name, string? builtFile = null, CancellationToken cancel = default)
    {
        foreach (string line in said.Split('\n', StringSplitOptions.RemoveEmptyEntries))
            PostBuild(cancel, () => context.Notices.Note(line.TrimEnd('\r')));

        var problems = HexBuildProblems.Read(said, built, builtFile);
        bool listed = problems.Any(problem => !problem.Warning);
        PostBuild(cancel, () => HexBuildProblems.Show(context, problems, folder, built != 0));

        if (built == 0)
            return true;

        PostBuild(cancel, () =>
        {
            building = false;
            context.Panels.RefreshSide(HexSide.Debug);
            context.Notices.Say(context.Strings.Said(listed ? "debugging.did_not_build_problems" : "debugging.did_not_build", ("project", name)), error: true);
        });
        return false;
    }

    // Build failures without a source location: linker symbols and compiler driver
    // options/toolchain setup. Keep the tool prefix so ordinary output is not an error.
    [GeneratedRegex(@"^(?:Error: .+|.*\berror LNK\d+: .+|(?:clang(?:\+\+|-cl)?|gcc|g\+\+|cc|c\+\+|ld(?:\.lld|\.gold)?|lld(?:-link)?|collect2)(?:-\d+(?:\.\d+)*)?(?:\.exe)?: (?:fatal )?error: .+)$")]
    private static partial Regex LinkError { get; }

    /// <summary>The first few lines of what a build said that are a linker's errors, each once.</summary>
    internal static IEnumerable<string> LinkErrorsIn(string said) =>
        said.Split('\n').Select(line => line.Trim()).Where(line => LinkError.IsMatch(line)).Distinct().Take(5);

    /// <summary>A program launched under a debugger that was started (null for one that wasn't), with the breakpoints there are.</summary>
    private Task LaunchUnder(DebugSession? session, string program, string folder, Dictionary<string, IReadOnlyCollection<DebugBreakpoint>> breakpointsNow, string kind, string? output = null, IReadOnlyList<string>? arguments = null) =>
        StartUnder(session, Path.GetFileName(program), kind, started => started.Launch(program, arguments ?? [], folder, breakpointsNow, kind, output));

    /// <summary>
    /// A debug session that was started (null for one that wasn't) made the one there is, and set going by a launch or
    /// an attach, what it's debugging said once it goes.
    /// </summary>
    private async Task StartUnder(DebugSession? session, string what, string kind, Func<DebugSession, Task<bool>> start, CancellationToken cancel = default, Action<bool>? onDone = null)
    {
        if (session is null)
        {
            debugWork.Enqueue(DisposeDebugHotReload);
            PostBuild(cancel, () =>
            {
                building = false;
                context.Notices.Say(context.Strings.Said("debugging.debugger_did_not_start"), error: true);
                onDone?.Invoke(false);
            });
            return;
        }

        if (cancel.IsCancellationRequested)
        {
            session.Dispose();
            return;
        }
        using var stop = cancel.Register(session.Stop);
        var exceptionPreferences = new Dictionary<string, bool>(context.Settings.Values.ExceptionBreakpoints, StringComparer.Ordinal);
        session.JustMyCode = context.Settings.Values.DebugJustMyCode;
        session.BreakOnException = filter => exceptionPreferences.GetValueOrDefault(kind + "/" + filter.Id, filter.Default);
        session.InitialFunctionBreakpoints = Volatile.Read(ref activeFunctionBreakpoints);

        // A condition and a tracepoint's expressions go the same way as a watch's, the names of the file they're in known.
        // Set before the launch, the breakpoints it's given are sent without their conditions then, Hex checks them
        HexDebugEvaluator? through = kind == DebugSession.CORECLR ? new HexDebugEvaluator(session.EvaluateSaying, context.Strings.Said, session.Variables) : null;
        if (through is not null)
            session.Evaluates = (expression, frame) => through.Evaluate(expression, frame.Id, ScopeOf(frame.File));

        PostBuild(cancel, () =>
        {
            (debugging, endedByException, debuggingKind, stoppingByHand) = (session, false, kind, false);
            evaluator = through;
        });
        bool launched = !cancel.IsCancellationRequested && await start(session);
        if (cancel.IsCancellationRequested)
        {
            session.Dispose();
            return;
        }
        PostBuild(cancel, () =>
        {
            building = false;
            attachingProcess = false;
            if (launched)
            {
                RefreshAllFileBreakpointMarks();
                context.Notices.Say(context.Strings.Said("debugging.debugging", ("program", what)));
                context.Panels.RefreshSide(HexSide.Debug);
            }
            else
            {
                string failed = $"{session.Failed}";
                if (!session.TerminatesDebuggeeOnStop && IsCoreClrPostApplyAttachBlocked(failed))
                    context.Notices.Say("Cannot attach debugger after C# hot reload (CoreCLR 0x80131c69) — restart in Debug mode to re-enable breakpoints", error: true);
                else
                    context.Notices.Say(context.Strings.Said(session.TerminatesDebuggeeOnStop ? "debugging.launch_failed" : "debugging.attach_failed", ("why", failed)), error: true);
            }
            onDone?.Invoke(launched);
        });
    }

    // Every file of code with changes saved, the build reads them off the disk
    private void SaveAllCode() => context.Documents.SaveAll(open => open.IsText && open.Path is not null && (open.Modified || open.CodeEdited));

    /// <summary>Ctrl+Shift+F5, stopped and started again.</summary>
    internal void RestartDebugging()
    {
        if (restart is not { } again)
            return;

        // A test run being debugged is ended with its host, or the new one would run beside it
        CancelTestRun(finish: false);
        EndDebugging();
        again();
    }
}
