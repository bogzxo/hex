using Hex.Core.Projects;

namespace Hex.Dawn;

internal sealed partial class HexTestExplorer
{
    // What's about to run marked as waiting, so the rows say so, what they said last time still there until the results
    // come in. A theory's case run on its own is the only one of its cases waiting, the others still say how they came out
    private RunScope Running(string project, IReadOnlyList<string>? names, string what, string? framework = null, IReadOnlyDictionary<string, string[]>? frameworkNames = null)
    {
        string? nativeRoot = ctestProjects.GetValueOrDefault(project)?.Root;
        var scope = new RunScope(project, [], [], workspaceGeneration, context.Workspace.Configuration,
            nativeRoot, nativeRoot is null ? 0 : nativeVersions.GetValueOrDefault(nativeRoot), pythonVersions.GetValueOrDefault(project), framework, frameworkNames);
        // The names sorted once, a run of the failed among a thousand tests went through every name for every test
        NamesOfRun? named = names is null ? null : new NamesOfRun(names);
        foreach (DotnetTest test in TestsOf(project, named))
        {
            if (named is not null && !named.TakesWhole(test))
            {
                if (named.Cases.TryGetValue(test.FullName, out List<string>? cases))
                    scope.Cases.AddRange(cases);
            }
            else
                scope.Whole.Add(test.FullName);
        }

        waiting.UnionWith(scope.Whole.Select(name => Identity(project, name)));
        waiting.UnionWith(scope.Cases.Select(name => Identity(project, name)));
        runs++;
        runningWhat = what;
        context.Panels.RefreshSide(HexSide.Tests);
        return scope;
    }

    // The tests a run of a project names, all of them for none
    private IEnumerable<DotnetTest> TestsOf(string project, IReadOnlyList<string>? names) => TestsOf(project, names is null ? null : new NamesOfRun(names));

    private IEnumerable<DotnetTest> TestsOf(string project, NamesOfRun? names) =>
        tests.TryGetValue(project, out List<DotnetTest>? its)
            ? its.Where(test => names is null || names.TakesWhole(test) || names.Cases.ContainsKey(test.FullName))
            : [];

    /// <summary>
    /// The names a run goes by, looked up rather than gone through: whole names and classes, namespaces or classes ending
    /// in a dot, and the cases of a theory by the test they're of. A name takes a test whole when it's the test's own,
    /// its class's, or a namespace or class ending in a dot that the test's name starts with.
    /// </summary>
    private sealed class NamesOfRun
    {
        private readonly HashSet<string> exact = new(StringComparer.Ordinal);
        private readonly List<string> prefixes = [];

        /// <summary>The names of a theory's cases by the test they're cases of.</summary>
        public Dictionary<string, List<string>> Cases { get; } = new(StringComparer.Ordinal);

        public NamesOfRun(IReadOnlyList<string> names)
        {
            foreach (string name in names)
            {
                exact.Add(name);
                if (name.EndsWith('.'))
                    prefixes.Add(name);
                string of = DotnetTests.WithoutArguments(name);
                if (!Cases.TryGetValue(of, out List<string>? cases))
                    Cases[of] = cases = [];
                cases.Add(name);
            }
        }

        // A class ending in a dot is a prefix of the test's whole name, which the prefixes take
        public bool TakesWhole(DotnetTest test)
        {
            if (exact.Contains(test.FullName) || exact.Contains(test.FullClass))
                return true;
            foreach (string prefix in prefixes)
                if (test.FullName.StartsWith(prefix, StringComparison.Ordinal))
                    return true;
            return false;
        }
    }

    // What a run was waiting on not waited on any more
    private void Waited(RunScope scope)
    {
        foreach (string name in scope.Whole)
            waiting.Remove(Identity(scope.Project, name));
        foreach (string name in scope.Cases)
            waiting.Remove(Identity(scope.Project, name));
    }

    private void ReleaseRun(RunScope scope)
    {
        runs = Math.Max(0, runs - 1);
        runningIn.Remove(scope.Project);
        Waited(scope);
    }

    // A run done, its .trx read off the editor's thread (a project's of a thousand tests is a few megabytes) with where
    // each failure failed, then what it came to said. One debugged that has no results was stopped, or never got to its
    // test host, and what dotnet test said about it is in the output rather than a terminal
    private void Finished(string project, string trx, string what, int exit, RunScope scope, bool debugged = false)
    {
        string[] roots = [.. context.Workspace.Roots];
        context.Work.InBackground(context.Strings.Said("tests.reading"), () => Read(trx, roots), read => Finished(project, read, what, exit, scope, debugged), quiet: true);
    }

    internal static List<DotnetTestResult> Read(string trx, IReadOnlyList<string>? roots = null)
    {
        try
        {
            if (!File.Exists(trx))
                return [];

            return [.. DotnetTests.ReadTrx(File.ReadAllText(trx)).Select(result => result.Outcome == DotnetTestOutcome.Failed ? result with { At = DotnetTests.FailedAt(result.Stack, roots) } : result)];
        }
        catch (Exception e)
        {
            Console.WriteLine($"[Hex] The test results couldn't be read, {e.Message}");
            return [];
        }
        finally
        {
            DeleteTempResultFile(trx);
            DeleteTempResultFile(Path.ChangeExtension(trx, ".runsettings"));
        }
    }

    private static void DeleteTempResultFile(string path)
    {
        try
        {
            string tempFolder = Path.GetFullPath(Path.Combine(Path.GetTempPath(), "hex-tests"));
            string full = Path.GetFullPath(path);
            if (PlatformPaths.IsUnder(full, tempFolder) && File.Exists(full))
                File.Delete(full);
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
        }
    }

    private void Finished(string project, List<DotnetTestResult> read, string what, int exit, RunScope scope, bool debugged, bool cancelled = false)
    {
        ReleaseRun(scope);
        if (scope.Generation != workspaceGeneration || scope.Configuration != context.Workspace.Configuration)
        {
            context.Panels.RefreshSide(HexSide.Tests);
            return;
        }
        if (!CurrentNativeRun(scope) || scope.PythonVersion != pythonVersions.GetValueOrDefault(project))
        {
            context.Panels.RefreshSide(HexSide.Tests);
            return;
        }

        // Completion supersedes prior results in the attempted scope, even when
        // compilation failed or the filter matched nothing. Keep other tests alone;
        // the terminal and outcome notice distinguish build failure from a test failure.
        void RemoveResults(string name, string? singleCase = null)
        {
            var identity = Identity(project, name);
            if (!results.TryGetValue(identity, out var existing)) return;
            foreach (var (key, result) in existing.ToArray())
                // An unqualified single-target result has no sibling-framework identity to preserve.
                if ((scope.Framework is null || result.Framework.Length == 0 || result.Framework == scope.Framework)
                    && (singleCase is null || result.FullName == singleCase)
                    && (scope.FrameworkNames is null || scope.FrameworkNames.TryGetValue(result.Framework, out var selected) && selected.Contains(result.FullName)))
                    existing.Remove(key);
            if (existing.Count == 0) results.Remove(identity);
        }
        foreach (string name in scope.Whole)
            RemoveResults(name);
        foreach (string name in scope.Cases)
        {
            RemoveResults(DotnetTests.WithoutArguments(name), name);
        }

        // Two cases of a theory can have the one name (two typeofs xUnit names alike), and they're two results all the
        // same. The second keeps its own under a key of its own, one went missing and the cases came out one short
        var named = new HashSet<string>(StringComparer.Ordinal);
        foreach (DotnetTestResult result in read)
        {
            if (!results.TryGetValue(Identity(project, result.Test), out Dictionary<string, DotnetTestResult>? cases))
                results[Identity(project, result.Test)] = cases = new(StringComparer.Ordinal);
            string baseKey = result.Framework.Length == 0 ? result.FullName : result.Framework + "\0" + result.FullName;
            string key = baseKey;
            for (int again = 2; !named.Add(key); again++)
                key = $"{baseKey}#{again}";
            cases[key] = result;
        }

        // What ran that reading the source didn't find goes under the class it really is in
        if (DotnetTests.Reconcile(project, tests.GetValueOrDefault(project) ?? [], read) is { } reconciled)
            tests[project] = reconciled;
        FailuresChanged();

        int passed = read.Count(result => result.Outcome == DotnetTestOutcome.Passed);
        int failed = read.Count(result => result.Outcome == DotnetTestOutcome.Failed);
        int skipped = read.Count(result => result.Outcome == DotnetTestOutcome.Skipped);
        if (cancelled)
            context.Notices.Say(context.Strings.Said("tests.stopped", ("what", what), ("count", Number(read.Count))));
        else if (read.Count == 0)
        {
            untilFailure = null;
            context.Notices.Say(context.Strings.Said(exit == 0 ? "tests.none_ran" : debugged ? "tests.no_results" : "tests.build_failed", ("what", what)), error: exit != 0);
        }
        else if (!AgainUntilFailure(failed, debugged))
            context.Notices.Say(context.Strings.Said("tests.ran", ("what", what), ("passed", Number(passed)), ("failed", Number(failed)), ("skipped", Number(skipped))), error: failed > 0);

        // The rows put right where they're showing, nothing brought up. Showing the explorer as a run ended took the
        // keyboard off whatever was being typed in meanwhile, the failures are in Problems and the notice says how it went
        context.Panels.RefreshSide(HexSide.Tests);
    }
}
