using System.Text.Json.Nodes;

using Hex.Core;
using Hex.Dawn;
using Hex.Module.Agentic;

using Horizon.HIDL;
using Horizon.HIDL.Library;
using Horizon.HIDL.Runtime;

namespace Hex.Tests;

/// <summary>
/// Unit tests for modernised agent extensions (Claude Code 1.14.0, Codex 1.11.0, Antigravity 1.5.0,
/// Local Models 1.1.0) and the C# host APIs that support live streaming, session forking, quota parsing,
/// structured user questions, multi-folder workspaces, and subagent recognition.
/// </summary>
[Collection(Timed.NAME)]
public sealed class HexAgentModernisationTests : IDisposable
{
    private readonly string folder = Path.Combine(Path.GetTempPath(), "hex-modern-" + Guid.NewGuid().ToString("N")[..8]);

    public HexAgentModernisationTests() => Directory.CreateDirectory(folder);

    public void Dispose()
    {
        HexAgentProfiles.Forget("claude_code");
        HexAgentProfiles.Forget("codex");
        HexAgentProfiles.Forget("antigravity");
        HexAgentProfiles.Forget("local");
        try { Directory.Delete(folder, true); } catch (Exception) { }
    }

    private sealed record LoadedExtension(
        HIDLRuntime Runtime,
        ObjectValue Hex,
        Func<ObjectValue> CurrentRun,
        Dictionary<string, IRuntimeValue> Commands,
        Dictionary<string, string> Written,
        List<(string Agent, ObjectValue Limit)> AgentLimits);

    private LoadedExtension LoadCatalog(
        string id,
        Dictionary<string, IRuntimeValue>? settings = null,
        string[]? workspaces = null,
        Func<string, string[], string?>? programOutput = null) =>
        LoadExtension(Path.Combine(Catalog.Folder, id), id, settings, workspaces, programOutput);

    private LoadedExtension LoadLocalModels(
        Dictionary<string, IRuntimeValue>? settings = null,
        string[]? workspaces = null,
        Func<string, string[], string?>? programOutput = null) =>
        LoadExtension(Path.Combine(Path.GetDirectoryName(Catalog.Folder)!, "Hex.Dawn", "Assets", "hex", "extensions", "local_models"),
            "local", settings, workspaces, programOutput);

    private LoadedExtension LoadExtension(
        string extensionDir,
        string id,
        Dictionary<string, IRuntimeValue>? settings = null,
        string[]? workspaces = null,
        Func<string, string[], string?>? programOutput = null)
    {
        string[] folders = workspaces ?? [folder];
        ObjectValue? currentRun = null;
        var commands = new Dictionary<string, IRuntimeValue>(StringComparer.Ordinal);
        var written = new Dictionary<string, string>(StringComparer.Ordinal);
        var agentLimits = new List<(string Agent, ObjectValue Limit)>();
        HIDLRuntime runtime = null!;
        ObjectValue hex = default;

        hex = Natives.Object(
            ("agent", Natives.Action("agent", args =>
            {
                ObjectValue said = args.Object(0);
                currentRun = said.Properties.TryGetValue("run", out IRuntimeValue? running) ? (ObjectValue)running : null;
            })),
            ("agent_limit", Natives.Action("agent_limit", args =>
                agentLimits.Add((args.Text(0), args.Object(1))))),
            ("setting", Natives.Function("setting", args => settings?.GetValueOrDefault(args.Text(0)) ?? args.Text(0) switch
            {
                "budget" => new NumberValue(8000),
                "server" => new StringValue("hex"),
                "permission_mode" => new StringValue("acceptEdits"),
                "allowed_tools" => new StringValue("mcp__hex Read"),
                "sandbox" => id == "antigravity" ? Values.False : new StringValue("workspace-write"),
                "mode" => new StringValue("accept-edits"),
                "approval_policy" => new StringValue("auto"),
                "program" => new StringValue(id switch { "codex" => "codex", "antigravity" => "agy", _ => "claude" }),
                _ => new StringValue(string.Empty)
            })),
            ("workspace", Natives.Function("workspace", _ => Natives.List(folders))),
            ("executable", new StringValue(@"C:\Hex\Hex.exe")),
            ("temp", new StringValue(folder)),
            ("home", new StringValue(folder)),
            ("harness_rules", new StringValue(HexAgentProfiles.HARNESS_RULES)),
            ("harness_check", Natives.Function("harness_check", args =>
                HexHarnessGuard.ForCommand(args.Text(0, string.Empty), folders) is { } instead ? new StringValue(instead) : Values.Null)),
            ("exists", Natives.Function("exists", args => Values.Bool(File.Exists(args.Text(0)) || Directory.Exists(args.Text(0))))),
            ("read", Natives.Function("read", args => new StringValue(HexExtensions.ReadExtensionFile(args.Text(0))))),
            ("try_read", Natives.Function("try_read", args => HexExtensions.TryReadForExtension(() => HexExtensions.ReadExtensionFile(args.Text(0))))),
            ("write", Natives.Action("write", args => written[Path.GetFileName(args.Text(0))] = args.Text(1))),
            ("read_lines", Natives.Function("read_lines", args =>
            {
                var (lines, end) = HexExtensions.ReadLinesFrom(args.Text(0), (long)((NumberValue)args[1]).Value);
                return Natives.Object(("lines", new ListValue([.. lines.Select(line => (IRuntimeValue)new StringValue(line))])), ("end", new NumberValue(end)));
            })),
            ("json_parse", Natives.Function("json_parse", args => HexJson.Parse(args.Text(0)) ?? Values.Null)),
            ("json_set", Natives.Function("json_set", args =>
                HexExtensions.JsonSet(args.Text(0), [.. ((ListValue)args[1]).Items.Select(Values.Text)], args[2]) is { } why ? new StringValue(why) : Values.Null)),
            ("mcp_server", Natives.Function("mcp_server", args => Natives.Object(
                ("command", new StringValue(@"C:\Hex\Hex.exe")),
                ("args", Natives.List(["--mcp-connect", "--folder", folders.Length > 0 ? folders[0] : folder,
                    .. args.Has(0) && args[0] is ObjectValue chat ? new[] { "--agent-chat", Values.Text(chat.Properties["id"]) } : []]))))),
            ("program_output", Natives.Action("program_output", args =>
            {
                if (programOutput is null)
                    return;
                string program = args.Text(0);
                string[] programArgs = args[1] is ListValue list ? [.. list.Items.Select(Values.Text)] : [];
                if (programOutput(program, programArgs) is { } output)
                    runtime.Invoke(args.Callable(2), hex, new StringValue(output));
            })),
            ("command", Natives.Action("command", args => commands[args.Text(0)] = args.Callable(1))),
            ("say", Natives.Action("say", _ => { })),
            ("notify", Natives.Action("notify", _ => { })));

        runtime = new HIDLRuntime { BaseDirectory = extensionDir };
        runtime.UserScope.DeclareSystem("hex", hex);
        runtime.RunFile(Path.Combine(extensionDir, "extension.hor"));
        runtime.Invoke(runtime.UserScope.Variables["on_start"], hex);
        Assert.NotNull(currentRun);
        return new LoadedExtension(runtime, hex, () => currentRun!.Value, commands, written, agentLimits);
    }

    private static void Feed(LoadedExtension ext, ObjectValue chat, params string[] lines)
    {
        IRuntimeValue onEvent = ext.CurrentRun().Properties["on_event"];
        foreach (string line in lines)
            ext.Runtime.Invoke(onEvent, chat, HexJson.Parse(line)!);
    }

    private static string[] Arguments(LoadedExtension ext, ObjectValue chat, string prompt = "hi") =>
        [.. ((ListValue)ext.Runtime.Invoke(ext.CurrentRun().Properties["arguments"], new StringValue(prompt), chat)).Items.Select(Values.Text)];

    private static string MessageJson(LoadedExtension ext, ObjectValue chat, string text) =>
        HexJson.FromHidl(ext.Runtime.Invoke(ext.CurrentRun().Properties["message"], new StringValue(text), chat))!.ToJsonString();

    private static ObjectValue OptionById(ObjectValue run, string id) =>
        ((ListValue)run.Properties["options"]).Items
            .OfType<ObjectValue>()
            .Single(option => HexExtensions.Text(option, "id") == id);

    private static string[] ChoiceValues(ObjectValue option) =>
        [.. ((ListValue)option.Properties["choices"]).Items.Select(choice => HexExtensions.Text((ObjectValue)choice, "value") ?? string.Empty)];

    // --- Claude Code 1.14.0 ---

    [Fact]
    public void Claude_code_permission_modes_include_auto_and_dont_ask()
    {
        LoadedExtension ext = LoadCatalog("claude_code");
        var meta = (ObjectValue)ext.Runtime.UserScope.Variables["extension"];
        var settings = (ObjectValue)meta.Properties["settings"];
        var permissionSetting = (ObjectValue)settings.Properties["permission_mode"];
        string[] settingChoices = [.. ((ListValue)permissionSetting.Properties["choices"]).Items.Select(Values.Text)];
        string[] optionChoices = ChoiceValues(OptionById(ext.CurrentRun(), "permission_mode"));

        string[] expected = ["acceptEdits", "auto", "dontAsk", "default", "plan", "bypassPermissions"];
        foreach (string mode in expected)
        {
            Assert.Contains(mode, settingChoices);
            Assert.Contains(mode, optionChoices);
        }
    }

    [Fact]
    public void Claude_code_arguments_include_streaming_multi_folder_and_fork_session()
    {
        string folderA = Path.Combine(folder, "repo-a");
        string folderB = Path.Combine(folder, "repo-b");
        string folderC = Path.Combine(folder, "repo-c");
        LoadedExtension ext = LoadCatalog("claude_code", workspaces: [folderA, folderB, folderC]);
        var chat = new HexAgentChat(1, "claude_code") { ForkFrom = "parent-sess-99" };
        ObjectValue api = HexAgentChatApi.Of(chat, folderA);

        string[] args = Arguments(ext, api);
        Assert.Contains("--include-partial-messages", args);
        Assert.Contains("--forward-subagent-text", args);
        int addDir = Array.IndexOf(args, "--add-dir");
        Assert.True(addDir >= 0);
        Assert.Equal([folderB, folderC], args[(addDir + 1)..(addDir + 3)]);
        Assert.DoesNotContain(folderA, args[(addDir + 1)..(addDir + 3)]);
        Assert.Equal(["--resume", "parent-sess-99", "--fork-session"], args[^3..]);

        // Private worktrees do not add sibling workspace folders via --add-dir
        chat.LinkDraft = Guid.NewGuid();
        string[] privateArgs = Arguments(ext, HexAgentChatApi.Of(chat, folderA));
        Assert.DoesNotContain("--add-dir", privateArgs);
    }

    [Fact]
    public void Claude_code_user_message_emits_document_for_pdf_and_image_for_png()
    {
        string pdf = Path.Combine(folder, "spec.pdf");
        string png = Path.Combine(folder, "shot.png");
        File.WriteAllBytes(pdf, "%PDF-1.4\n"u8.ToArray());
        File.WriteAllBytes(png, [0x89, (byte)'P', (byte)'N', (byte)'G', 1, 2, 3]);

        LoadedExtension ext = LoadCatalog("claude_code");
        var chat = new HexAgentChat(1, "claude_code") { Attached = [pdf, png] };
        ObjectValue api = HexAgentChatApi.Of(chat, folder);

        JsonNode message = JsonNode.Parse(MessageJson(ext, api, "Review both attachments"))!;
        JsonArray content = message["message"]!["content"]!.AsArray();
        Assert.Equal(3, content.Count);
        Assert.Equal("document", content[0]!["type"]!.GetValue<string>());
        Assert.Equal("application/pdf", content[0]!["source"]!["media_type"]!.GetValue<string>());
        Assert.Equal("image", content[1]!["type"]!.GetValue<string>());
        Assert.Equal("image/png", content[1]!["source"]!["media_type"]!.GetValue<string>());
        Assert.Equal("text", content[2]!["type"]!.GetValue<string>());
    }

    [Fact]
    public void Claude_code_streams_text_and_thinking_deltas_without_duplicating_on_assistant_and_supports_non_streamed_assistant()
    {
        LoadedExtension ext = LoadCatalog("claude_code");
        var chat = new HexAgentChat(1, "claude_code");
        chat.Ask("explain");
        ObjectValue api = HexAgentChatApi.Of(chat, folder);

        Feed(ext, api,
            """{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"thinking_delta","thinking":"First "}}}""",
            """{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"thinking_delta","thinking":"thought."}}}""",
            """{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"Hello "}}}""",
            """{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"world"}}}""");

        Assert.Equal(["First thought."], chat.Entries.Where(e => e.Kind == HexAgentEntryKind.Thinking).Select(e => e.Text));
        Assert.Equal(["Hello world"], chat.Entries.Where(e => e.Kind == HexAgentEntryKind.Text).Select(e => e.Text));

        // Subsequent assistant message with the same content must not duplicate streamed text or thinking
        Feed(ext, api,
            """{"type":"assistant","message":{"content":[{"type":"thinking","thinking":"First thought."},{"type":"text","text":"Hello world"}]}}""");
        Assert.Equal(["First thought."], chat.Entries.Where(e => e.Kind == HexAgentEntryKind.Thinking).Select(e => e.Text));
        Assert.Equal(["Hello world"], chat.Entries.Where(e => e.Kind == HexAgentEntryKind.Text).Select(e => e.Text));

        // A later assistant message with no prior stream_event still emits both thinking and text
        Feed(ext, api,
            """{"type":"assistant","message":{"content":[{"type":"thinking","thinking":"Next thought"},{"type":"text","text":"Next reply"}]}}""");
        Assert.Equal(["First thought.", "Next thought"], chat.Entries.Where(e => e.Kind == HexAgentEntryKind.Thinking).Select(e => e.Text));
        Assert.Equal(["Hello world", "Next reply"], chat.Entries.Where(e => e.Kind == HexAgentEntryKind.Text).Select(e => e.Text));
    }

    [Fact]
    public void Claude_code_preserves_supported_effort_levels_and_reports_rate_limits_to_host()
    {
        LoadedExtension ext = LoadCatalog("claude_code");
        var chat = new HexAgentChat(1, "claude_code");
        chat.Ask("check");
        ObjectValue api = HexAgentChatApi.Of(chat, folder);

        Feed(ext, api,
            """{"type":"control_response","response":{"subtype":"success","request_id":"hex-init-1","response":{"models":[{"value":"opus","displayName":"Opus 5.5","description":"Top model","supportedEffortLevels":["low","medium","high","max"]}]}}}""",
            """{"type":"rate_limit_event","rate_limit_info":{"status":"allowed","resetsAt":1794933000,"rateLimitType":"five_hour","unifiedWindows":{"five_hour":{"utilization":0.6,"resetsAt":1794933000,"status":"allowed"},"seven_day":{"utilization":0.25,"resetsAt":1795341600,"status":"allowed"}}}}""");

        ObjectValue modelChoice = (ObjectValue)((ListValue)OptionById(ext.CurrentRun(), "model").Properties["choices"]).Items[0];
        string[] efforts = [.. ((ListValue)modelChoice.Properties["efforts"]).Items.Select(Values.Text)];
        Assert.Equal(["low", "medium", "high", "max"], efforts);

        Assert.Contains(ext.AgentLimits, entry => entry.Agent == "claude_code" && HexExtensions.Text(entry.Limit, "kind") == "five_hour");
        Assert.Contains(ext.AgentLimits, entry => entry.Agent == "claude_code" && HexExtensions.Text(entry.Limit, "kind") == "seven_day");
    }

    // --- Codex 1.11.0 ---

    [Fact]
    public void Codex_settings_and_fallback_models_include_modern_options()
    {
        LoadedExtension ext = LoadCatalog("codex");
        var meta = (ObjectValue)ext.Runtime.UserScope.Variables["extension"];
        var settings = (ObjectValue)meta.Properties["settings"];
        string[] effortChoices = [.. ((ListValue)((ObjectValue)settings.Properties["effort"]).Properties["choices"]).Items.Select(Values.Text)];
        Assert.Contains("ultra", effortChoices);
        Assert.True(settings.Properties.ContainsKey("approval_policy"));
        Assert.True(settings.Properties.ContainsKey("service_tier"));

        string[] models = ChoiceValues(OptionById(ext.CurrentRun(), "model"));
        Assert.Contains("gpt-6.2-sol", models);
        Assert.Contains("gpt-6.2-astra", models);
    }

    [Fact]
    public void Codex_streams_agent_message_and_reasoning_deltas_without_duplicating_on_completed()
    {
        LoadedExtension ext = LoadCatalog("codex");
        var chat = new HexAgentChat(1, "codex");
        chat.Ask("explain");
        ObjectValue api = HexAgentChatApi.Of(chat, folder);
        Arguments(ext, api);

        Feed(ext, api,
            """{"method":"item/reasoning/summaryTextDelta","params":{"itemId":"r1","delta":"Checking "}}""",
            """{"method":"item/reasoning/summaryTextDelta","params":{"itemId":"r1","delta":"index."}}""",
            """{"method":"item/agentMessage/delta","params":{"itemId":"a1","delta":"All "}}""",
            """{"method":"item/agentMessage/delta","params":{"itemId":"a1","delta":"good."}}""");

        Assert.Equal(["Checking index."], chat.Entries.Where(e => e.Kind == HexAgentEntryKind.Thinking).Select(e => e.Text));
        Assert.Equal(["All good."], chat.Entries.Where(e => e.Kind == HexAgentEntryKind.Text).Select(e => e.Text));

        Feed(ext, api,
            """{"method":"item/completed","params":{"item":{"type":"reasoning","id":"r1","summary":["Checking index."]}}}""",
            """{"method":"item/completed","params":{"item":{"type":"agentMessage","id":"a1","text":"All good."}}}""");

        Assert.Equal(["Checking index."], chat.Entries.Where(e => e.Kind == HexAgentEntryKind.Thinking).Select(e => e.Text));
        Assert.Equal(["All good."], chat.Entries.Where(e => e.Kind == HexAgentEntryKind.Text).Select(e => e.Text));
    }

    [Fact]
    public void Codex_request_user_input_creates_question_cards_and_writes_structured_answers()
    {
        LoadedExtension ext = LoadCatalog("codex");
        var chat = new HexAgentChat(1, "codex");
        chat.Ask("help");
        var written = new List<string>();
        ObjectValue api = HexAgentChatApi.Of(chat, folder,
            write: line => { written.Add(line); return true; },
            call: (function, args) => { ext.Runtime.Invoke(function, args); return true; });
        Arguments(ext, api);

        Feed(ext, api,
            """{"method":"item/tool/requestUserInput","id":42,"params":{"questions":[{"id":"q_mode","header":"Mode","question":"Which mode?","options":[{"label":"Fast (Recommended)"},{"label":"Safe"}]},{"id":"q_tests","header":"Tests","question":"Run tests?","options":[{"label":"Yes"},{"label":"No"}]}]}}""");

        HexAgentEntry[] cards = [.. chat.Pending];
        Assert.Equal(2, cards.Length);
        Assert.All(cards, card => Assert.Equal(HexAgentEntryKind.Question, card.Kind));
        Assert.Equal(0, cards[0].Recommended);

        Assert.True(chat.Reply(cards[0], "Safe"));
        Assert.Empty(written);
        Assert.True(chat.Reply(cards[1], "Yes"));

        JsonNode reply = JsonNode.Parse(Assert.Single(written))!;
        Assert.Equal(42, reply["id"]!.GetValue<int>());
        Assert.Equal("Safe", reply["result"]!["answers"]!["q_mode"]!["answers"]![0]!.GetValue<string>());
        Assert.Equal("Yes", reply["result"]!["answers"]!["q_tests"]!["answers"]![0]!.GetValue<string>());
    }

    [Fact]
    public void Codex_ask_approval_policy_prompts_for_commands_while_auto_declining_workspace_reads()
    {
        LoadedExtension ext = LoadCatalog("codex", settings: new Dictionary<string, IRuntimeValue>
        {
            ["approval_policy"] = new StringValue("ask")
        });
        var chat = new HexAgentChat(1, "codex");
        chat.Ask("run");
        var written = new List<string>();
        ObjectValue api = HexAgentChatApi.Of(chat, folder,
            write: line => { written.Add(line); return true; },
            call: (function, args) => { ext.Runtime.Invoke(function, args); return true; });
        Arguments(ext, api);

        // Workspace shell reads are still declined immediately without prompting the user
        Feed(ext, api,
            """{"method":"item/commandExecution/requestApproval","id":10,"params":{"command":"\"C:\\\\Windows\\\\powershell.exe\" -Command 'grep -rn foo .'"}}""");
        Assert.Empty(chat.Pending);
        Assert.Contains(written, line => line.Contains("\"id\":10", StringComparison.Ordinal) && line.Contains("\"decline\"", StringComparison.Ordinal));

        // Normal commands open an approval card when approval_policy is "ask"
        Feed(ext, api,
            """{"method":"item/commandExecution/requestApproval","id":11,"params":{"command":"\"C:\\\\Windows\\\\powershell.exe\" -Command 'dotnet test'"}}""");
        HexAgentEntry approval = Assert.Single(chat.Pending);
        Assert.Equal(HexAgentEntryKind.Approval, approval.Kind);
        Assert.DoesNotContain(written, line => line.Contains("\"id\":11", StringComparison.Ordinal));

        Assert.True(chat.Decide(approval, true));
        Assert.Contains(written, line => line.Contains("\"id\":11", StringComparison.Ordinal) && line.Contains("\"accept\"", StringComparison.Ordinal));
    }

    [Fact]
    public void Codex_handles_collab_subagents_thread_fork_multi_folder_writable_roots_and_rate_limits()
    {
        string folderA = Path.Combine(folder, "a");
        string folderB = Path.Combine(folder, "b");
        LoadedExtension ext = LoadCatalog("codex", workspaces: [folderA, folderB]);
        var chat = new HexAgentChat(1, "codex") { ForkFrom = "thread-parent" };
        chat.Ask("work");
        var written = new List<string>();
        ObjectValue api = HexAgentChatApi.Of(chat, folderA, write: line => { written.Add(line); return true; });

        Arguments(ext, api);
        string opening = MessageJson(ext, api, "work");
        Assert.Contains("\"method\":\"thread/fork\"", opening);
        Assert.Contains("\"threadId\":\"thread-parent\"", opening);
        Assert.Contains("\"method\":\"account/rateLimits/read\"", opening);

        // Thread ready triggers turn/start with multi-folder writableRoots
        Feed(ext, api,
            """{"id":2,"result":{"thread":{"id":"thread-child"}}}""",
            """{"id":7,"result":{"rateLimits":{"primary":{"usedPercent":40,"windowDurationMins":300,"resetsAt":1795000000},"secondary":{"usedPercent":20,"windowDurationMins":10080,"resetsAt":1795500000}}}}""",
            """{"method":"item/started","params":{"item":{"type":"collabAgentToolCall","id":"sub-1","tool":"spawn_agent","prompt":"Inspect tests","model":"gpt-6.2-sol"}}}""",
            """{"method":"item/started","params":{"item":{"type":"subAgentActivity","id":"act-1","agentThreadId":"sub-1","kind":"read","agentPath":"Hex.Tests"}}}""",
            """{"method":"item/completed","params":{"item":{"type":"collabAgentToolCall","id":"sub-1","status":"completed","result":"All passed"}}}""");

        string turnStart = Assert.Single(written, line => line.Contains("\"method\":\"turn/start\"", StringComparison.Ordinal));
        JsonNode turnNode = JsonNode.Parse(turnStart)!;
        Assert.Equal("workspaceWrite", turnNode["params"]!["sandboxPolicy"]!["type"]!.GetValue<string>());
        string[] roots = [.. turnNode["params"]!["sandboxPolicy"]!["writableRoots"]!.AsArray().Select(n => n!.GetValue<string>())];
        Assert.Equal([folderA, folderB], roots);

        Assert.Contains(ext.AgentLimits, entry => entry.Agent == "codex" && HexExtensions.Text(entry.Limit, "kind") == "five_hour");
        Assert.Contains(ext.AgentLimits, entry => entry.Agent == "codex" && HexExtensions.Text(entry.Limit, "kind") == "seven_day");

        HexAgentEntry subagent = Assert.Single(chat.Entries, e => e.Kind == HexAgentEntryKind.Tool);
        Assert.Equal("collab_agent", subagent.ToolName);
        Assert.Equal(1, subagent.Steps);
        Assert.Equal("read Hex.Tests", subagent.Progress);
        Assert.Equal(HexAgentToolState.Done, subagent.State);
    }

    // --- Antigravity 1.5.0 ---

    [Fact]
    public void Antigravity_fallback_models_and_arguments_support_effort_sandbox_and_add_dir()
    {
        string folderA = Path.Combine(folder, "ws-a");
        string folderB = Path.Combine(folder, "ws-b");
        LoadedExtension ext = LoadCatalog("antigravity",
            settings: new Dictionary<string, IRuntimeValue>
            {
                ["effort"] = new StringValue("high"),
                ["sandbox"] = Values.True,
                ["mode"] = new StringValue("accept-edits"),
                ["server"] = new StringValue("hex")
            },
            workspaces: [folderA, folderB]);

        var meta = (ObjectValue)ext.Runtime.UserScope.Variables["extension"];
        var settings = (ObjectValue)meta.Properties["settings"];
        Assert.True(settings.Properties.ContainsKey("effort"));
        Assert.True(settings.Properties.ContainsKey("sandbox"));

        string[] models = ChoiceValues(OptionById(ext.CurrentRun(), "model"));
        Assert.Contains("gemini-4-neon-high", models);
        Assert.Contains("gemini-4-carbon-high", models);
        Assert.Contains("gemini-4-hydrogen-high", models);
        Assert.Contains("gemini-pro-orchestrator-neon", models);
        Assert.Contains("claude-opus-5-5-high", models);
        Assert.Contains("claude-sonnet-5-5-high", models);

        var chat = new HexAgentChat(1, "antigravity");
        string[] args = Arguments(ext, HexAgentChatApi.Of(chat, folderA), "go");
        Assert.Equal("high", args[Array.IndexOf(args, "--effort") + 1]);
        Assert.Contains("--sandbox", args);
        Assert.Equal(folderB, args[Array.IndexOf(args, "--add-dir") + 1]);

        // --sandbox is omitted when mode is "anything"
        chat.Options["mode"] = "anything";
        string[] anythingArgs = Arguments(ext, HexAgentChatApi.Of(chat, folderA), "go");
        Assert.DoesNotContain("--sandbox", anythingArgs);
        Assert.Contains("--dangerously-skip-permissions", anythingArgs);
    }

    [Fact]
    public void Antigravity_streams_agent_response_and_thinking_deltas_live_before_done()
    {
        LoadedExtension ext = LoadCatalog("antigravity");
        var chat = new HexAgentChat(1, "antigravity");
        chat.Ask("stream it");
        ObjectValue api = HexAgentChatApi.Of(chat, folder);
        Arguments(ext, api, "stream it");

        Feed(ext, api,
            """{"event":"step_update","step_update":{"step_index":1,"state":"ACTIVE","step_type":"thinking","thinking_delta":"Planning "}}""",
            """{"event":"step_update","step_update":{"step_index":1,"state":"DONE","step_type":"thinking","thinking_delta":"steps."}}""",
            """{"event":"step_update","step_update":{"step_index":2,"state":"ACTIVE","step_type":"agent_response","text_delta":"Streaming "}}""");

        // Text and thinking are already visible before DONE arrives
        Assert.Equal(["Planning steps."], chat.Entries.Where(e => e.Kind == HexAgentEntryKind.Thinking).Select(e => e.Text));
        Assert.Equal(["Streaming "], chat.Entries.Where(e => e.Kind == HexAgentEntryKind.Text).Select(e => e.Text));

        Feed(ext, api,
            """{"event":"step_update","step_update":{"step_index":2,"state":"DONE","step_type":"agent_response","text_delta":"live."}}""",
            """{"event":"result","result":{"conversation_id":"c1","status":"SUCCESS","response":"Streaming live.","num_turns":1}}""");

        Assert.Equal(["Streaming live."], chat.Entries.Where(e => e.Kind == HexAgentEntryKind.Text).Select(e => e.Text));
    }

    [Fact]
    public void Antigravity_update_steps_populates_plan_and_checklist_note_without_tool_row()
    {
        LoadedExtension ext = LoadCatalog("antigravity");
        var chat = new HexAgentChat(1, "antigravity");
        chat.Ask("plan it");
        ObjectValue api = HexAgentChatApi.Of(chat, folder);

        Feed(ext, api,
            """{"event":"step_update","step_update":{"step_index":1,"state":"ACTIVE","step_type":"tool","tool_name":"update_steps","tool_info":{"name":"update_steps","parameters":{"steps":[{"title":"Inspect","status":"done"}]}}}}""",
            """{"event":"step_update","step_update":{"step_index":1,"state":"DONE","step_type":"tool","tool_name":"update_steps","tool_info":{"name":"update_steps","parameters":{"steps":[{"title":"Inspect","status":"done"},{"title":"Edit","status":"in_progress"},{"title":"Verify","status":"pending"}]}}}}""");

        Assert.DoesNotContain(chat.Entries, e => e.Kind == HexAgentEntryKind.Tool);
        Assert.Contains(chat.Entries, e => e.Kind == HexAgentEntryKind.Note && e.Text == "[x] Inspect\n[~] Edit\n[ ] Verify");
        Assert.NotNull(chat.Plan);
        Assert.Equal(
            [("Inspect", HexPlanState.Done), ("Edit", HexPlanState.Doing), ("Verify", HexPlanState.Pending)],
            chat.Plan!.Items.Select(item => (item.Text, item.State)));
    }

    [Fact]
    public void Antigravity_usage_reports_quota_buckets_and_handles_iso_and_epoch_resets()
    {
        const string usageJson =
            """{"groups":[{"id":"gemini-5h","remaining_fraction":0.7,"reset_time":"2026-12-03T12:00:00Z"},{"id":"gemini-weekly","remaining_fraction":0.5,"reset_time":"1970-01-01T00:00:00Z"},{"id":"3p-5h","remaining_fraction":0.2,"reset_time":"2026-12-03T14:00:00Z"},{"id":"3p-weekly","remaining_fraction":0.05,"reset_time":"2026-12-08T00:00:00Z"}]}""";

        LoadedExtension ext = LoadCatalog("antigravity", programOutput: (_, args) =>
            args.Length > 0 && args[0] == "usage" ? usageJson : null);

        // Proactive agy usage --json at startup published all 4 buckets to hex.agent_limit
        string[] publishedKinds = [.. ext.AgentLimits.Where(e => e.Agent == "antigravity").Select(e => HexExtensions.Text(e.Limit, "kind")!)];
        Assert.Equal(["five_hour", "seven_day", "claude_five_hour", "claude_seven_day"], publishedKinds);

        // command_result (usage) also updates chat.Limits with parsed ISO-8601 and null for epoch zero
        var chat = new HexAgentChat(1, "antigravity");
        chat.Ask("/usage");
        Feed(ext, HexAgentChatApi.Of(chat, folder),
            $$$"""{"event":"command_result","command":{"name":"usage","data":{{{usageJson}}}}}""");

        Assert.Equal(new DateTimeOffset(2026, 12, 3, 12, 0, 0, TimeSpan.Zero), chat.Limits["five_hour"].Resets);
        Assert.Equal(0.3, chat.Limits["five_hour"].Used, 3);
        Assert.Null(chat.Limits["seven_day"].Resets);
        Assert.Equal(0.8, chat.Limits["claude_five_hour"].Used, 3);
        Assert.Equal(HexAgentLimitState.Warning, chat.Limits["claude_seven_day"].State);
    }

    [Fact]
    public void Antigravity_teach_command_writes_hex_tools_block_into_agents_md()
    {
        LoadedExtension ext = LoadCatalog("antigravity");
        Assert.True(ext.Commands.TryGetValue("Teach Antigravity the Hex tools", out IRuntimeValue? teach));
        ext.Runtime.Invoke(teach!, ext.Hex);

        Assert.True(ext.Written.TryGetValue("AGENTS.md", out string? written));
        Assert.Contains("<!-- hex tools -->", written);
        Assert.Contains("<!-- /hex tools -->", written);
    }

    // --- Local Models 1.1.0 ---

    [Fact]
    public void Local_models_registers_compact_forwards_plan_events_and_passes_multiple_folders()
    {
        string folderA = Path.Combine(folder, "local-a");
        string folderB = Path.Combine(folder, "local-b");
        LoadedExtension ext = LoadLocalModels(workspaces: [folderA, folderB]);

        ObjectValue run = ext.CurrentRun();
        Assert.Equal("/compact", Values.Text(run.Properties["compact"]));
        string[] commandNames = [.. ((ListValue)run.Properties["commands"]).Items.Select(cmd => HexExtensions.Text((ObjectValue)cmd, "name")!)];
        Assert.Contains("compact", commandNames);

        var chat = new HexAgentChat(2, "local");
        chat.Ask("work");
        ObjectValue api = HexAgentChatApi.Of(chat, folderA);

        string[] args = Arguments(ext, api, "work");
        var passedFolders = new List<string>();
        for (int i = 0; i < args.Length - 1; i++)
        {
            if (args[i] == "--folder")
                passedFolders.Add(args[i + 1]);
        }
        Assert.Equal([folderA, folderB], passedFolders);

        Feed(ext, api,
            """{"type":"plan","steps":[{"text":"Inspect","status":"completed"},{"text":"Build","status":"in_progress"}]}""");
        Assert.NotNull(chat.Plan);
        Assert.Equal([("Inspect", HexPlanState.Done), ("Build", HexPlanState.Doing)],
            chat.Plan!.Items.Select(item => (item.Text, item.State)));
    }

    // --- C# Host ---

    [Fact]
    public void ParseLimit_handles_iso8601_epoch_zero_and_unix_timestamps()
    {
        HexAgentLimit iso = HexAgentChatApi.ParseLimit(Natives.Object(
            ("kind", new StringValue("five_hour")),
            ("status", new StringValue("allowed")),
            ("used", new NumberValue(0.4f)),
            ("resets", new StringValue("2026-12-03T12:30:00Z"))));
        Assert.Equal(new DateTimeOffset(2026, 12, 3, 12, 30, 0, TimeSpan.Zero), iso.Resets);

        HexAgentLimit epochZero = HexAgentChatApi.ParseLimit(Natives.Object(
            ("kind", new StringValue("seven_day")),
            ("status", new StringValue("allowed")),
            ("used", new NumberValue(0.2f)),
            ("resets", new StringValue("1970-01-01T00:00:00Z"))));
        Assert.Null(epochZero.Resets);

        HexAgentLimit unix = HexAgentChatApi.ParseLimit(Natives.Object(
            ("kind", new StringValue("five_hour")),
            ("status", new StringValue("allowed_warning")),
            ("used", new NumberValue(0.92f)),
            ("resets", new NumberValue(1700000000f))));
        Assert.Equal(DateTimeOffset.FromUnixTimeSeconds((long)1700000000f), unix.Resets);
    }

    [Fact]
    public void ChatApi_invokes_question_asked_callback_when_question_is_called()
    {
        var chat = new HexAgentChat(1, "codex");
        int askedCount = 0;
        ObjectValue api = HexAgentChatApi.Of(chat, folder, questionAsked: () => askedCount++);

        var runtime = new HIDLRuntime();
        runtime.Invoke(api.Properties["question"], new StringValue("Continue?"), Natives.List(["Yes", "No"]), new NumberValue(0), new NumberValue(60));

        Assert.Equal(1, askedCount);
        HexAgentEntry card = Assert.Single(chat.Pending);
        Assert.Equal(HexAgentEntryKind.Question, card.Kind);
    }

    [Fact]
    public void Chat_fork_from_is_exposed_by_api_and_cleared_when_session_is_set()
    {
        var chat = new HexAgentChat(1, "claude_code") { ForkFrom = "parent-123" };
        ObjectValue api = HexAgentChatApi.Of(chat, folder);
        var runtime = new HIDLRuntime();

        Assert.Equal("parent-123", Values.Text(runtime.Invoke(api.Properties["fork_from"])));

        runtime.Invoke(api.Properties["session"], new StringValue("child-456"));
        Assert.Equal("child-456", chat.Session);
        Assert.Null(chat.ForkFrom);
        Assert.Equal(Values.Null, runtime.Invoke(api.Properties["fork_from"]));
    }

    [Fact]
    public void AgentRows_recognizes_modern_subagent_tool_names()
    {
        string[] subagentTools = ["invoke_subagent", "run_workflow", "swarm", "collab_agent", "spawn_agent"];
        foreach (string tool in subagentTools)
        {
            var entry = new HexAgentEntry(HexAgentEntryKind.Tool, tool)
            {
                ToolName = tool,
                Input = """{"Role":"Worker","Prompt":"Check files"}"""
            };
            Assert.True(HexAgentRows.IsSubagent(entry), tool);
            Assert.Equal(("Subagent · Worker", "Check files"), HexAgentRows.SubagentOf(entry));
        }

        var ordinary = new HexAgentEntry(HexAgentEntryKind.Tool, "Read") { ToolName = "Read", Input = "{}" };
        Assert.False(HexAgentRows.IsSubagent(ordinary));
        Assert.Null(HexAgentRows.SubagentOf(ordinary));
    }

    [Fact]
    public void AgentLimits_names_and_orders_claude_windows()
    {
        Assert.Equal("Claude/GPT session limit", HexAgentLimits.KindName("claude_five_hour"));
        Assert.Equal("Claude/GPT weekly limit", HexAgentLimits.KindName("claude_seven_day"));
        Assert.Equal(4, HexAgentLimits.Order("claude_five_hour"));
        Assert.Equal(5, HexAgentLimits.Order("claude_seven_day"));
        Assert.True(HexAgentLimits.Order("seven_day") < HexAgentLimits.Order("claude_five_hour"));
        Assert.True(HexAgentLimits.Order("claude_seven_day") < HexAgentLimits.Order("custom_window"));
    }
}
