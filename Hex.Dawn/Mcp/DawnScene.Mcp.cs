using System.Collections.Concurrent;
using System.Text.Json.Nodes;

namespace Hex.Dawn;

// Hex's MCP server, agents driving the editor the way somebody at it would. Off unless mcp_server is on (or Hex was
// started with --mcp), and then a pipe only this user on this machine can open, behind a token in the settings folder
// (Hex.Core's McpPipeHost and McpDiscovery). The calls come in on the pipe's threads and wait in a queue for the editor's
// own thread, which runs them a tick at a time (a click is a move, a press and a let go) and wakes itself for them, so an
// idle Hex answers at once. While an agent is connected the status bar says so. Off, all a tick costs is a null check.
internal sealed partial class DawnScene
{
    // The one Hex scene in the process with the server up, a Dawn made for the terminal's window too mustn't put up another
    private static DawnScene? mcpOwner;

    private McpPipeHost? mcpHost;
    private McpListing? mcpListing;
    private HexMcpTools? mcpTools;
    private StatusItem mcpItem = null!;
    private readonly ConcurrentQueue<HexMcpCall> mcpCalls = new();
    private HexMcpCall? mcpCurrent;

    // The calls stepped alongside the one going on (HexMcpCall.Alongside), as they come and as they're going
    private readonly ConcurrentQueue<HexMcpCall> mcpAlongsideIn = new();
    private readonly List<HexMcpCall> mcpAlongside = [];
    private volatile bool mcpChanged;
    private int mcpClientsShown;

    // Whether a call of an agent was going the last tick, what the robot breathes for
    private bool mcpCalling;

    // When an agent was last on, the item stays a while after so a client that connects for every call (hexmcp, a
    // script) doesn't have the status bar jumping about as the item comes and goes
    private const long MCP_LINGER_MS = 15_000;
    private long mcpLastOn;

    /// <summary>The status bar's item and the server, when the settings or the command line say so.</summary>
    private void BuildMcp()
    {
        // The Explain and Change with Agent commands, and the status bar's agents, none of them with Agentic off
        if (AgenticEnabled)
            BuildAgent();
        mcpItem = statusBar.Add("$(robot)", right: true, pressed: () =>
        {
            OpenSettings(null);
            settingsView?.Reveal("mcp_server");
        }, tooltip: Said("mcp.status_tip", ("clients", string.Empty)));
        mcpItem.IsVisible = () => mcpClientsShown > 0 || System.Environment.TickCount64 - mcpLastOn < MCP_LINGER_MS;
        ApplyMcp();
        if (AgenticEnabled)
            BuildAgentsItem();
    }

    /// <summary>
    /// Whether the server should be up, the setting or --mcp, never for a run of checks. A self test goes by --mcp alone
    /// (the typing suite timed with the server up and idle), the settings it reads are nobody's.
    /// </summary>
    private bool McpWanted => ((settings.McpServer && !options.SelfTest) || options.Mcp) && options.Check.Length == 0;

    /// <summary>The server put up or taken down to match the setting, as its row changes or the file is read again.</summary>
    internal void ApplyMcp()
    {
        if (McpWanted && mcpHost is null)
            StartMcp();
        else if (!McpWanted && mcpHost is not null)
        {
            StopMcp();
            Say(Said("mcp.stopped"));
        }
    }

    /// <summary>Puts the server up, its pipe listening and its file written for the bridge to find. True when it's up.</summary>
    internal bool StartMcp()
    {
        if (mcpHost is not null)
            return true;
        if (mcpOwner is not null && mcpOwner != this)
            return false;

        // The server is a named pipe for a client on the same machine to reach, a tablet has no such client
        if (!HexHost.Pipes)
        {
            Say($"The MCP server needs a client on the same machine to reach it over a named pipe, and Hex on {HexHost.Name} has none.", error: true);
            return false;
        }

        try
        {
            int pid = System.Environment.ProcessId;
            mcpTools ??= new HexMcpTools(this);
            string token = McpDiscovery.NewToken();
            mcpHost = new McpPipeHost(McpDiscovery.PipeOf(pid), token, MakeMcpServer)
            {
                Changed = () =>
                {
                    mcpChanged = true;
                    Engine.WindowManager.Wake();
                }
            };

            mcpListing = new McpListing(pid, mcpHost.Pipe, token, McpFolders());
            McpDiscovery.Write(mcpListing);
            mcpOwner = this;
            AppDomain.CurrentDomain.ProcessExit -= ForgetMcpFile;
            AppDomain.CurrentDomain.ProcessExit += ForgetMcpFile;
            Say(Said("mcp.started"));
            Console.WriteLine($"[Hex] the MCP server for agents is up on the pipe {mcpHost.Pipe}");
            return true;
        }
        catch (Exception e)
        {
            Say(Said("mcp.failed", ("why", e.Message)), error: true);
            StopMcp();
            return false;
        }
    }

    /// <summary>Takes the server down, its clients cut off, its file gone and the calls still waiting told so.</summary>
    internal void StopMcp()
    {
        mcpHost?.Dispose();
        mcpHost = null;
        if (mcpListing is not null)
            McpDiscovery.Remove(mcpListing.Pid);
        mcpListing = null;
        if (mcpOwner == this)
            mcpOwner = null;

        while (mcpCalls.TryDequeue(out HexMcpCall? waiting))
            waiting.Finish(McpToolResult.Error("Hex's MCP server was switched off."));
        mcpCurrent?.Finish(McpToolResult.Error("Hex's MCP server was switched off."));
        mcpCurrent = null;
        while (mcpAlongsideIn.TryDequeue(out HexMcpCall? coming))
            coming.Finish(McpToolResult.Error("Hex's MCP server was switched off."));
        foreach (HexMcpCall going in mcpAlongside)
            going.Finish(McpToolResult.Error("Hex's MCP server was switched off."));
        mcpAlongside.Clear();
        agentPointer.Release();
        mcpChanged = true;
    }

    private static void ForgetMcpFile(object? sender, EventArgs e) => McpDiscovery.Remove(System.Environment.ProcessId);

    /// <summary>A server for one client, its tools the editor's, those about agents told which chat it's for when it's one's.</summary>
    private McpServer MakeMcpServer(string? tag)
    {
        // Without the agents' tools there's no telling a client about starting agents of its own
        string usual = Said(!AgenticEnabled ? "mcp.instructions_plain" : "mcp.instructions");
        if (AgenticEnabled)
            usual += "\n\n" + HexAgentProfiles.INLINE_GRAPHICS_RULES + " " + HexAgentProfiles.GRAPHICS_TOOL_RULES;
        int? resolvedChat = ResolveChatTag(tag);
        bool chatBound = resolvedChat is { } chat;
        // A chat's own connection can write its Plan tab, so its agent is told how that tab is kept, for a system that
        // reads the server's instructions rather than being told in its prompt (Antigravity). Others aren't offered it
        if (chatBound && AgenticEnabled)
            usual += "\n\n" + HexAgentProfiles.PLAN_RULES;
        IMcpTools tools = chatBound ? new HexMcpCaller(mcpTools!, resolvedChat!.Value) : mcpTools!;
        var server = new McpServer(tools, "hex", HexAbout.Version, usual)
        {
            // An agent system an extension said (hex.agent) has its own said after Hex's, picked by who the client is
            InstructionsFor = client => HexAgentProfiles.InstructionsFor(client, usual),
            Resources = HarnessResources()
        };
        if (chatBound && agentic?.ToolsetsForChat(resolvedChat!.Value) is { Count: > 0 } scopedSets)
            server.SetEnabledGroups(scopedSets, notify: false);
        return server;
    }

    internal int? ResolveChatTag(string? tag)
    {
        if (string.IsNullOrWhiteSpace(tag))
            return null;
        if (agentic?.ResolveChatTag(tag) is { } matched)
            return matched;
        string trimmed = tag.Trim();
        int colon = trimmed.IndexOf(':');
        string idPart = colon >= 0 ? trimmed[..colon] : trimmed;
        return int.TryParse(idPart, System.Globalization.NumberStyles.Integer, System.Globalization.CultureInfo.InvariantCulture, out int id) && id > 0 ? id : null;
    }

    /// <summary>The folders of the workspace, what the bridge picks a Hex by.</summary>
    private string[] McpFolders() => harnessRoots = [.. explorer.workspace.Folders];

    /// <summary>Whether the workspace's open folders match what was last published, without allocating.</summary>
    private static bool McpFoldersMatch(IReadOnlyList<string> current, string[] published)
    {
        if (current.Count != published.Length)
            return false;

        for (int i = 0; i < current.Count; i++)
        {
            if (!PlatformPaths.Comparer.Equals(current[i], published[i]))
                return false;
        }

        return true;
    }

    /// <summary>A call from a client, queued for the next tick, the editor woken for it. From the pipe's threads.</summary>
    internal void QueueMcp(HexMcpCall call)
    {
        (call.Alongside ? mcpAlongsideIn : mcpCalls).Enqueue(call);
        Engine.WindowManager.Wake();

        // The editor isn't drawn while Dusk is on screen. A call that drives the editor brings it back, one about agents or
        // the harness runs in the background step and leaves the person in Dusk
        if (call.NeedsEditor)
            Hex.Shell.HexModes.Bring(Hex.Shell.HexMode.Dawn);
    }

    /// <summary>
    /// Every tick, the calls run a step at a time, the pointer handed back once the real mouse moves, the status bar and
    /// the bridge's file brought up to date. Nothing at all while the server is off and nothing is waiting.
    /// </summary>
    private void UpdateMcp(float dt)
    {
        if (mcpHost is null && mcpCurrent is null && mcpCalls.IsEmpty && mcpAlongside.Count == 0 && mcpAlongsideIn.IsEmpty && !agentPointer.Taken)
            return;

        agentPointer.Update(Engine.Input.Mouse.Position);
        RunMcpCalls();

        // The robot breathes while an agent's call is going, so it's plain it's doing something to Hex right now
        bool calling = mcpCurrent is not null || !mcpCalls.IsEmpty || mcpAlongside.Count > 0 || !mcpAlongsideIn.IsEmpty;
        if (calling != mcpCalling)
        {
            mcpCalling = calling;
            mcpChanged = true;
        }

        if (mcpChanged)
        {
            mcpChanged = false;
            IReadOnlyList<string> clients = mcpHost?.Clients ?? [];
            if (clients.Count > mcpClientsShown && clients.LastOrDefault() is { } newest && newest != "connecting")
                Say(Said("mcp.connected", ("client", newest)));
            mcpClientsShown = clients.Count;
            mcpLastOn = System.Environment.TickCount64;
            string robot = mcpCalling ? "$(robot~breathe)" : "$(robot)";
            mcpItem.Text = clients.Count > 1 ? $"{robot} {Said("mcp.status_many", ("count", clients.Count.ToString()))}" : $"{robot} {Said("mcp.status")}";
            mcpItem.Tooltip = Said("mcp.status_tip", ("clients", string.Join(", ", clients)));
        }

        // The folders open now, for a client started in one of them to find this Hex. Compared in-place so idle ticks
        // allocate nothing, and published immediately whenever the folder list actually changes
        if (mcpListing is not null && !McpFoldersMatch(explorer.workspace.Folders, mcpListing.Folders))
        {
            string[] folders = McpFolders();
            mcpListing = mcpListing with { Folders = folders };
            try
            {
                McpDiscovery.Write(mcpListing);
            }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException)
            {
            }
        }
    }

    /// <summary>
    /// The call going on taken a step further, and the next ones started when it's done. A call that's waiting on
    /// something (a tick, a dialog, a file) says so by yielding nothing, and the editor's woken for its next step.
    /// </summary>
    private void RunMcpCalls(bool behind = false)
    {
        RunMcpAlongside(behind);
        for (int started = 0; started < 8; started++)
        {
            if (mcpCurrent is null)
            {
                // Behind Dusk the calls are taken in order up to the first that drives the editor, which waits for it to
                // come back (its queueing asked for that)
                if (behind && mcpCalls.TryPeek(out HexMcpCall? next) && next.NeedsEditor)
                {
                    Hex.Shell.HexModes.Bring(Hex.Shell.HexMode.Dawn);
                    return;
                }

                if (!mcpCalls.TryDequeue(out mcpCurrent))
                    return;
            }

            if (!mcpCurrent.Step())
            {
                // Waiting on the next tick, which comes a tick from now rather than an idle tick's while later. Woken for it
                // instead, an idle loop made the next one at once and the one after that, two thousand ticks a second of a
                // core spinning for as long as a call waited on something (hex_wait_for while Hex was busy)
                Engine.WindowManager.NoteChange();
                return;
            }

            mcpCurrent = null;
        }
    }

    /// <summary>
    /// The calls that don't wait their turn a step each, an edit or a language server's answer going on while a call
    /// that drives the editor (or waits on a server) is, so an edit is made the tick after it comes whatever's ahead of it.
    /// </summary>
    private void RunMcpAlongside(bool behind)
    {
        while (mcpAlongsideIn.TryDequeue(out HexMcpCall? coming))
            mcpAlongside.Add(coming);
        if (mcpAlongside.Count == 0)
            return;

        for (int i = mcpAlongside.Count - 1; i >= 0; i--)
        {
            HexMcpCall call = mcpAlongside[i];
            if (behind && call.NeedsEditor)
                continue;
            if (call.Step())
                mcpAlongside.RemoveAt(i);
        }

        if (mcpAlongside.Count > 0)
            Engine.WindowManager.NoteChange();
    }

    internal string? AgenticScopeViolation(int caller, string toolName, JsonObject arguments) =>
        agentic?.ScopeViolationFor(caller, toolName, arguments);

    /// <summary>Whether an agent is connected right now, for the self test.</summary>
    internal int McpClients => mcpHost?.Clients.Count ?? 0;

    /// <summary>The tools, for the self test to call the way a client would.</summary>
    internal HexMcpTools McpTools => mcpTools ??= new HexMcpTools(this);
}

/// <summary>
/// One call of a tool waiting for, or running on, the editor's thread. The tool is a run of steps (an iterator), each step
/// on its own tick, null for "not yet" and a result for done. It's given up on past its deadline or when cancelled.
/// </summary>
internal sealed class HexMcpCall(string name, IEnumerator<McpToolResult?> run, float timeout, CancellationToken cancel,
    int? chat = null, bool needsEditor = true, bool alongside = false)
{
    private readonly TaskCompletionSource<McpToolResult> done = new(TaskCreationOptions.RunContinuationsAsynchronously);
    private readonly long deadline = System.Environment.TickCount64 + (long)(timeout * 1000.0f);
    private bool started;
    private McpToolResult? soFar;

    public Task<McpToolResult> Done => done.Task;

    /// <summary>Whether it has to have the editor on screen, false for one that runs as well while Dusk is up.</summary>
    public bool NeedsEditor => needsEditor;

    /// <summary>
    /// Whether it's stepped alongside the call going on rather than after it, for a tool that doesn't drive the editor
    /// (an edit, a language server's answer): hex_edit queued behind a hex_calls waiting on csharp-ls timed out unstarted.
    /// </summary>
    public bool Alongside => alongside;

    /// <summary>The next step, true once the call is over (done, failed, timed out or cancelled).</summary>
    public bool Step()
    {
        if (done.Task.IsCompleted)
            return true;

        if (cancel.IsCancellationRequested)
            return Finish(McpToolResult.Error($"{name} was cancelled."));

        if (System.Environment.TickCount64 > deadline)
        {
            // What it had done is the answer when it had done something, its edit landed and only the waiting after was cut
            if (soFar is not null)
                return Finish(McpToolResult.Text($"{soFar.AllText()}\n(What came after wasn't waited for, {name} ran out of its {timeout:0.#} s. The change above was made.)"));
            return Finish(McpToolResult.Error(started
                ? $"{name} timed out after {timeout:0.#} seconds."
                : $"{name} timed out after {timeout:0.#} seconds waiting for the editor to take it, it never started and nothing was done."));
        }

        // The editor's thread runs every client's calls, so who's calling is said for this step and taken back after it
        McpServer.CallingChat.Value = chat;
        started = true;

        // What the step does is the agent's, the panel under the editor isn't brought up for it, unless it drives the
        // screen the way a person does (HexPanelReveal)
        using HexPanelReveal.Scope asking = HexPanelReveal.DrivesScreen(name) ? default : HexPanelReveal.AsAgent();
        try
        {
            if (!run.MoveNext())
                return Finish(soFar is not null ? McpToolResult.Text(soFar.AllText()) : McpToolResult.Error($"{name} said nothing."));
            if (run.Current is { SoFar: true } partial)
            {
                soFar = partial;
                return false;
            }
            if (run.Current is { } result)
                return Finish(result);
            return false;
        }
        catch (Exception e)
        {
            return Finish(McpToolResult.Error($"{name} went wrong, {e.GetType().Name}: {e.Message}"));
        }
        finally
        {
            McpServer.CallingChat.Value = null;
        }
    }

    /// <summary>Ends the call with a result, true so a step can return it.</summary>
    public bool Finish(McpToolResult result)
    {
        if (done.TrySetResult(result))
            run.Dispose();
        return true;
    }
}

/// <summary>
/// A tool of Hex's, what tools/list says of it and how it runs. Most run on the editor's thread a step a tick (Run),
/// one that has nothing of the editor's to touch and takes its time runs off it (RunAway, the self test in a Hex of its own).
/// NeedsEditor false is for a tool that works as well with Dusk on screen (the agents' and the harness's), so calling it
/// doesn't pull the editor forward. TakesCaller has the calling chat put in its arguments as the agents' tools have it.
/// </summary>
internal sealed record HexMcpTool(McpTool Meta, Func<JsonObject, IEnumerable<McpToolResult?>>? Run, float Timeout = 30.0f,
    Func<JsonObject, CancellationToken, Task<McpToolResult>>? RunAway = null, bool NeedsEditor = true, bool TakesCaller = false, bool Alongside = false);

/// <summary>
/// The tools as the agent of a chat of the Agents panel sees them, the tools about agents told which chat is calling
/// (in the arguments, as <see cref="CALLER"/>), so the agents it starts are its own. Whatever a client says there is
/// put right first.
/// </summary>
internal sealed class HexMcpCaller(HexMcpTools tools, int chat) : IMcpTools
{
    public const string CALLER = "_hex_caller";

    public IReadOnlyList<McpTool> Tools => tools.ChatTools;

    public Task<McpToolResult> Call(string name, JsonObject arguments, CancellationToken cancel) => tools.CallAs(name, arguments, cancel, chat);
}

/// <summary>The editor's tools as a client sees them, every call queued for the editor's thread (DawnScene.Mcp).</summary>
internal sealed class HexMcpTools : IMcpTools
{
    private readonly DawnScene hex;
    private sealed record Catalog(Dictionary<string, HexMcpTool> ByName, IReadOnlyList<McpTool> Chat, IReadOnlyList<McpTool> Public);
    private volatile Catalog catalog;

    /// <summary>The tools as a client that isn't a chat's sees them, without those that only write a chat's own (hex_plan_update).</summary>
    public IReadOnlyList<McpTool> Tools => catalog.Public;

    /// <summary>Every tool, as a chat's own connection sees them.</summary>
    public IReadOnlyList<McpTool> ChatTools => catalog.Chat;

    // What only a chat's agent can do, there being no chat to do it to on another connection
    private static readonly HashSet<string> CHAT_ONLY = ["hex_plan_update"];

    public HexMcpTools(DawnScene hex)
    {
        this.hex = hex;
        catalog = BuildCatalog();
    }

    public void Refresh() => catalog = BuildCatalog();

    private Catalog BuildCatalog()
    {
        var all = hex.McpToolList();
        McpTool[] chat = [.. all.Select(tool => tool.Meta)];
        return new(all.ToDictionary(tool => tool.Meta.Name, StringComparer.Ordinal), chat,
            [.. chat.Where(tool => !CHAT_ONLY.Contains(tool.Name))]);
    }

    public Task<McpToolResult> Call(string name, JsonObject arguments, CancellationToken cancel) => CallAs(name, arguments, cancel, null);

    /// <summary>A call, from the agent of a chat when there's one (see <see cref="HexMcpCaller"/>).</summary>
    public Task<McpToolResult> CallAs(string name, JsonObject arguments, CancellationToken cancel, int? caller)
    {
        arguments.Remove(HexMcpCaller.CALLER);

        // Set for every call, null included, so one client's chat never stays behind for the next call on the same flow
        McpServer.CallingChat.Value = caller;
        if (!catalog.ByName.TryGetValue(name, out HexMcpTool? tool))
            return Task.FromResult(McpToolResult.Error($"There's no tool called {name}."));

        if (caller is { } scoped && hex.LinkScopePrivateAgentCall(scoped, name, arguments) is { } rejected)
            return Task.FromResult(McpToolResult.Error(rejected));

        if (caller is { } scopeChat && hex.AgenticScopeViolation(scopeChat, name, arguments) is { } outOfScope)
            return Task.FromResult(McpToolResult.Error(outOfScope));

        if (caller is { } chat && (tool.TakesCaller || name.StartsWith("hex_agent", StringComparison.Ordinal)))
            arguments[HexMcpCaller.CALLER] = chat;

        // The file an agent's edit is about to change kept as it is, what its hunks are reviewed against after
        if (caller is { } editor)
            hex.ReviewObserve(editor, name, arguments);

        if (caller is { } agent && hex.LinkPreparePrivateAgentPath(agent, name, arguments, cancel) is { } prepare)
            return AfterPrivateRepository(prepare);
        return Run();

        Task<McpToolResult> Run()
        {
            if (tool.RunAway is { } away)
                return away(arguments, cancel);

            // A call that says how long it may wait (wait_for's timeout) gets that and a little more
            float timeout = arguments.Number("timeout") is { } asked ? (float)Math.Clamp(asked, 0.1, 600.0) + 5.0f : tool.Timeout;
            var call = new HexMcpCall(name, tool.Run!(arguments).GetEnumerator(), timeout, cancel, caller, tool.NeedsEditor, tool.Alongside);
            hex.QueueMcp(call);
            return call.Done;
        }

        async Task<McpToolResult> AfterPrivateRepository(Task<string?> prepare)
        {
            string? failure = await prepare;
            return failure is null ? await Run() : McpToolResult.Error(failure);
        }
    }
}
