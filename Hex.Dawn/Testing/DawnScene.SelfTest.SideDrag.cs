using System.Numerics;

using Horizon.UI;
using Horizon.UI.Components;

namespace Hex.Dawn;

// A side dragged by its line, step by step: the side across keeps its width and its outer edge every frame of the drag,
// the middle alone gives and takes. Dragging the left side had the right one changing width and sliding about.
internal sealed partial class DawnScene
{
    // How far a drag's 30 steps go each, unevenly so the widths come out fractional: out, then back
    private static float SideDragStep(int step) => step <= 20 ? 6.3f : -9.1f;

    /// <summary>
    /// Drags a line through 30 steps, watching every frame of it that <paramref name="other"/> keeps the width and the
    /// outer edge it had (<paramref name="outerRight"/>: its right edge, else its left), and that the dragged side moved.
    /// </summary>
    private void DragSideWatching(HexPointerScript test, string name, Func<float> line, Func<float> down, int direction,
        Func<UIComponent> draggedOf, Func<UIComponent> otherOf, bool outerRight)
    {
        // Found as the test runs, Agentic's columns aren't made yet as it's queued
        UIComponent dragged = null!, other = null!;
        float lineAt = 0.0f, downAt = 0.0f, edge = 0.0f, wide = 0.0f, draggedWide = 0.0f, worstEdge = 0.0f, worstWide = 0.0f, draggedMoved = 0.0f;
        int frames = 0;
        float Outer() => outerRight ? other.Bounds.Max.X : other.Bounds.Min.X;
        Func<Vector2> At(int step) => () =>
        {
            float x = lineAt;
            for (int i = 1; i <= step; i++)
                x += SideDragStep(i) * direction;
            return chrome.ToWorld(new Vector2(x, downAt));
        };

        test.Run(() =>
        {
            dragged = draggedOf();
            other = otherOf();
            lineAt = line();
            downAt = down();
            edge = Outer();
            wide = other.Bounds.Width;
            draggedWide = dragged.Bounds.Width;
            worstEdge = worstWide = draggedMoved = 0.0f;
            frames = 0;
            fitProbe = () =>
            {
                frames++;
                worstEdge = MathF.Max(worstEdge, MathF.Abs(Outer() - edge));
                worstWide = MathF.Max(worstWide, MathF.Abs(other.Bounds.Width - wide));
                draggedMoved = MathF.Max(draggedMoved, MathF.Abs(dragged.Bounds.Width - draggedWide));
            };
        });
        test.Press(At(0));
        for (int step = 1; step <= 30; step++)
            test.MoveHeld(At(step));
        test.Release(At(30));
        test.Wait();
        test.Run(() => fitProbe = null);
        test.Check($"{name}: through 30 steps of the drag the side across kept its width and its outer edge every frame", () =>
        {
            bool ok = frames >= 30 && worstEdge <= 0.5f && worstWide <= 0.5f && draggedMoved >= 20.0f;
            if (!ok)
                Console.WriteLine($"[Hex self-test]   {name}: frames {frames} edge moved {worstEdge:0.##} width changed {worstWide:0.##} dragged moved {draggedMoved:0.##}");
            return ok;
        });
    }

    /// <summary>Dawn's sides at 150%: the left one dragged with the right one watched, and the other way round.</summary>
    private void TestSideDrag(HexPointerScript test)
    {
        float sizeBefore = 1.0f, keptLeft = 0.0f, keptRight = 0.0f;
        bool leftWas = true, rightWas = true;
        test.Run(() =>
        {
            sizeBefore = compositor.Scale;
            (keptLeft, keptRight, leftWas, rightWas) = (settings.LeftWidth, settings.RightWidth, left.Shown, right.Shown);
            settings.LeftWidth = settings.RightWidth = 0.0f;
            ShowFace(HexFace.Dawn);
            SetInterfaceSize(1.5f, remember: false);
            ShowLeftPanel(true, instantly: true);
            ShowRightPanel(true, instantly: true);
        });
        test.Settle(0.6f);

        // The left one wider first and back; the right one narrower first and back, at 150% the middle has no room for it wider
        DragSideWatching(test, "side drag: the left side", () => left.Bounds.Max.X, () => left.Bounds.Center.Y, 1, () => left, () => right, outerRight: true);
        test.Settle(0.3f);
        DragSideWatching(test, "side drag: the right side", () => right.Bounds.Min.X, () => right.Bounds.Center.Y, 1, () => right, () => left, outerRight: false);

        test.Run(() =>
        {
            settings.LeftWidth = keptLeft;
            settings.RightWidth = keptRight;
            ApplyPanelSizes(instantly: true);
            ShowLeftPanel(leftWas, instantly: true);
            ShowRightPanel(rightWas, instantly: true);
            SetInterfaceSize(sizeBefore, remember: false);
            SaveSettings();
        });
        test.Wait();
    }

    /// <summary>Agentic's columns the same way: the fleet dragged with Details watched, and Details with the fleet.</summary>
    private void TestNoonSideDrag(HexPointerScript test)
    {
        test.Run(() => settings.NoonFleetWidth = settings.NoonContextWidth = 0.0f);
        test.Settle(0.4f);
        DragSideWatching(test, "noon columns: the fleet", () => agenticTests!.NoonFleet.Bounds.Max.X + 1, () => agenticTests!.NoonFleet.Bounds.Center.Y, 1, () => agenticTests!.NoonFleet, () => agenticTests!.NoonContext, outerRight: true);
        test.Settle(0.3f);
        DragSideWatching(test, "noon columns: Details", () => agenticTests!.NoonContext.Bounds.Min.X - 1, () => agenticTests!.NoonContext.Bounds.Center.Y, 1, () => agenticTests!.NoonContext, () => agenticTests!.NoonFleet, outerRight: false);
        test.Run(() => settings.NoonFleetWidth = settings.NoonContextWidth = 0.0f);
        test.Wait();
    }
}
