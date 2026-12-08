using System.Diagnostics;
using System.Numerics;

using Hex.Core.Modules;
using Hex.Shell;

using Horizon.Core.Threading;
using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Scripting;

namespace Hex.Dawn;

// The scene as what the parts of the editor with a class of their own are handed (DawnContext). Each of these is the
// scene's own doing passed on, what's new is the events and the sources the parts add, which the rest of the scene
// raises and asks at the moments it used to call into them by name.
internal sealed partial class DawnScene : IDocuments, IWorkspace, INotices, IWork, IWindows, ISettingsHost, ITerminals, IPanels, IStrings, IEditorWindow, IAgents
{
    private DawnContext? context;

    // The parts with a class of their own, made with the context
    private HexLanguages languages = null!;
    private HexTasks tasks = null!;
    private HexDebugging debugger = null!;
    private HexTestExplorer testExplorer = null!;
    private HexTerminalFiles terminalFiles = null!;
    private HexExtensions extensions = null!;
    private HexRunning running = null!;
    private IHexDesignerService? designer;
    private HexCodeEditing codeEditing = null!;
    private HexExplorer explorer = null!;
    private HexGit git = null!;

    /// <summary>What a part of the editor is made with.</summary>
    private DawnContext Context => context ??= new DawnContext(this, this, this, this, this, this, this, this, this, this, this, commands, options,
        () => Engine.WindowManager.Wake(), () => Engine.WindowManager.RequestFrames(), () => Engine.Input.Keyboard, () => compositor.Focus is not null);

    /* The documents */

    private Action<HexDocument>? documentOpened, documentEdited, documentClosed, documentSaved;
    private readonly List<Func<HexDocument, IReadOnlyList<UICodeDiagnostic>?>> diagnosticSources = [];

    IReadOnlyList<HexDocument> IDocuments.All => documents;
    bool IDocuments.Open(string path) => Open(path);

    HexDocument IDocuments.Current => document;
    void IDocuments.OpenAt(string path, int line, int column) => OpenAt(path, line, column);

    void IDocuments.SaveAll(Func<HexDocument, bool> which)
    {
        HexDocument was = document;
        foreach (HexDocument open in documents.ToList())
        {
            if (which(open))
            {
                Show(open);
                Save();
            }
        }

        if (documents.Contains(was))
            Show(was);
    }

    HexDocument? IDocuments.OpenBehind(string path)
    {
        string full = Path.GetFullPath(path);
        if (OpenDocument(full) is { } open)
            return open;
        if (!File.Exists(full))
            return null;

        // As it is on the disk, line endings and all, the editor keeps them and its save writes them back the same
        OpenText(full, File.ReadAllText(full), show: false);
        return OpenDocument(full);
    }

    void IDocuments.Rewrite(HexDocument of, string text) => Rewrite(of, text);

    bool IDocuments.Rewrite(HexDocument of, IReadOnlyList<UITextEdit> edits)
    {
        if (!of.Editor.Document.ApplyEdits(edits)) return false;
        if (of != document)
        {
            of.Modified = of.Editor.Text != of.SavedCode;
            tabsDirty = true;
        }
        return true;
    }

    /// <summary>A document's text replaced as one step to undo, its tab saying it has changes when it isn't the one on screen.</summary>
    private void Rewrite(HexDocument of, string text)
    {
        of.Editor.Document.Replace(text);
        if (of != document)
        {
            of.Modified = of.Editor.Text != of.SavedCode;
            tabsDirty = true;
        }
    }

    HexDocument? IDocuments.Find(string path) => OpenDocument(path);
    bool IDocuments.HasChanges(HexDocument of) => HasChanges(of);

    /// <summary>The document open in Hex for a file, null if it isn't open.</summary>
    private HexDocument? OpenDocument(string path) =>
        documents.Find(open => open.Path is { } at && PlatformPaths.Same(at, path));

    event Action<HexDocument> IDocuments.Opened { add => documentOpened += value; remove => documentOpened -= value; }
    event Action<HexDocument> IDocuments.Saved { add => documentSaved += value; remove => documentSaved -= value; }
    event Action<HexDocument> IDocuments.Edited { add => documentEdited += value; remove => documentEdited -= value; }
    event Action<HexDocument> IDocuments.Closed { add => documentClosed += value; remove => documentClosed -= value; }

    void IDocuments.AddDiagnostics(Func<HexDocument, IReadOnlyList<UICodeDiagnostic>?> source) => diagnosticSources.Add(source);
    void IDocuments.DiagnosticsChanged(HexDocument of) => ShowDiagnostics(of);
    void IDocuments.AddCompletions(HexCompletionSource source) => codeEditing.completionSources.Add(source);
    void IDocuments.AddHovers(Func<HexDocument, CodeEditor, UITextPosition, string?> source, bool first) =>
        codeEditing.hoverSources.Insert(first ? 0 : codeEditing.hoverSources.Count, source);
    void IDocuments.AddSignatures(Func<HexDocument, string, int, UISignature?> source) => codeEditing.signatureSources.Add(source);

    /* The workspace */

    private readonly List<Func<IEnumerable<string>>> watchedToo = [];
    private Action<IReadOnlyList<(string Path, LanguageServerFileChange Change)>>? filesChanged;

    IReadOnlyList<string> IWorkspace.Folders => explorer.workspace.Folders;
    IReadOnlyList<string> IWorkspace.Roots => KeptRoots();
    string? IWorkspace.File => explorer.workspace.FilePath;

    HexRunTarget? IWorkspace.RunTarget
    {
        get => explorer.workspace.RunTarget;
        set
        {
            explorer.workspace.RunTarget = value;
            explorer.KeepWorkspace();
        }
    }

    IReadOnlyList<string> IWorkspace.WatchExpressions => explorer.workspace.Watches;
    void IWorkspace.KeepWatchExpressions(IReadOnlyList<string> expressions)
    {
        explorer.workspace.Watches.Clear();
        explorer.workspace.Watches.AddRange(expressions);
        explorer.KeepWorkspace();
    }

    string IWorkspace.Configuration => explorer.workspace.Configuration;

    string? IWorkspace.Solution => explorer.workspace.Solution ?? Hex.Core.Projects.DotnetSolutionTree.OnlySolutionIn(explorer.workspace.Folders);

    string? IWorkspace.LaunchProfileOf(string project) => explorer.workspace.LaunchProfiles.GetValueOrDefault(Path.GetFullPath(project));

    void IWorkspace.PickLaunchProfile(string project, string? profile)
    {
        if (profile is null)
            explorer.workspace.LaunchProfiles.Remove(Path.GetFullPath(project));
        else
            explorer.workspace.LaunchProfiles[Path.GetFullPath(project)] = profile;
        explorer.KeepWorkspace();
        ShowRunTarget();
    }

    string IWorkspace.Relative(string path) => Relative(path);
    void IWorkspace.WatchToo(Func<IEnumerable<string>> folders) => watchedToo.Add(folders);
    void IWorkspace.Rewatch() => WatchFolders();
    event Action<IReadOnlyList<(string Path, LanguageServerFileChange Change)>> IWorkspace.FilesChanged { add => filesChanged += value; remove => filesChanged -= value; }
    event Action<string> IWorkspace.Deleting { add => explorer.Deleting += value; remove => explorer.Deleting -= value; }

    /// <summary>Watches the folders of the workspace (for the explorer) and the ones the parts of the editor want watched too, and nothing else.</summary>
    private void WatchFolders() =>
        folders.Watch(explorer.workspace.Folders.Concat(watchedToo.SelectMany(more => more())).Where(Directory.Exists).Distinct(PlatformPaths.Comparer));

    /// <summary>Every tick, what changed on the disk in the folders that are watched said to whoever wants to know.</summary>
    private void UpdateFileChanges()
    {
        if (filesChanged is not null && folders.TakeFileChanges() is { Count: > 0 } changes)
            filesChanged(changes);
    }

    /* Saying things, and work */

    void INotices.Say(string message, bool error) => Say(message, error);
    void INotices.Note(string text, bool error) => Note(text, error);
    UINotification INotices.Notify(string message, bool error, params (string Label, Action Pressed)[] actions) => Notify(message, error, actions);

    // What work does when it's done is done as whoever started it, an agent's tests ending in a broken build stay quiet
    WorkItem IWork.Start(string key, string title, Func<WorkContext, Task> what, Action<WorkItem>? done, bool seen, bool cancellable) =>
        StartWork(key, title, what, HexPanelReveal.Keep(done), seen, cancellable);
    WorkItem IWork.Start(string key, string title, Action<WorkContext> what, Action<WorkItem>? done, bool seen, bool cancellable) =>
        StartWork(key, title, what, HexPanelReveal.Keep(done), seen, cancellable);
    void IWork.Renew(WorkItem item) => RenewWork(item);
    WorkItem? IWork.Find(string key) => work.Find(key);

    /* The little windows */

    WindowPanel IWindows.ShowText(string title, string markdown, float height) => ShowText(title, markdown, height);
    void IWindows.OpenSettings(string? section) => OpenSettings(section);
    void IWindows.OpenInBrowser(string url) => OpenInBrowser(url);
    void IWindows.ChooseFile(string title, string folder, (string Name, string Pattern)[] filter, Action<string> picked)
    {
        if (!options.SelfTest)
        {
            Ask(HexDialogs.OpenFile(title, folder, filter, DialogHost), picked);
            return;
        }

        // Testing itself the path is typed, there's nobody to click through a dialog
        AskText(title, Said("context.file_path"), folder, Said("context.pick"), typed =>
        {
            if (File.Exists(typed.Trim()))
                picked(typed.Trim());
            else
                Say(Said("context.no_file", ("path", typed)), error: true);
        });
    }

    void IWindows.ChooseFolder(Action<string> picked) => explorer.AskFolder(picked);

    void IWindows.Ask(string title, string text, string[] buttons, Action<string> answered, string? risky)
    {
        if (textDialog is { IsOpen: true })
            textDialog.Close();

        // A risky one first is a dialog with it in red at the right end and the keyboard and Escape on the last, the safe
        // one. Given last it was what Escape picked (Keep them, Discard), and Escape threw the changes away
        IEnumerable<string> order = risky is not null && buttons.Contains(risky) ? [risky, .. buttons.Where(label => label != risky)] : buttons;
        textDialog = UIDialog.Show(chrome, title, text, [.. order.Select(label => new DialogChoice(label, () => answered(label), Risky: label == risky))]);
    }

    void IWindows.Prompt(string title, string text, string value, string button, string placeholder, Action<string> typed, (int From, int To)? selected) =>
        AskText(title, text, value, button, typed, box => box.Placeholder = placeholder, selected);

    void IWindows.PromptLines(string title, string text, string value, string button, string language, Func<string, (string Text, bool Warning)>? note, Action<string> typed) =>
        AskLines(title, text, value, button, language, note, typed);

    void IWindows.PromptExpression(string title, string text, string value, string button, string language, Action<CodeEditor> prepare, Action<string> typed) =>
        AskLines(title, text, value, button, language, null, typed, box =>
        {
            box.Size = new(620.0f, 70.0f);
            box.WordWrap = false;
            box.OnEnter = box.OnControlEnter;
            box.Document.SelectAll();
            prepare(box);
        });

    void IWindows.Menu(Menu menu) => contextMenu = ContextMenu.ShowAt(chrome, compositor.Pointer.Position, menu);
    void IWindows.MenuAt(Menu menu, Vector2 at) => contextMenu = ContextMenu.ShowAt(chrome, at, menu);
    string IWindows.BrowseFolder
    {
        get => browseDirectory;
        set => browseDirectory = value;
    }

    UIDialogHost IWindows.DialogHost => DialogHost;
    void IWindows.Pick(Task<string?> asked, Action<string> picked) => Ask(asked, picked);
    void IWindows.Choose(string title, string message, List<(string Text, Action Picked)> choices) => ChooseFrom(title, message, choices);

    /// <summary>A page in the browser the system has.</summary>
    private void OpenInBrowser(string url)
    {
        try
        {
            Process.Start(new ProcessStartInfo(url) { UseShellExecute = true });
        }
        catch (Exception e)
        {
            Say(Said("context.url_failed", ("url", url), ("reason", e.Message)), error: true);
        }
    }

    /* The settings */

    // What the parts add to the settings window, made each time it opens
    private readonly List<(Func<ISettingsSource> Source, string? Section, Func<UIComponent>? Panel, Action? Opened, Action? Closed)> settingSources = [];

    HexSettings ISettingsHost.Values => settings;
    void ISettingsHost.Save() => SaveSettings();
    void ISettingsHost.AddSource(Func<ISettingsSource> source, string? section, Func<UIComponent>? panel, Action? opened, Action? closed) =>
        settingSources.Add((source, section, panel, opened, closed));
    void ISettingsHost.Refresh(string key) => SettingsPage?.Refresh(key);

    /* The terminal page */

    TerminalHost ITerminals.Host => terminals;

    string ITerminals.UsualProfileId => terminals.UsualProfile?.Id ?? string.Empty;

    // The self test never starts a Dusk of its own, it says what it would have started it with
    internal (string Folder, string CommandLine)? DuskAsked { get; private set; }

    void ITerminals.RunInDusk(string folder, string commandLine)
    {
        if (options.SelfTest)
        {
            DuskAsked = (folder, commandLine);
            return;
        }

        if (!HexModes.StartDusk(folder, terminals.UsualProfile?.Id, commandLine))
            Say(Said("tasks.no_dusk"), error: true);
    }

    void ITerminals.RunInTab(string key, string title, string folder, string commandLine, Action<int, string>? finished, string? shell)
    {
        // The code keeps the keyboard, the way a task's terminal doesn't take it in VS Code. The build took it and what was
        // typed next (Ctrl+G and a line) went to the shell. A list of the side does too, Run All from the Test Explorer
        // left the keyboard in the tests' terminal
        UIComponent? had = compositor.Focus;

        // What it ends in is done as whoever ran it, a task an agent ran that fails doesn't bring the problems up either
        finished = HexPanelReveal.Keep(finished);
        try
        {
            StartInTab(key, title, folder, commandLine, finished, shell);
        }
        finally
        {
            // An agent's run leaves the keyboard wherever it was, whatever that is
            if (HexPanelReveal.Quiet)
            {
                if (compositor.Focus != had)
                    compositor.Focus = had;
            }
            else if (had is CodeEditor { Module: not null } or TreeView { Module: not null, Visible: true })
                had.Focus();
        }
    }

    private void StartInTab(string key, string title, string folder, string commandLine, Action<int, string>? finished, string? shell)
    {
        ShowPanel(CONSOLE_PAGE);
        string line = commandLine + "\r";

        TerminalTab? tab = terminalPanel.Tabs.FirstOrDefault(open => open.Tag is string was && was == key);
        if (finished is not null && PrepareTerminalTask(tab, key, title, folder, commandLine, finished, shell))
            return;

        if (tab?.Views.FirstOrDefault() is { IsRunning: true } view)
        {
            // An agent's goes on in its tab behind the one that's up
            if (!HexPanelReveal.Quiet)
            {
                terminalPanel.Select(tab);
                terminalPanel.FocusPane(view);
            }
            view.Send(line);
            WatchTask(view, finished);
            return;
        }

        if (tab is not null)
            terminalPanel.CloseTab(tab);
        tab = OpenTerminalTab((shell is { Length: > 0 } ? terminals.ProfileCalled(shell) : null) ?? terminals.UsualProfile, folder);
        tab.Tag = key;
        tab.Renamed = title;
        if (tab.Views.FirstOrDefault() is { } made)
        {
            made.SendWhenReady(line);
            WatchTask(made, finished);
        }
    }

    bool ITerminals.TabRunning(string key) => TaskViewOf(key) is not null;

    void ITerminals.InterruptTab(string key) => TaskViewOf(key)?.Send("");

    // The pane of a tab a task was run in while what it ran is still going, null once it's done or the tab is gone
    private TerminalView? TaskViewOf(string key) =>
        terminalPanel.Tabs.FirstOrDefault(open => open.Tag is string was && was == key)?.Views.FirstOrDefault() is { IsRunning: true } view
        && taskWatches.Any(watch => watch.View == view) ? view : null;

    int ITerminals.TerminalErrors => terminalProblems.Count(problem => !problem.Warning);
    void ITerminals.AddProblem(string path, int line, int column, string message, bool warning) => AddTerminalProblem(path, line, Math.Max(1, column), message, warning);
    void ITerminals.ClearProblems() => ClearTerminalProblems();

    /* The side bar and the panel */

    // The views of the side bar the parts fill, by the view
    private readonly Dictionary<HexSide, (string Title, Func<List<UITreeItem>> Rows)> sideViews = [];

    void IPanels.AddSide(HexSide side, string title, Func<List<UITreeItem>> rows) => sideViews[side] = (title, rows);

    void IPanels.ShowSide(HexSide side)
    {
        ShowLeftPanel(true);
        Side = side;

        // Debugging shows its side as it stops at a breakpoint, the keyboard stays in the code for that
        if (side != HexSide.Debug)
            FocusSideList();
    }

    bool IPanels.Showing(HexSide side) => Side == side;

    void IPanels.RefreshSide(HexSide side)
    {
        if (Side == side)
            treeDirty = true;
    }

    void IPanels.RefreshRows() => sideTree.Refresh();
    private (HexSide Side, string Id)? sideRevealRow;
    void IPanels.RevealSideRow(string id)
    {
        sideRevealRow = (Side, id);
        treeDirty = true;
    }

    private void RevealRequestedSideRow()
    {
        if (sideRevealRow is not {} wanted) return;
        sideRevealRow = null;
        if (wanted.Side != Side) return;
        for (int index = 0; index < sideTree.VisibleCount; index++)
        {
            var row = sideTree.VisibleAt(index);
            if (row.Tag is not SideTag { Id: {} id } || id != wanted.Id) continue;
            sideTree.Reveal(row);
            return;
        }
    }
    void IPanels.AddSideHead(HexSide side, UIComponent head) => AddSideHead(side, head);
    UITreeItem? IPanels.FocusedSideRow => compositor.Focus == sideTree && sideTree.Visible ? sideTree.Selected : null;
    void IPanels.ShowOutput() => ShowPanel(OUTPUT_PAGE);
    void IPanels.ShowProblems() => ShowPanel(PROBLEMS_PAGE);
    void IPanels.ShowTerminals() => ShowPanel(CONSOLE_PAGE);
    bool IPanels.TerminalsShown => PanelOpen && bottom.Selected == CONSOLE_PAGE;
    Vector4 IPanels.Warning => WarningColor;
    void IPanels.RefreshProblems() => problemsDirty = true;
    void IPanels.AddProblems(Func<IReadOnlyList<HexProblem>> source) => problemSources.Add(source);

    bool IPanels.SideBarShown
    {
        get => left.Shown;
        set
        {
            if (left.Shown != value)
                ToggleSideBar();
        }
    }

    bool IPanels.PropertiesShown
    {
        get => right.Shown;
        set
        {
            if (right.Shown != value)
                ToggleProperties();
        }
    }
    Vector4 IPanels.Dim => DimColor;
    Vector4 IPanels.Error => ErrorColor;

    /// <summary>A view of the side bar a part fills, its rows made again. False when no part fills the one it's on.</summary>
    private bool RebuildSideView()
    {
        if (!sideViews.TryGetValue(Side, out var view))
            return false;

        UseSideTree(true);
        treeTitle.Text = view.Title;
        sideTree.Items = view.Rows();
        PutBackSidePlace();
        return true;
    }

    /* Hex's texts */

    string IStrings.Said(string key, params (string Name, string Value)[] filled) => Said(key, filled);

    /* The editor's window */

    Hex.Shell.HexFace IEditorWindow.Face => Face;
    HexSurfaceContext IEditorWindow.SurfaceContext => SurfaceContext;
    bool IEditorWindow.InDawn => InDawn;
    bool IEditorWindow.InDawnDesigner => InDawnDesigner;
    bool IEditorWindow.InDawnCode => InDawnCode;
    bool IEditorWindow.InDawnPicture => InDawnPicture;
    bool IEditorWindow.InDawnNotebook => InDawnNotebook;
    UILayout IEditorWindow.Layout => layout;
    UIModule IEditorWindow.Chrome => chrome;
    UICompositor IEditorWindow.Compositor => compositor;
    CodeEditor IEditorWindow.Code => code;
    void IEditorWindow.SwitchView(HexView view) => SwitchView(view);
    void IEditorWindow.RefreshRight() => inspectorDirty = true;
    void IEditorWindow.Grip(UIComponent panel, UIResize edge, bool left) => SideGrip(panel, edge, left);
    void IEditorWindow.Dress(WindowPanel window) => DressWindow(window);
    Label IEditorWindow.Hint(UIComponent into, string text) => Hint(into, text);
    List<OutlineEntry> IEditorWindow.Outline() => OutlineHere();

    UICompositor IEditorWindow.Stage => stage;
    void IEditorWindow.UseSideTree(bool on) => UseSideTree(on);
    StatusItem IEditorWindow.Coordinates => coordsItem;

    bool IEditorWindow.Browsing
    {
        get => browsing;
        set => browsing = value;
    }

    bool IEditorWindow.this[DawnParts part]
    {
        get => part switch { DawnParts.Tabs => tabsDirty, DawnParts.Tree => treeDirty, DawnParts.Right => inspectorDirty, _ => codeDirty };
        set
        {
            switch (part)
            {
                case DawnParts.Tabs: tabsDirty = value; break;
                case DawnParts.Tree: treeDirty = value; break;
                case DawnParts.Right: inspectorDirty = value; break;
                default: codeDirty = value; break;
            }
        }
    }

    void IEditorWindow.ShowDeclaration(string name) => ShowDeclaration(name);
    void IEditorWindow.GoToKey(string key) => codeEditing.GoToKey(key);
    bool IEditorWindow.CloseTopWindow() => CloseTopWindow();
    Horizon.Input.Mouse IEditorWindow.Mouse => Engine.Input.Mouse;

    HexValues? IEditorWindow.LastRun => running.LastRunOf == document ? running.LastRun : null;
    void IEditorWindow.ShowResults(string title, List<HexResult> found) => ShowResults(title, found);
    void IEditorWindow.ShowResultsTree(string title, List<UITreeItem> rows) => ShowResultsTree(title, rows);
    void IEditorWindow.RefreshResultsTree() => RefreshResultsTree();

    void IEditorWindow.AddCodeMenu(Menu menu)
    {
        if (HexModules.IsEnabled(HexModuleId.LocalAi))
            AddAiEditMenu(menu);
        if (HexModules.IsEnabled(HexModuleId.Agentic))
            AddAgentMenu(menu);
        AddConflictMenu(menu);
        AddLinkTalkMenu(menu);
        menu.Add(Said("context.run_file"), running.RunCode, "F5", "play").IsVisible = () => document.IsText;
        menu.Add(Said("context.apply_code"), ApplyCode, "Ctrl+Enter", "export").IsVisible = () => !document.IsText;
        menu.Add(Said("context.command_palette"), CommandPalette, "Ctrl+Shift+P", "symbol-misc");
    }

    void IWork.InBackground<T>(string doing, Func<T> what, Action<T> done, bool quiet) => InBackground(doing, what, done, quiet);

    HexSide IEditorWindow.HomeSide => HomeSide;
    void IEditorWindow.ClearResults() => results = null;

    void IEditorWindow.ShowName()
    {
        nameBox.Text = document.Name;
        tabsDirty = true;
    }
}
