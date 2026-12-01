using System.Buffers.Binary;
using System.Globalization;
using System.Numerics;
using System.Text;

namespace Hex.Shell;

/// <summary>Color gamut / dynamic range classification for scene-referred linear RGB pixels and assets.</summary>
internal enum HdrGamutClass
{
    Srgb,
    DisplayP3,
    Rec2020,
    Edr
}

/// <summary>Atomos / Apple-inspired false-color exposure stop buckets for linear scene luminance.</summary>
internal enum HdrFalseColorStop
{
    DeepShadow,
    Shadow,
    Midtone,
    SdrTop,
    EdrLow,
    EdrHigh,
    Peak
}

/// <summary>Decoded linear floating-point RGBA image buffer and cached peak/gamut telemetry.</summary>
internal readonly record struct HdrImageBuffer(
    int Width,
    int Height,
    float[] LinearRgba,
    float PeakLuminance,
    float PeakFactor,
    float PeakStops,
    HdrGamutClass Gamut,
    bool IsHdrAsset,
    string FormatLabel);

/// <summary>Per-pixel telemetry probe returned when hovering an image in <see cref="HexPictureView"/>.</summary>
internal readonly record struct HdrPixelProbe(
    int X,
    int Y,
    float R,
    float G,
    float B,
    float ExposedR,
    float ExposedG,
    float ExposedB,
    float Luminance,
    float Stops,
    float Nits,
    HdrGamutClass Gamut,
    bool OutOfSrgbGamut);

/// <summary>
/// Pure managed HDR asset decoder (.hdr Radiance RGBE + .exr scanline half/float) and real-time preview pipeline
/// providing EV exposure stepping, false-color luminance heatmap, out-of-gamut 45-degree zebras, SDR vs. HDR
/// split-wipe comparison, and hover pixel nit/gamut probing.
/// </summary>
internal sealed class HexHdrInspector
{
    public const float MIN_EV = -6.0f;
    public const float MAX_EV = 6.0f;
    public const float EV_STEP = 0.25f;
    public const float DEFAULT_SDR_WHITE_NITS = 203.0f;

    private const int MAX_DIMENSION = 16384;
    private const long MAX_PIXELS = 64_000_000L;

    private float exposureEv;
    private bool falseColor;
    private bool outOfGamutZebras;
    private bool splitCompare;
    private float splitRatio = 0.5f;
    private float displayHeadroom = 1.0f;
    private float sdrWhiteNits = DEFAULT_SDR_WHITE_NITS;
    private float zebraPhase;
    private int lastZebraStep;

    /// <summary>Decoded linear float buffer currently inspected, or null if none.</summary>
    public HdrImageBuffer? Source { get; private set; }

    /// <summary>Monotonically increasing revision bumped whenever visual parameters or source change.</summary>
    public int Revision { get; private set; }

    /// <summary>Interactive exposure compensation in stops (-6.0 EV to +6.0 EV).</summary>
    public float ExposureEv
    {
        get => exposureEv;
        set
        {
            float clamped = float.IsFinite(value) ? Math.Clamp(value, MIN_EV, MAX_EV) : 0.0f;
            if (MathF.Abs(clamped - exposureEv) > 1e-4f)
            {
                exposureEv = clamped;
                Revision++;
            }
        }
    }

    /// <summary>Whether the Atomos/Apple-style false-color luminance heatmap is active.</summary>
    public bool FalseColor
    {
        get => falseColor;
        set
        {
            if (falseColor != value)
            {
                falseColor = value;
                Revision++;
            }
        }
    }

    /// <summary>Whether animated 45-degree diagonal out-of-sRGB-gamut zebras are overlaid.</summary>
    public bool OutOfGamutZebras
    {
        get => outOfGamutZebras;
        set
        {
            if (outOfGamutZebras != value)
            {
                outOfGamutZebras = value;
                Revision++;
            }
        }
    }

    /// <summary>Whether the vertical SDR 1.0x vs. HDR/EDR split-wipe comparison is active.</summary>
    public bool SplitCompare
    {
        get => splitCompare;
        set
        {
            if (splitCompare != value)
            {
                splitCompare = value;
                Revision++;
            }
        }
    }

    /// <summary>Normalized horizontal position of the SDR vs. HDR split divider (0.0 to 1.0).</summary>
    public float SplitRatio
    {
        get => splitRatio;
        set
        {
            float clamped = float.IsFinite(value) ? Math.Clamp(value, 0.0f, 1.0f) : 0.5f;
            if (MathF.Abs(clamped - splitRatio) > 1e-4f)
            {
                splitRatio = clamped;
                Revision++;
            }
        }
    }

    /// <summary>Active display headroom multiplier (1.0x for SDR, up to 4.0x for EDR/HDR).</summary>
    public float DisplayHeadroom
    {
        get => displayHeadroom;
        set
        {
            float clamped = float.IsFinite(value) ? Math.Clamp(value, 1.0f, 4.0f) : 1.0f;
            if (MathF.Abs(clamped - displayHeadroom) > 1e-4f)
            {
                displayHeadroom = clamped;
                Revision++;
            }
        }
    }

    /// <summary>Reference SDR diffuse white luminance in nits (default 203 nits per ITU-R BT.2408).</summary>
    public float SdrWhiteNits
    {
        get => sdrWhiteNits;
        set
        {
            float clamped = float.IsFinite(value) ? Math.Clamp(value, 40.0f, 1000.0f) : DEFAULT_SDR_WHITE_NITS;
            if (MathF.Abs(clamped - sdrWhiteNits) > 0.1f)
            {
                sdrWhiteNits = clamped;
                Revision++;
            }
        }
    }

    /// <summary>Current animation phase of the diagonal out-of-gamut zebra hatch.</summary>
    public float ZebraPhase
    {
        get => zebraPhase;
        set
        {
            zebraPhase = float.IsFinite(value) ? value : 0.0f;
            int step = (int)MathF.Floor(zebraPhase);
            if (step != lastZebraStep)
            {
                lastZebraStep = step;
                if (outOfGamutZebras)
                    Revision++;
            }
        }
    }

    /// <summary>Sets the active linear float buffer and bumps <see cref="Revision"/>.</summary>
    public void SetSource(HdrImageBuffer? buffer)
    {
        Source = buffer;
        Revision++;
    }

    /// <summary>Steps exposure by <paramref name="steps"/> increments of 0.25 EV.</summary>
    public void StepExposure(int steps)
    {
        float next = MathF.Round((exposureEv + steps * EV_STEP) / EV_STEP) * EV_STEP;
        ExposureEv = next;
    }

    /// <summary>Resets exposure compensation to 0.00 EV.</summary>
    public void ResetExposure() => ExposureEv = 0.0f;

    /// <summary>Advances the zebra hatch phase when active. Returns true when a preview redraw is needed.</summary>
    public bool AdvanceZebraAnimation(float dt)
    {
        if (!outOfGamutZebras || dt <= 0.0f)
            return false;

        int before = Revision;
        ZebraPhase = (zebraPhase + dt * 16.0f) % 64.0f;
        return Revision != before;
    }

    /// <summary>Whether the file extension denotes a native HDR floating-point image format.</summary>
    public static bool IsHdrExtension(string? path)
    {
        if (string.IsNullOrWhiteSpace(path))
            return false;
        string ext = Path.GetExtension(path);
        return ext.Equals(".hdr", StringComparison.OrdinalIgnoreCase)
            || ext.Equals(".exr", StringComparison.OrdinalIgnoreCase)
            || ext.Equals(".pic", StringComparison.OrdinalIgnoreCase);
    }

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
        if (source.Width <= 0 || source.Height <= 0 || source.LinearRgba.Length < source.Width * source.Height * 4)
            return default;

        int cx = Math.Clamp(x, 0, source.Width - 1);
        int cy = Math.Clamp(y, 0, source.Height - 1);
        int idx = (cy * source.Width + cx) * 4;

        float r = source.LinearRgba[idx];
        float g = source.LinearRgba[idx + 1];
        float b = source.LinearRgba[idx + 2];

        float gain = ExposureGain(exposureEv);
        float er = r * gain;
        float eg = g * gain;
        float eb = b * gain;

        float lum = Luminance(er, eg, eb);
        float safeLum = float.IsFinite(lum) ? MathF.Max(0.0f, lum) : 0.0f;
        float stops = safeLum > 1e-6f ? MathF.Log2(safeLum) : -20.0f;
        float nits = safeLum * sdrWhiteNits;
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
    public byte[] RenderPreviewRgba8(in HdrImageBuffer source, byte[]? reuseBuffer = null)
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
        int splitX = splitCompare ? (int)MathF.Round(width * splitRatio) : -1;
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

                bool onSdrSide = splitCompare && x < splitX;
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

    /// <summary>Builds a cached <see cref="HdrImageBuffer"/> from a linear RGBA float buffer, computing peak & gamut stats.</summary>
    public static HdrImageBuffer FromLinearRgba(int width, int height, float[] linearRgba, string formatLabel = "Float32 RGBA", bool isHdrAsset = true)
    {
        if (width <= 0 || height <= 0 || linearRgba.Length < width * height * 4)
            return new HdrImageBuffer(0, 0, [], 0.0f, 0.0f, 0.0f, HdrGamutClass.Srgb, isHdrAsset, formatLabel);

        float peakLum = 0.0f;
        float peakFactor = 0.0f;
        HdrGamutClass gamut = HdrGamutClass.Srgb;

        int pixelCount = width * height;
        for (int i = 0; i < pixelCount; i++)
        {
            int idx = i * 4;
            float r = linearRgba[idx];
            float g = linearRgba[idx + 1];
            float b = linearRgba[idx + 2];
            if (!float.IsFinite(r) || !float.IsFinite(g) || !float.IsFinite(b))
                continue;

            float lum = Luminance(r, g, b);
            if (lum > peakLum)
                peakLum = lum;
            float maxC = MathF.Max(r, MathF.Max(g, b));
            if (maxC > peakFactor)
                peakFactor = maxC;

            HdrGamutClass pg = ClassifyPixelGamut(r, g, b);
            if (pg > gamut)
                gamut = pg;
        }

        float peakStops = peakFactor > 1e-6f ? MathF.Log2(peakFactor) : 0.0f;
        return new HdrImageBuffer(width, height, linearRgba, peakLum, peakFactor, peakStops, gamut, isHdrAsset, formatLabel);
    }

    /// <summary>Converts an sRGB RGBA8 buffer into linear float so the HDR inspector can inspect any standard image.</summary>
    public static HdrImageBuffer FromSrgbRgba8(int width, int height, ReadOnlySpan<byte> rgba8, string formatLabel = "sRGB 8-bit")
    {
        if (width <= 0 || height <= 0 || rgba8.Length < width * height * 4)
            return new HdrImageBuffer(0, 0, [], 0.0f, 0.0f, 0.0f, HdrGamutClass.Srgb, false, formatLabel);

        var linear = new float[width * height * 4];
        for (int i = 0; i < width * height; i++)
        {
            int idx = i * 4;
            linear[idx] = SrgbToLinear(rgba8[idx] / 255.0f);
            linear[idx + 1] = SrgbToLinear(rgba8[idx + 1] / 255.0f);
            linear[idx + 2] = SrgbToLinear(rgba8[idx + 2] / 255.0f);
            linear[idx + 3] = rgba8[idx + 3] / 255.0f;
        }

        return FromLinearRgba(width, height, linear, formatLabel, isHdrAsset: false);
    }

    /// <summary>Loads and decodes a Radiance .hdr or OpenEXR .exr file from disk into a linear float buffer.</summary>
    public static bool TryLoadFile(string path, out HdrImageBuffer buffer, out string? error)
    {
        buffer = default;
        error = null;
        if (string.IsNullOrWhiteSpace(path) || !File.Exists(path))
        {
            error = "File not found.";
            return false;
        }

        try
        {
            byte[] bytes = File.ReadAllBytes(path);
            return TryDecode(bytes, Path.GetExtension(path), out buffer, out error);
        }
        catch (Exception ex)
        {
            error = ex.Message;
            return false;
        }
    }

    /// <summary>Auto-detects Radiance .hdr or OpenEXR .exr magic and decodes into a linear float RGBA buffer.</summary>
    public static bool TryDecode(ReadOnlySpan<byte> data, string? extensionHint, out HdrImageBuffer buffer, out string? error)
    {
        buffer = default;
        if (data.Length < 4)
        {
            error = "Data too short to be an HDR or EXR image.";
            return false;
        }

        // OpenEXR magic: 0x76 0x2F 0x31 0x01
        if (data[0] == 0x76 && data[1] == 0x2F && data[2] == 0x31 && data[3] == 0x01)
            return TryDecodeOpenExr(data, out buffer, out error);

        // Radiance HDR magic: #?RADIANCE or #?RGBE (or extension hint .hdr/.pic)
        if ((data[0] == (byte)'#' && data[1] == (byte)'?')
            || string.Equals(extensionHint, ".hdr", StringComparison.OrdinalIgnoreCase)
            || string.Equals(extensionHint, ".pic", StringComparison.OrdinalIgnoreCase))
        {
            return TryDecodeRadianceHdr(data, out buffer, out error);
        }

        if (string.Equals(extensionHint, ".exr", StringComparison.OrdinalIgnoreCase))
            return TryDecodeOpenExr(data, out buffer, out error);

        error = "Unrecognized HDR/EXR file signature.";
        return false;
    }

    /// <summary>
    /// Decodes a Radiance RGBE / XYZE .hdr image supporting both new-style adaptive scanline RLE and uncompressed/old-RLE formats.
    /// </summary>
    public static bool TryDecodeRadianceHdr(ReadOnlySpan<byte> data, out HdrImageBuffer buffer, out string? error)
    {
        buffer = default;
        error = null;

        int pos = 0;
        if (!TryReadAsciiLine(data, ref pos, out string firstLine))
        {
            error = "Missing Radiance HDR header.";
            return false;
        }

        if (!firstLine.StartsWith("#?RADIANCE", StringComparison.Ordinal) && !firstLine.StartsWith("#?RGBE", StringComparison.Ordinal))
        {
            error = "Invalid Radiance HDR signature.";
            return false;
        }

        bool isXyze = false;
        float headerExposure = 1.0f;

        // Read header lines until empty line
        while (TryReadAsciiLine(data, ref pos, out string line))
        {
            if (line.Length == 0)
                break;

            if (line.StartsWith('#'))
                continue;

            if (line.StartsWith("FORMAT=", StringComparison.OrdinalIgnoreCase))
            {
                string fmt = line[7..].Trim();
                if (fmt.Equals("32-bit_rle_xyze", StringComparison.OrdinalIgnoreCase))
                    isXyze = true;
                else if (!fmt.Equals("32-bit_rle_rgbe", StringComparison.OrdinalIgnoreCase))
                {
                    error = $"Unsupported Radiance HDR format '{fmt}'.";
                    return false;
                }
            }
            else if (line.StartsWith("EXPOSURE=", StringComparison.OrdinalIgnoreCase))
            {
                if (float.TryParse(line[9..].Trim(), NumberStyles.Float, CultureInfo.InvariantCulture, out float exp) && exp > 0.0f && float.IsFinite(exp))
                    headerExposure *= exp;
            }
        }

        // Resolution line: typically "-Y <height> +X <width>"
        if (!TryReadAsciiLine(data, ref pos, out string resLine))
        {
            error = "Missing Radiance HDR resolution line.";
            return false;
        }

        string[] parts = resLine.Split(' ', StringSplitOptions.RemoveEmptyEntries);
        if (parts.Length != 4
            || (parts[0] is not ("-Y" or "+Y"))
            || (parts[2] is not ("+X" or "-X"))
            || !int.TryParse(parts[1], NumberStyles.None, CultureInfo.InvariantCulture, out int height)
            || !int.TryParse(parts[3], NumberStyles.None, CultureInfo.InvariantCulture, out int width)
            || width <= 0 || height <= 0 || width > MAX_DIMENSION || height > MAX_DIMENSION || (long)width * height > MAX_PIXELS)
        {
            error = $"Invalid Radiance HDR resolution '{resLine}'.";
            return false;
        }

        bool flipY = parts[0] == "+Y";
        bool flipX = parts[2] == "-X";

        var rgba = new float[width * height * 4];
        var scanline = new byte[width * 4];
        float invExposure = headerExposure > 0.0f ? 1.0f / headerExposure : 1.0f;

        for (int row = 0; row < height; row++)
        {
            if (pos + 4 > data.Length)
            {
                error = "Unexpected end of Radiance HDR pixel data.";
                return false;
            }

            bool adaptiveRle = width >= 8 && width <= 0x7FFF
                && data[pos] == 2 && data[pos + 1] == 2
                && (data[pos + 2] & 0x80) == 0
                && ((data[pos + 2] << 8) | data[pos + 3]) == width;

            if (adaptiveRle)
            {
                pos += 4;
                for (int ch = 0; ch < 4; ch++)
                {
                    int x = 0;
                    while (x < width)
                    {
                        if (pos >= data.Length)
                        {
                            error = "Truncated Radiance RLE scanline.";
                            return false;
                        }

                        byte code = data[pos++];
                        if (code > 128)
                        {
                            int count = code - 128;
                            if (pos >= data.Length || x + count > width)
                            {
                                error = "Invalid Radiance RLE run length.";
                                return false;
                            }

                            byte val = data[pos++];
                            for (int k = 0; k < count; k++)
                                scanline[(x++) * 4 + ch] = val;
                        }
                        else
                        {
                            int count = code;
                            if (count == 0 || pos + count > data.Length || x + count > width)
                            {
                                error = "Invalid Radiance RLE literal run.";
                                return false;
                            }

                            for (int k = 0; k < count; k++)
                                scanline[(x++) * 4 + ch] = data[pos++];
                        }
                    }
                }
            }
            else
            {
                int x = 0;
                int rleShift = 0;
                while (x < width)
                {
                    if (pos + 4 > data.Length)
                    {
                        error = "Truncated Radiance raw scanline.";
                        return false;
                    }

                    byte r = data[pos++];
                    byte g = data[pos++];
                    byte b = data[pos++];
                    byte e = data[pos++];

                    if (r == 1 && g == 1 && b == 1 && x > 0)
                    {
                        int repeat = e << rleShift;
                        rleShift += 8;
                        if (x + repeat > width)
                        {
                            error = "Old-style Radiance RLE overflow.";
                            return false;
                        }

                        int prev = (x - 1) * 4;
                        byte pr = scanline[prev];
                        byte pg = scanline[prev + 1];
                        byte pb = scanline[prev + 2];
                        byte pe = scanline[prev + 3];
                        for (int k = 0; k < repeat; k++)
                        {
                            int dst = (x++) * 4;
                            scanline[dst] = pr;
                            scanline[dst + 1] = pg;
                            scanline[dst + 2] = pb;
                            scanline[dst + 3] = pe;
                        }
                    }
                    else
                    {
                        rleShift = 0;
                        int dst = (x++) * 4;
                        scanline[dst] = r;
                        scanline[dst + 1] = g;
                        scanline[dst + 2] = b;
                        scanline[dst + 3] = e;
                    }
                }
            }

            int dstY = flipY ? (height - 1 - row) : row;
            for (int x = 0; x < width; x++)
            {
                int src = x * 4;
                byte rb = scanline[src];
                byte gb = scanline[src + 1];
                byte bb = scanline[src + 2];
                byte eb = scanline[src + 3];

                float rf, gf, bf;
                if (eb == 0)
                {
                    rf = gf = bf = 0.0f;
                }
                else
                {
                    float scale = MathF.ScaleB(1.0f, eb - 136) * invExposure;
                    rf = rb * scale;
                    gf = gb * scale;
                    bf = bb * scale;

                    if (isXyze)
                    {
                        float xC = rf, yC = gf, zC = bf;
                        rf = 3.2404542f * xC - 1.5371385f * yC - 0.4985314f * zC;
                        gf = -0.9692660f * xC + 1.8760108f * yC + 0.0415560f * zC;
                        bf = 0.0556434f * xC - 0.2040259f * yC + 1.0572252f * zC;
                    }
                }

                int dstX = flipX ? (width - 1 - x) : x;
                int outIdx = (dstY * width + dstX) * 4;
                rgba[outIdx] = rf;
                rgba[outIdx + 1] = gf;
                rgba[outIdx + 2] = bf;
                rgba[outIdx + 3] = 1.0f;
            }
        }

        buffer = FromLinearRgba(width, height, rgba, isXyze ? "Radiance HDR (XYZE)" : "Radiance HDR (RGBE)", isHdrAsset: true);
        return true;
    }

    /// <summary>Encodes a linear RGBA float image into Radiance .hdr RGBE format (raw or adaptive RLE).</summary>
    internal static byte[] EncodeRadianceHdrRgbe(int width, int height, ReadOnlySpan<float> linearRgba, bool useRle = true)
    {
        using var ms = new MemoryStream(width * height * 4 + 128);
        byte[] header = Encoding.ASCII.GetBytes($"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y {height} +X {width}\n");
        ms.Write(header);

        bool rle = useRle && width >= 8 && width <= 0x7FFF;
        var scanline = new byte[width * 4];

        for (int y = 0; y < height; y++)
        {
            for (int x = 0; x < width; x++)
            {
                int idx = (y * width + x) * 4;
                float r = MathF.Max(0.0f, linearRgba[idx]);
                float g = MathF.Max(0.0f, linearRgba[idx + 1]);
                float b = MathF.Max(0.0f, linearRgba[idx + 2]);

                float max = MathF.Max(r, MathF.Max(g, b));
                int dst = x * 4;
                if (max < 1e-32f || !float.IsFinite(max))
                {
                    scanline[dst] = scanline[dst + 1] = scanline[dst + 2] = scanline[dst + 3] = 0;
                }
                else
                {
                    int exp = (int)MathF.Floor(MathF.Log2(max)) + 1;
                    float scale = MathF.ScaleB(256.0f, -exp);
                    scanline[dst] = (byte)Math.Clamp((int)MathF.Floor(r * scale), 0, 255);
                    scanline[dst + 1] = (byte)Math.Clamp((int)MathF.Floor(g * scale), 0, 255);
                    scanline[dst + 2] = (byte)Math.Clamp((int)MathF.Floor(b * scale), 0, 255);
                    scanline[dst + 3] = (byte)Math.Clamp(exp + 128, 1, 255);
                }
            }

            if (!rle)
            {
                ms.Write(scanline);
                continue;
            }

            ms.WriteByte(2);
            ms.WriteByte(2);
            ms.WriteByte((byte)(width >> 8));
            ms.WriteByte((byte)(width & 0xFF));

            for (int ch = 0; ch < 4; ch++)
            {
                int x = 0;
                while (x < width)
                {
                    byte first = scanline[x * 4 + ch];
                    int run = 1;
                    while (x + run < width && run < 127 && scanline[(x + run) * 4 + ch] == first)
                        run++;

                    if (run >= 4)
                    {
                        ms.WriteByte((byte)(128 + run));
                        ms.WriteByte(first);
                        x += run;
                    }
                    else
                    {
                        int litStart = x;
                        int lit = 0;
                        while (x + lit < width && lit < 128)
                        {
                            byte cur = scanline[(x + lit) * 4 + ch];
                            int ahead = 1;
                            while (x + lit + ahead < width && ahead < 4 && scanline[(x + lit + ahead) * 4 + ch] == cur)
                                ahead++;
                            if (ahead >= 4 && lit > 0)
                                break;
                            lit++;
                        }

                        ms.WriteByte((byte)lit);
                        for (int k = 0; k < lit; k++)
                            ms.WriteByte(scanline[(litStart + k) * 4 + ch]);
                        x += lit;
                    }
                }
            }
        }

        return ms.ToArray();
    }

    private readonly record struct ExrChannel(string Name, int PixelType, int BytesPerSample);

    /// <summary>
    /// Decodes a scanline OpenEXR (.exr) image with uncompressed (NONE) or RLE compression and HALF (16F) or FLOAT (32F) channels.
    /// </summary>
    public static bool TryDecodeOpenExr(ReadOnlySpan<byte> data, out HdrImageBuffer buffer, out string? error)
    {
        buffer = default;
        error = null;

        if (data.Length < 16 || data[0] != 0x76 || data[1] != 0x2F || data[2] != 0x31 || data[3] != 0x01)
        {
            error = "Invalid OpenEXR signature.";
            return false;
        }

        int versionField = BinaryPrimitives.ReadInt32LittleEndian(data.Slice(4, 4));
        int version = versionField & 0xFF;
        if (version != 2)
        {
            error = $"Unsupported OpenEXR version {version}.";
            return false;
        }

        if ((versionField & 0x200) != 0 || (versionField & 0x800) != 0 || (versionField & 0x1000) != 0)
        {
            error = "Tiled, deep, and multi-part OpenEXR files are not supported by the built-in scanline decoder.";
            return false;
        }

        int pos = 8;
        var channels = new List<ExrChannel>();
        byte compression = 0;
        int xMin = 0, yMin = 0, xMax = -1, yMax = -1;
        bool hasDataWindow = false;

        while (pos < data.Length)
        {
            if (!TryReadNullTerminatedAscii(data, ref pos, out string attrName))
            {
                error = "Truncated OpenEXR attribute name.";
                return false;
            }

            if (attrName.Length == 0)
                break;

            if (!TryReadNullTerminatedAscii(data, ref pos, out _))
            {
                error = "Truncated OpenEXR attribute type.";
                return false;
            }

            if (pos + 4 > data.Length)
            {
                error = "Truncated OpenEXR attribute size.";
                return false;
            }

            int attrSize = BinaryPrimitives.ReadInt32LittleEndian(data.Slice(pos, 4));
            pos += 4;
            if (attrSize < 0 || pos + attrSize > data.Length)
            {
                error = "Invalid OpenEXR attribute payload size.";
                return false;
            }

            ReadOnlySpan<byte> payload = data.Slice(pos, attrSize);
            pos += attrSize;

            if (attrName == "channels")
            {
                int cp = 0;
                while (cp < payload.Length)
                {
                    if (!TryReadNullTerminatedAscii(payload, ref cp, out string chName))
                        break;
                    if (chName.Length == 0)
                        break;
                    if (cp + 16 > payload.Length)
                    {
                        error = "Truncated OpenEXR channel descriptor.";
                        return false;
                    }

                    int pixelType = BinaryPrimitives.ReadInt32LittleEndian(payload.Slice(cp, 4));
                    int bytesPerSample = pixelType == 1 ? 2 : 4;
                    channels.Add(new ExrChannel(chName, pixelType, bytesPerSample));
                    cp += 16;
                }
            }
            else if (attrName == "compression" && payload.Length >= 1)
            {
                compression = payload[0];
            }
            else if (attrName == "dataWindow" && payload.Length >= 16)
            {
                xMin = BinaryPrimitives.ReadInt32LittleEndian(payload.Slice(0, 4));
                yMin = BinaryPrimitives.ReadInt32LittleEndian(payload.Slice(4, 4));
                xMax = BinaryPrimitives.ReadInt32LittleEndian(payload.Slice(8, 4));
                yMax = BinaryPrimitives.ReadInt32LittleEndian(payload.Slice(12, 4));
                hasDataWindow = true;
            }
        }

        if (!hasDataWindow || channels.Count == 0)
        {
            error = "Missing OpenEXR dataWindow or channels attribute.";
            return false;
        }

        if (compression is not (0 or 1))
        {
            error = $"Unsupported OpenEXR compression mode {compression} (supported: NONE, RLE).";
            return false;
        }

        int width = xMax - xMin + 1;
        int height = yMax - yMin + 1;
        if (width <= 0 || height <= 0 || width > MAX_DIMENSION || height > MAX_DIMENSION || (long)width * height > MAX_PIXELS)
        {
            error = $"Invalid OpenEXR dimensions {width}x{height}.";
            return false;
        }

        int lineOffsetTableBytes = height * 8;
        if (pos + lineOffsetTableBytes > data.Length)
        {
            error = "Truncated OpenEXR scanline offset table.";
            return false;
        }

        var offsets = new ulong[height];
        for (int i = 0; i < height; i++)
        {
            offsets[i] = BinaryPrimitives.ReadUInt64LittleEndian(data.Slice(pos, 8));
            pos += 8;
        }

        int bytesPerScanline = 0;
        bool hasHalf = false, hasFloat = false;
        foreach (ExrChannel ch in channels)
        {
            bytesPerScanline += width * ch.BytesPerSample;
            if (ch.PixelType == 1) hasHalf = true;
            else if (ch.PixelType == 2) hasFloat = true;
        }

        var rgba = new float[width * height * 4];
        // Default alpha to 1.0f for images without an A channel
        for (int i = 3; i < rgba.Length; i += 4)
            rgba[i] = 1.0f;

        byte[]? rleScratch = compression == 1 ? new byte[bytesPerScanline] : null;
        byte[]? unpacked = compression == 1 ? new byte[bytesPerScanline] : null;

        for (int row = 0; row < height; row++)
        {
            ulong off = offsets[row];
            if (off > (ulong)(data.Length - 8))
            {
                error = "OpenEXR scanline offset out of bounds.";
                return false;
            }

            int sp = (int)off;
            int y = BinaryPrimitives.ReadInt32LittleEndian(data.Slice(sp, 4));
            int packedSize = BinaryPrimitives.ReadInt32LittleEndian(data.Slice(sp + 4, 4));
            sp += 8;
            if (packedSize < 0 || sp + packedSize > data.Length)
            {
                error = "Truncated OpenEXR scanline payload.";
                return false;
            }

            int dstY = y - yMin;
            if ((uint)dstY >= (uint)height)
                continue;

            ReadOnlySpan<byte> scanBytes;
            if (compression == 0)
            {
                if (packedSize < bytesPerScanline)
                {
                    error = "Truncated uncompressed OpenEXR scanline.";
                    return false;
                }
                scanBytes = data.Slice(sp, bytesPerScanline);
            }
            else
            {
                if (!TryDecodeExrRle(data.Slice(sp, packedSize), rleScratch!, unpacked!))
                {
                    error = "Corrupt RLE-compressed OpenEXR scanline.";
                    return false;
                }
                scanBytes = unpacked;
            }

            int channelOffset = 0;
            int rowBase = dstY * width * 4;
            foreach (ExrChannel ch in channels)
            {
                int chBytes = width * ch.BytesPerSample;
                int targetSlot = ch.Name switch
                {
                    "R" => 0,
                    "G" => 1,
                    "B" => 2,
                    "A" => 3,
                    "Y" => 4, // Luminance replicated to RGB
                    _ => -1
                };

                if (targetSlot >= 0)
                {
                    ReadOnlySpan<byte> chSpan = scanBytes.Slice(channelOffset, chBytes);
                    for (int x = 0; x < width; x++)
                    {
                        float sample = ch.PixelType switch
                        {
                            1 => (float)BitConverter.UInt16BitsToHalf(BinaryPrimitives.ReadUInt16LittleEndian(chSpan.Slice(x * 2, 2))),
                            2 => BinaryPrimitives.ReadSingleLittleEndian(chSpan.Slice(x * 4, 4)),
                            _ => BinaryPrimitives.ReadUInt32LittleEndian(chSpan.Slice(x * 4, 4)) / (float)uint.MaxValue
                        };

                        int outIdx = rowBase + x * 4;
                        if (targetSlot == 4)
                        {
                            rgba[outIdx] = sample;
                            rgba[outIdx + 1] = sample;
                            rgba[outIdx + 2] = sample;
                        }
                        else
                        {
                            rgba[outIdx + targetSlot] = sample;
                        }
                    }
                }

                channelOffset += chBytes;
            }
        }

        string label = (hasHalf, hasFloat) switch
        {
            (true, false) => "OpenEXR (Half16)",
            (false, true) => "OpenEXR (Float32)",
            _ => "OpenEXR (Mixed)"
        };
        buffer = FromLinearRgba(width, height, rgba, label, isHdrAsset: true);
        return true;
    }

    private static bool TryDecodeExrRle(ReadOnlySpan<byte> packed, byte[] scratch, byte[] output)
    {
        int src = 0;
        int dst = 0;
        while (src < packed.Length && dst < scratch.Length)
        {
            sbyte count = unchecked((sbyte)packed[src++]);
            if (count < 0)
            {
                int lit = -count;
                if (src + lit > packed.Length || dst + lit > scratch.Length)
                    return false;
                packed.Slice(src, lit).CopyTo(scratch.AsSpan(dst, lit));
                src += lit;
                dst += lit;
            }
            else
            {
                int run = count + 1;
                if (src >= packed.Length || dst + run > scratch.Length)
                    return false;
                byte val = packed[src++];
                scratch.AsSpan(dst, run).Fill(val);
                dst += run;
            }
        }

        if (dst != scratch.Length)
            return false;

        // OpenEXR predictor inverse
        for (int i = 1; i < dst; i++)
            scratch[i] = unchecked((byte)(scratch[i - 1] + scratch[i] - 128));

        // OpenEXR byte-reorder inverse
        int half = (dst + 1) / 2;
        int t1 = 0;
        int t2 = half;
        int outPos = 0;
        while (outPos < dst)
        {
            output[outPos++] = scratch[t1++];
            if (outPos < dst)
                output[outPos++] = scratch[t2++];
        }

        return true;
    }

    private static bool TryReadAsciiLine(ReadOnlySpan<byte> data, ref int pos, out string line)
    {
        if (pos >= data.Length)
        {
            line = string.Empty;
            return false;
        }

        int start = pos;
        while (pos < data.Length && data[pos] != (byte)'\n')
            pos++;

        int end = pos;
        if (end > start && data[end - 1] == (byte)'\r')
            end--;

        if (pos < data.Length && data[pos] == (byte)'\n')
            pos++;

        line = Encoding.ASCII.GetString(data[start..end]);
        return true;
    }

    private static bool TryReadNullTerminatedAscii(ReadOnlySpan<byte> data, ref int pos, out string text)
    {
        int start = pos;
        while (pos < data.Length && data[pos] != 0)
            pos++;

        if (pos >= data.Length)
        {
            text = string.Empty;
            return false;
        }

        text = Encoding.ASCII.GetString(data[start..pos]);
        pos++; // skip null terminator
        return true;
    }
}
