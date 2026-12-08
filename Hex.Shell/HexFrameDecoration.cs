using System.Numerics;

using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Drawing;
using Horizon.UI.Skinning;

namespace Hex.Shell;

/// <summary>The backing for a decorated window frame, painted below the title and client content.</summary>
internal sealed class HexFrameDecoration : UIComponent
{
    internal const float Rail = 30.0f, Reveal = 8.0f;
    private const float Slope = 0.59f;
    private const int Bands = 16;
    private static readonly Vector4[] ReflectionBands =
        [new(0.13f, 86f, 0.09f, 0.0f), new(0.13f, 22f, 0.064f, 67f), new(0.52f, 58f, 0.072f, 0.0f)];

    internal HexBackdropLook Look { get; set; }
    internal float Inactive { get; set; }
    internal bool NativeGlass { get; set; }
    internal bool InAppGlass { get; set; }
    internal bool Maximized { get; set; }

    protected override bool HitTestVisible => false;
    protected override long PaintVersion => HashCode.Combine(Look, Inactive, NativeGlass, InAppGlass, Maximized) & 0x7FFFFFFF;

    protected override void Paint(UIDrawList list)
    {
        UIRect frame = Bounds;
        if (frame.IsEmpty)
            return;

        bool glass = NativeGlass || InAppGlass;
        float radius = Maximized ? 0.0f : 7.0f;
        if (InAppGlass)
        {
            Vector4 tint = Vector4.Lerp(Look.ActiveTint, Look.InactiveTint, Inactive);
            var blur = new UIGlass(Blur: 14.0f, Clarity: 0.78f, Bend: 0.0f) { Clean = true };
            list.Glass(frame, radius, blur, tint);
            list.RoundRect(frame, radius, blur.Over(tint));
        }
        else if (!glass)
        {
            var state = Inactive >= 0.5f ? UISurfaceState.Inactive : UISurfaceState.Normal;
            list.Surface("frame_basic", state, frame, radius: radius);
        }

        if (glass)
        {
            float rail = MathF.Min(Rail, frame.Height);
            var top = new UIRect(new Vector2(frame.Min.X, frame.Max.Y - rail), frame.Max);
            Reflections(list, frame, top, opacity: 1.0f - Inactive * 0.6f);
            if (!Maximized)
            {
                var bottom = new UIRect(frame.Min, new Vector2(frame.Max.X, MathF.Min(frame.Min.Y + Reveal, top.Min.Y)));
                float opacity = 1.0f - Inactive * 0.6f;
                Reflections(list, frame, bottom, opacity);
                ReflectionsAtSide(list, frame, new UIRect(new(frame.Min.X, bottom.Max.Y),
                    new(MathF.Min(frame.Min.X + Reveal, frame.Center.X), top.Min.Y)), opacity);
                ReflectionsAtSide(list, frame, new UIRect(new(MathF.Max(frame.Max.X - Reveal, frame.Center.X), bottom.Max.Y),
                    new(frame.Max.X, top.Min.Y)), opacity);
            }
        }

        if (!Maximized)
        {
            list.RoundOutline(frame, radius, 1.0f, new Vector4(0.15f, 0.27f, 0.39f, 0.76f));
            list.RoundOutline(frame.Shrink(new UIEdges(1.0f)), radius - 1.0f, 1.0f, new Vector4(1, 1, 1, 0.70f));
        }
    }

    private static void Reflections(UIDrawList list, UIRect frame, UIRect strip, float opacity)
    {
        if (strip.IsEmpty)
            return;

        float shift = (strip.Center.Y - frame.Max.Y) * Slope;
        foreach (Vector4 band in ReflectionBands)
        {
            float center = frame.Min.X + frame.Width * band.X + shift + band.W;
            float start = center - band.Y / 2.0f, step = band.Y / Bands;
            for (int part = 0; part < Bands; part++)
            {
                float left = start + step * part;
                list.SlantedRect(new UIRect(new Vector2(left, strip.Min.Y), new Vector2(left + step, strip.Max.Y)),
                    Slope, ReflectionInk(part, band.Z * opacity));
            }
        }
    }

    private static void ReflectionsAtSide(UIDrawList list, UIRect frame, UIRect edge, float opacity)
    {
        if (edge.IsEmpty)
            return;

        // Across a narrow reveal, sample at its centre and keep the same bands as on the rail.
        foreach (Vector4 band in ReflectionBands)
        {
            float center = frame.Min.X + frame.Width * band.X + band.W;
            float step = band.Y / (Bands * Slope);
            float upper = frame.Max.Y + (edge.Center.X - center + band.Y / 2.0f) / Slope;
            for (int part = 0; part < Bands; part++)
            {
                float top = upper - part * step;
                UIRect bandArea = new UIRect(new Vector2(edge.Min.X, top - step), new Vector2(edge.Max.X, top)).Intersect(edge);
                if (!bandArea.IsEmpty)
                    list.Rect(bandArea, ReflectionInk(part, band.Z * opacity));
            }
        }
    }

    private static Vector4 ReflectionInk(int part, float opacity)
    {
        float strength = 1.0f - MathF.Abs((part + 0.5f) / Bands * 2.0f - 1.0f);
        return new(1, 1, 1, strength * strength * (3.0f - 2.0f * strength) * opacity);
    }
}
