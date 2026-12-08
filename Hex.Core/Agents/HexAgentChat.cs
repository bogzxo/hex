namespace Hex.Core;

/// <summary>Structured failure category for agent turn errors so orchestrators can decide whether to retry, compact, or escalate.</summary>
internal enum HexAgentErrorKind { None, RateLimit, ContextOverflow, InvalidPayload, AuthExpired, ProcessCrash, ToolTimeout, Unknown }

/// <summary>What a row of a chat is, what was asked, what the agent said or thought, a tool it called, a note or something wrong.</summary>
internal enum HexAgentEntryKind { User, Text, Thinking, Tool, Note, Error, Approval, Question }

/// <summary>Where a tool call has got to.</summary>
internal enum HexAgentToolState { Running, Done, Failed }

/// <summary>
/// A message one chat's agent sent another's, a finding, a question, an answer or an instruction. Numbered across all
/// chats so what's been read is one number a chat keeps. <paramref name="Directive"/> is an instruction, which starts a
/// finished agent working on it where anything else waits to be read.
/// </summary>
internal sealed record HexAgentMail(long Seq, int? From, string FromName, string Kind, string Text, bool Directive)
{
    public const string PersonName = "the person watching";

    /// <summary>Mail from the person, distinct from mail from an external agent with no panel chat.</summary>
    public bool FromPerson => From is null && FromName == PersonName;

    /// <summary>The chat it's for, or one of the endpoints of HexMailLog (the person watching, Hex).</summary>
    public int To { get; init; }

    /// <summary>The message it answers, when it's an answer to one.</summary>
    public long? Re { get; init; }
}

/// <summary>
/// A row of a chat. A tool's row keeps its id (to be told it's done), its name, what it was called with and what it said
/// back, and when it started and ended. <see cref="Version"/> goes up with every change, what the panel redraws a row by.
/// </summary>
internal sealed class HexAgentEntry(HexAgentEntryKind kind, string text)
{
    private string? cachedText = text;
    private System.Text.StringBuilder? textBuffer;

    public HexAgentEntryKind Kind { get; } = kind;

    /// <summary>The entry's text. Materialised lazily when chunks are appended via <see cref="AppendText"/>.</summary>
    public string Text
    {
        get => cachedText ??= textBuffer?.ToString() ?? string.Empty;
        set
        {
            textBuffer = null;
            cachedText = value;
        }
    }

    /// <summary>Current text length without forcing <see cref="Text"/> materialisation while streaming.</summary>
    public int TextLength => cachedText?.Length ?? textBuffer?.Length ?? 0;

    /// <summary>Appends a streamed chunk without O(N^2) string copying; <see cref="Text"/> materialises on read.</summary>
    internal void AppendText(string chunk)
    {
        if (chunk.Length == 0)
            return;
        if (textBuffer is null)
        {
            string initial = cachedText ?? string.Empty;
            textBuffer = new System.Text.StringBuilder(Math.Max(64, initial.Length + chunk.Length));
            textBuffer.Append(initial);
        }
        textBuffer.Append(chunk);
        cachedText = null;
    }

    public string? AskedText { get; init; }
    public string? ContextLocation { get; init; }
    public string? ToolId { get; init; }
    public string? ToolName { get; init; }
    public string? Input { get; init; }
    public string? Output { get; set; }
    public HexAgentToolState State { get; set; } = HexAgentToolState.Running;
    public long Started { get; init; } = Environment.TickCount64;
    public long? Ended { get; set; }

    /// <summary>
    /// For what somebody asked, the checkpoint of each repository taken as the turn began (its top folder and the git tree),
    /// kept with the chat so a turn's changes can still be reviewed and put back after Hex starts again. Null while none.
    /// </summary>
    public IReadOnlyList<(string Top, string Tree)>? Checkpoints { get; set; }

    /// <summary>What a subagent this tool started is doing now, its latest step, null for a tool that started none.</summary>
    public string? Progress { get; set; }

    /// <summary>How many steps the subagent this tool started has taken, said on its row rather than a row each.</summary>
    public int Steps { get; set; }

    /// <summary>Whether its row is opened to say all of it.</summary>
    public bool Open { get; set; }

    /// <summary>Something asked while the agent was working, sent to it and waiting for it to take it in.</summary>
    public bool Queued { get; set; }

    /// <summary>Something asked while the agent was working that it never took in, the turn ending first.</summary>
    public bool Unheard { get; set; }

    public int Version { get; set; }

    /// <summary>
    /// For an approval, what's done with the person's answer, true to let the agent go ahead. Null once it's been answered
    /// (or for any other row), so a second press does nothing. Its state says the answer, Done allowed and Failed denied.
    /// </summary>
    public Action<bool>? Answer { get; set; }

    /// <summary>For a question, the answers the agent offers, the person picking one or writing their own.</summary>
    public string[]? Choices { get; init; }

    /// <summary>For a question, the choice the agent would take itself, what it goes on with when nobody answers in time.</summary>
    public int? Recommended { get; init; }

    /// <summary>For a question, whether several of its answers can be picked together, the card's buttons toggles then.</summary>
    public bool Multiple { get; init; }

    /// <summary>For a question of several answers, which are picked so far, kept here so the card made again keeps them.</summary>
    public HashSet<int> Picked { get; } = [];

    /// <summary>For a question, when the agent stops waiting and goes on without an answer (Environment.TickCount64).</summary>
    public long? Deadline { get; init; }

    /// <summary>
    /// For a question, what's done with the answer, null once it's been given or the time ran out, so it's given once. The
    /// answer is in <see cref="Output"/>, the state Done when the person gave it and Failed when nobody did.
    /// </summary>
    public Action<string?>? Respond { get; set; }

    /// <summary>How long a tool took, or has been going, in seconds.</summary>
    public double Seconds => ((Ended ?? Environment.TickCount64) - Started) / 1000.0;
}

/// <summary>
/// A chat with an agent system, the rows of it, the session the agent said it's in (handed back to it so the next prompt
/// goes on from there), and what the turns used. Everything here happens on the editor's thread, the agent's lines are
/// queued for it by <see cref="HexAgentProcess"/>, so none of it locks.
/// </summary>
internal sealed partial class HexAgentChat(int id, string agent)
{
    internal HexLinkAgentStarter? LinkStarter { get; set; }

    /// <summary>The id of the linked device whose call started this chat, null for a chat started here. It says whose chat it is when that device manages it.</summary>
    internal string? LinkDevice { get; set; }
    internal List<HexLinkAgentChild> LinkChildren { get; } = [];

    // The rows a chat keeps in memory, and how many more it lets come before the oldest go to its file a batch at a time.
    // A batch rather than a row each, the panel draws the chat again from the start when rows leave its top
    public const int MOST_ENTRIES = 200, SPILL_BATCH = 50;

    private readonly List<HexAgentEntry> entries = [];
    private int pendingCount;
    private bool failed;

    // The tools of the turn going on by their ids, the rows after the last thing asked, the latest of an id. Every tool an
    // agent starts, says is done or says a step of asks for its row by id, and looking back through the rows for it was
    // a walk of the whole turn for each, a long one when a tool still going keeps the old rows from going to their file
    private readonly Dictionary<string, HexAgentEntry> turnTools = new(StringComparer.Ordinal);

    /// <summary>What names its file of rows it no longer keeps, the same across Hex's restarts.</summary>
    public string Key { get; set; } = Guid.NewGuid().ToString("N");

    /// <summary>Structured category of the most recent error in this turn, reset on next turn or Clear().</summary>
    public HexAgentErrorKind LastErrorKind { get; internal set; }

    /// <summary>Most recent error text recorded in this turn, reset on next turn or Clear().</summary>
    public string? LastErrorText { get; internal set; }

    /// <summary>Optional MCP toolset allow-list configured at spawn (e.g. ["core", "lsp"]), null for full default toolset.</summary>
    public HashSet<string>? Toolsets { get; set; }

    /// <summary>Optional workspace-relative file/glob scope patterns enforced on write tools when <see cref="EnforceScope"/> is true.</summary>
    public IReadOnlyList<string>? ScopePaths { get; set; }

    /// <summary>When true, write/edit MCP tools reject paths outside <see cref="ScopePaths"/>.</summary>
    public bool EnforceScope { get; set; }

    /// <summary>Optional ordered fallback model list tried automatically or via <c>hex_agent_recover</c> on rate-limit errors.</summary>
    public List<string>? FallbackModels { get; set; }

    /// <summary>Optional isolated local git worktree path owned by this chat (created without requiring Hex.Module.Link).</summary>
    public string? LocalWorktreePath { get; set; }

    /// <summary>Source git repository root for <see cref="LocalWorktreePath"/>.</summary>
    public string? LocalWorktreeSourceRepo { get; set; }

    /// <summary>Branch name created for <see cref="LocalWorktreePath"/>.</summary>
    public string? LocalWorktreeBranch { get; set; }

    /// <summary>Builds a concise markdown summary of this chat's recent goals, plan, tools, and findings for Compact &amp; Resume recovery.</summary>
    public string BuildCompactedSummary(int maxChars = 4000)
    {
        var sb = new System.Text.StringBuilder();
        sb.Append($"[Compacted recovery summary of chat #{Id}");
        if (!string.IsNullOrWhiteSpace(Name))
            sb.Append($" \"{Name}\"");
        if (LastErrorKind != HexAgentErrorKind.None)
            sb.Append($", previous error: {LastErrorKind}");
        sb.Append("]\n");

        if (Plan is { Items.Count: > 0 } plan)
        {
            sb.Append($"Plan ({plan.Done}/{plan.Items.Count} done):\n");
            foreach (HexPlanItem item in plan.Items.Take(12))
                sb.Append($"- [{item.State.ToString().ToLowerInvariant()}] {item.Id ?? "?"}: {item.Text}\n");
        }

        var recent = Entries.Where(e => e.Kind is HexAgentEntryKind.User or HexAgentEntryKind.Text or HexAgentEntryKind.Error)
            .TakeLast(8).ToList();
        if (recent.Count > 0)
        {
            sb.Append("Recent transcript highlights:\n");
            foreach (HexAgentEntry entry in recent)
            {
                string prefix = entry.Kind switch
                {
                    HexAgentEntryKind.User => "User: ",
                    HexAgentEntryKind.Error => "Error: ",
                    _ => "Agent: "
                };
                string body = (entry.AskedText ?? entry.Text).ReplaceLineEndings(" ").Trim();
                if (body.Length > 360)
                    body = body[..357] + "...";
                sb.Append("- ").Append(prefix).Append(body).Append('\n');
            }
        }

        string text = sb.ToString().TrimEnd();
        return text.Length > maxChars ? text[..maxChars] + "\n..." : text;
    }

    /// <summary>Classifies an agent/provider error string into a structured recovery category.</summary>
    public static HexAgentErrorKind ClassifyError(string? message)
    {
        if (string.IsNullOrWhiteSpace(message))
            return HexAgentErrorKind.None;
        string lower = message.ToLowerInvariant();
        if (lower.Contains("429") || lower.Contains("resource_exhausted") || lower.Contains("rate limit") || lower.Contains("quota") || lower.Contains("too many requests"))
            return HexAgentErrorKind.RateLimit;
        if (lower.Contains("context length") || lower.Contains("context_length") || lower.Contains("token limit") || lower.Contains("prompt is too long") || lower.Contains("maximum context") || lower.Contains("too many tokens"))
            return HexAgentErrorKind.ContextOverflow;
        if (lower.Contains("invalid_argument") || lower.Contains("code 400") || lower.Contains("http 400") || lower.Contains("bad request") || lower.Contains("invalid argument"))
            return HexAgentErrorKind.InvalidPayload;
        if (lower.Contains("authentication") || lower.Contains("unauthorized") || lower.Contains("401") || lower.Contains("403") || lower.Contains("sign in") || lower.Contains("login") || lower.Contains("api key"))
            return HexAgentErrorKind.AuthExpired;
        if (lower.Contains("timeout") || lower.Contains("timed out") || lower.Contains("deadline exceeded") || lower.Contains("print_timeout"))
            return HexAgentErrorKind.ToolTimeout;
        if (lower.Contains("exited with") || lower.Contains("crashed") || lower.Contains("segfault") || lower.Contains("process terminated") || lower.Contains("killed"))
            return HexAgentErrorKind.ProcessCrash;
        return HexAgentErrorKind.Unknown;
    }

    /// <summary>Returns a concise, actionable recovery hint for an orchestrator handling a failed chat.</summary>
    public static string? RecoveryHint(HexAgentErrorKind kind) => kind switch
    {
        HexAgentErrorKind.RateLimit => "Rate-limited or quota-hit; wait and retry, or spawn a worker on a fallback model.",
        HexAgentErrorKind.ContextOverflow => "Context window exceeded; compact the chat or spawn a fresh worker with a summarized brief.",
        HexAgentErrorKind.InvalidPayload => "Provider rejected request payload (400 INVALID_ARGUMENT); compact/fork into a fresh session or retry with a clean summary.",
        HexAgentErrorKind.AuthExpired => "Authentication failed; the user needs to re-authenticate the agent CLI.",
        HexAgentErrorKind.ToolTimeout => "Operation timed out; check progress with hex_agent_read or restart with hex_agent_restart.",
        HexAgentErrorKind.ProcessCrash => "Agent process crashed; resume with hex_agent_send or restart with hex_agent_restart.",
        _ => null
    };

    /// <summary>Where the rows it no longer keeps go, oldest first, nowhere (they're let go of) when nobody said.</summary>
    public Action<IReadOnlyList<HexAgentEntry>>? Spill { get; set; }

    public int Id { get; } = id;

    public Guid? LinkDraft { get; set; }
    public string? LinkPreparation { get; set; }

    /// <summary>The id of the agent profile it's with.</summary>
    public string Agent { get; set; } = agent;

    /// <summary>
    /// The pictures going with the message being written for the agent right now (pasted into the box), PNG files, for
    /// its extension to hand over in the agent's own way (chat.images). Empty between messages.
    /// </summary>
    public IReadOnlyList<string> Attached { get; set; } = [];

    public IReadOnlyList<HexAgentEntry> Entries => entries;

    /// <summary>What it's called in the list, the start of the first thing asked.</summary>
    public string Title { get; private set; } = string.Empty;

    /// <summary>The agent's session, null until it says one.</summary>
    public string? Session { get; set; }

    /// <summary>The parent session ID this chat was forked from, cleared once its own session starts.</summary>
    public string? ForkFrom { get; set; }

    public bool Running { get; private set; }

    private int? parent;
    private int depth;

    /// <summary>The chat directly above this one, null for a top-level chat.</summary>
    public int? Parent { get => parent; init => parent = value; }

    /// <summary>The nesting depth used when this chat starts another agent. Detaching resets it to zero.</summary>
    public int Depth { get => depth; init => depth = value; }

    internal void SetFamilyPosition(int? newParent, int newDepth)
    {
        if (parent == newParent && depth == newDepth)
            return;

        bool seen = Seen == Version;
        parent = newParent;
        depth = newDepth;
        Version++;
        if (seen)
            Seen = Version;
    }

    /// <summary>
    /// What it was called by the agent that started it, or renamed to from its card, shown in place of what it was asked
    /// when there is one. Null goes back to what it was asked.
    /// </summary>
    public string? Name { get; set; }

    /// <summary>The most messages a chat keeps, the oldest it has read going first after that.</summary>
    public const int MOST_MAIL = 50;

    private readonly List<HexAgentMail> mail = [];
    private long mailSeen;

    /// <summary>Something about the chat that isn't a row moved (what it used), so what shows it is drawn again.</summary>
    public void Moved() => Version++;

    /// <summary>
    /// Whether its agent's process is still going though its turn was said to be over (a run being started, or one that
    /// carried on of its own), set by whoever runs it. Such a chat isn't done: what it's sent waits for that run to end.
    /// </summary>
    public bool RunGoing
    {
        get;
        set
        {
            if (field == value)
                return;
            field = value;
            Version++;
        }
    }

    /// <summary>The agent's options for this chat alone (the model it was started with), over its extension's settings.</summary>
    public Dictionary<string, string> Options { get; } = new(StringComparer.Ordinal);

    /// <summary>Whether its last turn was stopped rather than finishing.</summary>
    public bool Stopped { get; set; }

    /// <summary>Whether something went wrong in the last turn, an error row since the last thing asked.</summary>
    public bool Failed => failed;

    /// <summary>The version of it somebody last had on screen, it's unread while it's moved on since and isn't running.</summary>
    public int Seen { get; set; }

    /// <summary>Whether it finished a turn since it was last on screen.</summary>
    public bool Unread => !Running && Version != Seen && entries.Count > 0;

    /// <summary>What it's called in a list, its name, or what it was asked.</summary>
    public string Shown => Name is { Length: > 0 } name ? name : Title;

    public long InputTokens { get; set; }
    public long OutputTokens { get; set; }
    public double Cost { get; set; }
    public string? Model { get; set; }

    /// <summary>How much of its context the agent's last call took, what it was reading when it last spoke, 0 when it didn't say.</summary>
    public long ContextUsed { get; set; }

    /// <summary>How much context its model has, 0 when nobody said.</summary>
    public long ContextLimit { get; set; }

    /// <summary>The input tokens read back out of the cache rather than paid for in full, over the whole chat.</summary>
    public long CacheRead { get; set; }

    /// <summary>How many times its context was compacted, the agent summing up what went before to make room.</summary>
    public int Compactions { get; private set; }

    /// <summary>How many tokens the context held before the last compaction and after it, 0 when nobody said.</summary>
    public long CompactedFrom { get; private set; }
    public long CompactedTo { get; private set; }

    /// <summary>How many times a call to the model was tried again after it failed, over the whole chat.</summary>
    public int Retries { get; private set; }

    /// <summary>Where the agent stands against its rate or usage limit, as last said, null while nobody has said.</summary>
    public HexAgentLimit? Limit { get; private set; }

    /// <summary>
    /// Every limit the agent was told of, the latest of each kind (the 5-hour session, the week), since a plan has
    /// several at once and the latest said alone hid the others.
    /// </summary>
    public IReadOnlyDictionary<string, HexAgentLimit> Limits => limits;

    private readonly Dictionary<string, HexAgentLimit> limits = new(StringComparer.Ordinal);

    // The row saying the agent is trying a call again, put right in place while it keeps trying rather than a row a try
    private HexAgentEntry? retrying;

    private long turnStarted;

    /// <summary>How long the last turn took (or the one going on has), in seconds.</summary>
    public double TurnSeconds { get; private set; }

    /// <summary>When the turn going on (or the last one) started, in Environment.TickCount64's milliseconds, 0 before any.</summary>
    public long TurnStarted => turnStarted;

    /// <summary>When its last turn ended in this run of Hex, in Environment.TickCount64's milliseconds, 0 for none (one read back ended before).</summary>
    public long Ended { get; private set; }

    /// <summary>Goes up with every change, the panel redraws when it's moved.</summary>
    public int Version { get; private set; }

    /// <summary>
    /// Whether it's settled into the lists' Finished group, by the person or by itself a while after it finished
    /// (HexAgentListOrder.SettlesNow). Kept with the chat. Another turn, or something waiting on the person, unsettles it.
    /// </summary>
    public bool Settled { get; private set; }

    /// <summary>
    /// When the person last unsettled it, in Environment.TickCount64's milliseconds, 0 for never: it settles by itself
    /// again only that long after, as after it ended.
    /// </summary>
    public long UnsettledAt { get; private set; }

    /// <summary>
    /// Settled into the Finished group, or out of it again. Not a change of what it says, so it isn't made unread by it,
    /// what writes it down goes by <see cref="SettleVersion"/>.
    /// </summary>
    public void Settle(bool settled)
    {
        if (Settled == settled)
            return;
        Settled = settled;
        if (!settled)
            UnsettledAt = Environment.TickCount64;
        SettleVersion++;
    }

    /// <summary>Goes up when it settles or unsettles, for what keeps it written down.</summary>
    public int SettleVersion { get; private set; }

    /// <summary>
    /// Settled as read back from where it was kept, nothing moving for it. One that wasn't settles by itself only the
    /// usual while after now, its turn having ended in a Hex before this one.
    /// </summary>
    public void RestoreSettled(bool settled)
    {
        Settled = settled;
        UnsettledAt = settled ? 0 : Environment.TickCount64;
    }

    /// <summary>Called something else from its card, nothing going back to what it was asked. Kept with the chat.</summary>
    public void Rename(string? name)
    {
        string? named = string.IsNullOrWhiteSpace(name) ? null : name.Trim().ReplaceLineEndings(" ");
        if (named == Name)
            return;
        Name = named;
        Version++;
    }

    public HexAgentPlan? Plan { get; private set; }

    /// <summary>The chat's plan, when each step was done kept with it (HexAgentPlan.Stamped).</summary>
    public void SetPlan(HexAgentPlan plan)
    {
        Plan = HexAgentPlan.Stamped(Plan, plan, DateTimeOffset.UtcNow.ToUnixTimeMilliseconds());
        Version++;
    }

    /// <summary>How many rows have been dropped off the top, for the panel to know its rows from the start.</summary>
    public int Dropped { get; private set; }

    /// <summary>
    /// A chat read back as it was written (HexAgentChatStore), its title and its rows, a tool still going when it was
    /// written taken as having ended with it.
    /// </summary>
    public void Restore(string title, IEnumerable<HexAgentEntry> rows, int dropped = 0)
    {
        Title = title;
        Dropped = dropped;
        entries.Clear();
        foreach (HexAgentEntry row in rows)
        {
            if (row.Kind == HexAgentEntryKind.Tool && row.State == HexAgentToolState.Running)
                row.State = HexAgentToolState.Failed;
            entries.Add(row);
        }

        IndexTurnTools();
        RecomputeFlags();
        Version++;
        Seen = Version;
    }

    /// <summary>
    /// Everything of it let go of but who it is (its id, agent, the chat that started it, its name and options), for it to
    /// start afresh, its rows, its session, its mail and what it used. A new key, the file of its old rows the caller's
    /// to delete by the one it had.
    /// </summary>
    public void Clear()
    {
        Restore(string.Empty, [], 0);
        OnCleared?.Invoke(Id);
        Plan = null;
        Session = null;
        ForkFrom = null;
        Key = Guid.NewGuid().ToString("N");
        InputTokens = OutputTokens = CacheRead = ContextUsed = ContextLimit = 0;
        Cost = 0;
        Model = null;
        Compactions = 0;
        CompactedFrom = CompactedTo = 0;
        Retries = 0;
        retrying = null;
        Limit = null;
        limits.Clear();
        turnStarted = Ended = 0;
        TurnSeconds = 0;
        Running = false;
        Stopped = false;
        LastErrorKind = HexAgentErrorKind.None;
        LastErrorText = null;
        pendingCount = 0;
        Settled = false;
        UnsettledAt = 0;
        mail.Clear();
        Version++;
    }

    /// <summary>A turn started with what somebody asked, the chat named by <paramref name="title"/> (what was asked) the first time.</summary>
    public HexAgentEntry Ask(string prompt, string? title = null, string? askedText = null, string? contextLocation = null)
    {
        if (Title.Length == 0)
        {
            string line = (title ?? prompt).Trim().Split('\n')[0];
            Title = line.Length > 48 ? line[..45] + "..." : line;
        }

        Running = true;
        Stopped = false;
        Settled = false;
        LastErrorKind = HexAgentErrorKind.None;
        LastErrorText = null;
        turnStarted = Environment.TickCount64;
        TurnSeconds = 0;
        return Add(new HexAgentEntry(HexAgentEntryKind.User, prompt) { AskedText = askedText, ContextLocation = contextLocation });
    }

    /// <summary>
    /// Something asked while the turn is going on, for an agent that's steered (more said to it as it works). Queued
    /// until the agent says it took it in, see <see cref="Taken"/>, the turn going on as it was.
    /// </summary>
    public HexAgentEntry Steer(string prompt, string? askedText = null, string? contextLocation = null) =>
        Add(new HexAgentEntry(HexAgentEntryKind.User, prompt) { AskedText = askedText, ContextLocation = contextLocation, Queued = true });

    /// <summary>A person's message to a working agent that isn't queued on Hex, kept as their row in the chat, said once.</summary>
    public HexAgentEntry SayAsPerson(string text)
    {
        HexAgentEntry entry = Steer(text);
        entry.Queued = false;
        Touch(entry);
        return entry;
    }

    /// <summary>
    /// Something asked and still queued taken back out of the chat, to be written again, false when it's gone further. The
    /// rows are drawn again from the start after it, see <see cref="Reshaped"/>.
    /// </summary>
    public bool Withdraw(HexAgentEntry entry)
    {
        if (!entry.Queued || !entries.Remove(entry))
            return false;
        // What was asked taken out, the turn the rows say goes back to the one asked before it
        IndexTurnTools();
        RecomputeFlags();
        Reshaped++;
        Version++;
        return true;
    }

    /// <summary>How many times a row was taken out of the middle, for the panel to draw the chat again from the start.</summary>
    public int Reshaped { get; private set; }

    /// <summary>Whether something asked is still waiting for the agent to take it in.</summary>
    public bool HasQueued
    {
        get
        {
            for (int i = 0; i < entries.Count; i++)
            {
                if (entries[i].Queued)
                    return true;
            }
            return false;
        }
    }

    /// <summary>Resolve the first queued message that matches the prompt, or the oldest when no prompt was given.</summary>
    public bool Taken(string? prompt = null, bool accepted = true)
    {
        HexAgentEntry? taken = null;
        for (int i = 0; i < entries.Count; i++)
        {
            HexAgentEntry entry = entries[i];
            if (entry.Queued && (prompt is null || entry.Text == prompt))
            {
                taken = entry;
                break;
            }
        }
        if (taken is null)
            return false;

        taken.Queued = false;
        taken.Unheard = !accepted;
        Touch(taken);
        return true;
    }

    /// <summary>The turn over, every tool still going and any outstanding pending approvals/questions taken as ended with it.</summary>
    public void Done()
    {
        if (!Running)
        {
            ClearPending();
            return;
        }

        Running = false;
        Ended = Environment.TickCount64;
        TurnSeconds = (Ended - turnStarted) / 1000.0;
        for (int i = 0; i < entries.Count; i++)
        {
            HexAgentEntry entry = entries[i];
            if (entry.Kind == HexAgentEntryKind.Tool && entry.State == HexAgentToolState.Running)
            {
                entry.State = HexAgentToolState.Failed;
                entry.Output ??= "the agent stopped before it said how this went";
                entry.Ended = Ended;
                entry.Version++;
            }
            else if (entry.Queued)
            {
                entry.Queued = false;
                entry.Unheard = true;
                entry.Version++;
            }
            else if (ResolvePendingAsWithdrawn(entry, Ended))
            {
                entry.Version++;
            }
        }
        pendingCount = 0;

        Version++;
    }

    /// <summary>The time of the turn going on brought up to now, for the panel's footer.</summary>
    public void Tick()
    {
        if (Running)
            TurnSeconds = (Environment.TickCount64 - turnStarted) / 1000.0;
    }

    /// <summary>Optional hook registered by the Agentic module to release review baselines when a chat clears.</summary>
    internal static Action<int>? OnCleared { get; set; }

    /// <summary>The approvals a chat's agent is waiting on, oldest first.</summary>
    public static IEnumerable<HexAgentEntry> Approvals(HexAgentChat chat) =>
        chat.Pending.Where(entry => entry.Kind == HexAgentEntryKind.Approval);

    /// <summary>1-based request number of an approval entry in a chat.</summary>
    internal static int RequestNumber(HexAgentChat chat, HexAgentEntry asked)
    {
        int number = 0;
        foreach (HexAgentEntry entry in chat.Entries)
        {
            if (entry.Kind == HexAgentEntryKind.Approval)
                number++;
            if (ReferenceEquals(entry, asked))
                return number;
        }
        return number;
    }

    internal static HexAgentApprovalStatus ApprovalStatus(HexAgentChat chat, HexAgentEntry entry) =>
        new(RequestNumber(chat, entry), ApprovalLine(entry.Text, 300), ApprovalLine(entry.Input ?? string.Empty, 600));

    private static string ApprovalLine(string text, int most)
    {
        string line = text.ReplaceLineEndings(" ").Trim();
        return line.Length > most ? line[..(most - 1)] + "…" : line;
    }

    /// <summary>A chat's state in a word, as the tools and link rows say it.</summary>
    public static string StateWord(HexAgentChat chat) =>
        chat.Running ? (chat.LinkPreparation is { } preparing ? "running (" + preparing + ")" : "running") : chat.RunGoing ? "running (its turn ended but its process goes on, hex_agent_restart if it's stuck)"
        : chat.Stopped ? "stopped" : chat.Failed ? "failed" : chat.Entries.Count == 0 ? "new" : "done";

    /// <summary>Something about a row changed (opened, closed), for the panel to redraw it.</summary>
    public void Touch(HexAgentEntry entry)
    {
        entry.Version++;
        Version++;
    }
}
