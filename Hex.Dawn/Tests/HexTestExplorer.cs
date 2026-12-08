using System.Numerics;

using Hex.Core.Projects;

using Horizon.UI.Components;

namespace Hex.Dawn;

// Visual Studio's Test Explorer, a side of its own. The tests are found in the source the moment it's opened (DotnetTests,
// no build needed), shown by project, namespace, class and test, and run with dotnet test in a terminal tab of their own
// so what it prints is there to read. The .trx it writes is read back and every test gets its tick or its cross, a
// failed one its message and stack under it, a click on a test or a frame goes there. Ctrl+R A runs them all, Ctrl+R T
// the ones the caret is in, Ctrl+R Ctrl+T debugs them, Ctrl+R L the last run again, VS's keys. Ctrl+E T shows the
// explorer when Visual Studio's keys are on, Emmet has Ctrl+E otherwise. Debug on a row runs its tests under the
// debugger, which stops at the breakpoints in them (HexDebugging.Tests).
internal sealed partial class HexTestExplorer
{
    private readonly DawnContext context;
    private readonly HexDebugging debugger;

    // What was found, by project, and how each test (by its full name) last came out, a theory's every case by the case's
    // own name under it
    private Dictionary<string, List<DotnetTest>> tests = new(StringComparer.OrdinalIgnoreCase);
    private readonly Dictionary<TestIdentity, Dictionary<string, DotnetTestResult>> results = new();
    private bool discovering, discovered;
    private int workspaceGeneration;
    private string runningWhat = string.Empty;
    private Action? lastRun;
    private Action? afterDiscovery;

    // How many runs are going, Run All has one a project at once
    private int runs;
    private bool running => runs > 0;

    // The tests and the theories' cases a run that's going has still to say about, by their full names. Their rows keep
    // what they said last time with a clock on them until it does, the way VS has them, rather than going back to not run
    // and the list shrinking under whoever's reading it
    private readonly HashSet<TestIdentity> waiting = new();

    // The projects whose terminal tabs have a run going, what Cancel stops
    private readonly HashSet<string> runningIn = new(StringComparer.OrdinalIgnoreCase);

    // What a run takes in, the tests it runs whole and the cases it runs on their own
    private sealed record RunScope(string Project, List<string> Whole, List<string> Cases, int Generation, string Configuration,
        string? NativeRoot = null, int NativeVersion = 0, int PythonVersion = 0, string? Framework = null,
        IReadOnlyDictionary<string, string[]>? FrameworkNames = null);

    private readonly record struct TestIdentity(string Project, string Name);
    private static TestIdentity Identity(string project, string name) => new(ProjectKey(project), name);

    // The project of an identity the way every one of its tests is keyed by, worked out once for each path. The rows ask
    // for it several times a test on every rebuild, and a full path and an upper-cased copy each time was most of that.
    // A relative one hangs on the folder Hex runs in, so it's worked out every time
    private static readonly System.Collections.Concurrent.ConcurrentDictionary<string, string> projectKeys = new(StringComparer.Ordinal);

    private static string ProjectKey(string project)
    {
        if (projectKeys.TryGetValue(project, out string? key))
            return key;

        string full = Path.GetFullPath(project);
        key = OperatingSystem.IsWindows() ? full.ToUpperInvariant() : full;
        if (Path.IsPathFullyQualified(project))
            projectKeys.TryAdd(project, key);
        return key;
    }

    // The rows' colours, the skin has no green of its own
    private static readonly Vector4 Passed = new(0.36f, 0.78f, 0.47f, 1.0f);

    public HexTestExplorer(DawnContext with, HexDebugging debugging)
    {
        context = with;
        debugger = debugging;
        context.Panels.AddSide(HexSide.Tests, context.Strings.Said("tests.title"), Rows);
        context.Panels.AddProblems(Failures);
        BuildSearch();

        UICommands commands = context.Commands;
        commands.Add("Test/tests", context.Strings.Said("tests.show"), Show, icon: "beaker");
        MenuItem runAll = commands.Add("Test/tests", context.Strings.Said("tests.run_all"), RunAll, "Ctrl+R A", "run-all", UIKeyUse.BoundWhileTyping);
        runAll.IsEnabled = () => !running;
        runAll.Tone = UITone.Success;
        MenuItem runHere = commands.Add("Test/tests", context.Strings.Said("tests.run_here"), RunHere, "Ctrl+R T", "play", UIKeyUse.BoundWhileTyping);
        runHere.IsEnabled = () => !running;
        runHere.Tone = UITone.Success;
        MenuItem debugHere = commands.Add("Test/tests", context.Strings.Said("tests.debug_here"), DebugHere, "Ctrl+R Ctrl+T", "debug-alt", UIKeyUse.BoundWhileTyping);
        debugHere.IsEnabled = () => !running && !debugger.Debugging;
        debugHere.Tone = UITone.Info;
        MenuItem runFailed = commands.Add("Test/tests", context.Strings.Said("tests.run_failed"), RunFailed, icon: "run-errors");
        runFailed.IsEnabled = () => !running && anyFailed;
        runFailed.Tone = UITone.Danger;
        MenuItem runLast = commands.Add("Test/tests", context.Strings.Said("tests.run_last"), () => lastRun?.Invoke(), "Ctrl+R L", "debug-rerun", UIKeyUse.BoundWhileTyping);
        runLast.IsEnabled = () => !running && lastRun is not null;
        runLast.Tone = UITone.Info;
        commands.Add("Test/tests", context.Strings.Said("tests.refresh"), Discover, icon: "refresh").Tone = UITone.Info;

        // A test file saved is looked at again, a test added or renamed shows up without asking
        context.Documents.Saved += saved =>
        {
            if (discovered && saved.Path is { } path && (path.EndsWith(".cs", StringComparison.OrdinalIgnoreCase) || path.EndsWith(".py", StringComparison.OrdinalIgnoreCase)) && tests.Keys.Any(project => PlatformPaths.IsUnder(path, Directory.Exists(project) ? project : Path.GetDirectoryName(project)!)))
                Discover();
        };
    }

    /// <summary>The explorer shown (Ctrl+E T with Visual Studio's keys), its tests found the first time.</summary>
    internal void Show()
    {
        context.Panels.ShowSide(HexSide.Tests);
        if (!discovered && !discovering)
            Discover();
    }

    internal void WorkspaceChanged()
    {
        Cancel();
        workspaceGeneration++;
        discovering = discovered = false;
        tests.Clear();
        ctestProjects.Clear();
        nativeSelections.Clear();
        nativeVersions.Clear();
        pythonVersions.Clear();
        nativeDiscoveryVersion++;
        results.Clear();
        dotnetRuns.Clear();
        frameworkBuildFailures.Clear();
        waiting.Clear();
        runningIn.Clear();
        opened.Clear();
        openedSearching.Clear();
        targets.Clear();
        pressedLast = null;
        runs = 0;
        lastRun = null;
        afterDiscovery = null;
        runningWhat = string.Empty;
        FailuresChanged();
        context.Panels.RefreshSide(HexSide.Tests);
    }

    /// <summary>Every test of the workspace found again, off the editor's thread.</summary>
    internal void Discover()
    {
        if (discovering)
            return;

        discovering = true;
        int generation = workspaceGeneration;
        int nativeVersion = nativeDiscoveryVersion;
        int pythonVersion = pythonDiscoveryVersion;
        context.Panels.RefreshSide(HexSide.Tests);
        string[] roots = [.. context.Workspace.Roots];
        string? selectedSolution = context.Workspace.Solution;
        var pythonErrors = new List<string>();
        var nativeProjects = new Dictionary<string, CTestProject>(PlatformPaths.Comparer);
        context.Work.InBackground(context.Strings.Said("tests.finding"), () =>
        {
            var found = new Dictionary<string, List<DotnetTest>>(StringComparer.OrdinalIgnoreCase);
            foreach (string project in DotnetTests.TestProjects(roots, selectedSolution))
                found[project] = DotnetTests.Discover(project);
            foreach (string folder in PythonTestFolders(roots))
            {
                try
                {
                    string projectRoot = PythonWorkingFolder(folder, roots);
                    if (TestPython(folder, projectRoot) is not { } python) { pythonErrors.Add("Python is required to discover tests in " + folder); continue; }
                    var report = PythonUnitTests.Execute(python, folder, false, projectRoot: projectRoot).GetAwaiter().GetResult();
                    found[folder] = PythonTests(folder, report);
                    foreach (var error in report["errors"]!.AsArray()) pythonErrors.Add(error!.GetValue<string>());
                }
                catch (Exception error) { pythonErrors.Add(error.Message); }
            }
            DiscoverCTest(roots, found, nativeProjects, pythonErrors);
            return found;
        }, found =>
        {
            if (generation != workspaceGeneration)
                return;
            if (nativeVersion != nativeDiscoveryVersion || pythonVersion != pythonDiscoveryVersion)
            {
                discovering = false;
                Discover();
                return;
            }
            tests = found;
            ctestProjects = nativeProjects;
            foreach (var native in nativeProjects.Values)
                nativeSelections[native.Root] = new(native.Build, native.Configuration);
            foreach (string error in pythonErrors) context.Notices.Note(error, error: true);
            discovering = false;
            discovered = true;
            context.Panels.RefreshSide(HexSide.Tests);
            Action? then = afterDiscovery;
            afterDiscovery = null;
            then?.Invoke();
        }, quiet: true);
    }

    /* Running */

    /// <summary>Ctrl+R A, every test of every test project.</summary>
    private void RunAll()
    {
        if (!discovered)
        {
            afterDiscovery = RunAll;
            Show();
            return;
        }

        lastRun = RunAll;
        foreach (string project in tests.Keys.Count > 0 ? tests.Keys.ToList() : DotnetTests.TestProjects(context.Workspace.Roots, context.Workspace.Solution))
            Run(project, null, context.Strings.Said("tests.all_of", ("project", Path.GetFileNameWithoutExtension(project))));
    }

    /// <summary>
    /// Ctrl+R T, the row picked in the explorer while it has the keyboard (a theory's case on its own), otherwise the test
    /// the caret is in, or the class's when it's between them, or the file's.
    /// </summary>
    private void RunHere()
    {
        if (DiscoverBeforePythonAction(RunHere)) return;
        if (TestsHere() is not { } here)
            return;

        lastRun = () => Run(here.Project, here.Names, here.What, here.Framework);
        lastRun();
    }

    /// <summary>Ctrl+R Ctrl+T, the same tests as Ctrl+R T run under the debugger.</summary>
    private void DebugHere()
    {
        if (DiscoverBeforePythonAction(DebugHere)) return;
        if (TestsHere() is { } here)
            Debug(here.Project, here.Names, here.What, here.Framework);
    }

    /// <summary>
    /// The tests the caret is in, the test whose declaration is the last at or above it, or the class's when it's between
    /// them, or the file's, with what to call them. Null, and said, when the file on screen has none.
    /// </summary>
    private (string Project, string[]? Names, string What, string? Framework)? TestsHere()
    {
        if (PickedRow() is { } picked)
            return (picked.Project, picked.Names, picked.What, picked.Framework);

        HexDocument current = context.Documents.Current;
        if (HexDebugging.IsPython(current.Path))
        {
            var inPythonFile = tests.Values.SelectMany(items => items)
                .Where(test => test.File.Length > 0 && PlatformPaths.Same(test.File, current.Path!))
                .OrderBy(test => test.Line).ToList();
            if (inPythonFile.Count > 0)
            {
                DotnetTest? atPython = inPythonFile.LastOrDefault(test => test.Line <= current.Editor.Document.Caret.Line);
                string[] pythonNames = atPython is { NativeName: not null }
                    ? inPythonFile.Where(test => test.Line == atPython.Line).Select(test => test.FullName).ToArray()
                    : atPython is not null ? [atPython.FullName] : inPythonFile.Select(test => test.FullName).ToArray();
                return (inPythonFile[0].Project, pythonNames,
                    atPython?.Method ?? Path.GetFileNameWithoutExtension(current.Path!), null);
            }
        }
        if (current.Path is not { } path || !path.EndsWith(".cs", StringComparison.OrdinalIgnoreCase)
            || DotnetProjects.ProjectOf(path) is not { } project
            || DotnetTests.Find(project, path, current.Editor.Text) is not { Count: > 0 } inFile)
        {
            context.Notices.Say(context.Strings.Said("tests.not_in_tests"), error: true);
            return null;
        }

        int caret = current.Editor.Document.Caret.Line;
        DotnetTest? at = inFile.LastOrDefault(test => test.Line <= caret);
        string[] names = at is not null ? [at.FullName] : [.. inFile.Select(test => test.FullClass + ".").Distinct()];
        return (project, names, at?.Method ?? Path.GetFileNameWithoutExtension(path), null);
    }

    /// <summary>The tests that failed last time again, only the cases of a theory that did.</summary>
    private void RunFailed()
    {
        foreach (var (project, its) in tests)
        {
            string[] names = [.. its.SelectMany(ResultsOf).Where(result => result.Outcome == DotnetTestOutcome.Failed).Select(result => result.FullName).Distinct()];
            if (names.Length > 0)
            {
                string what = context.Strings.Said("tests.failed_of", ("project", Path.GetFileNameWithoutExtension(project)));
                var failed = its.SelectMany(ResultsOf).Where(result => result.Outcome == DotnetTestOutcome.Failed).ToArray();
                if (failed.Any(result => result.Framework.Length > 0))
                    StartDotnet(project, names, what, false, null, failed.GroupBy(result => result.Framework).ToDictionary(group => group.Key, group => group.Select(result => result.FullName).Distinct().ToArray()));
                else Run(project, names, what);
            }
        }

        lastRun = RunFailed;
    }

    /// <summary>
    /// dotnet test on a project in a terminal tab, all of it or the tests named (their full names, or a class's). The
    /// .trx it writes is read once it's done and every test it ran gets its result.
    /// </summary>
    internal void Run(string project, IReadOnlyList<string>? names, string what, string? framework = null)
    {
        untilFailure = null;
        Start(project, names, what, framework);
    }

    // A run started, by hand or as the next round of Run Until Failure
    private void Start(string project, IReadOnlyList<string>? names, string what, string? framework = null)
    {
        if (ctestProjects.ContainsKey(project)) { RunCTest(project, names, what); return; }
        if (Directory.Exists(project)) { RunPythonTests(project, names, what); return; }
        StartDotnet(project, names, what, false, framework);
    }

    /// <summary>
    /// Debug, the tests of a project (all of it or the ones named) run with the debugger on their test host, stopping at
    /// the breakpoints in them. The .trx is read back once it's done the way a run's is.
    /// </summary>
    internal void Debug(string project, IReadOnlyList<string>? names, string what, string? framework = null)
    {
        if (ctestProjects.TryGetValue(project, out var native))
        {
            var selected = TestsOf(project, names).ToArray();
            if (selected.Length == 1) DebugCTest(project, native, selected[0]);
            else if (selected.Length > 1) context.Windows.Choose(context.Strings.Said("tests.debug"), context.Strings.Said("debugging.ctest_choose"),
                selected.Select(test => (test.Method, (Action)(() => DebugCTest(project, native, test)))).ToList());
            return;
        }
        untilFailure = null;
        if (Directory.Exists(project))
        {
            string projectRoot = PythonWorkingFolder(project, context.Workspace.Roots);
            if (TestPython(project, projectRoot) is { } python)
                DebugPythonTests(project, projectRoot, python, names, what);
            else context.Notices.Say(context.Strings.Said("debugging.python_required"), error: true);
            return;
        }
        StartDotnet(project, names, what, true, framework);
    }

    // What a run's command line narrows it down with, its filter, or a .runsettings next to its .trx with the filter in
    // when a case has a quote in its arguments that the shell would take for the end of it
    private static string FilterArguments(IReadOnlyList<string>? names, string trx)
    {
        if (names is not { Count: > 0 })
            return string.Empty;

        string filter = DotnetTests.Filter(names, quotes: true);
        if (!filter.Contains('"'))
            return $" --filter \"{filter}\"";

        string settings = Path.ChangeExtension(trx, ".runsettings");
        try
        {
            File.WriteAllText(settings, DotnetTests.RunSettings(filter));
            return $" --settings \"{settings}\"";
        }
        catch (IOException)
        {
            return $" --filter \"{DotnetTests.Filter(names)}\"";
        }
    }

    /// <summary>The runs going stopped, a Ctrl+C in each of their tabs, Run Until Failure with them. What ran so far is read back.</summary>
    private void Cancel()
    {
        untilFailure = null;
        foreach (var execution in dotnetRuns.Values.ToArray())
        {
            CancelDotnet(execution);
            if (execution.Debugged) debugger.StopDebugging();
        }
        debugger.StopCTestDebug();
        debugger.StopPythonTestDebug();
        foreach (string project in runningIn)
        {
            context.Work.Find("python-tests:" + project)?.Cancel();
            context.Work.Find("ctest:" + project)?.Cancel();
            context.Terminals.InterruptTab($"tests:{project}");
        }
    }

    // Where a run of a project writes its .trx, what was there from the last one gone
    private static string FreshTrx(string project)
    {
        string trx = Path.Combine(Path.GetTempPath(), "hex-tests", $"{Path.GetFileNameWithoutExtension(project)}-{Environment.ProcessId}-{Guid.NewGuid():N}.trx");
        try
        {
            Directory.CreateDirectory(Path.GetDirectoryName(trx)!);
            File.Delete(trx);
        }
        catch (IOException)
        {
        }

        return trx;
    }
}
