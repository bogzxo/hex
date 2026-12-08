using System.Numerics;

using Horizon.Rendering;
using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Skinning;

namespace Hex.Dawn;

// The sides of the editor and the panels in them, how wide they were left, the grips they are dragged by and a side
// put away by a drag past its least.
internal sealed partial class DawnScene
{
    // The least and the most the panels can be dragged to, in the editor's units
    internal const float MIN_SIDE = 180.0f, MAX_SIDE = 640.0f;
    private const float MIN_LAYERS = 40.0f, MAX_LAYERS = 360.0f;

    private ScrollPanel layersScroll = null!;
    private readonly List<UIComponent> leftGrips = [], rightGrips = [];

    private static bool SideIsResizing(List<UIComponent> grips)
    {
        for (int i = 0; i < grips.Count; i++)
            if (grips[i].IsResizing) return true;
        return false;
    }

    // The sizes the layout gives the panels, which is what resetting them goes back to
    private float usualLeft, usualRight, usualLayers;

    // How wide each side was last laid out while it wasn't being dragged, what it's kept at while the other is
    private float heldLeft, heldRight;

    // For the self test, every tick as the sides are fitted (and Agentic's columns), what the last layout came to read
    private Action? fitProbe;

    internal static float PreferredSide(float saved, float usual) => Math.Clamp(saved > 0 ? saved : usual, MIN_SIDE, MAX_SIDE);

    // Fit the sides for this frame. Their saved widths are what they go back to when the window has room again.
    private (float Left, float Center, float Right) ColumnWidths(float width)
    {
        float leftAmount = left.SlideAmount, rightAmount = right.SlideAmount;
        float available = width - root.Padding.Total.X - body.Padding.Total.X - activity.Bounds.Width - center.Padding.Total.X
            - right.Padding.Total.X * rightAmount;
        float leftPadding = left.Padding.Total.X;
        float preferredLeft = PreferredSide(settings.LeftWidth, usualLeft);
        float preferredRight = PreferredSide(settings.RightWidth, usualRight);
        bool resizeLeft = SideIsResizing(leftGrips), resizeRight = SideIsResizing(rightGrips);

        // Keep the drawer's content at its fully open width throughout the slide. The columns beside it share
        // the space between their two resting widths, in step with the portion of the drawer that's visible.
        var (leftWidth, rightOpen) = Fit(leftOpen: true);
        float rightWidth = leftAmount >= 1.0f || rightAmount <= 0.0f
            ? rightOpen
            : float.Lerp(Fit(leftOpen: false).Right, rightOpen, leftAmount);

        // A side being dragged: the other keeps the width it had as the drag began, against its edge of the window, and
        // the dragged one stops where the middle would go under its least (HexSideColumns). Shared out afresh from the
        // dragged width every tick, the other side changed width and slid about under the drag
        float pixels = (chrome.Scale * chrome.UnitScale).X;
        if (resizeLeft && !resizeRight && leftAmount > 0.0f)
        {
            rightWidth = heldRight > 0.0f ? heldRight : rightWidth;
            float room = (available - rightWidth * rightAmount) / leftAmount - leftPadding;
            leftWidth = HexSideColumns.Dragged(treeScroll.Size.X, MIN_SIDE * 0.5f, MAX_SIDE, room, MIN_CENTER / leftAmount, pixels);
        }
        else if (resizeRight && !resizeLeft && rightAmount > 0.0f)
        {
            leftWidth = heldLeft > 0.0f ? heldLeft : leftWidth;
            float room = (available - (leftWidth + leftPadding) * leftAmount) / rightAmount;
            rightWidth = HexSideColumns.Dragged(inspectorScroll.Size.X, MIN_SIDE * 0.5f, MAX_SIDE, room, MIN_CENTER / rightAmount, pixels);
        }

        if (!resizeLeft)
            heldLeft = leftWidth;
        if (!resizeRight)
            heldRight = rightWidth;

        float centerWidth = available - (leftWidth + leftPadding) * leftAmount - rightWidth * rightAmount;
        return (leftWidth, MathF.Max(MIN_CENTER, centerWidth), rightWidth);

        (float Left, float Right) Fit(bool leftOpen)
        {
            float room = MathF.Max(0.0f, available - (leftOpen ? leftPadding : 0.0f));
            float visible = rightAmount + (leftOpen ? 1.0f : 0.0f);
            float oneSideCenter = Math.Clamp(room * 0.65f, MIN_CENTER, 390.0f);
            float targetCenter = leftOpen ? float.Lerp(oneSideCenter, MIN_CENTER, rightAmount) : oneSideCenter;
            float reserve = Math.Clamp(room - MIN_SIDE * visible, MIN_CENTER, targetCenter);
            float sideBudget = MathF.Max(0.0f, room - reserve);
            float least = visible > 0.0f ? Math.Clamp(sideBudget / visible, MIN_SIDE * 0.5f, MIN_SIDE) : MIN_SIDE;
            float extra = (preferredRight - least) * rightAmount + (leftOpen ? preferredLeft - least : 0.0f);
            float share = extra > 0.0f ? Math.Clamp((sideBudget - least * visible) / extra, 0.0f, 1.0f) : 1.0f;
            return (
                resizeLeft ? treeScroll.Size.X : MathF.Floor(float.Lerp(least, preferredLeft, share)),
                resizeRight ? inspectorScroll.Size.X : MathF.Floor(float.Lerp(least, preferredRight, share)));
        }
    }

    /// <summary>
    /// The grip of a side, between its least and its most, and a drag on past the least (to half of it) puts the side away
    /// when it is let go of there, VS Code's way. What it was dragged to is kept only while it is wide enough to keep.
    /// </summary>
    private void SideGrip(UIComponent panel, UIResize edge, bool left)
    {
        (left ? leftGrips : rightGrips).Add(panel);
        Grip(panel, edge, new Vector2(MIN_SIDE * 0.5f, 0.0f), new Vector2(MAX_SIDE, 0.0f), size =>
        {
            // Both halves of a side go with the drag (the tree and the components' list, the properties and the LastRun)
            if (left)
            {
                treeScroll.Size = treeScroll.Size with { X = size.X };
                sideTree.Size = sideTree.Size with { X = size.X };
                if (size.X >= MIN_SIDE) settings.LeftWidth = size.X;
            }
            else
            {
                inspectorScroll.Size = inspectorScroll.Size with { X = size.X };
                running.ValuesTree.Size = running.ValuesTree.Size with { X = size.X };
                if (size.X >= MIN_SIDE) settings.RightWidth = size.X;
            }

            // The rest fitted round it now, in the tick of the drag: the side grew this tick and the middle shrank the
            // next, the side across pushed along by the difference for a frame
            FitChrome();
        });
        panel.OnResizeEnded = size =>
        {
            if (size.X < MIN_SIDE)
            {
                if (left) CollapseLeft();
                else CollapseRight();
            }

            SaveSettings();
        };

        // Dragged by the side's own handle on the line between the side and the middle (HexSplitter), which sizes it the
        // way a grip of its own would. With one of its own as well there were two handles to a line
        panel.Resizable = UIResize.None;
    }

    /// <summary>Puts the left side away after a drag past its least, as wide again as it was kept when it comes back.</summary>
    private void CollapseLeft()
    {
        float width = PreferredSide(settings.LeftWidth, usualLeft);
        treeScroll.Size = treeScroll.Size with { X = width };
        sideTree.Size = sideTree.Size with { X = width };
        if (left.Shown)
            ToggleSideBar();
    }

    /// <summary>The same for the right side, the properties or the LastRun.</summary>
    private void CollapseRight()
    {
        float width = PreferredSide(settings.RightWidth, usualRight);
        inspectorScroll.Size = inspectorScroll.Size with { X = width };
        running.ValuesTree.Size = running.ValuesTree.Size with { X = width };
        if (right.Shown)
            ToggleProperties();
    }

    // How wide the strip is that the pointer takes hold of an edge in, half of it to each side of the line
    internal const float GRIP_HOLD = 10.0f;

    // The handles of the two sides, each the only one on its line (HexSplitter), and the 1pt seam beside the activity bar in flush looks
    private Hex.Shell.HexSplitter? leftSplitter, rightSplitter;
    private Panel? activityDivider;

    /// <summary>The handles of the sides for the tests, the left's and the right's.</summary>
    internal (Hex.Shell.HexSplitter? Left, Hex.Shell.HexSplitter? Right) Splitters => (leftSplitter, rightSplitter);

    /// <summary>
    /// Every tick, the handle of each side laid exactly on the line between the side and the middle, for whichever list
    /// of that side is showing. One handle a line: the lists have no grips of their own, several of them at one line was
    /// handles lighting over each other as the pointer went across.
    /// </summary>
    private void CentreGrips()
    {
        // A double click on the line puts the side back to the width the layout has for it
        leftSplitter ??= chrome.Root.Add(new Hex.Shell.HexSplitter { OnReset = () => ResetSide(left: true) });
        rightSplitter ??= chrome.Root.Add(new Hex.Shell.HexSplitter { OnReset = () => ResetSide(left: false) });
        activityDivider ??= chrome.Root.Add(new Panel { Anchor = Origin.TopLeft, Pivot = Origin.TopLeft, Visible = false, IsHitTestVisible = false });

        UIRect window = chrome.Root.Bounds;
        UISkin? skin = compositor.Skin;
        Vector4 accent = skin?.AccentColor ?? Vector4.One;
        bool flush = skin is not null && Hex.Shell.HexLooks.Flush(skin, Glassy);
        Vector4? restSeam = flush ? ApplyContrastOutline(skin!.BorderColor, skin.TextColor, OsIncreaseContrast) : null;
        // Nothing to hold while Agentic is over the body, the sides' lines aren't there, and a handle laid on where they had
        // been showed as a line down the middle of Agentic
        bool ready = skin is not null && !window.IsEmpty && body.Visible;

        bool showActivitySeam = ready && restSeam is not null && activity.Visible && !activity.Bounds.IsEmpty;
        if (activityDivider.Visible != showActivitySeam)
            activityDivider.Visible = showActivitySeam;
        if (showActivitySeam)
        {
            float seamX = (sidebarOnRight ? activity.Bounds.Min.X - 1.0f : activity.Bounds.Max.X) - window.Min.X;
            var pos = new Vector2(seamX, -(window.Max.Y - activity.Bounds.Max.Y));
            var size = new Vector2(1.0f, activity.Bounds.Height);
            if (activityDivider.Position != pos)
                activityDivider.Position = pos;
            if (activityDivider.Size != size)
                activityDivider.Size = size;
            if (activityDivider.Color != restSeam)
                activityDivider.Color = restSeam;
        }

        leftSplitter.Place(ready && left.Shown ? ShownGrip(leftGrips) : null, sidebarOnRight ? UIResize.Left : UIResize.Right,
            new Vector2((sidebarOnRight ? left.Bounds.Min.X : left.Bounds.Max.X) - window.Min.X, window.Max.Y - left.Bounds.Max.Y), GRIP_HOLD, left.Bounds.Height, accent, restSeam);
        rightSplitter.Place(ready && right.Shown ? ShownGrip(rightGrips) : null, sidebarOnRight ? UIResize.Right : UIResize.Left,
            new Vector2((sidebarOnRight ? right.Bounds.Max.X : right.Bounds.Min.X) - window.Min.X, window.Max.Y - right.Bounds.Max.Y), GRIP_HOLD, right.Bounds.Height, accent, restSeam);
        // And Agentic's, over its columns while it's up
        PlaceNoonGrips(window, accent, skin is not null, restSeam);
    }

    /// <summary>A side back at the width the layout has for it, a double click on its line.</summary>
    private void ResetSide(bool left)
    {
        if (left)
            settings.LeftWidth = 0.0f;
        else
            settings.RightWidth = 0.0f;
        float width = left ? PreferredSide(0.0f, usualLeft) : PreferredSide(0.0f, usualRight);
        if (left)
        {
            treeScroll.Size = treeScroll.Size with { X = width };
            sideTree.Size = sideTree.Size with { X = width };
        }
        else
        {
            inspectorScroll.Size = inspectorScroll.Size with { X = width };
            running.ValuesTree.Size = running.ValuesTree.Size with { X = width };
        }

        SaveSettings();
    }

    // The list of a side that is showing, which is the one a drag of the side's edge sizes: the widest of them when
    // several are (the properties and a page inside them), a drag is counted from how wide what's held was. Null with none
    private static UIComponent? ShownGrip(List<UIComponent> grips)
    {
        UIComponent? widest = null;
        for (int i = 0; i < grips.Count; i++)
        {
            if (grips[i].IsShownInHierarchy && !grips[i].Bounds.IsEmpty && (widest is null || grips[i].Bounds.Width > widest.Bounds.Width))
                widest = grips[i];
        }

        return widest;
    }

    private void Grip(UIComponent panel, UIResize edge, Vector2 least, Vector2 most, Action<Vector2> keep)
    {
        panel.Resizable = edge;
        panel.MinSize = least;
        panel.MaxSize = most;

        // Half the strip to each side of the edge, so it's held on the line between this and what's next to it
        panel.GripSize = GRIP_HOLD * 0.5f;
        panel.GripReach = GRIP_HOLD * 0.5f;
        panel.OnResized = keep;
        panel.OnResizeEnded = _ => SaveSettings();
    }

    /// <summary>
    /// Helper method to give the panels the sizes the settings have for them, the layout's own where they have none, and
    /// the sides shown or not. At once as Hex starts, sliding after.
    /// </summary>
    private void ApplyPanelSizes(bool instantly = false)
    {
        treeScroll.Size = treeScroll.Size with { X = PreferredSide(settings.LeftWidth, usualLeft) };
        inspectorScroll.Size = inspectorScroll.Size with { X = PreferredSide(settings.RightWidth, usualRight) };
        layersScroll.Size = layersScroll.Size with { Y = settings.LayersHeight > 0.0f ? Math.Clamp(settings.LayersHeight, MIN_LAYERS, MAX_LAYERS) : usualLayers };

        ShowLeftPanel(!settings.SideBarHidden, instantly, feedback: false);
        ShowRightPanel(!settings.PropertiesHidden, instantly);
    }

    private void ResetPanels()
    {
        settings.LeftWidth = settings.RightWidth = settings.LayersHeight = settings.PanelHeight = 0.0f;
        settings.NoonFleetWidth = settings.NoonContextWidth = 0.0f;
        bottom.Size = bottom.Size with { Y = 180.0f };
        ApplyPanelSizes();
        SaveSettings();
        Say(Said("sides.panels_reset"));
    }
}
