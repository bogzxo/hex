using System.Numerics;

namespace Hex.Core;

/// <summary>The window colour choices for Windows Aero, with their original sRGB values and intensity.</summary>
internal static class HexAeroColors
{
    internal const string Theme = "aero", Name = "Windows Aero", DefaultColor = "sky";
    internal const string ColorKey = "aero_color", IntensityKey = "aero_intensity", TransparencyKey = "aero_transparency";
    internal const int DefaultIntensity = 42, LeastIntensity = 10, MostIntensity = 85;

    internal readonly record struct Swatch(string Id, uint Rgb, int Intensity)
    {
        internal Vector3 Color => new Vector3((Rgb >> 16) & 255, (Rgb >> 8) & 255, Rgb & 255) / 255.0f;
    }

    internal static ReadOnlySpan<Swatch> Swatches => choices;

    private static readonly Swatch[] choices =
    [
        new(DefaultColor, 0x74B8FC, DefaultIntensity),
        new("twilight", 0x0046AD, 66),
        new("sea", 0x32CDCD, 50),
        new("leaf", 0x14A600, 40),
        new("lime", 0x97D937, 40),
        new("sun", 0xFADC0E, 33),
        new("pumpkin", 0xFF9C00, 50),
        new("ruby", 0xCE0F0F, 66),
        new("fuchsia", 0xFF0099, 40),
        new("blush", 0xFCC7F8, 44),
        new("violet", 0x6E3BA1, 52),
        new("lavender", 0x8D5A94, 32),
        new("taupe", 0x98844C, 40),
        new("chocolate", 0x4F1B1B, 66),
        new("slate", 0x555555, 50),
        new("frost", 0xFCFCFC, 33)
    ];

    internal static readonly string[] Ids = Array.ConvertAll(choices, static swatch => swatch.Id);

    internal static Swatch Find(string id)
    {
        foreach (Swatch swatch in choices)
            if (swatch.Id == id)
                return swatch;

        return choices[0];
    }
}
