using System.Diagnostics;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;

using Hex.Core.Modules;

using Horizon.Core;
using Horizon.HIDL.Runtime;

namespace Hex.Dawn;

// The tools for the rest of the editor. The command palette's commands and running one, the terminal of the panel, the
// tasks, the settings, waiting for something to happen, and the self test, run in a Hex of its own since it drives the
// editor about and writes files, which a Hex somebody's working in is no place for.
internal sealed partial class DawnScene
{
    private IEnumerable<HexMcpTool> WorkbenchTools() =>
    [
        new(new McpTool("hex_commands", "List commands",
            "List the commands of the command palette (Ctrl+Shift+P) that can run right now, with their menu and keys.",
            McpSchema.Object([("find", McpSchema.String("Only commands whose name contains this."))]), ReadOnly: true),
            Commands),

        new(new McpTool("hex_run_command", "Run a command",
            "Run a command of the command palette by its name (as hex_commands lists it, \"File: Save\" or just \"Save\").",
            McpSchema.Object([("name", McpSchema.String("The command."))], "name")),
            RunCommand),

        new(new McpTool("hex_terminal_read", "Read the terminal",
            "Read the text of the terminal in the panel under the editor (the focused one, or a task's tab).",
            McpSchema.Object([
                ("tab", McpSchema.String("The tab, its number from 1 or part of its title, the current one by default.")),
                ("lines", McpSchema.Integer("The last this many lines, 60 by default.")),
                ("scrollback", McpSchema.Flag("Include what has scrolled off the top."))]), ReadOnly: true),
            TerminalRead),

        new(new McpTool("hex_terminal_send", "Type into the terminal",
            "Send a line to the terminal in the panel (opening it with a shell if none is up) and give back what it shows after a moment.",
            McpSchema.Object([
                ("text", McpSchema.String("What to send.")),
                ("tab", McpSchema.String("The tab, its number from 1 or part of its title, the current one by default.")),
                ("enter", McpSchema.Flag("Press Enter after it, true by default.")),
                ("wait", McpSchema.Number("Seconds to wait before reading the screen, 1 by default."))], "text")),
            TerminalSend, Timeout: 60.0f),

        new(new McpTool("hex_run_task", "Run a task",
            "Run a task of the workspace's tasks.hor by name (build, test, run...), in its terminal tab. Without a name, list the tasks.",
            McpSchema.Object([("name", McpSchema.String("The task."))])),
            RunTask),

        new(new McpTool("hex_task_output", "Task output",
            "Read what a task printed in its terminal tab, and whether it is still going or how it ended.",
            McpSchema.Object([
                ("name", McpSchema.String("The task.")),
                ("lines", McpSchema.Integer("The last this many lines, 200 by default."))], "name"), ReadOnly: true),
            TaskOutput),

        new(new McpTool("hex_settings_get", "Read settings",
            "Read Hex's settings, one by its key with what it does, or all of them (optionally narrowed by a word).",
            McpSchema.Object([
                ("key", McpSchema.String("A setting's key, like minimap or tab_size.")),
                ("find", McpSchema.String("Only settings whose key or title contains this.")),
                ("section", McpSchema.String("Read from the editor or terminal section."))]), ReadOnly: true),
            SettingsGet),

        new(new McpTool("hex_settings_set", "Change a setting",
            "Change one of Hex's settings by its key, the way its row in the settings window would. Kept in the user's settings file.",
            McpSchema.Object([
                ("key", McpSchema.String("The setting's key.")),
                ("value", McpSchema.Any("The value, as required by the setting.")),
                ("section", McpSchema.String("Change the editor or terminal setting.")),
                ("cascade", McpSchema.Flag("Confirm turning off other modules that require this module."))], "key", "value")),
            SettingsSet),

        new(new McpTool("hex_haptics", "Read haptic feedback counters",
            "Read the process-wide count of Generic, Alignment and LevelChange pulses sent to the platform provider.",
            McpSchema.Object([]), ReadOnly: true), HapticCounts),

        new(new McpTool("hex_wait_for", "Wait for",
            "Wait until something is true, Hex idle, a file open, a dialogue up or gone, some text on screen or gone, a status bar message, problems listed (for a file), a task finished, with a timeout.",
            McpSchema.Object([
                ("condition", McpSchema.OneOf("What to wait for.", "idle", "file_open", "dialog", "no_dialog", "text", "text_gone", "status", "problems", "task_done")),
                ("value", McpSchema.String("The file, text or message, for the ones that need it (a file for problems is optional).")),
                ("timeout", McpSchema.Number("Seconds, 10 by default."))], "condition")),
            WaitFor),

        new(new McpTool("hex_selftest", "Run self tests",
            "Run some of Hex's own self test suites (code, layout, workspace, terminal...) in a separate Hex window and report passes and failures. Takes minutes.",
            McpSchema.Object([
                ("suites", McpSchema.String("Suite names separated by spaces, \"list\" to list them.")),
                ("timeout", McpSchema.Number("Seconds to give it, 600 by default."))], "suites")),
            null, RunAway: SelfTestRun),

        new(new McpTool("hex_toolsets", "Manage active MCP toolsets",
            "Inspect or toggle MCP toolset groups (core, lsp, agents, terminal, ui, debug, horizon, notebooks, link, dev, pictures) on this connection to reduce tool-schema overhead. action='auto' enables only groups relevant to the current workspace. Emits notifications/tools/list_changed when modified.",
            McpSchema.Object([
                ("action", McpSchema.OneOf("Action to perform.", "list", "enable", "disable", "auto", "reset")),
                ("groups", new JsonObject { ["type"] = "array", ["items"] = new JsonObject { ["type"] = "string" }, ["description"] = "Toolset group names for enable/disable." })], "action")),
            null, RunAway: (args, _) => Task.FromResult(ManageToolsets(args)), NeedsEditor: false)
    ];

    internal HashSet<string> DetectAutoToolsets()
    {
        var groups = new HashSet<string>(StringComparer.OrdinalIgnoreCase)
        {
            "core", "lsp", "agents", "terminal", "ui", "debug", "pictures"
        };
        if (LinkOn)
            groups.Add("link");
        if (HexModules.IsEnabled(HexModuleId.Horizon) && horizonPreview?.HasWorkspaceHorizonProject == true)
            groups.Add("horizon");
        if (documents.Any(doc => doc.Path?.EndsWith(".ipynb", StringComparison.OrdinalIgnoreCase) == true)
            || (harness is not null && harness.Current().Files.Any(f => f.Extension.Equals(".ipynb", StringComparison.OrdinalIgnoreCase))))
            groups.Add("notebooks");
#if DEBUG
        if (HexSourceRoot() is not null)
            groups.Add("dev");
#endif
        return groups;
    }

    private McpToolResult ManageToolsets(JsonObject args)
    {
        string action = (args.String("action") ?? "list").Trim().ToLowerInvariant();
        McpServer? server = McpServer.Current.Value;
        IReadOnlySet<string>? active = server?.EnabledGroups;
        IReadOnlyList<McpTool> catalog = mcpTools?.ChatTools ?? [];

        if (action == "list")
        {
            var lines = new List<string>();
            foreach (string group in HexMcpToolGroups.All)
            {
                int count = catalog.Count(t => HexMcpToolGroups.GroupOf(t.Name) == group);
                if (count == 0)
                    continue;
                bool on = active is null || active.Contains(group);
                lines.Add($"- {group}: {(on ? "on" : "off")} ({count} tools)");
            }
            return McpToolResult.Text($"Active toolsets ({(active is null ? "all" : string.Join(", ", active))}):\n" + string.Join('\n', lines));
        }

        if (server is null)
            return McpToolResult.Error("No active MCP server connection to update toolsets on.");

        if (action == "reset")
        {
            server.SetEnabledGroups(null, notify: true);
            return McpToolResult.Text("Reset toolsets to all groups.");
        }

        if (action == "auto")
        {
            HashSet<string> detected = DetectAutoToolsets();
            server.SetEnabledGroups(detected, notify: true);
            return McpToolResult.Text($"Auto-selected workspace toolsets: {string.Join(", ", detected.OrderBy(g => g, StringComparer.Ordinal))}.");
        }

        string[] requested = args["groups"] is JsonArray arr
            ? [.. arr.OfType<JsonValue>().Select(v => HexMcpToolGroups.Normalize(v.ToString())).Where(g => g.Length > 0)]
            : [];
        if (requested.Length == 0)
            return McpToolResult.Error($"Provide at least one group in 'groups'. Valid groups: {string.Join(", ", HexMcpToolGroups.All)}.");

        string[] unknown = [.. requested.Where(g => !HexMcpToolGroups.IsKnown(g)).Distinct()];
        if (unknown.Length > 0)
            return McpToolResult.Error($"Unknown toolset group(s): {string.Join(", ", unknown)}. Valid groups: {string.Join(", ", HexMcpToolGroups.All)}.");

        HashSet<string> next = active is null
            ? new HashSet<string>(HexMcpToolGroups.All, StringComparer.OrdinalIgnoreCase)
            : new HashSet<string>(active, StringComparer.OrdinalIgnoreCase);

        if (action == "enable")
        {
            foreach (string group in requested)
                next.Add(group);
        }
        else if (action == "disable")
        {
            foreach (string group in requested)
            {
                if (!string.Equals(group, "core", StringComparison.OrdinalIgnoreCase))
                    next.Remove(group);
            }
        }
        else
        {
            return McpToolResult.Error($"Unknown action '{action}'. Use list, enable, disable, or reset.");
        }

        server.SetEnabledGroups(next, notify: true);
        return McpToolResult.Text($"Updated toolsets: {string.Join(", ", next.OrderBy(g => g, StringComparer.Ordinal))}.");
    }

    /// <summary>
    /// Every tool, in the order tools/list says them. With No AI on, the ones about agents aren't among them: starting,
    /// waiting on and writing to Hex's own agents (hex_agent_*), asking the person from a chat (hex_ask), the plans of
    /// Agentic and the count of what the harness saved them. What a client outside finds code and drives the editor with
    /// is all still there.
    /// </summary>
    internal List<HexMcpTool> McpToolList() => !AgenticEnabled
        ? [.. new[] { ScreenTools(), EditorTools(), WorkbenchTools(), NotebookTools(), Behind(WorkspaceTools()), DevTools(), Behind(HarnessTools()),
            Alongside(Behind(FileTools())), Alongside(Behind(CodeTools())), GitDiffTools(), TerminalTools(), DebugTools(),
            HexModules.IsEnabled(HexModuleId.Horizon) ? HorizonTools() : [] }.SelectMany(tools => tools).Where(tool => !AgentsOnly(tool.Meta.Name)), .. GetLinkHoldTools()]
        : [.. ScreenTools(), .. EditorTools(), .. WorkbenchTools(), .. NotebookTools(), .. (agentic?.GetAgenticMcpTools() ?? []),
        .. Behind(PictureTools()), .. Behind(WorkspaceTools()), .. GetLinkMcpTools(), .. DevTools(), .. Behind(HarnessTools()), .. Alongside(Behind(FileTools())), .. Alongside(Behind(CodeTools())), .. GitDiffTools(), .. TerminalTools(), .. DebugTools(),
        .. (HexModules.IsEnabled(HexModuleId.Horizon) ? HorizonTools() : [])];

    /// <summary>Whether a tool is one only Hex's agents have a use for, the ones No AI leaves out wherever they're listed.</summary>
    internal static bool AgentsOnly(string tool) =>
        tool.StartsWith("hex_agent_", StringComparison.Ordinal) || tool.StartsWith("hex_board_", StringComparison.Ordinal)
        || tool is "hex_ask" or "hex_harness_stats" or "hex_show_image" or "hex_show_graphic" || tool.StartsWith("hex_plan_", StringComparison.Ordinal);

    /// <summary>Tools that do their work without the editor on screen, so an agent calling them leaves the person in Dusk.</summary>
    internal static IEnumerable<HexMcpTool> Behind(IEnumerable<HexMcpTool> tools) => tools.Select(tool => tool with { NeedsEditor = false });

    /// <summary>
    /// Tools that change files or ask language servers and touch nothing on screen, stepped alongside whatever call is
    /// going on rather than queued behind it (HexMcpCall.Alongside).
    /// </summary>
    internal static IEnumerable<HexMcpTool> Alongside(IEnumerable<HexMcpTool> tools) => tools.Select(tool => tool with { Alongside = true });

    /// <summary>A command as a line, its menu, its name and its keys.</summary>
    private static IEnumerable<McpToolResult?> HapticCounts(JsonObject arguments)
    {
        yield return McpToolResult.Text(
            $"Generic {Horizon.Platform.PlatformHaptics.PerformedCount(Horizon.Platform.HapticPattern.Generic)}\n" +
            $"Alignment {Horizon.Platform.PlatformHaptics.PerformedCount(Horizon.Platform.HapticPattern.Alignment)}\n" +
            $"LevelChange {Horizon.Platform.PlatformHaptics.PerformedCount(Horizon.Platform.HapticPattern.LevelChange)}");
    }

    private static string McpCommandLine(UIChoice choice) =>
        (choice.Quiet.Length > 0 ? $"{choice.Quiet}: " : string.Empty) + Plain(choice.Text) + (choice.Keys.Length > 0 ? $"  ({choice.Keys})" : string.Empty);

    private IEnumerable<McpToolResult?> Commands(JsonObject arguments)
    {
        string? find = arguments.String("find");
        var lines = PaletteChoices().Select(McpCommandLine).Where(line => find is null || line.Contains(find, StringComparison.OrdinalIgnoreCase)).Distinct().ToList();
        yield return McpToolResult.Text($"{lines.Count} commands.\n{string.Join('\n', lines)}");
    }

    private string? RefuseDisabledModuleCommand(string name)
    {
        foreach (Menu bar in menu.Menus)
        {
            foreach (var (item, path) in bar.Everything())
            {
                foreach (DawnModuleUi module in moduleContributions)
                {
                    if (!module.OwnsDisabledCommand(item))
                        continue;

                    var choice = new UIChoice(item.Label, item.OnPicked!) { Quiet = path, Keys = item.Shortcut };
                    if (McpCommandLine(choice).Equals(name, StringComparison.OrdinalIgnoreCase)
                        || $"{path}: {Plain(item.Label)}".Equals(name, StringComparison.OrdinalIgnoreCase)
                        || Plain(item.Label).Equals(name, StringComparison.OrdinalIgnoreCase))
                        return module.RefuseCommand();
                }
            }
        }
        return null;
    }

    private IEnumerable<McpToolResult?> RunCommand(JsonObject arguments)
    {
        string name = Plain(arguments.String("name") ?? string.Empty);
        List<UIChoice> all = PaletteChoices();

        // Exactly as listed, then by its name alone, then the only one that has it in its name
        UIChoice? chosen = all.Find(choice => McpCommandLine(choice).Equals(name, StringComparison.OrdinalIgnoreCase))
            ?? all.Find(choice => $"{choice.Quiet}: {Plain(choice.Text)}".Equals(name, StringComparison.OrdinalIgnoreCase))
            ?? all.Find(choice => Plain(choice.Text).Equals(name, StringComparison.OrdinalIgnoreCase));
        if (chosen is null)
        {
            if (RefuseDisabledModuleCommand(name) is { } notice)
            {
                yield return McpToolResult.Error(notice);
                yield break;
            }

            var near = all.Where(choice => McpCommandLine(choice).Contains(name, StringComparison.OrdinalIgnoreCase)).ToList();
            if (near.Count == 1)
                chosen = near[0];
            else
            {
                yield return McpToolResult.Error(near.Count == 0
                    ? $"No command called \"{name}\" can run right now. hex_commands lists the ones that can."
                    : $"\"{name}\" could be {near.Count} commands, say which.\n{string.Join('\n', near.Take(20).Select(McpCommandLine))}");
                yield break;
            }
        }

        long saidBefore = saidAt;
        chosen.Picked();
        for (int settle = 0; settle < 4; settle++)
            yield return null;

        string said = saidAt != saidBefore && messageItem.Text.Length > 0 ? $" Hex said \"{Plain(messageItem.Text)}\"." : string.Empty;
        string dialog = chrome.Dialog is { IsOpen: true } ? " A dialogue is up, hex_ui_tree shows it." : string.Empty;
        yield return McpToolResult.Text($"Ran {McpCommandLine(chosen)}.{said}{dialog}");
    }

    /// <summary>The last lines of a terminal's text, the scrollback too when asked.</summary>
    private static string McpTerminalText(TerminalView view, int lines, bool scrollback)
    {
        string all = scrollback ? view.Screen.AllText() : view.Screen.Text();
        string[] split = all.Replace("\r", string.Empty).TrimEnd().Split('\n');
        return string.Join('\n', split.Skip(Math.Max(0, split.Length - lines)).Select(line => line.TrimEnd()));
    }

    private IEnumerable<McpToolResult?> TerminalRead(JsonObject arguments)
    {
        TerminalTab? tab = McpTab(arguments.String("tab"));
        if (tab?.FocusedView is not { } view)
        {
            yield return McpToolResult.Error(arguments.String("tab") is { } named ? $"There's no tab {named}. hex_terminal list says them." : "No terminal is open in the panel. hex_terminal_send opens one.");
            yield break;
        }

        string title = tab.Title;
        yield return McpToolResult.Text($"The terminal \"{title}\" ({(view.Process is { IsRunning: true } ? "running" : "ended")}):\n"
            + McpTerminalText(view, Math.Clamp(arguments.Integer("lines") ?? 60, 1, 5000), arguments.Flag("scrollback")));
    }

    private IEnumerable<McpToolResult?> TerminalSend(JsonObject arguments)
    {
        // A shell when there's none, opened behind the scenes (the panel only brought up when agents_reveal_terminal says),
        // waited for until it's there
        if (!PanelOpen || bottom.Selected != CONSOLE_PAGE || terminalPanel.FocusedView is null)
            ShowPanel(CONSOLE_PAGE);
        OpenTerminalsQuietly();

        string? tabName = arguments.String("tab");
        long giveUp = System.Environment.TickCount64 + 15_000;
        while (System.Environment.TickCount64 < giveUp && (McpTab(tabName)?.FocusedView ?? terminalPanel.FocusedView) is not { Process.IsRunning: true })
            yield return null;

        TerminalTab? tab = McpTab(tabName);
        if (tab?.FocusedView is not { } view)
        {
            yield return McpToolResult.Error(tabName is { } named ? $"There's no tab {named}. hex_terminal list says them." : "No terminal came up in the panel.");
            yield break;
        }

        string text = arguments.String("text") ?? string.Empty;
        view.Send(arguments.Flag("enter", true) ? text + "\r" : text);
        long until = System.Environment.TickCount64 + (long)(Math.Clamp(arguments.Number("wait") ?? 1.0, 0.0, 30.0) * 1000.0);
        while (System.Environment.TickCount64 < until)
            yield return null;

        yield return McpToolResult.Text($"Sent it to \"{tab.Title}\". It shows:\n{McpTerminalText(view, 40, scrollback: false)}");
    }

    private IEnumerable<McpToolResult?> RunTask(JsonObject arguments)
    {
        List<HexTask> all = tasks.Tasks();
        string? name = arguments.String("name");
        if (name is null)
        {
            if (all.Count == 0)
            {
                yield return McpToolResult.Text("The workspace has no tasks.hor, or nothing in it.");
                yield break;
            }

            var listed = new StringBuilder();
            listed.Append(all.Count).Append(" tasks.");
            for (int i = 0; i < all.Count; i++)
            {
                HexTask task = all[i];
                listed.Append('\n').Append(task.Name).Append("  (").Append(task.Command).Append(", in ").Append(task.WorkingFolder());
                if (task.Group.Length > 0)
                    listed.Append(", ").Append(task.Group);
                listed.Append(')');
            }
            yield return McpToolResult.Text(listed.ToString());
            yield break;
        }

        HexTask? found = null;
        for (int i = 0; i < all.Count; i++)
        {
            if (all[i].Name.Equals(name, StringComparison.OrdinalIgnoreCase))
            {
                found = all[i];
                break;
            }
        }
        if (found is null)
        {
            if (all.Count == 0)
            {
                yield return McpToolResult.Error($"There's no task called {name}. The tasks are none.");
                yield break;
            }

            var names = new StringBuilder("There's no task called ").Append(name).Append(". The tasks are ");
            for (int i = 0; i < all.Count; i++)
            {
                if (i > 0)
                    names.Append(", ");
                names.Append(all[i].Name);
            }
            names.Append('.');
            yield return McpToolResult.Error(names.ToString());
            yield break;
        }

        tasks.Run(found);
        for (int settle = 0; settle < 4; settle++)
            yield return null;
        yield return McpToolResult.Text($"Running {found.Name} ({found.Command}) in its terminal tab. hex_task_output reads it, hex_wait_for or hex_task_output again to see it end.");
    }

    private IEnumerable<McpToolResult?> TaskOutput(JsonObject arguments)
    {
        string name = arguments.String("name") ?? string.Empty;
        HexTask? found = tasks.Tasks().Find(task => task.Name.Equals(name, StringComparison.OrdinalIgnoreCase));
        string? tag = found is null ? null : HexTasks.TabOf(found);
        TerminalTab? tab = tag is null ? null : terminalPanel.Tabs.FirstOrDefault(each => Equals(each.Tag, tag));
        if (found is null || tab?.FocusedView is not { } view)
        {
            yield return McpToolResult.Error(found is null ? $"There's no task called {name}." : $"{name} hasn't run since Hex started, or its tab was closed.");
            yield break;
        }

        string state = tasks.Exits.TryGetValue(tag!, out int exit) ? (exit == 0 ? "It ended fine (exit 0)." : $"It failed (exit {exit}).") : "It's still going.";
        yield return McpToolResult.Text($"{found.Name}, {state}\n{McpTerminalText(view, Math.Clamp(arguments.Integer("lines") ?? 200, 1, 5000), scrollback: true)}");
    }
}
