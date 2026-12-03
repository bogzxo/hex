using System.Numerics;

using Hex.Shell;

using Horizon.Platform;
using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Drawing;

namespace Hex.Dawn;

// macOS Stage Focus Mode (Shift+Alt+Z). Retracts sidebars and bottom panels, frames the active editor island
// generously, and softly attenuates the title bar and status bar opacity to 0.42f while keeping them visible
// so FitChrome() geometry invariants hold, rising smoothly back to 1.0f whenever the pointer approaches the top
// or bottom 48px band of the window. Zero per-tick allocations when inactive.
internal sealed partial class DawnScene
{
    private const float FOCUS_REST_OPACITY = 0.42f;
    private const float FOCUS_REVEAL_BAND = 48.0f;
    private const float FOCUS_CENTER_INSET = 16.0f;
    private const float FOCUS_CENTER_RADIUS = 18.0f;
    private const float FOCUS_CENTER_GLASS_LIFT = 22.0f;

    private (bool Left, bool Right, bool Panel)? focusModeFrom;
    private bool focusModeActive;
    private bool focusChromeSettled = true;
    private bool focusCenterSpringsInitialized;
    private float focusCenterBaseInset;
    private float focusCenterBaseRadius;
    private float focusCenterBaseLift;
    private UISpring focusTopOpacitySpring = new(1.0f);
    private UISpring focusBottomOpacitySpring = new(1.0f);
    private UISpring focusCenterInsetSpring = new(CARD_INSET);
    private UISpring focusCenterRadiusSpring = new(CARD_RADIUS);
    private UISpring focusCenterLiftSpring = new(0.0f);

    /// <summary>Whether macOS Stage Focus Mode is currently active.</summary>
    internal bool IsFocusMode => focusModeActive;

    /// <summary>Whether Stage Focus Mode chrome springs (opacity and center framing) have settled.</summary>
    internal bool IsFocusChromeSettled => focusChromeSettled;

    /// <summary>
    /// Advances Stage Focus Mode center card framing springs (inset, radius, lift) using
    /// <see cref="UISpringPreset.Smooth"/>, snapping immediately when motion is disabled.
    /// </summary>
    internal static bool StepFocusModeChromeSprings(
        ref UISpring insetSpring,
        ref UISpring radiusSpring,
        ref UISpring liftSpring,
        float targetInset,
        float targetRadius,
        float targetLift,
        float dt,
        float speedScale,
        bool motionEnabled)
    {
        if (!motionEnabled || speedScale <= 0.0f)
        {
            insetSpring.Snap(targetInset);
            radiusSpring.Snap(targetRadius);
            liftSpring.Snap(targetLift);
            return false;
        }

        insetSpring.SetTarget(targetInset);
        radiusSpring.SetTarget(targetRadius);
        liftSpring.SetTarget(targetLift);

        bool moving = insetSpring.Step(dt, UISpringPreset.Smooth, speedScale: speedScale, positionEpsilon: 0.1f);
        moving |= radiusSpring.Step(dt, UISpringPreset.Smooth, speedScale: speedScale, positionEpsilon: 0.1f);
        moving |= liftSpring.Step(dt, UISpringPreset.Smooth, speedScale: speedScale, positionEpsilon: 0.1f);
        return moving;
    }

    /// <summary>Registers Stage Focus Mode in View > Appearance (Shift+Alt+Z).</summary>
    private void BuildFocusMode()
    {
        commands.Add("View/appearance/look:screen", "Stage Focus Mode", ToggleFocusMode, "Shift+Alt+Z", "layout-centered", UIKeyUse.BoundWhileTyping)
            .IsChecked = () => IsFocusMode;
    }

    /// <summary>Computes the center card framing (inset, radius, lift) for Stage Focus Mode, respecting flush skins.</summary>
    internal static (float Inset, float Radius, float Lift) FocusModeCenterStyle(
        bool focusMode,
        bool flush,
        bool glassy,
        float defaultInset,
        float defaultRadius,
        float defaultLift) =>
        focusMode && !flush
            ? (FOCUS_CENTER_INSET, FOCUS_CENTER_RADIUS, glassy ? FOCUS_CENTER_GLASS_LIFT : 0.0f)
            : (defaultInset, defaultRadius, defaultLift);

    /// <summary>Toggles Stage Focus Mode on or off.</summary>
    internal void ToggleFocusMode()
    {
        if (focusModeActive)
            ExitFocusMode();
        else
            EnterFocusMode();
    }

    /// <summary>Enters Stage Focus Mode, saving panel visibility and softly dimming the chrome bars.</summary>
    internal void EnterFocusMode()
    {
        if (focusModeActive)
            return;

        // Compose safely with Quiet/Zen mode: capture current visibility without overwriting quietFrom.
        focusModeFrom = (left.Shown, right.Shown, bottom.Shown);
        focusModeActive = true;
        focusChromeSettled = false;

        ShowLeftPanel(false);
        right.Show(false);
        bottom.Show(false);

        // Keep top.Visible and statusBar.Visible true at all times so FitChrome() geometry stays intact.
        top.Visible = true;
        statusBar.Visible = true;

        if (compositor.AnimationSpeed <= 0.0f || !UIDrawList.Motion)
        {
            focusTopOpacitySpring.Snap(FOCUS_REST_OPACITY);
            focusBottomOpacitySpring.Snap(FOCUS_REST_OPACITY);
            top.Opacity = FOCUS_REST_OPACITY;
            statusBar.Opacity = FOCUS_REST_OPACITY;
        }
        else
        {
            focusTopOpacitySpring.SetTarget(FOCUS_REST_OPACITY);
            focusBottomOpacitySpring.SetTarget(FOCUS_REST_OPACITY);
        }

        DressChrome();
        PlatformHaptics.Perform(HapticPattern.Alignment);
        Say("Stage Focus Mode enabled.");
        Engine.WindowManager?.RequestSmooth();
    }

    /// <summary>Exits Stage Focus Mode, restoring previously visible sidebars/panels and full bar opacity.</summary>
    internal void ExitFocusMode()
    {
        if (!focusModeActive)
            return;

        focusModeActive = false;
        focusChromeSettled = false;

        if (focusModeFrom is { } was)
        {
            focusModeFrom = null;
            if (!Quiet)
            {
                if (was.Left) ShowLeftPanel(true, feedback: false);
                if (was.Right) right.Show(true);
                if (was.Panel) bottom.Show(true);
            }
        }

        if (compositor.AnimationSpeed <= 0.0f || !UIDrawList.Motion)
        {
            focusTopOpacitySpring.Snap(1.0f);
            focusBottomOpacitySpring.Snap(1.0f);
            top.Opacity = 1.0f;
            statusBar.Opacity = 1.0f;
            focusChromeSettled = true;
        }
        else
        {
            focusTopOpacitySpring.SetTarget(1.0f);
            focusBottomOpacitySpring.SetTarget(1.0f);
        }

        DressChrome();
        PlatformHaptics.Perform(HapticPattern.Alignment);
        Say("Stage Focus Mode off.");
        Engine.WindowManager?.RequestSmooth();
    }

    /// <summary>Applies generous center-island framing targets during Stage Focus Mode. Called at the end of <see cref="DressChrome"/>.</summary>
    private void ApplyFocusModeChrome()
    {
        if (compositor.Skin is not { } skin || center is null)
            return;

        bool glassy = Glassy;
        bool flush = HexLooks.Flush(skin, glassy);
        focusCenterBaseInset = center.Inset;
        focusCenterBaseRadius = center.Radius;
        focusCenterBaseLift = center.Lift;

        var (targetInset, targetRadius, targetLift) = FocusModeCenterStyle(
            focusModeActive, flush, glassy, focusCenterBaseInset, focusCenterBaseRadius, focusCenterBaseLift);

        bool animate = compositor.AnimationSpeed > 0.0f && UIDrawList.Motion;
        if (!focusCenterSpringsInitialized || flush || !animate)
        {
            focusCenterInsetSpring.Snap(targetInset);
            focusCenterRadiusSpring.Snap(targetRadius);
            focusCenterLiftSpring.Snap(targetLift);
            focusCenterSpringsInitialized = true;
            center.Inset = targetInset;
            center.Radius = targetRadius;
            center.Lift = targetLift;
            return;
        }

        focusCenterInsetSpring.SetTarget(targetInset);
        focusCenterRadiusSpring.SetTarget(targetRadius);
        focusCenterLiftSpring.SetTarget(targetLift);

        // Preserve current spring position across DressChrome() so framing glides smoothly rather than jumping.
        center.Inset = MathF.Max(0.0f, focusCenterInsetSpring.Value);
        center.Radius = MathF.Max(0.0f, focusCenterRadiusSpring.Value);
        center.Lift = MathF.Max(0.0f, focusCenterLiftSpring.Value);
        if (!focusCenterInsetSpring.IsSettled || !focusCenterRadiusSpring.IsSettled || !focusCenterLiftSpring.IsSettled)
            focusChromeSettled = false;
    }

    /// <summary>Every tick: smoothly adapts top/bottom bar opacity and center framing when Stage Focus Mode is active or restoring. Zero work when idle.</summary>
    private void UpdateFocusMode(float dt)
    {
        if (!focusModeActive && focusChromeSettled)
            return;

        // Keep top and statusBar visible at all times so FitChrome() geometry invariants hold.
        if (!top.Visible) top.Visible = true;
        if (!statusBar.Visible) statusBar.Visible = true;

        float targetTop = 1.0f;
        float targetBottom = 1.0f;

        if (focusModeActive)
        {
            UIRect frame = chrome.Frame;
            Vector2 pointerLocal = chrome.ToLocal(compositor.Pointer.Position);
            bool nearTop = !frame.IsEmpty && pointerLocal.Y >= frame.Max.Y - FOCUS_REVEAL_BAND;
            bool nearBottom = !frame.IsEmpty && pointerLocal.Y <= frame.Min.Y + FOCUS_REVEAL_BAND;
            bool menuOpen = menu.OpenMenu is not null;

            targetTop = nearTop || menuOpen ? 1.0f : FOCUS_REST_OPACITY;
            targetBottom = nearBottom ? 1.0f : FOCUS_REST_OPACITY;
        }

        bool flush = compositor.Skin is { } skin && HexLooks.Flush(skin, Glassy);
        var (targetInset, targetRadius, targetLift) = FocusModeCenterStyle(
            focusModeActive, flush, Glassy, focusCenterBaseInset, focusCenterBaseRadius, focusCenterBaseLift);

        float speed = compositor.AnimationSpeed;
        bool motion = UIDrawList.Motion;
        bool animate = speed > 0.0f && motion;
        bool moving = false;

        if (!animate)
        {
            focusTopOpacitySpring.Snap(targetTop);
            focusBottomOpacitySpring.Snap(targetBottom);
        }
        else
        {
            focusTopOpacitySpring.SetTarget(targetTop);
            focusBottomOpacitySpring.SetTarget(targetBottom);
            moving |= focusTopOpacitySpring.Step(dt, UISpringPreset.Snappy, speedScale: speed);
            moving |= focusBottomOpacitySpring.Step(dt, UISpringPreset.Snappy, speedScale: speed);
        }

        if (focusCenterSpringsInitialized && center is not null)
        {
            moving |= StepFocusModeChromeSprings(
                ref focusCenterInsetSpring,
                ref focusCenterRadiusSpring,
                ref focusCenterLiftSpring,
                targetInset,
                targetRadius,
                targetLift,
                dt,
                speed,
                motion && !flush);

            float nextInset = MathF.Max(0.0f, focusCenterInsetSpring.Value);
            float nextRadius = MathF.Max(0.0f, focusCenterRadiusSpring.Value);
            float nextLift = MathF.Max(0.0f, focusCenterLiftSpring.Value);
            if (MathF.Abs(center.Inset - nextInset) > 0.05f)
                center.Inset = nextInset;
            if (MathF.Abs(center.Radius - nextRadius) > 0.05f)
                center.Radius = nextRadius;
            if (MathF.Abs(center.Lift - nextLift) > 0.05f)
                center.Lift = nextLift;
        }

        float nextTop = Math.Clamp(focusTopOpacitySpring.Value, FOCUS_REST_OPACITY, 1.0f);
        float nextBottom = Math.Clamp(focusBottomOpacitySpring.Value, FOCUS_REST_OPACITY, 1.0f);
        if (MathF.Abs(top.Opacity - nextTop) > 0.002f)
            top.Opacity = nextTop;
        if (MathF.Abs(statusBar.Opacity - nextBottom) > 0.002f)
            statusBar.Opacity = nextBottom;

        if (!focusModeActive && !moving)
        {
            top.Opacity = 1.0f;
            statusBar.Opacity = 1.0f;
            if (focusCenterSpringsInitialized && center is not null)
            {
                center.Inset = targetInset;
                center.Radius = targetRadius;
                center.Lift = targetLift;
            }
            focusChromeSettled = true;
            return;
        }

        if (moving)
            Engine.WindowManager?.RequestSmooth();
    }
}
