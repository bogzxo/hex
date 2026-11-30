using System.Numerics;

using Horizon.Platform;
using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Drawing;

using Hex.Shell;

namespace Hex.Dawn;

/// <summary>
/// Zero-allocation spring state for Apple-esque haptic drop arrival on <c>left</c>, <c>right</c>, and <c>bottom</c>
/// panels. Layout commits immediately on the toggle tick so center editors and minimaps never reflow or drift, while
/// the arriving panel drops visually into place with a tight detent spring and rapid opacity fade-in.
/// </summary>
internal struct PanelDropState
{
    public const float DROP_OFFSET_Y = 8.0f;
    public const float START_SCALE = 0.98f;
    public const float FADE_SECONDS = 0.065f;
    public const float SPRING_RESPONSE = 0.135f;
    public const float SPRING_DAMPING = 0.82f;

    public bool Active;
    public UISpring OffsetY;
    public UISpring Scale;
    public float Opacity;

    /// <summary>Whether no visual haptic-drop animation is currently running.</summary>
    public readonly bool IsSettled => !Active;

    /// <summary>Begins a visual haptic-drop arrival or snaps cleanly to neutral when motion is disabled.</summary>
    public void BeginOpen(bool allowMotion)
    {
        if (!allowMotion)
        {
            SnapNeutral();
            return;
        }

        Active = true;
        OffsetY.Snap(DROP_OFFSET_Y);
        OffsetY.SetTarget(0.0f);
        Scale.Snap(START_SCALE);
        Scale.SetTarget(1.0f);
        Opacity = 0.0f;
    }

    /// <summary>Immediately resets to neutral visual transform and full opacity.</summary>
    public void SnapNeutral()
    {
        Active = false;
        OffsetY.Snap(0.0f);
        Scale.Snap(1.0f);
        Opacity = 1.0f;
    }

    /// <summary>Advances the haptic-drop spring and opacity fade by <paramref name="dt"/> seconds. Returns true while active.</summary>
    public bool Step(float dt, float speedScale, bool motionEnabled)
    {
        if (!Active)
            return false;

        if (!motionEnabled || speedScale <= 0.0f)
        {
            SnapNeutral();
            return false;
        }

        float safeDt = MathF.Max(0.0f, dt);
        float fadeDuration = HexMotion.Duration(FADE_SECONDS, speedScale);
        Opacity = fadeDuration <= 0.0f
            ? 1.0f
            : Math.Clamp(Opacity + safeDt / fadeDuration, 0.0f, 1.0f);

        OffsetY.SetTarget(0.0f);
        Scale.SetTarget(1.0f);

        bool movingOffset = OffsetY.Step(safeDt, response: SPRING_RESPONSE, dampingRatio: SPRING_DAMPING, speedScale: speedScale);
        bool movingScale = Scale.Step(safeDt, response: SPRING_RESPONSE, dampingRatio: SPRING_DAMPING, speedScale: speedScale);
        bool fading = Opacity < 1.0f - 0.001f;

        if (!movingOffset && !movingScale && !fading)
        {
            SnapNeutral();
            return false;
        }

        return true;
    }

    /// <summary>Applies the current visual drop pose to <paramref name="panel"/> without affecting layout bounds.</summary>
    public readonly void ApplyTo(UIComponent panel)
    {
        if (!Active)
        {
            if (panel.VisualOffset != Vector2.Zero) panel.VisualOffset = Vector2.Zero;
            if (panel.VisualScale != Vector2.One) panel.VisualScale = Vector2.One;
            if (panel.Opacity != 1.0f) panel.Opacity = 1.0f;
            return;
        }

        panel.VisualOffset = new Vector2(0.0f, OffsetY.Value);
        float scale = Math.Clamp(Scale.Value, 0.90f, 1.03f);
        panel.VisualScale = new Vector2(scale, scale);
        panel.Opacity = Math.Clamp(Opacity, 0.0f, 1.0f);
    }
}

// The little bits of motion Dawn adds over what the engine does by itself (windows popping in, dialogs, drawers, pages
// of tabs). A view of the side bar picked settles in from just above via velocity-preserving springs, panels arrive via
// zero-reflow Apple haptic drops, and a file switched to fades its code up smoothly rather than slamming it in. All of
// it scales with AnimationSpeed and snaps immediately when AnimationSpeed <= 0 or UIDrawList.Motion is false.
internal sealed partial class DawnScene
{
    // Stagger beat between side bar rows and how far they drop from
    private const float SIDE_STAGGER = 0.012f, SIDE_DROP = 6.0f;

    // Starting opacity for code arriving on file switch
    private const float CODE_FROM = 0.94f;

    // How long the editor takes to open out as its window appears, and from how flat. The terminal's tab folding away
    // as it closes (TerminalPanel) the other way round: unfolding from the middle as it fades up, out of a cubic
    private const float OPEN_TIME = 0.16f, OPEN_FROM = 0.92f;

    // Coalesce simultaneous detent triggers within a single frame so one click plays one crisp detent.
    private const long PANEL_FEEDBACK_DEBOUNCE_MS = 25;
    private static long lastPanelFeedbackTick;

    // Whether this editor has opened out (once, as it first came on screen, a start or a wake, not back from Dusk), how
    // long it takes, 0 for not opening, and when it started, 0 until its first tick on screen
    private bool openedOut;
    private float openTime;
    private long openStarted;

    // Zero-allocation haptic-drop state for left, right, and bottom chrome panels
    private PanelDropState leftDrop, rightDrop, bottomDrop;
    private bool leftWasShown, rightWasShown, bottomWasShown;
    private bool panelDropsInitialized;

    // Velocity-preserving spring state for side-bar view switches and code file switches (zero alloc when idle)
    private struct SideArriveEntry
    {
        public UIComponent Part;
        public float Delay;
        public UISpring OffsetY;
    }

    private readonly List<SideArriveEntry> sideArriveEntries = [];
    private CodeEditor? codeArriveEditor;
    private UISpring codeArriveSpring = new(1.0f);

    /// <summary>On screen from the next frame, the window shown or about to be uncovered: the editor opens out.</summary>
    protected override void OnShown()
    {
        base.OnShown();
        if (openedOut)
            return;

        openedOut = true;
        openTime = options.SelfTest ? 0.0f : MotionFor(OPEN_TIME);
        if (openTime <= 0.0f)
            return;

        // Folded from the first frame shown, so nothing is seen whole and then folded
        Opening(0.0f);
    }

    /// <summary>
    /// Helper method to draw the editor so far open, 0 folded and see-through to 1 as it is. Everything of the editor's fades with
    /// it, the documents' canvases and editors under it would show through it otherwise; the backdrop stays, the dark it
    /// opens out of.
    /// </summary>
    private void Opening(float eased)
    {
        root.VisualScale = new Vector2(1.0f, OPEN_FROM + (1.0f - OPEN_FROM) * eased);
        if (stage.Enabled)
        {
            foreach (UIModule module in stage.Modules)
            {
                if (module != backdrop)
                    module.Root.Opacity = eased;
            }
        }
        foreach (UIModule module in compositor.Modules)
            module.Root.Opacity = eased;

        // The code of an editor is drawn by its own opacity, not by what it's in
        foreach (HexDocument open in documents)
            open.Editor.Opacity = eased;
    }

    /// <summary>
    /// The editor unfolding into its window, drawn only: the layout is where it'll be from the first frame and a key or a
    /// click goes where it would anyway, nothing waits on it. Off with the interface animation at 0, and in a self test,
    /// whose pictures are of the editor as it is. By the clock rather than by ticks, which catch up in a burst after the
    /// setting up the editor stood still for and had a tween over and done in one go. Every tick.
    /// </summary>
    private void UpdateOpening()
    {
        if (openTime <= 0.0f)
            return;

        long now = System.Diagnostics.Stopwatch.GetTimestamp();
        if (openStarted == 0)
            openStarted = now;

        float done = Math.Clamp((float)System.Diagnostics.Stopwatch.GetElapsedTime(openStarted, now).TotalSeconds / openTime, 0.0f, 1.0f);
        float eased = 1.0f - MathF.Pow(1.0f - done, 3.0f);
        Opening(eased);

        if (done >= 1.0f)
            openTime = 0.0f;
        else
            Engine.WindowManager.RequestSmooth(0.05);
    }

    /// <summary>How long a piece of Dawn's motion lasts, scaled by the interface animation setting, 0 when it's off.</summary>
    private float MotionFor(float seconds) => !UIDrawList.Motion ? 0.0f : HexMotion.Duration(seconds, settings.UiAnimation);

    /// <summary>The side bar's parts springing down into place one after the other, for a view just picked.</summary>
    private void ArriveSide()
    {
        if (!left.Shown)
            return;

        float speed = compositor.AnimationSpeed;
        if (speed <= 0.0f || !UIDrawList.Motion)
        {
            SnapSideArrive();
            return;
        }

        int shown = 0;
        IReadOnlyList<UIComponent> parts = left.Children;
        for (int i = 0; i < parts.Count; i++)
        {
            UIComponent part = parts[i];
            if (!part.Visible)
                continue;

            float delay = HexMotion.Duration(SIDE_STAGGER * shown, speed);
            int existingIndex = FindSideArriveEntry(part);
            if (existingIndex >= 0)
            {
                SideArriveEntry existing = sideArriveEntries[existingIndex];
                existing.Delay = 0.0f;
                existing.OffsetY.Value = SIDE_DROP;
                existing.OffsetY.SetTarget(0.0f);
                sideArriveEntries[existingIndex] = existing;
            }
            else
            {
                var spring = new UISpring(SIDE_DROP);
                spring.SetTarget(0.0f);
                sideArriveEntries.Add(new SideArriveEntry { Part = part, Delay = delay, OffsetY = spring });
            }

            part.VisualOffset = part.VisualOffset with { Y = SIDE_DROP };
            shown++;
        }

        if (shown > 0)
            Engine.WindowManager?.RequestSmooth();
    }

    /// <summary>The code of the file just switched to springing smoothly up in opacity.</summary>
    private void ArriveCode(HexDocument shown)
    {
        if (!(shown.IsText || shown.View == HexView.Code))
            return;

        float speed = compositor.AnimationSpeed;
        if (speed <= 0.0f || !UIDrawList.Motion)
        {
            SnapCodeArrive();
            shown.Editor.Opacity = 1.0f;
            return;
        }

        if (codeArriveEditor is not null && !ReferenceEquals(codeArriveEditor, shown.Editor))
            codeArriveEditor.Opacity = 1.0f;

        if (ReferenceEquals(codeArriveEditor, shown.Editor))
        {
            codeArriveSpring.Value = MathF.Min(codeArriveSpring.Value, CODE_FROM);
            codeArriveSpring.SetTarget(1.0f);
        }
        else
        {
            codeArriveEditor = shown.Editor;
            codeArriveSpring.Snap(CODE_FROM);
            codeArriveSpring.SetTarget(1.0f);
        }

        shown.Editor.Opacity = Math.Clamp(codeArriveSpring.Value, 0.0f, 1.0f);
        Engine.WindowManager?.RequestSmooth();
    }

    /// <summary>Plays the activity rail and panel transition cue, with tactile feedback under the All policy.</summary>
    internal static void PlayPanelFeedback()
    {
        long now = System.Environment.TickCount64;
        if (now - lastPanelFeedbackTick < PANEL_FEEDBACK_DEBOUNCE_MS)
            return;

        lastPanelFeedbackTick = now;
        PlatformHaptics.Perform(HapticPattern.Generic);
        HexAcoustics.Play(HexAcousticKind.Detent);
    }

    private bool PanelDropMotionAllowed(UIComponent panel) =>
        settings.UiAnimation > 0.0f && compositor.AnimationSpeed > 0.0f && UIDrawList.Motion && panel.SlideTime > 0.0f;

    /// <summary>Shows or hides the left sidebar with immediate layout commit and Apple haptic-drop visual arrival.</summary>
    internal void ShowLeftPanel(bool show, bool instantly = false)
    {
        bool before = left.Shown;
        left.Show(show, instantly: true);
        if (!panelDropsInitialized)
        {
            leftWasShown = left.Shown;
            leftDrop.SnapNeutral();
            leftDrop.ApplyTo(left);
            return;
        }

        OnPanelShownChanged(left, ref leftDrop, ref leftWasShown, before, instantly, isLeft: true);
    }

    /// <summary>Shows or hides the right inspector panel with immediate layout commit and Apple haptic-drop visual arrival.</summary>
    internal void ShowRightPanel(bool show, bool instantly = false)
    {
        bool before = right.Shown;
        right.Show(show, instantly: true);
        if (!panelDropsInitialized)
        {
            rightWasShown = right.Shown;
            rightDrop.SnapNeutral();
            rightDrop.ApplyTo(right);
            return;
        }

        OnPanelShownChanged(right, ref rightDrop, ref rightWasShown, before, instantly, isLeft: false);
    }

    /// <summary>Shows or hides the bottom panel with immediate layout commit and Apple haptic-drop visual arrival.</summary>
    internal void ShowBottomPanel(bool show, bool instantly = false)
    {
        bool before = bottom.Shown;
        bottom.Show(show, instantly: true);
        if (!panelDropsInitialized)
        {
            bottomWasShown = bottom.Shown;
            bottomDrop.SnapNeutral();
            bottomDrop.ApplyTo(bottom);
            return;
        }

        OnPanelShownChanged(bottom, ref bottomDrop, ref bottomWasShown, before, instantly, isLeft: false);
    }

    private void OnPanelShownChanged(UIComponent panel, ref PanelDropState drop, ref bool wasShown, bool before, bool instantly, bool isLeft)
    {
        bool now = panel.Shown;
        wasShown = now;
        if (now == before)
            return;

        if (now)
        {
            bool animate = !instantly && PanelDropMotionAllowed(panel);
            drop.BeginOpen(animate);
            drop.ApplyTo(panel);
            if (isLeft)
                ArriveSide();
            if (!instantly)
                PlayPanelFeedback();
            if (drop.Active)
                Engine.WindowManager?.RequestSmooth();
        }
        else
        {
            drop.SnapNeutral();
            drop.ApplyTo(panel);
            if (isLeft)
                SnapSideArrive();
            if (!instantly)
                PlayPanelFeedback();
        }
    }

    private void UpdatePanelDrops(float dt)
    {
        if (!panelDropsInitialized)
        {
            if (left is not null) { leftWasShown = left.Shown; leftDrop.SnapNeutral(); leftDrop.ApplyTo(left); }
            if (right is not null) { rightWasShown = right.Shown; rightDrop.SnapNeutral(); rightDrop.ApplyTo(right); }
            if (bottom is not null) { bottomWasShown = bottom.Shown; bottomDrop.SnapNeutral(); bottomDrop.ApplyTo(bottom); }
            panelDropsInitialized = true;
            return;
        }

        // Catch any direct Show(...) calls on left/right/bottom that bypassed ShowLeftPanel/ShowRightPanel/ShowBottomPanel.
        if (left.Shown != leftWasShown)
            OnPanelShownChanged(left, ref leftDrop, ref leftWasShown, leftWasShown, instantly: false, isLeft: true);
        if (right.Shown != rightWasShown)
            OnPanelShownChanged(right, ref rightDrop, ref rightWasShown, rightWasShown, instantly: false, isLeft: false);
        if (bottom.Shown != bottomWasShown)
            OnPanelShownChanged(bottom, ref bottomDrop, ref bottomWasShown, bottomWasShown, instantly: false, isLeft: false);

        if (!leftDrop.Active && !rightDrop.Active && !bottomDrop.Active)
            return;

        float speed = compositor.AnimationSpeed;
        bool motion = settings.UiAnimation > 0.0f && speed > 0.0f && UIDrawList.Motion;
        bool moving = false;

        if (leftDrop.Active)
        {
            moving |= leftDrop.Step(dt, speed, motion && left.SlideTime > 0.0f);
            leftDrop.ApplyTo(left);
        }
        if (rightDrop.Active)
        {
            moving |= rightDrop.Step(dt, speed, motion && right.SlideTime > 0.0f);
            rightDrop.ApplyTo(right);
        }
        if (bottomDrop.Active)
        {
            moving |= bottomDrop.Step(dt, speed, motion && bottom.SlideTime > 0.0f);
            bottomDrop.ApplyTo(bottom);
        }

        if (moving)
            Engine.WindowManager?.RequestSmooth();
    }

    /// <summary>Every tick: advances panel haptic drops, side-bar, and code-switch springs with zero allocations when settled.</summary>
    private void UpdateMotion(float dt)
    {
        UpdatePanelDrops(dt);

        if (sideArriveEntries.Count == 0 && codeArriveEditor is null)
            return;

        float speed = compositor.AnimationSpeed;
        if (speed <= 0.0f || !UIDrawList.Motion)
        {
            SnapSideArrive();
            SnapCodeArrive();
            return;
        }

        bool anyMoving = false;

        for (int i = sideArriveEntries.Count - 1; i >= 0; i--)
        {
            SideArriveEntry entry = sideArriveEntries[i];
            if (entry.Delay > 0.0f)
            {
                entry.Delay = MathF.Max(0.0f, entry.Delay - dt);
                sideArriveEntries[i] = entry;
                anyMoving = true;
                continue;
            }

            bool moving = entry.OffsetY.Step(dt, UISpringPreset.Snappy, speedScale: speed, positionEpsilon: 0.1f);
            if (moving)
            {
                entry.Part.VisualOffset = entry.Part.VisualOffset with { Y = entry.OffsetY.Value };
                sideArriveEntries[i] = entry;
                anyMoving = true;
            }
            else
            {
                entry.Part.VisualOffset = entry.Part.VisualOffset with { Y = 0.0f };
                sideArriveEntries.RemoveAt(i);
            }
        }

        if (codeArriveEditor is { } editor)
        {
            bool moving = codeArriveSpring.Step(dt, UISpringPreset.Smooth, speedScale: speed, positionEpsilon: 0.002f);
            if (moving)
            {
                editor.Opacity = Math.Clamp(codeArriveSpring.Value, 0.0f, 1.0f);
                anyMoving = true;
            }
            else
            {
                editor.Opacity = 1.0f;
                codeArriveEditor = null;
            }
        }

        if (anyMoving)
            Engine.WindowManager?.RequestSmooth();
    }

    private int FindSideArriveEntry(UIComponent part)
    {
        for (int i = 0; i < sideArriveEntries.Count; i++)
        {
            if (ReferenceEquals(sideArriveEntries[i].Part, part))
                return i;
        }
        return -1;
    }

    private void SnapSideArrive()
    {
        for (int i = 0; i < sideArriveEntries.Count; i++)
            sideArriveEntries[i].Part.VisualOffset = sideArriveEntries[i].Part.VisualOffset with { Y = 0.0f };
        sideArriveEntries.Clear();
    }

    private void SnapCodeArrive()
    {
        if (codeArriveEditor is not null)
        {
            codeArriveEditor.Opacity = 1.0f;
            codeArriveEditor = null;
        }
        codeArriveSpring.Snap(1.0f);
    }
}
