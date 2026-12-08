using System.Text;
using System.Text.Json.Nodes;

namespace Hex.Dawn;

// Pictures an agent shows the person, screenshots it took or images it made, under its call in the chat as small ones a
// click opens full screen, the same as a picture pasted into what was asked. The call's answer lists them as Markdown
// pictures (![name](file:///...)), which is what the chat's row finds them by, see ShowsPictures
internal sealed partial class DawnScene
{
    /// <summary>The most pictures one call shows.</summary>
    private const int PICTURES_SHOWN = 12;

    private IEnumerable<HexMcpTool> PictureTools() =>
    [
        new(new McpTool("hex_show_image", "Show images",
            "Show the user one or more image files (PNG, JPEG, BMP, GIF, ...) in your Hex chat, under this call at the chat width, where they can click to open full screen and zoom. Use it for screenshots, comparisons, diagrams or anything you made that's easier seen than described. Paths are absolute or workspace-relative.",
            McpSchema.Object([
                ("paths", new JsonObject
                {
                    ["type"] = "array", ["items"] = new JsonObject { ["type"] = "string" },
                    ["description"] = $"The image files, in the order to show them, at most {PICTURES_SHOWN}."
                }),
                ("caption", McpSchema.String("Optional words said above them."))
            ], "paths"), ReadOnly: true), ShowImages),
        new(new McpTool("hex_show_graphic", "Show a graphic",
            "Show the user a diagram, chart or picture in your Hex chat, under this call, in order with what you say: SVG text you write (svg), or an SVG or image file (path, PNG, JPEG, BMP, GIF). The graphic fills the chat width and keeps its proportions. A click opens it full screen. For SVG, use currentColor for lines and text and they follow the chat's text colour. No scripts, external links or files, or foreignObject: those are taken out. A ```svg block in your reply is drawn the same way. Kept with the chat.",
            McpSchema.Object([
                ("svg", McpSchema.String("The SVG to show, a whole <svg> element. Either this or path.")),
                ("path", McpSchema.String("An .svg or image file to show, absolute or workspace-relative. Either this or svg.")),
                ("title", McpSchema.String("Optional title said over it.")),
                ("caption", McpSchema.String("Optional words said under the title.")),
                ("alt", McpSchema.String("Optional description of what the graphic shows, used as its tooltip."))
            ]), ReadOnly: true), ShowGraphic)
    ];

    /// <summary>
    /// A graphic for the chat, SVG checked here so the agent hears what's wrong with it, written with any file given to a
    /// folder of Hex's own (agents/images/graphics) so the chat keeps showing it after the file moves, and linked in the
    /// call's answer for its row to draw (GraphicStrip).
    /// </summary>
    private IEnumerable<McpToolResult?> ShowGraphic(JsonObject args)
    {
        string? svg = args.String("svg");
        string? given = args.String("path")?.Trim();
        if (string.IsNullOrWhiteSpace(svg) == string.IsNullOrWhiteSpace(given))
        {
            yield return McpToolResult.Error("Give one of 'svg' (SVG text) or 'path' (an .svg or image file).");
            yield break;
        }

        string folder = Path.Combine(Hex.Core.HexData.AgentImages, "graphics");
        string extension = ".svg";
        byte[] bytes;
        if (!string.IsNullOrWhiteSpace(given))
        {
            string path = McpPath(given);
            bool isSvg = path.EndsWith(".svg", StringComparison.OrdinalIgnoreCase);
            if (!File.Exists(path) || !isSvg && !IsPicture(path))
            {
                yield return McpToolResult.Error($"No .svg or image file to show at {given}.");
                yield break;
            }
            if (new FileInfo(path).Length > (isSvg ? HexAgentSvg.MOST_CHARS * 2L : 64L * 1024 * 1024))
            {
                yield return McpToolResult.Error($"{given} is too big to show.");
                yield break;
            }
            if (isSvg)
                svg = File.ReadAllText(path);
            else
                extension = Path.GetExtension(path).ToLowerInvariant();
            bytes = isSvg ? [] : File.ReadAllBytes(path);
        }
        else
            bytes = [];

        var removed = new List<string>();
        if (svg is not null)
        {
            if (HexAgentSvg.Sanitize(svg, null, out string? error) is not { } clean)
            {
                yield return McpToolResult.Error("Not shown: " + error);
                yield break;
            }
            removed.AddRange(clean.Removed);
            bytes = Encoding.UTF8.GetBytes(clean.Svg);
        }

        string name = Convert.ToHexString(System.Security.Cryptography.SHA256.HashData(bytes), 0, 12).ToLowerInvariant();
        string kept = Path.Combine(folder, $"graphic-{name}{extension}");
        string? notKept = null;
        try
        {
            Directory.CreateDirectory(folder);
            if (!File.Exists(kept))
                File.WriteAllBytes(kept, bytes);
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            notKept = e.Message;
        }
        if (notKept is not null)
        {
            yield return McpToolResult.Error("Not shown, it couldn't be kept: " + notKept);
            yield break;
        }

        var said = new StringBuilder();
        if (args.String("title")?.Trim() is { Length: > 0 } title)
            said.Append("**").Append(title.Replace("*", "\\*", StringComparison.Ordinal)).Append("**\n\n");
        if (args.String("caption")?.Trim() is { Length: > 0 } caption)
            said.Append(caption).Append("\n\n");
        string alt = (args.String("alt") ?? string.Empty).Replace(']', ')').Replace('\n', ' ').Trim();
        string uri = new Uri(kept).AbsoluteUri.Replace("(", "%28", StringComparison.Ordinal).Replace(")", "%29", StringComparison.Ordinal);
        said.Append("![").Append(alt).Append("](").Append(uri).Append(')');
        if (removed.Count > 0)
            said.Append("\n\nTaken out before drawing: ").Append(string.Join(", ", removed.Distinct())).Append('.');
        yield return McpToolResult.Text(said.ToString());
    }

    private IEnumerable<McpToolResult?> ShowImages(JsonObject args)
    {
        if (args["paths"] is not JsonArray asked || asked.Count == 0)
        {
            yield return McpToolResult.Error("'paths' should be a list of image files.");
            yield break;
        }

        var said = new StringBuilder();
        if (args.String("caption")?.Trim() is { Length: > 0 } caption)
            said.Append(caption).Append("\n\n");

        var missing = new List<string>();
        int shown = 0;
        foreach (JsonNode? node in asked)
        {
            if (node?.GetValue<string>() is not { Length: > 0 } given)
                continue;
            string path = McpPath(given.Trim());
            if (!File.Exists(path) || !IsPicture(path))
            {
                missing.Add(given);
                continue;
            }
            if (shown++ == PICTURES_SHOWN)
                break;

            // As a file URI, a path with a space in it is still one Markdown link
            said.Append("![").Append(Path.GetFileName(path)).Append("](").Append(new Uri(path).AbsoluteUri).Append(")\n");
        }

        if (shown == 0)
        {
            yield return McpToolResult.Error($"No image file to show: {string.Join(", ", missing)}.");
            yield break;
        }

        if (missing.Count > 0)
            said.Append("\nNot shown, not an image file there: ").Append(string.Join(", ", missing)).Append('.');

        yield return McpToolResult.Text(said.ToString().TrimEnd());
    }

    /// <summary>Whether a tool's row shows the pictures its answer lists, hex_show_image's under whatever agent system's name for it.</summary>
    internal static bool ShowsPictures(HexAgentEntry entry) =>
        entry.Kind == HexAgentEntryKind.Tool && entry.ToolName is { } name
        && (name.EndsWith("hex_show_image", StringComparison.Ordinal) || name.EndsWith("hex_show_graphic", StringComparison.Ordinal));
}
