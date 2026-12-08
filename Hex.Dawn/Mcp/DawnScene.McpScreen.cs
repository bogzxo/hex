using System.Numerics;
using System.Text.Json.Nodes;

using Horizon.Graphics;

using Key = Horizon.Input.Key;

namespace Hex.Dawn;

// The tools that look at the window and use it the way somebody with a mouse and a keyboard would. A screenshot, the list
// of what's on screen with ids to point at, a click, typing, a key, the wheel and resting the pointer on something. The
// pointer is the agent's own (HexAgentPointer), the keys go in where the real ones do, so the editor can't tell them apart.
internal sealed partial class DawnScene
{
    private HexAgentPointer? agentPointerMade;
    private HexAgentPointer agentPointer => agentPointerMade ??= new HexAgentPointer([compositor, stage]);

    // The arguments that say what to point at, shared by click, hover and scroll
    private static IEnumerable<(string, JsonObject)> TargetArguments() =>
    [
        ("id", McpSchema.String("An id from hex_ui_tree (c12, r40, s3, m1, i4).")),
        ("text", McpSchema.String("Visible text to find and point at, exact matches and buttons first.")),
        ("x", McpSchema.Number("Window pixels from the left, as in a screenshot at scale 1.")),
        ("y", McpSchema.Number("Window pixels from the top."))
    ];

    private IEnumerable<HexMcpTool> ScreenTools() =>
    [
        new(new McpTool("hex_screenshot", "Screenshot",
            "Take a PNG screenshot of the Hex window (optionally cropped to a UI node id or explicit region, optionally saved to disk or diffed against a baseline PNG). Coordinates are window pixels, the same ones hex_click takes.",
            McpSchema.Object([
                ("id", McpSchema.String("Optional node id from hex_ui_tree to crop the screenshot to that control's bounds.")),
                ("padding", McpSchema.Integer("Optional pixel padding around the cropped id bounds, 8 by default.")),
                ("x", McpSchema.Number("Left of the region in window pixels.")),
                ("y", McpSchema.Number("Top of the region in window pixels.")),
                ("width", McpSchema.Number("Width of the region.")),
                ("height", McpSchema.Number("Height of the region.")),
                ("scale", McpSchema.Number("Shrink the picture by this much, 0.1 to 1, 1 as it comes. Unsaid, it's shrunk to 1600 pixels on its longer side when it's bigger (the answer says by how much, for hex_click's positions).")),
                ("save_to", McpSchema.String("Optional file path to save the captured PNG (useful as a baseline for future diff_against checks).")),
                ("diff_against", McpSchema.String("Optional path to a baseline PNG to compare pixels against; reports changed pixel count, percent diff, and changed bounding box.")),
                ("tolerance", McpSchema.Integer("Per-channel RGB tolerance (0..255, default 4) when diff_against is set."))]), ReadOnly: true),
            Screenshot, Timeout: 20.0f),

        new(new McpTool("hex_ui_tree", "UI tree",
            "List what is on screen (components, tree rows, status bar items, menus) with kind, text, bounds in window pixels and ids for hex_click.",
            McpSchema.Object([
                ("interactive", McpSchema.Flag("Only what can be clicked or typed into, flat. Much shorter.")),
                ("find", McpSchema.String("Only things whose text or name contains this.")),
                ("kind", McpSchema.String("Only things whose component kind contains this (e.g. Button, TextBox, TreeRow, Label).")),
                ("root", McpSchema.String("Only what is inside this id.")),
                ("max_depth", McpSchema.Integer("How deep to go, everything by default.")),
                ("layouts", McpSchema.Flag("Also the components of the layout open in the designer's canvas.")),
                ("hidden", McpSchema.Flag("Also what is hidden right now."))]), ReadOnly: true),
            UiTree),

        new(new McpTool("hex_click", "Click",
            "Click something by id from hex_ui_tree, by its visible text, or at x,y window pixels. Left by default, right for a context menu, or a double click.",
            McpSchema.Object([.. TargetArguments(),
                ("button", McpSchema.OneOf("Which button.", "left", "right")),
                ("double", McpSchema.Flag("A double click."))])),
            Click),

        new(new McpTool("hex_drag", "Drag the pointer",
            "Hold the left button from the first point through the remaining points, then release it. Coordinates are window pixels.",
            McpSchema.Object([("points", new JsonObject
            {
                ["type"] = "array",
                ["items"] = McpSchema.Object([("x", McpSchema.Number("Pixels from the left.")),
                    ("y", McpSchema.Number("Pixels from the top."))], "x", "y"),
                ["minItems"] = 2,
                ["maxItems"] = 32
            })], "points")), Drag),

        new(new McpTool("hex_type", "Type",
            "Type text into whatever has the keyboard (click a box or the code first), as if typed. A new line is Enter.",
            McpSchema.Object([("text", McpSchema.String("What to type."))], "text")),
            TypeText, Timeout: 60.0f),

        new(new McpTool("hex_key", "Press keys",
            "Press a key or a chord like Ctrl+Shift+P, Enter, Escape, F12, Alt+Up. Chords one after another are separated by spaces (Ctrl+K Ctrl+S).",
            McpSchema.Object([("keys", McpSchema.String("The keys, the way a menu writes them."))], "keys")),
            PressKeys),

        new(new McpTool("hex_scroll", "Scroll",
            "Turn the mouse wheel over something (by id, text or x,y, else where the pointer is). Positive scrolls up, negative down.",
            McpSchema.Object([.. TargetArguments(), ("amount", McpSchema.Number("Notches of the wheel, -3 by default."))])),
            Scroll),

        new(new McpTool("hex_hover", "Hover",
            "Rest the pointer on something (by id, text or x,y) for a while and say what is under it and any tooltip that came up.",
            McpSchema.Object([.. TargetArguments(), ("seconds", McpSchema.Number("How long to rest there, 1.2 by default."))])),
            Hover)
    ];

    // The longest side of a screenshot when its scale isn't said, in pixels
    private const int MCP_SCREENSHOT_LONGEST = 1600;

    private IEnumerable<McpToolResult?> Screenshot(JsonObject arguments)
    {
        int? cropX = arguments.Integer("x"), cropY = arguments.Integer("y");
        int? cropW = arguments.Integer("width"), cropH = arguments.Integer("height");
        if (arguments.String("id") is { Length: > 0 } nodeId)
        {
            HexScreenNode? found = McpScreen(layouts: true).FirstOrDefault(node => node.Id == nodeId);
            if (found is null)
            {
                yield return McpToolResult.Error($"{nodeId} isn't on screen now, call hex_ui_tree and try again.");
                yield break;
            }
            int pad = Math.Clamp(arguments.Integer("padding") ?? 8, 0, 200);
            cropX = (int)MathF.Floor(found.Box.X) - pad;
            cropY = (int)MathF.Floor(found.Box.Y) - pad;
            cropW = (int)MathF.Ceiling(found.Box.Z) + pad * 2;
            cropH = (int)MathF.Ceiling(found.Box.W) + pad * 2;
        }

        Task<ImagePixels> capture = Engine.CapturePixels();
        while (!capture.IsCompleted)
            yield return null;

        ImagePixels frame = capture.Result;
        int x = Math.Clamp(cropX ?? 0, 0, frame.Width - 1), y = Math.Clamp(cropY ?? 0, 0, frame.Height - 1);
        int width = Math.Clamp(cropW ?? frame.Width - x, 1, frame.Width - x);
        int height = Math.Clamp(cropH ?? frame.Height - y, 1, frame.Height - y);
        // Unless a scale is said, no bigger than a model looks at (Claude brings a picture's longer side down to about
        // 1568): a 4K window whole was 1.8 s a call, most of it making a PNG of pixels nobody saw
        float scale = (float)Math.Clamp(arguments.Number("scale") ?? Math.Min(1.0, MCP_SCREENSHOT_LONGEST / (double)Math.Max(width, height)), 0.1, 1.0);

        string? saveTo = arguments.String("save_to")?.Trim();
        string? diffAgainst = arguments.String("diff_against")?.Trim();
        int tolerance = Math.Clamp(arguments.Integer("tolerance") ?? 4, 0, 255);

        // Cut, shrunk and made a PNG off the editor's thread, a big window is a few megabytes to go through
        Task<(byte[] Png, int Width, int Height, ScreenshotDiffResult? Diff, string? SaveError)> made = Task.Run(() =>
        {
            var (rgba, outW, outH) = HexPictures.CutPixels(frame, x, y, width, height, scale);
            byte[] encoded = ImageFile.EncodePng(rgba, outW, outH);
            string? saveErr = null;
            if (!string.IsNullOrEmpty(saveTo))
            {
                try
                {
                    string fullSave = Path.IsPathFullyQualified(saveTo)
                        ? saveTo
                        : Path.Combine(explorer.workspace.Folders.FirstOrDefault() ?? Directory.GetCurrentDirectory(), saveTo);
                    if (Path.GetDirectoryName(fullSave) is { Length: > 0 } dir)
                        Directory.CreateDirectory(dir);
                    File.WriteAllBytes(fullSave, encoded);
                }
                catch (Exception ex)
                {
                    saveErr = ex.Message;
                }
            }

            ScreenshotDiffResult? diff = null;
            if (!string.IsNullOrEmpty(diffAgainst))
            {
                string fullBase = Path.IsPathFullyQualified(diffAgainst)
                    ? diffAgainst
                    : Path.Combine(explorer.workspace.Folders.FirstOrDefault() ?? Directory.GetCurrentDirectory(), diffAgainst);
                diff = HexPictures.Diff(rgba, outW, outH, fullBase, tolerance);
            }

            return (encoded, outW, outH, diff, saveErr);
        });
        while (!made.IsCompleted)
            yield return null;

        var (png, shownWidth, shownHeight, diffResult, saveError) = made.Result;
        string region = x == 0 && y == 0 && width == frame.Width && height == frame.Height ? "the whole window" : $"the region at {x},{y} {width}x{height}";
        string scaled = scale < 1.0f ? $", shown at {scale:0.##} so divide its pixel positions by {scale:0.##} and add the region's corner for hex_click" : string.Empty;
        string caption = $"Hex's window is {frame.Width}x{frame.Height} window pixels. This is {region}, {shownWidth}x{shownHeight}{scaled}.";
        if (!string.IsNullOrEmpty(saveTo))
            caption += saveError is null ? $" Saved PNG to {saveTo}." : $" Warning: failed to save PNG ({saveError}).";

        JsonObject? structured = null;
        if (diffResult is not null)
        {
            if (diffResult.Error is not null)
            {
                caption += $" Visual diff error: {diffResult.Error}";
                structured = new JsonObject { ["diffError"] = diffResult.Error };
            }
            else
            {
                JsonObject? windowBounds = null;
                JsonObject? imageBounds = null;
                string boundsText = "identical";
                if (diffResult.ChangedPixels > 0)
                {
                    int winMinX = x + (int)MathF.Floor(diffResult.MinX / scale);
                    int winMinY = y + (int)MathF.Floor(diffResult.MinY / scale);
                    int winMaxX = Math.Min(frame.Width - 1, x + (int)MathF.Ceiling((diffResult.MaxX + 1) / scale) - 1);
                    int winMaxY = Math.Min(frame.Height - 1, y + (int)MathF.Ceiling((diffResult.MaxY + 1) / scale) - 1);
                    windowBounds = new JsonObject
                    {
                        ["minX"] = winMinX,
                        ["minY"] = winMinY,
                        ["maxX"] = winMaxX,
                        ["maxY"] = winMaxY
                    };
                    imageBounds = new JsonObject
                    {
                        ["minX"] = diffResult.MinX,
                        ["minY"] = diffResult.MinY,
                        ["maxX"] = diffResult.MaxX,
                        ["maxY"] = diffResult.MaxY
                    };
                    boundsText = scale < 1.0f
                        ? $"window bounds [{winMinX},{winMinY}..{winMaxX},{winMaxY}], image bounds [{diffResult.MinX},{diffResult.MinY}..{diffResult.MaxX},{diffResult.MaxY}]"
                        : $"window bounds [{winMinX},{winMinY}..{winMaxX},{winMaxY}]";
                }
                caption += $" Visual diff vs {diffAgainst}: {diffResult.ChangedPixels}/{diffResult.TotalPixels} pixels changed ({diffResult.PercentDiff:0.##}%, {boundsText}).";
                structured = new JsonObject
                {
                    ["changedPixels"] = diffResult.ChangedPixels,
                    ["totalPixels"] = diffResult.TotalPixels,
                    ["percentDiff"] = Math.Round(diffResult.PercentDiff, 4),
                    ["scale"] = Math.Round(scale, 4),
                    ["width"] = diffResult.Width,
                    ["height"] = diffResult.Height,
                    ["baselineWidth"] = diffResult.BaselineWidth,
                    ["baselineHeight"] = diffResult.BaselineHeight,
                    ["windowBounds"] = windowBounds,
                    ["imageBounds"] = imageBounds,
                    ["changedBounds"] = windowBounds?.DeepClone()
                };
            }
        }

        yield return McpToolResult.Image(png, caption, structured);
    }

    private IEnumerable<McpToolResult?> UiTree(JsonObject arguments)
    {
        List<HexScreenNode> nodes = McpScreen(arguments.Flag("layouts"), arguments.Flag("hidden"));

        if (arguments.String("root") is { } root)
        {
            int at = nodes.FindIndex(node => node.Id == root);
            if (at < 0)
            {
                yield return McpToolResult.Error($"{root} isn't on screen now, call hex_ui_tree without root and look again.");
                yield break;
            }

            int depth = nodes[at].Depth;
            int end = nodes.FindIndex(at + 1, node => node.Depth <= depth);
            nodes = nodes.GetRange(at, (end < 0 ? nodes.Count : end) - at);
        }

        if (arguments.String("find") is { Length: > 0 } find)
            nodes = [.. nodes.Where(node => node.Text.Contains(find, StringComparison.OrdinalIgnoreCase) || (node.Name?.Contains(find, StringComparison.OrdinalIgnoreCase) ?? false))];

        if (arguments.String("kind") is { Length: > 0 } kind)
            nodes = [.. nodes.Where(node => node.Kind.Contains(kind, StringComparison.OrdinalIgnoreCase))];

        bool interactive = arguments.Flag("interactive") || arguments.String("find") is not null || arguments.String("kind") is not null;
        string listed = McpDescribe(nodes, interactive, arguments.Integer("max_depth") ?? int.MaxValue, 600);
        string focus = compositor.Focus is { } focused ? $"{McpIdOf(focused, 'c')} {focused.GetType().Name}" : "nothing";
        yield return McpToolResult.Text($"Window {Engine.WindowManager.ViewportSize.X:0}x{Engine.WindowManager.ViewportSize.Y:0}, the keyboard is on {focus}. "
            + $"Each line is id, kind, #name, \"text\", [x,y widthxheight] in window pixels.\n{(listed.Length > 0 ? listed : "nothing matches\n")}");
    }

    /// <summary>
    /// Where the arguments point, in window pixels, with what it is in words. An id first, then text, then x and y. Null
    /// with the reason when they point at nothing.
    /// </summary>
    private Vector2? McpTarget(JsonObject arguments, out string described, out string? error, bool optional = false)
    {
        error = null;
        described = string.Empty;
        if (arguments.String("id") is { } id)
        {
            if (!mcpTargets.ContainsKey(id))
                McpScreen(layouts: true);
            if (mcpTargets.TryGetValue(id, out var target) && target() is { } point)
            {
                described = id;
                return point;
            }

            error = $"{id} isn't on screen now, call hex_ui_tree and look again.";
            return null;
        }

        if (arguments.String("text") is { } text)
        {
            if (McpFindText(text, out int others) is not { } found || found.Target() is not { } point)
            {
                error = $"Nothing on screen says \"{text}\". hex_ui_tree with find lists what's there.";
                return null;
            }

            described = $"{found.Id} {found.Kind} \"{found.Text}\"{(others > 0 ? $" (the best of {others + 1} matches)" : string.Empty)}";
            return point;
        }

        if (arguments.Number("x") is { } x && arguments.Number("y") is { } y)
        {
            described = $"{x:0},{y:0}";
            return new Vector2((float)x, (float)y);
        }

        if (!optional)
            error = "Say what to point at, an id, some text, or x and y.";
        return null;
    }

    private IEnumerable<McpToolResult?> Drag(JsonObject arguments)
    {
        if (arguments["points"] is not JsonArray { Count: >= 2 and <= 32 } points)
        {
            yield return McpToolResult.Error("Give between 2 and 32 drag points.");
            yield break;
        }

        var path = new Vector2[points.Count];
        for (int index = 0; index < path.Length; index++)
        {
            if (points[index] is not JsonObject point || point.Number("x") is not { } x ||
                point.Number("y") is not { } y || !float.IsFinite((float)x) || !float.IsFinite((float)y))
            {
                yield return McpToolResult.Error($"Drag point {index + 1} needs finite x and y coordinates.");
                yield break;
            }

            path[index] = McpWorld(new Vector2((float)x, (float)y));
        }

        agentPointer.Take(Engine.Input.Mouse.Position);
        agentPointer.Set(path[0]);
        yield return null;

        try
        {
            foreach (Vector2 point in path)
            {
                agentPointer.Set(point, down: true);
                long until = Environment.TickCount64 + 80;
                do { yield return null; } while (Environment.TickCount64 < until);
            }
        }
        finally
        {
            agentPointer.Set(agentPointer.Position);
        }

        yield return null;
        yield return McpToolResult.Text($"Dragged through {path.Length} points.");
    }

    private IEnumerable<McpToolResult?> Click(JsonObject arguments)
    {
        if (McpTarget(arguments, out string described, out string? error) is not { } window)
        {
            yield return McpToolResult.Error(error!);
            yield break;
        }

        bool right = arguments.String("button") == "right", twice = arguments.Flag("double");
        Vector2 at = McpWorld(window);
        agentPointer.Take(Engine.Input.Mouse.Position);

        // A move, a press, a let go, a tick each, the way a hand would, and the second of a double click straight after
        agentPointer.Set(at);
        yield return null;
        for (int press = 0; press < (twice ? 2 : 1); press++)
        {
            agentPointer.Set(at, down: !right, secondary: right);
            yield return null;
            agentPointer.Set(at);
            yield return null;
        }

        // What the click did is laid out a few ticks later, a list put together again, a dialog up
        for (int settle = 0; settle < 4; settle++)
            yield return null;

        string under = compositor.HoveredComponent is { } over ? $"{McpIdOf(over, 'c')} {over.GetType().Name}" : compositor.Modules.Any(module => module.TooltipText is { Length: > 0 }) ? "the tooltip" : "nothing of Hex's";
        string focus = compositor.Focus is { } focused ? $"{McpIdOf(focused, 'c')} {focused.GetType().Name}" : "nothing";
        string dialog = chrome.Dialog is { IsOpen: true } up ? $" A dialogue is up ({McpIdOf(up, 'c')}), it takes the pointer before anything under it." : string.Empty;
        yield return McpToolResult.Text($"{(twice ? "Double clicked" : right ? "Right clicked" : "Clicked")} {described} at {window.X:0},{window.Y:0}. "
            + $"The pointer is over {under}, the keyboard is on {focus}.{dialog}");
    }

    private IEnumerable<McpToolResult?> TypeText(JsonObject arguments)
    {
        string text = arguments.String("text") ?? string.Empty;
        if (compositor.Focus is not { } focused)
        {
            yield return McpToolResult.Error("Nothing has the keyboard, so typing would go nowhere. Click the code or a box first.");
            yield break;
        }

        // As much as the queue takes a tick, it's emptied by whatever has the keyboard every tick
        int at = 0;
        while (at < text.Length)
        {
            int room = UIKeyboard.Room;
            for (int i = 0; i < room && at < text.Length; i++, at++)
            {
                char typed = text[at];
                if (typed == '\r' && at + 1 < text.Length && text[at + 1] == '\n')
                    continue;
                UIKeyboard.Type(typed);
            }

            yield return null;
        }

        yield return null;
        yield return null;
        yield return McpToolResult.Text($"Typed {text.Length} characters into {McpIdOf(focused, 'c')} {focused.GetType().Name}.");
    }

    /// <summary>How many agents' key presses are landing now, so Escape from one of them doesn't stop a chat.</summary>
    private int agentKeysPressing;

    private IEnumerable<McpToolResult?> PressKeys(JsonObject arguments)
    {
        string keys = arguments.String("keys") ?? string.Empty;
        var strokes = new List<HexKeyStroke>();
        foreach (string written in keys.Split(' ', StringSplitOptions.RemoveEmptyEntries))
        {
            if (HexKeyStroke.Parse(written) is not { } stroke)
            {
                yield return McpToolResult.Error($"\"{written}\" isn't a key Hex knows. Write them like Ctrl+Shift+P, Enter, Escape, F5, Alt+Left, Ctrl+`.");
                yield break;
            }

            strokes.Add(stroke);
        }

        if (strokes.Count == 0)
        {
            yield return McpToolResult.Error("Say which keys.");
            yield break;
        }

        // While an agent's keys land, Escape in the agents' box doesn't stop anyone. A reviewer closing a popup with
        // Escape stopped the chat it had selected, and every agent under that chat with it
        agentKeysPressing++;
        try
        {
            foreach (HexKeyStroke stroke in strokes)
            {
                // The key and what it types land together on the next tick, the way a real press does. The
                // program's shortcuts hear it first, and one that moves the keyboard (B in a notebook giving a new cell
                // its editor) throws away what it typed. Typed a tick later, the b went into the new cell
                Engine.Input.Keyboard.Tap(stroke.Keys);
                if (!stroke.Control && !stroke.Alt && !stroke.Super && UIKeyboard.CharacterOf(stroke.Key, stroke.Shift) is { } character)
                    Engine.Input.Post(Horizon.Input.InputEvent.Typed(character.ToString()));
                yield return null;
                yield return null;
            }

            for (int settle = 0; settle < 3; settle++)
                yield return null;
        }
        finally
        {
            agentKeysPressing--;
        }

        string focus = compositor.Focus is { } focused ? $"{McpIdOf(focused, 'c')} {focused.GetType().Name}" : "nothing";
        string dialog = chrome.Dialog is { } up ? $" A dialogue is up ({up.GetType().Name})." : string.Empty;
        yield return McpToolResult.Text($"Pressed {keys}. The keyboard is on {focus}.{dialog}");
    }

    private IEnumerable<McpToolResult?> Scroll(JsonObject arguments)
    {
        Vector2? window = McpTarget(arguments, out string described, out string? error, optional: true);
        if (error is not null)
        {
            yield return McpToolResult.Error(error);
            yield break;
        }

        agentPointer.Take(Engine.Input.Mouse.Position);
        if (window is { } point)
        {
            agentPointer.Set(McpWorld(point));
            yield return null;
        }

        float amount = (float)(arguments.Number("amount") ?? -3.0);
        compositor.Scroll(amount);
        for (int settle = 0; settle < 4; settle++)
            yield return null;

        yield return McpToolResult.Text($"Scrolled {amount:0.#} notches over {(described.Length > 0 ? described : "where the pointer was")}.");
    }

    private IEnumerable<McpToolResult?> Hover(JsonObject arguments)
    {
        if (McpTarget(arguments, out string described, out string? error) is not { } window)
        {
            yield return McpToolResult.Error(error!);
            yield break;
        }

        agentPointer.Take(Engine.Input.Mouse.Position);
        agentPointer.Set(McpWorld(window));
        long until = System.Environment.TickCount64 + (long)(Math.Clamp(arguments.Number("seconds") ?? 1.2, 0.1, 10.0) * 1000.0);
        while (System.Environment.TickCount64 < until)
            yield return null;

        string under = compositor.HoveredComponent is { } over ? $"{McpIdOf(over, 'c')} {over.GetType().Name} \"{McpTextOf(over)}\"" : "nothing of Hex's";
        // What's painted, a tooltip held up while the pointer went over to it says what it said, not what's under it now
        string? tip = compositor.Modules.Select(module => module.TooltipText).FirstOrDefault(text => text is { Length: > 0 }) ?? compositor.TooltipOf?.Tooltip;
        yield return McpToolResult.Text($"Resting on {described}, over {under}. {(tip is { Length: > 0 } ? $"Its tooltip says \"{Plain(compositor.Resolve(tip))}\"." : "No tooltip came up.")}");
    }
}

/// <summary>A key with what's held with it, read the way a menu writes it (Ctrl+Shift+P).</summary>
internal sealed record HexKeyStroke(Key Key, bool Control, bool Shift, bool Alt, bool Super)
{
    /// <summary>Every key of it, the ones held first, for the engine's keyboard.</summary>
    public Key[] Keys => [.. new[] { (Control, Key.ControlLeft), (Shift, Key.ShiftLeft), (Alt, Key.AltLeft), (Super, Key.SuperLeft) }.Where(held => held.Item1).Select(held => held.Item2), Key];

    /// <summary>The key shortcuts written "Ctrl+" are held with here: command on a Mac, control elsewhere (Keyboard.Primary).</summary>
    public static Key PrimaryKey => Horizon.Input.Keyboard.PrimaryIsCommand ? Key.SuperLeft : Key.ControlLeft;

    public static HexKeyStroke? Parse(string written)
    {
        string[] parts = written.Length > 1 && written.EndsWith('+') ? [.. written[..^1].Split('+', StringSplitOptions.RemoveEmptyEntries), "+"] : written.Split('+', StringSplitOptions.RemoveEmptyEntries);
        bool control = false, shift = false, alt = false, super = false;
        for (int i = 0; i < parts.Length - 1; i++)
        {
            switch (parts[i].Trim().ToLowerInvariant())
            {
                case "ctrl": if (Horizon.Input.Keyboard.PrimaryIsCommand) super = true; else control = true; break; // the platform's shortcut key, a Mac's command
                case "control": control = true; break; // the physical key
                case "shift": shift = true; break;
                case "alt" or "option": alt = true; break;
                case "cmd" or "command" or "super" or "win" or "meta": super = true; break;
                default: return null;
            }
        }

        return parts.Length > 0 && KeyOf(parts[^1].Trim()) is { } key ? new HexKeyStroke(key, control, shift, alt, super) : null;
    }

    private static Key? KeyOf(string name)
    {
        if (name.Length == 1)
        {
            char c = char.ToUpperInvariant(name[0]);
            if (c is >= 'A' and <= 'Z')
                return Key.A + (c - 'A');
            if (c is >= '0' and <= '9')
                return Key.Number0 + (c - '0');

            return c switch
            {
                '`' => Key.GraveAccent, '-' => Key.Minus, '=' or '+' => Key.Equal, '[' => Key.LeftBracket, ']' => Key.RightBracket,
                ';' => Key.Semicolon, '\'' => Key.Apostrophe, ',' => Key.Comma, '.' => Key.Period, '/' => Key.Slash, '\\' => Key.BackSlash,
                ' ' => Key.Space,
                _ => null
            };
        }

        return name.ToLowerInvariant() switch
        {
            "esc" => Key.Escape,
            "return" => Key.Enter,
            "del" => Key.Delete,
            "ins" => Key.Insert,
            "pgup" => Key.PageUp,
            "pgdn" or "pgdown" => Key.PageDown,
            "backtick" => Key.GraveAccent,
            "plus" => Key.Equal,

            // One held alone, Alt tapped by itself lights the menu bar
            "alt" or "option" => Key.AltLeft,
            "shift" => Key.ShiftLeft,
            "ctrl" => PrimaryKey,
            "control" => Key.ControlLeft,
            _ => Enum.TryParse(name, ignoreCase: true, out Key key) && key != Key.Unknown ? key : null
        };
    }
}
