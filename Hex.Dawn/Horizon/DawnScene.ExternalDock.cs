using System.Numerics;

using Horizon.UI;
using Horizon.UI.Components;

namespace Hex.Dawn;

internal sealed partial class DawnScene
{
    private DawnExternalDockHost? externalDockHost;
    private DockZoneHost? leftExternalDock;
    private DockZoneHost? rightExternalDock;
    private DockZoneHost? bottomExternalDock;

    private float leftExternalRatio = 0.45f;
    private float rightExternalRatio = 0.55f;
    private float bottomExternalHeight = 210.0f;
    private bool leftOpenedByExternalDock;
    private bool rightOpenedByExternalDock;

    internal IDawnExternalDockHost? ExternalDockHost => externalDockHost;

    internal bool HasExternalDockedPanes(string zoneId) =>
        externalDockHost?.HasDockedPanes(zoneId) == true;

    private void BuildExternalDockHost()
    {
        if (externalDockHost is not null)
            return;

        leftExternalDock = new DockZoneHost(IDawnExternalDockHost.LEFT_ZONE_ID, "Left Sidebar", DockSide.Left)
        {
            Fill = UIFill.Horizontal,
            Visible = false,
            Size = new Vector2(0.0f, 180.0f),
            ResizeEdge = DockSide.Top,
            DropBoundsProvider = GetLeftExternalDropBounds,
            OnResizeDelta = deltaY => AdjustExternalRatio(ref leftExternalRatio, left.Bounds.Height, deltaY),
            OnOccupancyChanged = count => OnExternalZoneOccupancyChanged(IDawnExternalDockHost.LEFT_ZONE_ID, count > 0)
        };
        left.Add(leftExternalDock);

        rightExternalDock = new DockZoneHost(IDawnExternalDockHost.RIGHT_ZONE_ID, "Right Sidebar", DockSide.Right)
        {
            Fill = UIFill.Horizontal,
            Visible = false,
            Size = new Vector2(0.0f, 220.0f),
            ResizeEdge = DockSide.Top,
            DropBoundsProvider = GetRightExternalDropBounds,
            OnResizeDelta = deltaY => AdjustExternalRatio(ref rightExternalRatio, right.Bounds.Height, deltaY),
            OnOccupancyChanged = count => OnExternalZoneOccupancyChanged(IDawnExternalDockHost.RIGHT_ZONE_ID, count > 0)
        };
        right.Add(rightExternalDock);

        bottomExternalDock = new DockZoneHost(IDawnExternalDockHost.BOTTOM_ZONE_ID, "Bottom Drawer", DockSide.Bottom)
        {
            Fill = UIFill.Horizontal,
            Visible = false,
            Size = new Vector2(0.0f, bottomExternalHeight),
            ResizeEdge = DockSide.Top,
            DropBoundsProvider = BuildBottomZoneRect,
            OnResizeDelta = deltaY =>
            {
                bottomExternalHeight = Math.Clamp(bottomExternalHeight + deltaY, 110.0f, MathF.Max(140.0f, center.Bounds.Height * 0.55f));
                OnExternalDockLayoutDirtied();
            },
            OnOccupancyChanged = count => OnExternalZoneOccupancyChanged(IDawnExternalDockHost.BOTTOM_ZONE_ID, count > 0)
        };

        int bottomIndex = -1;
        for (int i = 0; i < center.Children.Count; i++)
        {
            if (ReferenceEquals(center.Children[i], bottom))
            {
                bottomIndex = i;
                break;
            }
        }
        if (bottomIndex >= 0)
            center.Insert(bottomIndex, bottomExternalDock);
        else
            center.Add(bottomExternalDock);

        externalDockHost = new DawnExternalDockHost(
            chrome.Root,
            leftExternalDock,
            rightExternalDock,
            bottomExternalDock);
    }

    private void AdjustExternalRatio(ref float ratio, float columnHeight, float deltaY)
    {
        float safeHeight = MathF.Max(220.0f, columnHeight);
        ratio = Math.Clamp(ratio + deltaY / safeHeight, 0.20f, 0.78f);
        OnExternalDockLayoutDirtied();
    }

    private void OnExternalDockLayoutDirtied()
    {
        hasChromeFit = false;
        FitChrome();
        Context.Redraw();
        Engine.WindowManager.Wake();
    }

    private UIRect GetLeftExternalDropBounds()
    {
        if (body.Bounds.IsEmpty)
            return default;

        return left.Visible && left.Bounds.Width > 20.0f
            ? left.Bounds
            : BuildCollapsedLeftZoneRect();
    }

    private UIRect GetRightExternalDropBounds()
    {
        if (body.Bounds.IsEmpty)
            return default;

        return right.Visible && right.Bounds.Width > 20.0f
            ? right.Bounds
            : new UIRect(new Vector2(MathF.Max(body.Bounds.Min.X, body.Bounds.Max.X - 56.0f), body.Bounds.Min.Y), body.Bounds.Max);
    }

    private UIRect BuildCollapsedLeftZoneRect()
    {
        float x = !activity.Bounds.IsEmpty && activity.Visible ? activity.Bounds.Max.X : body.Bounds.Min.X;
        float maxX = MathF.Min(body.Bounds.Max.X, x + 56.0f);
        return maxX > x ? new UIRect(new Vector2(x, body.Bounds.Min.Y), new Vector2(maxX, body.Bounds.Max.Y)) : default;
    }

    private UIRect BuildBottomZoneRect()
    {
        if (body.Bounds.IsEmpty)
            return default;

        bool bottomVisible = bottom.Visible && bottom.Bounds.Height > 20.0f;
        bool extBottomVisible = bottomExternalDock is { Visible: true } ext && !ext.Bounds.IsEmpty;

        if (bottomVisible && extBottomVisible)
        {
            UIRect b = bottom.Bounds;
            UIRect e = bottomExternalDock!.Bounds;
            return new UIRect(
                new Vector2(MathF.Min(b.Min.X, e.Min.X), MathF.Min(b.Min.Y, e.Min.Y)),
                new Vector2(MathF.Max(b.Max.X, e.Max.X), MathF.Max(b.Max.Y, e.Max.Y)));
        }

        if (bottomVisible)
            return bottom.Bounds;

        if (extBottomVisible)
            return bottomExternalDock!.Bounds;

        UIRect c = center.Bounds;
        if (c.IsEmpty)
            return default;
        return new UIRect(c.Min, new Vector2(c.Max.X, MathF.Min(c.Max.Y, c.Min.Y + 56.0f)));
    }

    private void OnExternalZoneOccupancyChanged(string zoneId, bool hasPanes)
    {
        if (zoneId == IDawnExternalDockHost.LEFT_ZONE_ID)
        {
            if (hasPanes && !left.Shown)
            {
                leftOpenedByExternalDock = true;
                ShowLeftPanel(true, instantly: true, feedback: false);
            }
            else if (!hasPanes && leftOpenedByExternalDock)
            {
                leftOpenedByExternalDock = false;
                if (settings.SideBarHidden && left.Shown)
                    ShowLeftPanel(false, instantly: true, feedback: false);
            }
        }
        else if (zoneId == IDawnExternalDockHost.RIGHT_ZONE_ID)
        {
            if (hasPanes && !right.Shown)
            {
                rightOpenedByExternalDock = true;
                ShowRightPanel(true, instantly: true);
            }
            else if (!hasPanes && rightOpenedByExternalDock)
            {
                rightOpenedByExternalDock = false;
                if (horizonPreview is { IsPreviewShown: true } && right.Shown)
                    ShowRightPanel(false, instantly: true);
            }
        }

        OnExternalDockLayoutDirtied();
    }

    private (int LeftCount, int RightCount, int BottomCount) ExternalDockCounts() =>
        (leftExternalDock?.PaneCount ?? 0, rightExternalDock?.PaneCount ?? 0, bottomExternalDock?.PaneCount ?? 0);

    private void FitLeftRightExternalDocks(float leftWidth, float rightWidth, float height, float defaultGap)
    {
        if (leftExternalDock is { Visible: true })
        {
            UIComponent? leftFlex = treeScroll.Visible ? treeScroll
                : sideTree.Visible ? sideTree
                : agentsView is { Visible: true } && Face != HexFace.Noon ? agentsView
                : null;
            float currentExtH = leftExternalDock.Size.Y > 0.0f ? leftExternalDock.Size.Y : leftExternalDock.Bounds.Height;
            float baseOther = ColumnOtherHeight(left, leftFlex, defaultGap) - currentExtH;
            if (baseOther < 0.0f)
                baseOther = 0.0f;

            bool hasFlex = leftFlex is not null;
            float avail = MathF.Max(110.0f, height - baseOther);
            float extH = hasFlex
                ? Math.Clamp(MathF.Round(avail * leftExternalRatio), 140.0f, MathF.Max(140.0f, avail - MIN_FLEXIBLE))
                : MathF.Max(140.0f, avail);
            if (leftExternalDock.Size.X != leftWidth || MathF.Abs(leftExternalDock.Size.Y - extH) > 0.5f)
                leftExternalDock.Size = new Vector2(leftWidth, extH);
        }

        if (rightExternalDock is { Visible: true })
        {
            UIComponent? rightFlex = properties.Page.Visible ? properties.Page
                : running.ValuesTree.Visible ? running.ValuesTree
                : inspectorScroll.Visible ? inspectorScroll
                : null;
            float currentExtH = rightExternalDock.Size.Y > 0.0f ? rightExternalDock.Size.Y : rightExternalDock.Bounds.Height;
            float baseOther = ColumnOtherHeight(right, rightFlex, defaultGap) - currentExtH;
            if (baseOther < 0.0f)
                baseOther = 0.0f;

            bool hasFlex = rightFlex is not null;
            float avail = MathF.Max(110.0f, height - baseOther);
            float extH = hasFlex
                ? Math.Clamp(MathF.Round(avail * rightExternalRatio), 140.0f, MathF.Max(140.0f, avail - MIN_FLEXIBLE))
                : MathF.Max(140.0f, avail);
            if (rightExternalDock.Size.X != rightWidth || MathF.Abs(rightExternalDock.Size.Y - extH) > 0.5f)
                rightExternalDock.Size = new Vector2(rightWidth, extH);
        }
    }

    private void FitBottomExternalDock(float centerWidth, float height)
    {
        if (bottomExternalDock is not { Visible: true })
            return;

        float maxH = MathF.Max(110.0f, height * 0.45f);
        float extH = Math.Clamp(bottomExternalHeight, 110.0f, maxH);
        if (bottomExternalDock.Size.X != centerWidth || MathF.Abs(bottomExternalDock.Size.Y - extH) > 0.5f)
            bottomExternalDock.Size = new Vector2(centerWidth, extH);
    }

    private sealed class DawnExternalDockHost(
        UIComponent overlayRoot,
        DockZoneHost leftZone,
        DockZoneHost rightZone,
        DockZoneHost bottomZone) : IDawnExternalDockHost
    {
        private readonly DockZoneHost[] zones = [leftZone, rightZone, bottomZone];

        public UIComponent OverlayRoot => overlayRoot;

        public IReadOnlyList<DockZoneHost> Zones => zones;

        public bool HasDockedPanes(string zoneId) => ResolveZone(zoneId)?.HasPanes == true;

        private DockZoneHost? ResolveZone(string zoneId) => zoneId switch
        {
            IDawnExternalDockHost.LEFT_ZONE_ID => leftZone,
            IDawnExternalDockHost.RIGHT_ZONE_ID => rightZone,
            IDawnExternalDockHost.BOTTOM_ZONE_ID => bottomZone,
            _ => null
        };
    }
}
