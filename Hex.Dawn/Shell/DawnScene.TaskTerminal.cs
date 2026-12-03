using Horizon.Logging;
using Horizon.UI.Components;

namespace Hex.Dawn;

internal sealed partial class DawnScene
{
    // Give a supported shell the same startup window as TerminalView.SendWhenReady.
    private const long TaskShellStartupMs = 8000;
    private readonly List<PendingTerminalTask> pendingTerminalTasks = [];

    private sealed record PendingTerminalTask(TerminalTab Tab, TerminalView View, TerminalProfile Profile,
        string Folder, string Command, Action<int, string> Finished, long Deadline);

    private bool PrepareTerminalTask(TerminalTab? tab, string key, string title, string folder, string command,
        Action<int, string> finished, string? shell)
    {
        var view = tab?.Views.FirstOrDefault();
        if (view is { IsRunning: true })
        {
            if (taskWatches.Any(each => each.View == view && each.Before == TaskTerminalLaunch.ProcessExit))
                return true;
            if (view.Screen.MarksSeen)
                return false;
        }

        var profile = (view is { IsRunning: true } ? view.Profile : null) ??
            (shell is { Length: > 0 } ? terminals.ProfileCalled(shell) : null) ??
            terminals.UsualProfile ?? terminalPanel.DefaultProfile ?? terminalPanel.Profiles.FirstOrDefault();
        if (profile is not { Kind: TerminalProfileKind.Shell })
            return false;

        if (view is not { IsRunning: true })
        {
            if (tab is not null)
                terminalPanel.CloseTab(tab);
            tab = OpenTerminalTab(profile, folder);
            tab.Tag = key;
            tab.Renamed = title;
            view = tab.FocusedView;
        }
        else if (!HexPanelReveal.Quiet)
        {
            // An agent's task goes on in its tab behind the one that's up
            terminalPanel.Select(tab!);
            terminalPanel.FocusPane(view);
        }
        if (view is null || tab is null)
            return true;

        // Keep only the newest request for a shell still starting.
        int watch = taskWatches.FindIndex(each => each.View == view);
        pendingTerminalTasks.RemoveAll(each => each.View == view);

        var task = new PendingTerminalTask(tab, view, profile, folder, command, finished,
            System.Environment.TickCount64 + TaskShellStartupMs);
        string? reason = TerminalIntegration.MissingMarksReason(profile, terminals.Settings.ShellIntegration);
        if (view.Process is null)
            reason ??= "the interactive shell could not start";
        if (reason is not null)
            StartTaskProcess(task, reason);
        else
        {
            if (watch < 0)
                WatchTask(view, finished);
            else
                taskWatches[watch] = (view, view.Screen.Finished, finished);
            pendingTerminalTasks.Add(task);
        }
        return true;
    }

    private void UpdatePendingTerminalTasks()
    {
        for (int i = pendingTerminalTasks.Count - 1; i >= 0; i--)
        {
            var task = pendingTerminalTasks[i];
            if (!task.View.IsRunning || !task.Tab.Views.Contains(task.View) || !terminalPanel.Tabs.Contains(task.Tab))
            {
                pendingTerminalTasks.RemoveAt(i);
                continue;
            }

            var launch = TaskTerminalLaunch.Choose(task.View.Screen,
                System.Environment.TickCount64 >= task.Deadline);
            if (launch == TaskTerminalLaunch.Route.Wait)
                continue;

            pendingTerminalTasks.RemoveAt(i);
            if (launch == TaskTerminalLaunch.Route.Process)
                StartTaskProcess(task, "the shell did not report integration marks");
            else
                task.View.Send(task.Command + "\r");
        }
    }

    private void StartTaskProcess(PendingTerminalTask task, string reason)
    {
        var (tab, view, profile, folder, command, finished, _) = task;
        Log.Info($"[Tasks] Using the process exit code for '{tab.Title}' because {reason}.");
        taskWatches.RemoveAll(each => each.View == view);
        taskWatches.Add((view, TaskTerminalLaunch.ProcessExit, (code, _) => finished(code, view.Screen.AllText())));
        try
        {
            view.StartTaskProcess(TaskTerminalLaunch.Command(profile, command), folder,
                terminalPanel.EnvironmentOf?.Invoke(profile));
        }
        catch (Exception error)
        {
            view.Feed($"\u001b[31m{error.Message}\u001b[0m\r\n");
            view.End(1);
        }
    }
}
