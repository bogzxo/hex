using System.Numerics;

namespace Hex.Shell;

/// <summary>
/// How Acrylic is tinted for a look, by one rule from the look's own tones. The system's layer of the material is tinted
/// the window's tone (it was one grey for every dark theme and one off-white for every light one, so a coloured theme sat
/// on someone else's glass and a light one went grey), and every see-through surface over it is at least as opaque as
/// keeps its text 4.5:1 against it whatever is behind the window, a white page or a black one.
/// </summary>
internal static class HexAcrylicLook
{
    /// <summary>The least contrast of text on glass, the worst desktop behind it.</summary>
    public const float TEXT_CONTRAST = 4.5f;

    /// <summary>How opaque the window's own clear over the material is (HexFrame.BackdropClear).</summary>
    public const float CLEAR = 0.40f;

    /// <summary>
    /// How opaque the tint of the system's layer is: a light theme needs more of its tone, or a dark desktop behind
    /// greys it.
    /// </summary>
    public static float SystemTintOpacity(bool dark) => dark ? 0.30f : 0.50f;

    /// <summary>The system layer's tint for a look: its window tone, as opaque as <see cref="SystemTintOpacity"/>.</summary>
    public static Vector4 SystemTint(Vector4 window, bool dark) => window with { W = SystemTintOpacity(dark) };

    /// <summary>
    /// What a surface over Acrylic comes to on screen with this behind the window: the system's tinted layer over it
    /// (blur taken as the plain colour), the window's clear over that, and the surface's own colour over all of it.
    /// </summary>
    public static Vector3 Composite(Vector3 behind, Vector4 window, Vector4 surface, float surfaceOpacity, bool dark)
    {
        Vector3 tone = new(window.X, window.Y, window.Z);
        Vector3 system = Vector3.Lerp(behind, tone, SystemTintOpacity(dark));
        Vector3 cleared = Vector3.Lerp(system, tone, CLEAR);
        return Vector3.Lerp(cleared, new Vector3(surface.X, surface.Y, surface.Z), Math.Clamp(surfaceOpacity, 0.0f, 1.0f));
    }

    /// <summary>The contrast of text on a surface over Acrylic with the worst of a white and a black desktop behind.</summary>
    public static float WorstContrast(Vector4 window, Vector4 surface, float surfaceOpacity, Vector4 text, bool dark)
    {
        Vector3 ink = new(text.X, text.Y, text.Z);
        return MathF.Min(
            Contrast(ink, Composite(Vector3.One, window, surface, surfaceOpacity, dark)),
            Contrast(ink, Composite(Vector3.Zero, window, surface, surfaceOpacity, dark)));
    }

    /// <summary>
    /// The opacity a surface over Acrylic is laid at: its own, or more where that leaves its text under
    /// <see cref="TEXT_CONTRAST"/> on the worst desktop, the least that doesn't. Opaque when nothing short of it does.
    /// </summary>
    public static float SurfaceOpacity(float wanted, Vector4 window, Vector4 surface, Vector4 text, bool dark)
    {
        if (WorstContrast(window, surface, wanted, text, dark) >= TEXT_CONTRAST)
            return wanted;

        // Contrast rises with opacity towards the surface's own, a few halvings find the least that's enough
        float low = wanted, high = 1.0f;
        for (int step = 0; step < 12; step++)
        {
            float middle = (low + high) * 0.5f;
            if (WorstContrast(window, surface, middle, text, dark) >= TEXT_CONTRAST)
                high = middle;
            else
                low = middle;
        }

        return high;
    }

    /// <summary>WCAG's contrast ratio of two sRGB colours.</summary>
    public static float Contrast(Vector3 a, Vector3 b)
    {
        float la = Luminance(a), lb = Luminance(b);
        return (MathF.Max(la, lb) + 0.05f) / (MathF.Min(la, lb) + 0.05f);
    }

    private static float Luminance(Vector3 colour) => 0.2126f * Linear(colour.X) + 0.7152f * Linear(colour.Y) + 0.0722f * Linear(colour.Z);

    private static float Linear(float channel)
    {
        float c = Math.Clamp(channel, 0.0f, 1.0f);
        return c <= 0.04045f ? c / 12.92f : MathF.Pow((c + 0.055f) / 1.055f, 2.4f);
    }
}
