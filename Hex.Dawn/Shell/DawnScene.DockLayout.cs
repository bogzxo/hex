using System.Numerics;

using Hex.Core;
using Hex.Core.Modules;

using Horizon.Rendering;
using Horizon.UI;
using Horizon.UI.Components;

namespace Hex.Dawn;

/// <summary>Snapshot of Dawn's primary shell panel placements and visibility serialized to <see cref="DockLayoutState"/>.</summary>
internal readonly record struct DawnDockSnapshot(
    bool SidebarOnRight,
    bool SidebarVisible,
    bool PropertiesVisible,
    bool BottomVisible,
    float LeftWidth,
    float RightWidth,
    float BottomHeight,
    HexSide ActiveSide)
{
    internal static DawnDockSnapshot Default => new(
        SidebarOnRight: false,
        SidebarVisible: true,
        PropertiesVisible: true,
        BottomVisible: true,
        LeftWidth: 0.0f,
        RightWidth: 0.0f,
        BottomHeight: 0.0f,
        ActiveSide: HexSide.Explorer);
}

internal sealed partial class DawnScene
{
    internal const string DAWN_DOCK_SIDEBAR_ID = "sidebar";
    internal const string DAWN_DOCK_PROPERTIES_ID = "properties";
    internal const string DAWN_DOCK_BOTTOM_ID = "bottom";

    private const float DAWN_REF_WIDTH = 1280.0f;
    private const float DAWN_REF_HEIGHT = 800.0f;

    private bool sidebarOnRight;
    private bool dawnDockInitialized;

    internal bool SidebarOnRight => sidebarOnRight;

    internal static string DefaultDawnDockLayoutPath => Path.Combine(HexData.Root, "layouts", "dawn_panels.json");

    internal static string SideKey(HexSide side) => side switch
    {
        HexSide.Explorer => "explorer",
        HexSide.Search => "search",
        HexSide.Outline => "outline",
        HexSide.Design => "design",
        HexSide.Debug => "debug",
        HexSide.Tests => "tests",
        HexSide.SourceControl => "git",
        HexSide.Agents => "agents",
        _ => "explorer"
    };

    internal static bool TryParseSideKey(string? key, out HexSide side)
    {
        switch (key?.Trim().ToLowerInvariant())
        {
            case "explorer": side = HexSide.Explorer; return true;
            case "search": side = HexSide.Search; return true;
            case "outline": side = HexSide.Outline; return true;
            case "design": side = HexSide.Design; return true;
            case "debug": side = HexSide.Debug; return true;
            case "tests": side = HexSide.Tests; return true;
            case "git":
            case "sourcecontrol": side = HexSide.SourceControl; return true;
            case "agents": side = HexSide.Agents; return true;
            default: side = HexSide.Explorer; return false;
        }
    }

    internal static DockLayoutState BuildDawnDockLayoutState(
        in DawnDockSnapshot snapshot,
        float refWidth = DAWN_REF_WIDTH,
        float refHeight = DAWN_REF_HEIGHT)
    {
        float safeRefW = MathF.Max(640.0f, refWidth);
        float safeRefH = MathF.Max(400.0f, refHeight);
        string activeKey = SideKey(snapshot.ActiveSide);
        float sidebarRatio = snapshot.LeftWidth > 0.0f
            ? Math.Clamp(snapshot.LeftWidth / safeRefW, 0.12f, 0.48f)
            : 0.21f;
        float propsRatio = snapshot.RightWidth > 0.0f
            ? Math.Clamp(snapshot.RightWidth / safeRefW, 0.12f, 0.48f)
            : 0.22f;
        float bottomRatio = snapshot.BottomHeight > 0.0f
            ? Math.Clamp(snapshot.BottomHeight / safeRefH, 0.10f, 0.55f)
            : 0.225f;

        DockTabGroupNode centerSlot = new() { IsCenterSlot = true };
        DockLayoutNode mainNode = centerSlot;

        if (snapshot.BottomVisible)
        {
            mainNode = new DockSplitNode
            {
                Orientation = DockSplitOrientation.Vertical,
                Ratio = Math.Clamp(1.0f - bottomRatio, 0.45f, 0.90f),
                First = mainNode,
                Second = new DockTabGroupNode
                {
                    PaneIds = [DAWN_DOCK_BOTTOM_ID],
                    ActivePaneId = DAWN_DOCK_BOTTOM_ID
                }
            };
        }

        DockTabGroupNode? sidebarGroup = snapshot.SidebarVisible
            ? new DockTabGroupNode
            {
                PaneIds = [DAWN_DOCK_SIDEBAR_ID],
                ActivePaneId = activeKey
            }
            : null;
        DockTabGroupNode? propsGroup = snapshot.PropertiesVisible
            ? new DockTabGroupNode
            {
                PaneIds = [DAWN_DOCK_PROPERTIES_ID],
                ActivePaneId = DAWN_DOCK_PROPERTIES_ID
            }
            : null;

        DockLayoutNode root = mainNode;
        if (!snapshot.SidebarOnRight)
        {
            if (propsGroup is not null)
            {
                root = new DockSplitNode
                {
                    Orientation = DockSplitOrientation.Horizontal,
                    Ratio = Math.Clamp(1.0f - propsRatio, 0.52f, 0.88f),
                    First = root,
                    Second = propsGroup
                };
            }
            if (sidebarGroup is not null)
            {
                root = new DockSplitNode
                {
                    Orientation = DockSplitOrientation.Horizontal,
                    Ratio = sidebarRatio,
                    First = sidebarGroup,
                    Second = root
                };
            }
        }
        else
        {
            if (propsGroup is not null)
            {
                root = new DockSplitNode
                {
                    Orientation = DockSplitOrientation.Horizontal,
                    Ratio = propsRatio,
                    First = propsGroup,
                    Second = root
                };
            }
            if (sidebarGroup is not null)
            {
                root = new DockSplitNode
                {
                    Orientation = DockSplitOrientation.Horizontal,
                    Ratio = Math.Clamp(1.0f - sidebarRatio, 0.52f, 0.88f),
                    First = root,
                    Second = sidebarGroup
                };
            }
        }

        return new DockLayoutState
        {
            Version = DockLayoutState.CURRENT_VERSION,
            Root = root,
            Visibility = new Dictionary<string, bool>(StringComparer.Ordinal)
            {
                [DAWN_DOCK_SIDEBAR_ID] = snapshot.SidebarVisible,
                [DAWN_DOCK_PROPERTIES_ID] = snapshot.PropertiesVisible,
                [DAWN_DOCK_BOTTOM_ID] = snapshot.BottomVisible
            },
            RememberedPlacements = new Dictionary<string, DockSavedPlacement>(StringComparer.Ordinal)
            {
                [DAWN_DOCK_SIDEBAR_ID] = new()
                {
                    Side = snapshot.SidebarOnRight ? DockSide.Right : DockSide.Left,
                    AnchorPaneId = activeKey,
                    AnchorTargetIsCenter = true,
                    Ratio = sidebarRatio,
                    TabGroupPaneIds = [activeKey]
                },
                [DAWN_DOCK_PROPERTIES_ID] = new()
                {
                    Side = snapshot.SidebarOnRight ? DockSide.Left : DockSide.Right,
                    AnchorTargetIsCenter = true,
                    Ratio = propsRatio
                },
                [DAWN_DOCK_BOTTOM_ID] = new()
                {
                    Side = DockSide.Bottom,
                    AnchorTargetIsCenter = true,
                    Ratio = bottomRatio
                }
            }
        };
    }

    internal static DawnDockSnapshot ReadDawnDockLayoutState(
        DockLayoutState state,
        float refWidth = DAWN_REF_WIDTH,
        float refHeight = DAWN_REF_HEIGHT)
    {
        ArgumentNullException.ThrowIfNull(state);
        float safeRefW = MathF.Max(640.0f, refWidth);
        float safeRefH = MathF.Max(400.0f, refHeight);

        bool sidebarVisible = !state.Visibility.TryGetValue(DAWN_DOCK_SIDEBAR_ID, out bool sv) || sv;
        bool propsVisible = !state.Visibility.TryGetValue(DAWN_DOCK_PROPERTIES_ID, out bool pv) || pv;
        bool bottomVisible = !state.Visibility.TryGetValue(DAWN_DOCK_BOTTOM_ID, out bool bv) || bv;

        bool sidebarOnRight = state.RememberedPlacements.TryGetValue(DAWN_DOCK_SIDEBAR_ID, out DockSavedPlacement? sidebarPlace)
            && sidebarPlace.Side == DockSide.Right;
        if (!sidebarOnRight && state.Root is not null && TryInferSideOfPane(state.Root, DAWN_DOCK_SIDEBAR_ID, out DockSide treeSide))
            sidebarOnRight = treeSide == DockSide.Right;

        HexSide activeSide = HexSide.Explorer;
        if (FindGroupWithPane(state.Root, DAWN_DOCK_SIDEBAR_ID) is { ActivePaneId: { } activeFromRoot }
            && TryParseSideKey(activeFromRoot, out HexSide parsedRootSide))
        {
            activeSide = parsedRootSide;
        }
        else if (sidebarPlace is not null && TryParseSideKey(sidebarPlace.AnchorPaneId ?? sidebarPlace.TabGroupPaneIds?.FirstOrDefault(), out HexSide parsedPlaceSide))
        {
            activeSide = parsedPlaceSide;
        }

        float leftWidth = sidebarPlace is { Ratio: > 0.0f and < 0.95f } && MathF.Abs(sidebarPlace.Ratio - 0.21f) > 0.002f
            ? Math.Clamp(sidebarPlace.Ratio * safeRefW, MIN_SIDE, MAX_SIDE)
            : 0.0f;
        float rightWidth = state.RememberedPlacements.TryGetValue(DAWN_DOCK_PROPERTIES_ID, out DockSavedPlacement? propsPlace)
            && propsPlace.Ratio is > 0.0f and < 0.95f && MathF.Abs(propsPlace.Ratio - 0.22f) > 0.002f
            ? Math.Clamp(propsPlace.Ratio * safeRefW, MIN_SIDE, MAX_SIDE)
            : 0.0f;
        float bottomHeight = state.RememberedPlacements.TryGetValue(DAWN_DOCK_BOTTOM_ID, out DockSavedPlacement? bottomPlace)
            && bottomPlace.Ratio is > 0.0f and < 0.95f && MathF.Abs(bottomPlace.Ratio - 0.225f) > 0.002f
            ? Math.Clamp(bottomPlace.Ratio * safeRefH, MIN_PANEL, MAX_PANEL)
            : 0.0f;

        return new DawnDockSnapshot(
            SidebarOnRight: sidebarOnRight,
            SidebarVisible: sidebarVisible,
            PropertiesVisible: propsVisible,
            BottomVisible: bottomVisible,
            LeftWidth: leftWidth,
            RightWidth: rightWidth,
            BottomHeight: bottomHeight,
            ActiveSide: activeSide);
    }

    private static DockTabGroupNode? FindGroupWithPane(DockLayoutNode? node, string paneId)
    {
        if (node is DockTabGroupNode group)
            return group.PaneIds.Contains(paneId, StringComparer.Ordinal) ? group : null;
        if (node is DockSplitNode split)
            return FindGroupWithPane(split.First, paneId) ?? FindGroupWithPane(split.Second, paneId);
        return null;
    }

    private static bool TryInferSideOfPane(DockLayoutNode node, string paneId, out DockSide side)
    {
        side = DockSide.Left;
        if (node is not DockSplitNode split)
            return false;

        bool inFirst = ContainsPaneOrActive(split.First, paneId);
        bool inSecond = ContainsPaneOrActive(split.Second, paneId);
        bool firstHasCenter = ContainsCenterSlot(split.First);
        bool secondHasCenter = ContainsCenterSlot(split.Second);

        if (split.Orientation == DockSplitOrientation.Horizontal)
        {
            if (inFirst && secondHasCenter)
            {
                side = DockSide.Left;
                return true;
            }
            if (inSecond && firstHasCenter)
            {
                side = DockSide.Right;
                return true;
            }
        }

        return (inFirst && TryInferSideOfPane(split.First, paneId, out side))
            || (inSecond && TryInferSideOfPane(split.Second, paneId, out side));
    }

    private static bool ContainsPaneOrActive(DockLayoutNode node, string paneId) => node switch
    {
        DockTabGroupNode g => g.PaneIds.Contains(paneId, StringComparer.Ordinal),
        DockSplitNode s => ContainsPaneOrActive(s.First, paneId) || ContainsPaneOrActive(s.Second, paneId),
        _ => false
    };

    private static bool ContainsCenterSlot(DockLayoutNode node) => node switch
    {
        DockTabGroupNode g => g.IsCenterSlot,
        DockSplitNode s => ContainsCenterSlot(s.First) || ContainsCenterSlot(s.Second),
        _ => false
    };

    private bool PersistenceAllowedForDawnDock(string? overridePath = null) =>
        overridePath is { Length: > 0 } || (!options.SelfTest && options.Check.Length == 0);

    private string EffectiveDawnDockPath(string? overridePath = null) =>
        overridePath is { Length: > 0 } ? overridePath : DefaultDawnDockLayoutPath;

    private float ReferenceDawnWidth() => chrome.Root.Bounds.Width >= 640.0f ? chrome.Root.Bounds.Width : DAWN_REF_WIDTH;
    private float ReferenceDawnHeight() => chrome.Root.Bounds.Height >= 400.0f ? chrome.Root.Bounds.Height : DAWN_REF_HEIGHT;

    private void AddDockCommands()
    {
        commands.Add("View/panels", Said("menus.move_sidebar_left_right"), ToggleSidebarSide, icon: "arrow-swap");
        commands.Add("View/panels", Said("menus.reset_workspace_layout"), ResetWorkspaceLayout, icon: "layout");
    }

    private void WireDawnDockLayout()
    {
        Panel treeHead = layout.Get<Panel>("tree_head");
        treeHead.Insert(0, new SidebarDragHandle(
            () => chrome.Root.Bounds,
            () => sidebarOnRight,
            rightSide => MoveSidebarSide(rightSide),
            ShowHeaderDockMenu));

        if (rightHead is Panel rightHeader)
        {
            rightHeader.Insert(0, new SidebarDragHandle(
                () => chrome.Root.Bounds,
                () => sidebarOnRight,
                rightSide => MoveSidebarSide(rightSide),
                ShowHeaderDockMenu));
        }
    }

    private void ShowHeaderDockMenu(Vector2 at)
    {
        var menu = new Menu(string.Empty);
        menu.Add(
            sidebarOnRight ? Said("menus.move_sidebar_left") : Said("menus.move_sidebar_right"),
            ToggleSidebarSide,
            icon: sidebarOnRight ? "layout-sidebar-left" : "layout-sidebar-right");
        menu.Add(Said("menus.reset_workspace_layout"), ResetWorkspaceLayout, icon: "layout");
        ContextMenu.Show(chrome, at, menu);
    }

    internal void ToggleSidebarSide() => MoveSidebarSide(!sidebarOnRight);

    internal void MoveSidebarSide(bool rightSide)
    {
        ApplySidebarDockSide(rightSide, save: true);
        if (dawnDockInitialized)
            PlayPanelFeedback();
    }

    private void ApplySidebarDockSide(bool onRight, bool save)
    {
        if (sidebarOnRight != onRight)
        {
            sidebarOnRight = onRight;
            hasChromeFit = false;
        }

        UIComponent[] order = onRight
            ? activityDockPill is { Parent: var pillHost } && ReferenceEquals(pillHost, body)
                ? [right, center, left, activity, activityDockPill]
                : [right, center, left, activity]
            : activityDockPill is { Parent: var pillHostDefault } && ReferenceEquals(pillHostDefault, body)
                ? [activity, activityDockPill, left, center, right]
                : [activity, left, center, right];

        bool matches = body.Children.Count >= order.Length;
        if (matches)
        {
            for (int i = 0; i < order.Length; i++)
            {
                if (!ReferenceEquals(body.Children[i], order[i]))
                {
                    matches = false;
                    break;
                }
            }
        }

        if (!matches)
        {
            for (int i = 0; i < order.Length; i++)
            {
                if (ReferenceEquals(order[i].Parent, body))
                    body.Remove(order[i]);
            }
            for (int i = 0; i < order.Length; i++)
                body.Add(order[i]);
        }

        left.Slide = onRight ? UISlide.Right : UISlide.Left;
        right.Slide = onRight ? UISlide.Left : UISlide.Right;
        if (layout.Get<Button>("hide_right") is { } hideBtn)
            hideBtn.Icon = onRight ? "chevron-left" : "chevron-right";

        FitChrome();
        if (save)
            SaveDawnDockLayout();
    }

    internal void ResetWorkspaceLayout() => ResetWorkspaceLayout(overridePath: null);

    internal void ResetWorkspaceLayout(string? overridePath)
    {
        ApplySidebarDockSide(false, save: false);
        settings.SideBarHidden = false;
        settings.PropertiesHidden = false;
        settings.PanelCollapsed = false;
        ResetPanels();
        FoldPanel(false);
        SaveDawnDockLayout(overridePath);
    }

    internal void LoadDawnDockLayout(string? overridePath = null)
    {
        if (!PersistenceAllowedForDawnDock(overridePath))
            return;
        if (overridePath is null && options.Fresh)
            return;

        string path = EffectiveDawnDockPath(overridePath);
        if (DockLayoutSerializer.LoadFromFile(path) is not { } loaded)
            return;

        DawnDockSnapshot snap = ReadDawnDockLayoutState(loaded, ReferenceDawnWidth(), ReferenceDawnHeight());
        settings.SideBarHidden = !snap.SidebarVisible;
        settings.PropertiesHidden = !snap.PropertiesVisible;
        settings.PanelCollapsed = !snap.BottomVisible;
        settings.LeftWidth = snap.LeftWidth;
        settings.RightWidth = snap.RightWidth;
        settings.PanelHeight = snap.BottomHeight;
        if (snap.BottomHeight >= MIN_KEPT_PANEL)
            bottom.Size = bottom.Size with { Y = Math.Clamp(snap.BottomHeight, MIN_PANEL, MAX_PANEL) };
        panelWanted = bottom.Size.Y;

        if (overridePath is not null || (options.Folder is null && snap.ActiveSide != Side))
            Side = snap.ActiveSide;

        ApplySidebarDockSide(snap.SidebarOnRight, save: false);
        FoldPanel(settings.PanelCollapsed);
        ApplyPanelSizes(instantly: true);
    }

    internal void SaveDawnDockLayout(string? overridePath = null)
    {
        if (!dawnDockInitialized && overridePath is null)
            return;
        if (!PersistenceAllowedForDawnDock(overridePath))
            return;

        var snapshot = new DawnDockSnapshot(
            SidebarOnRight: sidebarOnRight,
            SidebarVisible: !settings.SideBarHidden,
            PropertiesVisible: !settings.PropertiesHidden,
            BottomVisible: !settings.PanelCollapsed,
            LeftWidth: settings.LeftWidth > 0.0f ? settings.LeftWidth : treeScroll.Size.X,
            RightWidth: settings.RightWidth > 0.0f ? settings.RightWidth : inspectorScroll.Size.X,
            BottomHeight: settings.PanelHeight > 0.0f ? settings.PanelHeight : bottom.Size.Y,
            ActiveSide: Side);

        DockLayoutState state = BuildDawnDockLayoutState(snapshot, ReferenceDawnWidth(), ReferenceDawnHeight());
        try
        {
            DockLayoutSerializer.SaveToFile(EffectiveDawnDockPath(overridePath), state);
        }
        catch
        {
            // Layout persistence errors must never break interactive UI actions.
        }
    }

    internal sealed class SidebarDragHandle : UIComponent
    {
        private readonly Func<UIRect> windowBounds;
        private readonly Func<bool> isSidebarOnRight;
        private readonly Action<bool> moveSidebarSide;
        private bool dragging;
        private Vector2 downAt;

        public SidebarDragHandle(
            Func<UIRect> windowBounds,
            Func<bool> isSidebarOnRight,
            Action<bool> moveSidebarSide,
            Action<Vector2> openMenu)
        {
            this.windowBounds = windowBounds;
            this.isSidebarOnRight = isSidebarOnRight;
            this.moveSidebarSide = moveSidebarSide;
            Fill = UIFill.Both;
            Anchor = Origin.TopLeft;
            Pivot = Origin.TopLeft;
            OnContextMenu = openMenu;
        }

        protected override bool HitTestVisible => true;

        protected override void OnPointerDown(Vector2 point)
        {
            dragging = true;
            downAt = point;
        }

        protected override void OnPointerUp(Vector2 point)
        {
            if (!dragging)
                return;
            dragging = false;

            if (MathF.Abs(point.X - downAt.X) < 36.0f)
                return;

            UIRect win = windowBounds();
            if (win.Width <= 0.0f)
                return;

            bool currentRight = isSidebarOnRight();
            float midX = win.Center.X;
            if (!currentRight && point.X > midX + 36.0f)
                moveSidebarSide(true);
            else if (currentRight && point.X < midX - 36.0f)
                moveSidebarSide(false);
        }
    }
}
