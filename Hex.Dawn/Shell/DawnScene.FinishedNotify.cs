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
        IReadOnlyList<HexAgentSession> sessions = agentic?.Sessions ?? [];
        for (int i = 0; i < sessions.Count; i++)
        {
            HexAgentChat chat = sessions[i].Chat;
            if (FinishedNotifications.RecordAgentEnd(chat, startedFinishedNotifications, notifiedAgentTurns)
                && post && !chat.Stopped)
            {
                FinishedNotifications.PostAgent(PlatformNotifications.Current, chat, CurrentNativeWorkspace);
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
        FinishedNotifications.PostTask(PlatformNotifications.Current, code, workspace,
            workspace is null ? string.Empty : explorer.workspace.Name, message);
    }
}

internal static class FinishedNotifications
{
    internal static bool ShouldPost(bool supported, bool focused, bool enabled) => supported && !focused && enabled;

    internal static string Group(string? workspace) => workspace is null ? "hex" : "workspace:" + workspace;

    internal static bool RecordAgentEnd(HexAgentChat chat, long started, Dictionary<int, long> observed)
    {
        long ended = chat.Ended;
        if (chat.Running || ended < started || observed.GetValueOrDefault(chat.Id) == ended)
            return false;
        observed[chat.Id] = ended;
        return true;
    }

    internal static void PostAgent(IPlatformNotifications transport, HexAgentChat chat, string? workspace)
    {
        string id = FormattableString.Invariant($"hex-agent-finished-{Environment.ProcessId}-{chat.Id}-{chat.Ended}");
        transport.Post(new PlatformNotificationRequest(id,
            chat.Failed ? "Hex Agent Failed" : "Hex Agent Finished", chat.Shown,
            Group: Group(workspace), Body: string.Empty));
    }

    internal static void PostTask(IPlatformNotifications transport, int code, string? workspace, string workspaceName, string message) =>
        transport.Post(new PlatformNotificationRequest(
            "hex-task-finished-" + Guid.NewGuid().ToString("N"),
            code == 0 ? "Hex Task Finished" : "Hex Task Failed",
            workspaceName,
            message, Group: Group(workspace)));
}
