using System.Text.Json.Nodes;

using Horizon.UI.Components;

namespace Hex.Dawn;

// The agent harness's tools, finding code fast and cheap (Hex.Core's HexCodeIndex does the finding). They touch nothing
// of the editor's, so they all run off its thread and answer while it's busy. The index is made the first time an agent
// asks something, kept on disk between runs, and handed what the language servers of the open files say they declare.
// What changed is a resource a client can subscribe to as well as a tool. docs/agent-harness-plan.md has the why of it.
internal sealed partial class DawnScene
{
    // The resource a client subscribes to for what changed
    internal const string HARNESS_CHANGES = "hex://harness/changes";

    // How often the open files are looked at for symbols their servers haven't been asked for yet, in seconds
    private const float HARNESS_SYMBOLS_EVERY = 3.0f;

    private HexCodeIndex? harness;

    // Its cache written as the process ends, taken off as the editor is put away (DawnScene.Resident)
    private EventHandler? harnessExit;

    // The workspace's folders for the index, written on the editor's thread and read on the pipe's
    private volatile string[] harnessRoots = [];

    // What the servers were last asked about each open file, its length and time, so a file is asked once a change
    private readonly Dictionary<string, (long Length, long Written)> harnessAsked = new(StringComparer.OrdinalIgnoreCase);
    private float harnessSymbolsWait;

    /// <summary>The index, made the first time it's wanted, its cache in Hex's settings folder unless it's testing itself.</summary>
    internal HexCodeIndex Harness
    {
        get
        {
            if (harness is { } made)
                return made;

            harness = new HexCodeIndex(() => harnessRoots, options.SelfTest ? null : Hex.Core.HexData.HarnessCache);
            AppDomain.CurrentDomain.ProcessExit += harnessExit = (_, _) => harness?.SaveCache();
            return harness;
        }
    }

    /// <summary>
    /// The C# interfaces the index knows, those in the folders nearest a file first, for warming a server's derived types
    /// (HexLanguages.Warm). The index looked at first, off the editor's thread: an agent's first question walks it anyway.
    /// </summary>
    private static IEnumerable<(string Path, int Line, int Column)> InterfacesNear(HexCodeIndex harness, string file)
    {
        HexIndexSnapshot index = harness.Current();

        static int Shared(string a, string b)
        {
            int at = 0;
            while (at < a.Length && at < b.Length && char.ToUpperInvariant(a[at]) == char.ToUpperInvariant(b[at]))
                at++;
            return at;
        }

        return index.Files.Where(each => each.Extension == ".cs" && index.InProject(each))
            .SelectMany(each => each.Symbols.Where(symbol => symbol.Kind == "interface").Select(symbol => (each.Path, symbol.Line, symbol.Column)))
            .OrderByDescending(found => Shared(found.Path, file)).ToList();
    }

    private IEnumerable<HexMcpTool> HarnessTools()
    {
        // A schema's node can only be in one schema, so each tool gets its own
        static (string, JsonObject) Max() => ("max_chars", McpSchema.Integer("Stay under this many characters, the agent's profile says how many when it isn't said (8000 usually)."));
        return
        [
            Harnessed(new McpTool("hex_map", "Workspace map",
                "The workspace's folders as a tree a few levels down, with how many files of each language and the main types declared in each. Start here in a codebase you don't know.",
                McpSchema.Object([
                    ("under", McpSchema.String("Only this folder, a path inside the workspace.")),
                    ("depth", McpSchema.Integer("How many folders down, 2 by default.")), Max()]), ReadOnly: true),
                (index, args, budget) => index.Map(args.String("under"), Math.Clamp(args.Integer("depth") ?? 2, 0, 8), budget)),

            Harnessed(new McpTool("hex_files", "Find files",
                "Files by part of their name or path, best first, with their line counts. Words between spaces or slashes all have to fit. Use it in place of ls, find, dir, Get-ChildItem or Glob.",
                McpSchema.Object([
                    ("query", McpSchema.String("Part of a file's name or path, \"mcp schema\" or \"Agents/Mcp\".")),
                    ("path", McpSchema.String("Only files whose path inside the workspace starts with this.")),
                    ("most", McpSchema.Integer("At most this many, 30 by default.")), Max()], "query"), ReadOnly: true),
                (index, args, budget) => index.Files(args.String("query") ?? string.Empty, Math.Clamp(args.Integer("most") ?? 30, 1, 500), budget, args.String("path"))),

            new(new McpTool("hex_symbols", "Find declarations",
                "Where things are declared by name, ranked (exact, other case, start of the name, its capitals like QM for QueueMcp, anywhere in it). Container.Name narrows to what's in something. One line each, path:line kind Container.Name and the declaration. Use before grep.",
                McpSchema.Object([
                    ("query", McpSchema.String("A name or part of one, or Container.Name.")),
                    ("kind", McpSchema.String("Only this kind, type, member, class, interface, struct, enum, method, property, field.")),
                    ("path", McpSchema.String("Only files whose path inside the workspace starts with this.")),
                    ("most", McpSchema.Integer("At most this many, 25 by default.")),
                    ("link_locations", McpSchema.Flag("Return JSON locations within the advertised Link workspace, with zero-based lines.")),
                    ("format", McpSchema.OneOf("Output format: text (default) or json (includes structuredContent).", "text", "json")), Max()], "query"), ReadOnly: true),
                null, RunAway: (arguments, cancel) =>
                {
                    int budget = HexAgentProfiles.BudgetFor(McpServer.CallingClient.Value, arguments.Integer("max_chars"));
                    int? caller = McpServer.CallingChat.Value;
                    bool jsonFormat = string.Equals(arguments.String("format"), "json", StringComparison.OrdinalIgnoreCase);
                    return Task.Run(() =>
                    {
                        HexCodeIndex index = LinkAgentIndex(caller);
                        if (arguments.Flag("link_locations"))
                        {
                            HexAnswer linkAns = LinkSymbolLocations(index, arguments);
                            return linkAns.Failed ? McpToolResult.Error(linkAns.Text) : McpToolResult.Text(linkAns.Text);
                        }
                        if (jsonFormat)
                            return SymbolsAsJson(index, arguments);
                        HexAnswer said = index.Symbols(arguments.String("query") ?? string.Empty, arguments.String("kind"), arguments.String("path"), Math.Clamp(arguments.Integer("most") ?? 25, 1, 500), budget);
                        return said.Failed ? McpToolResult.Error(said.Text) : McpToolResult.Text(said.Text);
                    }, cancel);
                }),

            Harnessed(new McpTool("hex_search", "Search code",
                "Search the workspace's text, ranked rather than in file order. Declarations of what was asked first (marked *), then files by name and how many places they have, places grouped under their file, lines cut short around the match. Use it in place of grep, rg, findstr, Select-String or Grep.",
                McpSchema.Object([
                    ("query", McpSchema.String("What to look for.")),
                    ("regex", McpSchema.Flag("The query is a .NET regular expression.")),
                    ("match_case", McpSchema.Flag("Upper and lower case count.")),
                    ("whole_word", McpSchema.Flag("Only whole words.")),
                    ("glob", McpSchema.String("Only files that fit this glob, \"*.cs\" or \"Hex.Core/**\", a comma between several.")),
                    ("context", McpSchema.Integer("Lines either side of each place, 0 to 5, 0 by default.")),
                    ("most", McpSchema.Integer("At most this many places, 60 by default.")), Max()], "query"), ReadOnly: true),
                (index, args, budget) => index.Search(args.String("query") ?? string.Empty, args.Flag("regex"), args.Flag("match_case"), args.Flag("whole_word"),
                    args.String("glob"), args.Integer("context") ?? 0, Math.Clamp(args.Integer("most") ?? 60, 1, 2000), budget)),

            Harnessed(new McpTool("hex_refs", "Where a name is used",
                "Every use of a name across the workspace, found by its whole word in the index outside comments and strings, no file open and no language server. Declarations marked *, grouped by file. For the exact symbol at a place in the open file, hex_references.",
                McpSchema.Object([
                    ("name", McpSchema.String("The name, or Container.Name for its declarations in Container and its uses on a Container (by text, approximate).")),
                    ("glob", McpSchema.String("Only files that fit this glob.")),
                    ("most", McpSchema.Integer("At most this many places, 80 by default.")), Max()], "name"), ReadOnly: true),
                (index, args, budget) => index.References(args.String("name") ?? string.Empty, args.String("glob"), Math.Clamp(args.Integer("most") ?? 80, 1, 2000), budget)),

            Harnessed(new McpTool("hex_read", "Read a declaration",
                "Read one declaration out of a file by its name, a method or a class with the comments above it to where it ends, instead of the whole file. Or lines of a file by range. Line numbers in front. Without a path the best declaration of that name anywhere. Use it in place of cat, head, tail, Get-Content or reading a whole file to see one part of it.",
                McpSchema.Object([
                    ("path", McpSchema.String("The file, inside the workspace or whole, or just its name when only one file has it.")),
                    ("symbol", McpSchema.String("The name of what to read, Name or Container.Name.")),
                    ("start_line", McpSchema.Integer("First line, for a range, 1 is the first.")),
                    ("end_line", McpSchema.Integer("Last line, inclusive.")),
                    ("numbers", McpSchema.Flag("Line numbers in front, true by default.")), Max()]), ReadOnly: true),
                (index, args, budget) => index.Read(args.String("path"), args.String("symbol"), args.Integer("start_line"), args.Integer("end_line"), args.Flag("numbers", true), budget)),

            Harnessed(new McpTool("hex_read_batch", "Read multiple declarations or ranges",
                "Read up to 20 declarations or line ranges across one or more files in a single call, sharing the character budget cleanly. Cuts multi-file exploration round-trips.",
                McpSchema.Object([
                    ("items", new JsonObject
                    {
                        ["type"] = "array",
                        ["items"] = McpSchema.Object([
                            ("path", McpSchema.String("The file, inside the workspace or whole.")),
                            ("symbol", McpSchema.String("Optional declaration name, Name or Container.Name.")),
                            ("start_line", McpSchema.Integer("Optional first line (1-based).")),
                            ("end_line", McpSchema.Integer("Optional last line (inclusive)."))])
                    }),
                    ("numbers", McpSchema.Flag("Line numbers in front, true by default.")), Max()], "items"), ReadOnly: true),
                ReadBatch),

            Harnessed(new McpTool("hex_skim", "Skim files",
                "What files are without reading them, each its size, language, the summary or comment it starts with and its outline with line numbers. Several files at once, a comma between them, or a glob. Use it in place of opening files to find out what they are.",
                McpSchema.Object([
                    ("paths", McpSchema.String("The files, a comma between them, or a glob like \"Hex.Core/Mcp/*.cs\".")),
                    ("depth", McpSchema.Integer("How deep the outline goes, 0 is only the top, 2 by default.")), Max()], "paths"), ReadOnly: true),
                (index, args, budget) => index.Skim(args.String("paths") ?? string.Empty, Math.Clamp(args.Integer("depth") ?? 2, 0, 10), budget)),

            Harnessed(new McpTool("hex_changes", "What changed",
                "The files that came, changed or went since an index generation (every harness answer ends with the generation it's of). For catching up without reading again.",
                McpSchema.Object([("since", McpSchema.Integer("The generation to go from.")), Max()], "since"), ReadOnly: true),
                (index, args, budget) => index.Changes(args.Integer("since") ?? 0, budget)),

            new(new McpTool("hex_harness_stats", "Harness stats",
                "What the harness was asked (all-time or for one chat this session): calls, cache hits, characters handed back by tool, and token savings against grep/full-file reads.",
                McpSchema.Object([
                    ("scope", McpSchema.OneOf("Scope: 'all' (default) for global + per-chat summary, or 'chat' for a single agent chat.", "all", "chat")),
                    ("chat_id", McpSchema.Integer("Optional chat ID for scope='chat' (defaults to your own chat).")),
                    ("format", McpSchema.OneOf("Output format: text (default) or json (includes structuredContent).", "text", "json"))]), ReadOnly: true),
                null, RunAway: (args, _) =>
                {
                    HexCodeIndex index = Harness;
                    HexAgentProfile? profile = HexAgentProfiles.For(McpServer.CallingClient.Value);
                    int? callingChat = McpServer.CallingChat.Value;
                    int? requestedChat = args.Integer("chat_id");
                    string scope = (args.String("scope") ?? (requestedChat is not null ? "chat" : "all")).Trim().ToLowerInvariant();
                    bool jsonFormat = string.Equals(args.String("format"), "json", StringComparison.OrdinalIgnoreCase);

                    if (scope == "chat")
                    {
                        int? targetChat = requestedChat ?? callingChat;
                        if (targetChat is not { } cid)
                            return Task.FromResult(McpToolResult.Error("No calling chat ID detected; pass chat_id explicitly or use scope='all'."));

                        JsonObject payload = index.Stats.ToJson(cid);
                        payload["indexedFiles"] = index.Current().Files.Length;
                        payload["generation"] = index.Generation;
                        return Task.FromResult(jsonFormat
                            ? McpToolResult.Text(payload.ToJsonString(), payload)
                            : McpToolResult.Text(index.Stats.DescribeChat(cid), payload));
                    }

                    JsonObject allPayload = index.Stats.ToJson();
                    allPayload["indexedFiles"] = index.Current().Files.Length;
                    allPayload["fromCache"] = index.FromCache;
                    allPayload["generation"] = index.Generation;
                    allPayload["client"] = McpServer.CallingClient.Value ?? "unknown";
                    if (callingChat is { } c)
                        allPayload["callingChat"] = c;
                    if (jsonFormat)
                        return Task.FromResult(McpToolResult.Text(allPayload.ToJsonString(), allPayload));

                    string chatNote = callingChat is { } me ? "\n" + index.Stats.DescribeChat(me) : string.Empty;
                    return Task.FromResult(McpToolResult.Text($"{index.Current().Files.Length} files indexed, {index.FromCache} of them out of the cache on disk, generation {index.Generation}."
                        + $" You are {McpServer.CallingClient.Value ?? "a client"}{(callingChat is { } chat ? $" in chat {chat}" : string.Empty)}, {(profile is null ? "with no agent profile" : $"profile {profile.Name}")}, budget {HexAgentProfiles.BudgetFor(McpServer.CallingClient.Value, null)} characters.\n"
                        + index.Stats.Describe() + chatNote, allPayload));
                })
        ];
    }

    private static McpToolResult SymbolsAsJson(HexCodeIndex index, JsonObject args)
    {
        string query = (args.String("query") ?? string.Empty).Trim();
        if (query.Length == 0)
            return McpToolResult.Error("Say a name, or part of one, in query.");

        int most = Math.Clamp(args.Integer("most") ?? 25, 1, 500);
        HexIndexSnapshot snapshot = index.Current();
        List<(HexIndexedFile File, HexSymbol Symbol, int Score)> found = HexCodeIndex.FindSymbols(snapshot, query, args.String("kind"), args.String("path"));
        var items = new JsonArray();
        foreach (var (file, symbol, score) in found.Take(most))
        {
            items.Add((JsonNode)new JsonObject
            {
                ["path"] = file.Relative,
                ["line"] = symbol.Line + 1,
                ["column"] = symbol.Column + 1,
                ["kind"] = symbol.Kind,
                ["name"] = symbol.Name,
                ["full"] = symbol.Full,
                ["score"] = score,
                ["text"] = HexCodeIndex.LineOf(file, symbol.Line).Trim()
            });
        }

        var payload = new JsonObject
        {
            ["query"] = query,
            ["total"] = found.Count,
            ["generation"] = snapshot.Generation,
            ["symbols"] = items
        };
        string json = payload.ToJsonString();
        index.Stats.Count("hex_symbols", json.Length, HexCodeIndex.GrepCost(snapshot, query.Contains('.') ? query[(query.LastIndexOf('.') + 1)..] : query), kept: false);
        return McpToolResult.Text(json, payload);
    }

    /// <summary>A harness tool, run off the editor's thread with the index and the budget of whoever's asking.</summary>
    internal static HexAnswer ReadBatch(HexCodeIndex index, JsonObject args, int budget)
    {
        if (args["items"] is not JsonArray list || list.Count == 0)
            return new HexAnswer("Provide at least one item in 'items'.", 0, Failed: true);

        bool numbers = args.Flag("numbers", true);
        int count = Math.Min(list.Count, 20);
        int perItem = Math.Max(400, budget / count);
        var combined = new System.Text.StringBuilder();
        int remaining = budget;
        long plain = 0;
        for (int i = 0; i < count && remaining > 100; i++)
        {
            if (list[i] is not JsonObject item)
                continue;
            int sliceBudget = Math.Min(remaining, Math.Max(perItem, remaining / (count - i)));
            HexAnswer part = index.Read(item.String("path"), item.String("symbol"), item.Integer("start_line"), item.Integer("end_line"), numbers, sliceBudget);
            plain += part.Plain;
            if (combined.Length > 0)
                combined.Append("\n---\n");
            string text = part.Failed ? $"ERROR: {part.Text}" : part.Text;
            combined.Append(text);
            remaining -= text.Length + 5;
        }
        if (list.Count > 20)
            combined.Append($"\n(truncated to first 20 of {list.Count} items)");
        return new HexAnswer(combined.ToString(), plain);
    }

    private HexMcpTool Harnessed(McpTool meta, Func<HexCodeIndex, JsonObject, int, HexAnswer> answer) =>
        new(meta, null, RunAway: (arguments, cancel) =>
        {
            int budget = HexAgentProfiles.BudgetFor(McpServer.CallingClient.Value, arguments.Integer("max_chars"));
            int? caller = McpServer.CallingChat.Value;
            return Task.Run(() =>
            {
                HexAnswer said = answer(LinkAgentIndex(caller), arguments, budget);
                return said.Failed ? McpToolResult.Error(said.Text) : McpToolResult.Text(said.Text);
            }, cancel);
        });

    /// <summary>The resources the server has, the log of changes for a client to subscribe to.</summary>
    private McpResources HarnessResources() => new(
        [(HARNESS_CHANGES, "Workspace changes", "Every file that came, changed or went since Hex started indexing, told when the workspace changes once subscribed. hex_changes says it from a generation.")],
        uri => uri == HARNESS_CHANGES ? Harness.Changes(0, HexAgentProfiles.USUAL_BUDGET).Text : null,
        (uri, changed) =>
        {
            if (uri != HARNESS_CHANGES)
                return null;

            HexCodeIndex index = Harness;
            Action<long> told = _ => changed();
            index.Changed += told;
            index.Watch();
            return new HarnessWatch(() =>
            {
                index.Changed -= told;
                index.Unwatch();
            });
        });

    private sealed class HarnessWatch(Action stop) : IDisposable
    {
        private int stopped;

        public void Dispose()
        {
            if (Interlocked.Exchange(ref stopped, 1) == 0)
                stop();
        }
    }

    /// <summary>
    /// Every few seconds while there's an index, the open files whose servers say what they declare asked for it, once
    /// each time a file's saved as something new. A file with changes that aren't saved isn't, it isn't what's on disk.
    /// </summary>
    private bool HarnessRootsAre(List<string> folders)
    {
        // Compared in place every frame, no enumerators made for it
        string[] roots = harnessRoots;
        if (roots.Length != folders.Count)
            return false;
        for (int i = 0; i < roots.Length; i++)
        {
            if (roots[i] != folders[i])
                return false;
        }

        return true;
    }

    private void UpdateHarness(float dt)
    {
        // A folder added to the workspace is the index's from now on, not from the next time something asks for the folders
        if (harness is not null && !explorer.workspace.IsEmpty && !HarnessRootsAre(explorer.workspace.Folders))
            harnessRoots = [.. explorer.workspace.Folders];
        if (harness is null || (harnessSymbolsWait -= dt) > 0.0f)
            return;

        harnessSymbolsWait = HARNESS_SYMBOLS_EVERY;
        foreach (HexDocument open in documents)
        {
            if (open.Path is not { } path || open.Modified || !File.Exists(path))
                continue;

            var info = new FileInfo(path);
            (long Length, long Written) stamp = (info.Length, info.LastWriteTimeUtc.Ticks);
            if (harnessAsked.TryGetValue(path, out var asked) && asked == stamp)
                continue;

            HexCodeIndex index = harness;
            if (languages.AskSymbols(open, symbols => index.TakeServerSymbols(path, stamp.Length, stamp.Written, HexCodeIndex.FromServer(symbols))))
                harnessAsked[path] = stamp;
        }
    }
}
