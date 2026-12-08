using System.Text.RegularExpressions;

namespace Hex.Core;

// The outline of a file that isn't HIDL, what it declares by the shapes its language writes declarations in, a
// line at a time, how deep each is by how far in it is. Not a parser and not meant to be one, a language server's
// symbols are what a file with a server gets, this is for the rest and for before the server has answered. C#, D, the
// shaders, Python, JavaScript and TypeScript, Markdown's headings, the keys of JSON and YAML.
internal static partial class HexOutline
{
    [GeneratedRegex(@"^(\s*)(?:(?:public|private|protected|internal|static|sealed|abstract|partial|readonly|unsafe|file|ref|new)\s+)*(class|struct|record(?:\s+(?:struct|class))?|interface|enum)\s+(\w+)")]
    private static partial Regex CsType();

    [GeneratedRegex(@"^(\s*)(?:(?:public|private|protected|internal|static|sealed|abstract|override|virtual|async|readonly|unsafe|extern|new|required|partial)\s+)+[\w<>\[\],.?() ]+?\s+(\w+)\s*(\(|\{|=>|=|;)")]
    private static partial Regex CsMember();

    [GeneratedRegex(@"^(\s*)(?:\[[^\]]*\]\s*)*(?:static\s+|inline\s+)?(struct)\s+(\w+)|^(\s*)(?:\[[^\]]*\]\s*)*[\w<>]+\s+(\w+)\s*\([^;]*$")]
    private static partial Regex ShaderFunction();

    [GeneratedRegex(@"^(\s*)(?:(?:public|private|protected|package|export|static|final|abstract|shared|immutable|const|synchronized|extern\([^)]*\)|align\([^)]*\)|@\w+)\s+)*(class|struct|union|interface|enum|template|mixin\s+template)\s+(\w+)")]
    private static partial Regex DType();

    [GeneratedRegex(@"^(\s*)(?:(?:public|private|protected|package|export|static|final|abstract|override|nothrow|pure|ref|auto|const|immutable|shared|inout|synchronized|deprecated|extern\([^)]*\)|@\w+)\s+)*([\w!.\[\]*]+(?:\([^)]*\))?)\s+(\w+)\s*(?:\([^)]*\)\s*)?\([^)]*\)\s*(?:(?:const|immutable|shared|inout|nothrow|pure|scope|return|@\w+)\s*)*(?:\{.*|in\b.*|out\b.*|do\b.*|if\s*\(.*)?$")]
    private static partial Regex DFunction();

    [GeneratedRegex(@"^(\s+)(?:(?:public|private|protected|package|static|const|immutable|shared|__gshared)\s+)*[\w!.\[\]*]+(?:\([^)]*\))?\s+(\w+(?:\s*=\s*[^,;]+)?(?:\s*,\s*\w+(?:\s*=\s*[^,;]+)?)*)\s*;\s*$")]
    private static partial Regex DField();

    [GeneratedRegex(@"(?:^|,)\s*(\w+)")]
    private static partial Regex DFieldName();

    [GeneratedRegex(@"^(\s*)(def|class|async def)\s+(\w+)")]
    private static partial Regex Python();

    [GeneratedRegex(@"^(\s*)(?:export\s+)?(?:default\s+)?(?:async\s+)?(function|class|interface|type|enum)\s+(\w+)|^(\s*)(?:export\s+)?(?:const|let)\s+(\w+)\s*=\s*(?:async\s*)?\(")]
    private static partial Regex Script();

    [GeneratedRegex(@"^(#{1,6})\s+(.+?)\s*#*\s*$")]
    private static partial Regex Heading();

    [GeneratedRegex(@"^(\s*)""([^""]+)""\s*:")]
    private static partial Regex JsonKey();

    [GeneratedRegex(@"^(\s*)([\w.\-""']+)\s*:(\s|$)")]
    private static partial Regex YamlKey();


    // The first words a line of C# that declares something can start with, a modifier or the kind of type. A line that
    // starts any other way isn't one the two expressions above could match, which is nearly all of the lines of code
    private static readonly System.Collections.Frozen.FrozenSet<string>.AlternateLookup<ReadOnlySpan<char>> CsStarts =
        System.Collections.Frozen.FrozenSet.ToFrozenSet(["public", "private", "protected", "internal", "static", "sealed", "abstract", "partial", "readonly", "unsafe", "file", "ref", "new",
            "override", "virtual", "async", "extern", "required", "class", "struct", "record", "interface", "enum"], StringComparer.Ordinal).GetAlternateLookup<ReadOnlySpan<char>>();

    private static readonly System.Collections.Frozen.FrozenSet<string>.AlternateLookup<ReadOnlySpan<char>> NotNames =
        System.Collections.Frozen.FrozenSet.ToFrozenSet(["if", "for", "foreach", "while", "switch", "return", "new", "catch", "using", "lock", "fixed", "nameof", "typeof", "sizeof", "base", "this", "throw", "await", "get", "set", "init", "value", "else"], StringComparer.Ordinal).GetAlternateLookup<ReadOnlySpan<char>>();

    /// <summary>The outline of a file of another language, by its extension, empty for one it doesn't know.</summary>
    private static List<OutlineEntry> OutlineOfOther(string text, string extension)
    {
        if (extension is not (".cs" or ".d" or ".di" or ".slang" or ".hlsl" or ".py" or ".js" or ".ts" or ".mjs" or ".jsx" or ".tsx" or ".md" or ".markdown" or ".json" or ".yaml" or ".yml"))
            return [];

        var entries = new List<OutlineEntry>();
        bool fenced = false;

        // How deep the D type the lines are in is, its fields one in from it, -1 outside of one
        int typeDepth = -1;
        int line = 0, start = 0;
        while (entries.Count < 3000)
        {
            int newline = text.IndexOf('\n', start);
            int end = newline < 0 ? text.Length : newline;
            int content = end;
            while (content > start && text[content - 1] == '\r')
                content--;
            ReadOnlySpan<char> span = text.AsSpan(start, content - start);

            switch (extension)
            {
                case ".cs":
                {
                    if (!CsStarts.Contains(FirstWord(span)))
                        break;
                    bool isType = CsType().IsMatch(span);
                    bool isMember = !isType && CsMember().IsMatch(span);
                    if (!isType && !isMember)
                        break;
                    string row = span.ToString();
                    if (isType && CsType().Match(row) is { Success: true } type)
                        entries.Add(new OutlineEntry(type.Groups[3].Value, line, type.Groups[3].Index, Depth(type.Groups[1].ValueSpan, 4), LastWord(type.Groups[2].ValueSpan) switch
                        {
                            "interface" => "symbol-interface",
                            "enum" => "symbol-enum",
                            "struct" => "symbol-struct",
                            _ => "symbol-class"
                        }));
                    else if (isMember && CsMember().Match(row) is { Success: true } member && !NotNames.Contains(member.Groups[2].ValueSpan))
                        entries.Add(new OutlineEntry(member.Groups[2].Value, line, member.Groups[2].Index, Depth(member.Groups[1].ValueSpan, 4),
                            member.Groups[3].ValueSpan is "(" ? "symbol-method" : member.Groups[3].ValueSpan is "{" or "=>" ? "symbol-property" : "symbol-field"));
                    break;
                }

                case ".d" or ".di":
                {
                    if (span.Trim().IsEmpty)
                        break;
                    bool isType = DType().IsMatch(span);
                    bool isFn = !isType && DFunction().IsMatch(span);
                    bool isField = !isType && !isFn && typeDepth >= 0 && DField().IsMatch(span);
                    if (!isType && !isFn && !isField)
                        break;
                    string row = span.ToString();
                    if (isType && DType().Match(row) is { Success: true } dType)
                    {
                        typeDepth = Depth(dType.Groups[1].ValueSpan, 4);
                        entries.Add(new OutlineEntry(dType.Groups[3].Value, line, dType.Groups[3].Index, typeDepth, dType.Groups[2].ValueSpan switch
                        {
                            "interface" => "symbol-interface",
                            "enum" => "symbol-enum",
                            "struct" or "union" => "symbol-struct",
                            "class" => "symbol-class",
                            _ => "symbol-namespace"
                        }));
                    }
                    else if (isFn && DFunction().Match(row) is { Success: true } dFunction && !NotNames.Contains(dFunction.Groups[2].ValueSpan) && !NotNames.Contains(dFunction.Groups[3].ValueSpan))
                    {
                        int depth = Depth(dFunction.Groups[1].ValueSpan, 4);
                        if (depth <= typeDepth)
                            typeDepth = -1;
                        entries.Add(new OutlineEntry(dFunction.Groups[3].Value, line, dFunction.Groups[3].Index, depth, "symbol-method"));
                    }
                    else if (isField && DField().Match(row) is { Success: true } dField && Depth(dField.Groups[1].ValueSpan, 4) == typeDepth + 1)
                    {
                        // A field of the type the line is in, every name of int width, height; a field of its own
                        foreach (Match named in DFieldName().Matches(dField.Groups[2].Value))
                        {
                            string name = named.Groups[1].Value;
                            if (!NotNames.Contains(name))
                                entries.Add(new OutlineEntry(name, line, dField.Groups[2].Index + named.Groups[1].Index, typeDepth + 1, "symbol-field"));
                        }
                    }
                    break;
                }

                case ".slang" or ".hlsl":
                {
                    if (span.Trim().IsEmpty || !ShaderFunction().IsMatch(span))
                        break;
                    string row = span.ToString();
                    if (ShaderFunction().Match(row) is { Success: true } shader)
                    {
                        bool isStruct = shader.Groups[2].Success;
                        System.Text.RegularExpressions.Group name = isStruct ? shader.Groups[3] : shader.Groups[5];
                        if (!NotNames.Contains(name.ValueSpan))
                            entries.Add(new OutlineEntry(name.Value, line, name.Index, Depth(isStruct ? shader.Groups[1].ValueSpan : shader.Groups[4].ValueSpan, 4), isStruct ? "symbol-struct" : "symbol-method"));
                    }
                    break;
                }

                case ".py":
                {
                    ReadOnlySpan<char> first = FirstWord(span);
                    if (first is not ("def" or "class" or "async") || !Python().IsMatch(span))
                        break;
                    string row = span.ToString();
                    if (Python().Match(row) is { Success: true } python)
                        entries.Add(new OutlineEntry(python.Groups[3].Value, line, python.Groups[3].Index, Depth(python.Groups[1].ValueSpan, 4), python.Groups[2].ValueSpan is "class" ? "symbol-class" : "symbol-method"));
                    break;
                }

                case ".js" or ".ts" or ".mjs" or ".jsx" or ".tsx":
                {
                    ReadOnlySpan<char> first = FirstWord(span);
                    if (first is not ("export" or "default" or "async" or "function" or "class" or "interface" or "type" or "enum" or "const" or "let") || !Script().IsMatch(span))
                        break;
                    string row = span.ToString();
                    if (Script().Match(row) is { Success: true } script)
                    {
                        bool declared = script.Groups[3].Success;
                        System.Text.RegularExpressions.Group name = declared ? script.Groups[3] : script.Groups[5];
                        ReadOnlySpan<char> kind = declared ? script.Groups[2].ValueSpan : "function";
                        entries.Add(new OutlineEntry(name.Value, line, name.Index, Depth(declared ? script.Groups[1].ValueSpan : script.Groups[4].ValueSpan, 2),
                            kind switch { "class" => "symbol-class", "interface" or "type" => "symbol-interface", "enum" => "symbol-enum", _ => "symbol-method" }));
                    }
                    break;
                }

                case ".md" or ".markdown":
                    if (span.TrimStart().StartsWith("```", StringComparison.Ordinal))
                        fenced = !fenced;
                    else if (!fenced && span.Length > 0 && span[0] == '#' && Heading().IsMatch(span) && Heading().Match(span.ToString()) is { Success: true } heading)
                        entries.Add(new OutlineEntry(heading.Groups[2].Value, line, heading.Groups[2].Index, heading.Groups[1].Length - 1, "symbol-string"));
                    break;

                case ".json":
                    if (span.IndexOf(':') >= 0 && span.TrimStart() is ['"', ..] && Depth(LeadingWhitespace(span), 2) <= 3 && JsonKey().IsMatch(span) && JsonKey().Match(span.ToString()) is { Success: true } key)
                        entries.Add(new OutlineEntry(key.Groups[2].Value, line, key.Groups[2].Index, Math.Max(0, Depth(key.Groups[1].ValueSpan, 2) - 1), "symbol-key"));
                    break;

                case ".yaml" or ".yml":
                    if (span.IndexOf(':') >= 0 && span.TrimStart() is not ['#', ..] && Depth(LeadingWhitespace(span), 2) <= 3 && YamlKey().IsMatch(span) && YamlKey().Match(span.ToString()) is { Success: true } yaml)
                        entries.Add(new OutlineEntry(yaml.Groups[2].Value.Trim('"', '\''), line, yaml.Groups[2].Index, Depth(yaml.Groups[1].ValueSpan, 2), "symbol-key"));
                    break;
            }

            if (newline < 0)
                break;
            start = newline + 1;
            line++;
        }

        return entries;
    }

    // The first word of a line, what's before the first white space after the indent
    private static ReadOnlySpan<char> FirstWord(ReadOnlySpan<char> row)
    {
        ReadOnlySpan<char> line = row.TrimStart();
        int end = 0;
        while (end < line.Length && !char.IsWhiteSpace(line[end]))
            end++;

        return line[..end];
    }

    // The last whitespace-separated word of a span, empty when there isn't one
    private static ReadOnlySpan<char> LastWord(ReadOnlySpan<char> value)
    {
        ReadOnlySpan<char> trimmed = value.TrimEnd();
        int end = trimmed.Length - 1;
        while (end >= 0 && !char.IsWhiteSpace(trimmed[end]))
            end--;
        return trimmed[(end + 1)..];
    }

    private static ReadOnlySpan<char> LeadingWhitespace(ReadOnlySpan<char> row)
    {
        int i = 0;
        while (i < row.Length && char.IsWhiteSpace(row[i]))
            i++;
        return row[..i];
    }

    // how deep a line is by how far in it is, a tab as wide as so many spaces
    private static int Depth(ReadOnlySpan<char> indent, int width)
    {
        int columns = 0;
        foreach (char c in indent)
            columns += c == '\t' ? width : 1;
        return columns / Math.Max(1, width);
    }
}
