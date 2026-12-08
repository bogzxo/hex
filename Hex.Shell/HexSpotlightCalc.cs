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
internal static partial class HexSpotlightCalc
{
    private const int MAX_QUERY_LENGTH = 256;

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
}
