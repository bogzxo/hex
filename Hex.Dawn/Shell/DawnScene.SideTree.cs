using System.Numerics;

using Hex.Core.Projects;

using Horizon.UI;
using Horizon.UI.Components;

namespace Hex.Dawn;

/// <summary>
/// What a row of the side tree does, pressed, opened, filled in as it opens, its right click and the keys it takes. A row
/// with an id is the same row when its view's rows are made again, it stays selected and the view stays where it was
/// scrolled to (DawnScene.SidePlaces).
/// </summary>
internal sealed record SideTag(Action? Pressed = null, Action<Vector2>? Menu = null, Action<UITreeItem>? Toggled = null, Action<UITreeItem>? Expanding = null, Func<char, bool>? Key = null, string? Id = null)
{
    public string? DebugExpression { get; init; }
    public Func<bool>? DebugCurrent { get; init; }
    public DebugVariable? DebugValue { get; init; }
    public int DebugContainer { get; init; }
}

internal readonly record struct ExplorerEntry(string Path, bool IsFolder, int Depth, bool IsRoot);

// The side bar's lists for code, the explorer, the outline, what was found and the files of a folder, all one tree the
// side bar paints itself (a TreeView). They were a row a component made out of a template, every one of them made again
// for any change, a selection that moved included. The designer's components and layers are still rows of their own.
internal sealed partial class DawnScene
{
    private void DebugVariableMenu(UITreeItem item, Vector2 point)
    {
        if (item.Tag is not SideTag { DebugCurrent: {} current } tag || (string.IsNullOrEmpty(tag.DebugExpression) && tag.DebugContainer <= 0))
        {
            (item.Tag as SideTag)?.Menu?.Invoke(point);
            return;
        }
        if (!debugger.DebugStopped || !current()) return;
        var menu = new Menu("debug-variable");
        if (tag.DebugExpression is { Length: > 0 } expression)
            menu.Add(Said("debugging.add_watch"), () => { if (debugger.DebugStopped && current()) debugger.WatchExpression(expression); }, icon: "eye");
        if (tag.Menu is {} edit) menu.Add(Said("debugging.edit_value"), () => { if (current()) edit(point); }, icon: "edit");
        debugger.AddDataBreakpointAction(menu, tag);
        debugger.AddMemoryAction(menu, tag);
        Context.Windows.Menu(menu);
    }

    private TreeView sideTree = null!;

    // What the folders of the workspace have in them, read once and watched
    private readonly HexFolders folders = new();

    // The outline's rows that were closed, by their name and line, so they stay closed while the file is typed into
    private readonly HashSet<string> outlineClosed = new(StringComparer.Ordinal);

    private void BuildSideTree()
    {
        // Every walk of the workspace's files goes by the settings' files_exclude, search_exclude and .gitignores, read
        // as each one starts, so a settings file read again or a folder's own settings count straight away
        HexSearch.Excluded = () => settings is { } kept ? HexExcludes.Of(kept) : HexExcludes.Usual;

        sideTree = layout.Get<TreeView>("side_tree");
        sideTree.Visible = false;
        // The arrows only go along the rows, VS Code's way. They pressed every row they went past, the first Down opened a
        // file and took the keyboard off to the code, a folder opened and shut as they went by and the row that opens a
        // folder asked for one. Space presses the row with the keyboard staying here (a file shown, the tree still going
        // with the arrows), Enter presses it for real and a file opened has the keyboard
        sideTree.ArrowsPress = false;
        sideTree.OnPressed = item =>
        {
            bool byKey = sideTree.PressedByKey;
            (item.Tag as SideTag)?.Pressed?.Invoke();
            if (byKey && sideTree.Visible)
                sideTree.Focus();
        };
        sideTree.OnActivated = item => (item.Tag as SideTag)?.Pressed?.Invoke();

        // Tab from the side goes on to the code, Shift+Tab back to the activity bar's button of the view, rather than to
        // the Run button over the code and the dropdown beside it
        sideTree.TabTo = by => by > 0 ? (codeScroll.Visible ? code : null) : ActivityButton(Side);
        sideTree.OnToggled = item => (item.Tag as SideTag)?.Toggled?.Invoke(item);
        sideTree.OnExpanding = item => (item.Tag as SideTag)?.Expanding?.Invoke(item);
        sideTree.OnItemContextMenu = DebugVariableMenu;
        sideTree.OnKey = (item, key) => Side == HexSide.Explorer && ExplorerFileKey(key) || (item.Tag as SideTag)?.Key?.Invoke(key) == true;
        explorer.SelectedPaths = SelectedWith;
        explorer.FoldersChanged += folders.Forget;
        explorer.PastedPaths = paths => pendingExplorerSelection = paths.ToArray();
        commands.Keys.Add(Horizon.Input.Key.V,
            () => compositor.Focus == sideTree && Side == HexSide.Explorer && ExplorerFileKey(UIKeyboard.PASTE),
            control: true, whileTyping: true, shift: false, first: true);

        // As wide as the components' list whichever of the two is showing, dragged by its edge the same way
        SideGrip(sideTree, UIResize.Right, left: true);
        WireExplorerInPlace();
    }

    /// <summary>Whether the side bar shows the tree, or the rows of the designer.</summary>
    private void UseSideTree(bool tree)
    {
        sideTree.Visible = tree;
        treeScroll.Visible = !tree;
    }

    private static UITreeItem NoteItem(string text, Vector4 color) => HexNotes.Note(text, color);

    /* The explorer */

    /// <summary>The folders of the workspace as a tree, a folder's files read when it is opened and kept until they change.</summary>
    private void RebuildExplorer()
    {
        bool existing = explorer.explorerRows.Any(row => sideTree.Items.Contains(row.Row));
        string[] selected = [.. explorer.explorerRows.Where(row => sideTree.IsSelected(row.Row)).Select(row => row.Path)];
        float offset = sideTree.ScrollOffset;
        bool follow = !existing || !string.Equals(explorerFollowedDocument, document.Path, PlatformPaths.Comparison);
        explorerFollowedDocument = document.Path;
        treeTitle.Text = explorerTagFilter is { } activeTag
            ? $"{Said("side.explorer_of", ("workspace", explorer.workspace.Name))} · {HexFinderTags.NameOf(activeTag)}"
            : Said("side.explorer_of", ("workspace", explorer.workspace.Name));
        explorer.explorerRows.Clear();
        LinkUpdateExplorerPresence(rowsOnly: true);
        solutionHeads.Clear();
        explorerMade = 0;
        UseSideTree(true);
        WatchFolders();
        WireExplorerDrops();
        GatherOpenInTabs();

        // The folders of a file shown opened first, so its row is there to pick (explorer_auto_reveal)
        if (follow && settings.ExplorerAutoReveal)
            OpenFoldersOfShown();

        // The Solution view, the solution's projects instead of the folders (DawnScene.Solution)
        List<UITreeItem> items = [];
        if (ShownSolution() is { } solutionFile)
        {
            treeTitle.Text = Said("solution.title");
            items.Add(SolutionItem(solutionFile));
        }
        else
        {
            foreach (string folder in explorer.workspace.Folders)
                items.Add(FolderItem(new ExplorerEntry(folder, true, 0, true)));
        }

        if (items.Count == 0)
            items.Add(NoteItem(Said("side_tree.no_folders"), DimColor));
        else if (explorerTagFilter is { } activeFilter)
        {
            items.Insert(0, HexNotes.Link($"Filtered by {HexFinderTags.NameOf(activeFilter)} tag (click to clear)", "clear-all", compositor.Skin?.Palette.Accent, () => SetExplorerTagFilter(null)));
        }

        // Every row was coloured for git and its problems as it was made (FolderItem, FileRow), coloured all over again
        // here it was the same work twice for every row of the explorer
        sideTree.Items = items;
        if (pendingExplorerSelection is { } pasted)
        {
            // Looked up in a set, a paste or a selection of the whole folder is thousands of paths against thousands of rows
            var pastedSet = new HashSet<string>(pasted, PlatformPaths.Comparer);
            var rows = explorer.explorerRows.Where(row => pastedSet.Contains(row.Path)).Select(row => row.Row).ToList();
            sideTree.SelectMany(rows);
            if (rows.Count > 0) sideTree.Reveal(rows[0]);
            pendingExplorerSelection = null;
        }
        else if (follow && settings.ExplorerAutoReveal) ShowOpenInExplorer();
        else
        {
            var selectedSet = new HashSet<string>(selected, PlatformPaths.Comparer);
            sideTree.SelectMany([.. explorer.explorerRows.Where(row => selectedSet.Contains(row.Path)).Select(row => row.Row)]);
            sideTree.ScrollOffset = offset;
        }
    }

    private string? explorerFollowedDocument;
    private string[]? pendingExplorerSelection;

    // How many rows of the explorer were made, there is a most
    private int explorerMade;

    private UITreeItem FolderItem(ExplorerEntry entry, string? label = null)
    {
        bool open = explorer.workspace.Expanded.Contains(entry.Path) || FolderHasFilteredTaggedDescendant(entry.Path);
        var item = new UITreeItem(label ?? Path.GetFileName(entry.Path.TrimEnd('\\', '/')), open ? "folder-opened" : "folder")
        {
            IconColor = FolderColor,
            // A folder of the workspace leads its rows, the others are in the text's own colour
            Bold = entry.IsRoot,
            Tooltip = entry.Path,
            Expandable = true,
            Expanded = open,
            StatusDots = ExplorerStatusDots(entry.Path)
        };

        item.Tag = new SideTag(
            Menu: _ => LinkExplorerFileMenu(entry, includeClaims: false),
            Toggled: toggled =>
            {
                toggled.Icon = toggled.Expanded ? "folder-opened" : "folder";
                if (toggled.Expanded) explorer.workspace.Expanded.Add(entry.Path);
                else explorer.workspace.Expanded.Remove(entry.Path);
                explorer.KeepWorkspace();
            },
            Expanding: FillFolder);

        explorer.explorerRows.Add((entry.Path, true, item));
        explorerMade++;
        DecorateRow(item, entry.Path, true, null);
        if (explorer.IsCutPath(entry.Path)) item.Color = item.IconColor = DimColor;

        if (open)
            FillFolder(item);

        return item;
    }

    /// <summary>Helper method to put the rows of what is in a folder under it, as it opens.</summary>
    private void FillFolder(UITreeItem item)
    {
        if (item.Children is not null || item.Tooltip is not { Length: > 0 } folder)
            return;

        item.Children = [];
        AddFolderRows(item, folder, project: null);

        // A folder of the workspace with nothing in it says so, with the two ways of putting something in it
        if (item.Children.Count == 0 && explorer.workspace.Folders.Contains(folder, PlatformPaths.Comparer))
            AddEmptyFolderNote(item, folder);
    }

    /// <summary>
    /// The rows of what's in a folder put under a row, its folders and then its files. A project's own folder in the
    /// Solution view leaves out its bin, obj and the project file itself, the way Solution Explorer does.
    /// </summary>
    private void AddFolderRows(UITreeItem item, string folder, string? project)
    {
        var (inside, files) = folders.In(folder);
        int depth = 1;
        UITreeItem root = item;
        for (UITreeItem? at = item.Parent; at is not null; at = at.Parent)
        {
            depth++;
            root = at;
        }

        // Only what files.exclude says is gone from the explorer, .github, .env, bin and node_modules all show the way
        // they do in VS Code. Search.exclude and the .gitignores are quick open's and Find in Files' business. Under the
        // Solution view the top is the solution's folder, its row is the solution file
        HexExcludes excludes = HexExcludes.Of(settings);
        string top = root.Tooltip is { Length: > 0 } said ? DotnetSolutionTree.IsSolution(said) ? Path.GetDirectoryName(said)! : said : folder;
        bool Hidden(string path, bool isFolder) => excludes.Hidden(HexExcludes.Relative(top, path), isFolder);

        foreach (string directory in inside)
        {
            string name = Path.GetFileName(directory);
            if (name.StartsWith("~syncthing~") || explorerMade >= HexExplorer.MAX_EXPLORER_ROWS || Hidden(directory, true))
                continue;
            if (project is not null && name is "bin" or "obj")
                continue;
            if (!MatchesExplorerTagFilter(directory, isFolder: true))
                continue;

            // A folder with only a folder in it is one row with the other, assets/ui/flat, VS Code's compact folders
            string? label = null;
            string shown = project is null && explorerTagFilter is null ? Compacted(directory, Hidden, out label) : directory;
            item.Add(FolderItem(new ExplorerEntry(shown, true, depth, false), label));
        }

        foreach (string file in files)
        {
            string name = Path.GetFileName(file);
            if (name.StartsWith("~syncthing~") || name.Contains(".sync-conflict") || explorerMade >= HexExplorer.MAX_EXPLORER_ROWS || Hidden(file, false))
                continue;
            if (project is not null && PlatformPaths.Same(file, project))
                continue;
            if (!MatchesExplorerTagFilter(file, isFolder: false))
                continue;

            item.Add(FileRow(file, depth));
        }
    }

    // How many folders deep one row goes at most, a chain of hundreds is a row nobody can read
    private const int COMPACT_MOST = 8;

    /// <summary>
    /// The deepest folder of a chain that has only a folder in each, from a folder down, and the row's text for all of
    /// them, "assets/ui/flat". The folder itself and its name when it has files in it or more than one folder.
    /// </summary>
    private string Compacted(string directory, Func<string, bool, bool> hidden, out string label)
    {
        label = Path.GetFileName(directory);
        string at = directory;
        for (int step = 0; step < COMPACT_MOST; step++)
        {
            var (inside, files) = folders.In(at);
            string? only = null;
            bool more = false;
            foreach (string file in files)
            {
                if (!Path.GetFileName(file).StartsWith("~syncthing~") && !hidden(file, false))
                {
                    more = true;
                    break;
                }
            }

            for (int i = 0; i < inside.Length && !more; i++)
            {
                if (Path.GetFileName(inside[i]).StartsWith("~syncthing~") || hidden(inside[i], true))
                    continue;
                if (only is not null)
                    more = true;
                only = inside[i];
            }

            if (more || only is null)
                break;

            at = only;
            label += "/" + Path.GetFileName(only);
        }

        return at;
    }

    /// <summary>A file's row of the explorer, opened when it's pressed, with the explorer's menu.</summary>
    private UITreeItem FileRow(string file, int depth)
    {
        var entry = new ExplorerEntry(file, false, depth, false);
        var row = new UITreeItem(Path.GetFileName(file), HexExplorer.FileIcon(file))
        {
            IconColor = explorer.FileIconColor(file),
            Tooltip = file,
            Tag = new SideTag(Pressed: () => explorer.ExplorerPressed(entry), Menu: _ => LinkExplorerFileMenu(entry))
        };

        row.Pip = openInTabs.Contains(file) ? openInTabMark : null;
        row.StatusDots = ExplorerStatusDots(file);
        explorer.explorerRows.Add((file, false, row));
        explorerMade++;
        DecorateRow(row, file, false, null);
        if (explorer.IsCutPath(file)) row.Color = row.IconColor = DimColor;
        return row;
    }

    /// <summary>The file that is open selected in the explorer, if the explorer has it.</summary>
    private void ShowOpenInExplorer()
    {
        if (document.Path is not { } path)
            return;

        string full = Path.GetFullPath(path);
        foreach (var (rowPath, isFolder, row) in explorer.explorerRows)
        {
            if (!isFolder && string.Equals(Path.GetFullPath(rowPath), full, PlatformPaths.Comparison))
            {
                sideTree.Selected = row;
                return;
            }
        }
    }

    /* The files of the folder layouts are opened from, without a workspace */

    private void RebuildFiles()
    {
        // A workspace is a tree of its folders, without one it is the folder files are opened from
        if (!explorer.workspace.IsEmpty)
        {
            RebuildExplorer();
            return;
        }

        treeTitle.Text = Said("side.files_of", ("folder", Path.GetFileName(browseDirectory.TrimEnd('\\', '/')) is { Length: > 0 } name ? name : browseDirectory));
        UseSideTree(true);
        folders.Forget();

        // A folder to open first, a row that does it the way VS Code's button does, then the folder files are opened from.
        // It was a quiet note saying which menu to go to, over a blue "../"
        // What the explorer is for said once, then the two ways in as buttons, the folder files are opened from under them
        Vector4? accent = compositor.Skin?.Palette.Accent;
        var items = new List<UITreeItem>
        {
            NoteItem(Said("side_tree.no_workspace"), DimColor),
            new(Said("side_tree.open_folder"), "folder-opened")
            {
                Button = true,
                IconColor = accent,
                Tag = new SideTag(Pressed: () => explorer.AskFolder(explorer.OpenFolder))
            },
            new(Said("side_tree.open_workspace"), "folder-library")
            {
                Button = true,
                IconColor = accent,
                Tag = new SideTag(Pressed: explorer.OpenWorkspacePressed)
            }
        };
        if (Directory.GetParent(browseDirectory) is { } parent)
            items.Add(FileItem(parent.FullName, true, "..", "arrow-up"));

        var (inside, files) = folders.In(browseDirectory);
        foreach (string directory in inside)
            items.Add(FileItem(directory, true, Path.GetFileName(directory)));

        // Every file, the editor opens any of them, and asks first about one that isn't text
        foreach (string file in files)
            items.Add(FileItem(file, false, Path.GetFileName(file)));

        sideTree.Items = items;
        DecorateRows();
    }

    private UITreeItem FileItem(string path, bool isDirectory, string text, string? icon = null)
    {
        var item = new UITreeItem(text, icon ?? (isDirectory ? "folder" : HexExplorer.FileIcon(path)))
        {
            IconColor = icon is not null ? DimColor : isDirectory ? FolderColor : explorer.FileIconColor(path),
            Color = icon is not null ? DimColor : null,
            Tooltip = path,
            Tag = new SideTag(Pressed: () => explorer.PickFile(path, isDirectory))
        };

        fileRows.Add((path, isDirectory, item));
        return item;
    }

    /* The outline of a file of code */

    private void RebuildOutline()
    {
        UseSideTree(true);

        // Under the plain welcome there's no file, the empty layout it's over is nobody's and has nothing to outline
        if (plainShown)
        {
            treeTitle.Text = Said("side.outline");
            sideTree.Items = [NoteItem(Said("side_tree.outline_no_file"), DimColor)];
            return;
        }

        treeTitle.Text = Said("side.outline_of", ("file", document.Name));

        List<OutlineEntry> entries = KeptOutline();
        List<UITreeItem> items = [];
        List<(int Depth, UITreeItem Item, string Key)> open = [];

        foreach (OutlineEntry entry in entries)
        {
            // Inside of the last one that is less deep
            while (open.Count > 0 && open[^1].Depth >= entry.Depth)
                open.RemoveAt(open.Count - 1);

            string key = $"{entry.Name}@{entry.Line}";
            var item = new UITreeItem(entry.Name, entry.Icon)
            {
                IconColor = OutlineColor(entry.Icon),
                Tooltip = Said("side_tree.outline_line", ("line", (entry.Line + 1).ToString())),
                Expanded = !outlineClosed.Contains(key),
                Tag = new SideTag(
                    Pressed: () =>
                    {
                        code.GoTo(entry.Line, entry.Column);
                        code.Focus();
                    },
                    Toggled: toggled =>
                    {
                        if (toggled.Expanded) outlineClosed.Remove(key);
                        else outlineClosed.Add(key);
                    })
            };

            if (open.Count > 0)
                open[^1].Item.Add(item);
            else
                items.Add(item);

            open.Add((entry.Depth, item, key));
        }

        if (items.Count == 0)
            items.Add(NoteItem(Said("side_tree.outline_empty"), DimColor));

        // Opening a row only shows what is in it, it doesn't go there, the way an outline does
        sideTree.Items = items;
        designer.RebuildLayers();
    }

    /// <summary>The colour of an icon of the outline, the same as the values give the same kind of thing.</summary>
    private static Vector4? OutlineColor(string icon) => icon switch
    {
        "symbol-object" => HexRunning.SymbolObject,
        "symbol-array" or "symbol-method" => HexRunning.SymbolList,
        "symbol-string" => HexRunning.SymbolText,
        "symbol-number" => HexRunning.SymbolNumber,
        "symbol-boolean" or "symbol-null" => HexRunning.SymbolConstant,
        "symbol-color" => HexRunning.SymbolColour,
        _ => HexRunning.SymbolField
    };

    /// <summary>
    /// What the files of the workspace leave out changed (files_exclude, search_exclude, the .gitignores). The explorer
    /// is put together again with what's hidden now, quick open and Find in Files read it the next time they walk.
    /// </summary>
    private void ExcludesChanged() => treeDirty |= Side == HexSide.Explorer;

    /// <summary>The list in the side bar, whatever its view is.</summary>
    private void RebuildTree()
    {
        designer.treeRows.Clear();
        fileRows.Clear();
        sideTree.DropAt = null;
        sideTree.OnDrop = null;
        KeepSidePlace();
        ApplySide();
        ShowExplorerHead(Side);
        PlaceSearchView(Side == HexSide.Search);
        PlaceCommitBox(Side == HexSide.SourceControl);
        if (!HexAi.Off)
            PlaceAgentsView(Side == HexSide.Agents);
        PlaceSideHeads();

        switch (Side)
        {
            case HexSide.Explorer:
                RebuildFiles();
                break;
            case HexSide.Search:
                RebuildResults();
                break;
            case HexSide.Design:
                designer.RebuildComponentTree();
                break;
            case HexSide.Agents:
                break;
            default:
                if (!RebuildSideView())
                    RebuildOutline();
                break;
        }
        RevealRequestedSideRow();
    }
}
