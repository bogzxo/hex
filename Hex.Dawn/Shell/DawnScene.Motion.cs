using System.Numerics;

using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Drawing;

using Hex.Shell;

namespace Hex.Dawn;

// The little bits of motion Dawn adds over what the engine does by itself (windows popping in, dialogs, drawers, pages
// of tabs). A view of the side bar picked settles in from just above via velocity-preserving springs, and a file
// switched to fades its code up smoothly rather than slamming it in. All of it scales with AnimationSpeed and snaps
// immediately when AnimationSpeed <= 0 or UIDrawList.Motion is false.
internal sealed partial class DawnScene
{
    // Stagger beat between side bar rows and how far they drop from
    private const float SIDE_STAGGER = 0.012f, SIDE_DROP = 6.0f;

    // Starting opacity for code arriving on file switch
    private const float CODE_FROM = 0.94f;

    // How long the editor takes to open out as its window appears, and from how flat. The terminal's tab folding away
    // as it closes (TerminalPanel) the other way round: unfolding from the middle as it fades up, out of a cubic
    private const float OPEN_TIME = 0.16f, OPEN_FROM = 0.92f;

    // Whether this editor has opened out (once, as it first came on screen, a start or a wake, not back from Dusk), how
    // long it takes, 0 for not opening, and when it started, 0 until its first tick on screen
    private bool openedOut;
    private float openTime;
    private long openStarted;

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

    /// <summary>Every tick: advances side-bar and code-switch springs with zero allocations when settled.</summary>
    private void UpdateMotion(float dt)
    {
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
