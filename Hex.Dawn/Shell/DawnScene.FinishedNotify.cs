using System.Globalization;

using Horizon.Platform;

namespace Hex.Dawn;

internal sealed partial class DawnScene
{
    private readonly Dictionary<int, long> notifiedAgentTurns = [];
    private long startedFinishedNotifications = long.MaxValue;
    private bool taskFailureWaiting, taskFailureNeedsFlash;

    private string? CurrentNativeWorkspace => explorer.workspace.FilePath ?? explorer.workspace.Folders.FirstOrDefault();

    // The platform hooks call this once when the scene starts. Restored turns predate this observation.
    private void InitFinishedNotifications()
    {
        if (startedFinishedNotifications == long.MaxValue)
            startedFinishedNotifications = Environment.TickCount64;
    }

    private void UpdateFinishedNotifications()
    {
        bool focused = Engine.WindowManager.IsFocused;
        if (focused)
            taskFailureWaiting = taskFailureNeedsFlash = false;

        bool post = FinishedNotifications.ShouldPost(PlatformNotifications.IsSupported, focused, settings.NotifyAgentFinished);
        IReadOnlyList<HexAgentSession> sessions = hub.Sessions;
        for (int i = 0; i < sessions.Count; i++)
        {
            HexAgentChat chat = sessions[i].Chat;
            long ended = chat.Ended;
            if (chat.Running || ended < startedFinishedNotifications || notifiedAgentTurns.GetValueOrDefault(chat.Id) == ended)
                continue;

            notifiedAgentTurns[chat.Id] = ended;
            if (post && !chat.Stopped)
            {
                string id = FormattableString.Invariant($"hex-agent-finished-{Environment.ProcessId}-{chat.Id}-{ended}");
                PlatformNotifications.Post(new PlatformNotificationRequest(id,
                    chat.Failed ? "Hex Agent Failed" : "Hex Agent Finished", chat.Shown,
                    Group: FinishedNotifications.Group(CurrentNativeWorkspace), Body: string.Empty));
            }
        }
    }

    private void NoteFinishedTask(int code)
    {
        if (options.SelfTest || startedFinishedNotifications == long.MaxValue || Engine.WindowManager.IsFocused)
            return;

        if (code != 0)
            taskFailureWaiting = taskFailureNeedsFlash = true;

        if (!FinishedNotifications.ShouldPost(PlatformNotifications.IsSupported, focused: false, settings.NotifyTaskFinished))
            return;

        string? workspace = CurrentNativeWorkspace;
        string message = code == 0 ? string.Empty : Said("terminal_page.task_ended", ("code", code.ToString(CultureInfo.InvariantCulture)));
        PlatformNotifications.Post(new PlatformNotificationRequest(
            "hex-task-finished-" + Guid.NewGuid().ToString("N"),
            code == 0 ? "Hex Task Finished" : "Hex Task Failed",
            workspace is null ? string.Empty : explorer.workspace.Name,
            message, Group: FinishedNotifications.Group(workspace)));
    }
}

internal static class FinishedNotifications
{
    internal static bool ShouldPost(bool supported, bool focused, bool enabled) => supported && !focused && enabled;

    internal static string Group(string? workspace) => workspace is null ? "hex" : "workspace:" + workspace;
}
