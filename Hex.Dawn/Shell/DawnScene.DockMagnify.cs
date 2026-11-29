using System.Numerics;

using Hex.Shell;

using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Drawing;

namespace Hex.Dawn;

// macOS Dock-style cosine-bell wave magnification along the vertical Glass Activity Bar.
// Uses pre-allocated UISpring slots and exits immediately with zero allocations when the glass dock
// is inactive or settled at rest.
internal sealed partial class DawnScene
{
    private const float DOCK_MAGNIFY_RADIUS = 72.0f;
    private const float DOCK_MAGNIFY_MAX_BOOST = 0.24f;
    private const float DOCK_MAGNIFY_SHIFT_X = 9.0f;
    private const float DOCK_MAGNIFY_MAX_SPREAD_Y = 5.5f;
    private const float DOCK_PRESS_SCALE = 0.96f;

    private UISpring[]? dockScaleSprings;
    private UISpring[]? dockPressSprings;
    private bool dockMagnifySettled = true;
    private bool dockPressSettled = true;
    private float dockLastPointerY;
    private bool dockHasLastPointerY;

    /// <summary>
    /// Computes a gentle vertical spread offset pushing neighboring dock buttons slightly away from the hovered icon
    /// while keeping the icon directly under the pointer centered and returning cleanly to zero as scale settles to 1.
    /// </summary>
    internal static float ComputeDockSpreadY(
        float buttonCenterY,
        float pointerY,
        float scale,
        float radiusPx = DOCK_MAGNIFY_RADIUS,
        float maxBoost = DOCK_MAGNIFY_MAX_BOOST,
        float maxSpreadPx = DOCK_MAGNIFY_MAX_SPREAD_Y)
    {
        float boost = MathF.Max(0.0f, scale - 1.0f);
        if (boost <= 0.0005f || !(radiusPx > 0.0f) || !(maxBoost > 0.0f) || !(maxSpreadPx > 0.0f))
            return 0.0f;

        float dy = buttonCenterY - pointerY;
        float dist = MathF.Abs(dy);
        if (dist < 1.0f || dist >= radiusPx)
            return 0.0f;

        float wave = MathF.Sin(MathF.PI * (dist / radiusPx));
        float normalizedBoost = Math.Clamp(boost / maxBoost, 0.0f, 1.0f);
        return MathF.Sign(dy) * wave * normalizedBoost * maxSpreadPx;
    }

    /// <summary>
    /// Advances a pre-allocated array of dock magnification springs toward cosine-bell target scales
    /// (or back to 1.0f when not hovered). Returns true while any spring is still moving.
    /// </summary>
    internal static bool StepDockMagnifySprings(
        UISpring[] springs,
        ReadOnlySpan<float> centerYs,
        float pointerY,
        bool hovered,
        float dt,
        float speedScale,
        float radiusPx = DOCK_MAGNIFY_RADIUS,
        float maxBoost = DOCK_MAGNIFY_MAX_BOOST)
    {
        int count = Math.Min(springs.Length, centerYs.Length);
        bool animate = speedScale > 0.0f;
        bool moving = false;

        for (int i = 0; i < count; i++)
        {
            float target = hovered
                ? UIDockMagnifier.ScaleForDistance(MathF.Abs(pointerY - centerYs[i]), radiusPx, maxBoost)
                : 1.0f;

            if (!animate)
            {
                springs[i].Snap(hovered ? target : 1.0f);
                continue;
            }

            springs[i].SetTarget(target);
            moving |= springs[i].Step(dt, response: 0.16f, dampingRatio: 0.84f, speedScale: speedScale);
        }

        return moving;
    }

    /// <summary>Immediately snaps all activity dock buttons back to their neutral scale and offset.</summary>
    internal void ResetDockMagnify()
    {
        if (dockScaleSprings is not null)
        {
            for (int i = 0; i < dockScaleSprings.Length; i++)
                dockScaleSprings[i].Snap(1.0f);
        }

        if (dockPressSprings is not null)
        {
            for (int i = 0; i < dockPressSprings.Length; i++)
                dockPressSprings[i].Snap(1.0f);
        }

        IReadOnlyList<UIComponent> children = activity.Children;
        for (int i = 0; i < children.Count; i++)
        {
            if (children[i] is Button btn)
            {
                btn.VisualScale = Vector2.One;
                btn.VisualOffset = Vector2.Zero;
            }
        }

        dockMagnifySettled = true;
        dockPressSettled = true;
        dockHasLastPointerY = false;
    }

    /// <summary>Every tick: drives vertical Glass Dock cosine-bell magnification and tactile press squish with a zero-allocation idle fast path.</summary>
    private void UpdateDockMagnify(float dt)
    {
        if (!activity.Visible)
        {
            if (!dockMagnifySettled || !dockPressSettled)
                ResetDockMagnify();
            return;
        }

        bool dockEnabled = compositor.Skin is { } skin && Glassy && !HexLooks.Flush(skin, true);
        float speed = compositor.AnimationSpeed;
        bool animate = speed > 0.0f && UIDrawList.Motion;
        bool hovered = dockEnabled && animate && activity.IsHovered && activity.Module is not null;

        IReadOnlyList<UIComponent> children = activity.Children;
        int childCount = children.Count;
        if (childCount == 0)
        {
            dockMagnifySettled = true;
            dockPressSettled = true;
            return;
        }

        bool anyPressed = false;
        if (animate && activity.IsHovered)
        {
            for (int i = 0; i < childCount; i++)
            {
                if (children[i] is Button { Visible: true, IsPressed: true, IsHovered: true, EnabledInHierarchy: true })
                {
                    anyPressed = true;
                    break;
                }
            }
        }

        if (!hovered && dockMagnifySettled && !anyPressed && dockPressSettled)
            return;

        if (!animate)
        {
            ResetDockMagnify();
            return;
        }

        if (dockScaleSprings is null || dockScaleSprings.Length < childCount)
        {
            var allocated = new UISpring[childCount];
            int prevLen = dockScaleSprings?.Length ?? 0;
            for (int i = 0; i < childCount; i++)
                allocated[i] = i < prevLen ? dockScaleSprings![i] : new UISpring(1.0f);
            dockScaleSprings = allocated;
        }

        if (dockPressSprings is null || dockPressSprings.Length < childCount)
        {
            var allocated = new UISpring[childCount];
            int prevLen = dockPressSprings?.Length ?? 0;
            for (int i = 0; i < childCount; i++)
                allocated[i] = i < prevLen ? dockPressSprings![i] : new UISpring(1.0f);
            dockPressSprings = allocated;
        }

        if (hovered)
        {
            dockLastPointerY = activity.Module!.ToLocal(compositor.Pointer.Position).Y;
            dockHasLastPointerY = true;
        }

        bool anyMagnifyMoving = false;
        bool anyElevated = false;
        bool anyPressMoving = false;
        bool anySquished = false;

        for (int i = 0; i < childCount; i++)
        {
            if (children[i] is not Button btn)
                continue;

            if (!btn.Visible || btn.Bounds.IsEmpty)
            {
                dockScaleSprings[i].Snap(1.0f);
                dockPressSprings[i].Snap(1.0f);
                btn.VisualScale = Vector2.One;
                btn.VisualOffset = Vector2.Zero;
                continue;
            }

            float magnifyTarget = hovered
                ? UIDockMagnifier.ScaleForDistance(MathF.Abs(dockLastPointerY - btn.Bounds.Center.Y), DOCK_MAGNIFY_RADIUS, DOCK_MAGNIFY_MAX_BOOST)
                : 1.0f;

            bool magnifyMoving = false;
            if (dockEnabled || !dockMagnifySettled)
            {
                dockScaleSprings[i].SetTarget(magnifyTarget);
                magnifyMoving = dockScaleSprings[i].Step(dt, UISpringPreset.Interactive, speedScale: speed);
                anyMagnifyMoving |= magnifyMoving;
            }
            else
            {
                dockScaleSprings[i].Snap(1.0f);
            }

            bool pressed = btn.IsPressed && btn.IsHovered && btn.EnabledInHierarchy;
            float pressTarget = pressed ? DOCK_PRESS_SCALE : 1.0f;
            dockPressSprings[i].SetTarget(pressTarget);
            bool pressMoving = dockPressSprings[i].Step(dt, UISpringPreset.Interactive, speedScale: speed, positionEpsilon: 0.001f);
            anyPressMoving |= pressMoving;

            float magnifyScale = Math.Clamp(dockScaleSprings[i].Value, 1.0f, 1.0f + DOCK_MAGNIFY_MAX_BOOST + 0.04f);
            float pressScale = Math.Clamp(dockPressSprings[i].Value, 0.92f, 1.02f);

            bool neutralMagnify = !hovered && !magnifyMoving && MathF.Abs(magnifyScale - 1.0f) <= 0.001f;
            bool neutralPress = !pressed && !pressMoving && MathF.Abs(pressScale - 1.0f) <= 0.001f;

            if (neutralMagnify && neutralPress)
            {
                btn.VisualScale = Vector2.One;
                btn.VisualOffset = Vector2.Zero;
                continue;
            }

            if (!neutralMagnify)
                anyElevated = true;
            if (!neutralPress)
                anySquished = true;

            float finalScale = magnifyScale * pressScale;
            float shiftX = (magnifyScale - 1.0f) * DOCK_MAGNIFY_SHIFT_X;
            float spreadY = dockHasLastPointerY && !neutralMagnify ? ComputeDockSpreadY(btn.Bounds.Center.Y, dockLastPointerY, magnifyScale) : 0.0f;
            btn.VisualScale = new Vector2(finalScale);
            btn.VisualOffset = new Vector2(shiftX, spreadY);
        }

        dockMagnifySettled = !hovered && !anyMagnifyMoving && !anyElevated;
        dockPressSettled = !anyPressed && !anyPressMoving && !anySquished;
        if (dockMagnifySettled)
            dockHasLastPointerY = false;

        if (anyMagnifyMoving || anyPressMoving)
            Engine.WindowManager?.RequestSmooth();
    }
}
