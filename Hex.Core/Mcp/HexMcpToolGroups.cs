namespace Hex.Core;

/// <summary>
/// Logical MCP toolset groups for progressive schema disclosure (<c>hex_toolsets</c>) and lean spawned workers
/// (<c>hex_agent_spawn(toolsets: [...])</c>).
/// </summary>
internal static class HexMcpToolGroups
{
    public static readonly string[] All =
    [
        "core", "lsp", "agents", "terminal", "ui", "debug", "horizon", "notebooks", "link", "dev", "pictures"
    ];

    public static bool IsKnown(string group) =>
        All.Contains(group, StringComparer.OrdinalIgnoreCase);

    public static string Normalize(string group) => group.Trim().ToLowerInvariant();

    /// <summary>Maps any Hex MCP tool name to its logical toolset group.</summary>
    public static string GroupOf(string toolName)
    {
        if (string.IsNullOrWhiteSpace(toolName))
            return "core";

        if (toolName is "hex_toolsets" or "hex_map" or "hex_files" or "hex_symbols" or "hex_search" or "hex_refs"
            or "hex_read" or "hex_read_batch" or "hex_skim" or "hex_changes" or "hex_harness_stats"
            or "hex_edit" or "hex_edit_batch" or "hex_write" or "hex_git_diff" or "hex_projects"
            or "hex_problems" or "hex_diagnostics" or "hex_workspace" or "hex_open" or "hex_documents"
            or "hex_editor" or "hex_set_selection" or "hex_outline" or "hex_find_in_files"
            || toolName.StartsWith("hex_plan_", StringComparison.Ordinal)
            || toolName.StartsWith("hex_checkpoint_", StringComparison.Ordinal))
            return "core";

        if (toolName is "hex_definition" or "hex_symbol_info" or "hex_references" or "hex_calls"
            or "hex_implementations" or "hex_types" or "hex_rename" or "hex_fix" or "hex_edit_symbol")
            return "lsp";

        if (toolName.StartsWith("hex_agent_", StringComparison.Ordinal)
            || toolName.StartsWith("hex_board_", StringComparison.Ordinal)
            || toolName is "hex_ask")
            return "agents";

        if (toolName.StartsWith("hex_terminal", StringComparison.Ordinal) || toolName is "hex_run_task" or "hex_task_output")
            return "terminal";

        if (toolName.StartsWith("hex_debug_", StringComparison.Ordinal))
            return "debug";

        if (toolName.StartsWith("hex_game_", StringComparison.Ordinal))
            return "horizon";

        if (toolName.StartsWith("hex_notebook", StringComparison.Ordinal))
            return "notebooks";

        if (toolName.StartsWith("hex_link_", StringComparison.Ordinal))
            return "link";

        if (toolName.StartsWith("hex_dev_", StringComparison.Ordinal) || toolName is "hex_selftest")
            return "dev";

        if (toolName is "hex_show_image" or "hex_show_graphic")
            return "pictures";

        if (toolName is "hex_screenshot" or "hex_ui_tree" or "hex_click" or "hex_drag" or "hex_type"
            or "hex_key" or "hex_scroll" or "hex_hover" or "hex_wait_for" or "hex_commands"
            or "hex_run_command" or "hex_settings_get" or "hex_settings_set" or "hex_haptics")
            return "ui";

        return "core";
    }

    /// <summary>Whether <paramref name="toolName"/> is allowed under <paramref name="enabledGroups"/> (null means unrestricted).</summary>
    public static bool Allowed(string toolName, IReadOnlySet<string>? enabledGroups) =>
        enabledGroups is null
        || string.Equals(toolName, "hex_toolsets", StringComparison.Ordinal)
        || enabledGroups.Contains(GroupOf(toolName));

    /// <summary>Whether <paramref name="toolName"/> writes or edits workspace files and must obey <c>enforce_scope</c>.</summary>
    public static bool IsWriteTool(string toolName) =>
        toolName is "hex_edit" or "hex_edit_batch" or "hex_write" or "hex_rename" or "hex_fix" or "hex_edit_symbol";
}
