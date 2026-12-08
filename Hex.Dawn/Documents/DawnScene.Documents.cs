using System.Numerics;
using System.Text;

using Horizon.Engine;
using Horizon.HIDL.Runtime;
using Horizon.Rendering;
using Horizon.UI;
using Horizon.UI.Components;

using Key = Horizon.Input.Key;

namespace Hex.Dawn;

// Making, opening, saving and closing layouts. Windows asks where, the editor testing itself (which can't click in a dialog of Windows) uses the list on the left to open and its workspace to save.
internal sealed partial class DawnScene
{
    // Whether the stage is showing its layouts in the font of the editor, which it does for the editor's own
    private bool stagePlain;

    // A dialog of Windows that is open, and what to do with the file that is picked in it
    private Task<string?>? dialog;
    private Action<string>? dialogPicked;

    /* Documents */

    private HexDocument NewDocument()
    {
        string name = "layout";
        for (int number = 2; documents.Exists(other => other.Name == name); number++)
            name = $"layout{number}";

        var created = new HexDocument(name, stage.CreateModule()) { FallbackDirectory = browseDirectory };
        PrepareEditor(created);

        // Laid out as if the canvas were the screen it is made for, and kept inside of it
        created.Module.Viewport = HexDesignerDefaults.DesignScreen;
        created.Module.Clip = HexDesignerDefaults.DesignScreen;

        // An empty layout that nobody has touched has nothing to save
        created.SavedCode = created.GenerateCode();
        SetCode(created, created.SavedCode, fresh: true);

        documents.Add(created);
        return created;
    }

    private void Show(HexDocument shown)
    {
        // Selecting or opening any document tab switches back to the editor while keeping the Horizon preview running in the background.
        horizonPreview?.ShowPreview(false);

        // Whatever was being done to the layout that is put away is a step back in it, not in the next one
        if (designer is { RecordPending: true } && document is not null)
            document.Record();
        if (designer is not null)
            designer.RecordPending = false;

        HexDocument? was = document;
        document = shown;
        if (was is not null)
            SplitFollows(was, shown);

        // The editor's own layouts are made for the skin of the editor, everything else for the one games have
        bool plain = shown.Path is { } path && SameDirectory(path, EDITOR_LAYOUT);
        if (plain != stagePlain)
        {
            stagePlain = plain;

            if (plain)
                stage.SetSkin(TOOL_SKIN_DIRECTORY, TOOL_SKIN);
            else
                stage.FollowSkins();
        }

        // Localisation is one language for the whole program, so the one of the file on screen is loaded every time it
        // comes up. Only on opening, the last file opened won, and with a game's layout and one of Hex's own open
        // (which the restore at start does) the game's layout was looked up in Hex's texts and every key came out bare
        if (shown.Path is { } shownPath)
            UseLanguagesNear(shownPath, announce: false);

        // Only the layout that is being worked on is on screen
        foreach (var other in documents)
            other.Module.Enabled = other == shown;

        nameBox.Text = shown.Name;
        designer?.MarkSelection();
        // The explorer of a workspace stays up the way it does in VS Code, the folder of files opened from goes
        // and only that, setting it false on any other view put the outline up over Source Control at every tab clicked
        if (browsing && explorer.workspace.IsEmpty)
            browsing = false;
        running.Forget();

        // Its editor is the one in the code panel (or one of the two side by side), the find bar stays over whichever it is
        PlaceEditors();
        if (was is not null && was != shown)
            ArriveCode(shown);

        ApplyView();
        FoldValuesFor(shown);
        properties?.DocumentShown();
        explorer.KeepWorkspace();
        WatchOpenFiles();
        tabsDirty = treeDirty = inspectorDirty = codeDirty = true;
    }

    // What a nothing (a zero byte) in a file that isn't text is shown as once it's opened anyway, the sign for one
    private const char NOTHING_SHOWN = '\u2400';

    /// <summary>
    /// Opens a file in a tab of its own, a layout in the designer with its code kept as it was written (see
    /// HexDocument.Source), so saving it with nothing changed leaves the file as it was.
    /// </summary>
    /// <returns>Whether it opened, a layout that doesn't build is open as its code and isn't.</returns>
    public bool Open(string path) => Open(path, left: null);

    /// <param name="left">
    /// What leaving a file that isn't text does, for one picked in the Open dialog the dialog again with it picked, so
    /// the next file is a key away. Null to just leave it.
    /// </param>
    private bool Open(string path, Action? left)
    {
        if (!File.Exists(path))
        {
            Say(Said("documents.no_file", ("path", path)), error: true);
            return false;
        }

        // A workspace file is the workspace it describes, the way VS Code opens one
        if (path.EndsWith(HexWorkspace.EXTENSION, StringComparison.OrdinalIgnoreCase))
        {
            explorer.OpenWorkspaceFile(path);
            return !explorer.workspace.IsEmpty;
        }

        // A solution is its projects in the Solution view, the way Visual Studio opens one. Its text is on its row's menu
        if (Hex.Core.Projects.DotnetSolutionTree.IsSolution(path))
            return OpenSolution(path);

        // Somebody who opens the same file twice wants to see it, not have it twice
        if (OpenDocument(path) is { } already)
        {
            Show(already);
            Say(Said("documents.open_already", ("name", already.Name)));
            return true;
        }

        // A picture is shown as the picture it is
        if (IsPicture(path))
            return OpenPicture(path);

        // A file of code that isn't a layout (data, a language, a skin), or any other text, is edited as the text it is.
        // One with nothing in it but bytes is asked about first, opened anyway it's what it says as text, its nothings
        // shown as the sign for one, and saved that way
        string source;
        Encoding encoding;
        try
        {
            (source, encoding) = ReadTextAndEncoding(path);
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            Say(Said("documents.file_not_read", ("name", Path.GetFileName(path)), ("reason", e.Message)), error: true);
            return false;
        }

        if (source.Contains('\0'))
        {
            string name = Path.GetFileName(path);
            // Opening it is the one that can do harm, Enter and Escape both leave it
            UIDialog.Show(chrome, Said("documents.binary_title", ("name", name)), Said("documents.binary_body"),
                new DialogChoice(Said("documents.open_anyway"), () => OpenTextWithEncoding(path, source.Replace('\0', NOTHING_SHOWN), encoding), Risky: true),
                new DialogChoice(Said("documents.leave_it"), left));
            return false;
        }

        // A built-in extension that has the file for its own opens it (a layout in the designer), anything else is its text
        if (FileKindFor(path, source) is { } kind)
            return kind.Open(path, source);

        return OpenTextWithEncoding(path, source, encoding);
    }

    private bool OpenTextWithEncoding(string path, string text, Encoding encoding)
    {
        if (!OpenText(path, text))
            return false;
        if (document.Path is not null && PlatformPaths.Same(document.Path, path))
            document.DiskEncoding = encoding;
        return true;
    }

    /// <summary>Opens a layout in the designer, the designer's way of opening its files (HexDesignerKind).</summary>
    internal bool OpenLayout(string path, string source)
    {
        // Reusing the empty layout the editor starts with saves a tab
        HexDocument target = document.Path is null && !document.Module.Root.Children.Any() ? document : NewDocument();
        target.Name = Path.GetFileNameWithoutExtension(path);
        target.Path = path;

        // A game's layouts name their texts by key, "@main_menu.quit", which reads as the text only with the game's
        // languages loaded. They are next to the layouts, a localisation folder somewhere up the path
        UseLanguagesNear(path);

        // The code is always \n, the file's own line endings are put back as it's saved
        target.CrLf = target.SavedCrLf = source.Contains("\r\n", StringComparison.Ordinal);
        var (success, message) = target.Load(source.Replace("\r\n", "\n"), path);
        Show(target);

        // A layout that doesn't build is opened as the code it is, to be put right there. It was an empty layout with no
        // file, its code nothing of what was in the file
        if (!success)
        {
            Console.WriteLine($"[Hex] '{path}' didn't build as a layout, opened as its code: {message}");
            target.Path = null;
            stage.RemoveModule(target.Module);
            documents.Remove(target);

            // It's open, but not as the layout it says it is, which is what whoever asked (the checks) is told
            OpenTextWithEncoding(path, source, ReadEncodingOf(path));
            if (!documents.Contains(document))
                Show(documents.Count > 0 ? documents[^1] : NewDocument());
            Say(Said("documents.layout_not_built", ("name", Path.GetFileName(path)), ("message", message)), error: true);
            return false;
        }

        Remember(path);
        extensions.Raise("on_open", new StringValue(Path.GetFullPath(path)));
        target.DiskText = source;
        target.DiskEncoding = ReadEncodingOf(path);
        target.SavedCode = target.GenerateCode();
        target.CodeEdited = false;
        SetCode(target, target.SavedCode, fresh: true);

        // Code Hex didn't write is kept as it is, what Hex can't write back (a func, a statement after a declaration) stays
        // in it and the designer edits its changes into it, see HexDocument.Source
        int count = target.Walk().Count();
        Console.WriteLine($"[Hex] Opened '{path}': {count} components, {target.PreviewCount} stand-in items, {(target.KeepsCode ? "its code kept as written" : "written by Hex")}.");

        if (message.Length > 0)
            Say(message, error: true);
        else
            Say(Said("documents.opened", ("name", target.Name), ("count", count.ToString())));

        return true;
    }

    /// <summary>
    /// Helper to test that the code written for a layout builds that same layout. It is loaded into a module
    /// nobody sees and written out again, which has to give the same code.
    /// </summary>
    private bool CheckRoundTrip(HexDocument checkedDocument)
    {
        string written = checkedDocument.GenerateCode();

        var scratch = new HexDocument(checkedDocument.Name, stage.CreateModule());
        scratch.Module.Enabled = false;

        try
        {
            // From where the file is, its templates and the files it includes are looked for next to it
            return scratch.Load(written, checkedDocument.Path).Success && scratch.GenerateCode() == written;
        }
        finally
        {
            stage.RemoveModule(scratch.Module);
        }
    }

    private static bool SameDirectory(string a, string b) =>
        string.Equals(Path.GetDirectoryName(Path.GetFullPath(a)), Path.GetDirectoryName(Path.GetFullPath(b)), PlatformPaths.Comparison);

    /* Opening and saving. Hex's own dialog asks where (UIFileBrowser), the editor testing itself uses the list on
       the left to open and its workspace to save. */

    /// <summary>
    /// Where a dialog of Hex's own goes, over the rest of the editor and coloured as its other windows are, with the
    /// workspace's folders among its places.
    /// </summary>
    private UIDialogHost DialogHost => new(window =>
    {
        DressWindow(window);
        chrome.Root.Add(window);
    }, WorkspaceRoots());

    private void OpenPressed()
    {
        if (options.SelfTest)
        {
            // Testing itself there is no dialog of Windows to ask in, the files of the folder are shown instead, and again goes back
            if (browsing)
            {
                Side = HomeSide;
                return;
            }

            ShowSide(HexSide.Explorer);
            Say(Said("documents.files_of", ("directory", browseDirectory)));
            return;
        }

        // From the folder of the file that's open, where the next one wanted most likely is
        string from = document.Path is { } here && Path.GetDirectoryName(Path.GetFullPath(here)) is { } folder && Directory.Exists(folder) ? folder : browseDirectory;
        OpenFrom(from, string.Empty);
    }

    // Helper method to ask for a file to open in a folder, one of its files picked when it's named
    private void OpenFrom(string folder, string picked)
    {
        Ask(HexDialogs.Open(folder, DialogHost, picked), path =>
        {
            // New layouts are saved to wherever was looked at last
            string inside = Path.GetDirectoryName(Path.GetFullPath(path)) ?? browseDirectory;
            browseDirectory = inside;
            Open(path, () => OpenFrom(inside, Path.GetFileName(path)));
        });
    }

    /// <summary>
    /// Helper method to let go of a closed document everywhere it was remembered as the last one something was worked
    /// out for, then collect what it had once things settle. Any one of them kept the whole editor, its text, rows and
    /// colours alive, and a 30 MB file closed left Hex at a gigabyte and a half.
    /// </summary>
    private void ForgetClosed(HexDocument gone)
    {
        lensSettle.Reset();
        if (inlaysFor.Of == gone) inlaysFor = (null, -1);
        if (foldingFor.Of == gone) ForgetNativeFolding();
        foldingSettle.Reset();
        if (semanticsFor.Of == gone) semanticsFor = (null, -1, 0);
        if (ownSemanticsFor.Of == gone) ownSemanticsFor = (null, -1);
        if (conflictsFor.Of == gone) conflictsFor = (null, -1);
        if (conflictsSaid.Of == gone) conflictsSaid = (null, 0);
        if (branchFor.Document == gone) branchFor = (null, -1);
        if (outlineKeptFor.Of == gone)
        {
            outlineKeptFor = (null, -1);
            outlineKept = [];
        }
        if (crumbsFor.Document == gone) crumbsFor = default;
        if (crumbFoldersFor.Of == gone) crumbFoldersFor = default;
        if (ReferenceEquals(codeTextKept.Of, gone.Editor.Document)) ForgetCodeText();
        if (peeking?.From == gone) peeking = null;
        if (plainFor == gone) plainFor = null;
        if (languageFor == gone) languageFor = null;
        // Only when something's kept, asking for the text of a big file that was never joined joined it as it closed
        if (definesOf.Text is { } defined && ReferenceEquals(defined, gone.Editor.Text))
            definesOf = (null, new Dictionary<string, string>());
        lensFiles.Remove(gone);
        localisationFound.Remove(gone);
        ForgetAgentHint(gone);
        if (diskChangeCards.Remove(gone, out UINotification? diskCard) && !diskCard.Closed)
            diskCard.Close();

        // Give the runtime a chance to reclaim closed documents without forcing compaction during the next edit.
        settleIn = 2.0f;
    }

    // Where the languages of the files of a folder are, by the folder, null for nowhere
    private readonly Dictionary<string, string?> languagesNear = new(StringComparer.OrdinalIgnoreCase);

    /// <summary>
    /// Helper method to load the languages of whatever game a layout belongs to, the default one if there is one and
    /// the first there is otherwise, so the texts it names by key read the way they do in the game. Nothing changes
    /// for a layout that isn't near any.
    /// </summary>
    /// <param name="announce">Whether to say so in the status bar, on opening a file and not on every switch of tabs.</param>
    private void UseLanguagesNear(string path, bool announce = true)
    {
        if (!Path.GetExtension(path).Equals(".hor", StringComparison.OrdinalIgnoreCase))
            return;

        // Looking lists every folder next to every folder up the path, which in somewhere like Temp is thousands of them
        // and was 60 ms an open, so what was found for a folder is kept until something changes in the workspace
        string from = Path.GetDirectoryName(Path.GetFullPath(path)) ?? path;
        if (!languagesNear.TryGetValue(from, out string? folder))
            languagesNear[from] = folder = LanguagesNear(path);

        if (folder is null || folder == Horizon.Content.Localisation.Folder)
            return;

        var languages = Horizon.Content.Localisation.Available(folder);
        if (languages.Count == 0)
            return;

        string language = languages.Contains(Horizon.Content.Localisation.DEFAULT_LANGUAGE) ? Horizon.Content.Localisation.DEFAULT_LANGUAGE : languages[0];
        if (Horizon.Content.Localisation.Load(folder, language) && announce)
            Say(Said("documents.languages_loaded", ("language", language), ("folder", folder)));
    }

    // The languages' folder near a layout, none when a folder on the way up can't be listed. On a tablet the app's own
    // folder is inside /data/user/0, which an app may go through but not list
    private static string? LanguagesNear(string path)
    {
        try
        {
            return Horizon.Content.Localisation.FindNear(path);
        }
        catch (Exception e) when (e is UnauthorizedAccessException or IOException)
        {
            return null;
        }
    }

    internal static bool ShouldCreateScratchpadOnNewFile(bool workspaceIsEmpty, bool browsing) =>
        workspaceIsEmpty && !browsing;

    /// <summary>The File menu's files, Edit's undo and redo, and Ctrl+Tab through what is open, all going while typing.</summary>
    private void AddDocumentCommands()
    {
        // Ctrl+N is a scratchpad, a file of text to put something down in, a new layout is on the File menu. The
        // scratchpads have a menu of their own off File, the File menu is long enough as it is
        commands.Add("File/new/scratch", Said("documents.new_scratchpad"), NewScratchpad, "Ctrl+N", "note", UIKeyUse.BoundWhileTyping);
        // Ctrl+Alt+N is Deny while an agent waits on the person (Agentic's keys), this the rest of the time
        commands.Add("File/new/scratch", Said("scratchpads.new_in"), NewScratchpadIn, "Ctrl+Alt+N", "note", UIKeyUse.BoundWhileTyping).IsEnabled = () => !AnyRequestWaiting();
        commands.Add("File/new/scratch", Said("scratchpads.open"), OpenScratchpad, icon: "notebook");
        var move = commands.Add("File/new/scratch", Said("scratchpads.move_command"), MoveScratchpadIntoWorkspace, icon: "go-to-file");
        move.IsEnabled = () => IsScratchpad(document);
        move.PaletteOnly = true;
        // A file first, the thing made most, the rarer things made (a project, a layout, a notebook) in New off it
        commands.Add("File/new", Said("documents.new_file"), () =>
        {
            if (ShouldCreateScratchpadOnNewFile(explorer.workspace.IsEmpty, browsing))
                NewScratchpad();
            else
                explorer.NewFileIn(explorer.workspace.IsEmpty ? browseDirectory : explorer.workspace.Folders[0]);
        }, icon: "file-add");
        commands.Add("File/new/make", Said("new_project.command"), ShowNewProject, "Ctrl+Shift+N", "new-folder", UIKeyUse.BoundWhileTyping);
        commands.Add("File/new/make", Said("welcome.new_layout"), () => Show(NewDocument()), icon: "layout");
        commands.Add("File/open", Said("documents.open"), OpenPressed, "Ctrl+O", "folder-opened", UIKeyUse.BoundWhileTyping);

        // A folder right under a file, the way they're opened one after the other, not down with the workspaces
        commands.Add("File/open", Said("welcome.open_folder"), () => explorer.AskFolder(explorer.OpenFolder), "Ctrl+Alt+O", "root-folder-opened", UIKeyUse.BoundWhileTyping);
        AddHostedCommands();
        AddModuleContributions(ModuleCommandSlot.FileOpen);
        recentMenu = commands.AddMenu("File/open", Said("documents.open_recent"), "history");
        FillRecentMenu();

        commands.Add("File/save", Said("documents.save"), SaveFormatted, "Ctrl+S", "save", UIKeyUse.BoundWhileTyping).IsEnabled = () => !document.Editor.ReadOnly;
        commands.Add("File/save", Said("documents.save_as"), SaveAs, icon: "save-as").IsEnabled = () => !document.Editor.ReadOnly;
        commands.Add("File/save", Said("documents.save_all"), SaveAll, "Ctrl+Shift+S", "save-all", UIKeyUse.BoundWhileTyping);
        // It throws the changes away, last in its group and said in the error colour
        MenuItem revert = commands.Add("File/save", Said("documents.revert_file"), RevertFile, icon: "discard");
        revert.IsDestructive = true;
        revert.IsEnabled = () => document.Path is not null && (document.Modified || document.CodeEdited);

        commands.Add("File/close", Said("documents.close"), Close, "Ctrl+W", "close", UIKeyUse.BoundWhileTyping);
        commands.Add("File/close", Said("documents.close_others"), () => CloseAll(except: document, keepPinned: true), icon: "clear-all").IsEnabled = () => documents.Count > 1;
        commands.Add("File/close", Said("documents.close_all"), () => CloseAll(keepPinned: true), icon: "close-all");
        commands.Add("File/close", Said("documents.pin"), () => PinTab(document, !document.Pinned), "Ctrl+K Shift+Enter", "pin").IsEnabled = () => !plainShown;

        // VS Code's, the file closed last back and the path of the one on screen copied
        commands.Add("File/close", Said("documents.reopen_closed"), ReopenClosed, "Ctrl+Shift+T", "history", UIKeyUse.BoundWhileTyping).IsEnabled = () => closed.Count > 0;
        // The palette's and the keys', the tab's right click has them too
        MenuItem[] copies =
        [
            commands.Add("File/path", Said("values.copy_path"), () => CopyPath(relative: false), "Shift+Alt+C", "link", UIKeyUse.BoundWhileTyping),
            commands.Add("File/path", Said("documents.copy_relative_path"), () => CopyPath(relative: true), icon: "file-symlink-file")
        ];
        foreach (MenuItem copy in copies)
        {
            copy.IsEnabled = () => document.Path is not null;
            copy.PaletteOnly = true;
        }

        commands.Add("Edit/history", Said("documents.undo"), Undo, "Ctrl+Z", "discard", UIKeyUse.BoundWhileTyping).IsEnabled = () => InDawn && (!InDawnDesigner || document.CanUndo || designer is { RecordPending: true } || designer is { CanUndoText: true });
        MenuItem redo = commands.Add("Edit/history", Said("documents.redo"), Redo, RedoShortcut(OperatingSystem.IsMacOS()), "redo", UIKeyUse.BoundWhileTyping);
        redo.IsEnabled = () => InDawn && (!InDawnDesigner || document.CanRedo || designer is { CanRedoText: true });

        // The Mac's own key for it is shown and bound (Shift+Cmd+Z), Cmd+Y goes on working for those who have it in their fingers
        if (OperatingSystem.IsMacOS())
            commands.Bind(Key.Y, () => { if (commands.CanPick(redo)) Redo(); }, control: true, whileTyping: true);

        // Ctrl+Tab goes through the files that are open in Dawn (not while in Agentic/Noon)
        commands.Bind(Key.Tab, () => { if (InDawn) CycleDocuments(1); }, control: true, whileTyping: true, shift: false);
        commands.Bind(Key.Tab, () => { if (InDawn) CycleDocuments(-1); }, control: true, whileTyping: true, shift: true);
    }

    /* Undoing, the view of an extension's own, the code's, or the layout's */

    private void Undo()
    {
        if (!InDawn)
            return;

        // The view of an extension undoes its own changes, if it takes the key
        if (ExtensionKey("undo"))
            return;

        // The editor of code undoes its own typing (it is handed the key as well), a file of code has no layout to undo
        if (compositor.Focus is CodeEditor)
            return;
        if (!InDawnDesigner)
        {
            code.Document.Undo();
            return;
        }

        // A text of the game's language written from the canvas is a step of its own, in its place among the layout's
        if (designer?.UndoText() == true)
            return;

        if (document.Undo())
            designer?.Restored("undone");
        else
            Say(Said("documents.nothing_to_undo"));
    }

    private void Redo()
    {
        if (!InDawn)
            return;

        if (ExtensionKey("redo"))
            return;

        if (compositor.Focus is CodeEditor)
            return;
        if (!InDawnDesigner)
        {
            code.Document.Redo();
            return;
        }

        if (designer?.RedoText() == true)
            return;

        if (document.Redo())
            designer?.Restored("redone");
        else
            Say(Said("documents.nothing_to_redo"));
    }
}
