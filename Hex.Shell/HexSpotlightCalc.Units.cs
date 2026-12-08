namespace Hex.Shell;

internal static partial class HexSpotlightCalc
{
    /* Developer unit conversions */

    private const double PX_PER_REM = 16.0;
    private const double PX_PER_PT = 4.0 / 3.0;

    private enum UnitFamily { Data, Time, Frequency, Css, Angle }

    private readonly record struct UnitSpec(UnitFamily Family, double Scale, string Symbol);

    private static bool TryLookupUnit(ReadOnlySpan<char> raw, out UnitSpec spec)
    {
        // Avoid allocating for common short unit names by matching spans directly.
        if (raw.Equals("b", StringComparison.OrdinalIgnoreCase) || raw.Equals("byte", StringComparison.OrdinalIgnoreCase) || raw.Equals("bytes", StringComparison.OrdinalIgnoreCase))
        { spec = new(UnitFamily.Data, 1.0, "B"); return true; }
        if (raw.Equals("bit", StringComparison.OrdinalIgnoreCase) || raw.Equals("bits", StringComparison.OrdinalIgnoreCase))
        { spec = new(UnitFamily.Data, 0.125, "bits"); return true; }
        if (raw.Equals("kb", StringComparison.OrdinalIgnoreCase) || raw.Equals("kib", StringComparison.OrdinalIgnoreCase) || raw.Equals("kilobyte", StringComparison.OrdinalIgnoreCase) || raw.Equals("kilobytes", StringComparison.OrdinalIgnoreCase))
        { spec = new(UnitFamily.Data, 1024.0, "KB"); return true; }
        if (raw.Equals("mb", StringComparison.OrdinalIgnoreCase) || raw.Equals("mib", StringComparison.OrdinalIgnoreCase) || raw.Equals("megabyte", StringComparison.OrdinalIgnoreCase) || raw.Equals("megabytes", StringComparison.OrdinalIgnoreCase))
        { spec = new(UnitFamily.Data, 1024.0 * 1024.0, "MB"); return true; }
        if (raw.Equals("gb", StringComparison.OrdinalIgnoreCase) || raw.Equals("gib", StringComparison.OrdinalIgnoreCase) || raw.Equals("gigabyte", StringComparison.OrdinalIgnoreCase) || raw.Equals("gigabytes", StringComparison.OrdinalIgnoreCase))
        { spec = new(UnitFamily.Data, 1024.0 * 1024.0 * 1024.0, "GB"); return true; }
        if (raw.Equals("tb", StringComparison.OrdinalIgnoreCase) || raw.Equals("tib", StringComparison.OrdinalIgnoreCase) || raw.Equals("terabyte", StringComparison.OrdinalIgnoreCase) || raw.Equals("terabytes", StringComparison.OrdinalIgnoreCase))
        { spec = new(UnitFamily.Data, 1024.0 * 1024.0 * 1024.0 * 1024.0, "TB"); return true; }

        if (raw.Equals("ns", StringComparison.OrdinalIgnoreCase))
        { spec = new(UnitFamily.Time, 1e-6, "ns"); return true; }
        if (raw.Equals("us", StringComparison.OrdinalIgnoreCase) || raw.Equals("\u00B5s", StringComparison.OrdinalIgnoreCase))
        { spec = new(UnitFamily.Time, 1e-3, "us"); return true; }
        if (raw.Equals("ms", StringComparison.OrdinalIgnoreCase) || raw.Equals("millisecond", StringComparison.OrdinalIgnoreCase) || raw.Equals("milliseconds", StringComparison.OrdinalIgnoreCase))
        { spec = new(UnitFamily.Time, 1.0, "ms"); return true; }
        if (raw.Equals("s", StringComparison.OrdinalIgnoreCase) || raw.Equals("sec", StringComparison.OrdinalIgnoreCase) || raw.Equals("secs", StringComparison.OrdinalIgnoreCase) || raw.Equals("second", StringComparison.OrdinalIgnoreCase) || raw.Equals("seconds", StringComparison.OrdinalIgnoreCase))
        { spec = new(UnitFamily.Time, 1000.0, "s"); return true; }
        if (raw.Equals("min", StringComparison.OrdinalIgnoreCase) || raw.Equals("mins", StringComparison.OrdinalIgnoreCase) || raw.Equals("minute", StringComparison.OrdinalIgnoreCase) || raw.Equals("minutes", StringComparison.OrdinalIgnoreCase))
        { spec = new(UnitFamily.Time, 60_000.0, "min"); return true; }
        if (raw.Equals("h", StringComparison.OrdinalIgnoreCase) || raw.Equals("hr", StringComparison.OrdinalIgnoreCase) || raw.Equals("hrs", StringComparison.OrdinalIgnoreCase) || raw.Equals("hour", StringComparison.OrdinalIgnoreCase) || raw.Equals("hours", StringComparison.OrdinalIgnoreCase))
        { spec = new(UnitFamily.Time, 3_600_000.0, "h"); return true; }

        if (raw.Equals("fps", StringComparison.OrdinalIgnoreCase))
        { spec = new(UnitFamily.Frequency, 1.0, "fps"); return true; }
        if (raw.Equals("hz", StringComparison.OrdinalIgnoreCase))
        { spec = new(UnitFamily.Frequency, 1.0, "Hz"); return true; }
        if (raw.Equals("khz", StringComparison.OrdinalIgnoreCase))
        { spec = new(UnitFamily.Frequency, 1000.0, "kHz"); return true; }
        if (raw.Equals("mhz", StringComparison.OrdinalIgnoreCase))
        { spec = new(UnitFamily.Frequency, 1_000_000.0, "MHz"); return true; }

        if (raw.Equals("px", StringComparison.OrdinalIgnoreCase))
        { spec = new(UnitFamily.Css, 1.0, "px"); return true; }
        if (raw.Equals("rem", StringComparison.OrdinalIgnoreCase))
        { spec = new(UnitFamily.Css, PX_PER_REM, "rem"); return true; }
        if (raw.Equals("em", StringComparison.OrdinalIgnoreCase))
        { spec = new(UnitFamily.Css, PX_PER_REM, "em"); return true; }
        if (raw.Equals("pt", StringComparison.OrdinalIgnoreCase))
        { spec = new(UnitFamily.Css, PX_PER_PT, "pt"); return true; }

        if (raw.Equals("deg", StringComparison.OrdinalIgnoreCase) || raw.Equals("degree", StringComparison.OrdinalIgnoreCase) || raw.Equals("degrees", StringComparison.OrdinalIgnoreCase))
        { spec = new(UnitFamily.Angle, Math.PI / 180.0, "deg"); return true; }
        if (raw.Equals("rad", StringComparison.OrdinalIgnoreCase) || raw.Equals("radian", StringComparison.OrdinalIgnoreCase) || raw.Equals("radians", StringComparison.OrdinalIgnoreCase))
        { spec = new(UnitFamily.Angle, 1.0, "rad"); return true; }
        if (raw.Equals("turn", StringComparison.OrdinalIgnoreCase) || raw.Equals("turns", StringComparison.OrdinalIgnoreCase))
        { spec = new(UnitFamily.Angle, Math.PI * 2.0, "turn"); return true; }

        spec = default;
        return false;
    }

    private static bool TryEvaluateUnitConversion(ReadOnlySpan<char> span, out SpotlightCalcResult result)
    {
        result = default;
        if (!TrySplitConversion(span, out ReadOnlySpan<char> lhs, out ReadOnlySpan<char> fromUnitText, out ReadOnlySpan<char> toUnitText))
            return false;

        if (!TryLookupUnit(fromUnitText, out UnitSpec from) || !TryLookupUnit(toUnitText, out UnitSpec to))
            return false;

        var parser = new ExprParser(lhs);
        if (!parser.TryParse(out double inputValue, out _, out _, out _, out _, out _) || !double.IsFinite(inputValue))
            return false;

        if (!TryConvertUnitValue(inputValue, from, to, out double converted) || !double.IsFinite(converted))
            return false;

        string formattedValue = FormatNumber(converted, maxDecimals: 4);
        string answer = $"{formattedValue} {to.Symbol}";
        string secondary = $"{FormatNumber(inputValue, maxDecimals: 4)} {from.Symbol} = {answer}";
        result = new SpotlightCalcResult(answer, secondary, formattedValue, "symbol-ruler", $"`{secondary}`");
        return true;
    }

    private static bool TryConvertUnitValue(double input, UnitSpec from, UnitSpec to, out double output)
    {
        output = 0.0;
        if (from.Family == to.Family)
        {
            output = input * from.Scale / to.Scale;
            return true;
        }

        if (from.Family == UnitFamily.Time && to.Family == UnitFamily.Frequency)
        {
            double ms = input * from.Scale;
            if (Math.Abs(ms) < 1e-12)
                return false;
            double hz = 1000.0 / ms;
            output = hz / to.Scale;
            return true;
        }

        if (from.Family == UnitFamily.Frequency && to.Family == UnitFamily.Time)
        {
            double hz = input * from.Scale;
            if (Math.Abs(hz) < 1e-12)
                return false;
            double ms = 1000.0 / hz;
            output = ms / to.Scale;
            return true;
        }

        return false;
    }

    private static bool TrySplitConversion(
        ReadOnlySpan<char> span,
        out ReadOnlySpan<char> lhs,
        out ReadOnlySpan<char> fromUnit,
        out ReadOnlySpan<char> toUnit)
    {
        lhs = fromUnit = toUnit = default;

        // Locate trailing " in <unit>", " to <unit>", or " as <unit>" without allocating.
        int keywordAt = FindTrailingConversionKeyword(span, out int keywordLength);
        if (keywordAt <= 0)
            return false;

        toUnit = span[(keywordAt + keywordLength)..].Trim();
        if (toUnit.Length == 0 || toUnit.IndexOf(' ') >= 0)
            return false;

        ReadOnlySpan<char> left = span[..keywordAt].TrimEnd();
        if (left.Length == 0)
            return false;

        // Extract the trailing unit token from the left side (supports both "4096 bytes" and "4096bytes").
        int unitStart = left.Length;
        while (unitStart > 0 && (char.IsAsciiLetter(left[unitStart - 1]) || left[unitStart - 1] == '\u00B5'))
            unitStart--;

        if (unitStart == left.Length || unitStart == 0)
            return false;

        fromUnit = left[unitStart..];
        lhs = left[..unitStart].TrimEnd();
        return lhs.Length > 0;
    }

    private static int FindTrailingConversionKeyword(ReadOnlySpan<char> span, out int keywordLength)
    {
        keywordLength = 0;
        for (int i = span.Length - 4; i >= 1; i--)
        {
            if (span[i] != ' ' || i + 3 >= span.Length || span[i + 3] != ' ')
                continue;

            ReadOnlySpan<char> word = span.Slice(i + 1, 2);
            if (word.Equals("in", StringComparison.OrdinalIgnoreCase)
                || word.Equals("to", StringComparison.OrdinalIgnoreCase)
                || word.Equals("as", StringComparison.OrdinalIgnoreCase))
            {
                keywordLength = 4;
                return i;
            }
        }

        return -1;
    }
}
