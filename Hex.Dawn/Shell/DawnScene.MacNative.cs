using System.Collections.Concurrent;
using System.Globalization;

using Hex.Core;

using Horizon.Platform;

namespace Hex.Dawn;

// Self-contained macOS native ecosystem coordinator.
// Wires hex:// deep links, NSUserActivity Handoff, CoreSpotlight indexing, two-way Finder color tag sync,
// menu-bar status item, actionable OS notifications for agent approvals, macOS Services, and Continuity Camera
// onto the simulation thread without blocking or allocating when idle.
internal sealed partial class DawnScene
{
    private const float MAC_HANDOFF_SYNC_SECONDS = 1.0f;

    private static readonly (string Id, string Title)[] MacStatusActionsNormal =
    [
        ("focus_hex", "Show Hex"),
        ("toggle_focus_mode", "Stage Focus Mode"),
        ("quick_note", "Quick Note"),
        ("open_agents", "Agents Panel")
    ];

    private static readonly (string Id, string Title)[] MacStatusActionsFocus =
    [
        ("focus_hex", "Show Hex"),
        ("toggle_focus_mode", "Exit Stage Focus Mode"),
        ("quick_note", "Quick Note"),
        ("open_agents", "Agents Panel")
    ];

    private readonly ConcurrentQueue<Action> macNativeQueue = new();
    private readonly Dictionary<string, (HexAgentChat Chat, HexAgentEntry Entry)> macPendingNotifications = new(StringComparer.Ordinal);
    private readonly List<string> macExpiredNotificationIds = [];

    private bool macNativeInitialized;
    private float macHandoffWait;
    private MacSpotlightIndex? macSpotlight;

    // Cached status-item signature so steady ticks make 0 allocations and 0 P/Invoke calls.
    private int macStatusRunning = -1;
    private int macStatusWaiting = -1;
    private bool macStatusFocus;
    private bool macStatusInitialized;

    /// <summary>Initializes macOS native ecosystem integrations (URL router, status item, notifications, Services, Continuity Camera, Finder tags, Handoff, CoreSpotlight).</summary>
    internal void InitMacNative()
    {
        InitWorkActivity();
        if (macNativeInitialized)
            return;

        macNativeInitialized = true;
        macHandoffWait = 0.0f;
        macStatusInitialized = false;

        if (!options.SelfTest)
        {
            MacOpenDocuments.SetTargetWakeup(() =>
            {
                Engine.WindowManager?.BringToFront();
                Engine.WindowManager?.Wake();
            });
            MacOpenDocuments.Install(Take);
            explorer.FoldersChanged += OnMacWorkspaceChanged;

            PlatformMacServices.StatusItemAction += OnMacStatusItemAction;
            PlatformMacServices.ServiceInvoked += OnMacServiceInvoked;
            PlatformMacServices.ContinuityImageReceived += OnMacContinuityImageReceived;
            PlatformNotifications.ActionInvoked += OnMacNotificationAction;
        }

        if (OperatingSystem.IsMacOS() && !options.SelfTest)
        {
            macSpotlight = new MacSpotlightIndex();
            IndexCurrentWorkspaceSpotlight();
            ScheduleFinderTagSync();
        }

        FollowHapticsSetting();

        // The packages' own parts (docs/macos-native-plan-2.md, section 6.3). Notifications go through
        // PlatformNotifications, which a Windows provider serves as well, so their hooks run everywhere
        InitMacNotify();
        if (OperatingSystem.IsMacOS())
        {
            InitMacPacing();
            InitMacSystem();
            InitMacSpelling();
        }
    }

    /// <summary>
    /// Every simulation tick: drains incoming <c>hex://</c>, Spotlight, Handoff, status item, Services,
    /// Continuity Camera, and notification actions, updates status-bar extra and agent notifications,
    /// and periodically refreshes macOS <c>NSUserActivity</c> and CoreSpotlight batches.
    /// Zero allocations when idle.
    /// </summary>
    internal void UpdateMacNative(float dt)
    {
        UpdateWorkActivity();
        FollowHapticsSetting();
        UpdateMacNotify(dt);
        if (OperatingSystem.IsMacOS())
            UpdateMacSystem(dt);

        while (MacOpenDocuments.TryDequeueTarget(out HexUrlTarget target))
            HandleHexUrlTarget(target);

        while (macNativeQueue.TryDequeue(out Action? action))
            action();

        DrainFinderTagSync();

        if (!options.SelfTest)
        {
            if (PlatformMacServices.IsSupported)
                UpdateMacStatusItem();

            if (PlatformNotifications.IsSupported)
                UpdateMacAgentNotifications();
        }

        if (!OperatingSystem.IsMacOS() || options.SelfTest)
            return;

        macSpotlight?.Update(dt);

        macHandoffWait -= dt;
        if (macHandoffWait <= 0.0f)
        {
            macHandoffWait = MAC_HANDOFF_SYNC_SECONDS;
            SyncMacUserActivity();
        }
    }

    /// <summary>Tears down macOS native ecosystem integrations cleanly on scene disposal.</summary>
    internal void DisposeMacNative()
    {
        DisposeWorkActivity();
        if (!macNativeInitialized)
            return;

        macNativeInitialized = false;
        explorer.FoldersChanged -= OnMacWorkspaceChanged;
        PlatformMacServices.StatusItemAction -= OnMacStatusItemAction;
        PlatformMacServices.ServiceInvoked -= OnMacServiceInvoked;
        PlatformMacServices.ContinuityImageReceived -= OnMacContinuityImageReceived;
        PlatformNotifications.ActionInvoked -= OnMacNotificationAction;
        MacOpenDocuments.SetTargetWakeup(null);
        DisposeMacUserActivity();
        macSpotlight?.Dispose();
        macSpotlight = null;
        macPendingNotifications.Clear();
        macExpiredNotificationIds.Clear();
    }

    // The hooks the native packages give bodies to, each in a file of its own. One with no body compiles to nothing.
    // DawnScene.MacPacing.cs (frame pacing), DawnScene.MacNotify.cs (notifications, on every system),
    // DawnScene.MacSystem.cs (system services), DawnScene.MacSpelling.cs (the system's spell checker)
    partial void InitMacPacing();
    partial void InitMacNotify();
    partial void UpdateMacNotify(float dt);
    partial void InitMacSystem();
    partial void UpdateMacSystem(float dt);
    partial void InitMacSpelling();

    // The haptics setting is the engine's policy for every pulse, whichever system gives them. A volatile write a tick
    private void FollowHapticsSetting() => PlatformHaptics.Policy = HexSettings.HapticPolicyOf(settings.Haptics);

    /// <summary>What the system says of Hex's notifications, for the settings window's row.</summary>
    internal static string NotificationPermissionText() => PlatformNotifications.Permission switch
    {
        NotificationPermission.Granted => Said("settings_catalog.notify_permission_granted"),
        NotificationPermission.Denied => Said("settings_catalog.notify_permission_denied"),
        NotificationPermission.NotAsked => Said("settings_catalog.notify_permission_not_asked"),
        _ => Said("settings_catalog.notify_permission_unavailable")
    };

    /// <summary>Opens the system's own settings for notifications, a Mac's or Windows'. Nothing anywhere else.</summary>
    internal void OpenSystemNotificationSettings()
    {
        string? page = OperatingSystem.IsMacOS() ? "x-apple.systempreferences:com.apple.Notifications-Settings.extension"
            : OperatingSystem.IsWindows() ? "ms-settings:notifications"
            : null;
        if (page is null)
            return;

        try
        {
            System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo(page) { UseShellExecute = true });
        }
        catch (Exception e) when (e is System.ComponentModel.Win32Exception or InvalidOperationException)
        {
            Horizon.Logging.Log.Warning($"[Hex] The system's notification settings didn't open: {e.Message}");
        }
    }

    private void EnqueueMacNativeWork(Action action)
    {
        macNativeQueue.Enqueue(action);
        Engine.WindowManager?.Wake();
    }

    private void OnMacStatusItemAction(string actionId) =>
        EnqueueMacNativeWork(() => HandleMacStatusItemAction(actionId));

    internal void HandleMacStatusItemAction(string actionId)
    {
        switch (actionId)
        {
            case "focus_hex":
            case "open_hex":
                Engine.WindowManager?.BringToFront();
                break;

            case "toggle_focus_mode":
                Engine.WindowManager?.BringToFront();
                ToggleFocusMode();
                break;

            case "quick_note":
                Engine.WindowManager?.BringToFront();
                ShowQuickNote();
                break;

            case "open_agents":
                Engine.WindowManager?.BringToFront();
                if (AgenticEnabled)
                    ShowAgentsPanel();
                else
                    Say(Said("no_ai.no_agentic"));
                break;
        }
    }

    private void OnMacServiceInvoked(string kind, string payload) =>
        EnqueueMacNativeWork(() => HandleMacServiceInvoked(kind, payload));

    internal void HandleMacServiceInvoked(string kind, string payload)
    {
        if (string.IsNullOrWhiteSpace(kind))
            return;

        string trimmed = (payload ?? string.Empty).Trim();
        Engine.WindowManager?.BringToFront();

        if (kind.Equals("askHexAgent", StringComparison.OrdinalIgnoreCase))
        {
            HandleMacAgentTarget(new HexUrlTarget(HexUrlAction.Agent, null, 0, 0, null, trimmed, null));
        }
        else if (kind.Equals("openInHex", StringComparison.OrdinalIgnoreCase))
        {
            if (trimmed.Length == 0)
                return;

            if (Directory.Exists(trimmed))
                explorer.OpenFolder(trimmed);
            else if (File.Exists(trimmed))
                Open(trimmed);
            else
                Notify(Said("remote.missing", ("path", trimmed)));
        }
    }

    private void OnMacContinuityImageReceived(string path) =>
        EnqueueMacNativeWork(() => HandleMacContinuityImage(path));

    internal void HandleMacContinuityImage(string path)
    {
        if (string.IsNullOrWhiteSpace(path) || !File.Exists(path))
            return;

        Engine.WindowManager?.BringToFront();
        if (IsPicture(path))
            OpenPicture(path);
        else
            Open(path);

        Say($"Imported from Continuity Camera: {Path.GetFileName(path)}");
    }

    private void OnMacNotificationAction(PlatformNotificationAction action) =>
        EnqueueMacNativeWork(() => HandleMacNotificationAction(action));

    internal void HandleMacNotificationAction(PlatformNotificationAction action)
    {
        if (action is null || string.IsNullOrEmpty(action.NotificationId))
            return;

        if (!macPendingNotifications.TryGetValue(action.NotificationId, out var target))
        {
            Engine.WindowManager?.BringToFront();
            if (AgenticEnabled)
                ShowAgentsPanel();
            return;
        }

        macPendingNotifications.Remove(action.NotificationId);
        PlatformNotifications.Clear(action.NotificationId);

        if (HexAgentChat.IsPending(target.Entry))
        {
            if (string.Equals(action.ActionId, "primary", StringComparison.OrdinalIgnoreCase)
                || string.Equals(action.ActionId, "allow", StringComparison.OrdinalIgnoreCase))
            {
                target.Chat.Decide(target.Entry, true);
                return;
            }

            if (string.Equals(action.ActionId, "secondary", StringComparison.OrdinalIgnoreCase)
                || string.Equals(action.ActionId, "deny", StringComparison.OrdinalIgnoreCase))
            {
                target.Chat.Decide(target.Entry, false);
                return;
            }
        }

        Engine.WindowManager?.BringToFront();
        if (AgenticEnabled)
        {
            ShowAgentsPanel();
            OpenAgentChat(target.Chat);
        }
    }

    private void UpdateMacStatusItem()
    {
        int running = 0;
        int waiting = 0;
        IReadOnlyList<HexAgentSession> sessions = hub.Sessions;
        for (int i = 0; i < sessions.Count; i++)
        {
            HexAgentChat chat = sessions[i].Chat;
            if (chat.Running)
                running++;

            if (chat.HasPending)
            {
                IReadOnlyList<HexAgentEntry> entries = chat.Entries;
                for (int j = 0; j < entries.Count; j++)
                {
                    HexAgentEntry entry = entries[j];
                    if ((entry.Kind == HexAgentEntryKind.Approval || entry.Kind == HexAgentEntryKind.Question) && HexAgentChat.IsPending(entry))
                        waiting++;
                }
            }
        }

        bool focus = focusModeActive;
        if (macStatusInitialized && running == macStatusRunning && waiting == macStatusWaiting && focus == macStatusFocus)
            return;

        macStatusInitialized = true;
        macStatusRunning = running;
        macStatusWaiting = waiting;
        macStatusFocus = focus;

        string badge = waiting > 0 ? waiting.ToString(CultureInfo.InvariantCulture) : string.Empty;
        string statusLine = waiting > 0
            ? (waiting == 1 ? "1 agent approval waiting" : $"{waiting} agent approvals waiting")
            : running > 0
                ? (running == 1 ? "1 agent working" : $"{running} agents working")
                : "Hex idle";

        PlatformMacServices.UpdateStatusItem(badge, running > 0, statusLine, focus ? MacStatusActionsFocus : MacStatusActionsNormal);
    }

    private void UpdateMacAgentNotifications()
    {
        // Clear notifications whose approvals were already resolved in the editor.
        if (macPendingNotifications.Count > 0)
        {
            macExpiredNotificationIds.Clear();
            foreach (var pair in macPendingNotifications)
            {
                if (!HexAgentChat.IsPending(pair.Value.Entry))
                    macExpiredNotificationIds.Add(pair.Key);
            }

            for (int i = 0; i < macExpiredNotificationIds.Count; i++)
            {
                string id = macExpiredNotificationIds[i];
                macPendingNotifications.Remove(id);
                PlatformNotifications.Clear(id);
            }
        }

        // Only post OS notifications while Hex is unfocused so active sessions aren't spammed.
        if (Engine.WindowManager is not { IsFocused: false })
            return;

        IReadOnlyList<HexAgentSession> sessions = hub.Sessions;
        for (int i = 0; i < sessions.Count; i++)
        {
            HexAgentChat chat = sessions[i].Chat;
            if (!chat.HasPending)
                continue;

            IReadOnlyList<HexAgentEntry> entries = chat.Entries;
            for (int j = 0; j < entries.Count; j++)
            {
                HexAgentEntry entry = entries[j];
                if (entry.Kind != HexAgentEntryKind.Approval || !HexAgentChat.IsPending(entry))
                    continue;

                string id = string.Create(CultureInfo.InvariantCulture, $"hex-approval-{chat.Id}-{j}");
                if (macPendingNotifications.ContainsKey(id))
                    continue;

                macPendingNotifications[id] = (chat, entry);
                PlatformNotifications.Post(new PlatformNotificationRequest(
                    Id: id,
                    Title: "Hex Agent Approval",
                    Subtitle: chat.Shown,
                    Body: OneLine(entry.Text, 160),
                    Category: "hex.agent.approval",
                    PrimaryActionTitle: "Allow",
                    SecondaryActionTitle: "Deny",
                    TimeSensitive: true));
            }
        }
    }

    /// <summary>Dispatches a parsed <c>hex://</c>, CoreSpotlight, or Handoff target on the simulation thread.</summary>
    internal void HandleHexUrlTarget(HexUrlTarget target)
    {
        switch (target.Action)
        {
            case HexUrlAction.OpenFile:
                HandleMacOpenFileTarget(target);
                break;

            case HexUrlAction.OpenWorkspace:
                HandleMacOpenWorkspaceTarget(target);
                break;

            case HexUrlAction.QuickNote:
                HandleMacQuickNoteTarget(target);
                break;

            case HexUrlAction.Agent:
                HandleMacAgentTarget(target);
                break;
        }
    }

    private void HandleMacOpenFileTarget(HexUrlTarget target)
    {
        if (string.IsNullOrWhiteSpace(target.Path))
            return;

        if (!File.Exists(target.Path))
        {
            Notify(Said("remote.missing", ("path", target.Path)));
            return;
        }

        OpenAt(target.Path, Math.Max(0, target.Line - 1), Math.Max(0, target.Column - 1));
        Say(Said("remote.opened", ("name", Path.GetFileName(target.Path))));
    }

    private void HandleMacOpenWorkspaceTarget(HexUrlTarget target)
    {
        if (string.IsNullOrWhiteSpace(target.Path))
            return;

        if (File.Exists(target.Path) && target.Path.EndsWith(HexWorkspace.EXTENSION, StringComparison.OrdinalIgnoreCase))
        {
            explorer.OpenWorkspaceFile(target.Path);
            return;
        }

        if (Directory.Exists(target.Path))
        {
            explorer.OpenFolder(target.Path);
            return;
        }

        Notify(Said("remote.missing", ("path", target.Path)));
    }

    private void HandleMacQuickNoteTarget(HexUrlTarget target)
    {
        ShowQuickNote();
        if (string.IsNullOrWhiteSpace(target.Text) || quickNoteEditor is null)
            return;

        string existing = quickNoteEditor.Text;
        string addition = target.Text.Trim();
        string updated = string.IsNullOrWhiteSpace(existing)
            ? addition
            : existing.EndsWith('\n')
                ? existing + addition
                : existing + "\n" + addition;

        quickNoteEditor.Text = updated;
        quickNoteLastVersion = quickNoteEditor.Document.Version;
        int lastLine = Math.Max(0, quickNoteEditor.Document.LineCount - 1);
        quickNoteEditor.GoTo(lastLine, quickNoteEditor.Document.LineAt(lastLine).Length);
        RefreshQuickNoteChips();
        ScheduleQuickNoteSave();
    }

    private void HandleMacAgentTarget(HexUrlTarget target)
    {
        if (!AgenticEnabled)
        {
            Say(Said("no_ai.no_agentic"));
            return;
        }

        ShowAgentsPanel();

        if (!string.IsNullOrWhiteSpace(target.Chat))
        {
            if (int.TryParse(target.Chat.Trim(), NumberStyles.Integer, CultureInfo.InvariantCulture, out int chatId)
                && ChatById(chatId) is { } byId)
            {
                OpenAgentChat(byId);
            }
            else
            {
                for (int i = 0; i < agentChats.Count; i++)
                {
                    if (string.Equals(agentChats[i].Shown, target.Chat.Trim(), StringComparison.OrdinalIgnoreCase))
                    {
                        OpenAgentChat(agentChats[i]);
                        break;
                    }
                }
            }
        }

        // Prefill the agent composer without auto-submitting untrusted external URL prompts.
        if (!string.IsNullOrWhiteSpace(target.Prompt) && agentsInput is not null)
        {
            string prompt = target.Prompt.Trim();
            agentsInput.Text = prompt;
            int lastLine = Math.Max(0, agentsInput.Document.LineCount - 1);
            agentsInput.GoTo(lastLine, agentsInput.Document.LineAt(lastLine).Length);
            agentsInput.Focus();
        }
    }

    private void OnMacWorkspaceChanged()
    {
        if (!OperatingSystem.IsMacOS() || options.SelfTest)
            return;

        IndexCurrentWorkspaceSpotlight();
        ScheduleFinderTagSync();
        macHandoffWait = 0.0f;
    }

    private void IndexCurrentWorkspaceSpotlight()
    {
        if (macSpotlight is null)
            return;

        string? workspaceName = explorer.workspace.IsEmpty ? null : explorer.workspace.Name;
        if (!string.IsNullOrWhiteSpace(explorer.workspace.FilePath))
            macSpotlight.EnqueueWorkspace(explorer.workspace.FilePath, workspaceName);

        IReadOnlyList<string> folders = explorer.workspace.Folders;
        for (int i = 0; i < folders.Count; i++)
            macSpotlight.EnqueueWorkspace(folders[i], workspaceName);
    }

    /// <summary>Queues a recently opened file for throttled macOS CoreSpotlight indexing.</summary>
    private void IndexMacSpotlightRecentFile(string fullPath)
    {
        if (macSpotlight is null || options.SelfTest || !OperatingSystem.IsMacOS())
            return;

        string? workspaceName = explorer.workspace.IsEmpty ? null : explorer.workspace.Name;
        macSpotlight.EnqueueRecentFile(fullPath, workspaceName);
    }
}
