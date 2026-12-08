using System.Text.Json.Nodes;

using Hex.Core;
using Hex.Dawn;
using Hex.Module.Agentic;

using Horizon.HIDL;
using Horizon.HIDL.Library;
using Horizon.HIDL.Runtime;
using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Drawing;

namespace Hex.Tests;

/// <summary>
/// Regression tests for P0/P1 Agentic fixes: Link-disabled fallbacks, pending approval/question withdrawal and turn-end
/// cleanup, subagent control authorization, spilled-history chat forking, partial I/O persistence resilience, and
/// full metric reset in <see cref="HexAgentChat.Clear"/>.
/// </summary>
public sealed class AgenticAuditFixesTests : IDisposable
{
    private readonly string folder = Path.Combine(Path.GetTempPath(), "hex-agentic-fixes-" + Guid.NewGuid().ToString("N")[..8]);

    public AgenticAuditFixesTests() => Directory.CreateDirectory(folder);

    public void Dispose()
    {
        try { Directory.Delete(folder, recursive: true); }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException) { }
    }

    // ---- Fix 1: Link disabled fallbacks ----

    [Fact]
    public void LinkDisabled_falls_back_to_local_folder_allows_steering_and_invokes_launch()
    {
        var chat = new HexAgentChat(1, "claude_code");

        Assert.Equal(folder, DawnScene.ResolveLinkAgentFolder(null, chat, [folder]));
        Assert.Equal(Directory.GetCurrentDirectory(), DawnScene.ResolveLinkAgentFolder(null, chat, []));

        Assert.True(DawnScene.ResolveLinkMaySteer(null, chat));
        Assert.True(DawnScene.ResolveLinkMaySteer(null, null));

        bool launched = false;
        Assert.True(DawnScene.ResolveLinkPreparePrivateAgent(null, chat, null, "local:1", [], null, () => launched = true));
        Assert.True(launched);
    }

    [Fact]
    public void LinkDisabled_local_section_head_builds_panel_and_toggles_without_nre()
    {
        bool? toggledTo = null;
        Panel head = DawnScene.BuildLocalSectionHead(
            tooltip: "Expand finished chats",
            title: "Finished",
            count: 3,
            flagText: "2 unread",
            flagTone: UIBadgeTone.Accent,
            open: false,
            toggle: value => toggledTo = value,
            onContextMenu: null,
            skin: null,
            inset: 10.0f);

        Assert.NotNull(head);
        Button button = Assert.Single(head.Children.OfType<Button>());
        button.OnPressed?.Invoke();
        Assert.True(toggledTo);
        Assert.Contains(head.Children.OfType<Label>(), label => label.Text.Contains("Finished", StringComparison.Ordinal));
        Assert.Equal(2, head.Children.OfType<Badge>().Count());
    }

    // ---- Fix 2: Approval/question withdrawal & turn end pendingCount cleanup ----

    [Fact]
    public void WithdrawPending_decrements_pendingCount_without_underflow_for_approval_and_question()
    {
        var chat = new HexAgentChat(1, "claude_code");
        chat.Ask("work");
        ObjectValue api = HexAgentChatApi.Of(chat, folder);
        var runtime = new HIDLRuntime();

        IRuntimeValue withdrawApproval = runtime.Invoke(api.Properties["approval"], new StringValue("Run tests"), new StringValue("dotnet test"));
        IRuntimeValue withdrawQuestion = runtime.Invoke(api.Properties["question"], new StringValue("Which?"), Natives.List(["A", "B"]), new NumberValue(0), new NumberValue(60));
        Assert.True(chat.HasPending);
        Assert.Equal(2, chat.Pending.Count());

        // Withdraw approval twice; second call must not double-decrement question's pending count.
        runtime.Invoke(withdrawApproval);
        runtime.Invoke(withdrawApproval);
        Assert.True(chat.HasPending);
        HexAgentEntry remaining = Assert.Single(chat.Pending);
        Assert.Equal(HexAgentEntryKind.Question, remaining.Kind);
        Assert.Equal(HexAgentToolState.Failed, chat.Entries.First(e => e.Kind == HexAgentEntryKind.Approval).State);

        // Withdraw question twice; pendingCount must hit 0 and stay >= 0.
        runtime.Invoke(withdrawQuestion);
        runtime.Invoke(withdrawQuestion);
        Assert.False(chat.HasPending);
        Assert.Empty(chat.Pending);
        Assert.Equal(HexAgentToolState.Failed, remaining.State);
        Assert.False(chat.WithdrawPending(remaining));
    }

    [Fact]
    public void Done_and_ClearPending_resolve_outstanding_approvals_and_questions_and_reset_pendingCount()
    {
        var chat = new HexAgentChat(1, "claude_code");
        chat.Ask("run");
        bool approvalCallbackCalled = false;
        bool questionCallbackCalled = false;
        HexAgentEntry approval = chat.Approval("Edit file", "a.cs", _ => approvalCallbackCalled = true);
        HexAgentEntry question = chat.Question("Pick", ["x", "y"], 0, 60, _ => questionCallbackCalled = true);
        Assert.True(chat.HasPending);

        chat.Done();

        Assert.False(chat.Running);
        Assert.False(chat.HasPending);
        Assert.Empty(chat.Pending);
        Assert.Null(approval.Answer);
        Assert.Null(question.Respond);
        Assert.Equal(HexAgentToolState.Failed, approval.State);
        Assert.Equal(HexAgentToolState.Failed, question.State);
        Assert.False(approvalCallbackCalled);
        Assert.False(questionCallbackCalled);

        // Even when !Running (e.g. RunGoing leftover killed by KillAgentRun), ClearPending clears stranded entries.
        HexAgentEntry stranded = chat.Approval("Stranded", "cmd", _ => approvalCallbackCalled = true);
        Assert.True(chat.HasPending);
        chat.ClearPending();
        Assert.False(chat.HasPending);
        Assert.Null(stranded.Answer);
        Assert.Equal(HexAgentToolState.Failed, stranded.State);
        Assert.False(approvalCallbackCalled);
    }

    // ---- Fix 3: Subagent MCP control authorization ----

    [Fact]
    public void AuthorizeAgentControl_enforces_ownership_and_descendant_rules_while_allowing_external_callers()
    {
        var parent = new HexAgentChat(1, "claude_code");
        var child = new HexAgentChat(2, "claude_code") { Parent = parent.Id, Depth = 1 };
        var grandchild = new HexAgentChat(3, "claude_code") { Parent = child.Id, Depth = 2 };
        var sibling = new HexAgentChat(4, "claude_code") { Parent = parent.Id, Depth = 1 };
        var unrelated = new HexAgentChat(5, "claude_code");
        var chats = new Dictionary<int, HexAgentChat>
        {
            [parent.Id] = parent,
            [child.Id] = child,
            [grandchild.Id] = grandchild,
            [sibling.Id] = sibling,
            [unrelated.Id] = unrelated
        };
        HexAgentChat? Lookup(int id) => chats.GetValueOrDefault(id);

        // External/human MCP callers (caller == null) may read, send, and stop any chat.
        Assert.Null(AgenticController.AuthorizeAgentControl(null, parent, Lookup, allowSelf: true, "reads"));
        Assert.Null(AgenticController.AuthorizeAgentControl(null, unrelated, Lookup, allowSelf: false, "sends to"));
        Assert.Null(AgenticController.AuthorizeAgentControl(null, grandchild, Lookup, allowSelf: false, "stops"));

        // Parent may control direct child and deeper descendant.
        Assert.Null(AgenticController.AuthorizeAgentControl(parent.Id, child, Lookup, allowSelf: true, "reads"));
        Assert.Null(AgenticController.AuthorizeAgentControl(parent.Id, grandchild, Lookup, allowSelf: true, "reads"));
        Assert.Null(AgenticController.AuthorizeAgentControl(parent.Id, child, Lookup, allowSelf: false, "sends to"));
        Assert.Null(AgenticController.AuthorizeAgentControl(parent.Id, grandchild, Lookup, allowSelf: false, "stops"));

        // Self is allowed for read, rejected for send/stop.
        Assert.Null(AgenticController.AuthorizeAgentControl(child.Id, child, Lookup, allowSelf: true, "reads"));
        Assert.True(AgenticController.AuthorizeAgentControl(child.Id, child, Lookup, allowSelf: false, "sends to")?.IsError);
        Assert.True(AgenticController.AuthorizeAgentControl(child.Id, child, Lookup, allowSelf: false, "stops")?.IsError);

        // Subagent cannot read, send to, or stop its parent, sibling, unrelated chat, or from a missing caller id.
        foreach (HexAgentChat forbidden in new[] { parent, sibling, unrelated })
        {
            Assert.True(AgenticController.AuthorizeAgentControl(child.Id, forbidden, Lookup, allowSelf: true, "reads")?.IsError);
            Assert.True(AgenticController.AuthorizeAgentControl(child.Id, forbidden, Lookup, allowSelf: false, "sends to")?.IsError);
            Assert.True(AgenticController.AuthorizeAgentControl(child.Id, forbidden, Lookup, allowSelf: false, "stops")?.IsError);
        }
        Assert.True(AgenticController.AuthorizeAgentControl(999, unrelated, Lookup, allowSelf: true, "reads")?.IsError);
    }

    // ---- Fix 7: Fork spilled history, partial I/O persistence, and Clear() metric reset ----

    [Fact]
    public void CopyForkedHistory_copies_spilled_jsonl_when_present_and_returns_zero_when_missing()
    {
        var history = new HexAgentHistory(Path.Combine(folder, "history"));
        var source = new HexAgentChat(1, "codex");
        var forked = new HexAgentChat(2, "codex");

        HexAgentEntry[] spilled =
        [
            new(HexAgentEntryKind.User, "old prompt"),
            new(HexAgentEntryKind.Text, "old answer")
        ];
        history.Append(source.Key, spilled);

        int copiedDropped = AgenticController.CopyForkedHistory(history, source.Key, forked.Key, sourceDropped: 2);
        Assert.Equal(2, copiedDropped);
        List<HexAgentEntry> readBack = history.Read(forked.Key, before: 0, count: 10);
        Assert.Equal(["old prompt", "old answer"], readBack.Select(e => e.Text).ToArray());

        // Missing source history file must not leave forked chat with phantom Dropped > 0.
        var missingSource = new HexAgentChat(3, "codex");
        var missingFork = new HexAgentChat(4, "codex");
        Assert.Equal(0, AgenticController.CopyForkedHistory(history, missingSource.Key, missingFork.Key, sourceDropped: 50));
    }

    [Fact]
    public void ChatsKept_retries_failed_file_on_partial_io_failure_without_dropping_other_chats()
    {
        string keptFolder = Path.Combine(folder, "kept");
        Directory.CreateDirectory(keptFolder);
        var kept = new HexAgentChatsKept(keptFolder);

        var first = new HexAgentChat(1, "claude_code");
        first.Ask("first prompt");
        first.Done();
        var second = new HexAgentChat(2, "codex");
        second.Ask("second prompt");
        second.Done();

        // Lock first's target file exclusively so its write fails while second and chats.json still write.
        string firstPath = Path.Combine(keptFolder, $"chat-{first.Key}.json");
        using (new FileStream(firstPath, FileMode.Create, FileAccess.ReadWrite, FileShare.None))
        {
            kept.Keep([first, second], new JsonObject { ["open"] = 2, ["made"] = 2 });
            kept.Flush();
        }

        // Second chat and chats.json succeeded; first chat had a transient failure and wasn't written yet.
        var (partialRead, _) = new HexAgentChatsKept(keptFolder).Read();
        Assert.Equal([2], partialRead.Select(c => c.Id).ToArray());

        // Once unlocked, Keep retries first even though first's Version didn't advance.
        kept.Keep([first, second], new JsonObject { ["open"] = 2, ["made"] = 2 });
        kept.Flush();

        var (fullRead, state) = new HexAgentChatsKept(keptFolder).Read();
        Assert.Equal([1, 2], fullRead.Select(c => c.Id).ToArray());
        Assert.Equal(2, state!["open"]!.GetValue<int>());
    }

    [Fact]
    public void ChatsKept_Read_skips_unreadable_chat_file_and_loads_remaining_chats()
    {
        string keptFolder = Path.Combine(folder, "kept-read");
        var kept = new HexAgentChatsKept(keptFolder);

        var first = new HexAgentChat(1, "claude_code");
        first.Ask("one");
        first.Done();
        var second = new HexAgentChat(2, "codex");
        second.Ask("two");
        second.Done();

        kept.Keep([first, second], new JsonObject());
        kept.Flush();

        // Corrupt first's file and verify second still loads and first's file isn't destroyed by Tidy.
        string firstPath = Path.Combine(keptFolder, $"chat-{first.Key}.json");
        File.WriteAllText(firstPath, "{broken");

        var (loaded, _) = new HexAgentChatsKept(keptFolder).Read();
        Assert.Equal([2], loaded.Select(c => c.Id).ToArray());
        Assert.True(File.Exists(firstPath));
    }

    [Fact]
    public void Clear_resets_tokens_cost_context_compaction_retries_limits_and_session_state()
    {
        var chat = new HexAgentChat(7, "claude_code")
        {
            Parent = 1,
            Depth = 1,
            Name = "Worker",
            Model = "claude-opus-5-5",
            Session = "sess-1",
            ForkFrom = "sess-0",
            InputTokens = 1200,
            OutputTokens = 450,
            CacheRead = 300,
            ContextUsed = 1500,
            ContextLimit = 200000,
            Cost = 0.42
        };
        chat.Options["model"] = "claude-opus-5-5";
        chat.Ask("build it");
        chat.Compacted("auto", 180000, 12000);
        chat.Retry(2, 3, 1.5, "429");
        chat.Limited(new HexAgentLimit("five_hour", HexAgentLimitState.Warning, 0.85, null, "close"));
        chat.SetPlan(new HexAgentPlan("Work", [new HexPlanItem("Step 1", HexPlanState.Doing)]));
        chat.Approval("Approve?", "rm", _ => { });
        chat.Post(new HexAgentMail(1, 1, "#1", "instruction", "hi", true));
        chat.Done();
        chat.Settle(true);
        chat.Stopped = true;

        string oldKey = chat.Key;
        chat.Clear();

        // Identity & options preserved
        Assert.Equal(7, chat.Id);
        Assert.Equal("claude_code", chat.Agent);
        Assert.Equal(1, chat.Parent);
        Assert.Equal(1, chat.Depth);
        Assert.Equal("Worker", chat.Name);
        Assert.Equal("claude-opus-5-5", chat.Options["model"]);

        // State & metrics reset
        Assert.NotEqual(oldKey, chat.Key);
        Assert.Empty(chat.Entries);
        Assert.Empty(chat.Mail);
        Assert.Empty(chat.Pending);
        Assert.False(chat.HasPending);
        Assert.False(chat.Running);
        Assert.False(chat.Stopped);
        Assert.False(chat.Settled);
        Assert.Null(chat.Plan);
        Assert.Null(chat.Session);
        Assert.Null(chat.ForkFrom);
        Assert.Null(chat.Model);
        Assert.Null(chat.Limit);
        Assert.Empty(chat.Limits);
        Assert.Equal(0, chat.InputTokens);
        Assert.Equal(0, chat.OutputTokens);
        Assert.Equal(0, chat.CacheRead);
        Assert.Equal(0, chat.ContextUsed);
        Assert.Equal(0, chat.ContextLimit);
        Assert.Equal(0, chat.Cost);
        Assert.Equal(0, chat.Compactions);
        Assert.Equal(0, chat.CompactedFrom);
        Assert.Equal(0, chat.CompactedTo);
        Assert.Equal(0, chat.Retries);
        Assert.Equal(0, chat.TurnSeconds);
        Assert.Equal(0, chat.Ended);
    }
}
