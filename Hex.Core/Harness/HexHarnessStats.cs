using System.Collections.Concurrent;
using System.Text;
using System.Text.Json.Nodes;

namespace Hex.Core;

/// <summary>
/// What the harness has been asked, by tool. How many calls, how many came back out of the kept answers, the
/// characters handed back and the characters the plain way would have read (grep's whole paths and lines, files read
/// whole), which is the saving. A token is about four characters of code, near enough for this. Kept in a file when
/// it's given one, so the count goes on across Hex's restarts rather than starting at nothing each time.
/// </summary>
internal sealed class HexHarnessStats
{
    private sealed class Tool
    {
        public long Calls, Kept, Said, Plain;
    }

    private sealed class ChatBucket
    {
        public long Calls, Kept, Said, Plain;
        public readonly ConcurrentDictionary<string, Tool> Tools = new();
    }

    // The least time between two writes of the file, in milliseconds, a busy agent calls the harness many times a second
    private const int SAVE_EVERY = 5000;

    private readonly ConcurrentDictionary<string, Tool> tools = new();

    // The same again by the MCP client that asked, so each agent system can be told what the harness saved it
    private readonly ConcurrentDictionary<string, Tool> clients = new(StringComparer.OrdinalIgnoreCase);

    // Live per-chat telemetry for this Hex session, keyed by McpServer.CallingChat.Value
    private readonly ConcurrentDictionary<int, ChatBucket> chats = new();

    private readonly string? file;
    private readonly Lock saving = new();
    private long saved;
    private int dirty;

    /// <param name="file">Where the counts are kept between runs, null for this run only (a self test).</param>
    public HexHarnessStats(string? file = null)
    {
        this.file = file;
        Load();
    }

    /// <summary>A call counted, what it said, what the plain way would have read and whether it came from the kept answers.</summary>
    public void Count(string tool, long said, long plain, bool kept)
    {
        CountOnly(tool, said, plain, kept);
        Interlocked.Exchange(ref dirty, 1);
        Save(force: false);
    }

    private void CountOnly(string tool, long said, long plain, bool kept)
    {
        Tool counted = tools.GetOrAdd(tool, _ => new Tool());
        Interlocked.Increment(ref counted.Calls);
        if (kept)
            Interlocked.Increment(ref counted.Kept);
        Interlocked.Add(ref counted.Said, said);
        Interlocked.Add(ref counted.Plain, Math.Max(plain, said));
        Interlocked.Increment(ref allCalls);
        Interlocked.Add(ref allSaid, said);
        Interlocked.Add(ref allPlain, Math.Max(plain, said));

        if (McpServer.CallingClient.Value is { Length: > 0 } client)
        {
            Tool by = clients.GetOrAdd(client, _ => new Tool());
            Interlocked.Increment(ref by.Calls);
            if (kept)
                Interlocked.Increment(ref by.Kept);
            Interlocked.Add(ref by.Said, said);
            Interlocked.Add(ref by.Plain, Math.Max(plain, said));
        }

        if (McpServer.CallingChat.Value is { } chatId)
        {
            long effPlain = Math.Max(plain, said);
            ChatBucket bucket = chats.GetOrAdd(chatId, _ => new ChatBucket());
            Interlocked.Increment(ref bucket.Calls);
            if (kept)
                Interlocked.Increment(ref bucket.Kept);
            Interlocked.Add(ref bucket.Said, said);
            Interlocked.Add(ref bucket.Plain, effPlain);

            Tool chatTool = bucket.Tools.GetOrAdd(tool, _ => new Tool());
            Interlocked.Increment(ref chatTool.Calls);
            if (kept)
                Interlocked.Increment(ref chatTool.Kept);
            Interlocked.Add(ref chatTool.Said, said);
            Interlocked.Add(ref chatTool.Plain, effPlain);
        }
    }

    /// <summary>
    /// The counts written to the file, at most every few seconds unless <paramref name="force"/> (as Hex closes). Written
    /// beside it and moved over it, so a Hex killed halfway leaves the last whole one. A line a tool or a client, its
    /// kind, name and four numbers between tabs, which needs no JSON reflection in a native build.
    /// </summary>
    public void Save(bool force = true)
    {
        if (file is null || Volatile.Read(ref dirty) == 0 || (!force && Environment.TickCount64 - Interlocked.Read(ref saved) < SAVE_EVERY))
            return;

        lock (saving)
        {
            if (Interlocked.Exchange(ref dirty, 0) == 0)
                return;
            Interlocked.Exchange(ref saved, Environment.TickCount64);
            var text = new StringBuilder();
            foreach (var (name, tool) in tools)
                text.Append($"tool\t{name}\t{Interlocked.Read(ref tool.Calls)}\t{Interlocked.Read(ref tool.Kept)}\t{Interlocked.Read(ref tool.Said)}\t{Interlocked.Read(ref tool.Plain)}\n");
            foreach (var (name, client) in clients)
                text.Append($"client\t{name}\t{Interlocked.Read(ref client.Calls)}\t{Interlocked.Read(ref client.Kept)}\t{Interlocked.Read(ref client.Said)}\t{Interlocked.Read(ref client.Plain)}\n");
            string writing = $"{file}.{Guid.NewGuid():N}.tmp";
            try
            {
                Directory.CreateDirectory(Path.GetDirectoryName(file)!);
                File.WriteAllText(writing, text.ToString());
                File.Move(writing, file, overwrite: true);
            }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException)
            {
                // Tried again with the next call, the counts are still here
                Interlocked.Exchange(ref dirty, 1);
            }
            finally
            {
                try
                {
                    if (File.Exists(writing))
                        File.Delete(writing);
                }
                catch (Exception)
                {
                }
            }
        }
    }

    // The counts of earlier runs taken back, a line that doesn't read skipped
    private void Load()
    {
        if (file is null || !File.Exists(file))
            return;

        string[] lines;
        try
        {
            lines = File.ReadAllLines(file);
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            return;
        }

        foreach (string line in lines)
        {
            string[] parts = line.Split('\t');
            if (parts.Length != 6 || parts[1].Length == 0 || !long.TryParse(parts[2], out long calls) || !long.TryParse(parts[3], out long kept)
                || !long.TryParse(parts[4], out long said) || !long.TryParse(parts[5], out long plain))
                continue;

            ConcurrentDictionary<string, Tool>? into = parts[0] switch { "tool" => tools, "client" => clients, _ => null };
            if (into is null)
                continue;
            Tool counted = into.GetOrAdd(parts[1], _ => new Tool());
            (counted.Calls, counted.Kept, counted.Said, counted.Plain) = (calls, kept, said, plain);
            if (into == tools)
                (allCalls, allSaid, allPlain) = (allCalls + calls, allSaid + said, allPlain + plain);
        }
    }

    /// <summary>
    /// The calls, characters handed back and what the plain way would have read for the clients whose names have one of
    /// <paramref name="names"/> in them, the way an agent profile's clients match the client that connected.
    /// </summary>
    public (long Calls, long Said, long Plain) TotalsFor(IReadOnlyCollection<string> names)
    {
        long calls = 0, said = 0, plain = 0;
        foreach (var (client, tool) in clients)
        {
            if (!names.Any(name => client.Contains(name, StringComparison.OrdinalIgnoreCase)))
                continue;
            (calls, said, plain) = (calls + Interlocked.Read(ref tool.Calls), said + Interlocked.Read(ref tool.Said), plain + Interlocked.Read(ref tool.Plain));
        }

        return (calls, said, plain);
    }

    /// <summary>Each tool's counts, the one that saved the most first, for a window to draw rather than a table of text.</summary>
    public List<(string Name, long Calls, long Kept, long Said, long Plain)> Rows() => Of(tools);

    /// <summary>The same by the MCP client that asked, each agent system's share of it.</summary>
    public List<(string Name, long Calls, long Kept, long Said, long Plain)> ClientRows() => Of(clients);

    private static List<(string, long, long, long, long)> Of(ConcurrentDictionary<string, Tool> from)
    {
        var rows = new List<(string Name, long Calls, long Kept, long Said, long Plain)>();
        foreach (var (name, tool) in from)
            rows.Add((name, Interlocked.Read(ref tool.Calls), Interlocked.Read(ref tool.Kept), Interlocked.Read(ref tool.Said), Interlocked.Read(ref tool.Plain)));
        rows.Sort((a, b) => (b.Plain - b.Said).CompareTo(a.Plain - a.Said));
        return [.. rows.Select(row => (row.Name, row.Calls, row.Kept, row.Said, row.Plain))];
    }

    /// <summary>Every tool's together, the calls, the characters handed back and what the plain way would have read.</summary>
    public (long Calls, long Said, long Plain) Totals() => (Interlocked.Read(ref allCalls), Interlocked.Read(ref allSaid), Interlocked.Read(ref allPlain));

    // Every tool's together as they're counted, asked a few times a second by the panel's line and adding them up then
    // went through the dictionary's values, which makes a list of them every time
    private long allCalls, allSaid, allPlain;

    /// <summary>The whole of it as a few lines, a tool a line and the total at the end.</summary>
    public string Describe()
    {
        if (tools.IsEmpty)
            return "Nothing has been asked of the harness yet.\n";

        var said = new StringBuilder("tool  calls  kept  chars back  plain way  saved\n");
        long allSaid = 0, allPlain = 0, allCalls = 0;
        foreach (var (name, tool) in tools.OrderBy(pair => pair.Key, StringComparer.Ordinal))
        {
            said.Append($"{name}  {tool.Calls}  {tool.Kept}  {tool.Said}  {tool.Plain}  {Saved(tool.Said, tool.Plain)}\n");
            (allSaid, allPlain, allCalls) = (allSaid + tool.Said, allPlain + tool.Plain, allCalls + tool.Calls);
        }

        said.Append($"all  {allCalls} calls, {allSaid} chars (about {allSaid / 4} tokens) where the plain way reads {allPlain} (about {allPlain / 4}), {Saved(allSaid, allPlain)} saved\n");
        return said.ToString();
    }

    /// <summary>Live session totals for a single agent chat ID.</summary>
    public (long Calls, long Kept, long Said, long Plain) TotalsForChat(int chatId)
    {
        if (!chats.TryGetValue(chatId, out ChatBucket? bucket))
            return (0, 0, 0, 0);
        return (
            Interlocked.Read(ref bucket.Calls),
            Interlocked.Read(ref bucket.Kept),
            Interlocked.Read(ref bucket.Said),
            Interlocked.Read(ref bucket.Plain));
    }

    /// <summary>Per-chat harness breakdown for the current session.</summary>
    public string DescribeChat(int chatId)
    {
        if (!chats.TryGetValue(chatId, out ChatBucket? bucket) || Interlocked.Read(ref bucket.Calls) == 0)
            return $"Chat #{chatId} has not called any harness tools yet this session.\n";

        var said = new StringBuilder($"chat #{chatId}  tool  calls  kept  chars back  plain way  saved\n");
        foreach (var (name, tool) in bucket.Tools.OrderBy(pair => pair.Key, StringComparer.Ordinal))
        {
            long c = Interlocked.Read(ref tool.Calls);
            long k = Interlocked.Read(ref tool.Kept);
            long s = Interlocked.Read(ref tool.Said);
            long p = Interlocked.Read(ref tool.Plain);
            said.Append($"{name}  {c}  {k}  {s}  {p}  {Saved(s, p)}\n");
        }

        long calls = Interlocked.Read(ref bucket.Calls);
        long kept = Interlocked.Read(ref bucket.Kept);
        long totalSaid = Interlocked.Read(ref bucket.Said);
        long totalPlain = Interlocked.Read(ref bucket.Plain);
        double hitRate = calls > 0 ? 100.0 * kept / calls : 0.0;
        said.Append($"chat #{chatId} total: {calls} calls ({hitRate:0.#}% cached), {totalSaid} chars (~{Tokens(totalSaid)} tokens) vs {totalPlain} plain (~{Tokens(totalPlain)}), {Saved(totalSaid, totalPlain)} saved\n");
        return said.ToString();
    }

    /// <summary>Structured JSON telemetry payload for either all chats or a specific <paramref name="chatId"/>.</summary>
    public JsonObject ToJson(int? chatId = null)
    {
        if (chatId is { } cid)
        {
            var (calls, kept, said, plain) = TotalsForChat(cid);
            var toolArr = new JsonArray();
            if (chats.TryGetValue(cid, out ChatBucket? bucket))
            {
                foreach (var (name, tool) in bucket.Tools.OrderBy(p => p.Key, StringComparer.Ordinal))
                {
                    long tc = Interlocked.Read(ref tool.Calls);
                    long tk = Interlocked.Read(ref tool.Kept);
                    long ts = Interlocked.Read(ref tool.Said);
                    long tp = Interlocked.Read(ref tool.Plain);
                    toolArr.Add((JsonNode)new JsonObject
                    {
                        ["tool"] = name,
                        ["calls"] = tc,
                        ["kept"] = tk,
                        ["charsBack"] = ts,
                        ["plainChars"] = tp,
                        ["savedPercent"] = tp <= 0 ? 0.0 : Math.Round(100.0 * (tp - ts) / tp, 2)
                    });
                }
            }
            return new JsonObject
            {
                ["scope"] = "chat",
                ["chatId"] = cid,
                ["calls"] = calls,
                ["kept"] = kept,
                ["cacheHitPercent"] = calls > 0 ? Math.Round(100.0 * kept / calls, 2) : 0.0,
                ["charsBack"] = said,
                ["plainChars"] = plain,
                ["tokensBack"] = said / 4,
                ["plainTokens"] = plain / 4,
                ["savedPercent"] = plain <= 0 ? 0.0 : Math.Round(100.0 * (plain - said) / plain, 2),
                ["tools"] = toolArr
            };
        }

        var allTools = new JsonArray();
        long sumCalls = 0, sumKept = 0, sumSaid = 0, sumPlain = 0;
        foreach (var (name, tool) in tools.OrderBy(p => p.Key, StringComparer.Ordinal))
        {
            long tc = Interlocked.Read(ref tool.Calls);
            long tk = Interlocked.Read(ref tool.Kept);
            long ts = Interlocked.Read(ref tool.Said);
            long tp = Interlocked.Read(ref tool.Plain);
            sumCalls += tc; sumKept += tk; sumSaid += ts; sumPlain += tp;
            allTools.Add((JsonNode)new JsonObject
            {
                ["tool"] = name,
                ["calls"] = tc,
                ["kept"] = tk,
                ["charsBack"] = ts,
                ["plainChars"] = tp,
                ["savedPercent"] = tp <= 0 ? 0.0 : Math.Round(100.0 * (tp - ts) / tp, 2)
            });
        }

        var chatArr = new JsonArray();
        foreach (var (cidKey, bucket) in chats.OrderBy(p => p.Key))
        {
            long cc = Interlocked.Read(ref bucket.Calls);
            long ck = Interlocked.Read(ref bucket.Kept);
            long cs = Interlocked.Read(ref bucket.Said);
            long cp = Interlocked.Read(ref bucket.Plain);
            chatArr.Add((JsonNode)new JsonObject
            {
                ["chatId"] = cidKey,
                ["calls"] = cc,
                ["kept"] = ck,
                ["charsBack"] = cs,
                ["plainChars"] = cp,
                ["savedPercent"] = cp <= 0 ? 0.0 : Math.Round(100.0 * (cp - cs) / cp, 2)
            });
        }

        return new JsonObject
        {
            ["scope"] = "all",
            ["calls"] = sumCalls,
            ["kept"] = sumKept,
            ["cacheHitPercent"] = sumCalls > 0 ? Math.Round(100.0 * sumKept / sumCalls, 2) : 0.0,
            ["charsBack"] = sumSaid,
            ["plainChars"] = sumPlain,
            ["tokensBack"] = sumSaid / 4,
            ["plainTokens"] = sumPlain / 4,
            ["savedPercent"] = sumPlain <= 0 ? 0.0 : Math.Round(100.0 * (sumPlain - sumSaid) / sumPlain, 2),
            ["tools"] = allTools,
            ["chats"] = chatArr
        };
    }

    /// <summary>Characters as tokens, short, 1.2k past a thousand and 6.0M past a million.</summary>
    public static string Tokens(long chars)
    {
        long tokens = chars / 4;
        return tokens >= 1_000_000 ? $"{tokens / 1_000_000.0:0.0}M" : tokens >= 1000 ? $"{tokens / 1000.0:0.#}k" : tokens.ToString();
    }

    private static string Saved(long said, long plain) => plain <= 0 ? "0%" : $"{100.0 * (plain - said) / plain:0}%";
}
