using System.Globalization;
using System.Text;

namespace Hex.Dawn;

/// <summary>Actions that a <c>hex://</c> deep link URL or macOS Handoff / Spotlight activity can trigger.</summary>
internal enum HexUrlAction
{
    OpenFile,
    OpenWorkspace,
    QuickNote,
    Agent
}

/// <summary>Parsed target of a <c>hex://</c> deep link URL.</summary>
internal readonly record struct HexUrlTarget(
    HexUrlAction Action,
    string? Path = null,
    int Line = 0,
    int Column = 0,
    string? Text = null,
    string? Prompt = null,
    string? Chat = null);

/// <summary>
/// Pure managed parser and builder for Hex's <c>hex://</c> URL scheme:
/// <list type="bullet">
/// <item><c>hex://open?path=...&amp;line=42&amp;column=10</c></item>
/// <item><c>hex://workspace?path=...</c></item>
/// <item><c>hex://note?text=...</c></item>
/// <item><c>hex://agent?prompt=...&amp;chat=...</c></item>
/// </list>
/// </summary>
internal static class HexUrlRouter
{
    public const string SCHEME = "hex";

    /// <summary>
    /// Parses a <c>hex://</c> URL into a strongly typed <see cref="HexUrlTarget"/>.
    /// Returns <c>false</c> for unrecognized schemes, unknown routes, or missing required parameters.
    /// </summary>
    public static bool TryParse(string? url, out HexUrlTarget target)
    {
        target = default;
        if (string.IsNullOrWhiteSpace(url))
            return false;

        string trimmed = url.Trim();
        if (!trimmed.StartsWith("hex://", StringComparison.OrdinalIgnoreCase))
            return false;

        ReadOnlySpan<char> afterScheme = trimmed.AsSpan(6);
        int queryStart = afterScheme.IndexOf('?');
        int fragmentStart = afterScheme.IndexOf('#');
        if (fragmentStart >= 0 && (queryStart < 0 || fragmentStart < queryStart))
            afterScheme = afterScheme[..fragmentStart];

        ReadOnlySpan<char> routeSpan;
        ReadOnlySpan<char> querySpan;
        if (queryStart >= 0)
        {
            routeSpan = afterScheme[..queryStart];
            ReadOnlySpan<char> rawQuery = afterScheme[(queryStart + 1)..];
            int queryFragment = rawQuery.IndexOf('#');
            querySpan = queryFragment >= 0 ? rawQuery[..queryFragment] : rawQuery;
        }
        else
        {
            routeSpan = afterScheme;
            querySpan = ReadOnlySpan<char>.Empty;
        }

        // Trim any trailing slash from the route name (e.g. hex://open/?path=...).
        routeSpan = routeSpan.TrimEnd('/');
        if (routeSpan.IsEmpty)
            return false;

        Dictionary<string, string>? query = ParseQuery(querySpan);

        if (routeSpan.Equals("open", StringComparison.OrdinalIgnoreCase))
        {
            string? path = GetParam(query, "path", plusAsSpace: false);
            if (string.IsNullOrWhiteSpace(path))
                return false;

            int line = ParsePositiveInt(GetParam(query, "line", plusAsSpace: false));
            int column = ParsePositiveInt(GetParam(query, "column", plusAsSpace: false) ?? GetParam(query, "col", plusAsSpace: false));
            target = new HexUrlTarget(HexUrlAction.OpenFile, Path: path, Line: line, Column: column);
            return true;
        }

        if (routeSpan.Equals("workspace", StringComparison.OrdinalIgnoreCase))
        {
            string? path = GetParam(query, "path", plusAsSpace: false);
            if (string.IsNullOrWhiteSpace(path))
                return false;

            target = new HexUrlTarget(HexUrlAction.OpenWorkspace, Path: path);
            return true;
        }

        if (routeSpan.Equals("note", StringComparison.OrdinalIgnoreCase))
        {
            string? text = GetParam(query, "text", plusAsSpace: true);
            target = new HexUrlTarget(HexUrlAction.QuickNote, Text: text);
            return true;
        }

        if (routeSpan.Equals("agent", StringComparison.OrdinalIgnoreCase))
        {
            string? prompt = GetParam(query, "prompt", plusAsSpace: true);
            string? chat = GetParam(query, "chat", plusAsSpace: true);
            target = new HexUrlTarget(HexUrlAction.Agent, Prompt: prompt, Chat: chat);
            return true;
        }

        return false;
    }

    /// <summary>Builds a canonical <c>hex://open?path=...</c> deep link URL.</summary>
    public static string BuildOpenFileUrl(string path, int line = 0, int column = 0)
    {
        var sb = new StringBuilder("hex://open?path=");
        sb.Append(Uri.EscapeDataString(path));
        if (line > 0)
        {
            sb.Append("&line=").Append(line.ToString(CultureInfo.InvariantCulture));
            if (column > 0)
                sb.Append("&column=").Append(column.ToString(CultureInfo.InvariantCulture));
        }

        return sb.ToString();
    }

    /// <summary>Builds a canonical <c>hex://workspace?path=...</c> deep link URL.</summary>
    public static string BuildWorkspaceUrl(string path) =>
        "hex://workspace?path=" + Uri.EscapeDataString(path);

    private static Dictionary<string, string>? ParseQuery(ReadOnlySpan<char> query)
    {
        if (query.IsEmpty)
            return null;

        var values = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
        while (!query.IsEmpty)
        {
            int amp = query.IndexOf('&');
            ReadOnlySpan<char> pair = amp >= 0 ? query[..amp] : query;
            query = amp >= 0 ? query[(amp + 1)..] : ReadOnlySpan<char>.Empty;

            if (pair.IsEmpty)
                continue;

            int eq = pair.IndexOf('=');
            ReadOnlySpan<char> rawKey = eq >= 0 ? pair[..eq] : pair;
            ReadOnlySpan<char> rawVal = eq >= 0 ? pair[(eq + 1)..] : ReadOnlySpan<char>.Empty;

            string key = DecodePercent(rawKey, plusAsSpace: false);
            if (key.Length == 0)
                continue;

            values[key] = rawVal.ToString();
        }

        return values;
    }

    private static string? GetParam(Dictionary<string, string>? query, string key, bool plusAsSpace)
    {
        if (query is null || !query.TryGetValue(key, out string? raw))
            return null;

        return DecodePercent(raw.AsSpan(), plusAsSpace);
    }

    private static string DecodePercent(ReadOnlySpan<char> raw, bool plusAsSpace)
    {
        if (raw.IsEmpty)
            return string.Empty;

        string text = plusAsSpace && raw.IndexOf('+') >= 0
            ? raw.ToString().Replace('+', ' ')
            : raw.ToString();

        try
        {
            return Uri.UnescapeDataString(text);
        }
        catch (UriFormatException)
        {
            return text;
        }
    }

    private static int ParsePositiveInt(string? raw) =>
        int.TryParse(raw, NumberStyles.Integer, CultureInfo.InvariantCulture, out int value) && value > 0
            ? value
            : 0;
}
