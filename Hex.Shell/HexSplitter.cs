using System.Numerics;

using Horizon.Platform;
using Horizon.Rendering;
using Horizon.UI;
using Horizon.UI.Components;

namespace Hex.Shell;

/// <summary>
/// The one handle on the line between two parts of a window, a side and the middle. What is dragged is a list inside the
/// side (so the list keeps its width), and that list's own edge is short of the side's by the side's padding and its
/// scroll bar. Held by its own edge the handle sat inside the side and not between the two. Moved out to the line, half
/// of it lay in the neighbour's column, which the pointer finds first when the neighbour is painted later, and a strip
/// laid over that half made two handles on one line that lit one after the other as the pointer crossed it.
/// <para>
/// So the line has this and nothing else: a strip centred on it, laid over the window above both parts, that takes the
/// press, drags the list's edge the way the list's own grip would (or invokes <see cref="OnDrag"/> for a custom split
/// divider), and lights a line on the boundary while the pointer is on it or has hold of it.
/// </para>
/// </summary>
internal sealed class HexSplitter : Panel
{
    // How wide the line is that lights on the boundary, and the 1pt hairline shown at rest in flush looks
    private const float LINE = 2.0f, REST_LINE = 1.0f;

    private readonly Panel line;
    private UIComponent? target, held;
    private UIResize edge;
    private bool customActive, customDragging;
    private ResizeDetent resizeDetent;
    private enum ResizeDetent { None, Minimum, Maximum }
    private bool lit;
    private Vector4? restColour;
    private float placedHold, placedHeight;

    // When it was last pressed, a second press soon after is a double click
    private long pressed;

    // How soon a second press has to come to be a double click, in milliseconds
    private const long DOUBLE_CLICK_MS = 400;

    public HexSplitter()
    {
        Anchor = Origin.TopLeft;
        Pivot = Origin.TopLeft;
        Visible = false;
        line = Add(new Line { Anchor = Origin.TopLeft, Pivot = Origin.TopLeft, Visible = false });
    }

    // The lit line, drawn and never pointed at. A panel with a colour takes the pointer, and this one lit took it off the
    // handle, which put the line out and gave the pointer back, lit and put out again every tick while it was on the line
    private sealed class Line : Panel
    {
        protected override bool HitTestVisible => false;
    }

    // There to be pressed whenever there's an edge under it, with nothing drawn of its own
    protected override bool HitTestVisible => target is not null || customActive;

    /// <summary>Whether it has hold of an edge right now.</summary>
    public bool Dragging => held is not null || customDragging;

    /// <summary>Whether its line is lit, the pointer on it or holding it.</summary>
    public bool Lit => lit;

    /// <summary>What it drags, null while there's nothing to.</summary>
    public UIComponent? Target => target;

    /// <summary>
    /// What a double click on the line does, the panel put back to the width it has by itself. Nothing when left null, the
    /// second press is then a drag like the first.
    /// </summary>
    public Action? OnReset { get; set; }

    /// <summary>Optional custom drag handler when placed without a resizable target component (e.g., split editor divider).</summary>
    public Action<Vector2>? OnDrag { get; set; }

    /// <summary>Optional callback invoked when a custom drag starts.</summary>
    public Action? OnDragStart { get; set; }

    /// <summary>Optional callback invoked when a custom drag finishes.</summary>
    public Action? OnDragEnd { get; set; }

    /// <summary>
    /// Laid over the boundary for a panel's edge, or put away for no panel.
    /// </summary>
    /// <param name="boundary">Where the line is, right from the window's left edge, and its top down from the window's top.</param>
    /// <param name="hold">How wide the strip is that takes the press, half of it to each side of the line.</param>
    /// <param name="rest">Optional 1pt hairline colour painted along the seam at rest (used by flush looks instead of four-sided pane outlines).</param>
    public void Place(UIComponent? panel, UIResize which, Vector2 boundary, float hold, float height, Vector4 accent, Vector4? rest = null)
    {
        // What's held is held until it's let go of, whatever the layout does under it
        if (held is null && !customDragging)
        {
            target = panel;
            edge = which;
            customActive = false;
        }

        PlaceGeometry(target is not null && hold > 0.0f && height > 0.0f, boundary, hold, height, accent, rest);
    }

    /// <summary>
    /// Laid over a custom boundary driven by <see cref="OnDrag"/>, or put away when <paramref name="active"/> is false.
    /// </summary>
    public void Place(bool active, Vector2 boundary, float hold, float height, Vector4 accent, Vector4? rest = null)
    {
        if (held is null && !customDragging)
        {
            target = null;
            customActive = active;
        }

        PlaceGeometry(customActive && hold > 0.0f && height > 0.0f, boundary, hold, height, accent, rest);
    }

    private void PlaceGeometry(bool wanted, Vector2 boundary, float hold, float height, Vector4 accent, Vector4? rest)
    {
        if (Visible != wanted)
            Visible = wanted;
        if (!wanted)
        {
            lit = false;
            restColour = null;
            line.Visible = false;
            return;
        }

        var position = new Vector2(boundary.X - hold * 0.5f, -boundary.Y);
        var size = new Vector2(hold, height);
        if (Position != position)
            Position = position;
        bool resized = Size != size;
        if (resized)
        {
            Size = size;
            placedHold = hold;
            placedHeight = height;
        }

        bool light = IsHovered || Dragging;
        Vector4? wantedRest = rest is { W: > 0.0f } ? rest : null;
        Vector4 litColour = accent with { W = 0.85f };
        if (light != lit || wantedRest != restColour || resized || (light && line.Color != litColour))
        {
            lit = light;
            restColour = wantedRest;
            if (light)
            {
                line.Visible = true;
                line.Size = new Vector2(LINE, placedHeight);
                line.Position = new Vector2((placedHold - LINE) * 0.5f, 0.0f);
                line.Color = litColour;
            }
            else if (wantedRest is { } seam)
            {
                line.Visible = true;
                line.Size = new Vector2(REST_LINE, placedHeight);
                line.Position = new Vector2(MathF.Floor((placedHold - REST_LINE) * 0.5f), 0.0f);
                line.Color = seam;
            }
            else
            {
                line.Visible = false;
            }
        }
    }

    protected override void OnPointerDown(Vector2 point)
    {
        if (target is null && !customActive)
            return;

        // A second press straight after the first puts the panel back, not another drag
        long now = Environment.TickCount64;
        if (OnReset is { } reset && pressed > 0 && now - pressed <= DOUBLE_CLICK_MS)
        {
            pressed = 0;
            reset();
            return;
        }

        pressed = now;
        if (target is { } panel)
        {
            held = panel;
            panel.BeginResize(edge, point);
            resizeDetent = DetentAt(panel);
        }
        else if (customActive)
        {
            customDragging = true;
            OnDragStart?.Invoke();
        }
    }

    // A press that moved the edge was a drag, the next press is a press of its own and not the second of a double click
    protected override void OnPointerDrag(Vector2 point)
    {
        if (held is { } panel)
        {
            if (panel.DragResize(point))
                pressed = 0;

            ResizeDetent detent = DetentAt(panel);
            if (detent != ResizeDetent.None && detent != resizeDetent)
                PlatformHaptics.Perform(HapticPattern.Alignment);
            resizeDetent = detent;
        }
        else if (customDragging)
        {
            pressed = 0;
            OnDrag?.Invoke(point);
        }
    }

    private ResizeDetent DetentAt(UIComponent panel)
    {
        bool horizontal = (edge & UIResize.Horizontal) != 0;
        float size = horizontal ? panel.Size.X : panel.Size.Y;
        float min = horizontal ? panel.MinSize.X : panel.MinSize.Y;
        float max = horizontal ? panel.MaxSize.X : panel.MaxSize.Y;
        if (size <= MathF.Max(8.0f, min))
            return ResizeDetent.Minimum;
        return max > 0.0f && size >= max ? ResizeDetent.Maximum : ResizeDetent.None;
    }

    protected override void OnPointerUp(Vector2 point)
    {
        if (held is not null)
        {
            held.EndResize();
            held = null;
        }

        if (customDragging)
        {
            customDragging = false;
            OnDragEnd?.Invoke();
        }
    }
}
