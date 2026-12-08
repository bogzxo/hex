using System.Net;
using System.Net.Sockets;
using System.Runtime.CompilerServices;
using System.Text;
using Hex.Core;
using Horizon.Core.Platform;

namespace Hex.Tests;

/// <summary>Regression tests for prediction engine thread safety, WireStream, LocalAgentChat/Options, privacy, and zero-alloc caches.</summary>
public sealed class PredictionAndLocalAiFixesTests : IDisposable
{
    private readonly string folder = Path.Combine(Path.GetTempPath(), "hex-fixes-" + Guid.NewGuid().ToString("N")[..8]);

    public PredictionAndLocalAiFixesTests() => Directory.CreateDirectory(folder);

    public void Dispose()
    {
        try { Directory.Delete(folder, true); } catch (IOException) { } catch (UnauthorizedAccessException) { }
    }

    [Fact]
    public async Task WireStream_empty_finish_reason_does_not_abort_stream_early()
    {
        var api = new Uri("http://localhost:8080/v1/chat/completions");
        WireChunk emptyReason = WireChunk.Read("{\"choices\":[{\"delta\":{\"content\":\"Hel\"},\"finish_reason\":\"\"}]}"u8, WireShape.OpenAiChat, api);
        WireChunk nullReason = WireChunk.Read("{\"choices\":[{\"delta\":{\"content\":\"lo\"},\"finish_reason\":null}]}"u8, WireShape.OpenAiChat, api);
        WireChunk stopReason = WireChunk.Read("{\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}"u8, WireShape.OpenAiChat, api);

        Assert.Equal("Hel", emptyReason.Text);
        Assert.False(emptyReason.Finished);
        Assert.Equal("lo", nullReason.Text);
        Assert.False(nullReason.Finished);
        Assert.True(stopReason.Finished);

        var server = FakeServer.Streaming(new PieceStream([
            "data: {\"choices\":[{\"delta\":{\"content\":\"Hel\"},\"finish_reason\":\"\"}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"lo\"},\"finish_reason\":\"\"}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"!\"},\"finish_reason\":\"stop\"}]}\n\n",
            "data: [DONE]\n\n",
        ]));
        var chat = new OpenAiChat(new HttpClient(server), OpenAiChat.Url("http://localhost:8080/v1")!, "m", null);
        var sb = new StringBuilder();
        await foreach (ChatPiece piece in chat.Stream([new ChatTurn("user", "hi")], CancellationToken.None))
        {
            if (!piece.Thinking)
                sb.Append(piece.Text);
        }

        Assert.Equal("Hello!", sb.ToString());
    }

    [Fact]
    public void LocalAgentOptions_ToString_redacts_api_key_and_url_credentials()
    {
        const string secretKey = "sk-super-secret-value";
        const string secretPass = "secret-password-999";
        var options = new LocalAgentOptions(
            "openai",
            $"https://alice:{secretPass}@example.com/v1?api_key=querysecret",
            "gpt-test",
            secretKey,
            PredictionTuning.Usual,
            8192,
            1024,
            LocalAgentOptions.EDITS,
            folder,
            7,
            "s1");

        string text = options.ToString();

        Assert.DoesNotContain(secretKey, text, StringComparison.Ordinal);
        Assert.DoesNotContain(secretPass, text, StringComparison.Ordinal);
        Assert.DoesNotContain("querysecret", text, StringComparison.Ordinal);
        Assert.Contains("ApiKey = ***", text, StringComparison.Ordinal);
        Assert.Contains("gpt-test", text, StringComparison.Ordinal);
    }

    [Fact]
    public void LlamaCppServerConfig_cached_key_avoids_allocations_and_invalidates_on_with_copy()
    {
        var preset = new LocalModelPreset(32768, 0.2, 0.9, 40, 0.05, 1.1, PredictionTuning.THINK_OFF, LlamaCppServerArgs.GPU, "--flash-attn");
        var a = new LlamaCppServerConfig(
            @"D:\llama\llama-server.exe",
            @"D:\models\code.gguf",
            "local",
            8080,
            32768,
            LlamaCppServerArgs.AUTO,
            "--threads 8",
            @"D:\models\edit.gguf",
            "edit",
            [("chat", @"D:\models\chat.gguf")],
            new Dictionary<string, LocalModelPreset> { ["local"] = preset });
        var b = new LlamaCppServerConfig(
            @"D:\llama\llama-server.exe",
            @"D:\models\code.gguf",
            "local",
            8080,
            32768,
            LlamaCppServerArgs.AUTO,
            "--threads 8",
            @"D:\models\edit.gguf",
            "edit",
            [("chat", @"D:\models\chat.gguf")],
            new Dictionary<string, LocalModelPreset> { ["local"] = preset });

        // Warm up cached keys on both distinct instances
        Assert.True(a.Equals(b));
        Assert.True(a == b);
        Assert.True(a.SameServer(b));
        Assert.Equal(a.GetHashCode(), b.GetHashCode());

        long before = GC.GetAllocatedBytesForCurrentThread();
        for (int i = 0; i < 100; i++)
        {
            _ = a.Equals(b);
            _ = a == b;
            _ = a.SameServer(b);
            _ = a.GetHashCode();
        }
        long allocated = GC.GetAllocatedBytesForCurrentThread() - before;
        Assert.Equal(0, allocated);

        LlamaCppServerConfig changed = a with { Port = 8081 };
        Assert.NotEqual(a, changed);
        Assert.False(a.SameServer(changed));
    }

    [Fact]
    public void PredictionPrivacy_checks_all_nested_roots_and_case_sensitivity()
    {
        string outer = Path.Combine(folder, "outer");
        string inner = Path.Combine(outer, "sub");
        Directory.CreateDirectory(inner);

        var privacy = new PredictionPrivacy([.. PredictionPrivacy.UsualExclude, "sub/outer-only.txt", "inner-only.txt"], [outer, inner]);

        Assert.True(privacy.Allowed(Path.Combine(inner, "ok.cs"), 100));
        Assert.False(privacy.Allowed(Path.Combine(inner, "outer-only.txt"), 100));
        Assert.False(privacy.Allowed(Path.Combine(inner, "inner-only.txt"), 100));
        Assert.False(privacy.Allowed(Path.Combine(inner, ".env"), 100));

        string upperOuter = Path.Combine(folder, "OUTER");
        bool expected = PlatformPaths.Comparison == StringComparison.OrdinalIgnoreCase;
        Assert.Equal(expected, privacy.Allowed(Path.Combine(upperOuter, "sub", "ok.cs"), 100));
    }

    [Fact]
    public void PredictionPrivacy_blocks_symlinks_pointing_outside_workspace_or_to_secrets()
    {
        string root = Path.Combine(folder, "ws");
        string outside = Path.Combine(folder, "outside");
        Directory.CreateDirectory(root);
        Directory.CreateDirectory(outside);

        string envFile = Path.Combine(root, ".env");
        string outsideSecret = Path.Combine(outside, "secret-data.txt");
        string safeTarget = Path.Combine(root, "real.cs");
        File.WriteAllText(envFile, "TOKEN=1");
        File.WriteAllText(outsideSecret, "PRIVATE");
        File.WriteAllText(safeTarget, "class C {}");

        string linkToEnv = Path.Combine(root, "visible.txt");
        string linkOutside = Path.Combine(root, "escape.txt");
        string linkSafe = Path.Combine(root, "alias.cs");

        try
        {
            File.CreateSymbolicLink(linkToEnv, envFile);
            File.CreateSymbolicLink(linkOutside, outsideSecret);
            File.CreateSymbolicLink(linkSafe, safeTarget);
        }
        catch (Exception ex) when (ex is UnauthorizedAccessException or IOException)
        {
            // Creating symlinks on Windows without Developer Mode requires elevation; skip symlink creation assertions.
            return;
        }

        var privacy = new PredictionPrivacy(PredictionPrivacy.UsualExclude, [root]);
        Assert.False(privacy.Allowed(linkToEnv, 100));
        Assert.False(privacy.Allowed(linkOutside, 100));
        Assert.True(privacy.Allowed(linkSafe, 100));
    }

    [Fact]
    public async Task PredictionEngine_cancelled_run_does_not_pollute_history_or_leave_stale_result()
    {
        var clock = new HandClock();
        var doc = new object();
        var stalled = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var provider = new ScriptedProvider((_, cancel) =>
        {
            stalled.TrySetResult();
            return StallAsync(cancel);
        });

        int version = 1;
        string[] currentLines = ["int x = 1;"];
        var engine = new PredictionEngine(clock)
        {
            ProviderOverride = provider,
            Options = () => PredictionTestKit.Options("qwen", debounce: 100),
            Snapshot = asked => new PredictionSnapshot(asked, version, "src/a.cs", "csharp", currentLines, 0, currentLines[0].Length),
        };

        engine.History.Seed("src/a.cs", ["int x = 1;"]);
        engine.Edited(doc, ++version);
        clock.Advance(200);
        engine.Tick();
        await stalled.Task.WaitAsync(TimeSpan.FromSeconds(5));
        Task inFlight = engine.Running;

        // A newer edit cancels the in-flight run before completion
        currentLines = ["int x = 2;"];
        engine.Edited(doc, ++version);
        await inFlight;

        Assert.Equal(1, engine.Cancelled);
        Assert.Null(engine.Take());
        Assert.Empty(engine.History.Events("src/a.cs"));

        // Rapid Warm + ShutDown + Forget cycles cleanly dispose CTS without throwing
        engine.Warm();
        engine.Forget(doc);
        engine.ShutDown();
    }

    [Fact]
    public async Task ServerAgentChat_does_not_trigger_tool_fallback_on_hostname_containing_tool()
    {
        var server = new FakeServer(_ => throw new HttpRequestException("refused", new SocketException((int)SocketError.ConnectionRefused)));
        var chat = new OpenAiAgentChat(new HttpClient(server), new Uri("http://tools.example.com:8080/v1/chat/completions"), "m", null, PredictionTuning.Usual, 256);
        IReadOnlyList<ToolSpec> tools = [new("hex_read", "Reads a file.", "{\"type\":\"object\"}")];
        IReadOnlyList<AgentMessage> messages = [new("user", "hi")];

        PredictionException error = await Assert.ThrowsAsync<PredictionException>(async () =>
        {
            await foreach (AgentDelta _ in chat.Chat(messages, tools, CancellationToken.None))
            {
            }
        });

        Assert.Equal(PredictionStatus.Unreachable, error.Status);
        Assert.Single(server.Sent);
    }

    [Fact]
    public async Task OpenAiAgentChat_handles_streamed_tool_calls_when_index_is_omitted()
    {
        var server = FakeServer.Streaming(new PieceStream([
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"id\":\"c1\",\"function\":{\"name\":\"read_file\",\"arguments\":\"{\\\"pa\"}}]}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"function\":{\"arguments\":\"th\\\":\\\"a\\\"}\"}}]}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"id\":\"c2\",\"function\":{\"name\":\"list\",\"arguments\":\"{}\"}}]}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\n",
            "data: [DONE]\n\n",
        ]));

        var chat = new OpenAiAgentChat(new HttpClient(server), OpenAiChat.Url("http://localhost:8080/v1")!, "gpt-test", null, PredictionTuning.Usual, 256);
        IReadOnlyList<ToolSpec> tools = [new("read_file", "Reads.", "{\"type\":\"object\"}")];
        IReadOnlyList<AgentMessage> messages = [new("user", "go")];

        var calls = new List<ToolCall>();
        await foreach (AgentDelta delta in chat.Chat(messages, tools, CancellationToken.None))
        {
            if (delta is AgentDelta.Call c)
                calls.Add(c.Value);
        }

        Assert.Equal(2, calls.Count);
        Assert.Equal(new ToolCall("c1", "read_file", "{\"path\":\"a\"}"), calls[0]);
        Assert.Equal(new ToolCall("c2", "list", "{}"), calls[1]);
    }

    [Fact]
    public void RenameTracker_HasOccurrences_ignores_comments_and_strings()
    {
        const string code = "// oldName in comment\nstring s = \"oldName\";\nint x = other;\n";
        Assert.False(RenameTracker.HasOccurrences(code, "oldName", hash: false));
        Assert.True(RenameTracker.HasOccurrences(code + "int y = oldName;\n", "oldName", hash: false));
    }

    [Fact]
    public async Task LinkAiLoopback_accepts_ipv6_loopback_host_and_disposes_cleanly()
    {
        using var loopback = new LinkAiLoopback(() => [new LinkAiLoopbackModel("m1", "dev1")], token: "tok", port: 0);
        using var tcp = new TcpClient();
        await tcp.ConnectAsync(IPAddress.Loopback, loopback.Port);
        await using NetworkStream stream = tcp.GetStream();

        string request = $"GET /v1/models HTTP/1.1\r\nHost: [::1]:{loopback.Port}\r\nAuthorization: Bearer tok\r\nConnection: close\r\n\r\n";
        await stream.WriteAsync(Encoding.ASCII.GetBytes(request));
        await stream.FlushAsync();

        using var reader = new StreamReader(stream, Encoding.UTF8);
        string response = await reader.ReadToEndAsync();
        Assert.StartsWith("HTTP/1.1 200 OK", response, StringComparison.Ordinal);
        Assert.Contains("\"m1\"", response, StringComparison.Ordinal);
    }

    private static async IAsyncEnumerable<string> StallAsync([EnumeratorCancellation] CancellationToken cancel)
    {
        await Task.Delay(Timeout.Infinite, cancel);
        yield break;
    }
}
