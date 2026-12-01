using System.Numerics;

using Hex.Shell;

using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Drawing;

namespace Hex.Dawn;

// Activity rail press feedback and Dock magnification helpers.
// Hover keeps rail buttons steady so hitboxes and nearby glass stay in place. A press shrinks the
// button briefly before it returns to its normal scale.
internal sealed partial class DawnScene
{
    private const float DOCK_MAGNIFY_RADIUS = 72.0f;
    private const float DOCK_MAGNIFY_MAX_BOOST = 0.24f;
    private const float DOCK_MAGNIFY_MAX_SPREAD_Y = 5.5f;
    private const float DOCK_PRESS_SCALE = 0.92f;

    private UISpring[]? dockPressSprings;
    // Sidebar buttons use the drawer's landing pulse. Their press still animates.
    private readonly HashSet<Button> sidebarActivityButtons = [];
    private bool[]? dockWasPressed;
    private bool[]? dockHapticFired;
    private bool dockPressSettled = true;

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
        if (dockPressSprings is not null)
        {
            for (int i = 0; i < dockPressSprings.Length; i++)
                dockPressSprings[i].Snap(1.0f);
        }

        if (dockWasPressed is not null)
            Array.Clear(dockWasPressed);

        if (dockHapticFired is not null)
            Array.Clear(dockHapticFired);

        IReadOnlyList<UIComponent> children = activity.Children;
        for (int i = 0; i < children.Count; i++)
        {
            if (children[i] is Button btn)
            {
                btn.VisualScale = Vector2.One;
                btn.VisualOffset = Vector2.Zero;
            }
        }

        dockPressSettled = true;
    }

    private void EnsureDockPressSlots(int childCount)
    {
        if (dockPressSprings is null || dockPressSprings.Length < childCount)
        {
            var allocated = new UISpring[childCount];
            int prevLen = dockPressSprings?.Length ?? 0;
            for (int i = 0; i < childCount; i++)
                allocated[i] = i < prevLen ? dockPressSprings![i] : new UISpring(1.0f);
            dockPressSprings = allocated;
        }

        if (dockWasPressed is null || dockWasPressed.Length < childCount)
        {
            var allocated = new bool[childCount];
            if (dockWasPressed is not null)
                Array.Copy(dockWasPressed, allocated, dockWasPressed.Length);
            dockWasPressed = allocated;
        }

        if (dockHapticFired is null || dockHapticFired.Length < childCount)
        {
            var allocated = new bool[childCount];
            if (dockHapticFired is not null)
                Array.Copy(dockHapticFired, allocated, dockHapticFired.Length);
            dockHapticFired = allocated;
        }
    }

    /// <summary>Plays press feedback and bounces an activated activity button back to its normal scale.</summary>
    internal void PulseDockButton(Button? target)
    {
        if (target is null || !activity.Visible)
            return;

        IReadOnlyList<UIComponent> children = activity.Children;
        int childCount = children.Count;
        int index = -1;
        for (int i = 0; i < childCount; i++)
        {
            if (ReferenceEquals(children[i], target))
            {
                index = i;
                break;
            }
        }

        if (index < 0)
            return;

        EnsureDockPressSlots(childCount);
        if (!dockHapticFired![index] && !sidebarActivityButtons.Contains(target))
            PlayPanelFeedback();
        dockHapticFired[index] = false;

        float speed = compositor.AnimationSpeed;
        if (speed <= 0.0f || !UIDrawList.Motion)
        {
            dockPressSprings![index].Snap(1.0f);
            target.VisualScale = Vector2.One;
            target.VisualOffset = Vector2.Zero;
            return;
        }

        if (dockPressSprings![index].Value > DOCK_PRESS_SCALE + 0.01f)
            dockPressSprings[index].Snap(DOCK_PRESS_SCALE);
        dockPressSprings[index].SetTarget(1.0f);

        float scale = Math.Clamp(dockPressSprings[index].Value, 0.90f, 1.02f);
        target.VisualScale = new Vector2(scale);
        target.VisualOffset = Vector2.Zero;
        dockPressSettled = false;
        Engine.WindowManager?.RequestSmooth();
    }

    /// <summary>
    /// Every tick: animates presses on activity rail buttons while keeping
    /// hovered buttons rock-steady at 1.0x scale and zero offset (zero-allocation idle fast path).
    /// </summary>
    private void UpdateDockMagnify(float dt)
    {
        if (!activity.VisibleInHierarchy)
        {
            if (!dockPressSettled)
                ResetDockMagnify();
            return;
        }

        float speed = compositor.AnimationSpeed;
        bool animate = speed > 0.0f && UIDrawList.Motion;

        IReadOnlyList<UIComponent> children = activity.Children;
        int childCount = children.Count;
        if (childCount == 0)
        {
            dockPressSettled = true;
            return;
        }

        bool anyPressed = false;
        for (int i = 0; i < childCount; i++)
        {
            if (children[i] is Button { Visible: true, IsPressed: true, IsHovered: true, EnabledInHierarchy: true })
            {
                anyPressed = true;
                break;
            }
        }

        if (!anyPressed && dockPressSettled)
            return;

        if (!animate)
        {
            ResetDockMagnify();
            return;
        }

        EnsureDockPressSlots(childCount);

        bool anyPressMoving = false;
        bool anySquished = false;

        for (int i = 0; i < childCount; i++)
        {
            if (children[i] is not Button btn)
                continue;

            if (!btn.Visible || btn.Bounds.IsEmpty)
            {
                dockPressSprings![i].Snap(1.0f);
                dockWasPressed![i] = false;
                dockHapticFired![i] = false;
                btn.VisualScale = Vector2.One;
                btn.VisualOffset = Vector2.Zero;
                continue;
            }

            bool pressed = btn.IsPressed && btn.IsHovered && btn.EnabledInHierarchy;
            if (pressed && !dockWasPressed![i] && !sidebarActivityButtons.Contains(btn))
            {
                PlayPanelFeedback();
                dockHapticFired![i] = true;
            }
            else if (!btn.IsPressed)
            {
                dockHapticFired![i] = false;
            }
            dockWasPressed![i] = pressed;

            float pressTarget = pressed ? DOCK_PRESS_SCALE : 1.0f;
            dockPressSprings![i].SetTarget(pressTarget);
            bool pressMoving = dockPressSprings[i].Step(dt, UISpringPreset.Interactive, speedScale: speed, positionEpsilon: 0.001f);
            anyPressMoving |= pressMoving;

            float pressScale = Math.Clamp(dockPressSprings[i].Value, 0.90f, 1.02f);
            bool neutralPress = !pressed && !pressMoving && MathF.Abs(pressScale - 1.0f) <= 0.001f;

            if (neutralPress)
            {
                if (btn.VisualScale != Vector2.One) btn.VisualScale = Vector2.One;
                if (btn.VisualOffset != Vector2.Zero) btn.VisualOffset = Vector2.Zero;
                continue;
            }

            anySquished = true;
            btn.VisualScale = new Vector2(pressScale);
            btn.VisualOffset = Vector2.Zero;
        }

        dockPressSettled = !anyPressed && !anyPressMoving && !anySquished;

        if (anyPressMoving)
            Engine.WindowManager?.RequestSmooth();
    }
}
