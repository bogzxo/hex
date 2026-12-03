using System.Globalization;
using System.Numerics;

namespace Hex.Shell;

/// <summary>Result returned by the Spotlight-style inline calculator, color parser, and unit converter.</summary>
internal readonly record struct SpotlightCalcResult(
    string Answer,
    string Secondary,
    string CopyText,
    string Icon,
    string MarkdownDetail,
    Vector4? SwatchColor = null);

/// <summary>
/// macOS Spotlight-style inline evaluator for arithmetic, bitwise/base conversions, developer units, and color literals.
/// Rejects unrelated command/file queries on a <see cref="ReadOnlySpan{T}"/> without allocating.
/// </summary>
internal static class HexSpotlightCalc
{
    private const int MAX_QUERY_LENGTH = 256;
    private const double PX_PER_REM = 16.0;
    private const double PX_PER_PT = 4.0 / 3.0;

    /// <summary>Attempts to evaluate <paramref name="query"/> as a math expression, color literal, or developer unit conversion.</summary>
    internal static bool TryEvaluate(string? query, out SpotlightCalcResult result)
    {
        result = default;
        if (string.IsNullOrWhiteSpace(query))
            return false;

        ReadOnlySpan<char> span = query.AsSpan().Trim();
        if (span.Length == 0 || span.Length > MAX_QUERY_LENGTH)
            return false;

        bool explicitCalc = false;
        if (span[0] == '=')
        {
            explicitCalc = true;
            span = span[1..].TrimStart();
            if (span.Length == 0)
                return false;
        }

        // Fast-path color literals (#RGB, #RRGGBB, #RRGGBBAA, rgb(...), rgba(...)).
        if (span[0] == '#')
            return TryEvaluateHexColor(span, out result);
        if ((span[0] is 'r' or 'R') && TryEvaluateRgbColor(span, out result))
            return true;

        // Zero-allocation fast-reject for ordinary file/command queries.
        if (!explicitCalc && !LooksCalculable(span))
            return false;

        // Developer unit conversions ("4096 bytes in kb", "16.6667 ms in fps", "pi rad in deg").
        if (TryEvaluateUnitConversion(span, out result))
            return true;

        return TryEvaluateMath(span, explicitCalc, out result);
    }

    private static bool LooksCalculable(ReadOnlySpan<char> span)
    {
        char first = span[0];
        bool validStart = char.IsAsciiDigit(first)
            || first is '(' or '+' or '-' or '.' or '~'
            || StartsWithMathToken(span);
        if (!validStart)
            return false;

        for (int i = 0; i < span.Length; i++)
        {
            char c = span[i];
            if (char.IsAsciiLetterOrDigit(c) || c is ' ' or '\t' or '_' or '.' or ',' or '+' or '-' or '*' or '/' or '%' or '^' or '(' or ')' or '&' or '|' or '~' or '<' or '>' or '\u00B5')
                continue;
            return false;
        }

        return true;
    }

    private static bool StartsWithMathToken(ReadOnlySpan<char> span) =>
        StartsWithWord(span, "pi")
        || StartsWithWord(span, "tau")
        || StartsWithWord(span, "e")
        || StartsWithWord(span, "sqrt")
        || StartsWithWord(span, "sin")
        || StartsWithWord(span, "cos")
        || StartsWithWord(span, "tan")
        || StartsWithWord(span, "abs")
        || StartsWithWord(span, "log2")
        || StartsWithWord(span, "round")
        || StartsWithWord(span, "floor")
        || StartsWithWord(span, "ceil");

    private static bool StartsWithWord(ReadOnlySpan<char> span, ReadOnlySpan<char> word)
    {
        if (span.Length < word.Length || !span[..word.Length].Equals(word, StringComparison.OrdinalIgnoreCase))
            return false;
        return span.Length == word.Length || !char.IsAsciiLetterOrDigit(span[word.Length]);
    }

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
            inner = span[5..^1];
        }
        else if (span.StartsWith("rgb(", StringComparison.OrdinalIgnoreCase) && span[^1] == ')')
        {
            hasAlpha = false;
            inner = span[4..^1];
        }
        else
        {
            return false;
        }

        Span<double> parts = stackalloc double[4];
        int count = 0;
        int pos = 0;
        while (pos < inner.Length)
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

    /* Developer unit conversions */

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

    private ref struct ExprParser(ReadOnlySpan<char> source)
    {
        private readonly ReadOnlySpan<char> src = source;
        private int pos = 0;
        private int depth = 0;
        private bool error = false;
        private bool hasOp = false;
        private bool hasFunc = false;
        private bool hasParens = false;
        private bool hasBaseLiteral = false;
        private bool hasNamedConstant = false;

        public bool TryParse(
            out double value,
            out bool outHasOp,
            out bool outHasFunc,
            out bool outHasParens,
            out bool outHasBaseLiteral,
            out bool outHasNamedConstant)
        {
            value = ParseBitOr();
            SkipSpaces();
            bool ok = !error && pos == src.Length && double.IsFinite(value);
            outHasOp = hasOp;
            outHasFunc = hasFunc;
            outHasParens = hasParens;
            outHasBaseLiteral = hasBaseLiteral;
            outHasNamedConstant = hasNamedConstant;
            return ok;
        }

        private void SkipSpaces()
        {
            while (pos < src.Length && (src[pos] == ' ' || src[pos] == '\t'))
                pos++;
        }

        private bool Match(char c)
        {
            SkipSpaces();
            if (pos < src.Length && src[pos] == c)
            {
                pos++;
                return true;
            }
            return false;
        }

        private double ParseBitOr()
        {
            double left = ParseBitAnd();
            while (!error)
            {
                SkipSpaces();
                if (pos < src.Length && src[pos] == '|' && (pos + 1 >= src.Length || src[pos + 1] != '|'))
                {
                    pos++;
                    hasOp = true;
                    double right = ParseBitAnd();
                    if (!TryAsLong(left, out long a) || !TryAsLong(right, out long b)) { error = true; return 0; }
                    left = a | b;
                }
                else
                {
                    break;
                }
            }
            return left;
        }

        private double ParseBitAnd()
        {
            double left = ParseShift();
            while (!error)
            {
                SkipSpaces();
                if (pos < src.Length && src[pos] == '&' && (pos + 1 >= src.Length || src[pos + 1] != '&'))
                {
                    pos++;
                    hasOp = true;
                    double right = ParseShift();
                    if (!TryAsLong(left, out long a) || !TryAsLong(right, out long b)) { error = true; return 0; }
                    left = a & b;
                }
                else
                {
                    break;
                }
            }
            return left;
        }

        private double ParseShift()
        {
            double left = ParseAddSub();
            while (!error)
            {
                SkipSpaces();
                if (pos + 1 < src.Length && src[pos] == '<' && src[pos + 1] == '<')
                {
                    pos += 2;
                    hasOp = true;
                    double right = ParseAddSub();
                    if (!TryAsLong(left, out long a) || !TryAsLong(right, out long b) || b is < 0 or >= 64) { error = true; return 0; }
                    left = a << (int)b;
                }
                else if (pos + 1 < src.Length && src[pos] == '>' && src[pos + 1] == '>')
                {
                    pos += 2;
                    hasOp = true;
                    double right = ParseAddSub();
                    if (!TryAsLong(left, out long a) || !TryAsLong(right, out long b) || b is < 0 or >= 64) { error = true; return 0; }
                    left = a >> (int)b;
                }
                else
                {
                    break;
                }
            }
            return left;
        }

        private double ParseAddSub()
        {
            double left = ParseMulDiv();
            while (!error)
            {
                SkipSpaces();
                if (pos < src.Length && src[pos] == '+')
                {
                    pos++;
                    hasOp = true;
                    left += ParseMulDiv();
                }
                else if (pos < src.Length && src[pos] == '-')
                {
                    pos++;
                    hasOp = true;
                    left -= ParseMulDiv();
                }
                else
                {
                    break;
                }
            }
            return left;
        }

        private double ParseMulDiv()
        {
            double left = ParseUnary();
            while (!error)
            {
                SkipSpaces();
                if (pos < src.Length && src[pos] == '*')
                {
                    pos++;
                    hasOp = true;
                    left *= ParseUnary();
                }
                else if (pos < src.Length && src[pos] == '/')
                {
                    pos++;
                    hasOp = true;
                    double right = ParseUnary();
                    if (right == 0.0) { error = true; return 0; }
                    left /= right;
                }
                else if (pos < src.Length && src[pos] == '%')
                {
                    pos++;
                    hasOp = true;
                    double right = ParseUnary();
                    if (right == 0.0) { error = true; return 0; }
                    left %= right;
                }
                else
                {
                    break;
                }
            }
            return left;
        }

        private double ParseUnary()
        {
            SkipSpaces();
            if (pos < src.Length && src[pos] == '+')
            {
                pos++;
                return ParseUnary();
            }
            if (pos < src.Length && src[pos] == '-')
            {
                pos++;
                return -ParseUnary();
            }
            if (pos < src.Length && src[pos] == '~')
            {
                pos++;
                hasOp = true;
                double operand = ParseUnary();
                if (!TryAsLong(operand, out long a)) { error = true; return 0; }
                return ~a;
            }

            return ParsePower();
        }

        private double ParsePower()
        {
            double baseVal = ParsePrimary();
            SkipSpaces();
            if (!error && pos < src.Length && src[pos] == '^')
            {
                pos++;
                hasOp = true;
                double exp = ParseUnary();
                return Math.Pow(baseVal, exp);
            }
            return baseVal;
        }

        private double ParsePrimary()
        {
            if (++depth > 64)
            {
                error = true;
                return 0;
            }

            try
            {
                SkipSpaces();
                if (pos >= src.Length)
                {
                    error = true;
                    return 0;
                }

                if (src[pos] == '(')
                {
                    pos++;
                    hasParens = true;
                    double inner = ParseBitOr();
                    if (!Match(')'))
                    {
                        error = true;
                        return 0;
                    }
                    return inner;
                }

                if (char.IsAsciiDigit(src[pos]) || src[pos] == '.')
                    return ParseNumber();

                if (char.IsAsciiLetter(src[pos]))
                    return ParseIdentifierOrCall();

                error = true;
                return 0;
            }
            finally
            {
                depth--;
            }
        }

        private double ParseNumber()
        {
            if (pos + 2 <= src.Length && src[pos] == '0' && src[pos + 1] is 'x' or 'X')
                return ParseBaseLiteral(radix: 16);
            if (pos + 2 <= src.Length && src[pos] == '0' && src[pos + 1] is 'b' or 'B')
                return ParseBaseLiteral(radix: 2);

            int start = pos;
            bool hasDot = false;
            bool hasDigits = false;
            while (pos < src.Length)
            {
                char c = src[pos];
                if (char.IsAsciiDigit(c))
                {
                    hasDigits = true;
                    pos++;
                }
                else if (c == '.' && !hasDot)
                {
                    hasDot = true;
                    pos++;
                }
                else if (c == '_' && hasDigits)
                {
                    pos++;
                }
                else
                {
                    break;
                }
            }

            // Optional scientific exponent (e.g. 1e5, 2.5e-3) only when followed by digit or sign+digit.
            if (hasDigits && pos < src.Length && src[pos] is 'e' or 'E')
            {
                int expStart = pos;
                pos++;
                if (pos < src.Length && src[pos] is '+' or '-')
                    pos++;
                int digitStart = pos;
                while (pos < src.Length && char.IsAsciiDigit(src[pos]))
                    pos++;
                if (pos == digitStart)
                    pos = expStart;
            }

            if (!hasDigits)
            {
                error = true;
                return 0;
            }

            ReadOnlySpan<char> slice = src[start..pos];
            if (slice.IndexOf('_') < 0)
            {
                if (double.TryParse(slice, NumberStyles.Float, CultureInfo.InvariantCulture, out double parsed))
                    return parsed;
                error = true;
                return 0;
            }

            Span<char> compact = stackalloc char[Math.Min(slice.Length, 128)];
            int len = 0;
            for (int i = 0; i < slice.Length && len < compact.Length; i++)
            {
                if (slice[i] != '_')
                    compact[len++] = slice[i];
            }
            if (double.TryParse(compact[..len], NumberStyles.Float, CultureInfo.InvariantCulture, out double parsedClean))
                return parsedClean;

            error = true;
            return 0;
        }

        private double ParseBaseLiteral(int radix)
        {
            pos += 2;
            hasBaseLiteral = true;
            ulong acc = 0;
            int digits = 0;
            while (pos < src.Length)
            {
                char c = src[pos];
                if (c == '_')
                {
                    pos++;
                    continue;
                }

                int digit = radix == 16
                    ? (char.IsAsciiHexDigit(c) ? HexValue(c) : -1)
                    : (c is '0' or '1' ? c - '0' : -1);
                if (digit < 0)
                    break;

                if (digits >= (radix == 16 ? 16 : 64))
                {
                    error = true;
                    return 0;
                }

                acc = acc * (ulong)radix + (ulong)digit;
                digits++;
                pos++;
            }

            if (digits == 0)
            {
                error = true;
                return 0;
            }

            return acc;
        }

        private double ParseIdentifierOrCall()
        {
            int start = pos;
            while (pos < src.Length && char.IsAsciiLetterOrDigit(src[pos]))
                pos++;

            ReadOnlySpan<char> name = src[start..pos];
            SkipSpaces();

            if (pos < src.Length && src[pos] == '(')
            {
                pos++;
                hasFunc = true;
                double arg = ParseBitOr();
                if (!Match(')'))
                {
                    error = true;
                    return 0;
                }
                return EvaluateFunction(name, arg);
            }

            if (name.Equals("pi", StringComparison.OrdinalIgnoreCase))
            {
                hasNamedConstant = true;
                return Math.PI;
            }
            if (name.Equals("tau", StringComparison.OrdinalIgnoreCase))
            {
                hasNamedConstant = true;
                return Math.Tau;
            }
            if (name.Equals("e", StringComparison.OrdinalIgnoreCase))
                return Math.E;

            error = true;
            return 0;
        }

        private double EvaluateFunction(ReadOnlySpan<char> name, double arg)
        {
            if (name.Equals("sqrt", StringComparison.OrdinalIgnoreCase))
            {
                if (arg < 0.0) { error = true; return 0; }
                return Math.Sqrt(arg);
            }
            if (name.Equals("sin", StringComparison.OrdinalIgnoreCase)) return Math.Sin(arg);
            if (name.Equals("cos", StringComparison.OrdinalIgnoreCase)) return Math.Cos(arg);
            if (name.Equals("tan", StringComparison.OrdinalIgnoreCase)) return Math.Tan(arg);
            if (name.Equals("abs", StringComparison.OrdinalIgnoreCase)) return Math.Abs(arg);
            if (name.Equals("log2", StringComparison.OrdinalIgnoreCase))
            {
                if (arg <= 0.0) { error = true; return 0; }
                return Math.Log2(arg);
            }
            if (name.Equals("round", StringComparison.OrdinalIgnoreCase)) return Math.Round(arg);
            if (name.Equals("floor", StringComparison.OrdinalIgnoreCase)) return Math.Floor(arg);
            if (name.Equals("ceil", StringComparison.OrdinalIgnoreCase)) return Math.Ceiling(arg);

            error = true;
            return 0;
        }

        private static bool TryAsLong(double value, out long result)
        {
            if (!double.IsFinite(value) || value < long.MinValue || value > long.MaxValue || Math.Truncate(value) != value)
            {
                result = 0;
                return false;
            }

            result = (long)value;
            return true;
        }
    }
}
