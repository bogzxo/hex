using System.Globalization;
using System.Numerics;
using System.Text;
using System.Text.RegularExpressions;
using System.Xml;
using System.Xml.Linq;



namespace Hex.Dawn;

/// <summary>
/// SVG an agent writes in its chat, a fenced ```svg block or an &lt;svg&gt; element on lines of its own, found in what it
/// said and made safe to draw. What an agent writes is untrusted: no scripts, nothing fetched from the disk or the network
/// (an href or url() that isn't to the picture's own #id, an image that isn't data), no HTML in a foreignObject, and limits
/// on its size, its elements and the pixels it's drawn at. Needs no window, the rows draw what it gives back through the
/// shared SVG renderer (GraphicsRender.Svg).
/// </summary>
internal static partial class HexAgentSvg
{
    /// <summary>The most characters of SVG drawn, the most elements and how deep they go.</summary>
    public const int MOST_CHARS = 512 * 1024, MOST_ELEMENTS = 20_000, MOST_DEPTH = 64;

    /// <summary>Source dimensions are bounded separately from the renderer's texture limit.</summary>
    public const float MOST_SIDE = 4096, MOST_PIXELS = 16_000_000;
    private const float MOST_RASTER_PIXELS = 8_000_000;

    /// <summary>The size a picture is that says none, a browser's for an SVG with no width, height or viewBox.</summary>
    public static readonly Vector2 DefaultSize = new(300, 150);

    /// <summary>A piece of a reply, Markdown or the source of a picture.</summary>
    public readonly record struct Piece(string Text, bool Svg);

    /// <summary>A picture made safe, its source, its size and what was taken out of it.</summary>
    public sealed record Clean(string Svg, Vector2 Size, IReadOnlyList<string> Removed);

    private static readonly XNamespace SvgSpace = "http://www.w3.org/2000/svg";

    // Elements that run code, show another document or play something, taken out with all they have in them
    private static readonly HashSet<string> Dropped = new(StringComparer.OrdinalIgnoreCase)
        { "script", "foreignObject", "iframe", "object", "embed", "audio", "video", "handler", "listener",
          "animate", "animateMotion", "animateTransform", "set", "discard" };

    /// <summary>Whether a reply could have a picture in it at all, a look over it with nothing made.</summary>
    public static bool MayHave(string markdown) =>
        markdown.Contains("<svg", StringComparison.OrdinalIgnoreCase) || markdown.Contains("```svg", StringComparison.OrdinalIgnoreCase)
        || markdown.Contains("~~~svg", StringComparison.OrdinalIgnoreCase);

    /// <summary>
    /// A reply in pieces, its Markdown and its pictures in order. A picture is a fenced block whose language is svg, closed,
    /// or an &lt;svg&gt; outside any fence that starts a line and whose &lt;/svg&gt; ends one. One still being written (its
    /// fence or element not closed yet) stays Markdown, a block of code until it's whole. What's inside another fence is
    /// never a picture, a ```svg written inside a ````md example included.
    /// </summary>
    public static IReadOnlyList<Piece> Split(string markdown)
    {
        var pieces = new List<Piece>();
        if (!MayHave(markdown))
        {
            pieces.Add(new Piece(markdown, false));
            return pieces;
        }

        var text = new StringBuilder();
        string[] lines = markdown.Split('\n');
        int i = 0;
        void Flush()
        {
            if (text.Length > 0)
            {
                pieces.Add(new Piece(text.ToString(), false));
                text.Clear();
            }
        }
        void Keep(int from, int to)
        {
            for (int k = from; k < to; k++)
            {
                text.Append(lines[k]);
                if (k < lines.Length - 1)
                    text.Append('\n');
            }
        }

        while (i < lines.Length)
        {
            string line = lines[i].TrimEnd('\r');
            string trimmed = line.TrimStart();
            int indent = line.Length - trimmed.Length;
            if (indent < 4 && Fence(trimmed) is { } open)
            {
                int close = i + 1;
                while (close < lines.Length && !Closes(lines[close].TrimEnd('\r').Trim(), open.Marker, open.Length))
                    close++;
                if (close < lines.Length && open.Info.Equals("svg", StringComparison.OrdinalIgnoreCase))
                {
                    Flush();
                    pieces.Add(new Piece(string.Join('\n', lines[(i + 1)..close].Select(part => part.TrimEnd('\r'))), true));
                    i = close + 1;
                    // The line after the fence is the next piece's, its line break kept out of the picture's
                    continue;
                }
                // Another language's block, or one not closed yet, as it is, and nothing in it looked at
                int end = close < lines.Length ? close + 1 : lines.Length;
                Keep(i, end);
                i = end;
                continue;
            }

            if (indent < 4 && trimmed.StartsWith("<svg", StringComparison.OrdinalIgnoreCase)
                && (trimmed.Length == 4 || trimmed[4] is ' ' or '>' or '\t' or '/'))
            {
                int close = i;
                bool selfClosing = trimmed.EndsWith("/>", StringComparison.Ordinal) && trimmed.IndexOf('>') == trimmed.Length - 1;
                while (!selfClosing && close < lines.Length && !lines[close].TrimEnd('\r', ' ', '\t').EndsWith("</svg>", StringComparison.OrdinalIgnoreCase))
                    close++;
                if (close < lines.Length)
                {
                    Flush();
                    pieces.Add(new Piece(string.Join('\n', lines[i..(close + 1)].Select(part => part.TrimEnd('\r'))).Trim(), true));
                    i = close + 1;
                    continue;
                }
            }

            Keep(i, i + 1);
            i++;
        }

        Flush();
        return pieces;
    }

    // A fence that opens a block, its character, how many of them and the language after it
    private static (char Marker, int Length, string Info)? Fence(string trimmed)
    {
        if (trimmed.Length < 3 || trimmed[0] is not ('`' or '~'))
            return null;
        char marker = trimmed[0];
        int length = 0;
        while (length < trimmed.Length && trimmed[length] == marker)
            length++;
        if (length < 3)
            return null;
        string info = trimmed[length..].Trim();
        // A backtick fence's language has no backtick in it
        if (marker == '`' && info.Contains('`'))
            return null;
        int space = info.IndexOfAny([' ', '\t', '{']);
        return (marker, length, space < 0 ? info : info[..space]);
    }

    private static bool Closes(string trimmed, char marker, int length)
    {
        int count = 0;
        while (count < trimmed.Length && trimmed[count] == marker)
            count++;
        return count >= length && count == trimmed.Length;
    }

    /// <summary>
    /// An agent's SVG made safe to draw, or null with why not (too big, too many elements, not well formed, not an svg).
    /// Scripts, event attributes, foreign HTML, styles, and every reference out of the picture are taken out rather than
    /// refused, said in Removed. currentColor is the chat's text colour when <paramref name="textColour"/> is given
    /// (#rrggbb), the picture following the theme.
    /// </summary>
    public static Clean? Sanitize(string source, string? textColour, out string? error)
    {
        error = null;
        if (string.IsNullOrWhiteSpace(source))
        {
            error = "The SVG is empty.";
            return null;
        }
        if (source.Length > MOST_CHARS)
        {
            error = $"The SVG is {source.Length / 1024} KB, more than the {MOST_CHARS / 1024} KB drawn.";
            return null;
        }

        XDocument document;
        try
        {
            var settings = new XmlReaderSettings
            {
                DtdProcessing = DtdProcessing.Prohibit,
                XmlResolver = null,
                IgnoreComments = true,
                IgnoreProcessingInstructions = true,
                MaxCharactersInDocument = MOST_CHARS * 2L,
            };
            using var reader = XmlReader.Create(new StringReader(source), settings);
            document = XDocument.Load(reader);
        }
        catch (XmlException e)
        {
            error = "The SVG isn't well formed: " + e.Message;
            return null;
        }

        if (document.Root is not { } root || root.Name.LocalName != "svg"
            || root.Name.Namespace != XNamespace.None && root.Name.Namespace != SvgSpace)
        {
            error = "It isn't an <svg> element.";
            return null;
        }

        // An svg written with no namespace, as people write one in HTML, is put in SVG's, which the renderer reads
        if (root.Name.Namespace == XNamespace.None)
        {
            foreach (XElement element in root.DescendantsAndSelf())
            {
                if (element.Name.Namespace == XNamespace.None)
                    element.Name = SvgSpace + element.Name.LocalName;
            }
        }

        var removed = new List<string>();
        int elements = 0;
        foreach (XElement element in root.DescendantsAndSelf().ToList())
        {
            if (element != root && element.Document is null)
                continue; // in something taken out already
            if (++elements > MOST_ELEMENTS)
            {
                error = $"The SVG has more than {MOST_ELEMENTS} elements.";
                return null;
            }
            if (element.Ancestors().Count() >= MOST_DEPTH)
            {
                error = $"The SVG nests deeper than {MOST_DEPTH} elements.";
                return null;
            }

            string name = element.Name.LocalName;
            // A style sheet stays for its classes, one that imports another or fetches something is taken out
            bool badStyle = name.Equals("style", StringComparison.OrdinalIgnoreCase)
                && (UnsafeCss(element.Value) || HasOutsideUrl(element.Value));
            if (Dropped.Contains(name) || badStyle)
            {
                removed.Add("<" + name + ">");
                element.Remove();
                continue;
            }

            foreach (XAttribute attribute in element.Attributes().ToList())
            {
                if (attribute.IsNamespaceDeclaration)
                    continue;
                string local = attribute.Name.LocalName;
                string value = attribute.Value;
                bool bad = local.StartsWith("on", StringComparison.OrdinalIgnoreCase)
                    || attribute.Name == XNamespace.Xml + "base"
                    || local.Equals("src", StringComparison.OrdinalIgnoreCase)
                    || local.Equals("href", StringComparison.OrdinalIgnoreCase) && !SafeHref(name, value)
                    || UnsafeCss(value) || HasOutsideUrl(value);
                if (bad)
                {
                    removed.Add(name + " " + local);
                    attribute.Remove();
                }
            }

            // An image whose picture was taken out has nothing left to draw, a use that points out of the picture neither
            if (name is "image" or "use" && !element.Attributes().Any(attribute => attribute.Name.LocalName == "href"))
            {
                removed.Add("<" + name + ">");
                element.Remove();
            }
        }

        if (textColour is { Length: > 0 })
        {
            root.SetAttributeValue("color", textColour);
            foreach (XElement element in root.DescendantsAndSelf())
            {
                foreach (XAttribute attribute in element.Attributes())
                {
                    if (attribute.Value.Contains("currentColor", StringComparison.OrdinalIgnoreCase))
                        attribute.Value = CurrentColor().Replace(attribute.Value, textColour);
                }
            }
        }

        Vector2 size = SizeOf(root);
        if (!float.IsFinite(size.X) || !float.IsFinite(size.Y) || size.X < 1 || size.Y < 1)
        {
            error = "The SVG does not have a usable drawing area.";
            return null;
        }
        if (size.X > MOST_SIDE || size.Y > MOST_SIDE || size.X * size.Y > MOST_PIXELS)
        {
            error = $"The SVG is {size.X:0} × {size.Y:0}, more than the {MOST_SIDE:0} a side drawn.";
            return null;
        }

        return new Clean(root.ToString(SaveOptions.DisableFormatting), size, removed);
    }

    // Where an href may go: to an element of the picture itself, or an image's own pixels written in it
    private static bool SafeHref(string element, string value)
    {
        string href = value.Trim();
        if (href.StartsWith('#'))
            return true;
        return element == "image" && DataImage().IsMatch(href);
    }

    // CSS escapes and comments could disguise the token that introduces an external reference.
    private static bool UnsafeCss(string value) =>
        value.Contains('\\') || value.Contains("/*", StringComparison.Ordinal)
        || value.Contains("@import", StringComparison.OrdinalIgnoreCase)
        || value.Contains("expression(", StringComparison.OrdinalIgnoreCase)
        || value.Contains("javascript:", StringComparison.OrdinalIgnoreCase);

    // A url() in a value that goes anywhere but an element of the picture
    private static bool HasOutsideUrl(string value)
    {
        if (!value.Contains("url", StringComparison.OrdinalIgnoreCase))
            return false;
        foreach (Match match in Url().Matches(value))
        {
            if (!match.Groups["to"].Value.TrimStart().StartsWith('#'))
                return true;
        }
        return false;
    }

    /// <summary>The size a picture says it is, its width and height, or its viewBox's, or the default, in pixels.</summary>
    public static Vector2 SizeOf(XElement root)
    {
        float? width = Length(root.Attribute("width")?.Value), height = Length(root.Attribute("height")?.Value);
        Vector2? box = null;
        if (root.Attribute("viewBox")?.Value is { } viewBox)
        {
            string[] parts = viewBox.Split([' ', ',', '\t', '\n', '\r'], StringSplitOptions.RemoveEmptyEntries);
            if (parts.Length == 4
                && float.TryParse(parts[2], NumberStyles.Float, CultureInfo.InvariantCulture, out float w)
                && float.TryParse(parts[3], NumberStyles.Float, CultureInfo.InvariantCulture, out float h) && w > 0 && h > 0)
                box = new Vector2(w, h);
        }

        if (width is { } x && height is { } y)
            return new Vector2(x, y);
        if (box is { } b)
        {
            if (width is { } onlyWidth)
                return new Vector2(onlyWidth, onlyWidth * b.Y / b.X);
            if (height is { } onlyHeight)
                return new Vector2(onlyHeight * b.X / b.Y, onlyHeight);
            return b;
        }
        return new Vector2(width ?? DefaultSize.X, height ?? DefaultSize.Y);
    }

    // A length in pixels, a number with px or nothing after it, null for a percentage, an em or anything else
    private static float? Length(string? value)
    {
        if (string.IsNullOrWhiteSpace(value))
            return null;
        string text = value.Trim();
        if (text.EndsWith("px", StringComparison.OrdinalIgnoreCase))
            text = text[..^2];
        return float.TryParse(text, NumberStyles.Float, CultureInfo.InvariantCulture, out float length) && length > 0 ? length : null;
    }

    /// <summary>
    /// The density requested for the fitted width, reduced if the raster would exceed the renderer's limits.
    /// </summary>
    public static float DensityFor(Vector2 size, float wanted)
    {
        float bySide = MOST_SIDE / MathF.Max(size.X, size.Y);
        float byArea = MathF.Sqrt(MOST_RASTER_PIXELS / (size.X * size.Y));
        return MathF.Min(wanted, MathF.Min(bySide, byArea));
    }

    [GeneratedRegex(@"url\s*\(\s*['""]?(?<to>[^'"")]*)", RegexOptions.IgnoreCase | RegexOptions.CultureInvariant)]
    private static partial Regex Url();

    [GeneratedRegex(@"^data:image/(png|jpe?g|gif|webp);base64,[A-Za-z0-9+/=\s]+$", RegexOptions.IgnoreCase)]
    private static partial Regex DataImage();

    [GeneratedRegex("currentColor", RegexOptions.IgnoreCase)]
    private static partial Regex CurrentColor();
}
