using System.Numerics;

using Horizon.Platform;
using Horizon.Rendering;
using Horizon.UI;
using Horizon.UI.Components;

namespace Hex.Dawn;

// Two files side by side, Ctrl+\ (VS Code's editor groups, two at the most). The moves and the characters, a layout's code
// and the texts it names, the shared file and the fighter's own. Both editors are in the code panel, one on its left and
// one on its right, separated by a draggable HexSplitter with a magnetic 50/50 center snap and double-click reset. The
// document on screen (what the values, the outline and every command are about) is whichever side has the keyboard, a click
// into the other side makes that one it. A tab opened goes into the side that's on screen, "Open to the side" on a tab
// puts it in the other. Only code goes side by side, the designer, the table and an extension's view take the whole middle
// as they always did.
internal sealed partial class DawnScene
{
    // The two sides while the middle is split, null for both when it isn't
    private HexDocument? splitLeft, splitRight;

    // The gap between the two, draggable ratio limits, and magnetic center snap zone
    private const float SPLIT_GAP = 4.0f;
    private const float MIN_SPLIT_SHARE = 0.25f;
    private const float MAX_SPLIT_SHARE = 0.75f;
    private const float SPLIT_SNAP_UNITS = 12.0f;

    private float splitShare = 0.5f;
    private bool splitSnappedCenter = true;
    private Hex.Shell.HexSplitter? splitDivider;

    private bool Split => splitLeft is not null && splitRight is not null;

    /// <summary>Only editable code/text tabs (never pictures, HDR assets, or merge views) participate in split editors.</summary>
    private static bool CanSplit(HexDocument doc) =>
        doc.IsText && doc.Picture is null && doc.HdrImage is null && doc.Merge is null;

    /// <summary>Current horizontal share given to the left split editor (0.25 to 0.75, default 0.5).</summary>
    internal float SplitShare => splitShare;

    /// <summary>The draggable divider laid between the split editors, null until first split.</summary>
    internal Hex.Shell.HexSplitter? SplitDivider => splitDivider;

    /// <summary>Ctrl+\, the file on screen put on the right of the one shown before it, or back to one side.</summary>
    private void ToggleSplit()
    {
        if (document.Merge is not null)
            return;
        if (Split)
        {
            Unsplit();
            Say(Said("split.joined"));
            return;
        }

        if (!CanSplit(document))
        {
            Say(document.Picture is not null || document.HdrImage is not null
                ? "Only code files can be split side by side."
                : Said("split.needs_other"), error: true);
            return;
        }

        HexDocument? other = documents.LastOrDefault(open => open != document && CanSplit(open) && open.Path is not null);
        if (other is null)
        {
            Say(Said("split.needs_other"), error: true);
            return;
        }

        splitLeft = other;
        splitRight = document;
        PlaceEditors();
        Say(Said("split.split", ("left", other.Name), ("right", document.Name)));
    }

    /// <summary>A file opened in the side that isn't on screen, the middle split for it first if it wasn't.</summary>
    private void OpenToSide(HexDocument opened)
    {
        if (opened == document || opened.Merge is not null || document.Merge is not null)
            return;

        if (!CanSplit(opened) || !CanSplit(document))
        {
            if (opened.Picture is not null || opened.HdrImage is not null || document.Picture is not null || document.HdrImage is not null)
                Say("Only code files can be split side by side.", error: true);
            return;
        }

        HexDocument here = document;
        if (!Split)
        {
            splitLeft = here;
            splitRight = opened;
        }
        else if (here == splitLeft)
        {
            splitRight = opened;
        }
        else
        {
            splitLeft = opened;
        }

        Show(opened);
    }

    private void Unsplit()
    {
        splitLeft = splitRight = null;
        splitDivider?.Place(false, default, 0.0f, 0.0f, Vector4.Zero);
        PlaceEditors();
    }

    /// <summary>
    /// The document that was on screen swapped for another, which side it goes in. One of the two already, it's that side
    /// that's on screen now, anything else goes in the side that was. Not code, the split ends.
    /// </summary>
    private void SplitFollows(HexDocument was, HexDocument shown)
    {
        if (!Split)
            return;

        if (!CanSplit(shown) || !documents.Contains(splitLeft!) || !documents.Contains(splitRight!)
            || !CanSplit(splitLeft!) || !CanSplit(splitRight!))
        {
            splitLeft = splitRight = null;
            splitDivider?.Place(false, default, 0.0f, 0.0f, Vector4.Zero);
            return;
        }

        if (shown == splitLeft || shown == splitRight)
            return;

        if (was == splitLeft)
            splitLeft = shown;
        else
            splitRight = shown;
    }

    /// <summary>The editors in the code panel, the one on screen alone filling it, or the two of a split side by side.</summary>
    private void PlaceEditors()
    {
        codeScroll.Clip = true;
        foreach (var child in codeScroll.Children.ToArray())
        {
            if (child is CodeEditor)
                codeScroll.Remove(child);
        }

        ShowMergePanel();
        if (document.Merge is not null)
        {
            splitDivider?.Place(false, default, 0.0f, 0.0f, Vector4.Zero);
            return;
        }

        if (!Split)
        {
            splitDivider?.Place(false, default, 0.0f, 0.0f, Vector4.Zero);
            document.Editor.Fill = UIFill.Both;
            document.Editor.Anchor = Origin.Center;
            document.Editor.Pivot = Origin.Center;
            document.Editor.Position = Vector2.Zero;
            codeScroll.Add(document.Editor);
            return;
        }

        foreach (var (side, anchor) in new[] { (splitLeft!, Origin.Left), (splitRight!, Origin.Right) })
        {
            side.Editor.Fill = UIFill.Vertical;
            side.Editor.Anchor = anchor;
            side.Editor.Pivot = anchor;
            side.Editor.Position = Vector2.Zero;
            codeScroll.Add(side.Editor);
        }

        FitSplit();
    }

    /// <summary>Sizes the two split editors by <see cref="splitShare"/> (default 50/50) and updates the divider handle.</summary>
    private void FitSplit()
    {
        if (!Split)
        {
            splitDivider?.Place(false, default, 0.0f, 0.0f, Vector4.Zero);
            return;
        }

        float available = MathF.Max(160.0f, codeScroll.Size.X - SPLIT_GAP);
        float share = Math.Clamp(splitShare, MIN_SPLIT_SHARE, MAX_SPLIT_SHARE);
        float leftWidth = MathF.Max(80.0f, MathF.Floor(available * share));
        float rightWidth = MathF.Max(80.0f, available - leftWidth);
        splitLeft!.Editor.Size = new Vector2(leftWidth, 0.0f);
        splitRight!.Editor.Size = new Vector2(rightWidth, 0.0f);
        PlaceSplitDivider();
    }

    private void PlaceSplitDivider()
    {
        UIRect window = chrome.Root.Bounds;
        bool active = Split && !LayoutTools && body.Visible && codeScroll.Visible && !window.IsEmpty && !codeScroll.Bounds.IsEmpty
            && document.Merge is null && compositor.Skin is not null;

        if (!active)
        {
            splitDivider?.Place(false, default, 0.0f, 0.0f, Vector4.Zero);
            return;
        }

        splitDivider ??= chrome.Root.Add(new Hex.Shell.HexSplitter
        {
            OnReset = () =>
            {
                if (!splitSnappedCenter)
                    PlatformHaptics.Perform(HapticPattern.Alignment);
                splitShare = 0.5f;
                splitSnappedCenter = true;
                FitSplit();
                Engine.WindowManager.NoteChange();
            },
            OnDrag = DragSplitDivider
        });

        UIRect area = codeScroll.Bounds;
        float available = MathF.Max(1.0f, area.Width - SPLIT_GAP);
        float boundaryX = !splitLeft!.Editor.Bounds.IsEmpty
            ? splitLeft.Editor.Bounds.Max.X + SPLIT_GAP * 0.5f - window.Min.X
            : area.Min.X + available * splitShare + SPLIT_GAP * 0.5f - window.Min.X;
        float boundaryY = window.Max.Y - area.Max.Y;
        var skin = compositor.Skin!;
        Vector4 restSeam = ApplyContrastOutline(skin.BorderColor, skin.TextColor, OsIncreaseContrast);
        splitDivider.Place(true, new Vector2(boundaryX, boundaryY), GRIP_HOLD, area.Height, skin.AccentColor, rest: restSeam);
    }

    private void DragSplitDivider(Vector2 point)
    {
        UIRect area = codeScroll.Bounds;
        if (area.Width <= SPLIT_GAP + 1.0f)
            return;

        float available = area.Width - SPLIT_GAP;
        float rawX = point.X - area.Min.X - SPLIT_GAP * 0.5f;
        float centerX = available * 0.5f;
        bool atCenter = MathF.Abs(rawX - centerX) <= SPLIT_SNAP_UNITS;

        float nextShare;
        if (atCenter)
        {
            nextShare = 0.5f;
            if (!splitSnappedCenter)
            {
                splitSnappedCenter = true;
                PlatformHaptics.Perform(HapticPattern.Alignment);
            }
        }
        else
        {
            splitSnappedCenter = false;
            nextShare = Math.Clamp(rawX / available, MIN_SPLIT_SHARE, MAX_SPLIT_SHARE);
        }

        if (nextShare != splitShare)
        {
            splitShare = nextShare;
            FitSplit();
            Engine.WindowManager.NoteChange();
        }
    }

    /// <summary>Every tick, a click into the side that isn't on screen makes it the one, and a side that was closed ends the split.</summary>
    private void UpdateSplit()
    {
        if (!Split)
        {
            if (splitDivider is { Visible: true })
                splitDivider.Place(false, default, 0.0f, 0.0f, Vector4.Zero);
            return;
        }

        if (!documents.Contains(splitLeft!) || !documents.Contains(splitRight!) || !CanSplit(splitLeft!) || !CanSplit(splitRight!))
        {
            HexDocument? leftDoc = documents.Contains(splitLeft!) ? splitLeft : documents.Contains(splitRight!) ? splitRight : null;
            Unsplit();
            if (leftDoc is not null && leftDoc != document)
                Show(leftDoc);
            return;
        }

        PlaceSplitDivider();

        HexDocument other = document == splitLeft ? splitRight! : splitLeft!;
        if (compositor.Focus == other.Editor)
            Show(other);
    }
}
