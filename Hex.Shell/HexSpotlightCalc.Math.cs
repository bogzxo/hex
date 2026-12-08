using System.Globalization;

namespace Hex.Shell;

internal static partial class HexSpotlightCalc
{
    /* Arithmetic, bitwise & base evaluator */

    private static bool TryEvaluateMath(ReadOnlySpan<char> span, bool explicitCalc, out SpotlightCalcResult result)
    {
        result = default;
        var parser = new ExprParser(span);
        if (!parser.TryParse(out double value, out bool hasOp, out bool hasFunc, out bool hasParens, out bool hasBaseLiteral, out bool hasNamedConstant))
            return false;

        if (!double.IsFinite(value))
            return false;

        // Plain bare numbers or a single letter shouldn't hijack normal command/file search.
        if (!explicitCalc && !hasOp && !hasFunc && !hasParens && !hasBaseLiteral && !hasNamedConstant)
            return false;

        bool isExactInt = Math.Abs(value) <= 9_007_199_254_740_992.0 && Math.Truncate(value) == value;
        if (isExactInt)
        {
            long whole = (long)value;
            string decimalStr = whole.ToString(CultureInfo.InvariantCulture);
            string secondary = FormatIntegerBases(whole);
            string markdown = $"`{decimalStr}` · `{secondary}`";
            result = new SpotlightCalcResult(decimalStr, secondary, decimalStr, "symbol-operator", markdown);
            return true;
        }

        string formatted = FormatNumber(value, maxDecimals: 6);
        string rounded = $"≈ {Math.Round(value, 2).ToString("0.##", CultureInfo.InvariantCulture)}";
        result = new SpotlightCalcResult(formatted, rounded, formatted, "symbol-operator", $"`{formatted}`");
        return true;
    }

    private static string FormatIntegerBases(long value)
    {
        if (value >= 0)
        {
            string hex = $"0x{value:X}";
            return value <= 0xFFFF_FFFF
                ? $"{hex} · 0b{Convert.ToString(value, 2)}"
                : hex;
        }

        return $"-0x{unchecked((ulong)(-value)):X}";
    }

    private static string FormatNumber(double value, int maxDecimals)
    {
        if (Math.Abs(value) < 1e-12)
            return "0";

        if (Math.Abs(value) >= 1e12 || Math.Abs(value) < 1e-6)
            return value.ToString("G10", CultureInfo.InvariantCulture);

        double rounded = Math.Round(value, maxDecimals, MidpointRounding.AwayFromZero);
        string format = maxDecimals switch
        {
            <= 2 => "0.##",
            3 => "0.###",
            4 => "0.####",
            _ => "0.######"
        };
        return rounded.ToString(format, CultureInfo.InvariantCulture);
    }
}
