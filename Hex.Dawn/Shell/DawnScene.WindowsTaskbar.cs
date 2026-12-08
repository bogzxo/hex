using System.Text;

using Hex.Shell;

using Horizon.Logging;
using Horizon.Platform;

namespace Hex.Dawn;

internal sealed partial class DawnScene
{
    private const string WindowsWorkspacesFile = "windows-workspaces.txt";
    private static int windowsScratchpadOpened;

    private readonly MacDockState windowsBadge = new();
    private readonly List<string> windowsRecentWorkspaces = [];
    private string? windowsWorkspace;
    private bool windowsLaunchItemsSet;
    private DateTime windowsRecentWrite;
    private float windowsRecentCheckAge;
    private (AttentionProgress State, double Fraction) windowsProgress;

    partial void InitWindowsShell()
    {
        if (options.SelfTest)
            return;

        if (Environment.GetCommandLineArgs().Contains(WindowsTaskbar.ScratchpadArgument, StringComparer.Ordinal)
            && Interlocked.Exchange(ref windowsScratchpadOpened, 1) == 0)
            AfterStart(NewScratchpad);

        if (OperatingSystem.IsWindows())
            InitFinishedNotifications();
    }

    partial void UpdateWindowsShell(float dt)
    {
        if (options.SelfTest || !OperatingSystem.IsWindows())
            return;

        UpdateFinishedNotifications();

        if (PlatformAttention.Current is not { } taskbar)
            return;

        int approvals = 0, questions = 0;
        IReadOnlyList<HexAgentSession> sessions = agentic?.Sessions ?? [];
        for (int i = 0; i < sessions.Count; i++)
        {
            HexAgentChat chat = sessions[i].Chat;
            if (!chat.HasPending)
                continue;

            foreach (HexAgentEntry entry in chat.Pending)
            {
                if (entry.Kind == HexAgentEntryKind.Approval)
                    approvals++;
                else if (entry.Kind == HexAgentEntryKind.Question)
                    questions++;
            }
        }

        var badge = windowsBadge.Update(approvals, questions);
        if (badge.BadgeChanged)
            taskbar.SetBadge(badge.Badge);
        if (taskFailureNeedsFlash || badge.Critical || badge.Informational)
            taskbar.RequestAttention(critical: taskFailureNeedsFlash || badge.Critical);
        taskFailureNeedsFlash = false;

        var progress = (State: AttentionProgress.None, Fraction: 0d);
        if (settings.TaskbarProgress)
        {
            // Terminal commands report only a start and an exit. HIDL automations can also report a fraction.
            var automation = work.NewestActive(WindowsTaskbar.IsAutomation);
            progress = WindowsTaskbar.Progress(taskWatches.Count > 0 || automation is not null,
                automation?.Progress, approvals, taskFailureWaiting);
        }

        if (windowsProgress != progress)
        {
            windowsProgress = progress;
            taskbar.SetProgress(progress.State, progress.Fraction);
        }

        UpdateWindowsLaunchItems(taskbar, dt);
    }

    partial void DisposeWindowsShell()
    {
        if (!options.SelfTest && PlatformAttention.Current is { } taskbar)
        {
            taskbar.SetBadge(null);
            taskbar.SetProgress(AttentionProgress.None);
        }
    }

    private void UpdateWindowsLaunchItems(IPlatformAttention taskbar, float dt)
    {
        string? current = CurrentNativeWorkspace;
        bool workspaceChanged = !windowsLaunchItemsSet || !StringComparer.OrdinalIgnoreCase.Equals(windowsWorkspace, current);
        windowsRecentCheckAge += dt;
        if (!workspaceChanged && windowsRecentCheckAge < 1)
            return;
        windowsRecentCheckAge = 0;

        try
        {
            string file = HexFiles.Kept(WindowsWorkspacesFile);
            DateTime written = File.GetLastWriteTimeUtc(file);
            if (!workspaceChanged && written == windowsRecentWrite)
                return;

            windowsRecentWorkspaces.Clear();
            if (File.Exists(file))
                windowsRecentWorkspaces.AddRange(File.ReadLines(file).Take(WindowsTaskbar.RecentLimit));
            if (workspaceChanged && current is not null && WindowsTaskbar.Remember(windowsRecentWorkspaces, current))
            {
                byte[] contents = Encoding.UTF8.GetBytes(string.Join('\n', windowsRecentWorkspaces) + "\n");
                HexLinkFiles.WriteAtomic(file, contents);
                written = File.GetLastWriteTimeUtc(file);
            }
            windowsRecentWrite = written;
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            if (!workspaceChanged)
                return;
            Log.Warning($"[Windows] Could not update recent workspaces. {ex.Message}");
        }

        windowsLaunchItemsSet = true;
        windowsWorkspace = current;
        taskbar.SetLaunchItems(WindowsTaskbar.LaunchItems(current, windowsRecentWorkspaces, Said("windows_shell.jump_workspaces"),
            Said("windows_shell.jump_new_window"), Said("windows_shell.jump_new_scratchpad"), Said("windows_shell.jump_open_dusk"),
            WindowsTaskbar.WorkspaceExists));
    }
}

internal static class WindowsTaskbar
{
    internal const string ScratchpadArgument = "--new-scratchpad";
    internal const int RecentLimit = 6;

    internal static bool IsAutomation(Horizon.Core.Threading.WorkItem item) =>
        item.Key.StartsWith("automation\n", StringComparison.Ordinal);

    internal static (AttentionProgress State, double Fraction) Progress(bool running, double? fraction, int approvals, bool failed)
    {
        if (failed)
            return (AttentionProgress.Error, 1);
        if (approvals > 0)
            return (AttentionProgress.Paused, 1);
        if (!running)
            return (AttentionProgress.None, 0);
        return fraction is { } value && double.IsFinite(value)
            ? (AttentionProgress.Normal, Math.Clamp(value, 0, 1))
            : (AttentionProgress.Indeterminate, 0);
    }

    internal static bool Remember(List<string> recent, string path)
    {
        if (recent.Count > 0 && StringComparer.OrdinalIgnoreCase.Equals(recent[0], path))
            return false;

        recent.RemoveAll(old => StringComparer.OrdinalIgnoreCase.Equals(old, path));
        recent.Insert(0, path);
        if (recent.Count > RecentLimit)
            recent.RemoveRange(RecentLimit, recent.Count - RecentLimit);
        return true;
    }

    internal static bool WorkspaceExists(string path) => Directory.Exists(path) ||
        (path.EndsWith(HexWorkspace.EXTENSION, StringComparison.OrdinalIgnoreCase) && File.Exists(path));

    internal static IReadOnlyList<PlatformLaunchItem> LaunchItems(string? current, IReadOnlyList<string> recent,
        string workspaceGroup, string newWindow, string scratchpad, string dusk, Func<string, bool> exists)
    {
        var items = new List<PlatformLaunchItem>();
        var seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        foreach (string? path in recent.Prepend(current))
        {
            if (seen.Count == RecentLimit)
                break;
            if (string.IsNullOrWhiteSpace(path) || !exists(path) || !seen.Add(path))
                continue;

            string title = Path.GetFileName(Path.TrimEndingDirectorySeparator(path));
            if (title.EndsWith(HexWorkspace.EXTENSION, StringComparison.OrdinalIgnoreCase))
                title = title[..^HexWorkspace.EXTENSION.Length];
            items.Add(new PlatformLaunchItem(title.Length == 0 ? path : title, QuotePath(path), workspaceGroup));
        }

        items.Add(new PlatformLaunchItem(newWindow, "--window --fresh"));
        items.Add(new PlatformLaunchItem(scratchpad, $"--window --fresh {ScratchpadArgument}"));
        items.Add(new PlatformLaunchItem(dusk, "--dusk"));
        return items;
    }

    private static string QuotePath(string path)
    {
        // Windows file names cannot contain quotes. Duplicate trailing backslashes before the closing quote.
        int trailing = path.Length - path.TrimEnd('\\').Length;
        return "\"" + path + new string('\\', trailing) + "\"";
    }
}
