using System.Text;

using Horizon.Logging;
using Horizon.Platform;

namespace Hex.Dawn;

internal sealed partial class DawnScene
{
    private readonly MacApprovalNotifications macApprovals = new();
    private bool macNotifyInitialized, macPermissionRequested;

    partial void InitMacNotify()
    {
        if (options.SelfTest)
            return;

        macNotifyInitialized = true;
        PlatformNotifications.ActionInvoked += OnMacNotificationAction;
        if (OperatingSystem.IsMacOS())
            InitFinishedNotifications();
    }

    partial void UpdateMacNotify(float dt)
    {
        if (!macNotifyInitialized)
            return;

        if (OperatingSystem.IsMacOS())
            UpdateFinishedNotifications();

        IPlatformNotifications transport = PlatformNotifications.Current;
        if (!transport.IsSupported)
            return;

        if (OperatingSystem.IsMacOS() && !macPermissionRequested)
        {
            macPermissionRequested = true;
            transport.RequestPermission();
        }

        macApprovals.ClearResolved(transport);
        if (!AgenticEnabled || !HasAgentHub || Engine.WindowManager is not { IsFocused: false })
            return;

        bool mac = OperatingSystem.IsMacOS();
        IReadOnlyList<HexAgentSession> sessions = agentic?.Sessions ?? [];
        for (int i = 0; i < sessions.Count; i++)
        {
            HexAgentChat chat = sessions[i].Chat;
            if (chat.HasPending)
                macApprovals.Publish(transport, chat, mac ? CurrentNativeWorkspace : null, mac);
        }
    }

    partial void DisposeMacNotify()
    {
        if (!macNotifyInitialized)
            return;

        macNotifyInitialized = macPermissionRequested = false;
        PlatformNotifications.ActionInvoked -= OnMacNotificationAction;
        macApprovals.ClearAll(PlatformNotifications.Current);
    }

    private void OnMacNotificationAction(PlatformNotificationAction action) =>
        EnqueueMacNativeWork(() =>
        {
            if (macNotifyInitialized)
                HandleMacNotificationAction(action);
        });

    internal void HandleMacNotificationAction(PlatformNotificationAction action)
    {
        if (action is null || string.IsNullOrEmpty(action.NotificationId))
            return;

        if (macApprovals.Handle(PlatformNotifications.Current, action, out HexAgentChat? chat))
            return;

        Engine.WindowManager?.BringToFront();
        if (AgenticEnabled)
        {
            ShowAgentsPanel();
            if (chat is not null)
                OpenAgentChat(chat);
        }
    }

    private void ListMacNotifications() => _ = ReportMacNotifications();

    private async Task ReportMacNotifications()
    {
        IPlatformNotifications transport = PlatformNotifications.Current;
        string status;
        string? details = null;
        try
        {
            IReadOnlyList<PlatformDeliveredNotification> delivered =
                await transport.GetDeliveredAsync().WaitAsync(TimeSpan.FromSeconds(5)).ConfigureAwait(false);
            status = $"Notification permission: {transport.Permission}. Delivered: {delivered.Count}.";
            if (delivered.Count > 0)
            {
                var list = new StringBuilder();
                foreach (PlatformDeliveredNotification item in delivered)
                    list.Append(item.Id).Append(" | ").Append(item.Title).Append(" | ").AppendLine(item.Group);
                details = list.ToString().TrimEnd();
            }
        }
        catch (Exception e)
        {
            status = $"Could not list macOS notifications: {e.Message}";
        }

        Log.Info("[Notifications] " + status + (details is null ? string.Empty : "\n" + details));
        EnqueueMacNativeWork(() =>
        {
            if (macNotifyInitialized)
                Say(status, details: details);
        });
    }
}

internal sealed class MacApprovalNotifications
{
    private readonly Dictionary<string, (HexAgentChat Chat, HexAgentEntry Entry)> pending = new(StringComparer.Ordinal);
    private readonly HashSet<HexAgentEntry> posted = [];
    private readonly List<string> resolved = [];

    internal void Publish(IPlatformNotifications transport, HexAgentChat chat, string? workspace, bool mac)
    {
        IReadOnlyList<HexAgentEntry> entries = chat.Entries;
        for (int i = 0; i < entries.Count; i++)
        {
            HexAgentEntry entry = entries[i];
            if (entry.Kind != HexAgentEntryKind.Approval || !HexAgentChat.IsPending(entry) || !posted.Add(entry))
                continue;

            string id = "hex-approval-" + Guid.NewGuid().ToString("N");
            pending.Add(id, (chat, entry));
            transport.Post(new PlatformNotificationRequest(
                Id: id,
                Title: "Hex Agent Approval",
                Subtitle: chat.Shown,
                Body: DawnScene.OneLine(entry.Text, 160),
                Category: "hex.agent.approval",
                PrimaryActionTitle: mac ? "Approve" : "Allow",
                SecondaryActionTitle: "Deny",
                Group: mac ? FinishedNotifications.Group(workspace) : string.Empty,
                Urgency: NotificationUrgency.TimeSensitive));
        }
    }

    internal bool Handle(IPlatformNotifications transport, PlatformNotificationAction action, out HexAgentChat? chat)
    {
        chat = null;
        if (!pending.TryGetValue(action.NotificationId, out var target))
            return false;

        chat = target.Chat;
        Remove(transport, action.NotificationId, target.Entry);
        return action.ActionId.ToLowerInvariant() switch
        {
            "primary" or "allow" => target.Chat.Decide(target.Entry, true),
            "secondary" or "deny" => target.Chat.Decide(target.Entry, false),
            _ => false
        };
    }

    internal void ClearResolved(IPlatformNotifications transport)
    {
        resolved.Clear();
        foreach (var pair in pending)
        {
            if (!HexAgentChat.IsPending(pair.Value.Entry))
                resolved.Add(pair.Key);
        }
        foreach (string id in resolved)
            Remove(transport, id, pending[id].Entry);
    }

    internal void ClearAll(IPlatformNotifications transport)
    {
        foreach (string id in pending.Keys)
            transport.Clear(id);
        pending.Clear();
        posted.Clear();
        resolved.Clear();
    }

    private void Remove(IPlatformNotifications transport, string id, HexAgentEntry entry)
    {
        pending.Remove(id);
        posted.Remove(entry);
        transport.Clear(id);
    }
}
