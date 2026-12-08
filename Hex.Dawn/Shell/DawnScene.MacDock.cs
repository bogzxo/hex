using System.Collections.Concurrent;

using Horizon.Logging;
using Horizon.Platform;

namespace Hex.Dawn;

// The Dock icon of a Mac: a badge with the number of approvals waiting for the person, a bounce when Hex isn't the active
// program and something needs them (an approval or a finished task once, a question until they look), and a contextual Dock
// menu populated with recent files and workspace folders. The system's own call is the engine's IPlatformAttention, which
// does nothing while Hex is the active program. And the hex command, a link on the PATH made from the application's menu.
internal sealed partial class DawnScene
{
    private readonly MacDockState dockState = new();

    // What the thread that made the hex command's link or a Dock menu pick has to say, run on the editor's thread
    private readonly ConcurrentQueue<Action> dockWork = new();

    // Cached signature of workspace + recent files so Dock menu updates allocate 0 bytes on steady ticks
    private int dockMenuSignature;
    private bool dockMenuPopulated;
    private string? dockFolderHistory;

    /// <summary>Every tick, on a Mac: what waits for the person is counted and the Dock told when it changed.</summary>
    private void UpdateMacDock()
    {
        if (!OperatingSystem.IsMacOS() || options.SelfTest)
            return;

        while (dockWork.TryDequeue(out Action? work))
            work();

        if (PlatformAttention.Current is not { } dock)
            return;

        int approvals = 0, questions = 0;
        IReadOnlyList<HexAgentSession> sessions = agentic?.Sessions ?? [];
        for (int i = 0; i < sessions.Count; i++)
        {
            HexAgentChat chat = sessions[i].Chat;
            if (!chat.HasPending)
                continue;

            IReadOnlyList<HexAgentEntry> entries = chat.Entries;
            for (int j = 0; j < entries.Count; j++)
            {
                HexAgentEntry entry = entries[j];
                if (!HexAgentChat.IsPending(entry))
                    continue;

                if (entry.Kind == HexAgentEntryKind.Approval)
                    approvals++;
                else if (entry.Kind == HexAgentEntryKind.Question)
                    questions++;
            }
        }

        var told = dockState.Update(approvals, questions);
        if (told.BadgeChanged)
            dock.SetBadge(told.Badge);
        if (told.Critical)
            dock.RequestAttention(critical: true);
        else if (told.Informational)
            dock.RequestAttention(critical: false);

        UpdateMacDockMenu(dock);
    }

    private void UpdateMacDockMenu(IPlatformAttention dock)
    {
        IReadOnlyList<string> currentFolders = explorer.workspace.Folders;
        UpdateDockFolders(currentFolders);
        IReadOnlyList<string> folders = dockState.RecentFolders;

        var hash = new HashCode();
        hash.Add(folders.Count);
        for (int i = 0; i < folders.Count; i++)
            hash.Add(folders[i], StringComparer.Ordinal);

        hash.Add(recent.Count);
        for (int i = 0; i < recent.Count; i++)
            hash.Add(recent[i], StringComparer.Ordinal);

        int signature = hash.ToHashCode();
        if (dockMenuPopulated && signature == dockMenuSignature)
            return;

        dockMenuPopulated = true;
        dockMenuSignature = signature;

        var items = new List<PlatformMenuItem>
        {
            new() { Label = Said("documents.new_scratchpad"), Picked = () => EnqueueDockWork(NewScratchpad) },
            new() { Label = Said("documents.open"), Picked = () => EnqueueDockWork(OpenPressed) },
            new() { Label = Said("welcome.open_folder"), Picked = () => EnqueueDockWork(() => explorer.AskFolder(explorer.OpenFolder)) }
        };

        if (folders.Count > 0)
        {
            var openFolders = folders.Where(Directory.Exists).Select(folder => new PlatformMenuItem
            {
                Label = WorkspacePaths.FolderName(folder),
                Picked = () => EnqueueDockWork(() =>
                {
                    Engine.WindowManager.BringToFront();
                    if (explorer.workspace.Folders.Contains(folder, PlatformPaths.Comparer))
                        RevealInExplorer(folder);
                    else
                        explorer.OpenFolder(folder);
                })
            }).ToArray();
            if (openFolders.Length > 0)
            {
                items.Add(PlatformMenuItem.Separator());
                items.AddRange(openFolders);
            }
        }

        if (recent.Count > 0)
        {
            var openFiles = recent.Where(File.Exists).Take(6).Select(path => new PlatformMenuItem
            {
                Label = Path.GetFileName(path),
                Picked = () => EnqueueDockWork(() =>
                {
                    Engine.WindowManager.BringToFront();
                    Open(path);
                })
            }).ToArray();
            if (openFiles.Length > 0)
            {
                items.Add(PlatformMenuItem.Separator());
                items.AddRange(openFiles);
            }
        }

        dock.SetDockMenu(items);
    }

    private void UpdateDockFolders(IReadOnlyList<string> folders)
    {
        if (dockFolderHistory is null && KeepsRecent)
        {
            dockFolderHistory = HexFiles.Kept("hex_recent_folders.txt");
            try
            {
                if (File.Exists(dockFolderHistory))
                    dockState.ReadFolders(File.ReadLines(dockFolderHistory).Where(Directory.Exists));
            }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException)
            {
                Log.Warning($"[Dock] Could not read recent folders: {e.Message}");
            }
        }

        if (!dockState.RememberFolders(folders) || dockFolderHistory is null)
            return;

        try
        {
            byte[] contents = System.Text.Encoding.UTF8.GetBytes(string.Join('\n', dockState.RecentFolders) + "\n");
            HexLinkFiles.WriteAtomic(dockFolderHistory, contents);
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            Log.Warning($"[Dock] Could not save recent folders: {e.Message}");
        }
    }

    private void EnqueueDockWork(Action action)
    {
        dockWork.Enqueue(action);
        Engine.WindowManager.Wake();
    }

    /// <summary>Hex, Install 'hex' Command…: the link on the PATH to this program, made off the editor's thread, the result said in a notice.</summary>
    private void InstallHexCommand()
    {
        string home = System.Environment.GetFolderPath(System.Environment.SpecialFolder.UserProfile);
        string? target = MacCli.Target(Hex.Core.HexBundle.Root, System.Environment.ProcessPath);
        if (target is null)
        {
            Say(Said("mac_menu.cli_failed", ("why", "this program has no path")), error: true);
            return;
        }

        _ = Task.Run(() =>
        {
            // The PATH a terminal has, which a program started from the Dock doesn't get without the login shell's
            Horizon.Core.Processes.ProcessEnvironment.WaitForLoginShell();
            MacCli.Place place = MacCli.Choose(home, System.Environment.GetEnvironmentVariable("PATH"));
            string? problem = place.NeedsAdministrator ? MacCli.LinkAsAdministrator(target, place) : MacCli.Link(target, place.Link);
            dockWork.Enqueue(() =>
            {
                if (problem is null)
                    Say(Said("mac_menu.cli_installed", ("link", place.Link)));
                else if (problem == "cancelled")
                    Say(Said("mac_menu.cli_cancelled"));
                else if (problem == "exists")
                    Say(Said("mac_menu.cli_exists", ("link", place.Link)), error: true);
                else
                    Say(Said("mac_menu.cli_failed", ("why", problem)), error: true);
            });
            Engine.WindowManager.Wake();
        });
    }
}
