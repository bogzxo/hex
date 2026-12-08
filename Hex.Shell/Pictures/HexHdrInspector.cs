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
    string FormatLabel,
    bool HasOutOfGamutPixels = false);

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
internal sealed partial class HexHdrInspector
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
    private bool hasOutOfGamutAtExposure;
    private float outOfGamutCheckedEv = float.NaN;

    /// <summary>Decoded linear float buffer currently inspected, or null if none.</summary>
    public HdrImageBuffer? Source { get; private set; }

    /// <summary>Monotonically increasing revision bumped whenever visual parameters or source change.</summary>
    public int Revision { get; private set; }

    /// <summary>Revision bumped on source or tone/overlay changes other than split-wipe divider position.</summary>
    public int VisualRevision { get; private set; }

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
                outOfGamutCheckedEv = float.NaN;
                Revision++;
                VisualRevision++;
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
                VisualRevision++;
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
                VisualRevision++;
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
                VisualRevision++;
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
                VisualRevision++;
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
                VisualRevision++;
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
                {
                    Revision++;
                    VisualRevision++;
                }
            }
        }
    }

    /// <summary>Whether any pixel in <see cref="Source"/> is out of sRGB gamut at the current exposure.</summary>
    public bool HasActiveOutOfGamutPixels
    {
        get
        {
            if (Source is not { Width: > 0, Height: > 0 } src || src.LinearRgba.Length < (long)src.Width * src.Height * 4)
                return false;

            if (exposureEv == 0.0f)
                return src.HasOutOfGamutPixels;

            if (outOfGamutCheckedEv != exposureEv)
            {
                outOfGamutCheckedEv = exposureEv;
                if (!src.HasOutOfGamutPixels && exposureEv < 0.0f)
                {
                    hasOutOfGamutAtExposure = false;
                }
                else
                {
                    float gain = ExposureGain(exposureEv);
                    float[] rgba = src.LinearRgba;
                    int pixelCount = src.Width * src.Height;
                    bool found = false;
                    for (int i = 0; i < pixelCount; i++)
                    {
                        int idx = i * 4;
                        if (IsOutOfSrgbGamut(rgba[idx] * gain, rgba[idx + 1] * gain, rgba[idx + 2] * gain))
                        {
                            found = true;
                            break;
                        }
                    }
                    hasOutOfGamutAtExposure = found;
                }
            }

            return hasOutOfGamutAtExposure;
        }
    }

    /// <summary>Sets the active linear float buffer and bumps <see cref="Revision"/>.</summary>
    public void SetSource(HdrImageBuffer? buffer)
    {
        Source = buffer;
        outOfGamutCheckedEv = float.NaN;
        Revision++;
        VisualRevision++;
    }

    /// <summary>Steps exposure by <paramref name="steps"/> increments of 0.25 EV.</summary>
    public void StepExposure(int steps)
    {
        float next = MathF.Round((exposureEv + steps * EV_STEP) / EV_STEP) * EV_STEP;
        ExposureEv = next;
    }

    /// <summary>Resets exposure compensation to 0.00 EV.</summary>
    public void ResetExposure() => ExposureEv = 0.0f;

    /// <summary>Advances the zebra hatch phase when active and out-of-gamut pixels exist. Returns true when a preview redraw is needed.</summary>
    public bool AdvanceZebraAnimation(float dt)
    {
        if (!outOfGamutZebras || dt <= 0.0f || !HasActiveOutOfGamutPixels)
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

    /// <summary>Builds a cached <see cref="HdrImageBuffer"/> from a linear RGBA float buffer, computing peak & gamut stats.</summary>
    public static HdrImageBuffer FromLinearRgba(int width, int height, float[] linearRgba, string formatLabel = "Float32 RGBA", bool isHdrAsset = true)
    {
        if (width <= 0 || height <= 0 || (long)linearRgba.Length < (long)width * height * 4)
            return new HdrImageBuffer(0, 0, [], 0.0f, 0.0f, 0.0f, HdrGamutClass.Srgb, isHdrAsset, formatLabel, HasOutOfGamutPixels: false);

        float peakLum = 0.0f;
        float peakFactor = 0.0f;
        HdrGamutClass gamut = HdrGamutClass.Srgb;
        bool hasOutOfGamut = false;

        int pixelCount = width * height;
        for (int i = 0; i < pixelCount; i++)
        {
            int idx = i * 4;
            float r = linearRgba[idx];
            float g = linearRgba[idx + 1];
            float b = linearRgba[idx + 2];
            if (!float.IsFinite(r) || !float.IsFinite(g) || !float.IsFinite(b))
            {
                hasOutOfGamut = true;
                continue;
            }

            if (IsOutOfSrgbGamut(r, g, b))
                hasOutOfGamut = true;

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
        return new HdrImageBuffer(width, height, linearRgba, peakLum, peakFactor, peakStops, gamut, isHdrAsset, formatLabel, hasOutOfGamut);
    }

    /// <summary>Converts an sRGB RGBA8 buffer into linear float so the HDR inspector can inspect any standard image.</summary>
    public static HdrImageBuffer FromSrgbRgba8(int width, int height, ReadOnlySpan<byte> rgba8, string formatLabel = "sRGB 8-bit")
    {
        if (width <= 0 || height <= 0 || (long)rgba8.Length < (long)width * height * 4)
            return new HdrImageBuffer(0, 0, [], 0.0f, 0.0f, 0.0f, HdrGamutClass.Srgb, false, formatLabel, HasOutOfGamutPixels: false);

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
}
