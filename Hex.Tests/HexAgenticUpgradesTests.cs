using System.Diagnostics;
using System.Text.Json.Nodes;

using Hex.Core;
using Hex.Core.Git;
using Hex.Dawn;
using Hex.Module.Agentic;

using Horizon.Graphics;
using Horizon.Input;

namespace Hex.Tests;

[Trait("Category", "Integration")]
public sealed class HexAgenticUpgradesTests : IDisposable
{
    private readonly string tempFolder = Path.Combine(Path.GetTempPath(), "hex-agentic-upgrades-" + Guid.NewGuid().ToString("N")[..8]);

    public HexAgenticUpgradesTests() => Directory.CreateDirectory(tempFolder);

    public void Dispose()
    {
        try { Directory.Delete(tempFolder, recursive: true); } catch (Exception) { }
    }

    [Fact]
    public void McpBridge_ResolveChatTag_prefers_env_identity_and_encodes_session_uuid()
    {
        // Stale --agent-chat 17 from shared .agents/mcp_config.json must be overridden by per-process env vars.
        string? tag = McpBridge.ResolveChatTag(
            ["--mcp-connect", "--folder", "C:/repo", "--agent-chat", "17"],
            name => name switch
            {
                McpBridge.AGENT_CHAT_ENV => "1",
                McpBridge.AGENT_SESSION_ENV => "abcdef0123456789abcdef0123456789",
                _ => null
            });
        Assert.Equal("1:abcdef0123456789abcdef0123456789", tag);

        // Falls back cleanly to --agent-chat when env vars are absent.
        string? fallback = McpBridge.ResolveChatTag(
            ["--mcp-connect", "--agent-chat", "5"],
            _ => null);
        Assert.Equal("5", fallback);

        // Session key alone without numeric ID still encodes as key:<guid>.
        string? keyOnly = McpBridge.ResolveChatTag(
            ["--mcp"],
            name => name == McpBridge.AGENT_SESSION_ENV ? "fedcba9876543210" : null);
        Assert.Equal("key:fedcba9876543210", keyOnly);
    }

    [Fact]
    public void PlanPrompt_strips_duplicate_plan_banners_before_prepending()
    {
        var chat = new HexAgentChat(1, "antigravity");
        chat.SetPlan(new HexAgentPlan("Work", [new HexPlanItem("Build and test", HexPlanState.Doing, "s1")]));

        string first = AgenticController.PlanPrompt(chat, "Continue work");
        string second = AgenticController.PlanPrompt(chat, first);
        string third = AgenticController.PlanPrompt(chat, second);

        Assert.Equal(first, second);
        Assert.Equal(first, third);
        Assert.EndsWith("Continue work", third, StringComparison.Ordinal);
        Assert.Equal(1, third.Split("[Your Plan tab:", StringSplitOptions.None).Length - 1);
    }

    [Fact]
    public void HexAgentChat_ClassifyError_and_Error_recording_cover_all_categories()
    {
        Assert.Equal(HexAgentErrorKind.RateLimit, HexAgentChat.ClassifyError("HTTP 429 RESOURCE_EXHAUSTED quota exceeded"));
        Assert.Equal(HexAgentErrorKind.ContextOverflow, HexAgentChat.ClassifyError("maximum context length exceeded"));
        Assert.Equal(HexAgentErrorKind.InvalidPayload, HexAgentChat.ClassifyError("INVALID_ARGUMENT (code 400): Request contains an invalid argument."));
        Assert.Equal(HexAgentErrorKind.AuthExpired, HexAgentChat.ClassifyError("401 Unauthorized: please sign in"));
        Assert.Equal(HexAgentErrorKind.ToolTimeout, HexAgentChat.ClassifyError("Antigravity reached its print_timeout before finishing."));
        Assert.Equal(HexAgentErrorKind.ProcessCrash, HexAgentChat.ClassifyError("Process exited with code -1073741819"));
        Assert.Equal(HexAgentErrorKind.Unknown, HexAgentChat.ClassifyError("something unexpected"));
        Assert.Equal(HexAgentErrorKind.None, HexAgentChat.ClassifyError(""));

        var chat = new HexAgentChat(2, "antigravity");
        chat.Error("INVALID_ARGUMENT (code 400): bad request");
        Assert.Equal(HexAgentErrorKind.InvalidPayload, chat.LastErrorKind);
        Assert.NotNull(HexAgentChat.RecoveryHint(chat.LastErrorKind));

        // Asking a new turn resets LastErrorKind cleanly.
        chat.Ask("Retry cleanly");
        Assert.Equal(HexAgentErrorKind.None, chat.LastErrorKind);
        Assert.Null(chat.LastErrorText);
    }

    [Fact]
    public void HexAgentPlan_MatchesClaim_and_ClaimsOverlap_handle_exact_directory_and_glob_patterns()
    {
        Assert.True(HexAgentPlan.MatchesClaim("Hex.Core/Link/HexLinkData.cs", "Hex.Core/Link/**"));
        Assert.True(HexAgentPlan.MatchesClaim("./Hex.Core\\Link\\HexLinkData.cs", "Hex.Core/Link/"));
        Assert.True(HexAgentPlan.MatchesClaim("Hex.Tests/HexLinkAuditFixesTests.cs", "Hex.Tests/*Link*"));
        Assert.False(HexAgentPlan.MatchesClaim("Hex.Core/Photos/PhotoWic.cs", "Hex.Core/Link/**"));

        Assert.True(HexAgentPlan.ClaimsOverlap("Hex.Modules/Hex.Module.Link/**", "Hex.Modules/Hex.Module.Link/DawnScene.Link.cs"));
        Assert.True(HexAgentPlan.ClaimsOverlap("Hex.Modules/Hex.Module.Link/Core/**", "Hex.Modules/Hex.Module.Link/**"));
        Assert.False(HexAgentPlan.ClaimsOverlap("Hex.Modules/Hex.Module.Link/**", "Hex.Modules/Hex.Module.Photos/**"));
    }

    [Fact]
    public void ApplyBatchEdits_applies_multiple_hunks_atomically_and_rolls_back_on_failure()
    {
        const string original = "line 1: alpha\nline 2: beta\nline 3: gamma\n";

        string? err = DawnScene.ApplyBatchEdits(
            original,
            [
                ("alpha", "ALPHA", false),
                ("gamma", "GAMMA", false)
            ],
            out string updated,
            out int totalCount,
            out int firstLine);

        Assert.Null(err);
        Assert.Equal(2, totalCount);
        Assert.Equal(1, firstLine);
        Assert.Equal("line 1: ALPHA\nline 2: beta\nline 3: GAMMA\n", updated);

        // If the second edit fails, nothing changes (original text preserved).
        string? failErr = DawnScene.ApplyBatchEdits(
            original,
            [
                ("alpha", "ALPHA", false),
                ("does-not-exist", "NOPE", false)
            ],
            out string rolledBack,
            out int failCount,
            out _);

        Assert.NotNull(failErr);
        Assert.Contains("edit #2 failed", failErr, StringComparison.Ordinal);
        Assert.Equal(original, rolledBack);
        Assert.Equal(0, failCount);
    }

    [Fact]
    public void ReadBatch_reads_multiple_files_and_symbols_within_shared_budget()
    {
        File.WriteAllText(Path.Combine(tempFolder, "One.cs"), "public class One { public int Alpha() => 1; }\n");
        File.WriteAllText(Path.Combine(tempFolder, "Two.cs"), "public class Two { public int Beta() => 2; }\n");

        var index = new HexCodeIndex(() => [tempFolder], null);
        var args = new JsonObject
        {
            ["items"] = new JsonArray(
                new JsonObject { ["path"] = "One.cs", ["symbol"] = "Alpha" },
                new JsonObject { ["path"] = "Two.cs", ["start_line"] = 1, ["end_line"] = 1 })
        };

        HexAnswer answer = DawnScene.ReadBatch(index, args, 4000);
        Assert.False(answer.Failed);
        Assert.Contains("Alpha", answer.Text, StringComparison.Ordinal);
        Assert.Contains("Beta", answer.Text, StringComparison.Ordinal);
        Assert.Contains("---", answer.Text, StringComparison.Ordinal);
    }

    [Fact]
    public async Task McpServer_toolsets_filter_tools_emit_list_changed_and_send_progress()
    {
        var fakeTools = new FakeMcpTools([
            new McpTool("hex_read", "Read", "Read", McpSchema.Empty(), ReadOnly: true),
            new McpTool("hex_toolsets", "Toolsets", "Toolsets", McpSchema.Empty()),
            new McpTool("hex_dev_restart", "Restart", "Restart", McpSchema.Empty()),
            new McpTool("hex_game_play", "Play", "Play", McpSchema.Empty())
        ]);

        var notifications = new List<JsonNode>();
        var server = new McpServer(fakeTools, "hex", "4.0.0")
        {
            Notify = notifications.Add
        };

        // Initialize advertises tools.listChanged = true.
        JsonNode? initResp = await server.Handle(new JsonObject
        {
            ["jsonrpc"] = "2.0",
            ["id"] = 1,
            ["method"] = "initialize",
            ["params"] = new JsonObject { ["protocolVersion"] = McpProtocol.Latest }
        });
        Assert.True(initResp?["result"]?["capabilities"]?["tools"]?["listChanged"]?.GetValue<bool>());

        // Restricting to ["core"] hides hex_dev_restart and hex_game_play, emits list_changed, and blocks calling them.
        server.SetEnabledGroups(["core"], notify: true);
        Assert.Contains(notifications, n => n["method"]?.GetValue<string>() == "notifications/tools/list_changed");

        JsonNode? listResp = await server.Handle(new JsonObject
        {
            ["jsonrpc"] = "2.0",
            ["id"] = 2,
            ["method"] = "tools/list"
        });
        string[] names = [.. (listResp?["result"]?["tools"] as JsonArray ?? []).Select(t => t?["name"]?.GetValue<string>() ?? "")];
        Assert.Contains("hex_read", names);
        Assert.Contains("hex_toolsets", names);
        Assert.DoesNotContain("hex_dev_restart", names);
        Assert.DoesNotContain("hex_game_play", names);

        JsonNode? blockedCall = await server.Handle(new JsonObject
        {
            ["jsonrpc"] = "2.0",
            ["id"] = 3,
            ["method"] = "tools/call",
            ["params"] = new JsonObject { ["name"] = "hex_dev_restart", ["arguments"] = new JsonObject() }
        });
        Assert.True(blockedCall?["result"]?["isError"]?.GetValue<bool>());

        // Progress notifications emit when _meta.progressToken is supplied.
        fakeTools.OnCall = (_, _) =>
        {
            McpServer.Current.Value?.SendProgress(1, 2, "halfway");
            return Task.FromResult(McpToolResult.Text("ok"));
        };
        await server.Handle(new JsonObject
        {
            ["jsonrpc"] = "2.0",
            ["id"] = 4,
            ["method"] = "tools/call",
            ["params"] = new JsonObject
            {
                ["name"] = "hex_read",
                ["arguments"] = new JsonObject(),
                ["_meta"] = new JsonObject { ["progressToken"] = "tok-9" }
            }
        });
        Assert.Contains(notifications, n => n["method"]?.GetValue<string>() == "notifications/progress"
            && n["params"]?["progressToken"]?.GetValue<string>() == "tok-9"
            && n["params"]?["message"]?.GetValue<string>() == "halfway");
    }

    [Fact]
    public void ApplyPermissionPreset_translates_portably_across_all_four_providers()
    {
        var claude = new HexAgentChat(1, "claude_code");
        AgenticController.ApplyPermissionPreset("claude_code", "read_only", claude);
        Assert.Equal("plan", claude.Options["permission_mode"]);

        var agy = new HexAgentChat(2, "antigravity");
        AgenticController.ApplyPermissionPreset("antigravity", "full_shell", agy);
        Assert.Equal("anything", agy.Options["mode"]);
        Assert.Contains("command(*)", agy.Options[AgenticController.ALLOW], StringComparison.Ordinal);

        var codex = new HexAgentChat(3, "codex");
        AgenticController.ApplyPermissionPreset("codex", "workspace_edit", codex);
        Assert.Equal("workspace-write", codex.Options["sandbox"]);
        Assert.Equal("auto", codex.Options["approval_policy"]);

        var local = new HexAgentChat(4, "local");
        AgenticController.ApplyPermissionPreset("local", "read_only", local);
        Assert.Equal("minimal", local.Options["profile"]);
        Assert.Equal("ask", local.Options["approvals"]);
    }

    // Hex's own build, test and restart tools are only in a Debug build of it
#if DEBUG
    [Fact]
    public void CheckRestartSafety_refuses_while_other_chats_running_unless_forced_and_FormatDevTestOutput_captures_xunit_fails()
    {
        (int Id, string Name)[] running = [(9, "Fix Link Module"), (10, "Fix LocalAi Module")];
        string? refused = DawnScene.CheckRestartSafety(running, force: false);
        Assert.NotNull(refused);
        Assert.Contains("#9", refused, StringComparison.Ordinal);
        Assert.Contains("#10", refused, StringComparison.Ordinal);
        Assert.Null(DawnScene.CheckRestartSafety(running, force: true));
        Assert.Null(DawnScene.CheckRestartSafety([], force: false));

        string xunitLog = """
            [xUnit.net 00:00:01.00]     Hex.Tests.SampleTests.FailsCleanly [FAIL]
            [xUnit.net 00:00:01.00]       Assert.Equal() Failure
            [xUnit.net 00:00:01.00]       Expected: 1
            [xUnit.net 00:00:01.00]       Actual:   2
            Failed!  - Failed:     1, Passed:     5, Skipped:     0, Total:     6
            """;
        McpToolResult formatted = DawnScene.FormatDevTestOutput(1, xunitLog, tempFolder);
        Assert.True(formatted.IsError);
        string text = formatted.AllText();
        Assert.Contains("Hex.Tests.SampleTests.FailsCleanly [FAIL]", text, StringComparison.Ordinal);
        Assert.Contains("Expected: 1", text, StringComparison.Ordinal);
        Assert.Contains("Actual:   2", text, StringComparison.Ordinal);
    }
#endif

    [Fact]
    public void BuildGameInputEvents_parses_key_tap_text_click_and_scroll()
    {
        InputEvent[]? tap = HorizonPreviewController.BuildGameInputEvents("key_tap", new JsonObject { ["key"] = "Space" }, out string? err1);
        Assert.Null(err1);
        Assert.NotNull(tap);
        Assert.Equal(2, tap.Length);
        Assert.Equal(InputEventKind.KeyDown, tap[0].Kind);
        Assert.Equal(InputEventKind.KeyUp, tap[1].Kind);
        Assert.Equal(Key.Space, tap[0].Key);

        InputEvent[]? click = HorizonPreviewController.BuildGameInputEvents("click", new JsonObject { ["x"] = 120, ["y"] = 80, ["button"] = "right" }, out string? err2);
        Assert.Null(err2);
        Assert.NotNull(click);
        Assert.Equal(3, click.Length);
        Assert.Equal(InputEventKind.PointerMove, click[0].Kind);
        Assert.Equal(InputEventKind.PointerDown, click[1].Kind);
        Assert.Equal(MouseButton.Right, click[1].Button);
        Assert.Equal(InputEventKind.PointerUp, click[2].Kind);

        InputEvent[]? invalid = HorizonPreviewController.BuildGameInputEvents("key_down", new JsonObject { ["key"] = "NotARealKey" }, out string? err3);
        Assert.Null(invalid);
        Assert.NotNull(err3);
    }

    [Fact]
    public void HexCheckpoints_DiffSince_and_Restore_track_modified_and_untracked_files()
    {
        string repo = Path.Combine(tempFolder, "cp-repo");
        Directory.CreateDirectory(repo);
        RunGit(repo, "init");
        RunGit(repo, "config user.email test@hex.local");
        RunGit(repo, "config user.name Test");

        string a = Path.Combine(repo, "a.txt");
        File.WriteAllText(a, "v1\n");
        RunGit(repo, "add .");
        RunGit(repo, "commit -m init");

        string? tree = HexCheckpoints.Take(repo);
        Assert.NotNull(tree);

        // Modify tracked file and create a new untracked file.
        File.WriteAllText(a, "v2\n");
        string b = Path.Combine(repo, "newfile.txt");
        File.WriteAllText(b, "fresh\n");

        var (files, diff, err) = HexCheckpoints.DiffSince(repo, tree!);
        Assert.Null(err);
        Assert.Contains(files, f => f.RelativePath == "a.txt");
        Assert.Contains(files, f => f.RelativePath == "newfile.txt");
        Assert.Contains("+v2", diff, StringComparison.Ordinal);

        // Restore resets modified file and removes post-checkpoint untracked file.
        Assert.Null(HexCheckpoints.Restore(repo, tree!, a));
        Assert.Null(HexCheckpoints.Restore(repo, tree!, b));
        Assert.Equal("v1\n", File.ReadAllText(a).ReplaceLineEndings("\n"));
        Assert.False(File.Exists(b));
    }

    [Fact]
    public void HexLocalWorktrees_Create_Diff_ApplyToSource_and_Remove_work_end_to_end()
    {
        string repo = Path.Combine(tempFolder, "wt-repo");
        Directory.CreateDirectory(repo);
        RunGit(repo, "init");
        RunGit(repo, "config user.email test@hex.local");
        RunGit(repo, "config user.name Test");

        File.WriteAllText(Path.Combine(repo, "hello.txt"), "hello world\n");
        RunGit(repo, "add .");
        RunGit(repo, "commit -m init");

        string wtPath = Path.Combine(tempFolder, "wt-child");
        string branch = "hex-agent-test-wt";
        string? createErr = HexLocalWorktrees.Create(repo, wtPath, branch, out string? resolvedRepo);
        Assert.Null(createErr);
        Assert.NotNull(resolvedRepo);
        Assert.True(Directory.Exists(wtPath));

        // Make tracked edit + untracked file inside the worktree.
        File.WriteAllText(Path.Combine(wtPath, "hello.txt"), "hello horizon\n");
        File.WriteAllText(Path.Combine(wtPath, "added.txt"), "new content\n");

        var (files, diff, diffErr) = HexLocalWorktrees.Diff(wtPath);
        Assert.Null(diffErr);
        Assert.Contains(files, f => f.Path == "hello.txt");
        Assert.Contains(files, f => f.Path == "added.txt");
        Assert.Contains("+hello horizon", diff, StringComparison.Ordinal);

        // Merge back into source repo and clean up worktree.
        var (applied, applyErr) = HexLocalWorktrees.ApplyToSource(resolvedRepo!, wtPath);
        Assert.Null(applyErr);
        Assert.Equal(2, applied);
        Assert.Null(HexLocalWorktrees.Remove(resolvedRepo!, wtPath, branch));
        Assert.Equal("hello horizon\n", File.ReadAllText(Path.Combine(repo, "hello.txt")).ReplaceLineEndings("\n"));
        Assert.Equal("new content\n", File.ReadAllText(Path.Combine(repo, "added.txt")).ReplaceLineEndings("\n"));
        Assert.False(Directory.Exists(wtPath));
    }

    [Fact]
    public void HexAgentChat_BuildCompactedSummary_captures_goal_plan_error_and_last_reply()
    {
        var chat = new HexAgentChat(7, "antigravity") { Name = "Feature X" };
        chat.FallbackModels = ["gemini-2.5-pro", "claude-sonnet-4"];
        chat.SetPlan(new HexAgentPlan("Upgrade", [
            new HexPlanItem("Step A", HexPlanState.Done, "s1"),
            new HexPlanItem("Step B", HexPlanState.Doing, "s2")
        ]));
        chat.Ask("Implement feature X cleanly.");
        chat.Say("Finished Step A and halfway through Step B.");
        chat.Error("INVALID_ARGUMENT (code 400): payload too big");

        string summary = chat.BuildCompactedSummary();
        Assert.Contains("[Compacted recovery summary of chat #7", summary, StringComparison.Ordinal);
        Assert.Contains("previous error: InvalidPayload", summary, StringComparison.Ordinal);
        Assert.Contains("Implement feature X cleanly.", summary, StringComparison.Ordinal);
        Assert.Contains("[done] s1: Step A", summary, StringComparison.Ordinal);
        Assert.Contains("[doing] s2: Step B", summary, StringComparison.Ordinal);
        Assert.Contains("Finished Step A", summary, StringComparison.Ordinal);
    }

    [Fact]
    public void McpToolResult_StructuredContent_serializes_for_text_image_and_dev_test_json()
    {
        var payload = new JsonObject { ["passed"] = 5, ["failed"] = 0 };
        McpToolResult textRes = McpToolResult.Text("ok", payload);
        JsonObject textJson = textRes.ToJson();
        Assert.Equal(5, textJson["structuredContent"]?["passed"]?.GetValue<int>());

        McpToolResult imgRes = McpToolResult.Image([1, 2, 3], "cap", new JsonObject { ["changedPixels"] = 0 });
        JsonObject imgJson = imgRes.ToJson();
        Assert.Equal(0, imgJson["structuredContent"]?["changedPixels"]?.GetValue<int>());

#if DEBUG
        string passLog = "Passed!  - Failed:     0, Passed:    12, Skipped:     1, Total:    13\n";
        McpToolResult devTestJson = DawnScene.FormatDevTestOutput(0, passLog, tempFolder, jsonFormat: true);
        Assert.False(devTestJson.IsError);
        Assert.True(devTestJson.StructuredContent?["passed"]?.GetValue<bool>());
        Assert.Equal(0, devTestJson.StructuredContent?["exit_code"]?.GetValue<int>());
        Assert.Contains("Passed:    12", devTestJson.StructuredContent?["summary"]?.GetValue<string>() ?? string.Empty, StringComparison.Ordinal);
#endif
    }

    [Fact]
    public void HexPictures_Diff_detects_identical_changed_pixels_and_bounds()
    {
        // Build two 4x4 solid RGBA images, then change pixel (2,1) and (3,2).
        byte[] baseRgba = new byte[4 * 4 * 4];
        byte[] curRgba = new byte[4 * 4 * 4];
        for (int i = 0; i < baseRgba.Length; i += 4)
        {
            baseRgba[i] = curRgba[i] = 40;
            baseRgba[i + 1] = curRgba[i + 1] = 80;
            baseRgba[i + 2] = curRgba[i + 2] = 120;
            baseRgba[i + 3] = curRgba[i + 3] = 255;
        }

        string basePng = Path.Combine(tempFolder, "baseline.png");
        File.WriteAllBytes(basePng, ImageFile.EncodePng(baseRgba, 4, 4));

        ScreenshotDiffResult same = HexPictures.Diff(curRgba, 4, 4, basePng);
        Assert.Null(same.Error);
        Assert.Equal(0, same.ChangedPixels);
        Assert.Equal(-1, same.MinX);

        // Mutate pixels (2,1) and (3,2).
        int p1 = (1 * 4 + 2) * 4;
        int p2 = (2 * 4 + 3) * 4;
        curRgba[p1] = 200;
        curRgba[p2 + 1] = 210;

        ScreenshotDiffResult changed = HexPictures.Diff(curRgba, 4, 4, basePng, tolerance: 4);
        Assert.Null(changed.Error);
        Assert.Equal(2, changed.ChangedPixels);
        Assert.Equal(16, changed.TotalPixels);
        Assert.Equal(2, changed.MinX);
        Assert.Equal(1, changed.MinY);
        Assert.Equal(3, changed.MaxX);
        Assert.Equal(2, changed.MaxY);

        ScreenshotDiffResult missing = HexPictures.Diff(curRgba, 4, 4, Path.Combine(tempFolder, "missing.png"));
        Assert.NotNull(missing.Error);
    }

    [Fact]
    public void HexHarnessStats_tracks_per_chat_telemetry_and_json_output()
    {
        var stats = new HexHarnessStats();
        int? prevChat = McpServer.CallingChat.Value;
        string? prevClient = McpServer.CallingClient.Value;
        try
        {
            McpServer.CallingClient.Value = "antigravity";
            McpServer.CallingChat.Value = 11;
            stats.Count("hex_symbols", 200, 2000, kept: false);
            stats.Count("hex_symbols", 200, 2000, kept: true);

            McpServer.CallingChat.Value = 12;
            stats.Count("hex_read", 400, 1200, kept: false);
        }
        finally
        {
            McpServer.CallingChat.Value = prevChat;
            McpServer.CallingClient.Value = prevClient;
        }

        var c11 = stats.TotalsForChat(11);
        Assert.Equal(2, c11.Calls);
        Assert.Equal(1, c11.Kept);
        Assert.Equal(400, c11.Said);
        Assert.Equal(4000, c11.Plain);

        string desc = stats.DescribeChat(11);
        Assert.Contains("chat #11", desc, StringComparison.Ordinal);
        Assert.Contains("50% cached", desc, StringComparison.Ordinal);

        JsonObject chatJson = stats.ToJson(11);
        Assert.Equal("chat", chatJson["scope"]?.GetValue<string>());
        Assert.Equal(11, chatJson["chatId"]?.GetValue<int>());
        Assert.Equal(90.0, chatJson["savedPercent"]?.GetValue<double>());

        JsonObject allJson = stats.ToJson();
        Assert.Equal("all", allJson["scope"]?.GetValue<string>());
        Assert.Equal(2, (allJson["chats"] as JsonArray)?.Count);
    }

    [Fact]
    public void HexAgentChatApi_marks_local_worktree_as_private_worktree_so_extensions_do_not_add_main_dirs()
    {
        var live = new HexAgentChat(21, "antigravity");
        var liveObj = HexAgentChatApi.Of(live, tempFolder);
        Assert.Equal(Horizon.HIDL.Runtime.Values.False, liveObj.Properties["private_worktree"]);

        var localWt = new HexAgentChat(22, "antigravity") { LocalWorktreePath = tempFolder };
        var wtObj = HexAgentChatApi.Of(localWt, tempFolder);
        Assert.Equal(Horizon.HIDL.Runtime.Values.True, wtObj.Properties["private_worktree"]);
    }

    private static void RunGit(string workingDir, string args)
    {
        var psi = new ProcessStartInfo("git", args)
        {
            WorkingDirectory = workingDir,
            UseShellExecute = false,
            RedirectStandardOutput = true,
            RedirectStandardError = true,
            CreateNoWindow = true
        };
        using Process proc = Process.Start(psi)!;
        string err = proc.StandardError.ReadToEnd();
        proc.WaitForExit();
        Assert.True(proc.ExitCode == 0, $"git {args} failed: {err}");
    }

    private sealed class FakeMcpTools(IReadOnlyList<McpTool> tools) : IMcpTools
    {
        public IReadOnlyList<McpTool> Tools => tools;
        public Func<string, JsonObject, Task<McpToolResult>>? OnCall { get; set; }

        public Task<McpToolResult> Call(string name, JsonObject arguments, CancellationToken cancel) =>
            OnCall is not null ? OnCall(name, arguments) : Task.FromResult(McpToolResult.Text("ok"));
    }
}
