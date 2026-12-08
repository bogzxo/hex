using System.Text.Json.Nodes;

using Hex.Core.Modules;

namespace Hex.Dawn;

// MCP game playtesting and live inspection tools (hex_game_*), gated behind HexModuleId.Horizon.
internal sealed partial class DawnScene
{
    internal IEnumerable<HexMcpTool> HorizonTools() =>
    [
        new(new McpTool("hex_game_play", "Control game preview",
            "Play, debug, stop, pause, resume, step one frame, toggle debug overlays, or inspect status of the embedded Horizon game preview.",
            McpSchema.Object([
                ("action", McpSchema.OneOf("Control action.", "play", "debug", "stop", "pause", "resume", "step", "status", "overlay")),
                ("time_scale", McpSchema.Number("Optional simulation time scale (e.g. 0.5, 1.0, 2.0).")),
                ("overlay", McpSchema.OneOf("Overlay name when action is 'overlay'.", "layout_outlines", "physics_outlines", "performance_overlay")),
                ("enabled", McpSchema.Flag("Optional target enabled state for action='overlay'.")),
                ("detail", McpSchema.Integer("Optional detail level for 'performance_overlay' (0=Off, 1=Compact, 2=Full)."))], "action")),
            args => RunHorizonMcpTool("hex_game_play", args), Timeout: 120.0f),

        new(new McpTool("hex_game_scene_tree", "Game scene tree",
            "Return the live Scene -> Entity -> GameComponent hierarchy JSON of the running Horizon game.",
            McpSchema.Empty(), ReadOnly: true),
            args => RunHorizonMcpTool("hex_game_scene_tree", args), Timeout: 15.0f),

        new(new McpTool("hex_game_inspect", "Inspect game object",
            "Inspect an entity, component, nested member path, or GPU asset by numeric ID.",
            McpSchema.Object([
                ("id", McpSchema.Integer("Object ID from hex_game_scene_tree.")),
                ("path", new JsonObject
                {
                    ["type"] = "array",
                    ["items"] = McpSchema.String("Member or index segment."),
                    ["description"] = "Optional nested member path inside the object."
                })], "id"), ReadOnly: true),
            args => RunHorizonMcpTool("hex_game_inspect", args), Timeout: 15.0f),

        new(new McpTool("hex_game_set", "Set game object member",
            "Mutate a writable [Inspect] property or field on a live entity, component, or nested member path.",
            McpSchema.Object([
                ("id", McpSchema.Integer("Target object ID.")),
                ("member", McpSchema.String("Property or field name.")),
                ("value", McpSchema.Any("JSON value (boolean, number, string, enum string, vector/color object).")),
                ("path", new JsonObject
                {
                    ["type"] = "array",
                    ["items"] = McpSchema.String("Member or index segment."),
                    ["description"] = "Optional nested member path inside the object."
                })], "id", "member", "value")),
            args => RunHorizonMcpTool("hex_game_set", args), Timeout: 15.0f),

        new(new McpTool("hex_game_screenshot", "Screenshot game preview",
            "Capture the latest rendered frame of the Horizon game preview as a PNG image.",
            McpSchema.Object([
                ("scale", McpSchema.Number("Optional scale factor from 0.1 to 1.0 (default 1.0)."))]), ReadOnly: true),
            args => RunHorizonMcpTool("hex_game_screenshot", args), Timeout: 20.0f),

        new(new McpTool("hex_game_logs", "Read game session logs",
            "Return recent build, engine, and runtime log lines captured from the Horizon game preview session.",
            McpSchema.Object([
                ("most", McpSchema.Integer("Maximum log entries to return (newest last), 100 by default.")),
                ("level", McpSchema.String("Optional level filter (info, warn, error)."))]), ReadOnly: true),
            args => RunHorizonMcpTool("hex_game_logs", args), Timeout: 10.0f),

        new(new McpTool("hex_game_input", "Send synthetic input to game preview",
            "Inject synthetic keyboard or pointer input into the running Horizon game preview for automated playtesting.",
            McpSchema.Object([
                ("action", McpSchema.OneOf("Input action.", "key_down", "key_up", "key_tap", "text", "mouse_move", "mouse_down", "mouse_up", "click", "scroll")),
                ("key", McpSchema.String("Horizon.Input.Key name for key_down/key_up/key_tap (e.g. W, Space, Left, Enter).")),
                ("text", McpSchema.String("Text string for action='text'.")),
                ("x", McpSchema.Number("Viewport X coordinate for pointer actions.")),
                ("y", McpSchema.Number("Viewport Y coordinate for pointer actions.")),
                ("button", McpSchema.OneOf("Mouse button for mouse_down/mouse_up/click.", "left", "right", "middle")),
                ("scroll_y", McpSchema.Number("Vertical scroll delta for action='scroll'."))], "action")),
            args => RunHorizonMcpTool("hex_game_input", args), Timeout: 10.0f),

        new(new McpTool("hex_game_spawn", "Spawn game entity",
            "Create a new entity (or preset such as Empty, Sprite2D, AnimatedSprite2D, Camera2D, PhysicsBody2D, AudioSource2D, Text2D) in the live Horizon scene, optionally attaching extra components.",
            McpSchema.Object([
                ("name", McpSchema.String("Optional name for the spawned entity.")),
                ("parent_id", McpSchema.Integer("Optional parent entity ID; omit to spawn at the scene root.")),
                ("preset", McpSchema.String("Optional preset name (Empty, Sprite2D, AnimatedSprite2D, Camera2D, PhysicsBody2D, AudioSource2D, Text2D).")),
                ("components", new JsonObject
                {
                    ["type"] = "array",
                    ["items"] = McpSchema.String("Component type name to attach after creation."),
                    ["description"] = "Optional list of additional GameComponent type names to attach to the spawned entity."
                })])),
            args => RunHorizonMcpTool("hex_game_spawn", args), Timeout: 15.0f),

        new(new McpTool("hex_game_delete", "Delete game entity",
            "Destroy an entity by numeric ID in the running Horizon game scene.",
            McpSchema.Object([
                ("id", McpSchema.Integer("Entity ID from hex_game_scene_tree or hex_game_spawn."))], "id")),
            args => RunHorizonMcpTool("hex_game_delete", args), Timeout: 15.0f)
    ];

    private IEnumerable<McpToolResult?> RunHorizonMcpTool(string toolName, JsonObject arguments)
    {
        if (!HexModules.IsEnabled(HexModuleId.Horizon) || horizonPreview is null)
            return [McpToolResult.Error("Horizon module is not enabled.")];

        return horizonPreview.TryHandleMcpTool(toolName, arguments, out IEnumerable<McpToolResult?> result)
            ? result
            : [McpToolResult.Error($"Unknown Horizon MCP tool '{toolName}'.")];
    }
}
