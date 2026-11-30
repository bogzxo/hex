using System.Numerics;

using Hex.Shell;

using Horizon.Core.Threading;
using Horizon.Rendering;
using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Drawing;

using Key = Horizon.Input.Key;

namespace Hex.Dawn;

// Dynamic title-bar Activity Pill and its origin-anchored overview popover. Aggregates background work items,
// language server startup, running extension programs, and active/waiting agent sessions with zero per-tick
// allocations when idle.
internal sealed partial class DawnScene
{
    private const float ACTIVITY_POPOVER_WIDTH = 340.0f;
    private const float ACTIVITY_POPOVER_GAP = 6.0f;
    private const int ACTIVITY_POPOVER_Z = 55;
    private const float ACTIVITY_POPOVER_REFRESH = 0.35f;

    private const string ACTIVITY_LSP_LABEL = "Starting language server";
    private const string ACTIVITY_RUNNING_LABEL = "Running";
    private const string ACTIVITY_TASK_LABEL = "Running task";
    private const string ACTIVITY_ONE_AGENT = "Agent working";
    private const string ACTIVITY_ONE_WAITING = "Agent waiting";

    private HexActivityPill? activityPill;
    private ActivityPopoverPanel? activityPopover;
    private StackPanel? activityPopoverRows;
    private bool activityPopoverOpen;
    private bool activityPopoverClosing;
    private UIComponent? activityPopoverFocusBefore;
    private UISpring activityPopoverScaleSpring = new(0.94f);
    private UISpring activityPopoverOffsetYSpring = new(4.0f);
    private UISpring activityPopoverOpacitySpring = new(0.0f);

    private bool activityEndedSucceeded;
    private bool activityEndedFailed;
    private WorkItem? activityLastFailed;
    private bool activityWasRunning;
    private bool activityPopoverDirty;
    private float activityPopoverRefreshIn;
    private bool activityPointerWasDown;

    // Cached formatted labels so steady active ticks allocate 0 bytes.
    private int cachedWorkLabelCount;
    private string? cachedWorkLabelTitle;
    private string cachedWorkLabel = string.Empty;

    private int cachedAgentsLabelCount;
    private string cachedAgentsLabel = string.Empty;

    private int cachedWaitingLabelCount;
    private string cachedWaitingLabel = string.Empty;

    /// <summary>Whether the floating Activity Overview popover is currently open.</summary>
    internal bool IsActivityPopoverOpen => activityPopoverOpen;

    /// <summary>Whether the Activity Overview popover is currently playing its spring exit animation.</summary>
    internal bool IsActivityPopoverClosing => activityPopoverClosing;

    /// <summary>The title-bar activity pill control, once built.</summary>
    internal HexActivityPill? ActivityPillControl => activityPill;

    /// <summary>Attaches the Dynamic Activity Pill to the title bar and registers its View commands.</summary>
    private void BuildActivityPill()
    {
        if (top is not TitleBar bar)
            return;

        activityPill = bar.Add(new HexActivityPill
        {
            OnPressed = ToggleActivityPopover
        });
        bar.LeadingAccessory = activityPill;
        if (OperatingSystem.IsMacOS() && Engine.WindowManager.NativeChrome)
            bar.IconFile = string.Empty;

        work.Ended += OnActivityWorkEnded;

        MenuItem overview = commands.Add("View/panels", "Toggle Activity Overview", ToggleActivityPopover, icon: "pulse");
        overview.PaletteOnly = true;
        overview.IsChecked = () => IsActivityPopoverOpen;

        MenuItem sounds = commands.Add("View/appearance", "Toggle Interface Sounds", ToggleInterfaceSounds, icon: "unmute");
        sounds.PaletteOnly = true;
        sounds.IsChecked = () => HexAcoustics.Enabled;
    }

    private void ToggleInterfaceSounds()
    {
        HexAcoustics.Enabled = !HexAcoustics.Enabled;
        if (HexAcoustics.Enabled)
            HexAcoustics.Play(HexAcousticKind.Detent);
        Say(HexAcoustics.Enabled ? "Interface sounds enabled." : "Interface sounds muted.");
    }

    private void OnActivityWorkEnded(WorkItem item)
    {
        if (!seenWork(item))
            return;

        if (item.State == WorkState.Failed)
        {
            activityLastFailed = item;
            activityEndedFailed = true;
            activityEndedSucceeded = false;
        }
        else if (item.State == WorkState.Succeeded)
        {
            activityEndedSucceeded = true;
            activityEndedFailed = false;
        }

        activityPopoverDirty = true;
    }

    /// <summary>Opens or closes the floating Activity Overview card beneath the title bar.</summary>
    internal void ToggleActivityPopover()
    {
        if (IsActivityPopoverOpen)
            CloseActivityPopover();
        else
            OpenActivityPopover();
    }

    private void OpenActivityPopover()
    {
        if (activityPill is null)
            return;

        if (activityPopover is null)
        {
            activityPopover = chrome.Root.Add(new ActivityPopoverPanel
            {
                Anchor = Origin.Top,
                Pivot = Origin.Top,
                ZOffset = ACTIVITY_POPOVER_Z,
                Padding = new UIEdges(12.0f, 10.0f),
                Spacing = 6.0f,
                Size = new Vector2(ACTIVITY_POPOVER_WIDTH, 0.0f),
                Visible = false
            });

            var head = activityPopover.Add(new Panel { Fill = UIFill.Horizontal, Size = new Vector2(0.0f, 22.0f), Color = Vector4.Zero });
            head.Add(new Label { Text = "Activity", TextScale = 0.145f, Bold = true, Anchor = Origin.Left, Pivot = Origin.Left });
            head.Add(new Button
            {
                Icon = "close",
                Style = "button_flat",
                Size = new Vector2(22.0f, 22.0f),
                Anchor = Origin.Right,
                Pivot = Origin.Right,
                Animated = false,
                Tooltip = "Close Activity Overview",
                OnPressed = CloseActivityPopover
            });

            activityPopoverRows = activityPopover.Add(new StackPanel { Fill = UIFill.Horizontal, Spacing = 6.0f });
        }

        DressActivityPopover();
        activityPopoverFocusBefore = compositor.Focus;
        activityPopoverOpen = true;
        activityPopoverClosing = false;
        activityPopover.Closing = false;
        activityPopover.Enabled = true;
        activityPopover.Position = ActivityPopoverPosition();
        activityPopover.Visible = true;
        activityPill.Expanded = true;
        activityPopoverDirty = true;
        activityPopoverRefreshIn = 0.0f;
        activityPointerWasDown = Engine.Input.Mouse.IsDown(Horizon.Input.MouseButton.Left);
        RebuildActivityPopover();

        float speed = compositor.AnimationSpeed;
        if (speed <= 0.0f || !UIDrawList.Motion)
        {
            activityPopoverScaleSpring.Snap(1.0f);
            activityPopoverOffsetYSpring.Snap(0.0f);
            activityPopoverOpacitySpring.Snap(1.0f);
        }
        else
        {
            activityPopoverScaleSpring.Snap(0.94f);
            activityPopoverScaleSpring.SetTarget(1.0f);
            activityPopoverOffsetYSpring.Snap(4.0f);
            activityPopoverOffsetYSpring.SetTarget(0.0f);
            activityPopoverOpacitySpring.Snap(0.0f);
            activityPopoverOpacitySpring.SetTarget(1.0f);
        }

        ApplyActivityPopoverMotion();
        Engine.WindowManager?.RequestSmooth();
    }

    private void CloseActivityPopover()
    {
        if (!activityPopoverOpen && !activityPopoverClosing)
            return;

        activityPopoverOpen = false;
        if (activityPill is not null)
            activityPill.Expanded = false;

        UIComponent? restoreFocus = activityPopoverFocusBefore;
        activityPopoverFocusBefore = null;
        if (restoreFocus is { Module: not null, VisibleInHierarchy: true } && compositor.Focus != restoreFocus)
            restoreFocus.Focus();

        if (activityPopover is null || compositor.AnimationSpeed <= 0.0f || !UIDrawList.Motion)
        {
            HideActivityPopoverImmediately();
            activityPopoverClosing = false;
            Engine.WindowManager?.NoteChange();
            return;
        }

        activityPopoverClosing = true;
        activityPopover.Closing = true;
        activityPopover.Enabled = false;
        activityPopoverScaleSpring.SetTarget(0.96f);
        activityPopoverOffsetYSpring.SetTarget(4.0f);
        activityPopoverOpacitySpring.SetTarget(0.0f);
        Engine.WindowManager?.RequestSmooth();
    }

    private void HideActivityPopoverImmediately()
    {
        if (activityPopover is null)
            return;

        activityPopover.Closing = false;
        activityPopover.Enabled = true;
        activityPopover.Visible = false;
        activityPopover.Opacity = 1.0f;
        activityPopover.VisualScale = Vector2.One;
        activityPopover.VisualOffset = Vector2.Zero;
        activityPopoverScaleSpring.Snap(0.94f);
        activityPopoverOffsetYSpring.Snap(4.0f);
        activityPopoverOpacitySpring.Snap(0.0f);
    }

    private void ApplyActivityPopoverMotion()
    {
        if (activityPopover is null)
            return;

        float opacity = Math.Clamp(activityPopoverOpacitySpring.Value, 0.0f, 1.0f);
        float scale = Math.Clamp(activityPopoverScaleSpring.Value, 0.90f, 1.04f);
        activityPopover.Opacity = opacity;
        activityPopover.VisualScale = new Vector2(scale, scale);
        activityPopover.VisualOffset = new Vector2(0.0f, activityPopoverOffsetYSpring.Value);
    }

    private sealed class ActivityPopoverPanel : StackPanel
    {
        public bool Closing { get; set; }

        protected override bool HitTestVisible => !Closing && base.HitTestVisible;
    }

    private Vector2 ActivityPopoverPosition()
    {
        UIRect window = chrome.Root.Bounds;
        float half = ACTIVITY_POPOVER_WIDTH * 0.5f;
        float x = window.Width < ACTIVITY_POPOVER_WIDTH || activityPill is null
            ? window.Center.X
            : Math.Clamp(activityPill.Bounds.Center.X, window.Min.X + half, window.Max.X - half);
        return new Vector2(x - window.Center.X, -top.Bounds.Height - ACTIVITY_POPOVER_GAP);
    }

    private void DressActivityPopover()
    {
        if (activityPopover is null || compositor.Skin is not { } skin)
            return;

        bool square = Square(skin);
        Vector4 popupEdge = skin.Palette.IsDark ? new Vector4(1.0f, 1.0f, 1.0f, 0.22f) : new Vector4(1.0f, 1.0f, 1.0f, 0.68f);
        activityPopover.Color = skin.Palette.Raised;
        activityPopover.Radius = square ? 0.0f : skin.PopupRadius;
        activityPopover.Outline = Glassy && !square ? popupEdge : skin.BorderColor;
        activityPopover.Glass = Glassy ? PopupGlass : null;
        activityPopover.Lift = POPUP_LIFT;
    }

    /// <summary>
    /// Every tick: aggregates active work, language server startup, running extension programs, and agent sessions
    /// into <see cref="HexActivityPill"/> with zero heap allocations when idle or unchanged.
    /// </summary>
    private void UpdateActivityPill(float dt)
    {
        if (activityPill is null || compositor.Skin is not { } skin)
            return;

        int workCount = work.Active > 0 ? work.CountActive(seenWork) : 0;
        WorkItem? newestWork = workCount > 0 ? work.NewestActive(seenWork) : null;

        bool lspStarting = !LayoutTools && languages.Starting(document);
        bool extRunning = Volatile.Read(ref extensions.programsRunning) > 0;
        bool taskRunning = taskWatches.Count > 0;

        int agentsRunning = 0;
        int agentsWaiting = 0;
        IReadOnlyList<HexAgentSession> sessions = hub.Sessions;
        for (int i = 0; i < sessions.Count; i++)
        {
            HexAgentChat chat = sessions[i].Chat;
            if (chat.Running)
                agentsRunning++;

            if (chat.HasPending)
            {
                IReadOnlyList<HexAgentEntry> entries = chat.Entries;
                for (int j = 0; j < entries.Count; j++)
                {
                    HexAgentEntry entry = entries[j];
                    if ((entry.Kind == HexAgentEntryKind.Approval || entry.Kind == HexAgentEntryKind.Question) && HexAgentChat.IsPending(entry))
                        agentsWaiting++;
                }
            }
        }

        bool isActive = workCount > 0 || lspStarting || extRunning || taskRunning || agentsRunning > 0;
        bool attention = !isActive && agentsWaiting > 0;

        float progress = -1.0f;
        string label = string.Empty;
        string detail = string.Empty;

        if (workCount > 0 && newestWork is not null)
        {
            progress = newestWork.Progress ?? -1.0f;
            detail = newestWork.Message;
            if (workCount == 1)
            {
                label = newestWork.Title;
            }
            else
            {
                if (cachedWorkLabelCount != workCount || !string.Equals(cachedWorkLabelTitle, newestWork.Title, StringComparison.Ordinal))
                {
                    cachedWorkLabelCount = workCount;
                    cachedWorkLabelTitle = newestWork.Title;
                    cachedWorkLabel = $"{newestWork.Title} (+{workCount - 1})";
                }
                label = cachedWorkLabel;
            }
        }
        else if (extRunning)
        {
            label = extensions.runningName.Length > 0 ? extensions.runningName : ACTIVITY_RUNNING_LABEL;
        }
        else if (taskRunning)
        {
            label = ACTIVITY_TASK_LABEL;
        }
        else if (agentsRunning > 0)
        {
            if (agentsRunning == 1)
            {
                label = ACTIVITY_ONE_AGENT;
            }
            else
            {
                if (cachedAgentsLabelCount != agentsRunning)
                {
                    cachedAgentsLabelCount = agentsRunning;
                    cachedAgentsLabel = $"{agentsRunning} agents working";
                }
                label = cachedAgentsLabel;
            }
        }
        else if (lspStarting)
        {
            label = ACTIVITY_LSP_LABEL;
        }
        else if (attention)
        {
            if (agentsWaiting == 1)
            {
                label = ACTIVITY_ONE_WAITING;
            }
            else
            {
                if (cachedWaitingLabelCount != agentsWaiting)
                {
                    cachedWaitingLabelCount = agentsWaiting;
                    cachedWaitingLabel = $"{agentsWaiting} agent requests";
                }
                label = cachedWaitingLabel;
            }
        }

        bool justEnded = activityWasRunning && !isActive;
        bool failed = activityEndedFailed || (justEnded && System.Environment.TickCount64 < Volatile.Read(ref horizonFailedUntil));
        bool succeeded = (activityEndedSucceeded || justEnded) && !failed;
        activityWasRunning = isActive;

        if (!isActive)
        {
            activityEndedSucceeded = false;
            activityEndedFailed = false;
        }

        activityPill.SetState(
            isActive,
            succeeded,
            failed,
            attention,
            progress,
            label,
            detail,
            skin.AccentColor,
            Glassy,
            Glassy ? PopupGlass : null);

        if ((!activityPopoverOpen && !activityPopoverClosing) || activityPopover is null)
            return;

        if (activityPopoverOpen)
        {
            Vector2 wantedPos = ActivityPopoverPosition();
            if (activityPopover.Position != wantedPos)
                activityPopover.Position = wantedPos;

            if (Engine.Input.Keyboard.WasPressed(Key.Escape))
            {
                CloseActivityPopover();
                return;
            }

            bool pointerDown = Engine.Input.Mouse.IsDown(Horizon.Input.MouseButton.Left);
            if (pointerDown && !activityPointerWasDown)
            {
                Vector2 local = chrome.ToLocal(compositor.Pointer.Position);
                if (!activityPopover.Bounds.Contains(local) && !activityPill.Bounds.Contains(local))
                {
                    activityPointerWasDown = true;
                    CloseActivityPopover();
                    return;
                }
            }
            activityPointerWasDown = pointerDown;

            activityPopoverRefreshIn -= dt;
            if (activityPopoverDirty || activityPopoverRefreshIn <= 0.0f)
            {
                activityPopoverDirty = false;
                activityPopoverRefreshIn = ACTIVITY_POPOVER_REFRESH;
                RebuildActivityPopover();
            }
        }

        float speed = compositor.AnimationSpeed;
        bool animate = speed > 0.0f && UIDrawList.Motion;
        bool moving = false;

        if (!animate)
        {
            activityPopoverScaleSpring.Snap(activityPopoverOpen ? 1.0f : 0.96f);
            activityPopoverOffsetYSpring.Snap(activityPopoverOpen ? 0.0f : 4.0f);
            activityPopoverOpacitySpring.Snap(activityPopoverOpen ? 1.0f : 0.0f);
        }
        else
        {
            moving |= activityPopoverScaleSpring.Step(dt, UISpringPreset.Snappy, speedScale: speed);
            moving |= activityPopoverOffsetYSpring.Step(dt, UISpringPreset.Snappy, speedScale: speed, positionEpsilon: 0.1f);
            moving |= activityPopoverOpacitySpring.Step(dt, UISpringPreset.Snappy, speedScale: speed);
        }

        ApplyActivityPopoverMotion();

        if (activityPopoverClosing && !moving)
        {
            HideActivityPopoverImmediately();
            activityPopoverClosing = false;
            return;
        }

        if (moving)
            Engine.WindowManager?.RequestSmooth();
    }

    private void RebuildActivityPopover()
    {
        if (activityPopoverRows is null)
            return;

        // Clear existing rows.
        while (activityPopoverRows.Children.Count > 0)
            activityPopoverRows.Remove(activityPopoverRows.Children[^1]);

        bool anyShown = false;

        // Active background WorkItems with interactive Cancel buttons.
        IReadOnlyList<WorkItem> items = work.Items;
        for (int i = 0; i < items.Count; i++)
        {
            WorkItem item = items[i];
            if (!item.IsActive || !seenWork(item))
                continue;

            anyShown = true;
            var row = activityPopoverRows.Add(new Panel { Fill = UIFill.Horizontal, Size = new Vector2(0.0f, 26.0f), Color = Vector4.Zero });
            string status = item.Progress is { } pct ? $"{item.Title}  ({pct:P0})" : item.Title;
            row.Add(new Label
            {
                Text = UIRichText.Literal(status),
                TextScale = 0.13f,
                Anchor = Origin.Left,
                Pivot = Origin.Left,
                Align = Origin.Left
            });

            if (item.Cancellable)
            {
                WorkItem target = item;
                row.Add(new Button("Cancel")
                {
                    Style = "button_flat",
                    LabelScale = 0.125f,
                    Anchor = Origin.Right,
                    Pivot = Origin.Right,
                    Animated = false,
                    OnPressed = () =>
                    {
                        target.Cancel();
                        activityPopoverDirty = true;
                    }
                });
            }
        }

        // Pending agent approvals / questions.
        int waiting = 0;
        int working = 0;
        IReadOnlyList<HexAgentSession> sessions = hub.Sessions;
        for (int i = 0; i < sessions.Count; i++)
        {
            HexAgentChat chat = sessions[i].Chat;
            if (chat.Running)
                working++;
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

        if (waiting > 0)
        {
            anyShown = true;
            var row = activityPopoverRows.Add(new Panel { Fill = UIFill.Horizontal, Size = new Vector2(0.0f, 26.0f), Color = Vector4.Zero });
            row.Add(new Label
            {
                Text = waiting == 1 ? "1 agent approval waiting" : $"{waiting} agent approvals waiting",
                TextScale = 0.13f,
                Anchor = Origin.Left,
                Pivot = Origin.Left,
                Align = Origin.Left
            });
            row.Add(new Button("Open Agents")
            {
                Style = "button_flat",
                LabelScale = 0.125f,
                Anchor = Origin.Right,
                Pivot = Origin.Right,
                Animated = false,
                OnPressed = () =>
                {
                    CloseActivityPopover();
                    ShowAgentsPanel();
                }
            });
        }
        else if (working > 0)
        {
            anyShown = true;
            var row = activityPopoverRows.Add(new Panel { Fill = UIFill.Horizontal, Size = new Vector2(0.0f, 26.0f), Color = Vector4.Zero });
            row.Add(new Label
            {
                Text = working == 1 ? "1 agent working" : $"{working} agents working",
                TextScale = 0.13f,
                Anchor = Origin.Left,
                Pivot = Origin.Left,
                Align = Origin.Left
            });
            row.Add(new Button("Open Agents")
            {
                Style = "button_flat",
                LabelScale = 0.125f,
                Anchor = Origin.Right,
                Pivot = Origin.Right,
                Animated = false,
                OnPressed = () =>
                {
                    CloseActivityPopover();
                    ShowAgentsPanel();
                }
            });
        }

        if (!LayoutTools && languages.Starting(document))
        {
            anyShown = true;
            activityPopoverRows.Add(new Label
            {
                Text = ACTIVITY_LSP_LABEL,
                TextScale = 0.13f,
                Dim = true,
                Align = Origin.Left,
                Fill = UIFill.Horizontal
            });
        }

        if (Volatile.Read(ref extensions.programsRunning) > 0)
        {
            anyShown = true;
            string runningText = extensions.runningName.Length > 0 ? $"Running {extensions.runningName}" : "Running extension program";
            activityPopoverRows.Add(new Label
            {
                Text = UIRichText.Literal(runningText),
                TextScale = 0.13f,
                Dim = true,
                Align = Origin.Left,
                Fill = UIFill.Horizontal
            });
        }

        // Most recent failed work item with a quick jump to Output.
        if (activityLastFailed is { State: WorkState.Failed } failedItem)
        {
            anyShown = true;
            var row = activityPopoverRows.Add(new Panel { Fill = UIFill.Horizontal, Size = new Vector2(0.0f, 26.0f), Color = Vector4.Zero });
            row.Add(new Label
            {
                Text = UIRichText.Literal($"Failed: {failedItem.Title}"),
                TextScale = 0.13f,
                Color = ErrorColor,
                Anchor = Origin.Left,
                Pivot = Origin.Left,
                Align = Origin.Left
            });
            WorkItem failedTarget = failedItem;
            row.Add(new Button("Show Output")
            {
                Style = "button_flat",
                LabelScale = 0.125f,
                Anchor = Origin.Right,
                Pivot = Origin.Right,
                Animated = false,
                OnPressed = () =>
                {
                    CloseActivityPopover();
                    if (failedTarget.Output.Count > 0)
                        ShowWorkOutput(failedTarget);
                    else
                        ShowPanel(OUTPUT_PAGE);
                }
            });
        }

        if (!anyShown)
        {
            activityPopoverRows.Add(new Label
            {
                Text = "No active background tasks.",
                TextScale = 0.13f,
                Dim = true,
                Align = Origin.Left,
                Fill = UIFill.Horizontal
            });
        }
    }
}
