using System.Globalization;

namespace Hex.Shell;

internal static partial class HexSpotlightCalc
{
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
                if (double.TryParse(slice, NumberStyles.Float, CultureInfo.InvariantCulture, out double parsed) && double.IsFinite(parsed))
                    return parsed;
                error = true;
                return 0;
            }

            Span<char> compact = stackalloc char[128];
            int len = 0;
            for (int i = 0; i < slice.Length; i++)
            {
                if (slice[i] == '_')
                    continue;
                if (len >= compact.Length)
                {
                    error = true;
                    return 0;
                }
                compact[len++] = slice[i];
            }
            if (double.TryParse(compact[..len], NumberStyles.Float, CultureInfo.InvariantCulture, out double parsedClean) && double.IsFinite(parsedClean))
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
