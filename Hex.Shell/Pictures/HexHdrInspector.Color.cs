using System.Globalization;
using System.Numerics;

namespace Hex.Shell;

internal sealed partial class HexHdrInspector
{
    /// <summary>Computes linear exposure gain 2^EV for the clamped stop value.</summary>
    public static float ExposureGain(float ev) => MathF.Pow(2.0f, Math.Clamp(ev, MIN_EV, MAX_EV));

    /// <summary>Rec.709 / sRGB linear scene luminance Y = 0.2126 R + 0.7152 G + 0.0722 B.</summary>
    public static float Luminance(float r, float g, float b) => 0.2126f * r + 0.7152f * g + 0.0722f * b;

    /// <summary>Converts linear Display-P3 RGB (D65) to linear sRGB/Rec.709 RGB (D65).</summary>
    public static (float R, float G, float B) DisplayP3ToLinearSrgb(float r, float g, float b) => (
        1.2249401f * r - 0.2249404f * g,
        -0.0420569f * r + 1.0420571f * g,
        -0.0196376f * r - 0.0786361f * g + 1.0982736f * b);

    /// <summary>Converts linear sRGB/Rec.709 RGB (D65) to linear Display-P3 RGB (D65).</summary>
    public static (float R, float G, float B) LinearSrgbToDisplayP3(float r, float g, float b) => (
        0.8224621f * r + 0.1775380f * g,
        0.0331941f * r + 0.9668058f * g,
        0.0170827f * r + 0.0723974f * g + 0.9105199f * b);

    /// <summary>
    /// Detects pixels outside the unit [0, 1] sRGB cube (negative primaries from wide gamut or specular values > 1.0).
    /// </summary>
    public static bool IsOutOfSrgbGamut(float r, float g, float b)
    {
        if (!float.IsFinite(r) || !float.IsFinite(g) || !float.IsFinite(b))
            return true;
        return MathF.Min(r, MathF.Min(g, b)) < -1e-4f || MathF.Max(r, MathF.Max(g, b)) > 1.0f + 1e-4f;
    }

    /// <summary>Classifies a linear sRGB-encoded pixel into sRGB, Display-P3, Rec.2020, or EDR (> 1.0).</summary>
    public static HdrGamutClass ClassifyPixelGamut(float r, float g, float b)
    {
        if (!float.IsFinite(r) || !float.IsFinite(g) || !float.IsFinite(b))
            return HdrGamutClass.Edr;

        float max = MathF.Max(r, MathF.Max(g, b));
        float min = MathF.Min(r, MathF.Min(g, b));
        if (max > 1.0f + 1e-4f)
            return HdrGamutClass.Edr;
        if (min >= -1e-4f)
            return HdrGamutClass.Srgb;

        var (pr, pg, pb) = LinearSrgbToDisplayP3(r, g, b);
        if (MathF.Min(pr, MathF.Min(pg, pb)) >= -1e-4f && MathF.Max(pr, MathF.Max(pg, pb)) <= 1.0f + 1e-4f)
            return HdrGamutClass.DisplayP3;

        return HdrGamutClass.Rec2020;
    }

    /// <summary>Short human-readable badge label for a gamut classification.</summary>
    public static string GamutLabel(HdrGamutClass gamut) => gamut switch
    {
        HdrGamutClass.Srgb => "sRGB",
        HdrGamutClass.DisplayP3 => "P3",
        HdrGamutClass.Rec2020 => "Rec.2020",
        HdrGamutClass.Edr => "EDR",
        _ => "sRGB"
    };

    /// <summary>Classifies post-exposure scene luminance into false-color exposure stop buckets.</summary>
    public static HdrFalseColorStop ClassifyFalseColorStop(float luminance)
    {
        if (!float.IsFinite(luminance) || luminance >= 4.0f)
            return HdrFalseColorStop.Peak;
        if (luminance < 0.05f)
            return HdrFalseColorStop.DeepShadow;
        if (luminance < 0.18f)
            return HdrFalseColorStop.Shadow;
        if (luminance < 0.75f)
            return HdrFalseColorStop.Midtone;
        if (luminance < 1.0f)
            return HdrFalseColorStop.SdrTop;
        if (luminance < 2.0f)
            return HdrFalseColorStop.EdrLow;
        return HdrFalseColorStop.EdrHigh;
    }

    /// <summary>Maps post-exposure scene luminance into crisp Apple/Atomos-style false-color sRGB triplets.</summary>
    public static Vector3 FalseColorRgb(float luminance)
    {
        if (!float.IsFinite(luminance) || luminance >= 4.0f)
            return new Vector3(1.0f, 1.0f, 1.0f); // Peak white > 4.0

        if (luminance < 0.05f)
        {
            float t = Math.Clamp(luminance / 0.05f, 0.0f, 1.0f);
            return Vector3.Lerp(new Vector3(0.16f, 0.09f, 0.48f), new Vector3(0.28f, 0.19f, 0.72f), t); // Indigo
        }

        if (luminance < 0.18f)
        {
            float t = (luminance - 0.05f) / 0.13f;
            return Vector3.Lerp(new Vector3(0.10f, 0.46f, 0.90f), new Vector3(0.12f, 0.80f, 0.92f), t); // Blue -> Cyan shadows
        }

        if (luminance < 0.75f)
        {
            float t = (luminance - 0.18f) / 0.57f;
            float grey = 0.28f + t * 0.48f; // Neutral monochrome mid-tones (18% grey -> mid-tones)
            return new Vector3(grey, grey, grey);
        }

        if (luminance < 1.0f)
        {
            float t = (luminance - 0.75f) / 0.25f;
            return Vector3.Lerp(new Vector3(0.10f, 0.72f, 0.40f), new Vector3(0.20f, 0.88f, 0.52f), t); // Emerald SDR top
        }

        if (luminance < 2.0f)
        {
            float t = luminance - 1.0f;
            return Vector3.Lerp(new Vector3(0.96f, 0.76f, 0.14f), new Vector3(0.99f, 0.52f, 0.10f), t); // Warm amber/gold EDR 1..2x
        }

        // 2.0..4.0 magenta/coral high EDR
        float hi = (luminance - 2.0f) / 2.0f;
        return Vector3.Lerp(new Vector3(0.96f, 0.26f, 0.54f), new Vector3(1.0f, 0.44f, 0.72f), hi);
    }

    /// <summary>IEC 61966-2-1 linear to sRGB transfer encoding clamped to [0, 1].</summary>
    public static float LinearToSrgb(float linear)
    {
        if (!float.IsFinite(linear) || linear <= 0.0f)
            return 0.0f;
        if (linear >= 1.0f)
            return 1.0f;
        return linear <= 0.0031308f
            ? linear * 12.92f
            : 1.055f * MathF.Pow(linear, 1.0f / 2.4f) - 0.055f;
    }

    /// <summary>IEC 61966-2-1 sRGB to linear decoding.</summary>
    public static float SrgbToLinear(float srgb)
    {
        srgb = Math.Clamp(srgb, 0.0f, 1.0f);
        return srgb <= 0.04045f
            ? srgb / 12.92f
            : MathF.Pow((srgb + 0.055f) / 1.055f, 2.4f);
    }

    /// <summary>
    /// Applies EV exposure gain and display-referred linear mapping: hard 1.0x SDR clip when <paramref name="sdrClamp"/>
    /// is true, or unclipped up to <paramref name="headroom"/> with smooth highlight rolloff above it when false.
    /// </summary>
    public static (float R, float G, float B) MapPixelLinear(float r, float g, float b, float ev, float headroom, bool sdrClamp)
    {
        float gain = ExposureGain(ev);
        float er = float.IsFinite(r) ? MathF.Max(0.0f, r * gain) : 0.0f;
        float eg = float.IsFinite(g) ? MathF.Max(0.0f, g * gain) : 0.0f;
        float eb = float.IsFinite(b) ? MathF.Max(0.0f, b * gain) : 0.0f;

        if (sdrClamp)
            return (MathF.Min(er, 1.0f), MathF.Min(eg, 1.0f), MathF.Min(eb, 1.0f));

        float limit = MathF.Max(1.0f, headroom);
        static float SoftAbove(float v, float max) => v <= max ? v : max + (v - max) / (1.0f + (v - max));
        return (SoftAbove(er, limit), SoftAbove(eg, limit), SoftAbove(eb, limit));
    }

    /// <summary>
    /// Maps an exposed linear channel into [0, 1] sRGB display preview space: left SDR side hard-clips at 1.0x,
    /// while right HDR side preserves highlight detail above 0.75 via a smooth shoulder calibrated to display headroom.
    /// </summary>
    public static float MapPreviewChannel(float exposedLinear, float headroom, bool sdrClamp)
    {
        if (!float.IsFinite(exposedLinear) || exposedLinear <= 0.0f)
            return 0.0f;

        if (sdrClamp)
            return LinearToSrgb(MathF.Min(exposedLinear, 1.0f));

        const float knee = 0.75f;
        if (exposedLinear <= knee)
            return LinearToSrgb(exposedLinear);

        float scale = MathF.Max(0.65f, MathF.Max(1.0f, headroom) - 0.35f);
        float rolled = knee + (1.0f - knee) * (1.0f - MathF.Exp(-(exposedLinear - knee) / scale));
        return LinearToSrgb(rolled);
    }

    /// <summary>Probes pixel telemetry (linear RGB, post-EV luminance, stops, nits, gamut) at integer pixel coordinates.</summary>
    public HdrPixelProbe ProbePixel(in HdrImageBuffer source, int x, int y)
    {
        if (source.Width <= 0 || source.Height <= 0 || (long)source.LinearRgba.Length < (long)source.Width * source.Height * 4)
            return default;

        int cx = Math.Clamp(x, 0, source.Width - 1);
        int cy = Math.Clamp(y, 0, source.Height - 1);
        int idx = (cy * source.Width + cx) * 4;

        static float Sanitize(float v) => float.IsFinite(v) ? v : 0.0f;
        float r = Sanitize(source.LinearRgba[idx]);
        float g = Sanitize(source.LinearRgba[idx + 1]);
        float b = Sanitize(source.LinearRgba[idx + 2]);

        float gain = ExposureGain(exposureEv);
        float er = Sanitize(r * gain);
        float eg = Sanitize(g * gain);
        float eb = Sanitize(b * gain);

        float rawLum = Luminance(er, eg, eb);
        float lum = float.IsFinite(rawLum) ? MathF.Max(0.0f, rawLum) : 0.0f;
        float stops = lum > 1e-6f ? MathF.Log2(lum) : -20.0f;
        float rawNits = lum * sdrWhiteNits;
        float nits = float.IsFinite(rawNits) ? rawNits : 0.0f;
        HdrGamutClass gamut = ClassifyPixelGamut(er, eg, eb);
        bool oog = IsOutOfSrgbGamut(er, eg, eb);

        return new HdrPixelProbe(cx, cy, r, g, b, er, eg, eb, lum, stops, nits, gamut, oog);
    }

    /// <summary>Formats a pixel probe into the compact Liquid Glass telemetry pill line.</summary>
    public static string FormatProbeTelemetry(in HdrPixelProbe probe)
    {
        string stopsText = probe.Stops <= -19.9f
            ? "-∞ EV"
            : string.Create(CultureInfo.InvariantCulture, $"{(probe.Stops >= 0.0f ? "+" : string.Empty)}{probe.Stops:0.00} EV");
        return string.Create(
            CultureInfo.InvariantCulture,
            $"({probe.X}, {probe.Y}) | Linear ({probe.ExposedR:0.00}, {probe.ExposedG:0.00}, {probe.ExposedB:0.00}) | {stopsText} | {probe.Nits:0} nits | {GamutLabel(probe.Gamut)}");
    }

    /// <summary>
    /// Generates an RGBA8 preview buffer applying EV exposure, optional SDR/HDR split-wipe, optional false-color
    /// luminance heatmap, and optional animated 45-degree out-of-gamut zebras.
    /// </summary>
    public byte[] RenderPreviewRgba8(in HdrImageBuffer source, byte[]? reuseBuffer = null) =>
        RenderPreviewRgba8Core(source, reuseBuffer, allowSplit: true, forceSdrClamp: false);

    internal byte[] RenderPreviewRgba8Core(in HdrImageBuffer source, byte[]? reuseBuffer, bool allowSplit, bool forceSdrClamp)
    {
        int width = source.Width;
        int height = source.Height;
        int byteCount = width * height * 4;
        byte[] dst = reuseBuffer is not null && reuseBuffer.Length == byteCount ? reuseBuffer : new byte[byteCount];
        if (byteCount == 0)
            return dst;

        float[] src = source.LinearRgba;
        float gain = ExposureGain(exposureEv);
        float headroom = MathF.Max(1.0f, displayHeadroom);
        bool useSplit = allowSplit && splitCompare;
        int splitX = useSplit ? (int)MathF.Round(width * splitRatio) : -1;
        int phaseInt = (int)MathF.Floor(zebraPhase);

        for (int y = 0; y < height; y++)
        {
            int rowStart = y * width;
            for (int x = 0; x < width; x++)
            {
                int idx = (rowStart + x) * 4;
                float r = src[idx];
                float g = src[idx + 1];
                float b = src[idx + 2];
                float a = Math.Clamp(src[idx + 3], 0.0f, 1.0f);

                float er = r * gain;
                float eg = g * gain;
                float eb = b * gain;

                bool onSdrSide = forceSdrClamp || (useSplit && x < splitX);
                float outR, outG, outB;

                if (falseColor && !onSdrSide)
                {
                    Vector3 fc = FalseColorRgb(Luminance(er, eg, eb));
                    outR = fc.X;
                    outG = fc.Y;
                    outB = fc.Z;
                }
                else
                {
                    outR = MapPreviewChannel(er, headroom, sdrClamp: onSdrSide);
                    outG = MapPreviewChannel(eg, headroom, sdrClamp: onSdrSide);
                    outB = MapPreviewChannel(eb, headroom, sdrClamp: onSdrSide);
                }

                if (outOfGamutZebras && IsOutOfSrgbGamut(er, eg, eb))
                {
                    int stripe = ((x + y + phaseInt) & 7);
                    if (stripe < 3)
                    {
                        // High-contrast diagonal zebra stripe (alternating dark charcoal and bright cyan-amber)
                        outR = 0.06f;
                        outG = 0.06f;
                        outB = 0.08f;
                    }
                    else if (stripe == 3)
                    {
                        outR = 1.0f;
                        outG = 0.78f;
                        outB = 0.18f;
                    }
                }

                dst[idx] = ToByte(outR);
                dst[idx + 1] = ToByte(outG);
                dst[idx + 2] = ToByte(outB);
                dst[idx + 3] = ToByte(a);
            }
        }

        return dst;
    }

    private static byte ToByte(float v) => (byte)Math.Clamp((int)MathF.Round(v * 255.0f), 0, 255);
}
