using System.Text;
using System.Text.RegularExpressions;

namespace Hex.Core;

// Mail, approvals/questions, streamed output, tool tracking, limits, and spill bookkeeping for HexAgentChat.
internal sealed partial class HexAgentChat
{
    /// <summary>The messages other chats' agents sent this one, read or not, on the editor's thread.</summary>
    public IReadOnlyList<HexAgentMail> Mail => mail;

    /// <summary>The number of the last message read, read and moved on from any thread.</summary>
    public long MailSeen => Interlocked.Read(ref mailSeen);

    /// <summary>A message for this chat's agent kept until it's read.</summary>
    public void Post(HexAgentMail message)
    {
        mail.Add(message);
        // Past the most, the oldest read goes, then the oldest unread that isn't an instruction. An instruction the agent
        // hasn't read yet is never let go of, it still has to act on it
        long seen = MailSeen;
        while (mail.Count > MOST_MAIL)
        {
            int drop = -1;
            for (int i = 0; i < mail.Count; i++)
            {
                if (mail[i].Seq <= seen)
                {
                    drop = i;
                    break;
                }
            }
            if (drop < 0)
            {
                for (int i = 0; i < mail.Count; i++)
                {
                    if (!(mail[i].Directive || mail[i].Kind == "instruction"))
                    {
                        drop = i;
                        break;
                    }
                }
            }
            if (drop < 0)
                break;
            mail.RemoveAt(drop);
        }
        Version++;
    }

    /// <summary>Every message up to <paramref name="seq"/> read, from whichever thread read them. It only goes forward.</summary>
    public void MailRead(long seq)
    {
        long was;
        do
        {
            was = Interlocked.Read(ref mailSeen);
            if (seq <= was)
                return;
        }
        while (Interlocked.CompareExchange(ref mailSeen, seq, was) != was);
    }

    /// <summary>The messages not read yet, oldest first.</summary>
    public HexAgentMail[] UnreadMail()
    {
        long seen = MailSeen;
        int count = 0;
        for (int i = 0; i < mail.Count; i++)
        {
            if (mail[i].Seq > seen)
                count++;
        }
        if (count == 0)
            return [];

        var unread = new HexAgentMail[count];
        int at = 0;
        for (int i = 0; i < mail.Count && at < count; i++)
        {
            if (mail[i].Seq > seen)
                unread[at++] = mail[i];
        }
        return unread;
    }

    /// <summary>How many messages aren't read yet, counted with nothing made, for what's looked at every few ticks.</summary>
    public int UnreadMailCount()
    {
        long seen = MailSeen;
        int count = 0;
        for (int i = 0; i < mail.Count; i++)
            count += mail[i].Seq > seen ? 1 : 0;
        return count;
    }

    /// <summary>
    /// The agent asking leave to do something (run a command, change a file), a row with what it is that waits for the
    /// person's answer, handed to <paramref name="answer"/> once it's given.
    /// </summary>
    public HexAgentEntry Approval(string title, string detail, Action<bool> answer)
    {
        HexAgentEntry asked = Add(new HexAgentEntry(HexAgentEntryKind.Approval, title) { Input = detail, Answer = answer });
        Approving?.Invoke(asked);
        return asked;
    }

    /// <summary>
    /// Told of every approval the agent asks, for the agent that started this one to be asked as well as the person
    /// (HexAgentHub sets it as the chat is taken in).
    /// </summary>
    public Action<HexAgentEntry>? Approving { get; set; }

    /// <summary>An approval answered, the agent told, the row saying what was decided. False when it had been already.</summary>
    public bool Decide(HexAgentEntry approval, bool allowed)
    {
        if (approval.Kind != HexAgentEntryKind.Approval || approval.Answer is not { } answer)
            return false;
        approval.Answer = null;
        pendingCount = Math.Max(0, pendingCount - 1);
        approval.State = allowed ? HexAgentToolState.Done : HexAgentToolState.Failed;
        approval.Ended = Environment.TickCount64;
        Touch(approval);
        answer(allowed);
        return true;
    }

    /// <summary>
    /// The agent asking the person something, a card with the answers it offers and a box for one of their own, which it
    /// waits on until <paramref name="seconds"/> are up and then goes on with the one it would pick itself.
    /// </summary>
    public HexAgentEntry Question(string text, string[] choices, int? recommended, double seconds, Action<string?> respond, bool multiple = false) =>
        Add(new HexAgentEntry(HexAgentEntryKind.Question, text)
        {
            Choices = choices,
            Multiple = multiple,
            Recommended = recommended is { } pick && pick >= 0 && pick < choices.Length ? pick : null,
            Deadline = Environment.TickCount64 + (long)(Math.Max(1, seconds) * 1000),
            Respond = respond
        });

    /// <summary>
    /// A question answered, by the person or, with null, by nobody in time. The row says which, and the agent is handed
    /// the answer. False when it had been answered already.
    /// </summary>
    public bool Reply(HexAgentEntry question, string? answer)
    {
        if (question.Kind != HexAgentEntryKind.Question || question.Respond is not { } respond)
            return false;
        question.Respond = null;
        pendingCount = Math.Max(0, pendingCount - 1);
        question.Output = answer;
        question.State = answer is null ? HexAgentToolState.Failed : HexAgentToolState.Done;
        question.Ended = Environment.TickCount64;
        Touch(question);
        respond(answer);
        return true;
    }

    /// <summary>
    /// Withdraws an unanswered approval or question without invoking its callback, marking it failed and decrementing
    /// <see cref="pendingCount"/> (never below zero). Returns false if the entry is not pending.
    /// </summary>
    public bool WithdrawPending(HexAgentEntry entry)
    {
        if (!ResolvePendingAsWithdrawn(entry, Environment.TickCount64))
            return false;

        pendingCount = Math.Max(0, pendingCount - 1);
        Touch(entry);
        return true;
    }

    /// <summary>
    /// Withdraws any outstanding pending approvals or questions on this chat without invoking callbacks, and resets
    /// <see cref="pendingCount"/> to zero.
    /// </summary>
    public void ClearPending()
    {
        bool changed = false;
        long ended = Environment.TickCount64;
        for (int i = 0; i < entries.Count; i++)
        {
            HexAgentEntry entry = entries[i];
            if (!ResolvePendingAsWithdrawn(entry, ended))
                continue;
            entry.Version++;
            changed = true;
        }

        if (pendingCount != 0 || changed)
        {
            pendingCount = 0;
            Version++;
        }
    }

    private static bool ResolvePendingAsWithdrawn(HexAgentEntry entry, long ended)
    {
        if (entry.Kind == HexAgentEntryKind.Approval)
        {
            if (entry.Answer is null)
                return false;
            entry.Answer = null;
        }
        else if (entry.Kind == HexAgentEntryKind.Question)
        {
            if (entry.Respond is null)
                return false;
            entry.Respond = null;
        }
        else
            return false;

        entry.State = HexAgentToolState.Failed;
        entry.Ended ??= ended;
        return true;
    }

    /// <summary>The approvals and questions still waiting for the person.</summary>
    public IEnumerable<HexAgentEntry> Pending => entries.Where(IsPending);

    /// <summary>Whether an approval or a question waits for the person, a plain look the panels take every tick.</summary>
    public bool HasPending => pendingCount > 0;

    /// <summary>The first of a kind of thing waiting for the person, an approval or a question, null for none.</summary>
    public HexAgentEntry? FirstPending(HexAgentEntryKind kind)
    {
        for (int i = 0; i < entries.Count; i++)
        {
            HexAgentEntry entry = entries[i];
            if (entry.Kind == kind && IsPending(entry))
                return entry;
        }
        return null;
    }

    /// <summary>Whether an entry waits for the person, an approval not answered or a question not replied to.</summary>
    public static bool IsPending(HexAgentEntry entry) =>
        (entry.Kind == HexAgentEntryKind.Approval && entry.Answer is not null) || (entry.Kind == HexAgentEntryKind.Question && entry.Respond is not null);

    /// <summary>What the agent said, a row of its own.</summary>
    public HexAgentEntry Say(string text, bool append = false) => AddOrAppend(HexAgentEntryKind.Text, text, append);

    /// <summary>What the agent thought; with <paramref name="append"/> a streamed piece goes on the row before when that is thinking too.</summary>
    public HexAgentEntry Think(string text, bool append = false) => AddOrAppend(HexAgentEntryKind.Thinking, text, append);

    // A streamed piece joins the last row when it is the same kind, so a turn's thinking is one block and not a row a token
    private HexAgentEntry AddOrAppend(HexAgentEntryKind kind, string text, bool append)
    {
        if (append && entries.Count > 0 && entries[^1] is { } last && last.Kind == kind)
        {
            last.AppendText(text);
            Touch(last);
            return last;
        }
        return Add(new HexAgentEntry(kind, text));
    }

    public HexAgentEntry Note(string text) => Add(new HexAgentEntry(HexAgentEntryKind.Note, WithoutEscapes(text)));

    public HexAgentEntry Error(string text)
    {
        string clean = WithoutEscapes(text);
        LastErrorText = clean;
        LastErrorKind = ClassifyError(clean);
        return Add(new HexAgentEntry(HexAgentEntryKind.Error, clean));
    }

    /// <summary>
    /// A terminal's colour and cursor codes taken out of what a program printed, its words kept. A note or an error is
    /// often a line an agent's program wrote to its error output for a terminal, and the codes showed as [31m and the like.
    /// </summary>
    public static string WithoutEscapes(string text) =>
        text.Contains('\u001b') ? EscapeCodes().Replace(text, string.Empty) : text;

    [GeneratedRegex(@"\u001b(\[[0-?]*[ -/]*[@-~]|\][^\u0007\u001b]*(\u0007|\u001b\\)|[@-Z\\-_])")]
    private static partial Regex EscapeCodes();

    /// <summary>
    /// A tool called, running until it's said to be done. Said again by the same id in the same turn it's the row there
    /// is, so an agent that only says a tool once it's finished can say it and then that it's done. Codex counts its
    /// items from 0 again every turn, so an id of a turn before is another tool.
    /// </summary>
    public HexAgentEntry Tool(string id, string name, string input) =>
        ToolOfTurn(id) ?? Add(new HexAgentEntry(HexAgentEntryKind.Tool, name) { ToolId = id, ToolName = name, Input = input });

    // The tool of an id in the turn going on, after the last thing asked
    private HexAgentEntry? ToolOfTurn(string id) => turnTools.GetValueOrDefault(id);

    // The tools of the turn going on found again from the rows, after they were read back or one was taken out of the middle
    private void IndexTurnTools()
    {
        turnTools.Clear();
        int from = entries.Count;
        while (from > 0 && entries[from - 1].Kind != HexAgentEntryKind.User)
            from--;
        for (int i = from; i < entries.Count; i++)
        {
            if (entries[i].Kind == HexAgentEntryKind.Tool && entries[i].ToolId is { } id)
                turnTools[id] = entries[i];
        }
    }

    /// <summary>
    /// A step of a subagent a tool started, said on that tool's row as its latest step and a count, where a row each made
    /// a subagent's every search and thought look like the chat's own. False when no tool of that id is in the turn.
    /// </summary>
    public bool Progress(string id, string step)
    {
        // Looked for back past what was asked since, not only in this turn. A subagent sent off in the background goes on
        // after its call came back, and a message typed to the agent meanwhile started a new turn as far as the rows go,
        // so every step it took after that was let go of and it was nowhere to be seen
        HexAgentEntry? tool = ToolOfTurn(id);
        if (tool is null)
        {
            for (int i = entries.Count - 1; i >= 0; i--)
            {
                HexAgentEntry entry = entries[i];
                if (entry.Kind == HexAgentEntryKind.Tool && entry.ToolId == id)
                {
                    tool = entry;
                    break;
                }
            }
        }
        if (tool is null)
            return false;

        tool.Steps++;
        if (!string.IsNullOrWhiteSpace(step))
            tool.Progress = step;
        Touch(tool);
        return true;
    }

    /// <summary>A tool done, by its id, false when there's no tool of that id going (it's added as done then).</summary>
    public bool ToolDone(string id, bool ok, string output)
    {
        // Looked for back past what was asked since too, for one still going: a wait woken by a message the person typed
        // came back once that message had started a turn of its own, wasn't found in it, and spun in the turn before for good
        HexAgentEntry? tool = ToolOfTurn(id);
        if (tool is null)
        {
            for (int i = entries.Count - 1; i >= 0; i--)
            {
                HexAgentEntry entry = entries[i];
                if (entry.Kind == HexAgentEntryKind.Tool && entry.ToolId == id && entry.State == HexAgentToolState.Running)
                {
                    tool = entry;
                    break;
                }
            }
        }
        bool found = tool is not null;
        tool ??= Tool(id, "tool", string.Empty);
        tool.State = ok ? HexAgentToolState.Done : HexAgentToolState.Failed;
        tool.Output = output;
        tool.Ended = Environment.TickCount64;
        OnToolTold?.Invoke(Id, tool);
        tool.Version++;
        Version++;
        return found;
    }

    /// <summary>
    /// The agent's context compacted, what it held before and after in tokens (0 for what it didn't say) and whether it
    /// did it by itself or was asked. A quiet row says so, since the agent forgets the detail of what went before.
    /// </summary>
    public HexAgentEntry Compacted(string trigger, long before, long after)
    {
        Compactions++;
        CompactedFrom = before;
        CompactedTo = after;
        if (after > 0)
            ContextUsed = after;
        return Note(OnCompactionNote?.Invoke(trigger, before, after) ?? $"Context compacted ({trigger})");
    }

    /// <summary>
    /// A call to the model tried again, the how manyth try of how many, how long it waits first and why. While it keeps
    /// trying the same row says the latest try, so a run of retries is one row and not a column of them.
    /// </summary>
    public HexAgentEntry Retry(int attempt, int most, double delaySeconds, string why)
    {
        Retries++;
        string said = OnRetryNote?.Invoke(attempt, most, delaySeconds, why) ?? $"Retrying, attempt {attempt}";
        if (retrying is not null && entries.Count > 0 && ReferenceEquals(entries[^1], retrying))
        {
            retrying.Text = said;
            Touch(retrying);
            return retrying;
        }

        return retrying = Note(said);
    }

    /// <summary>
    /// Where the agent stands against a limit as it said it. A row only when that comes to something the person watching
    /// needs to know, close to the limit or over it, or back under it after being over, never for every turn's all clear.
    /// </summary>
    public HexAgentEntry? Limited(HexAgentLimit limit)
    {
        HexAgentLimit? was = Limit;
        Limit = limit;
        limits[limit.Kind.Length > 0 ? limit.Kind : "usage"] = limit;
        Moved();
        bool worse = limit.State != HexAgentLimitState.Ok && (was is null || was.State < limit.State || was.Kind != limit.Kind);
        bool better = was is { State: HexAgentLimitState.Hit } && limit.State == HexAgentLimitState.Ok;
        if (!worse && !better)
            return null;
        string said = OnLimitNote?.Invoke(limit, DateTimeOffset.Now) ?? limit.Message ?? limit.Kind;
        return limit.State == HexAgentLimitState.Hit ? Error(said) : Note(said);
    }

    internal static Action<int, HexAgentEntry>? OnToolTold { get; set; }
    internal static Action<int, HexAgentEntry>? OnToolObserved { get; set; }
    internal static Func<string, long, long, string>? OnCompactionNote { get; set; }
    internal static Func<int, int, double, string, string>? OnRetryNote { get; set; }
    internal static Func<HexAgentLimit, DateTimeOffset, string>? OnLimitNote { get; set; }

    /// <summary>
    /// What the agent said in its last turn, its text rows since the last thing asked joined, the most recent kept when
    /// it's longer than <paramref name="most"/>. Empty when it hasn't said anything yet.
    /// </summary>
    public string LastReply(int most = 8000)
    {
        most = Math.Max(0, most);

        int from = entries.Count;
        while (from > 0 && entries[from - 1].Kind != HexAgentEntryKind.User)
            from--;

        int firstMatch = -1, lastMatch = -1, matchCount = 0, totalLen = 0;
        for (int i = from; i < entries.Count; i++)
        {
            HexAgentEntry entry = entries[i];
            if (entry.Kind is not (HexAgentEntryKind.Text or HexAgentEntryKind.Error))
                continue;
            if (firstMatch < 0)
                firstMatch = i;
            else
                totalLen += 2;
            lastMatch = i;
            matchCount++;
            totalLen += entry.Text.Length;
        }

        if (matchCount == 0)
            return string.Empty;

        if (matchCount == 1)
        {
            string only = entries[firstMatch].Text;
            return only.Length > most ? string.Concat("…", only.AsSpan(only.Length - most)) : only;
        }

        if (totalLen <= most)
        {
            return string.Create(totalLen, (entries, firstMatch, lastMatch), static (dst, state) =>
            {
                int pos = 0;
                bool sep = false;
                for (int i = state.firstMatch; i <= state.lastMatch; i++)
                {
                    HexAgentEntry entry = state.entries[i];
                    if (entry.Kind is not (HexAgentEntryKind.Text or HexAgentEntryKind.Error))
                        continue;
                    if (sep)
                    {
                        dst[pos++] = '\n';
                        dst[pos++] = '\n';
                    }
                    entry.Text.CopyTo(dst[pos..]);
                    pos += entry.Text.Length;
                    sep = true;
                }
            });
        }

        return string.Create(most + 1, (entries, firstMatch, lastMatch, most), static (dst, state) =>
        {
            dst[0] = '…';
            int pos = dst.Length;
            int rem = state.most;
            for (int i = state.lastMatch; i >= state.firstMatch && rem > 0; i--)
            {
                HexAgentEntry entry = state.entries[i];
                if (entry.Kind is not (HexAgentEntryKind.Text or HexAgentEntryKind.Error))
                    continue;
                string text = entry.Text;
                int take = Math.Min(rem, text.Length);
                if (take > 0)
                {
                    text.AsSpan(text.Length - take, take).CopyTo(dst[(pos - take)..pos]);
                    pos -= take;
                    rem -= take;
                }
                if (rem > 0 && i > state.firstMatch)
                {
                    int sep = Math.Min(rem, 2);
                    for (int s = 0; s < sep; s++)
                        dst[--pos] = '\n';
                    rem -= sep;
                }
            }
        });
    }

    private HexAgentEntry Add(HexAgentEntry entry)
    {
        entries.Add(entry);
        if (IsPending(entry))
            pendingCount++;
        if (entry.Kind == HexAgentEntryKind.Tool)
            OnToolObserved?.Invoke(Id, entry);
        if (entry.Kind == HexAgentEntryKind.User)
        {
            turnTools.Clear();
            failed = false;
        }
        else if (entry.Kind == HexAgentEntryKind.Error)
            failed = true;
        else if (entry.Kind == HexAgentEntryKind.Tool && entry.ToolId is { } toolId)
            turnTools[toolId] = entry;
        if (entries.Count > MOST_ENTRIES + SPILL_BATCH)
        {
            // The oldest to its file, never one still queued, a tool still going or a question still waiting for its answer,
            // which are still to change. A question spilled while the agent waited was never seen and timed out unanswered
            int going = -1;
            for (int i = 0; i < entries.Count; i++)
            {
                HexAgentEntry each = entries[i];
                if (each.Queued || each.Answer is not null || each.Respond is not null
                    || (each.Kind == HexAgentEntryKind.Tool && each.State == HexAgentToolState.Running))
                {
                    going = i;
                    break;
                }
            }
            int spill = Math.Min(entries.Count - MOST_ENTRIES, going < 0 ? int.MaxValue : going);
            if (spill > 0)
            {
                var old = new HexAgentEntry[spill];
                entries.CopyTo(0, old, 0, spill);
                entries.RemoveRange(0, spill);
                for (int i = 0; i < old.Length; i++)
                {
                    HexAgentEntry gone = old[i];
                    if (gone.Kind == HexAgentEntryKind.Tool && gone.ToolId is { } goneId && turnTools.GetValueOrDefault(goneId) == gone)
                        turnTools.Remove(goneId);
                }

                RecomputeFlags();
                Dropped += spill;
                Spill?.Invoke(old);
            }
        }

        Version++;
        return entry;
    }

    private void RecomputeFlags()
    {
        int pending = 0;
        for (int i = 0; i < entries.Count; i++)
        {
            if (IsPending(entries[i]))
                pending++;
        }
        pendingCount = pending;

        bool turnFailed = false;
        for (int i = entries.Count - 1; i >= 0 && entries[i].Kind != HexAgentEntryKind.User; i--)
        {
            if (entries[i].Kind == HexAgentEntryKind.Error)
            {
                turnFailed = true;
                break;
            }
        }
        failed = turnFailed;
    }
}
