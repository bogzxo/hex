using System.Formats.Tar;
using System.IO.Compression;
using System.Net;
using System.Text;
using System.Text.Json;
using Hex.Core;
using Hex.Dawn;
using Hex.Module.LocalAi;

namespace Hex.Tests;

/// <summary>Regression tests for P0/P1 fixes in LocalAi, Prediction.Runtime, and Dawn AiEdit/TerminalPrediction.</summary>
public sealed class LocalAiAuditFixesTests : IDisposable
{
    private readonly string folder = Path.Combine(Path.GetTempPath(), "hex-localai-audit-" + Guid.NewGuid().ToString("N")[..8]);

    public LocalAiAuditFixesTests() => Directory.CreateDirectory(folder);

    public void Dispose()
    {
        try { Directory.Delete(folder, true); } catch (IOException) { } catch (UnauthorizedAccessException) { }
    }

    private string Touch(string name, string content = "x")
    {
        string path = Path.Combine(folder, name);
        Directory.CreateDirectory(Path.GetDirectoryName(path)!);
        File.WriteAllText(path, content);
        return path;
    }

    [Fact]
    public void AiEditModels_uses_llamacpp_provider_and_never_leaks_api_key_to_local_servers()
    {
        string server = Touch("llama-server.exe");
        string qwen = Touch(LlamaCppModels.Find("qwen3.5-9b")!.File);
        string zeta = Touch(LlamaCppModels.Find("zeta-2.1")!.File);
        string mellum = Touch(LlamaCppModels.Find("mellum2.1")!.File);

        var singleSettings = new HexSettings(null)
        {
            EditPredictions = true,
            EditPredictionsProvider = HexSettings.LLAMACPP,
            EditPredictionsApiKey = "sk-external-secret",
            LlamaCppServer = server,
            LlamaCppModel = qwen,
            LlamaCppModels = folder,
            LlamaCppPort = 8092,
        };

        AiEditModel? single = AiEditModels.Resolve(singleSettings, out string? problem);
        Assert.Null(problem);
        Assert.NotNull(single);
        Assert.Equal(PredictionProviders.LLAMACPP, single!.Provider);
        Assert.Null(single.ApiKey);
        Assert.All(AiEditModels.LocalAgentModels(singleSettings), model =>
        {
            Assert.Equal(PredictionProviders.LLAMACPP, model.Provider);
            Assert.Null(model.ApiKey);
        });

        var routerSettings = new HexSettings(null)
        {
            EditPredictions = true,
            EditPredictionsProvider = HexSettings.LLAMACPP,
            EditPredictionsApiKey = "sk-external-secret",
            LlamaCppServer = server,
            LlamaCppModel = zeta,
            LlamaCppModels = folder,
            LlamaCppPort = 8093,
        };

        AiEditModel? routed = AiEditModels.Resolve(routerSettings, out problem);
        Assert.Null(problem);
        Assert.NotNull(routed);
        Assert.Equal(PredictionProviders.LLAMACPP, routed!.Provider);
        Assert.Null(routed.ApiKey);
        Assert.Equal(mellum, AiEditModels.LlamaCppEditFile(routerSettings));

        var ollamaSettings = new HexSettings(null)
        {
            EditPredictions = true,
            EditPredictionsProvider = PredictionProviders.OLLAMA,
            EditPredictionsApiUrl = HexSettings.OLLAMA_URL,
            EditPredictionsApiKey = "sk-external-secret",
            EditPredictionsModel = "qwen3:14b",
        };
        Assert.Null(AiEditModels.Resolve(ollamaSettings, out _)!.ApiKey);

        var openAiSettings = new HexSettings(null)
        {
            EditPredictions = true,
            EditPredictionsProvider = PredictionProviders.OPENAI,
            EditPredictionsApiUrl = "https://api.openai.com/v1",
            EditPredictionsApiKey = "sk-external-secret",
            EditPredictionsModel = "gpt-5",
        };
        Assert.Equal("sk-external-secret", AiEditModels.Resolve(openAiSettings, out _)!.ApiKey);
    }

    [Fact]
    public void ApplyPredictModel_switches_engines_based_on_model_source()
    {
        string zeta = Touch(LlamaCppModels.Find("zeta-2.1")!.File);
        var settings = new HexSettings(null)
        {
            LocalAiEngine = HexSettings.LOCAL_AI_LLAMACPP,
            EditPredictionsProvider = PredictionProviders.LLAMACPP,
            EditPredictionsApiUrl = HexSettings.OLLAMA_URL,
            EditPredictionsPromptFormat = "zeta21",
        };

        var ollamaModel = new LocalModel(
            "ollama:qwen2.5-coder:7b",
            "qwen2.5-coder:7b",
            LocalModelSource.Ollama,
            null,
            0,
            LocalModelCaps.Predict | LocalModelCaps.Fim,
            null,
            null,
            null,
            null,
            LocalModelFit.Unknown,
            null);

        LocalAiController.ApplyPredictModel(settings, ollamaModel);
        Assert.Equal(HexSettings.LOCAL_AI_OLLAMA, settings.LocalAiEngine);
        Assert.Equal(PredictionProviders.OLLAMA, settings.EditPredictionsProvider);
        Assert.Equal("qwen2.5-coder:7b", settings.EditPredictionsModel);
        Assert.Equal(PredictionFormats.INFER, settings.EditPredictionsPromptFormat);

        var ggufModel = new LocalModel(
            LocalModelLibrary.FileId(zeta),
            "Zeta 2.1",
            LocalModelSource.File,
            zeta,
            100,
            LocalModelCaps.Predict | LocalModelCaps.EditModel,
            8192,
            null,
            null,
            "zeta-2.1",
            LocalModelFit.Fits,
            null);

        LocalAiController.ApplyPredictModel(settings, ggufModel);
        Assert.Equal(HexSettings.LOCAL_AI_LLAMACPP, settings.LocalAiEngine);
        Assert.Equal(PredictionProviders.LLAMACPP, settings.EditPredictionsProvider);
        Assert.Equal(zeta, settings.LlamaCppModel);
        Assert.Equal("zeta-2.1", settings.LlamaCppAlias);
        Assert.Equal("zeta21", settings.EditPredictionsPromptFormat);
    }

    [Fact]
    public void LlamaCppPlatform_detects_non_nvidia_vram_without_4gib_overflow()
    {
        // Windows registry > 4 GiB VRAM (16 GiB) as qword and as 8-byte little-endian buffer
        long sixteenGiB = 16L * 1024 * 1024 * 1024;
        Assert.Equal(sixteenGiB, LlamaCppPlatform.RegistryBytes(sixteenGiB));
        Assert.Equal(sixteenGiB, LlamaCppPlatform.RegistryBytes(BitConverter.GetBytes(sixteenGiB)));
        Assert.Equal(3_000_000_000L, LlamaCppPlatform.RegistryBytes(unchecked((int)3_000_000_000u)));

        LlamaCppGpu? rx7800 = LlamaCppPlatform.ParseWindowsRegistryGpu("AMD Radeon RX 7800 XT", sixteenGiB);
        Assert.NotNull(rx7800);
        Assert.Equal(LlamaCppGpu.AMD, rx7800!.Vendor);
        Assert.Equal(16384, rx7800.MemoryMiB);
        Assert.Null(LlamaCppPlatform.ParseWindowsRegistryGpu("Microsoft Basic Display Adapter", sixteenGiB));

        // macOS Apple silicon unified memory GPU share (2/3 of sysctl hw.memsize)
        long? macRamMiB = LlamaCppPlatform.ParseSysctlMemsize("hw.memsize: 38654705664\n");
        Assert.Equal(36864, macRamMiB);
        var macPlatform = new LlamaCppPlatform(LlamaCppPlatform.MACOS, "arm64", macRamMiB!.Value, new LlamaCppGpu(LlamaCppGpu.APPLE, "Apple silicon", macRamMiB.Value));
        Assert.Equal(24576, macPlatform.VramMiB);

        // Linux DRM sysfs mem_info_vram_total + connector directories ignored
        string drm = Path.Combine(folder, "drm");
        Directory.CreateDirectory(Path.Combine(drm, "card0", "device"));
        File.WriteAllText(Path.Combine(drm, "card0", "device", "vendor"), "0x8086\n");
        Directory.CreateDirectory(Path.Combine(drm, "card1", "device"));
        File.WriteAllText(Path.Combine(drm, "card1", "device", "vendor"), "0x1002\n");
        File.WriteAllText(Path.Combine(drm, "card1", "device", "mem_info_vram_total"), "17179869184\n");
        Directory.CreateDirectory(Path.Combine(drm, "card1-DP-1", "device"));

        const string lspci = "00:02.0 VGA compatible controller: Intel Corporation UHD Graphics\n03:00.0 VGA compatible controller: AMD Radeon RX 7800 XT\n";
        LlamaCppGpu? linuxGpu = LlamaCppPlatform.LinuxGpuFrom(drm, lspci);
        Assert.NotNull(linuxGpu);
        Assert.Equal(LlamaCppGpu.AMD, linuxGpu!.Vendor);
        Assert.Equal("AMD Radeon RX 7800 XT", linuxGpu.Name);
        Assert.Equal(16384, linuxGpu.MemoryMiB);
    }

    [Fact]
    public async Task Remote_openai_endpoints_omit_chat_template_kwargs_and_llamacpp_sets_cache_prompt()
    {
        var remoteServer = FakeServer.Streaming(new PieceStream([
            "data: {\"choices\":[{\"delta\":{\"content\":\"ok\"},\"finish_reason\":\"stop\"}]}\n\n",
            "data: [DONE]\n\n",
        ]));
        var remoteChat = new OpenAiChat(new HttpClient(remoteServer), new Uri("https://api.openai.com/v1/chat/completions"), "gpt-5", "sk-key")
        {
            Tuning = new PredictionTuning(0.2f, 0.9f, 40, 0, 1.1f, PredictionTuning.THINK_OFF),
        };
        await foreach (ChatPiece _ in remoteChat.Stream([new ChatTurn("user", "hi")], CancellationToken.None)) { }

        using (JsonDocument remoteDoc = JsonDocument.Parse(Assert.Single(remoteServer.Sent).Body))
        {
            Assert.False(remoteDoc.RootElement.TryGetProperty("chat_template_kwargs", out _));
            Assert.False(remoteDoc.RootElement.TryGetProperty("cache_prompt", out _));
            Assert.False(remoteDoc.RootElement.TryGetProperty("top_k", out _));
            Assert.False(remoteDoc.RootElement.TryGetProperty("repeat_penalty", out _));
        }

        var remoteProviderServer = FakeServer.Streaming(new PieceStream([
            "data: {\"choices\":[{\"delta\":{\"content\":\"done\"},\"finish_reason\":\"stop\"}]}\n\n",
            "data: [DONE]\n\n",
        ]));
        var remoteProvider = new OpenAiProvider(new HttpClient(remoteProviderServer), new Uri("https://api.openai.com/v1/completions"), "gpt-5", "sk-key");
        var turnsRequest = new PredictionWireRequest("p", null, 32, [], "chat", [new ChatTurn("user", "edit")]);
        await foreach (string _ in remoteProvider.Complete(turnsRequest, CancellationToken.None)) { }
        using (JsonDocument providerDoc = JsonDocument.Parse(Assert.Single(remoteProviderServer.Sent).Body))
            Assert.False(providerDoc.RootElement.TryGetProperty("chat_template_kwargs", out _));

        var remoteAgentServer = FakeServer.Streaming(new PieceStream([
            "data: {\"choices\":[{\"delta\":{\"content\":\"ok\"},\"finish_reason\":\"stop\"}]}\n\n",
            "data: [DONE]\n\n",
        ]));
        var remoteAgent = new OpenAiAgentChat(
            new HttpClient(remoteAgentServer),
            new Uri("https://api.openai.com/v1/chat/completions"),
            "gpt-5",
            "sk-key",
            new PredictionTuning(0.2f, 0.9f, 40, 0, 1.1f, PredictionTuning.THINK_OFF),
            256);
        await foreach (AgentDelta _ in remoteAgent.Chat([new AgentMessage("user", "hi")], [], CancellationToken.None)) { }
        using (JsonDocument agentDoc = JsonDocument.Parse(Assert.Single(remoteAgentServer.Sent).Body))
        {
            Assert.False(agentDoc.RootElement.TryGetProperty("chat_template_kwargs", out _));
            Assert.False(agentDoc.RootElement.TryGetProperty("cache_prompt", out _));
            Assert.False(agentDoc.RootElement.TryGetProperty("top_k", out _));
            Assert.False(agentDoc.RootElement.TryGetProperty("repeat_penalty", out _));
        }

        var localAgentServer = FakeServer.Streaming(new PieceStream([
            "data: {\"choices\":[{\"delta\":{\"content\":\"ok\"},\"finish_reason\":\"stop\"}]}\n\n",
            "data: [DONE]\n\n",
        ]));
        var localAgent = new OpenAiAgentChat(
            new HttpClient(localAgentServer),
            new Uri("http://127.0.0.1:8080/v1/chat/completions"),
            "local",
            null,
            new PredictionTuning(0.2f, 0.9f, 40, 0, 1.1f, PredictionTuning.THINK_OFF),
            256)
        {
            CachePrompt = true,
        };
        await foreach (AgentDelta _ in localAgent.Chat([new AgentMessage("user", "hi")], [], CancellationToken.None)) { }
        using (JsonDocument localDoc = JsonDocument.Parse(Assert.Single(localAgentServer.Sent).Body))
        {
            Assert.True(localDoc.RootElement.GetProperty("cache_prompt").GetBoolean());
            Assert.False(localDoc.RootElement.GetProperty("chat_template_kwargs").GetProperty("enable_thinking").GetBoolean());
        }

        var llamaStream = Assert.IsType<OpenAiChat>(ChatStreams.Make(PredictionProviders.LLAMACPP, "http://127.0.0.1:8080", "local", "ignored", PredictionTuning.Usual, 128));
        Assert.True(llamaStream.CachePrompt);
        var openAiStream = Assert.IsType<OpenAiChat>(ChatStreams.Make(PredictionProviders.OPENAI, "https://api.openai.com/v1", "gpt-5", "sk", PredictionTuning.Usual, 128));
        Assert.False(openAiStream.CachePrompt);

        var llamaAgent = Assert.IsType<OpenAiAgentChat>(AgentChats.Make(PredictionProviders.LLAMACPP, "http://127.0.0.1:8080", "local", "ignored", PredictionTuning.Usual, 128, 8192));
        Assert.True(llamaAgent.CachePrompt);
        var openAiAgent = Assert.IsType<OpenAiAgentChat>(AgentChats.Make(PredictionProviders.OPENAI, "https://api.openai.com/v1", "gpt-5", "sk", PredictionTuning.Usual, 128, 8192));
        Assert.False(openAiAgent.CachePrompt);
    }

    [Fact]
    public async Task LlamaCppServer_Start_returns_true_when_adopting_router_under_another_alias()
    {
        const string routerJson = """
            {"data":[
              {"id":"router-qwen","status":{"value":"loaded","args":["llama-server","--model","/models/qwen.gguf","-c","8192"]}}
            ]}
            """;
        var fakeHttp = new FakeServer(_ => Task.FromResult(new HttpResponseMessage(HttpStatusCode.OK)
        {
            Content = new StringContent(routerJson, Encoding.UTF8, "application/json"),
        }));
        using var server = new LlamaCppServer(new HttpClient(fakeHttp));
        var config = new LlamaCppServerConfig("llama-server", "/models/qwen.gguf", "local", 8080, 8192, LlamaCppServerArgs.AUTO, "");

        bool started = await server.Start(config);

        Assert.True(started);
        Assert.Equal(LlamaCppServerState.Ready, server.State);
        Assert.True(server.Adopted);
        Assert.Equal("router-qwen", server.Config?.Alias);
    }

    [Fact]
    public async Task PredictionCache_isolates_paths_and_history_and_PredictNow_bypasses_cache()
    {
        var clock = new HandClock();
        var docA = new object();
        var docB = new object();
        int version = 1;
        string activePath = "src/a.cs";
        string[] lines = ["int x = "];
        var provider = new ScriptedProvider("42;");
        var engine = new PredictionEngine(clock)
        {
            ProviderOverride = provider,
            Options = () => PredictionTestKit.Options("qwen", debounce: 100),
            Snapshot = asked => new PredictionSnapshot(asked, version, activePath, "csharp", lines, 0, lines[0].Length),
        };

        engine.Edited(docA, ++version);
        clock.Advance(200);
        engine.Tick();
        await engine.Running;
        Assert.False(engine.Take()!.FromCache);
        Assert.Equal(1, provider.Asked);

        // Identical text in a different file path must miss the cache
        activePath = "src/b.cs";
        engine.Edited(docB, ++version);
        clock.Advance(200);
        engine.Tick();
        await engine.Running;
        Assert.False(engine.Take()!.FromCache);
        Assert.Equal(2, provider.Asked);

        // Same file and text with manual PredictNow(bypassCache: true) must bypass cache and query provider again
        activePath = "src/a.cs";
        engine.PredictNow(docA, bypassCache: true);
        engine.Tick();
        await engine.Running;
        Assert.False(engine.Take()!.FromCache);
        Assert.Equal(3, provider.Asked);

        // Different edit history on same text around caret produces a distinct cache key
        string keyWithoutHistory = PredictionCache.Key("int x = ", 8, "m", "qwen", "src/a.cs", "");
        string keyWithHistory = PredictionCache.Key("int x = ", 8, "m", "qwen", "src/a.cs", "1:ABCDEF0123456789");
        Assert.NotEqual(keyWithoutHistory, keyWithHistory);
    }

    [Fact]
    public async Task OllamaProvider_keeps_stops_and_exact_num_predict_when_thinking_off_or_unsupported()
    {
        static FakeServer MakeServer(bool thinks) => new(request =>
        {
            if (request.RequestUri!.AbsolutePath.EndsWith("/show", StringComparison.Ordinal))
            {
                return Task.FromResult(new HttpResponseMessage(HttpStatusCode.OK)
                {
                    Content = new StringContent(thinks ? "{\"capabilities\":[\"completion\",\"thinking\"]}" : "{\"capabilities\":[\"completion\"]}"),
                });
            }
            return Task.FromResult(new HttpResponseMessage(HttpStatusCode.OK)
            {
                Content = new StreamContent(new PieceStream(["{\"response\":\"x\",\"done\":true}\n"])),
            });
        });

        var templated = new PredictionWireRequest("PROMPT", "SUFFIX", 77, ["\n\n"], "qwen");

        // Case 1: thinking explicitly off on a thinking-capable model
        var offServer = MakeServer(thinks: true);
        var offProvider = new OllamaProvider(new HttpClient(offServer), PredictionProviders.OllamaUrl("http://localhost:11434")!, "qwen3:" + Guid.NewGuid())
        {
            Tuning = PredictionTuning.Usual with { Thinking = PredictionTuning.THINK_OFF },
        };
        await foreach (string _ in offProvider.Complete(templated, CancellationToken.None)) { }
        using (JsonDocument body = JsonDocument.Parse(offServer.Sent.Single(s => s.Request.RequestUri!.AbsolutePath.EndsWith("/generate", StringComparison.Ordinal)).Body))
        {
            JsonElement options = body.RootElement.GetProperty("options");
            Assert.Equal(77, options.GetProperty("num_predict").GetInt32());
            Assert.Equal("\n\n", options.GetProperty("stop")[0].GetString());
            Assert.False(body.RootElement.GetProperty("think").GetBoolean());
        }

        // Case 2: thinking requested on a model that cannot think
        var nonThinkingServer = MakeServer(thinks: false);
        var nonThinkingProvider = new OllamaProvider(new HttpClient(nonThinkingServer), PredictionProviders.OllamaUrl("http://localhost:11434")!, "coder:" + Guid.NewGuid())
        {
            Tuning = PredictionTuning.Usual with { Thinking = PredictionTuning.THINK_ON },
        };
        await foreach (string _ in nonThinkingProvider.Complete(templated, CancellationToken.None)) { }
        using (JsonDocument body = JsonDocument.Parse(nonThinkingServer.Sent.Single(s => s.Request.RequestUri!.AbsolutePath.EndsWith("/generate", StringComparison.Ordinal)).Body))
        {
            JsonElement options = body.RootElement.GetProperty("options");
            Assert.Equal(77, options.GetProperty("num_predict").GetInt32());
            Assert.Equal("\n\n", options.GetProperty("stop")[0].GetString());
            Assert.False(body.RootElement.TryGetProperty("think", out _));
        }
    }

    [Fact]
    public void TerminalPredictionOptions_refreshes_when_settings_mutated_in_place()
    {
        var settings = new HexSettings(null)
        {
            EditPredictions = true,
            EditPredictionsTerminal = true,
            EditPredictionsProvider = PredictionProviders.OLLAMA,
            EditPredictionsApiUrl = HexSettings.OLLAMA_URL,
            EditPredictionsModel = "qwen2.5-coder:1.5b",
        };

        PredictionOptions? cached = null;
        HexSettings? cachedOf = null;
        string? cachedKey = null;

        PredictionOptions? first = DawnScene.ResolveTerminalPredictionOptions(settings, ref cached, ref cachedOf, ref cachedKey);
        Assert.NotNull(first);
        Assert.Equal("qwen2.5-coder:1.5b", first!.Model);

        // Mutate the same HexSettings instance in place
        settings.EditPredictionsModel = "qwen3:8b";
        settings.EditPredictionsTemperature = 0.4f;
        settings.EditPredictionsTopP = 0.9f;
        settings.EditPredictionsTopK = 25;

        PredictionOptions? updated = DawnScene.ResolveTerminalPredictionOptions(settings, ref cached, ref cachedOf, ref cachedKey);
        Assert.NotNull(updated);
        Assert.Equal("qwen3:8b", updated!.Model);
        Assert.Equal(0.4f, updated.Tuning.Temperature);
        Assert.NotSame(first, updated);
    }

    [Fact]
    public void FileId_preserves_casing_for_ordinal_comparison_and_Unpack_resolves_tar_symlinks_safely()
    {
        string ordinalA = LocalModelLibrary.FileIdForComparison(Path.Combine(folder, "MixedCase.gguf"), StringComparison.Ordinal);
        string ordinalB = LocalModelLibrary.FileIdForComparison(Path.Combine(folder, "mixedcase.gguf"), StringComparison.Ordinal);
        Assert.NotEqual(ordinalA, ordinalB);
        Assert.EndsWith("MixedCase.gguf", ordinalA, StringComparison.Ordinal);

        string insensA = LocalModelLibrary.FileIdForComparison(Path.Combine(folder, "MixedCase.gguf"), StringComparison.OrdinalIgnoreCase);
        string insensB = LocalModelLibrary.FileIdForComparison(Path.Combine(folder, "mixedcase.gguf"), StringComparison.OrdinalIgnoreCase);
        Assert.Equal(insensA, insensB);

        // Forward-declared + chained symlinks in tar.gz
        string tar = Path.Combine(folder, "libs.tar.gz");
        using (FileStream file = File.Create(tar))
        using (var gzip = new GZipStream(file, CompressionLevel.Fastest))
        using (var writer = new TarWriter(gzip))
        {
            writer.WriteEntry(new PaxTarEntry(TarEntryType.SymbolicLink, "bin/libllama.so") { LinkName = "libllama.so.0" });
            writer.WriteEntry(new PaxTarEntry(TarEntryType.SymbolicLink, "bin/libllama.so.0") { LinkName = "libllama.so.0.0.1" });
            writer.WriteEntry(new PaxTarEntry(TarEntryType.RegularFile, "bin/libllama.so.0.0.1")
            {
                DataStream = new MemoryStream("shared-lib-bytes"u8.ToArray()),
            });
        }

        string outDir = Path.Combine(folder, "unpacked");
        LlamaCppDownload.Unpack(tar, outDir);
        Assert.Equal("shared-lib-bytes", File.ReadAllText(Path.Combine(outDir, "bin", "libllama.so.0.0.1")));
        Assert.Equal("shared-lib-bytes", File.ReadAllText(Path.Combine(outDir, "bin", "libllama.so.0")));
        Assert.Equal("shared-lib-bytes", File.ReadAllText(Path.Combine(outDir, "bin", "libllama.so")));

        // Traversal and rooted symlink targets are rejected
        string traversalTar = Path.Combine(folder, "traversal.tar.gz");
        using (FileStream file = File.Create(traversalTar))
        using (var gzip = new GZipStream(file, CompressionLevel.Fastest))
        using (var writer = new TarWriter(gzip))
            writer.WriteEntry(new PaxTarEntry(TarEntryType.SymbolicLink, "bin/evil") { LinkName = "../../outside.txt" });
        Assert.Throws<InvalidDataException>(() => LlamaCppDownload.Unpack(traversalTar, Path.Combine(folder, "out-traversal")));

        string rootedTar = Path.Combine(folder, "rooted.tar.gz");
        using (FileStream file = File.Create(rootedTar))
        using (var gzip = new GZipStream(file, CompressionLevel.Fastest))
        using (var writer = new TarWriter(gzip))
            writer.WriteEntry(new PaxTarEntry(TarEntryType.SymbolicLink, "bin/evil") { LinkName = "/etc/passwd" });
        Assert.Throws<InvalidDataException>(() => LlamaCppDownload.Unpack(rootedTar, Path.Combine(folder, "out-rooted")));
    }

    [Fact]
    public void InstructMentions_Parse_preserves_verbatim_identifiers_and_decorators()
    {
        (string csharpInstruction, List<string> csharpFiles, bool csharpDiag) =
            InstructMentions.Parse("rename @class and @event to @handler using @src/Model.cs");
        Assert.Equal("rename @class and @event to @handler using", csharpInstruction);
        Assert.Equal(["src/Model.cs"], csharpFiles);
        Assert.False(csharpDiag);

        (string decInstruction, List<string> decFiles, bool decDiag) =
            InstructMentions.Parse("add @dataclass and @override and @Component({ selector: 'app-x' }) and @app.route('/v1') with @diagnostics");
        Assert.Equal("add @dataclass and @override and @Component({ selector: 'app-x' }) and @app.route('/v1') with", decInstruction);
        Assert.Empty(decFiles);
        Assert.True(decDiag);
    }
}
