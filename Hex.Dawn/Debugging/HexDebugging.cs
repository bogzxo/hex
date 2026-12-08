using System.Collections.Concurrent;
using System.Diagnostics;
using System.Numerics;
using System.Text.RegularExpressions;

using Hex.Core.Projects;

using Horizon.Core.Threading;
using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Scripting;

namespace Hex.Dawn;

// Debugging C#, VS Code's way and VS Code's keys. F9 (or a click in the gutter) puts a breakpoint on a line of a .cs file,
// F5 builds the project the file is in (the workspace's when there's one) and runs it under netcoredbg (Samsung's, MIT,
// a debugger that talks the Debug Adapter Protocol, the engine's DebugSession), and where it stops the file comes up with
// the line lit and the Debug side has the stack and the variables. F5 goes on, F10 steps over, F11 in, Shift+F11 out,
// Shift+F5 stops it, Ctrl+Shift+F5 starts it again. What it writes goes in the output. netcoredbg is looked for where the
// settings say (debugger_path), next to the exe (netcoredbg/netcoredbg.exe), in the settings folder and on the PATH, and
// where it's nowhere the first F5 installs it into the settings folder and goes on. Microsoft's own debugger comes with
// VS Code's C# extension and is only allowed in Microsoft's editors, so not that.
internal sealed partial class HexDebugging
{
    private readonly DawnContext context;

    /// <summary>
    /// The Run menu's debugging, on VS Code's keys, which go while typing (F5 itself is RunOrPlay's, and F11 is Zen
    /// Mode's while nothing has stopped), the breakpoints of every .cs file opened and the Debug side.
    /// </summary>
    public HexDebugging(DawnContext with)
    {
        context = with;
        variables = new HexDebugVariables(key => context.Strings.Said(key),
            e => context.Strings.Said("debugging.could_not_ask", ("why", e.Message)), () => context.Panels.Dim,
            debugWork.Enqueue, () => context.Panels.RefreshSide(HexSide.Debug), () =>
            {
                context.Panels.RefreshRows();
                tipTree?.Refresh();
            });
        SweepProgramOutputs();
        context.Documents.Opened += PrepareBreakpoints;

        // A closed file's text let go of, this kept every .cs ever opened and all of its editor alive
        context.Documents.Closed += closed => following.Remove(closed.Editor.Document);
        context.Panels.AddSide(HexSide.Debug, context.Strings.Said("debugging.debug"), DebugSide);
        UICommands commands = context.Commands;
        MenuItem startDebug = commands.Add("Run/debug", context.Strings.Said("debugging.start_debugging"), DebugOrContinue, "F5", "debug-alt");
        startDebug.IsVisible = () => !context.Documents.Current.InDesigner && !DebugStopped && SupportsDebugging(context.Documents.Current.Path);
        startDebug.Tone = UITone.Success;

        MenuItem contDebug = commands.Add("Run/debug", context.Strings.Said("debugging.continue"), DebugOrContinue, "F5", "debug-continue");
        contDebug.IsVisible = () => DebugStopped;
        contDebug.Tone = UITone.Success;

        MenuItem pauseDebug = commands.Add("Run/debug", context.Strings.Said("debug_bar.pause"), ContinueOrPause, icon: "debug-pause");
        pauseDebug.IsVisible = () => debugging is { State: DebugState.Running };
        pauseDebug.Tone = UITone.Warning;
        var hexLocals = commands.Add("Run/inspect/views", context.Strings.Said("debugging.hexadecimal_locals"), ToggleHexadecimalLocals, icon: "symbol-numeric");
        hexLocals.IsVisible = () => DebugStopped && debugging?.Can("supportsValueFormattingOptions") == true;
        hexLocals.IsChecked = () => hexadecimalLocals;
        commands.Add("Run/inspect/views", context.Strings.Said("debugging.show_current_frame"), ShowCurrentFrame, icon: "debug-stackframe-focused")
            .IsVisible = CanShowCurrentFrame;
        commands.Add("Run/inspect/views", context.Strings.Said("debugging.disassembly"), ShowDisassembly, icon: "code")
            .IsVisible = CanShowDisassembly;
        commands.Add("Run/inspect/views", context.Strings.Said("debugging.memory"), ShowMemory, icon: "file-binary").IsVisible = CanShowMemory;
        commands.Add("Run/inspect/views", context.Strings.Said("debugging.modules"), ShowModules, icon: "library").IsVisible = CanShowModules;
        commands.Add("Run/inspect/views", context.Strings.Said("debugging.modules_refresh"), RefreshModules, icon: "refresh").IsVisible = () => modulesShown && CanShowModules() && debugging?.CanRequestModules == true;
        commands.Add("Run/inspect/views", context.Strings.Said("debugging.modules_filter"), FilterModules, icon: "filter").IsVisible = () => modulesShown && CanShowModules();
        commands.Add("Run/inspect/views", context.Strings.Said("debugging.memory_refresh"), RefreshMemory, icon: "refresh").IsVisible = CanPageMemory;
        commands.Add("Run/inspect/views", context.Strings.Said("debugging.memory_previous"), () => PageMemory(-1), icon: "arrow-left").IsVisible = CanPageMemory;
        commands.Add("Run/inspect/views", context.Strings.Said("debugging.memory_next"), () => PageMemory(1), icon: "arrow-right").IsVisible = CanPageMemory;
        commands.Add("Run/inspect/views", context.Strings.Said("debugging.copy_call_stack"), CopyCallStack, icon: "copy")
            .IsVisible = () => DebugStopped && stoppedFrames.Count > 0;
        MenuItem runToCursor = commands.Add("Run/step", context.Strings.Said("debugging.run_to_cursor"), RunToCursor, "Ctrl+F10", "debug-continue", UIKeyUse.BoundWhileTyping);
        runToCursor.Tone = UITone.Info;
        Stepping(runToCursor, () => !IsDebuggerSourcePath(context.Documents.Current.Path));
        var setNext = commands.Add("Run/step", context.Strings.Said("debugging.set_next_statement"), SetNextStatement, "Ctrl+Shift+F10", "debug-stackframe-focused", UIKeyUse.BoundWhileTyping);
        setNext.IsVisible = () => debugging?.CanGoto == true;
        setNext.IsEnabled = CanSetNextStatement;
        MenuItem stepOver = commands.Add("Run/step", context.Strings.Said("debugging.step_over"), StepOver, "F10", "debug-step-over", UIKeyUse.BoundWhileTyping);
        stepOver.Tone = UITone.Info;
        Stepping(stepOver);
        MenuItem stepIn = commands.Add("Run/step", context.Strings.Said("debugging.step_into"), StepIn, "F11", "debug-step-into");
        stepIn.Tone = UITone.Info;
        Stepping(stepIn);
        MenuItem stepOut = commands.Add("Run/step", context.Strings.Said("debugging.step_out"), StepOut, "Shift+F11", "debug-step-out", UIKeyUse.BoundWhileTyping);
        stepOut.Tone = UITone.Info;
        Stepping(stepOut);
        var stopDebugging = commands.Add("Run/debug", context.Strings.Said("debugging.stop_debugging"), StopDebugging, "Shift+F5", "debug-stop", UIKeyUse.BoundWhileTyping);
        stopDebugging.IsEnabled = () => Debugging || Tasks?.RunGoing == true;
        stopDebugging.IsVisible = () => debugging?.TerminatesDebuggeeOnStop != false || ownedDebugProcess is not null;
        stopDebugging.Tone = UITone.Danger;
        MenuItem detachDebug = commands.Add("Run/debug", context.Strings.Said("debugging.detach"), StopDebugging, "Shift+F5", "debug-disconnect", UIKeyUse.BoundWhileTyping);
        detachDebug.IsVisible = () => debugging?.TerminatesDebuggeeOnStop == false && ownedDebugProcess is null;
        detachDebug.Tone = UITone.Warning;
        var restartDebugging = commands.Add("Run/debug", context.Strings.Said("debugging.restart_debugging"), RestartDebugging, "Ctrl+Shift+F5", "debug-restart", UIKeyUse.BoundWhileTyping);
        restartDebugging.IsVisible = () => Debugging;
        restartDebugging.IsEnabled = () => restart is not null;
        restartDebugging.Tone = UITone.Success;
        commands.Add("Run/debug", context.Strings.Said("debugging.attach"), AttachToProcess, icon: "plug").IsVisible = () => !Debugging;
        var justMyCode = commands.Add("Run/debug", context.Strings.Said("debugging.just_my_code"), () =>
        {
            if (Debugging) return;
            context.Settings.Values.DebugJustMyCode = !context.Settings.Values.DebugJustMyCode;
            context.Settings.Save();
            context.Panels.RefreshSide(HexSide.Debug);
        }, icon: "code");
        justMyCode.IsChecked = () => context.Settings.Values.DebugJustMyCode;
        justMyCode.IsVisible = () => !Debugging;
        commands.Add("Run/debug", context.Strings.Said("debugging.select_framework"), SelectDebugFramework, icon: "debug-alt")
            .IsVisible = () => !Debugging && Tasks?.ChosenRun()?.Task is null && (IsCSharp(context.Documents.Current.Path)
                || Tasks?.ChosenRun()?.Project?.EndsWith(".csproj", StringComparison.OrdinalIgnoreCase) == true);
        MenuItem debugHotReload = commands.Add("Run/debug", context.Strings.Said("menus.debug_hot_reload"), TriggerHotReloadCommand, "Alt+F10", "flame", UIKeyUse.BoundWhileTyping);
        debugHotReload.IsVisible = () => CanTriggerHotReload();
        debugHotReload.Tone = UITone.Warning;
        context.Documents.Saved += OnDocumentSavedHotReload;
        context.Workspace.FilesChanged += OnWorkspaceFilesChangedHotReload;
        commands.Add("Run/inspect", context.Strings.Said("debugging.toggle_breakpoint"), ToggleBreakpointHere, "F9", "debug-breakpoint", UIKeyUse.BoundWhileTyping).IsVisible = () => CanUseBreakpointCommands() && (!IsDisassemblyPath(context.Documents.Current.Path) || CanToggleInstructionHere());
        commands.Add("Run/inspect/breakpoints", context.Strings.Said("debugging.add_function_breakpoint"), AddFunctionBreakpoint, icon: "debug-breakpoint-function")
            .IsEnabled = () => !building;
        commands.Add("Run/inspect/breakpoints", context.Strings.Said("debugging.enable_disable_breakpoint"), ToggleBreakpointEnabledHere, "Ctrl+F9", "circle", UIKeyUse.BoundWhileTyping).IsVisible = () => CanUseBreakpointCommands() && (!IsDisassemblyPath(context.Documents.Current.Path) || CanToggleInstructionHere());
        commands.Add("Run/inspect/breakpoints", context.Strings.Said("debugging.breakpoint_settings"), BreakpointSettingsHere, icon: "debug-breakpoint-conditional").IsVisible = () => CanUseBreakpointCommands() && !IsDisassemblyPath(context.Documents.Current.Path) && !IsDebuggerSourcePath(context.Documents.Current.Path);
        commands.Add("Run/debug", context.Strings.Said("debugging.install_netcoredbg"), InstallNetcoredbg, icon: "cloud-download").IsVisible = () => NetcoredbgAsset() is not null && Netcoredbg() is null;
        AddWatchCommands();
        commands.Add("Run/inspect/breakpoints", context.Strings.Said("debugging.exception_settings"), ExceptionSettings, icon: "debug-breakpoint")
            .IsVisible = () => debugging?.ExceptionFilters.Count > 0;
        commands.Add("Run/debug/cmake", context.Strings.Said("debugging.cmake_configure"), ConfigureCMake, icon: "tools").IsVisible = () => CanConfigureCMake;
        commands.Add("Run/debug/cmake", context.Strings.Said("debugging.cmake_build"), BuildCMake, icon: "tools").IsVisible = () => CanConfigureCMake;
        commands.Add("Run/debug/cmake", context.Strings.Said("debugging.cmake_select_preset"), SelectCMakePreset, icon: "tools").IsVisible = () => CanConfigureCMake;
        commands.Add("Run/debug/cmake", context.Strings.Said("debugging.cmake_choose_preset"), () =>
        {
            if (context.Documents.Current.Path is { } file && CMakeProject.RootOf(file, context.Workspace.Roots) is { } root)
            {
                cmakeTargets.Remove(root);
                StartDebuggingCMake(file, root, preset: string.Empty);
            }
        }, icon: "debug-alt").IsVisible = () => !Debugging && IsNativeSource(context.Documents.Current.Path);
        commands.Add("Run/debug/cmake", context.Strings.Said("debugging.cmake_choose_target"), () =>
        {
            if (context.Documents.Current.Path is { } file && CMakeProject.RootOf(file, context.Workspace.Roots) is { } root)
            {
                cmakeTargets.Remove(root);
                StartDebuggingCMake(file, root);
            }
        }, icon: "debug-alt").IsVisible = () => !Debugging && IsNativeSource(context.Documents.Current.Path);
    }

    // A command that steps through the program, in the Run menu only while something is being debugged (it would only
    // ever be greyed out the rest of the time) and picked only while it's stopped
    private MenuItem Stepping(MenuItem item, Func<bool>? also = null)
    {
        item.IsVisible = () => Debugging;
        item.IsEnabled = () => DebugStopped && (also?.Invoke() ?? true);
        return item;
    }

    /// <summary>The workspace's tasks, whose run tasks Shift+F5 stops when nothing is being debugged.</summary>
    internal HexTasks? Tasks { get; set; }

    /// <summary>Optional external C# hot-reload hooks (e.g., Horizon preview running without debugger attached).</summary>
    internal Func<bool>? CanExternalHotReload { get; set; }
    internal Action? TriggerExternalHotReload { get; set; }

    /// <summary>Whether F5 installs netcoredbg when it isn't there, which the self test doesn't want it going off to GitHub for.</summary>
    internal bool InstallsItself { get; set; } = true;

    // The breakpoints, by the file's whole path, the lines counted from 0. An editor of the file is handed the set
    internal readonly Dictionary<string, SortedSet<int>> breakpoints = new(StringComparer.OrdinalIgnoreCase);

    private DebugSession? debugging;
    private string debuggedProject = string.Empty;

    // What starts what was debugged last again, Ctrl+Shift+F5
    private Action? restart;

    // Where it stopped, the frames of the stack and the one looked at
    internal IReadOnlyList<DebugFrame> stoppedFrames = [];
    internal int stoppedFrame;

    // Work done off the editor's thread (the build, the launch, the variables asked for) handed back to it
    private readonly ConcurrentQueue<Action> debugWork = new();
    private bool buildingNow;

    // Whether the session going was started by an agent (hex_debug_start), what it hands back to the editor's thread is
    // done as its: a build of an agent's that breaks doesn't bring the panel up (HexPanelReveal)
    private bool startedQuietly;

    // Every start of a session says it's building, which is when who started it is taken
    private bool building
    {
        get => buildingNow;
        set
        {
            if (value && !buildingNow)
                startedQuietly = HexPanelReveal.Quiet;
            buildingNow = value;
        }
    }
    private CancellationTokenSource? debugBuild;

    private void CancelDebugBuild()
    {
        debugBuildGeneration++;
        attachingProcess = false;
        var pending = debugBuild;
        debugBuild = null;
        pending?.Cancel();
    }

    // Both the worker and its queued UI callbacks belong to this attempt.
    private void PostBuild(CancellationToken cancel, Action action) => debugWork.Enqueue(() =>
    {
        if (!cancel.IsCancellationRequested)
            action();
    });

    /// <summary>Whether a program is being debugged, from the launch to its end.</summary>
    internal bool Debugging => debugging is { State: not DebugState.Ended }
        || Volatile.Read(ref reattachingForHotReload) != 0
        || IsOwnedDebugProcessAlive()
        || building || testAttempt is not null || ctestDebugRun is not null || pythonTestDebugRun is not null;

    /// <summary>Whether it's stopped somewhere, where the steps mean something.</summary>
    internal bool DebugStopped => debugging is { State: DebugState.Stopped };
    internal bool DebugRunning => debugging is { State: DebugState.Running };

    internal static bool IsCSharp(string? path) => path is not null && path.EndsWith(".cs", StringComparison.OrdinalIgnoreCase);

    /* Breakpoints */

    /// <summary>A file's editor shown its breakpoints and given the gutter to put them down with, for a .cs or a .d file.</summary>
    private void PrepareBreakpoints(HexDocument prepared)
    {
        if (!SupportsDebugging(prepared.Path))
            return;

        ReadKeptBreakpoints();
        string full = Path.GetFullPath(prepared.Path!);
        prepared.Editor.Breakpoints = BreakpointsOf(full);
        prepared.Editor.BreakpointMarks = MarksOf(full);
        prepared.Editor.OnGutterPressed = line => ToggleBreakpoint(full, line);

        // A right click on the strip of breakpoints is the breakpoint's menu, anywhere else the code's as it was
        Action<System.Numerics.Vector2>? codeMenu = prepared.Editor.OnContextMenu;
        prepared.Editor.OnContextMenu = point =>
        {
            if (!GutterMenu(prepared, full, point))
                codeMenu?.Invoke(point);
        };

        // Once for each document, opened again it's the same one
        UITextDocument document = prepared.Editor.Document;
        if (following.Add(document))
            document.LineChanged += change => MoveBreakpoints(full, change);
    }

    // The documents whose breakpoints follow their lines already
    private readonly HashSet<UITextDocument> following = [];
    private readonly Dictionary<string, HexBreakpointTracking> breakpointTracking = new(PlatformPaths.Comparer);

    private Dictionary<int, HexBreakpoint> VisibleBreakpoints(string full) =>
        BreakpointsOf(full).ToDictionary(line => line, line => SettingsOf(full, line));

    private void MoveBreakpoints(string full, UITextLineChange change)
    {
        if (!breakpoints.TryGetValue(full, out SortedSet<int>? lines) || lines.Count == 0)
        {
            breakpointTracking.Remove(full);
            return;
        }
        if (!breakpointTracking.TryGetValue(full, out var tracking))
            breakpointTracking[full] = tracking = new();
        var moved = tracking.Apply(VisibleBreakpoints(full), change);
        breakpointSettings[full] = moved.Where(pair => !pair.Value.Plain).ToDictionary();
        lines.Clear();
        lines.UnionWith(moved.Keys);
        BreakpointsChanged(full);
    }

    private SortedSet<int> BreakpointsOf(string full)
    {
        if (!breakpoints.TryGetValue(full, out SortedSet<int>? lines))
            breakpoints[full] = lines = [];
        return lines;
    }

    /// <summary>F9, a breakpoint on the caret's line put down or taken up.</summary>
    internal void ToggleBreakpointHere()
    {
        HexDocument shown = context.Documents.Current;
        if (IsDebuggerSourcePath(shown.Path)) { ToggleSourceBreakpoint(shown, shown.Editor.Document.Caret.Line); return; }
        if (IsDisassemblyPath(shown.Path)) { ToggleInstruction(shown, shown.Editor.Document.Caret.Line); return; }
        if (!shown.IsText || (!SupportsDebugging(shown.Path)))
        {
            context.Notices.Say(context.Strings.Said("debugging.breakpoints_cs_only"), error: true);
            return;
        }

        ToggleBreakpoint(Path.GetFullPath(shown.Path!), shown.Editor.Document.Caret.Line);
    }

    internal void ToggleBreakpoint(string full, int line)
    {
        SortedSet<int> lines = BreakpointsOf(full);
        if (!lines.Remove(line))
            lines.Add(line);

        BreakpointsChanged(full);
    }

    /// <summary>The settings of the breakpoint on the caret's line, its menu where the pointer is, one put down first.</summary>
    internal void BreakpointSettingsHere()
    {
        HexDocument shown = context.Documents.Current;
        if (!shown.IsText || (!SupportsDebugging(shown.Path)))
        {
            context.Notices.Say(context.Strings.Said("debugging.breakpoints_cs_only"), error: true);
            return;
        }

        BreakpointMenu(Path.GetFullPath(shown.Path!), shown.Editor.Document.Caret.Line);
    }

    /// <summary>
    /// Shift+F5, the program and the debugger ended. With nothing being debugged it's a program run without the debugger
    /// that's stopped (Ctrl+F5, a run task), or a test run waiting for its debugger, the way Visual Studio's Stop is.
    /// </summary>
    internal void StopDebugging()
    {
        FinishCTestDebug(ctestDebugRun);
        if (debugBuild is not null)
        {
            CancelDebugBuild();
            building = false;
            context.Panels.RefreshSide(HexSide.Debug);
            context.Notices.Say(context.Strings.Said("debugging.stopping"));
        }
        bool stoppedTest = StopTestRun();
        if (debugging is null)
        {
            CleanupOwnedDebugProcess(terminate: true);
            FinishPythonTestDebug(pythonTestDebugRun);
            if (!stoppedTest)
                Tasks?.StopRuns();
            return;
        }

        stoppingByHand = true;
        debugging.Stop();
        context.Notices.Say(context.Strings.Said("debugging.stopping"));
    }

    internal void StepOver() { if (InstructionStepping) debugging?.StepInstructionOver(); else debugging?.StepOver(); }

    internal void StepIn() { if (InstructionStepping) debugging?.StepInstructionIn(); else debugging?.StepIn(); }

    internal void StepOut() => debugging?.StepOut();

    /// <summary>
    /// On from where it stopped. Stopped on a D exception there's nowhere to go on to, druntime leaves an exception to a
    /// debugger that's there and halts, so the program is ended and what ended it said. F5 stopped on it again for ever.
    /// </summary>
    private void GoOn()
    {
        if (dStoppedOn is { } what)
        {
            string ended = Path.GetFileNameWithoutExtension(debuggedProject);
            StopDebugging();
            context.Notices.Say(context.Strings.Said("debugging.d_ended", ("project", ended), ("what", what)), error: true);
            return;
        }

        debugging!.Continue();
    }

    // What kind of D exception it's stopped on, null while it isn't
    private string? dStoppedOn;

    /// <summary>The debug bar's first button, on from where it stopped, or a pause where it is while it runs.</summary>
    internal void ContinueOrPause()
    {
        if (DebugStopped)
            GoOn();
        else if (debugging is { State: DebugState.Running } running)
            running.Pause();
    }

    /* What happened, every tick */

    /// <summary>Every tick, what the debugger and the work off the editor's thread had to say.</summary>
    internal void Update()
    {
        if (!debugWork.IsEmpty)
        {
            using HexPanelReveal.Scope asking = startedQuietly ? HexPanelReveal.AsAgent() : default;
            while (debugWork.TryDequeue(out Action? work))
                work();
        }
        UpdateModuleView();

        // What the program wrote, while it goes and for a moment after
        ReadProgramOutput();
        KeepTip();
        if (Debugging && !DebugStopped && HasQueuedHotReloadEdits())
            FlushQueuedHotReloadOnResume();
        if (debugging is null)
            return;

        while (debugging?.TryTake(out DebugEvent happened) == true)
        {
            switch (happened.Kind)
            {
                case DebugEventKind.BreakpointsChanged:
                    RefreshAllFileBreakpointMarks();
                    RefreshInstructionMarks();
                    RefreshSourceBreakpointMarks();
                    context.Panels.RefreshSide(HexSide.Debug);
                    break;
                case DebugEventKind.Stopped:
                    Stopped(happened);
                    break;
                case DebugEventKind.Continued:
                    if (!tipPinned)
                        CloseTip();
                    variables.Reset();
                    dStoppedOn = null;
                    ClearExecutionLine();
                    stoppedFrames = [];
                    context.Panels.RefreshSide(HexSide.Debug);
                    FlushQueuedHotReloadOnResume();
                    Resumed?.Invoke();
                    break;
                case DebugEventKind.Output:
                    // lldb-dap's own console talk (how to use its console, the binary it set, the process it attached to)
                    // is VS Code's debug console's, not the program's, and it buried what the program wrote
                    int tab = happened.Text.IndexOf('\t');
                    if (debuggingKind != DebugSession.CORECLR && happened.Text.AsSpan(0, Math.Max(0, tab)).SequenceEqual("console"))
                        break;
                    foreach (string line in happened.Text[(tab + 1)..].TrimEnd('\r', '\n').Split('\n'))
                    {
                        context.Notices.Note(line.TrimEnd('\r'));
                        NoteAgentOutput(line.TrimEnd('\r'));
                    }
                    break;
                case DebugEventKind.Ended:
                    if (Volatile.Read(ref reattachingForHotReload) != 0
                        || ReferenceEquals(debugging, detachingSessionForHotReload))
                    {
                        return;
                    }
                    if (detachedByHotReload || IsCoreClrPostApplyAttachBlocked(debugging?.Failed))
                        AgentExitCode = null;
                    else
                        AgentExitCode = happened.ExitCode;
                    if (!(IsCoreClrPostApplyAttachBlocked(debugging?.Failed) || (attachingProcess && building)))
                        SayEnded(happened);
                    FinishCTestDebug(ctestDebugRun, !stoppingByHand && !endedByException && happened.Text.Length == 0
                        ? ctestDebugRun?.Test?.DebugResult(happened.ExitCode, ctestDebugRun.Time.Elapsed.TotalSeconds) : null);
                    EndDebugging();
                    return;
            }
        }
    }

    private void Stopped(DebugEvent happened)
    {
        if (GoOnFromHostStop(happened))
            return;

        variables.Reset();
        stoppedFrames = happened.Frames;
        stoppedFrame = 0;
        stops++;
        LoadThreads();
        frameNames.Clear();
        showingDisassembly &= IsDisassemblyPath(context.Documents.Current.Path);
        // The reason alone for the usual stops, lldb's text after it said it again ("step, step in")
        string why = happened.Text;
        int comma = why.IndexOf(", ", StringComparison.Ordinal);
        string reason = comma >= 0 ? why[..comma] : why;
        if (reason is "breakpoint" or "step" or "pause" or "entry" or "goto" or "function breakpoint" or "data breakpoint")
            why = reason;
        if (why.StartsWith("exception", StringComparison.Ordinal))
        {
            endedByException = happened.Exception?.Unhandled ?? true;
            stoppedOn = happened.Exception;
            SayException(happened.Exception);
        }
        else
        {
            stoppedOn = null;
        }
        string? dWhat = DExceptionOf(stoppedFrames);
        dStoppedOn = dWhat;

        // On a C# step into local source (for example a referenced sibling project outside the workspace root),
        // keep frame 0 so Step Into opens the callee instead of jumping back to the caller.
        bool keepSteppedCoreClrFrame = why == "step" && debuggingKind == DebugSession.CORECLR
            && stoppedFrames.Count > 0 && stoppedFrames[0].File is { } steppedFile && File.Exists(steppedFile);

        // The frame of the program's own code nearest the top, the debugger's steps into the framework go past that
        for (int i = 0; !showingDisassembly && !keepSteppedCoreClrFrame && i < stoppedFrames.Count; i++)
        {
            if (OwnCode(stoppedFrames[i]))
            {
                stoppedFrame = i;
                break;
            }
        }

        ShowFrame(stoppedFrame);
        // A step says only where it got to, there's no news in having stepped. A D exception says what kind it was, and a
        // .NET one its type and message
        string said = why == "step" ? "debugging.stepped_to" : dWhat is not null ? "debugging.d_stopped" : stoppedOn is not null ? "debugging.exception_at" : "debugging.stopped_at";
        string what = dWhat ?? (stoppedOn is { } thrown ? $"{thrown.Type}, {thrown.Message}" : string.Empty);
        bool stepFailed = why.StartsWith("step failed:", StringComparison.Ordinal) || why.StartsWith("continue failed:", StringComparison.Ordinal);
        AgentStopReason = what.Length > 0 ? $"{why}: {what}" : why;
        if (happened.ConditionFailed is { } failed)
            context.Notices.Say(ConditionFailed(failed), error: true);
        else
            context.Notices.Say(stoppedFrames.Count > 0 && stoppedFrames[stoppedFrame].File is { } at
                ? context.Strings.Said(said, ("why", why), ("what", what), ("file", Path.GetFileName(at)), ("line", (stoppedFrames[stoppedFrame].Line + 1).ToString()))
                : context.Strings.Said("debugging.stopped", ("why", what.Length > 0 ? what : why)), error: stoppedOn is not null || stepFailed);
        context.Panels.ShowSide(HexSide.Debug);
        context.Redraw();
    }

    internal void EndDebugging() => EndDebugging(terminate: false);

    private void EndDebugging(bool terminate)
    {
        var pythonTests = pythonTestDebugRun;
        FinishPythonTestDebug(pythonTests, cleanup: false);
        FinishCTestDebug(ctestDebugRun);
        CancelDebugBuild();
        CloseTip();
        variables.Reset();
        evaluator = null;
        stoppedOn = null;
        scopes.Clear();
        globalUsings.Clear();
        ForgetProgramOutput();
        DebugSession? ending = debugging;
        CleanupOwnedDebugProcess(terminate: true);
        ResetHotReloadDetachState();
        DisposeDebugHotReload();
        ClearInstructionView();
        ClearMemoryView();
        ClearModuleView();
        ClearDebuggerSources();
        debugging = null;
        RefreshAllFileBreakpointMarks();
        showingDisassembly = false;
        disassemblyRequest++;
        building = false;
        stoppedFrames = [];
        ClearExecutionLine();
        context.Panels.RefreshSide(HexSide.Debug);
        if (ending is not null || pythonTests is not null)
            _ = Task.Run(async () =>
            {
                try { if (terminate && ending is not null) await ending.StopAsync().ConfigureAwait(false); }
                finally { ending?.Dispose(); DeletePythonTestFiles(pythonTests); }
            });
    }

    // Which debugger the session is under, DebugSession's kind of it
    private string debuggingKind = DebugSession.CORECLR;

    // Whether what it stopped on last was an exception, what ended the program when the debugger says it ended well
    private bool endedByException;

}
