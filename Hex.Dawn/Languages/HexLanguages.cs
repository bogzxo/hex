using Horizon.UI.Components;
using Horizon.UI.Scripting;
using Horizon.UI.Skinning;

namespace Hex.Dawn;

// Linting the languages that aren't HIDL, through their language servers (the protocol VS Code gets its squiggles
// through). Assets/hex/language_servers.hor says which server lints which files and how it is started, a file of one
// of them is opened in its server as it is opened here, sent again a moment after it is typed into, and what the
// server says about it goes under the code and into the Problems panel the way HIDL's own diagnostics do. A server
// that isn't on the machine is no trouble, the file is coloured and a card says once a session how the server is
// installed (HexLanguages.Missing). HIDL will go the same way once it
// has a server of its own, for now its diagnostics come out of the editor's parser and the run of the file.
internal sealed partial class HexLanguages
{
    private readonly DawnContext context;

    private const string LANGUAGE_SERVERS = "Assets/hex/language_servers.hor";

    // How long after the last keystroke the text goes to the server
    private const float LINT_DELAY = 0.3f;

    // The server every open file of another language is in, how long until its last change is sent, and what the server
    // last said about it
    private readonly Dictionary<HexDocument, LanguageServer> linters = [];
    private readonly Dictionary<HexDocument, string?> lintSolutions = [];
    private readonly Dictionary<HexDocument, float> lintIn = [];
    private readonly Dictionary<HexDocument, IReadOnlyList<UICodeDiagnostic>> lintFound = [];
    private bool serversRead;

    /// <summary>Called as a server says what's wrong with a file, before it's under the code, for what a build said of it to be weighed against.</summary>
    internal Action<HexDocument, IReadOnlyList<UICodeDiagnostic>>? ServerSaid;

    /// <summary>What a document's server last said is wrong with it, null when it hasn't said.</summary>
    internal IReadOnlyList<UICodeDiagnostic>? ServerDiagnosticsOf(HexDocument of) => lintFound.GetValueOrDefault(of);

    /// <summary>Whether a document has changes its server hasn't been sent yet, what it says is about older text meanwhile.</summary>
    internal bool ChangePending(HexDocument of) => lintIn.ContainsKey(of);

    // The servers to be started again, a project of theirs having changed, and how long until (a build or a checkout
    // writes many at once, the server goes once they've settled)
    private const float RELOAD_DELAY = 1.5f;
    private readonly Dictionary<HexServerEntry, float> reloadIn = [];
    private readonly List<HexServerEntry> reloadDue = [];
    private readonly System.Runtime.CompilerServices.ConditionalWeakTable<LanguageServer, object> failed = new();
    private static readonly object failedMarker = new();

    /// <summary>
    /// The languages, taking from the rest of the editor and giving it through the context: the documents opened, typed
    /// into and closed, what's wrong with them and what completes in them, the folders the servers run in watched, and
    /// a page of settings.
    /// </summary>
    public HexLanguages(DawnContext with)
    {
        context = with;
        if (MoveOldAnalyzersDefault(settings))
            with.Settings.Save();

        // C# in ReSharper's colours whatever the skin (or Visual Studio's, or the skin's, as the settings say), the way it
        // looks where most of it is written
        ApplyCSharpColors();

        with.Documents.Opened += StartLinting;
        with.Documents.Edited += LintChanged;
        with.Documents.Edited += _ => WarmTyped();
        with.Documents.Closed += StopLinting;
        with.Documents.Saved += LintSaved;
        with.Documents.AddDiagnostics(of => lintFound.GetValueOrDefault(of));
        with.Documents.AddDiagnostics(CheckDiagnosticsOf);
        with.Documents.AddCompletions(ServerCompletions);
        with.Documents.AddHovers(ServerHover);
        with.Documents.AddSignatures(ServerSignature);
        AddServerCommands();
        AddHierarchyCommands();
        with.Commands.Add("Run/check", with.Strings.Said("languages.python_interpreter"), SelectPythonInterpreter, icon: "terminal")
            .IsVisible = () => HexDebugging.IsPython(context.Documents.Current.Path);
        with.Commands.Add("Run/check", with.Strings.Said("languages.python_create"), CreatePythonEnvironment, icon: "add")
            .IsVisible = () => context.Workspace.Roots.Count > 0 || HexDebugging.IsPython(context.Documents.Current.Path);

        // What changes on the disk in the folders the servers were started in, for what isn't open in them
        // and in the folders of those that stopped for want of a project, where one being made starts them again
        with.Workspace.WatchToo(() => LanguageServers.Running.Where(server => server.Failure is null
            || (ServerEntry(server.Name) is { } entry && !HasWhatItNeeds(entry, server.RootDirectory))).Select(server => server.RootDirectory));
        with.Workspace.FilesChanged += ServerFilesChanged;
        with.Workspace.Deleting += StopServersUnder;

        // What was found of the servers looked for again as the settings open, in case something was installed since
        // One row, the Language Servers window opened from it; what was here (a row a server, the form that adds one) is there
        with.Settings.AddSource(() => new ServerSource(this), SERVER_SECTION);
    }

    /// <summary>The name of the server linting a document, null for none.</summary>
    internal string? LinterOf(HexDocument of) => (mergeResults.GetValueOrDefault(of)?.Server ?? linters.GetValueOrDefault(of))?.Name;

    /// <summary>Whether a document's server is still starting, there and not ready yet and not fallen over, for the status bar's spinner.</summary>
    internal bool Starting(HexDocument of) =>
        (mergeResults.GetValueOrDefault(of)?.Server ?? linters.GetValueOrDefault(of)) is { IsReady: false, Failure: null };

    /// <summary>
    /// The program linting a document as somebody knows it, serve-d, csharp-ls, null for none. Its name in
    /// language_servers.hor was what the status bar said, "D, d".
    /// </summary>
    internal string? ServerShownOf(HexDocument of) =>
        LinterOf(of) is { } name ? Path.GetFileNameWithoutExtension(ServerEntry(name) is { } entry ? CommandOf(entry) : name)
            + (ServerStoppedFor(of) ? " " + context.Strings.Said("languages.stopped") : string.Empty) : null;

    // What language_servers.hor says, read the first time a server is wanted, nothing when it can't be read
    private List<HexServerEntry> serverEntries = [];

    // The settings, where the servers are among them
    private HexSettings settings => context.Settings.Values;

    /// <summary>Opens a file of another language in its language server, when there is one for it on this machine.</summary>
    private void StartLinting(HexDocument of)
    {
        // A diff is no file of the language, its server never hears of it
        if (of.DiffOf is not null)
            return;

        // Where it is now, so a move of it is noticed (FollowMovedFiles)
        knownAt[of] = of.Path;

        // Cached library and debugger views are read-only, outside the workspace's language-server documents.
        if (of.Path is { } cached && (PlatformPaths.IsUnder(cached, DecompiledFolder) || HexDebugging.IsDisassemblyPath(cached) || HexDebugging.IsMemoryPath(cached) || HexDebugging.IsDebuggerSourcePath(cached)))
        {
            of.Editor.ReadOnly = true;
            return;
        }

        CheckSoon(of, 0.0f);
        if (of.Path is not { } path || of.Editor.Highlighter is null || ReferenceEquals(of.Editor.Highlighter, CodeLanguages.Hidl))
            return;

        // A notebook's JSON is nobody's to write by hand (it's shown as its cells, and mostly pictures in base64), the JSON
        // server only ever came up to say it wasn't installed
        if (path.EndsWith(".ipynb", StringComparison.OrdinalIgnoreCase))
            return;

        if (!serversRead)
            ReadLanguageServers();

        string root = ServerRootFor(path);
        string serverPath = ServerPathFor(of, path);
        var registration = LanguageServers.RegistrationFor(serverPath);
        if (UsesClangd(registration) && CMakeProject.RootOf(path, context.Workspace.Roots) is { } nativeRoot) root = nativeRoot;
        string? solution = SolutionFor(of, root);
        if (LanguageServers.For(serverPath, root, solution, ClangdArguments(registration, root), PythonServerSettings(registration, path, root)) is not { } server)
        {
            SayIfMissing(serverPath);
            return;
        }

        server.Woken ??= WakeForLinting;

        // What changes in its folder is said to it, and a project changing there starts it again, workspace or not
        context.Workspace.Rewatch();
        linters[of] = server;
        lintSolutions[of] = solution;
        ServersChanged++;
        server.Open(path, of.Editor.Document.CopyLines());
        Console.WriteLine($"[Hex] {Path.GetFileName(path)} is linted by {server.Name}, started in {root}.");

        // A list waiting on a server that went (started again for a project, the file moved) is asked of this one
        if (of.Editor.CompletionOpen)
            of.Editor.Complete(of.Editor.CompletionTyped);
    }

    // The server's reading thread has something, the window's thread wakes for it
    private void WakeForLinting() => context.Wake();

    /// <summary>
    /// The path a file's server is picked by, a backup's suffix off (Foo.cs.orig goes to C#'s), and for a file set to a
    /// language by hand or by an association, one with an extension that language's server is registered for. The file
    /// itself is still opened in the server by its own path.
    /// </summary>
    private string ServerPathFor(HexDocument of, string path)
    {
        string bare = CodeLanguages.WithoutBackupSuffix(path);
        if (of.Editor.Highlighter is null)
            return bare;

        // A server of the file's own extension is the one, whatever it's coloured as. One coloured as markdown went to
        // marksman instead of the server it was registered with
        if (LanguageServers.RegistrationFor(bare) is not null)
            return bare;

        if (!serversRead)
            ReadLanguageServers();

        string id = CodeLanguages.LanguageIdOf(of.Editor.Highlighter);
        string extension = Path.GetExtension(bare);
        // A file coloured as JavaScript goes to the TypeScript server as a .js, which it reads as JavaScript, not as a .ts
        if (serverEntries.Find(entry => entry.Reads(id)) is { } wanted && wanted.ExtensionFor(id) is { } wantedExtension
            && !wanted.Extensions.Any(known => known.Equals(extension, StringComparison.OrdinalIgnoreCase)))
            return Path.ChangeExtension(bare, wantedExtension);
        return bare;
    }

    /// <summary>
    /// A file's language was changed (Change Language Mode, an association), its old server forgets it and the new
    /// language's hears of it with its own language id, when there is one.
    /// </summary>
    internal void LanguageChanged(HexDocument of)
    {
        StopLinting(of);
        StartLinting(of);
        ServersChanged++;
    }

    /// <summary>A file of another language was typed into, its server hears a moment after the typing stops.</summary>
    private void LintChanged(HexDocument changed)
    {
        if (changed.DiffOf is not null || changed.Editor.ReadOnly)
            return;

        CheckSoon(changed);
        CheckOthersSoon(changed);
        if (linters.ContainsKey(changed))
            lintIn[changed] = LINT_DELAY;
    }

    /// <summary>
    /// A file of another language was saved, its server told so, with what was typed since it last heard first. Some look
    /// the whole of a file over only then, serve-d builds it with dub, and never heard it was.
    /// </summary>
    private void LintSaved(HexDocument saved)
    {
        CheckSoon(saved, 0.0f);
        if (!linters.TryGetValue(saved, out LanguageServer? server) || saved.Path is not { } path)
            return;

        if (lintIn.Remove(saved))
            server.Change(path, saved.Editor.Document.CopyLines());
        server.Saved(path);
    }

    /// <summary>A file of another language was closed, its server is told and forgets it.</summary>
    private void StopLinting(HexDocument closed)
    {
        StopMergeResult(closed);
        lintSolutions.Remove(closed);

        // By the path the server was told of it under, which after Save As or a rename isn't the one it has now: closing
        // the new path left the old one open at the server for good
        knownAt.Remove(closed, out string? known);
        if (linters.Remove(closed, out LanguageServer? server) && (known ?? closed.Path) is { } path)
        {
            server.Close(path);
            server.ForgetSource(path);
        }

        lintIn.Remove(closed);
        lintFound.Remove(closed);
        ForgetCheck(closed);
        ForgetServerCompletions(closed);

        // Nothing kept of it, a closed 60,000 line file stayed alive with its whole editor through the last hover and
        // the scratch list of what was due
        dueNow.Remove(closed);
        if (hovered.Request?.Of == closed)
            hovered = default;
        if (hovering?.Of == closed)
        {
            hovering = null;
            hoverRequestNumber++;
        }
        if (signed.Request?.Of == closed)
            signed = default;
        if (selectionHistory?.Document == closed)
            selectionHistory = null;
        if (signing?.Of == closed)
        {
            signing = null;
            signatureRequestNumber++;
        }
    }

    // The documents waiting on a lint or a check, gathered into the same list every tick they're counted down, the
    // waits change as they're gone through
    private readonly List<HexDocument> dueNow = [];

    // Where every open document was when its server (or nobody) was told of it, null for one with no file
    private readonly Dictionary<HexDocument, string?> knownAt = [];
    private readonly List<HexDocument> movedNow = [];

    /// <summary>Where the servers have a document as being, for the tests. Null for one they know nothing of or with no file.</summary>
    internal string? KnownPath(HexDocument of) => knownAt.GetValueOrDefault(of);

    /// <summary>
    /// A document whose file is somewhere else than it was (Save As, a rename or a move in the explorer, its folder
    /// renamed, its file deleted) is closed at its server under the old path and opened under the new one, by whichever
    /// server the new name is for. Nothing told the servers: after Save As the old file stayed open there, every change
    /// was sent for a path the server had never been given and dropped, and the problems under the code stopped.
    /// </summary>
    private void FollowMovedFiles()
    {
        foreach (var (open, was) in knownAt)
        {
            if (!string.Equals(open.Path, was, StringComparison.Ordinal))
                movedNow.Add(open);
        }

        if (movedNow.Count == 0)
            return;

        foreach (HexDocument moved in movedNow)
        {
            StopLinting(moved);
            StartLinting(moved);
        }

        movedNow.Clear();
    }

    /// <summary>Every tick, the changes that are due go to their servers and what the servers said is taken in.</summary>
    internal void Update(float dt)
    {
        if (knownAt.Count > 0)
            FollowMovedFiles();

        if (lintIn.Count > 0)
        {
            dueNow.Clear();
            dueNow.AddRange(lintIn.Keys);
            foreach (HexDocument due in dueNow)
            {
                if ((lintIn[due] -= dt) > 0.0f)
                    continue;

                lintIn.Remove(due);
                if (linters.TryGetValue(due, out LanguageServer? server) && due.Path is { } path)
                {
                    server.Change(path, due.Editor.Document.CopyLines());
                    agentSent[Path.GetFullPath(path)] = System.Environment.TickCount64;
                }
            }

            dueNow.Clear();
        }

        if (reloadIn.Count > 0)
        {
            reloadDue.Clear();
            reloadDue.AddRange(reloadIn.Keys);
            for (int i = 0; i < reloadDue.Count; i++)
            {
                HexServerEntry due = reloadDue[i];
                if ((reloadIn[due] -= dt) > 0.0f)
                    continue;

                reloadIn.Remove(due);
                context.Notices.Note(context.Strings.Said("languages.server_restarted", ("command", due.Command)));
                RestartServer(due);
            }
            reloadDue.Clear();
        }

        IReadOnlyList<LanguageServer> servers = LanguageServers.Running;
        for (int i = 0; i < servers.Count; i++)
        {
            LanguageServer server = servers[i];
            if (server.Failure is { } failure && !failed.TryGetValue(server, out _))
            {
                failed.Add(server, failedMarker);
                stoppedNow.Add((server, failure));
            }

            TakeTalk(server);

            while (server.TryTake(out string path, out IReadOnlyList<UICodeDiagnostic> found))
            {
                WarmHeard(server);
                string full = Path.GetFullPath(path);
                if (notebookShadows.Count > 0 && NotebookFound(server, full, found))
                    continue;
                HexDocument? of = context.Documents.Find(full);
                bool linted = of is not null && linters.TryGetValue(of, out LanguageServer? current) && ReferenceEquals(current, server);
                AgentHeard(server, full, found, linted);
                if (!linted || of is null)
                    continue;

                lintFound[of] = found;
                ServerSaid?.Invoke(of, found);
                context.Documents.DiagnosticsChanged(of);
                Console.WriteLine($"[Hex] {server.Name} has {found.Count} things to say about {Path.GetFileName(path)}.");
            }
        }

        UpdateMergeResults(dt);
        UpdateChecks(dt);
        UpdateAnswers();
        UpdateWarm();
        UpdateLightbulb();
        UpdateDocumentHighlights();
        ServersStopped();
        AskNext();
        UpdateServerCompletions();
        if (notebookShadows.Count > 0)
            UpdateNotebooks(dt);
        if (agentFiles.Count > 0)
            UpdateAgentFiles(dt);
        UpdateInstallStatus();
    }
}
