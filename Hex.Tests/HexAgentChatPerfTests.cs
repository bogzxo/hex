using Hex.Core;

namespace Hex.Tests;

/// <summary>
/// Unit and allocation tests for <see cref="HexAgentChat"/> reply joining/truncation, mail eviction and reading,
/// ANSI escape stripping, and low-allocation streaming append and tool tracking paths.
/// </summary>
[Trait("Category", "Perf")]
public sealed class HexAgentChatPerfTests
{
    private static double MeasurePerStep(int repeats, Action<int> step, int warm = 32)
    {
        for (int i = 0; i < warm; i++)
            step(i);
        long before = GC.GetAllocatedBytesForCurrentThread();
        for (int i = 0; i < repeats; i++)
            step(warm + i);
        return (GC.GetAllocatedBytesForCurrentThread() - before) / (double)repeats;
    }

    [Fact]
    public void LastReply_joins_multi_paragraph_entries_and_truncates_with_ellipsis()
    {
        var chat = new HexAgentChat(1, "claude_code");
        Assert.Equal(string.Empty, chat.LastReply());

        chat.Ask("Earlier turn");
        chat.Say("Old answer");
        chat.Done();

        chat.Ask("Current turn");
        chat.Think("Internal reasoning");
        chat.Tool("t1", "mcp__hex__hex_read", "{}");
        chat.ToolDone("t1", true, "file content");
        chat.Note("Diagnostic note");
        chat.Say("First paragraph");
        chat.Say("Second paragraph");
        chat.Error("Trailing error");

        Assert.Equal("First paragraph\n\nSecond paragraph\n\nTrailing error", chat.LastReply());

        // Exact limit keeps full text without an ellipsis.
        string full = chat.LastReply();
        Assert.Equal(full, chat.LastReply(full.Length));

        // Exceeding the limit prepends an ellipsis and keeps the trailing window.
        Assert.Equal("…agraph\n\nTrailing error", chat.LastReply(22));

        // Single-entry truncation matches multi-entry truncation behavior.
        var single = new HexAgentChat(2, "claude_code");
        single.Ask("Single reply");
        single.Say("0123456789");
        Assert.Equal("0123456789", single.LastReply(10));
        Assert.Equal("…56789", single.LastReply(5));
        Assert.Equal("…", single.LastReply(0));

        // Starting a new turn resets LastReply until the new turn emits text or an error.
        chat.Ask("Next turn");
        Assert.Equal(string.Empty, chat.LastReply());
    }

    [Fact]
    public void Post_MailRead_and_UnreadMail_follow_eviction_and_ordering_rules()
    {
        var chat = new HexAgentChat(3, "codex");

        // Post 40 read non-instructions, 15 unread non-instructions, and 10 unread instructions (total 65 > MOST_MAIL 50).
        for (long seq = 1; seq <= 40; seq++)
            chat.Post(new HexAgentMail(seq, 2, "worker", "finding", $"read-{seq}", Directive: false));
        chat.MailRead(40);

        // MailRead only advances forward.
        chat.MailRead(10);
        Assert.Equal(40, chat.MailSeen);

        for (long seq = 41; seq <= 55; seq++)
            chat.Post(new HexAgentMail(seq, 2, "worker", "finding", $"unread-note-{seq}", Directive: false));
        for (long seq = 56; seq <= 65; seq++)
            chat.Post(new HexAgentMail(seq, null, HexAgentMail.PersonName, "instruction", $"directive-{seq}", Directive: true));

        // All 40 read messages are evicted first, leaving 25 unread messages; capped at MOST_MAIL (50), wait:
        // Total unread is 25 <= 50, so all 25 unread remain plus the newest 25 read messages (16..40).
        Assert.Equal(HexAgentChat.MOST_MAIL, chat.Mail.Count);
        Assert.Equal(25, chat.UnreadMailCount());
        HexAgentMail[] unread = chat.UnreadMail();
        Assert.Equal(25, unread.Length);
        Assert.Equal(41, unread[0].Seq);
        Assert.Equal(65, unread[^1].Seq);

        // Now post 45 more unread instructions (total unread = 70 > MOST_MAIL 50, with 15 non-instructions and 55 instructions).
        // All 25 remaining read messages go first, then all 15 unread non-instructions (41..55), leaving 55 unread instructions (> 50).
        for (long seq = 66; seq <= 110; seq++)
            chat.Post(new HexAgentMail(seq, null, HexAgentMail.PersonName, "instruction", $"directive-{seq}", Directive: true));

        Assert.Equal(55, chat.Mail.Count);
        Assert.Equal(55, chat.UnreadMailCount());
        HexAgentMail[] instructions = chat.UnreadMail();
        Assert.Equal(55, instructions.Length);
        Assert.Equal(56, instructions[0].Seq);
        Assert.Equal(110, instructions[^1].Seq);
        Assert.All(instructions, mail => Assert.True(HexMailLog.IsInstruction(mail)));
    }

    [Fact]
    public void WithoutEscapes_strips_ansi_sequences_and_avoids_allocation_on_plain_text()
    {
        const string plain = "Plain diagnostic line without escape sequences.";
        Assert.Same(plain, HexAgentChat.WithoutEscapes(plain));

        long before = GC.GetAllocatedBytesForCurrentThread();
        for (int i = 0; i < 200; i++)
            _ = HexAgentChat.WithoutEscapes(plain);
        long allocated = GC.GetAllocatedBytesForCurrentThread() - before;
        Assert.Equal(0, allocated);

        Assert.Equal("error: failed", HexAgentChat.WithoutEscapes("\u001b[31merror\u001b[0m: failed"));
        Assert.Equal("window text", HexAgentChat.WithoutEscapes("\u001b]0;title\u0007window text"));
    }

    [Fact]
    public void Streaming_append_tool_tracking_and_hot_queries_stay_low_alloc()
    {
        // Warm up and verify UnreadMail() + UnreadMailCount() allocate zero bytes when all mail is read.
        var mailChat = new HexAgentChat(4, "claude_code");
        for (long seq = 1; seq <= HexAgentChat.MOST_MAIL; seq++)
            mailChat.Post(new HexAgentMail(seq, 2, "peer", "finding", "msg", Directive: false));
        mailChat.MailRead(HexAgentChat.MOST_MAIL);

        double unreadEmptyBytes = MeasurePerStep(500, _ =>
        {
            HexAgentMail[] empty = mailChat.UnreadMail();
            int count = mailChat.UnreadMailCount();
            if (empty.Length != 0 || count != 0)
                throw new InvalidOperationException("Expected empty unread mail");
        });
        Assert.Equal(0, unreadEmptyBytes);

        // Single-entry LastReply under the character limit returns the existing string without allocating.
        var replyChat = new HexAgentChat(5, "claude_code");
        replyChat.Ask("Question");
        replyChat.Say("Short single reply");
        double singleReplyBytes = MeasurePerStep(500, _ =>
        {
            if (replyChat.LastReply() != "Short single reply")
                throw new InvalidOperationException("Unexpected reply");
        });
        Assert.Equal(0, singleReplyBytes);

        // Multi-paragraph LastReply avoids LINQ enumerator/delegate chains.
        replyChat.Say("Second paragraph");
        replyChat.Say("Third paragraph");
        double multiReplyBytes = MeasurePerStep(200, _ =>
        {
            if (replyChat.LastReply().Length == 0)
                throw new InvalidOperationException("Unexpected empty reply");
        });
        Assert.True(multiReplyBytes <= 512, $"Multi-paragraph LastReply allocated {multiReplyBytes:0.0} B, budget is 512 B");

        // AppendText coalesces streamed chunks via StringBuilder without O(N^2) string copies.
        var streamChat = new HexAgentChat(6, "claude_code");
        streamChat.Ask("Stream reply");
        streamChat.Say("Start\n");
        const string chunk = "Streamed chunk with markdown text.\n";
        double appendBytes = MeasurePerStep(500, _ => streamChat.Say(chunk, append: true));
        Assert.True(appendBytes <= 256, $"Streaming Say(append: true) allocated {appendBytes:0.0} B/chunk, budget is 256 B");

        // Tool + Progress + ToolDone + Done stays low-alloc without FindLast closure allocations.
        const int toolIterations = 128;
        var ids = new string[toolIterations + 32];
        for (int i = 0; i < ids.Length; i++)
            ids[i] = "tool-" + i;
        var toolChat = new HexAgentChat(7, "claude_code");
        toolChat.Ask("Run tools");
        double toolBytes = MeasurePerStep(toolIterations, i =>
        {
            string id = ids[i];
            toolChat.Tool(id, "mcp__hex__hex_read", "{\"path\":\"file.cs\"}");
            toolChat.Progress(id, "working");
            toolChat.ToolDone(id, true, "done");
        }, warm: 16);
        Assert.True(toolBytes <= 1024, $"Tool + Progress + ToolDone allocated {toolBytes:0.0} B, budget is 1,024 B");

        toolChat.Done();
        Assert.False(toolChat.Running);
    }
}
