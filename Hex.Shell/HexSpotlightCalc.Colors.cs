using System.Globalization;
using System.Numerics;

namespace Hex.Shell;

internal static partial class HexSpotlightCalc
{
    /* Color literals */

    private static bool TryEvaluateHexColor(ReadOnlySpan<char> span, out SpotlightCalcResult result)
    {
        result = default;
        ReadOnlySpan<char> hex = span[1..];
        if (hex.Length is not (3 or 6 or 8))
            return false;

        for (int i = 0; i < hex.Length; i++)
        {
            if (!char.IsAsciiHexDigit(hex[i]))
                return false;
        }

        byte r, g, b, a = 255;
        bool hasAlpha = hex.Length == 8;
        if (hex.Length == 3)
        {
            r = ExpandNibble(HexValue(hex[0]));
            g = ExpandNibble(HexValue(hex[1]));
            b = ExpandNibble(HexValue(hex[2]));
        }
        else
        {
            r = (byte)((HexValue(hex[0]) << 4) | HexValue(hex[1]));
            g = (byte)((HexValue(hex[2]) << 4) | HexValue(hex[3]));
            b = (byte)((HexValue(hex[4]) << 4) | HexValue(hex[5]));
            if (hasAlpha)
                a = (byte)((HexValue(hex[6]) << 4) | HexValue(hex[7]));
        }

        result = FormatColorResult(r, g, b, a, hasAlpha, fromHex: true);
        return true;
    }

    private static bool TryEvaluateRgbColor(ReadOnlySpan<char> span, out SpotlightCalcResult result)
    {
        result = default;
        bool hasAlpha;
        ReadOnlySpan<char> inner;
        if (span.StartsWith("rgba(", StringComparison.OrdinalIgnoreCase) && span[^1] == ')')
        {
            hasAlpha = true;
            inner = span[5..^1].Trim();
        }
        else if (span.StartsWith("rgb(", StringComparison.OrdinalIgnoreCase) && span[^1] == ')')
        {
            hasAlpha = false;
            inner = span[4..^1].Trim();
        }
        else
        {
            return false;
        }

        if (inner.IsEmpty)
            return false;

        Span<double> parts = stackalloc double[4];
        int count = 0;
        int pos = 0;
        while (true)
        {
            if (count >= 4)
                return false;

            int comma = inner[pos..].IndexOf(',');
            ReadOnlySpan<char> segment = (comma < 0 ? inner[pos..] : inner.Slice(pos, comma)).Trim();
            if (segment.Length == 0 || !double.TryParse(segment, NumberStyles.Float, CultureInfo.InvariantCulture, out double value) || !double.IsFinite(value))
                return false;

            parts[count++] = value;
            if (comma < 0)
                break;
            pos += comma + 1;
        }

        if ((!hasAlpha && count != 3) || (hasAlpha && count is not (3 or 4)))
            return false;

        if (parts[0] is < 0 or > 255 || parts[1] is < 0 or > 255 || parts[2] is < 0 or > 255)
            return false;

        byte r = (byte)Math.Round(parts[0]);
        byte g = (byte)Math.Round(parts[1]);
        byte b = (byte)Math.Round(parts[2]);
        byte a = 255;
        if (count == 4)
        {
            double alpha = parts[3];
            if (alpha is < 0 or > 255)
                return false;
            if (alpha > 1.0 && Math.Truncate(alpha) != alpha)
                return false;

            a = alpha <= 1.0 ? (byte)Math.Round(alpha * 255.0) : (byte)Math.Round(alpha);
            hasAlpha = true;
        }

        result = FormatColorResult(r, g, b, a, hasAlpha, fromHex: false);
        return true;
    }

    private static SpotlightCalcResult FormatColorResult(byte r, byte g, byte b, byte a, bool hasAlpha, bool fromHex)
    {
        float rf = r / 255.0f;
        float gf = g / 255.0f;
        float bf = b / 255.0f;
        float af = a / 255.0f;
        var swatch = new Vector4(rf, gf, bf, af);

        string hex = hasAlpha
            ? $"#{r:X2}{g:X2}{b:X2}{a:X2}"
            : $"#{r:X2}{g:X2}{b:X2}";
        string rgb = hasAlpha
            ? $"rgba({r}, {g}, {b}, {af.ToString("0.###", CultureInfo.InvariantCulture)})"
            : $"rgb({r}, {g}, {b})";
        var (h, s, l) = RgbToHsl(rf, gf, bf);
        string hsl = $"HSL({Math.Round(h).ToString(CultureInfo.InvariantCulture)}°, {Math.Round(s * 100.0).ToString(CultureInfo.InvariantCulture)}%, {Math.Round(l * 100.0).ToString(CultureInfo.InvariantCulture)}%)";
        string vec4 = string.Format(
            CultureInfo.InvariantCulture,
            "Vector4({0:0.000}f, {1:0.000}f, {2:0.000}f, {3:0.000}f)",
            rf, gf, bf, af);

        string answer = fromHex ? rgb : hex;
        string secondary = $"{(fromHex ? hex : rgb)} · {hsl} · {vec4}";
        string copyText = fromHex ? vec4 : hex;
        string markdown = $"`{hex}` · `{rgb}` · `{hsl}`\n`{vec4}`";
        return new SpotlightCalcResult(answer, secondary, copyText, "symbol-color", markdown, swatch);
    }

    private static (double H, double S, double L) RgbToHsl(float r, float g, float b)
    {
        double max = Math.Max(r, Math.Max(g, b));
        double min = Math.Min(r, Math.Min(g, b));
        double l = (max + min) * 0.5;
        double d = max - min;
        if (d < 1e-6)
            return (0.0, 0.0, l);

        double s = l > 0.5 ? d / (2.0 - max - min) : d / (max + min);
        double h;
        if (Math.Abs(max - r) < 1e-6)
            h = (g - b) / d + (g < b ? 6.0 : 0.0);
        else if (Math.Abs(max - g) < 1e-6)
            h = (b - r) / d + 2.0;
        else
            h = (r - g) / d + 4.0;

        return (h * 60.0, s, l);
    }

    private static byte ExpandNibble(int n) => (byte)((n << 4) | n);

    private static int HexValue(char c) => c switch
    {
        >= '0' and <= '9' => c - '0',
        >= 'a' and <= 'f' => c - 'a' + 10,
        >= 'A' and <= 'F' => c - 'A' + 10,
        _ => 0
    };
}
