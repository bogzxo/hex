namespace Hex.Dawn;

// A breakpoint's condition looked over when it's set, for what makes it no C# at all before it's ever evaluated. Brackets
// that don't pair up, a string left open, = where == was meant, an operator with nothing on one side and two values with
// nothing between them. Visual Studio says that when the condition is typed rather than at the first hit. And a condition
// (or anything) cut at its && and || to be evaluated an operand at a time, the way C# stops at the first that decides it
internal static partial class HexDebugExpressions
{
    // The operators that need something on both sides of them
    private static readonly HashSet<string> Binary = ["*", "/", "%", "&", "|", "^", "<", ">", "=", ".", ",", "?", ":", "??"];

    // Words that go between two values, x is null, o as T, a and b in a pattern
    private static readonly HashSet<string> Between = ["is", "as", "not", "and", "or", "with", "switch", "when", "new", "typeof", "sizeof", "default", "nameof", "checked", "unchecked", "await", "out", "ref", "in", "var"];

    /// <summary>
    /// What makes a condition no C# at all, the key of Hex's words for it, null for one that looks like it'd evaluate.
    /// Only what's wrong whatever the names in it mean is said here, a name that isn't there is the first hit's to find.
    /// </summary>
    internal static string? ConditionProblem(string condition)
    {
        List<Token> tokens = Tokens(condition);
        if (tokens.Count == 0)
            return null;

        var open = new Stack<char>();
        for (int i = 0; i < tokens.Count; i++)
        {
            Token token = tokens[i];
            string text = token.Text;
            if (token.Kind == TokenKind.Text && (text.Length < 2 || text[^1] != text.TrimStart('@', '$')[0]))
                return "debugging.condition_quote";

            switch (text)
            {
                case "(" or "[" or "{":
                    open.Push(text[0]);
                    break;
                case ")" or "]" or "}":
                    if (open.Count == 0 || open.Pop() != (text == ")" ? '(' : text == "]" ? '[' : '{'))
                        return "debugging.condition_brackets";
                    break;
            }

            // A lone = sets, it isn't ==, !=, <=, >= or =>
            if (text == "=" && !(i > 0 && tokens[i - 1].Start + 1 == token.Start && tokens[i - 1].Text is "=" or "!" or "<" or ">")
                && !(i + 1 < tokens.Count && tokens[i + 1].Start == token.Start + 1 && tokens[i + 1].Text is "=" or ">"))
                return "debugging.condition_assignment";

            if (i > 0 && Operand(tokens[i - 1]) && Operand(token))
                return "debugging.condition_operator_missing";
        }

        if (open.Count > 0)
            return "debugging.condition_brackets";
        if (Binary.Contains(tokens[0].Text) || Binary.Contains(tokens[^1].Text) || tokens[^1].Text is "+" or "-" or "!" or "?.")
            return "debugging.condition_incomplete";
        return null;
    }

    /// <summary>
    /// An expression cut at its &amp;&amp; and || outside any brackets, the operands of each || made of the operands of its &amp;&amp;s,
    /// for them to be evaluated the way C# would and no further. Null for one with neither, and for one with a ternary, a ??
    /// or a lambda at the top, which binds looser and isn't cut here.
    /// </summary>
    internal static List<List<string>>? LogicalParts(string expression)
    {
        List<Token> tokens = Tokens(expression);
        var ors = new List<List<string>>();
        var ands = new List<string>();
        int depth = 0, from = 0;
        bool cut = false;
        for (int i = 0; i < tokens.Count; i++)
        {
            string text = tokens[i].Text;
            bool doubled = i + 1 < tokens.Count && tokens[i + 1].Text == text && tokens[i + 1].Start == tokens[i].Start + 1;
            if (text is "(" or "[" or "{")
                depth++;
            else if (text is ")" or "]" or "}")
                depth--;
            else if (depth == 0 && (text is "?" or "??" || (text == "=" && i + 1 < tokens.Count && tokens[i + 1].Text == ">")))
                return null;
            else if (depth == 0 && text is "&" or "|" && doubled)
            {
                ands.Add(expression[from..tokens[i].Start].Trim());
                if (text == "|")
                {
                    ors.Add(ands);
                    ands = [];
                }

                from = tokens[i + 1].Start + 1;
                cut = true;
                i++;
            }
        }

        if (!cut)
            return null;
        ands.Add(expression[from..].Trim());
        ors.Add(ands);
        return ors.Any(operands => operands.Any(operand => operand.Length == 0)) ? null : ors;
    }

    // A value on its own, a name that isn't a word that goes between two, a number or a string
    private static bool Operand(Token token) =>
        token.Kind is TokenKind.Number or TokenKind.Text || (token.Kind == TokenKind.Name && !Between.Contains(token.Text));

    /// <summary>Strips matching outer parentheses when the opening <c>(</c> closes at the final token (never a cast).</summary>
    internal static string UnwrapParens(string expression)
    {
        string current = expression.Trim();
        while (current.Length >= 2 && current[0] == '(' && current[^1] == ')')
        {
            List<Token> tokens = Tokens(current);
            if (tokens.Count < 3 || tokens[0].Text != "(" || MatchingClose(tokens, 0) != tokens.Count - 1)
                break;
            current = current[1..^1].Trim();
        }
        return current;
    }

    /// <summary>Splits a top-level <c>cond ? whenTrue : whenFalse</c> ternary expression, respecting nested ternaries and brackets.</summary>
    internal static (string Condition, string WhenTrue, string WhenFalse)? TopTernary(string expression)
    {
        List<Token> tokens = Tokens(expression);
        int depth = 0, question = -1;
        for (int i = 0; i < tokens.Count; i++)
        {
            string text = tokens[i].Text;
            if (text is "(" or "[" or "{") depth++;
            else if (text is ")" or "]" or "}") depth--;
            else if (depth == 0 && text == "?")
            {
                question = i;
                break;
            }
        }
        if (question <= 0)
            return null;

        int ternaryDepth = 1;
        depth = 0;
        for (int i = question + 1; i < tokens.Count; i++)
        {
            string text = tokens[i].Text;
            if (text is "(" or "[" or "{") depth++;
            else if (text is ")" or "]" or "}") depth--;
            else if (depth == 0)
            {
                if (text == "?") ternaryDepth++;
                else if (text == ":" && --ternaryDepth == 0)
                {
                    string cond = expression[..tokens[question].Start].Trim();
                    string whenTrue = expression[(tokens[question].Start + 1)..tokens[i].Start].Trim();
                    string whenFalse = expression[(tokens[i].Start + 1)..].Trim();
                    return cond.Length > 0 && whenTrue.Length > 0 && whenFalse.Length > 0 ? (cond, whenTrue, whenFalse) : null;
                }
            }
        }
        return null;
    }

    /// <summary>Splits a top-level <c>left ?? right</c> null-coalescing expression.</summary>
    internal static (string Left, string Right)? TopNullCoalescing(string expression)
    {
        List<Token> tokens = Tokens(expression);
        int depth = 0;
        for (int i = 0; i < tokens.Count; i++)
        {
            string text = tokens[i].Text;
            if (text is "(" or "[" or "{") depth++;
            else if (text is ")" or "]" or "}") depth--;
            else if (depth == 0 && text == "??")
            {
                string left = expression[..tokens[i].Start].Trim();
                string right = expression[(tokens[i].Start + tokens[i].Length)..].Trim();
                return left.Length > 0 && right.Length > 0 ? (left, right) : null;
            }
        }
        return null;
    }

    /// <summary>Matches a top-level <c>expr is null</c> or <c>expr is not null</c> pattern check.</summary>
    internal static (string Target, bool Negated)? TopIsNullPattern(string expression)
    {
        List<Token> tokens = Tokens(expression);
        if (tokens.Count < 3 || tokens[^1].Kind != TokenKind.Name || tokens[^1].Text != "null")
            return null;

        int keywordIndex = -1;
        bool negated = false;
        if (tokens.Count >= 4 && tokens[^3].Text == "is" && tokens[^2].Text == "not")
        {
            keywordIndex = tokens.Count - 3;
            negated = true;
        }
        else if (tokens[^2].Text == "is")
        {
            keywordIndex = tokens.Count - 2;
        }
        if (keywordIndex <= 0)
            return null;

        int depth = 0;
        for (int i = 0; i < keywordIndex; i++)
        {
            string text = tokens[i].Text;
            if (text is "(" or "[" or "{") depth++;
            else if (text is ")" or "]" or "}") depth--;
        }
        if (depth != 0)
            return null;

        string target = expression[..tokens[keywordIndex].Start].Trim();
        return target.Length > 0 ? (target, negated) : null;
    }

    /// <summary>Matches <c>!(inner)</c> so negated parenthesized expressions like <c>!(x is null)</c> evaluate cleanly.</summary>
    internal static string? TopNegatedParens(string expression)
    {
        List<Token> tokens = Tokens(expression);
        if (tokens.Count >= 4 && tokens[0].Text == "!" && tokens[1].Text == "(" && MatchingClose(tokens, 1) == tokens.Count - 1)
            return expression[(tokens[1].Start + 1)..tokens[^1].Start].Trim();
        return null;
    }

    /// <summary>Replaces <c>nameof(expr)</c> statically with the rightmost identifier string literal.</summary>
    internal static string ReplaceNameof(string expression)
    {
        List<Token> tokens = Tokens(expression);
        var replacements = new List<(int Start, int End, string Literal)>();
        for (int i = 0; i + 2 < tokens.Count; i++)
        {
            if (tokens[i].Kind != TokenKind.Name || tokens[i].Text != "nameof" || tokens[i + 1].Text != "(")
                continue;
            if (i > 0 && tokens[i - 1].Text is "." or "?.")
                continue;
            int close = MatchingClose(tokens, i + 1);
            if (close < 0)
                continue;
            string inner = expression[(tokens[i + 1].Start + 1)..tokens[close].Start];
            if (RightmostIdentifier(inner) is { } name)
            {
                replacements.Add((tokens[i].Start, tokens[close].Start + 1, "\"" + name + "\""));
                i = close;
            }
        }
        if (replacements.Count == 0)
            return expression;

        var result = new System.Text.StringBuilder(expression);
        for (int i = replacements.Count - 1; i >= 0; i--)
        {
            var (start, end, literal) = replacements[i];
            result.Remove(start, end - start).Insert(start, literal);
        }
        return result.ToString();
    }

    private static string? RightmostIdentifier(string inner)
    {
        List<Token> tokens = Tokens(inner);
        int angleDepth = 0;
        string? last = null;
        foreach (Token token in tokens)
        {
            if (token.Text == "<") { angleDepth++; continue; }
            if (token.Text == ">" && angleDepth > 0) { angleDepth--; continue; }
            if (angleDepth == 0 && token.Kind == TokenKind.Name)
                last = token.Text.StartsWith('@') ? token.Text[1..] : token.Text;
        }
        return last;
    }

    /// <summary>
    /// Locates the first <c>?.</c> null-conditional operator at the shallowest bracket depth, returning the whole postfix
    /// chain containing it and the exact character span of the <c>?.</c> token.
    /// </summary>
    internal static (int ChainStart, int OpStart, int OpEnd, int ChainEnd)? FirstNullConditional(string expression)
    {
        List<Token> tokens = Tokens(expression);
        int opIndex = -1, bestDepth = int.MaxValue, depth = 0;
        for (int i = 0; i < tokens.Count; i++)
        {
            string text = tokens[i].Text;
            if (text is "(" or "[" or "{") depth++;
            else if (text is ")" or "]" or "}") depth--;
            else if (text == "?." && depth < bestDepth)
            {
                bestDepth = depth;
                opIndex = i;
                if (depth == 0)
                    break;
            }
        }
        if (opIndex <= 0 || opIndex + 1 >= tokens.Count)
            return null;

        // Walk backward over the receiver postfix expression
        int j = opIndex - 1, chainStart = tokens[j].Start;
        while (j >= 0)
        {
            if (tokens[j].Text is ")" or "]")
            {
                int open = MatchingOpen(tokens, j);
                if (open < 0)
                    return null;
                chainStart = tokens[open].Start;
                j = open - 1;
                if (j >= 0 && (tokens[j].Kind == TokenKind.Name || tokens[j].Text is ")" or "]"))
                    continue;
                break;
            }

            if (tokens[j].Kind is not (TokenKind.Name or TokenKind.Number or TokenKind.Text))
                break;
            chainStart = tokens[j].Start;
            if (j >= 2 && tokens[j - 1].Text is "." or "?.")
            {
                j -= 2;
                continue;
            }
            if (j >= 3 && tokens[j - 1].Text == ":" && tokens[j - 2].Text == ":")
            {
                j -= 3;
                continue;
            }
            break;
        }

        // Walk forward over the rest of the null-conditional postfix chain
        int chainEnd = tokens[opIndex].Start + tokens[opIndex].Length;
        j = opIndex + 1;
        while (j < tokens.Count)
        {
            if (tokens[j].Kind != TokenKind.Name)
                break;
            chainEnd = tokens[j].Start + tokens[j].Length;
            j++;
            while (j < tokens.Count && tokens[j].Text is "(" or "[")
            {
                int close = MatchingClose(tokens, j);
                if (close < 0)
                    break;
                chainEnd = tokens[close].Start + tokens[close].Length;
                j = close + 1;
            }
            if (j < tokens.Count && tokens[j].Text is "." or "?.")
            {
                j++;
                continue;
            }
            break;
        }

        return (chainStart, tokens[opIndex].Start, tokens[opIndex].Start + tokens[opIndex].Length, chainEnd);
    }

    private static int MatchingClose(List<Token> tokens, int openIndex)
    {
        string open = tokens[openIndex].Text;
        string close = open == "(" ? ")" : open == "[" ? "]" : "}";
        int depth = 0;
        for (int i = openIndex; i < tokens.Count; i++)
        {
            if (tokens[i].Text == open) depth++;
            else if (tokens[i].Text == close && --depth == 0) return i;
        }
        return -1;
    }

    private static int MatchingOpen(List<Token> tokens, int closeIndex)
    {
        string close = tokens[closeIndex].Text;
        string open = close == ")" ? "(" : close == "]" ? "[" : "{";
        int depth = 0;
        for (int i = closeIndex; i >= 0; i--)
        {
            if (tokens[i].Text == close) depth++;
            else if (tokens[i].Text == open && --depth == 0) return i;
        }
        return -1;
    }
}
