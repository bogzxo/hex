using System.Numerics;

using Horizon.Rendering;
using Horizon.UI;
using Horizon.UI.Components;

namespace Hex.Dawn;

// The workspace, the folders the editor has open (see HexWorkspace), added and taken out, opened and saved as a file,
// and the one that was open last brought back when the editor starts. The tree of them on the left is Explorer.
internal sealed partial class HexExplorer
{
    // What a workspace that was never saved is kept in, in the settings folder next to the editor, so it is there the next time
    private const string UNTITLED_WORKSPACE = "hex_untitled.hex-workspace";

    internal HexWorkspace workspace = new();

    // Whether the workspace of last time has been brought back yet, it isn't written over before then
    internal bool workspaceRestored;

    // Suppresses redundant KeepWorkspace writes while opening a workspace's saved tabs in bulk
    private bool restoringWorkspace;

    // The rows of the explorer, for the self-test to find
    internal readonly List<(string Path, bool IsFolder, UITreeItem Row)> explorerRows = [];

    // The most rows the explorer lists, a folder of thousands of files would have the list take seconds to make
    internal const int MAX_EXPLORER_ROWS = 4000;

    internal string? UntitledWorkspacePath => options.SelfTest || options.Check.Length > 0 ? null : HexFiles.Kept(UNTITLED_WORKSPACE);

    /// <summary>
    /// Helper method to bring back the workspace that was open the last time, its folders and the files that were open in
    /// it, unless the editor is testing itself or was told what to open. Started on a folder only that folder's files
    /// come back, started fresh nothing does.
    /// </summary>
    internal void RestoreWorkspace()
    {
        if (options.SelfTest || options.Check.Length > 0)
        {
            workspaceRestored = true;
            return;
        }

        // A fresh start leaves the workspace of last time where it is for the next start that isn't, so it never counts
        // as brought back and nothing of this one is written over it
        if (options.Fresh)
            return;

        var last = new HexWorkspace();
        try
        {
            if (options.WorkspaceFile is { } reopen && File.Exists(reopen))
                last = HexWorkspace.Load(reopen);
            else if (settings.LastWorkspace.Length > 0 && File.Exists(settings.LastWorkspace))
                last = HexWorkspace.Load(settings.LastWorkspace);
            else if (UntitledWorkspacePath is { } untitled && File.Exists(untitled))
                last.Read(File.ReadAllText(untitled), Hex.Core.HexHost.ProgramFolder);
        }
        catch (Exception e)
        {
            context.Notices.Say(context.Strings.Said("explorer_workspace.last_workspace_failed", ("message", e.Message)), error: true);
            last = new HexWorkspace();
        }

        if (options.ResumeUpdate && options.Folder is { } folder && !last.Folders.Any(saved => PlatformPaths.Same(saved, folder)))
            last = new HexWorkspace();
        Restore(last, options.ResumeUpdate ? null : options.Folder);
    }

    /// <summary>
    /// A workspace that was kept made the one that is open, and its files that were open opened again. With a folder
    /// only the files inside it, the rest belong to a workspace that isn't going to be on screen.
    /// </summary>
    internal void Restore(HexWorkspace last, string? only)
    {
        workspace = last;
        workspaceRestored = true;
        if (workspace.IsEmpty)
            return;

        browsing = true;
        treeDirty = true;

        if (options.Open is not null)
            return;

        restoringWorkspace = true;
        try
        {
            foreach (string file in workspace.OpenFiles.ToArray())
            {
                if (File.Exists(file) && (only is null || PlatformPaths.IsUnder(file, only)))
                    context.Documents.Open(file);
            }
        }
        finally
        {
            restoringWorkspace = false;
        }
    }

    /// <summary>Helper method to keep the workspace in its file (or next to the editor while it has none), after any change to it.</summary>
    internal void KeepWorkspace()
    {
        if (!workspaceRestored || restoringWorkspace)
            return;

        workspace.Terminal = context.Terminals.Host.Panel.Tabs.Count > 0 ? TerminalSessions.Value(context.Terminals.Host.Panel) : workspace.Terminal;

        workspace.OpenFiles.Clear();
        foreach (var open in documents)
        {
            if (open.Path is { } path && open != document)
                workspace.OpenFiles.Add(Path.GetFullPath(path));
        }
        if (document?.Path is { } shown)
            workspace.OpenFiles.Add(Path.GetFullPath(shown));

        // What it says is put together here, where the workspace is the editor's, and written on the pool: a tab opened,
        // closed or moved, a folder folded, each wrote the file on the editor's thread, from twenty-six places
        if (keepFailed is { } failed)
        {
            keepFailed = null;
            context.Notices.Say(context.Strings.Said("explorer_workspace.keep_failed", ("message", failed)), error: true);
        }

        if (workspace.FilePath is { } file)
        {
            string full = Path.GetFullPath(file);
            Keep(full, workspace.Write(Path.GetDirectoryName(full)!));
            workspace.FilePath = full;
        }
        else if (UntitledWorkspacePath is { } untitled)
            Keep(untitled, workspace.Write(null));

        string last = workspace.FilePath ?? string.Empty;
        if (settings.LastWorkspace != last)
        {
            settings.LastWorkspace = last;
            settings.Save();
        }
    }

    // The workspace's file as it's to be written, the latest only, and whether the pool is writing it
    private readonly Lock keeping = new();
    private (string Path, string Text)? keepNext;
    private bool keepWriting;
    private volatile string? keepFailed;

    // Hands what the file is to say to the pool's one writer, a newer one taking the place of one not written yet
    private void Keep(string path, string text)
    {
        // A self test reads the file straight after, so it's written at once there
        if (options.SelfTest)
        {
            try
            {
                File.WriteAllText(path, text);
            }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException)
            {
                context.Notices.Say(context.Strings.Said("explorer_workspace.keep_failed", ("message", e.Message)), error: true);
            }
            return;
        }

        lock (keeping)
        {
            keepNext = (path, text);
            if (keepWriting)
                return;
            keepWriting = true;
        }

        DawnScene.OffThread("keeping the workspace", WriteKept);
    }

    private void WriteKept()
    {
        while (true)
        {
            (string Path, string Text) next;
            lock (keeping)
            {
                if (keepNext is not { } wanted)
                {
                    keepWriting = false;
                    return;
                }
                next = wanted;
                keepNext = null;
            }

            try
            {
                File.WriteAllText(next.Path, next.Text);
            }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException)
            {
                keepFailed = e.Message;
            }
        }
    }

    /// <summary>What's waiting to be written of the workspace written now, before Hex goes or the editor is put away.</summary>
    internal void FlushKept()
    {
        // The newest taken, the writer let finish what it has (older), then the newest written over it
        (string Path, string Text)? newest;
        lock (keeping)
        {
            newest = keepNext;
            keepNext = null;
        }

        var wait = System.Diagnostics.Stopwatch.StartNew();
        while (wait.ElapsedMilliseconds < 2000)
        {
            lock (keeping)
            {
                if (!keepWriting)
                    break;
            }
            Thread.Sleep(2);
        }

        if (newest is not { } last)
            return;
        try
        {
            File.WriteAllText(last.Path, last.Text);
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            Console.WriteLine($"[Hex] the workspace couldn't be kept, {e.Message}");
        }
    }

    /* Folders in and out */

    /// <summary>Asks for a folder, with Hex's own dialog opened where the explorer is, and a line to type it into for the self test.</summary>
    internal void AskFolder(Action<string> picked)
    {
        if (!options.SelfTest)
        {
            // From the folder of the file that's open, where Open starts too. It started where files were last opened from
            string from = context.Documents.Current.Path is { } open && Path.GetDirectoryName(Path.GetFullPath(open)) is { } here && Directory.Exists(here)
                ? here : browseDirectory;
            context.Windows.Pick(HexDialogs.PickFolder(from, context.Windows.DialogHost), picked);
            return;
        }

        context.Windows.Prompt(context.Strings.Said("explorer_workspace.folder_title"), context.Strings.Said("explorer_workspace.folder_prompt"), browseDirectory, context.Strings.Said("explorer_workspace.add"), string.Empty, typed =>
        {
            if (Directory.Exists(typed.Trim()))
                picked(typed.Trim());
            else
                context.Notices.Say(context.Strings.Said("explorer_workspace.no_folder", ("folder", typed)), error: true);
        });
    }

    /// <summary>Adds a folder to the workspace, its files in the explorer from now on.</summary>
    internal void AddFolder(string folder)
    {
        if (!Directory.Exists(folder))
        {
            context.Notices.Say(context.Strings.Said("explorer_workspace.no_folder", ("folder", folder)), error: true);
            return;
        }

        if (!workspace.Add(folder))
        {
            context.Notices.Say(context.Strings.Said("explorer_workspace.already_in", ("folder", folder)));
            return;
        }

        browseDirectory = Path.GetFullPath(folder);
        browsing = true;
        window.ClearResults();
        treeDirty = true;
        FoldersChanged?.Invoke();
        KeepWorkspace();
        context.Notices.Say(context.Strings.Said("explorer_workspace.added", ("folder", WorkspacePaths.FolderName(folder)), ("count", HexText.Count("folder", workspace.Folders.Count))));
    }

    /// <summary>A workspace of one folder, the one that was open going away (its file stays where it is).</summary>
    internal void OpenFolder(string folder)
    {
        workspace = new HexWorkspace();
        AddFolder(folder);
    }

    internal void RemoveFolder(string folder)
    {
        if (!workspace.Remove(folder))
            return;

        treeDirty = true;
        FoldersChanged?.Invoke();
        KeepWorkspace();
        context.Notices.Say(context.Strings.Said("explorer_workspace.removed", ("name", WorkspacePaths.FolderName(folder))));
    }

    internal void OpenWorkspaceFile(string path)
    {
        try
        {
            workspace = HexWorkspace.Load(path);
        }
        catch (Exception e)
        {
            context.Notices.Say(context.Strings.Said("explorer_workspace.not_a_workspace", ("name", Path.GetFileName(path)), ("message", e.Message)), error: true);
            return;
        }

        browsing = true;
        window.ClearResults();
        treeDirty = true;
        FoldersChanged?.Invoke();

        restoringWorkspace = true;
        try
        {
            foreach (string file in workspace.OpenFiles.ToArray())
            {
                if (File.Exists(file))
                    context.Documents.Open(file);
            }
        }
        finally
        {
            restoringWorkspace = false;
        }

        KeepWorkspace();
        context.Notices.Say(context.Strings.Said("explorer_workspace.opened", ("name", workspace.Name), ("count", HexText.Count("folder", workspace.Folders.Count))));
    }

    internal void SaveWorkspaceAs(string path)
    {
        if (!path.EndsWith(HexWorkspace.EXTENSION, StringComparison.OrdinalIgnoreCase))
            path += HexWorkspace.EXTENSION;

        try
        {
            KeepWorkspace();
            workspace.Save(path);
            KeepWorkspace();
            context.Notices.Say(context.Strings.Said("explorer_workspace.saved_as", ("path", path)));
        }
        catch (Exception e)
        {
            context.Notices.Say(context.Strings.Said("explorer_workspace.save_failed", ("message", e.Message)), error: true);
        }
    }

    internal void CloseWorkspace()
    {
        workspace = new HexWorkspace();
        explorerRows.Clear();
        explorerRows.TrimExcess();
        browsing = false;
        treeDirty = true;
        FoldersChanged?.Invoke();
        KeepWorkspace();
        context.Notices.Say(context.Strings.Said("explorer_workspace.closed"));
    }

    internal void OpenWorkspacePressed()
    {
        if (options.SelfTest)
            return;

        context.Windows.Pick(HexDialogs.OpenWorkspace(browseDirectory, context.Windows.DialogHost), OpenWorkspaceFile);
    }

    internal void SaveWorkspacePressed(bool asNew)
    {
        if (!asNew && workspace.FilePath is { } file)
        {
            SaveWorkspaceAs(file);
            return;
        }

        if (options.SelfTest)
            return;

        string start = workspace.Folders.Count > 0 ? workspace.Folders[0] : browseDirectory;
        context.Windows.Pick(HexDialogs.SaveWorkspace(start, workspace.Name + HexWorkspace.EXTENSION, context.Windows.DialogHost), SaveWorkspaceAs);
    }

    /// <summary>The left back to what is in the document on screen, its components or its outline.</summary>
    /// <summary>Ctrl+Shift+O, the outline of a file of code, or the toolbox, components and layers of a layout.</summary>
    internal void ShowOutline()
    {
        context.Panels.ShowSide(window.HomeSide);
    }

    /// <summary>Ctrl+Shift+E, the explorer, whatever is open.</summary>
    internal void ShowExplorer()
    {
        context.Panels.ShowSide(HexSide.Explorer);
    }

    /// <summary>Opens up every folder of the workspace a file is inside of, so the explorer shows it.</summary>
    internal void OpenUpTo(string path)
    {
        string full = Path.GetFullPath(path);
        foreach (string root in workspace.Folders)
        {
            string top = Path.GetFullPath(root);
            if (!full.StartsWith(top, PlatformPaths.Comparison))
                continue;

            for (string? at = Path.GetDirectoryName(full); at is not null && at.Length >= top.Length; at = Path.GetDirectoryName(at))
                workspace.Expanded.Add(at);
        }

        treeDirty = true;
    }

    /// <summary>The File menu's folders and workspaces, and Go's back and forward through the places the caret was.</summary>
    internal void AddWorkspaceCommands()
    {
        commands.Add("File/workspace/workspace", context.Strings.Said("explorer_workspace.add_folder"), () => AskFolder(AddFolder), icon: "new-folder");
        commands.Add("File/workspace/workspace", context.Strings.Said("explorer_workspace.open_workspace"), OpenWorkspacePressed, icon: "folder-library");
        commands.Add("File/workspace/workspace", context.Strings.Said("explorer_workspace.save_workspace"), () => SaveWorkspacePressed(asNew: false), icon: "save").IsEnabled = () => !workspace.IsEmpty;
        commands.Add("File/workspace/workspace", context.Strings.Said("explorer_workspace.save_workspace_as"), () => SaveWorkspacePressed(asNew: true), icon: "save-as").IsEnabled = () => !workspace.IsEmpty;
        commands.Add("File/workspace/workspace", context.Strings.Said("explorer_workspace.close_workspace"), CloseWorkspace, icon: "close").IsEnabled = () => !workspace.IsEmpty;
    }
}
