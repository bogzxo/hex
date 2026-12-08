using System.Net;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;

using Hex.Core;
using Hex.Dawn;
using Hex.Module.Agentic;

using Horizon.HIDL;
using Horizon.HIDL.Library;
using Horizon.HIDL.Runtime;

namespace Hex.Tests;

/// <summary>
/// End-to-end tests for Local AI multimodal image support (extension, protocol, loop, store, OpenAI/Ollama providers,
/// mmproj pairing, llama-server args/presets), native Qwen3.5-9B vision &amp; abliterated catalog entries, Hugging Face
/// URL discovery, and Ollama pull streaming.
/// </summary>
public sealed class LocalAiVisionAndHuggingFaceTests : IDisposable
{
    private readonly string _dir = Directory.CreateTempSubdirectory("hex-vision-hf-").FullName;
    private const long GIB = 1L << 30;
    private const string TINY_PNG_B64 = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";

    public void Dispose() { try { Directory.Delete(_dir, true); } catch (IOException) { } }

    private sealed class FakeHttp(Func<HttpRequestMessage, HttpResponseMessage> respond) : HttpMessageHandler
    {
        public readonly List<string> Bodies = [];
        public readonly List<Uri> Uris = [];

        protected override async Task<HttpResponseMessage> SendAsync(HttpRequestMessage request, CancellationToken cancellationToken)
        {
            Uris.Add(request.RequestUri!);
            if (request.Content is not null)
                Bodies.Add(await request.Content.ReadAsStringAsync(cancellationToken));
            return respond(request);
        }
    }

    private static byte[] MakeGguf(string architecture, string name, bool withVisionKey = false)
    {
        using var kv = new MemoryStream();
        using var w = new BinaryWriter(kv, Encoding.UTF8, true);
        int count = 0;
        void Str(string s) { byte[] b = Encoding.UTF8.GetBytes(s); w.Write((ulong)b.Length); w.Write(b); }
        void Text(string key, string value) { Str(key); w.Write(8u); Str(value); count++; }
        void U32(string key, uint value) { Str(key); w.Write(4u); w.Write(value); count++; }
        Text("general.architecture", architecture);
        Text("general.name", name);
        Text("tokenizer.chat_template", "{{ messages }}");
        if (withVisionKey)
            U32($"{architecture}.vision.block_count", 24);
        using var ms = new MemoryStream();
        using var o = new BinaryWriter(ms);
        o.Write(Encoding.ASCII.GetBytes("GGUF"));
        o.Write(3u); o.Write(0UL); o.Write((ulong)count);
        w.Flush();
        o.Write(kv.ToArray());
        o.Flush();
        return ms.ToArray();
    }

    // ---- 1. Local Agent multimodal image protocol, loop, store, OpenAI & Ollama ----

    [Fact]
    public void Local_agent_protocol_reads_message_images_and_routes_them()
    {
        string line = """{"type":"message","text":"What is this?","images":[{"media_type":"image/png","data":"QUJD","path":"C:/tmp/p.png"}]}""";
        LocalAgentInput.Message parsed = Assert.IsType<LocalAgentInput.Message>(LocalAgentProtocol.Read(line));
        Assert.Equal("What is this?", parsed.Text);
        AgentImage img = Assert.Single(parsed.Images!);
        Assert.Equal("image/png", img.MediaType);
        Assert.Equal("QUJD", img.Data);
        Assert.Equal("C:/tmp/p.png", img.Path);

        using var router = new LocalAgentInputRouter();
        router.Route(line);
        Assert.True(router.Messages.TryRead(out LocalAgentInput.Message? queued));
        Assert.Equal("What is this?", queued!.Text);
        Assert.Single(queued.Images!);
    }

    [Fact]
    public void Local_agent_store_persists_image_paths_and_reloads_bytes_from_disk()
    {
        string pngPath = Path.Combine(_dir, "sample.png");
        byte[] raw = Convert.FromBase64String(TINY_PNG_B64);
        File.WriteAllBytes(pngPath, raw);

        var store = new LocalAgentStore(Path.Combine(_dir, "sessions"));
        string session = store.NewSession();
        store.Save(session, [new AgentMessage("user", "look", Images: [new AgentImage("image/png", TINY_PNG_B64, pngPath)])]);

        string savedJson = File.ReadAllText(Path.Combine(_dir, "sessions", session + ".json"));
        Assert.DoesNotContain(TINY_PNG_B64, savedJson); // keeps session file compact by referencing path
        Assert.Contains("sample.png", savedJson);

        List<AgentMessage>? loaded = store.Load(session);
        Assert.NotNull(loaded);
        AgentImage reloaded = Assert.Single(loaded![0].Images!);
        Assert.Equal("image/png", reloaded.MediaType);
        Assert.Equal(TINY_PNG_B64, reloaded.Data);
        Assert.Equal(pngPath, reloaded.Path);
    }

    [Fact]
    public async Task OpenAiAgentChat_sends_multimodal_image_url_parts_and_reports_missing_mmproj_clearly()
    {
        var server = new FakeHttp(_ => new HttpResponseMessage(HttpStatusCode.OK)
        {
            Content = new StringContent("data: {\"choices\":[{\"delta\":{\"content\":\"red\"},\"finish_reason\":\"stop\"}]}\ndata: [DONE]\n", Encoding.UTF8, "text/event-stream"),
        });

        var chat = new OpenAiAgentChat(new HttpClient(server), OpenAiChat.Url("http://127.0.0.1:8080/v1")!, "qwen3.5-9b", null, PredictionTuning.Usual, 64);
        var messages = new List<AgentMessage>
        {
            new("user", "What colour?", Images: [new AgentImage("image/png", TINY_PNG_B64)]),
        };

        var texts = new List<string>();
        await foreach (AgentDelta delta in chat.Chat(messages, [], CancellationToken.None))
            if (delta is AgentDelta.Text t) texts.Add(t.Value);

        Assert.Equal(["red"], texts);
        JsonObject sent = JsonNode.Parse(server.Bodies[0])!.AsObject();
        JsonArray content = sent["messages"]![0]!["content"]!.AsArray();
        Assert.Equal(2, content.Count);
        Assert.Equal("image_url", content[0]!["type"]!.GetValue<string>());
        Assert.Equal($"data:image/png;base64,{TINY_PNG_B64}", content[0]!["image_url"]!["url"]!.GetValue<string>());
        Assert.Equal("text", content[1]!["type"]!.GetValue<string>());
        Assert.Equal("What colour?", content[1]!["text"]!.GetValue<string>());

        // Verify llama.cpp missing-mmproj error becomes an actionable message
        var noVision = new FakeHttp(_ => new HttpResponseMessage(HttpStatusCode.InternalServerError)
        {
            Content = new StringContent("""{"error":{"code":500,"message":"image input is not supported - hint: if this is unexpected, you may need to provide the mmproj"}}""", Encoding.UTF8, "application/json"),
        });
        var failingChat = new OpenAiAgentChat(new HttpClient(noVision), OpenAiChat.Url("http://127.0.0.1:8080/v1")!, "qwen3.5-9b", null, PredictionTuning.Usual, 64);
        PredictionException ex = await Assert.ThrowsAsync<PredictionException>(async () =>
        {
            await foreach (AgentDelta _ in failingChat.Chat(messages, [], CancellationToken.None)) { }
        });
        Assert.Contains("mmproj", ex.Message, StringComparison.OrdinalIgnoreCase);
        Assert.Contains("Local AI", ex.Message, StringComparison.OrdinalIgnoreCase);
    }

    [Fact]
    public async Task OllamaAgentChat_sends_base64_images_array()
    {
        var server = new FakeHttp(req =>
        {
            if (req.RequestUri!.AbsolutePath.EndsWith("/api/show", StringComparison.Ordinal))
                return new HttpResponseMessage(HttpStatusCode.OK) { Content = new StringContent("""{"capabilities":["completion","tools","vision"]}""", Encoding.UTF8, "application/json") };
            return new HttpResponseMessage(HttpStatusCode.OK)
            {
                Content = new StringContent("""{"message":{"role":"assistant","content":"blue"},"done":true,"done_reason":"stop"}""" + "\n", Encoding.UTF8, "application/x-ndjson"),
            };
        });

        var chat = new OllamaAgentChat(new HttpClient(server), OllamaChat.Url("http://127.0.0.1:11434")!, "lukey03/qwen3.5-9b-abliterated-vision", PredictionTuning.Usual, 64, 0);
        var messages = new List<AgentMessage>
        {
            new("user", "Describe", Images: [new AgentImage("image/png", TINY_PNG_B64)]),
        };

        var texts = new List<string>();
        await foreach (AgentDelta delta in chat.Chat(messages, [], CancellationToken.None))
            if (delta is AgentDelta.Text t) texts.Add(t.Value);

        Assert.Equal(["blue"], texts);
        string chatBody = server.Bodies.Last();
        JsonObject sent = JsonNode.Parse(chatBody)!.AsObject();
        JsonArray imgs = sent["messages"]![0]!["images"]!.AsArray();
        Assert.Equal(TINY_PNG_B64, Assert.Single(imgs)!.GetValue<string>());
    }

    [Fact]
    public void Local_models_extension_forwards_attached_raster_images_and_skips_pdfs()
    {
        string pngPath = Path.Combine(_dir, "pasted.png");
        string pdfPath = Path.Combine(_dir, "doc.pdf");
        File.WriteAllBytes(pngPath, Convert.FromBase64String(TINY_PNG_B64));
        File.WriteAllBytes(pdfPath, Encoding.ASCII.GetBytes("%PDF-1.4"));

        string extFolder = Path.Combine(Path.GetDirectoryName(typeof(HexAgentChatApi).Assembly.Location)!, "Assets", "hex", "extensions", "local_models");
        if (!Directory.Exists(extFolder))
            extFolder = Path.GetFullPath(Path.Combine(AppContext.BaseDirectory, "..", "..", "..", "..", "Hex.Dawn", "Assets", "hex", "extensions", "local_models"));
        Assert.True(Directory.Exists(extFolder), $"Expected local_models extension at {extFolder}");

        ObjectValue? registered = null;
        var host = Natives.Object(
            ("executable", new StringValue("Hex.exe")),
            ("temp", new StringValue(_dir)),
            ("say", Natives.Action("say", _ => { })),
            ("agent", Natives.Action("agent", args => registered = args.Object(0))),
            ("json_set", Natives.Action("json_set", _ => { })),
            ("workspace", Natives.Function("workspace", _ => new ListValue([new StringValue(_dir)]))));

        var runtime = new HIDLRuntime { BaseDirectory = extFolder };
        runtime.UserScope.DeclareSystem("hex", host);
        runtime.RunFile(Path.Combine(extFolder, "extension.hor"));
        runtime.Invoke(runtime.UserScope.Variables["on_start"], host);
        Assert.NotNull(registered);

        var run = (ObjectValue)registered!.Value.Properties["run"];
        IRuntimeValue messageFn = run.Properties["message"];

        var chat = new HexAgentChat(1, "local") { Attached = [pngPath, pdfPath] };
        ObjectValue chatApi = HexAgentChatApi.Of(chat, _dir);
        IRuntimeValue result = runtime.Invoke(messageFn, new StringValue("check image"), chatApi);
        string json = HexJson.FromHidl(result)!.ToJsonString();

        JsonObject obj = JsonNode.Parse(json)!.AsObject();
        Assert.Equal("message", obj["type"]!.GetValue<string>());
        Assert.Equal("check image", obj["text"]!.GetValue<string>());
        JsonArray imgs = obj["images"]!.AsArray();
        JsonObject one = Assert.Single(imgs)!.AsObject();
        Assert.Equal("image/png", one["media_type"]!.GetValue<string>());
        Assert.Equal(TINY_PNG_B64, one["data"]!.GetValue<string>());
    }

    // ---- 2. mmproj pairing, GGUF vision detection, llama-server args & preset ----

    [Fact]
    public void Projectors_pair_only_with_matching_models_in_flat_folders_and_any_model_in_dedicated_folders()
    {
        string flat = Path.Combine(_dir, "flat");
        Directory.CreateDirectory(flat);
        string qwen = Path.Combine(flat, "Qwen3.5-9B-UD-Q4_K_XL.gguf");
        string ablit = Path.Combine(flat, "Qwen3.5-9B-abliterated-vision-Q4_K_M.gguf");
        string mellum = Path.Combine(flat, "Mellum2.1-12B-A2.5B-Thinking-Q4_K_M.gguf");
        string mmproj = Path.Combine(flat, "mmproj-Qwen3.5-9B-F16.gguf");
        File.WriteAllBytes(qwen, MakeGguf("qwen35", "Qwen3.5-9B"));
        File.WriteAllBytes(ablit, MakeGguf("qwen35", "Qwen3.5-9B-abliterated-vision", withVisionKey: true));
        File.WriteAllBytes(mellum, MakeGguf("mellum", "Mellum2.1"));
        File.WriteAllBytes(mmproj, MakeGguf("clip", "Qwen3.5-9B"));

        Assert.Equal(Path.GetFullPath(mmproj), LocalModelProjectors.Find(qwen, LlamaCppModels.OfFile(qwen)));
        Assert.Equal(Path.GetFullPath(mmproj), LocalModelProjectors.Find(ablit, LlamaCppModels.OfFile(ablit)));
        Assert.Null(LocalModelProjectors.Find(mellum, LlamaCppModels.OfFile(mellum)));

        // Dedicated subfolder with generic mmproj-F16.gguf pairs automatically
        string sub = Path.Combine(_dir, "sub");
        Directory.CreateDirectory(sub);
        string subModel = Path.Combine(sub, "custom-vl-Q4_K_M.gguf");
        string subProj = Path.Combine(sub, "mmproj-F16.gguf");
        File.WriteAllBytes(subModel, MakeGguf("llama", "Custom-VL"));
        File.WriteAllBytes(subProj, MakeGguf("clip", "clip"));
        Assert.Equal(Path.GetFullPath(subProj), LocalModelProjectors.Find(subModel));

        // Scoped naming avoids collisions in flat folders
        Assert.Equal("mmproj-Qwen3.5-9B-F16.gguf", LocalModelProjectors.ScopedFileName("unsloth/Qwen3.5-9B-GGUF", "mmproj-F16.gguf"));
        Assert.Equal("mmproj-Qwen3.5-9B-F16.gguf", LocalModelProjectors.ScopedFileName("unsloth/Qwen3.5-9B-GGUF", "mmproj-Qwen3.5-9B-F16.gguf"));

        // Library scan sets LocalModelCaps.Vision and MmprojPath
        var library = new LocalModelLibrary(() => [flat], Path.Combine(_dir, "cache.json"), null, () => 12 * GIB, () => null) { OllamaEnabled = false };
        library.RefreshNow();
        LocalModel qwenModel = Assert.Single(library.Models, m => m.Path == qwen);
        LocalModel mellumModel = Assert.Single(library.Models, m => m.Path == mellum);
        Assert.True(qwenModel.Caps.HasFlag(LocalModelCaps.Vision));
        Assert.Equal(Path.GetFullPath(mmproj), qwenModel.MmprojPath);
        Assert.False(mellumModel.Caps.HasFlag(LocalModelCaps.Vision));
        Assert.Null(mellumModel.MmprojPath);
    }

    [Fact]
    public void LlamaCppServerArgs_wires_mmproj_in_both_single_and_routed_preset_modes()
    {
        var mmprojs = new Dictionary<string, string> { ["qwen3.5-9b"] = @"D:\models\mmproj-Qwen3.5-9B-F16.gguf" };
        var single = new LlamaCppServerConfig(@"D:\llama\llama-server.exe", @"D:\models\Qwen3.5-9B-UD-Q4_K_XL.gguf", "qwen3.5-9b", 8080, 32768, LlamaCppServerArgs.AUTO, "--threads 8", ModelMmprojs: mmprojs);
        List<string> args = LlamaCppServerArgs.Build(single);
        int idx = args.IndexOf("--mmproj");
        Assert.True(idx >= 0);
        Assert.Equal(@"D:\models\mmproj-Qwen3.5-9B-F16.gguf", args[idx + 1]);
        Assert.Equal(["--threads", "8"], args.TakeLast(2)); // Extra still comes last

        var routed = single with { Others = [("mellum2.1", @"D:\models\Mellum.gguf")] };
        string preset = LlamaCppServerArgs.Preset(routed);
        Assert.Contains("mmproj = D:\\models\\mmproj-Qwen3.5-9B-F16.gguf\n", preset);

        // Changing mmproj invalidates SameServer so llama-server restarts with vision enabled
        var withoutMmproj = single with { ModelMmprojs = null };
        Assert.False(single.SameServer(withoutMmproj));
    }

    // ---- 3. Native catalog support, Hugging Face URL browser & Ollama pull ----

    [Fact]
    public void Catalog_includes_Qwen35_vision_projector_and_lukey03_abliterated_models()
    {
        LlamaCppModel qwen = LlamaCppModels.Find("qwen3.5-9b")!;
        Assert.True(qwen.HasMmproj);
        Assert.True(qwen.Caps.HasFlag(LocalModelCaps.Vision));
        Assert.Matches("^[0-9a-f]{64}$", qwen.MmprojSha256);

        LlamaCppModel ablit = LlamaCppModels.Find("qwen3.5-9b-abliterated")!;
        Assert.Equal("lukey03/Qwen3.5-9B-abliterated-GGUF", ablit.Repository);
        Assert.Equal("Qwen3.5-9B-abliterated-Q4_K_M.gguf", ablit.File);
        Assert.Equal("lukey03/qwen3.5-9b-abliterated-vision", ablit.OllamaName);
        Assert.True(ablit.HasMmproj);
        Assert.True(ablit.Caps.HasFlag(LocalModelCaps.Vision));
        Assert.Null(LlamaCppModels.Find("qwen3.5-9b-abliterated-vision"));

        LlamaCppModel qwythos = LlamaCppModels.Find("qwythos-9b-mythos-5-1m")!;
        Assert.Equal("empero-ai/Qwythos-9B-Claude-Mythos-5-1M-GGUF", qwythos.Repository);
        Assert.Equal(1_048_576, qwythos.Context);
        Assert.True(qwythos.HasMmproj);
        Assert.True(qwythos.Caps.HasFlag(LocalModelCaps.Vision));
        Assert.Matches("^[0-9a-f]{64}$", qwythos.MmprojSha256);
        Assert.Equal(PredictionModelKind.FimAndInstruct, PredictionModels.FromName(qwythos.Title));

        LlamaCppModel mellumInstruct = LlamaCppModels.Find("mellum2.1-instruct")!;
        Assert.Equal("JetBrains/Mellum2.1-12B-A2.5B-Instruct-GGUF", mellumInstruct.Repository);
        Assert.False(mellumInstruct.Caps.HasFlag(LocalModelCaps.Thinking));
        Assert.Matches("^[0-9a-f]{64}$", mellumInstruct.Sha256);
    }

    [Fact]
    public void HuggingFaceModels_parses_urls_repos_and_ollama_commands()
    {
        Assert.Equal("lukey03/Qwen3.5-9B-abliterated", HuggingFaceModels.ParseInput("https://huggingface.co/lukey03/Qwen3.5-9B-abliterated")!.Repository);
        Assert.Equal("empero-ai/Qwythos-9B-Claude-Mythos-5-1M", HuggingFaceModels.ParseInput("https://huggingface.co/empero-ai/Qwythos-9B-Claude-Mythos-5-1M")!.Repository);
        Assert.Equal("unsloth/Qwen3.5-9B-GGUF", HuggingFaceModels.ParseInput("https://hf.co/unsloth/Qwen3.5-9B-GGUF/blob/main/Qwen3.5-9B-UD-Q4_K_XL.gguf")!.Repository);
        Assert.Equal("Qwen3.5-9B-UD-Q4_K_XL.gguf", HuggingFaceModels.ParseInput("https://hf.co/unsloth/Qwen3.5-9B-GGUF/blob/main/Qwen3.5-9B-UD-Q4_K_XL.gguf")!.SelectedFile);
        Assert.Equal("lukey03/Qwen3.5-9B-abliterated", HuggingFaceModels.ParseInput("lukey03/Qwen3.5-9B-abliterated")!.Repository);
        Assert.Equal("lukey03/qwen3.5-9b-abliterated-vision", HuggingFaceModels.ParseInput("ollama run lukey03/qwen3.5-9b-abliterated-vision")!.OllamaModel);
        Assert.Equal("hf.co/empero-ai/Qwythos-9B-Claude-Mythos-5-1M-GGUF:Q4_K_M", HuggingFaceModels.ParseInput("ollama run hf.co/empero-ai/Qwythos-9B-Claude-Mythos-5-1M-GGUF:Q4_K_M")!.OllamaModel);
    }

    [Fact]
    public async Task HuggingFaceModels_inspects_base_repo_follows_linked_gguf_repo_and_extracts_ollama_and_vision_models()
    {
        string baseReadme = """
            # Qwen3.5-9B-abliterated
            | Format | Repo | Size | Best For |
            | Ollama (text) | `ollama run lukey03/qwen3.5-9b-abliterated` | ~5.2 GB | Easiest setup |
            | Ollama (vision) | `ollama run lukey03/qwen3.5-9b-abliterated-vision` | ~6.1 GB | Easiest setup with vision |
            | GGUF Q4_K_M | [lukey03/Qwen3.5-9B-abliterated-GGUF](https://huggingface.co/lukey03/Qwen3.5-9B-abliterated-GGUF) | ~5.2 GB | llama.cpp |
            """;

        string ggufReadme = """
            | File | Quant | Size | Description |
            | `Qwen3.5-9B-abliterated-vision-Q4_K_M.gguf` | Q4_K_M | ~6.1 GB | Vision + Text |
            | `Qwen3.5-9B-abliterated-Q4_K_M.gguf` | Q4_K_M | ~5.2 GB | Text-only — no vision support |
            """;

        string ggufTree = """
            [
              {"path":"Qwen3.5-9B-abliterated-vision-Q4_K_M.gguf","size":6594462816,"lfs":{"size":6594462816,"oid":"eebf93fe1af74695f4768535489d2af75c862a6bad443fa4b16e1f5a96d04394"}},
              {"path":"Qwen3.5-9B-abliterated-Q4_K_M.gguf","size":5627044704,"lfs":{"size":5627044704,"oid":"dba64d0e5cce0739e27535ee0a6b75249eb8006ce8b2d6c060e20750035c4695"}}
            ]
            """;

        var server = new FakeHttp(req =>
        {
            string url = req.RequestUri!.AbsoluteUri;
            if (url.EndsWith("/api/models/lukey03/Qwen3.5-9B-abliterated", StringComparison.Ordinal))
                return new HttpResponseMessage(HttpStatusCode.OK) { Content = new StringContent("""{"id":"lukey03/Qwen3.5-9B-abliterated","cardData":{"base_model":"Qwen/Qwen3.5-9B"}}""") };
            if (url.Contains("/api/models/lukey03/Qwen3.5-9B-abliterated/tree/main", StringComparison.Ordinal))
                return new HttpResponseMessage(HttpStatusCode.OK) { Content = new StringContent("""[{"path":"model.safetensors","size":1000}]""") };
            if (url.EndsWith("/lukey03/Qwen3.5-9B-abliterated/raw/main/README.md", StringComparison.Ordinal))
                return new HttpResponseMessage(HttpStatusCode.OK) { Content = new StringContent(baseReadme) };
            if (url.EndsWith("/api/models/lukey03/Qwen3.5-9B-abliterated-GGUF", StringComparison.Ordinal))
                return new HttpResponseMessage(HttpStatusCode.OK) { Content = new StringContent("""{"id":"lukey03/Qwen3.5-9B-abliterated-GGUF","pipeline_tag":"image-text-to-text","cardData":{"base_model":"Qwen/Qwen3.5-9B"}}""") };
            if (url.Contains("/api/models/lukey03/Qwen3.5-9B-abliterated-GGUF/tree/main", StringComparison.Ordinal))
                return new HttpResponseMessage(HttpStatusCode.OK) { Content = new StringContent(ggufTree) };
            if (url.EndsWith("/lukey03/Qwen3.5-9B-abliterated-GGUF/raw/main/README.md", StringComparison.Ordinal))
                return new HttpResponseMessage(HttpStatusCode.OK) { Content = new StringContent(ggufReadme) };
            return new HttpResponseMessage(HttpStatusCode.NotFound);
        });

        HuggingFaceInspection result = await HuggingFaceModels.InspectAsync("https://huggingface.co/lukey03/Qwen3.5-9B-abliterated", new HttpClient(server));

        Assert.Equal(["lukey03/Qwen3.5-9B-abliterated", "lukey03/Qwen3.5-9B-abliterated-GGUF"], result.InspectedRepos);
        Assert.Equal(3, result.Options.Count);

        // Standard Q4_K_M GGUF is paired with Qwen3.5-9B mmproj for llama.cpp vision; Ollama-only merged *-vision-* GGUF is skipped
        HuggingFaceInstallOption gguf = Assert.Single(result.Options, o => o.Kind == HuggingFaceOptionKind.Gguf && o.Title == "Qwen3.5-9B-abliterated-Q4_K_M.gguf");
        Assert.True(gguf.HasVision);
        Assert.NotNull(gguf.Projector);
        Assert.Equal("mmproj-Qwen3.5-9B-F16.gguf", gguf.Projector!.LocalFileName);
        Assert.DoesNotContain(result.Options, o => o.Title == "Qwen3.5-9B-abliterated-vision-Q4_K_M.gguf");

        HuggingFaceInstallOption ollamaVision = Assert.Single(result.Options, o => o.Kind == HuggingFaceOptionKind.Ollama && o.OllamaModel == "lukey03/qwen3.5-9b-abliterated-vision");
        Assert.True(ollamaVision.HasVision);

        HuggingFaceInstallOption ollamaText = Assert.Single(result.Options, o => o.Kind == HuggingFaceOptionKind.Ollama && o.OllamaModel == "lukey03/qwen3.5-9b-abliterated");
        Assert.False(ollamaText.HasVision);
    }

    [Fact]
    public void GgufReader_flags_ollama_merged_qwen35_with_3_rope_sections_as_llamacpp_incompatible()
    {
        byte[] MakeRopeGguf(int sections)
        {
            using var kv = new MemoryStream();
            using var w = new BinaryWriter(kv, Encoding.UTF8, true);
            void Str(string s) { byte[] b = Encoding.UTF8.GetBytes(s); w.Write((ulong)b.Length); w.Write(b); }
            Str("general.architecture"); w.Write(8u); Str("qwen35");
            Str("qwen35.rope.dimension_sections"); w.Write(9u); w.Write(4u); w.Write((ulong)sections);
            for (int i = 0; i < sections; i++) w.Write((uint)(i + 1));
            using var ms = new MemoryStream();
            using var o = new BinaryWriter(ms);
            o.Write(Encoding.ASCII.GetBytes("GGUF"));
            o.Write(3u); o.Write(0UL); o.Write(2UL);
            w.Flush(); o.Write(kv.ToArray()); o.Flush();
            return ms.ToArray();
        }

        string bad = Path.Combine(_dir, "ollama-merged.gguf");
        string good = Path.Combine(_dir, "standard-qwen35.gguf");
        File.WriteAllBytes(bad, MakeRopeGguf(3));
        File.WriteAllBytes(good, MakeRopeGguf(4));

        Assert.True(GgufReader.Read(bad)!.LlamaCppIncompatible);
        Assert.False(GgufReader.Read(good)!.LlamaCppIncompatible);
    }

    [Fact]
    public void HuggingFaceModels_groups_split_ggufs_and_pairs_repo_mmproj()
    {
        JsonArray tree = JsonNode.Parse("""
            [
              {"path":"Big-VL-Q4_K_M-00001-of-00002.gguf","lfs":{"size":1000,"oid":"a"}},
              {"path":"Big-VL-Q4_K_M-00002-of-00002.gguf","lfs":{"size":2000,"oid":"b"}},
              {"path":"mmproj-F16.gguf","lfs":{"size":500,"oid":"c"}},
              {"path":"mmproj-F32.gguf","lfs":{"size":1000,"oid":"d"}}
            ]
            """)!.AsArray();

        List<HuggingFaceInstallOption> options = HuggingFaceModels.ParseTree("org/Big-VL-GGUF", tree, null, true);
        HuggingFaceInstallOption only = Assert.Single(options);
        Assert.Equal(2, only.Parts.Count);
        Assert.Equal(3000, only.TotalSize);
        Assert.True(only.HasVision);
        Assert.NotNull(only.Projector);
        Assert.Equal("mmproj-F16.gguf", only.Projector!.RemotePath);
        Assert.Equal("mmproj-Big-VL-F16.gguf", only.Projector.LocalFileName);
    }

    [Fact]
    public async Task OllamaPull_streams_progress_and_throws_on_error()
    {
        var ok = new FakeHttp(_ => new HttpResponseMessage(HttpStatusCode.OK)
        {
            Content = new StringContent(
                "{\"status\":\"pulling manifest\"}\n{\"status\":\"downloading\",\"completed\":500,\"total\":1000}\n{\"status\":\"success\"}\n",
                Encoding.UTF8, "application/x-ndjson"),
        });
        var seen = new List<(string Status, long Done, long Total)>();
        await OllamaPull.PullAsync("http://127.0.0.1:11434/v1", "lukey03/qwen3.5-9b-abliterated-vision", (s, d, t) => seen.Add((s, d, t)), CancellationToken.None, new HttpClient(ok));
        Assert.Equal("http://127.0.0.1:11434/api/pull", ok.Uris[0].AbsoluteUri);
        Assert.Contains(("downloading", 500L, 1000L), seen);
        Assert.Contains(("success", 0L, 0L), seen);

        var err = new FakeHttp(_ => new HttpResponseMessage(HttpStatusCode.OK)
        {
            Content = new StringContent("{\"error\":\"pull model manifest: file does not exist\"}\n", Encoding.UTF8, "application/x-ndjson"),
        });
        await Assert.ThrowsAsync<InvalidOperationException>(() =>
            OllamaPull.PullAsync("http://127.0.0.1:11434", "missing/model", null, CancellationToken.None, new HttpClient(err)));
    }

    // ---- 4. Moving llama.cpp, models folder, and individual models to custom folders ----

    [Fact]
    public async Task StorageMover_moves_llamacpp_without_touching_nested_models_and_rewrites_settings()
    {
        string oldLlama = Path.Combine(_dir, "old-llama");
        string oldBuild = Path.Combine(oldLlama, "b13071-cuda");
        string oldModels = Path.Combine(oldLlama, "models");
        string newLlama = Path.Combine(_dir, "custom-llama");
        Directory.CreateDirectory(oldBuild);
        Directory.CreateDirectory(oldModels);
        string oldServer = Path.Combine(oldBuild, "llama-server.exe");
        string oldModel = Path.Combine(oldModels, "Qwen3.5-9B-UD-Q4_K_XL.gguf");
        File.WriteAllText(oldServer, "fake-server");
        File.WriteAllText(oldModel, "fake-model");

        // Reject moving into same or nested folder
        Assert.False(LocalAiStorageMover.PlanMoveLlamaCpp(oldLlama, oldLlama).Ok);
        Assert.False(LocalAiStorageMover.PlanMoveLlamaCpp(oldLlama, Path.Combine(oldLlama, "sub")).Ok);

        LocalAiMovePlan plan = LocalAiStorageMover.PlanMoveLlamaCpp(oldLlama, newLlama, oldModels);
        Assert.True(plan.Ok);
        Assert.Single(plan.Items);
        Assert.Equal(oldServer, plan.Items[0].Source);

        await LocalAiStorageMover.ExecuteAsync(plan, null, CancellationToken.None);

        string expectedServer = Path.Combine(newLlama, "b13071-cuda", "llama-server.exe");
        Assert.True(File.Exists(expectedServer));
        Assert.False(File.Exists(oldServer));
        Assert.True(File.Exists(oldModel)); // nested models untouched

        var settings = new HexSettings(null) { LlamaCppFolder = oldLlama, LlamaCppServer = oldServer };
        LocalAiStorageMover.RewriteLlamaCppSettings(settings, oldLlama, newLlama);
        Assert.Equal(LocalAiStorageMover.NormalizeFolder(newLlama), settings.LlamaCppFolder);
        Assert.Equal(expectedServer, settings.LlamaCppServer);
        Assert.Equal(LocalAiStorageMover.NormalizeFolder(oldModels), settings.LlamaCppModels); // preserved nested models
    }

    [Fact]
    public async Task StorageMover_moves_models_folder_and_rewrites_roles_and_presets()
    {
        string oldModels = Path.Combine(_dir, "models-a");
        string newModels = Path.Combine(_dir, "models-b");
        Directory.CreateDirectory(oldModels);
        string qwen = Path.Combine(oldModels, "Qwen3.5-9B-UD-Q4_K_XL.gguf");
        string mmproj = Path.Combine(oldModels, "mmproj-Qwen3.5-9B-F16.gguf");
        File.WriteAllBytes(qwen, MakeGguf("qwen35", "Qwen3.5-9B"));
        File.WriteAllBytes(mmproj, MakeGguf("clip", "Qwen3.5-9B"));

        LocalAiMovePlan plan = LocalAiStorageMover.PlanMoveModelsFolder(oldModels, newModels);
        Assert.True(plan.Ok);
        Assert.Equal(2, plan.Items.Count);
        await LocalAiStorageMover.ExecuteAsync(plan, null, CancellationToken.None);

        string movedQwen = Path.Combine(newModels, "Qwen3.5-9B-UD-Q4_K_XL.gguf");
        string movedProj = Path.Combine(newModels, "mmproj-Qwen3.5-9B-F16.gguf");
        Assert.True(File.Exists(movedQwen));
        Assert.True(File.Exists(movedProj));
        Assert.False(File.Exists(qwen));

        string oldId = LocalModelLibrary.FileId(qwen);
        var settings = new HexSettings(null)
        {
            LlamaCppModels = oldModels,
            LlamaCppModel = qwen,
            LocalAiPredictModel = oldId,
            LocalAiChatModel = oldId,
            LocalAiPresets = new JsonObject { [oldId] = new JsonObject { ["thinking"] = "off" } }.ToJsonString(),
        };
        LocalAiStorageMover.RewriteModelsFolderSettings(settings, oldModels, newModels);

        string newId = LocalModelLibrary.FileId(movedQwen);
        Assert.Equal(LocalAiStorageMover.NormalizeFolder(newModels), settings.LlamaCppModels);
        Assert.Equal(movedQwen, settings.LlamaCppModel);
        Assert.Equal(newId, settings.LocalAiPredictModel);
        Assert.Equal(newId, settings.LocalAiChatModel);
        JsonObject presetsAfter = JsonNode.Parse(settings.LocalAiPresets)!.AsObject();
        Assert.True(presetsAfter.ContainsKey(newId));
        Assert.False(presetsAfter.ContainsKey(oldId));
    }

    [Fact]
    public async Task StorageMover_moves_single_model_and_copies_shared_mmproj_or_moves_unshared_mmproj()
    {
        string src = Path.Combine(_dir, "src-models");
        string dst1 = Path.Combine(_dir, "dst-1");
        string dst2 = Path.Combine(_dir, "dst-2");
        Directory.CreateDirectory(src);

        string qwen = Path.Combine(src, "Qwen3.5-9B-UD-Q4_K_XL.gguf");
        string ablit = Path.Combine(src, "Qwen3.5-9B-abliterated-vision-Q4_K_M.gguf");
        string mmproj = Path.Combine(src, "mmproj-Qwen3.5-9B-F16.gguf");
        File.WriteAllBytes(qwen, MakeGguf("qwen35", "Qwen3.5-9B"));
        File.WriteAllBytes(ablit, MakeGguf("qwen35", "Qwen3.5-9B-abliterated-vision", withVisionKey: true));
        File.WriteAllBytes(mmproj, MakeGguf("clip", "Qwen3.5-9B"));

        // 1. Move qwen while ablit still shares mmproj -> mmproj is COPIED so ablit keeps vision
        LocalAiMovePlan sharedPlan = LocalAiStorageMover.PlanMoveModel(qwen, dst1);
        Assert.True(sharedPlan.Ok);
        Assert.Equal(2, sharedPlan.Items.Count);
        Assert.Contains(sharedPlan.Items, i => i.Source == mmproj && i.CopyOnly);
        await LocalAiStorageMover.ExecuteAsync(sharedPlan, null, CancellationToken.None);

        Assert.True(File.Exists(Path.Combine(dst1, "Qwen3.5-9B-UD-Q4_K_XL.gguf")));
        Assert.True(File.Exists(Path.Combine(dst1, "mmproj-Qwen3.5-9B-F16.gguf")));
        Assert.True(File.Exists(mmproj)); // kept in src for ablit

        // 2. Now move ablit (last user of mmproj in src) -> mmproj is MOVED
        LocalAiMovePlan unsharedPlan = LocalAiStorageMover.PlanMoveModel(ablit, dst2);
        Assert.True(unsharedPlan.Ok);
        Assert.Contains(unsharedPlan.Items, i => i.Source == mmproj && !i.CopyOnly);
        await LocalAiStorageMover.ExecuteAsync(unsharedPlan, null, CancellationToken.None);

        Assert.True(File.Exists(Path.Combine(dst2, "Qwen3.5-9B-abliterated-vision-Q4_K_M.gguf")));
        Assert.True(File.Exists(Path.Combine(dst2, "mmproj-Qwen3.5-9B-F16.gguf")));
        Assert.False(File.Exists(mmproj));

        // Single-model rewrite appends destination folder to LocalAiModelFolders when outside LlamaCppModelsInForce
        var settings = new HexSettings(null) { LlamaCppModels = src, LlamaCppModel = qwen, LocalAiChatModel = LocalModelLibrary.FileId(qwen) };
        string movedQwen = Path.Combine(dst1, "Qwen3.5-9B-UD-Q4_K_XL.gguf");
        LocalAiStorageMover.RewriteSingleModelSettings(settings, qwen, movedQwen);
        Assert.Equal(movedQwen, settings.LlamaCppModel);
        Assert.Equal(LocalModelLibrary.FileId(movedQwen), settings.LocalAiChatModel);
        Assert.Contains(LocalAiStorageMover.NormalizeFolder(dst1), settings.LocalAiModelFolders);
    }

    // ---- 5. Vision screenshot tools, MCP image results & abliterated-vision auto-healing ----

    [Fact]
    public void LocalAgentTools_exposes_screenshot_tools_only_for_vision_models_as_read_only()
    {
        ToolSpec[] all =
        [
            new("hex_read", "Read", "{}"),
            new("hex_edit", "Edit", "{}"),
            new("hex_screenshot", "Screenshot", "{}"),
            new("hex_game_screenshot", "Game screenshot", "{}"),
            new("hex_debug_screenshot", "Debug screenshot", "{}"),
        ];

        IReadOnlyList<ToolSpec> textOnly = LocalAgentTools.Choose(all, vision: false);
        Assert.DoesNotContain(textOnly, t => t.Name is "hex_screenshot" or "hex_game_screenshot" or "hex_debug_screenshot");

        IReadOnlyList<ToolSpec> vision = LocalAgentTools.Choose(all, vision: true);
        Assert.Contains(vision, t => t.Name == "hex_screenshot");
        Assert.Contains(vision, t => t.Name == "hex_game_screenshot");
        Assert.Contains(vision, t => t.Name == "hex_debug_screenshot");
        Assert.True(LocalAgentTools.ReadsOnly("hex_screenshot"));
        Assert.True(LocalAgentTools.ReadsOnly("hex_game_screenshot"));
        Assert.True(LocalAgentTools.ReadsOnly("hex_debug_screenshot"));

        // Ask (read-only) profile still keeps screenshot tools for vision models
        IReadOnlyList<ToolSpec> askTools = LocalAgentTools.ForProfile(vision, LocalAgentOptions.READ_ONLY);
        Assert.Contains(askTools, t => t.Name == "hex_screenshot");
        Assert.DoesNotContain(askTools, t => t.Name == "hex_edit");

        string promptWithShots = LocalAgentLoop.SystemPrompt("C:/repo", vision, true, LocalAgentOptions.WRITE);
        string promptWithoutShots = LocalAgentLoop.SystemPrompt("C:/repo", textOnly, true, LocalAgentOptions.WRITE);
        Assert.Contains("hex_screenshot", promptWithShots);
        Assert.DoesNotContain("hex_screenshot", promptWithoutShots);
    }

    [Fact]
    public async Task McpClient_extracts_image_content_blocks_from_tool_results()
    {
        string pngB64 = Convert.ToBase64String([0x89, 0x50, 0x4E, 0x47]);
        string responseJson = new JsonObject
        {
            ["jsonrpc"] = "2.0",
            ["id"] = 1,
            ["result"] = new JsonObject
            {
                ["isError"] = false,
                ["content"] = new JsonArray
                {
                    new JsonObject { ["type"] = "text", ["text"] = "Hex's window is 1280x720." },
                    new JsonObject { ["type"] = "image", ["data"] = pngB64, ["mimeType"] = "image/png" },
                },
            },
        }.ToJsonString() + "\n";

        using var fromServer = new MemoryStream(Encoding.UTF8.GetBytes(responseJson));
        using var toServer = new MemoryStream();
        await using var client = new McpClient(fromServer, toServer);

        AgentToolResult result = await client.CallAsync("hex_screenshot", "{}", CancellationToken.None);
        Assert.False(result.IsError);
        Assert.Equal("Hex's window is 1280x720.", result.Text);
        AgentImage img = Assert.Single(result.Images!);
        Assert.Equal("image/png", img.MediaType);
        Assert.Equal(pngB64, img.Data);
    }

    private sealed class ScreenshotFakeChat : IAgentChat
    {
        public List<List<AgentMessage>> Seen { get; } = [];

        public async IAsyncEnumerable<AgentDelta> Chat(IReadOnlyList<AgentMessage> messages, IReadOnlyList<ToolSpec> tools,
            [System.Runtime.CompilerServices.EnumeratorCancellation] CancellationToken cancel)
        {
            Seen.Add([.. messages]);
            await Task.Yield();
            if (Seen.Count == 1)
            {
                yield return new AgentDelta.Call(new ToolCall("c1", "hex_screenshot", "{}"));
                yield return new AgentDelta.Call(new ToolCall("c2", "hex_read", "{\"path\":\"a.cs\"}"));
                yield return new AgentDelta.Done("tool_calls");
            }
            else
            {
                yield return new AgentDelta.Text("I see the Hex editor window.");
                yield return new AgentDelta.Done("stop");
            }
        }
    }

    private sealed class ScreenshotFakeHost(string pngB64) : IToolHost
    {
        public IReadOnlyList<ToolSpec> Tools => [new("hex_screenshot", "Screenshot", "{}"), new("hex_read", "Read", "{}")];

        public Task<AgentToolResult> CallAsync(string name, string argumentsJson, CancellationToken cancel) =>
            Task.FromResult(name == "hex_screenshot"
                ? new AgentToolResult("", false, [new AgentImage("image/png", pngB64)])
                : new AgentToolResult("file contents", false));
    }

    [Fact]
    public async Task LocalAgentLoop_forwards_tool_screenshot_images_after_contiguous_tool_messages()
    {
        string pngB64 = Convert.ToBase64String([0x89, 0x50, 0x4E, 0x47]);
        var chat = new ScreenshotFakeChat();
        var host = new ScreenshotFakeHost(pngB64);
        var options = new LocalAgentOptions(PredictionProviders.LLAMACPP, "http://127.0.0.1:8080/v1", "qwen3.5-9b", null,
            PredictionTuning.Usual, 32768, 4096, LocalAgentOptions.EDITS, _dir, 1, null);
        var lines = new List<string>();
        var loop = new LocalAgentLoop(chat, host, options, lines.Add, (_, _, _, _) => Task.FromResult(false));

        await loop.RunTurnAsync("Take a screenshot and check a.cs", CancellationToken.None);

        Assert.Equal(2, chat.Seen.Count);
        List<AgentMessage> secondCall = chat.Seen[1];
        // Order MUST be: system, user, assistant(calls), tool(c1), tool(c2), user(screenshot image)
        Assert.Equal(["system", "user", "assistant", "tool", "tool", "user"], secondCall.Select(m => m.Role).ToArray());
        Assert.Equal("Captured image.", secondCall[3].Content);
        Assert.Equal("c1", secondCall[3].CallId);
        Assert.Equal("c2", secondCall[4].CallId);
        Assert.Contains("hex_screenshot", secondCall[5].Content);
        AgentImage forwarded = Assert.Single(secondCall[5].Images!);
        Assert.Equal(pngB64, forwarded.Data);
    }

    [Fact]
    public async Task BuildLlamaCppConfig_and_PickModel_auto_heal_incompatible_abliterated_vision_gguf()
    {
        byte[] MakeRopeGguf(int sections)
        {
            using var kv = new MemoryStream();
            using var w = new BinaryWriter(kv, Encoding.UTF8, true);
            void Str(string s) { byte[] b = Encoding.UTF8.GetBytes(s); w.Write((ulong)b.Length); w.Write(b); }
            Str("general.architecture"); w.Write(8u); Str("qwen35");
            Str("qwen35.rope.dimension_sections"); w.Write(9u); w.Write(4u); w.Write((ulong)sections);
            for (int i = 0; i < sections; i++) w.Write((uint)(i + 1));
            using var ms = new MemoryStream();
            using var o = new BinaryWriter(ms);
            o.Write(Encoding.ASCII.GetBytes("GGUF"));
            o.Write(3u); o.Write(0UL); o.Write(2UL);
            w.Flush(); o.Write(kv.ToArray()); o.Flush();
            return ms.ToArray();
        }

        string modelsDir = Path.Combine(_dir, "heal-models");
        Directory.CreateDirectory(modelsDir);
        string server = Path.Combine(_dir, "llama-server.exe");
        string bad = Path.Combine(modelsDir, "Qwen3.5-9B-abliterated-vision-Q4_K_M.gguf");
        string good = Path.Combine(modelsDir, "Qwen3.5-9B-abliterated-Q4_K_M.gguf");
        string mmproj = Path.Combine(modelsDir, "mmproj-Qwen3.5-9B-F16.gguf");
        File.WriteAllText(server, "stub");
        File.WriteAllBytes(bad, MakeRopeGguf(3));
        File.WriteAllBytes(good, MakeRopeGguf(4));
        File.WriteAllBytes(mmproj, MakeGguf("clip", "Qwen3.5-9B"));

        var settings = new HexSettings(null)
        {
            EditPredictionsProvider = HexSettings.LLAMACPP,
            LlamaCppServer = server,
            LlamaCppModels = modelsDir,
            LlamaCppModel = bad,
            LlamaCppAlias = "qwen3.5-9b-abliterated-vision",
            AiEditModel = "qwen3.5-9b-abliterated-vision",
        };

        LlamaCppServerConfig? config = settings.LlamaCppConfig;
        Assert.NotNull(config);
        Assert.Equal(good, config!.Model);
        Assert.Equal("qwen3.5-9b-abliterated", config.Alias);
        Assert.Equal(Path.GetFullPath(mmproj), config.MmprojOf("qwen3.5-9b-abliterated"));

        // Saved chat requesting the old "qwen3.5-9b-abliterated-vision" alias remaps cleanly
        AiEditModel? picked = LocalAgentProgram.PickModel(settings, "qwen3.5-9b-abliterated-vision", out string? instead);
        Assert.NotNull(picked);
        Assert.Equal("qwen3.5-9b-abliterated", picked!.Model);
        Assert.NotNull(instead);
        Assert.Contains("mmproj", instead!, StringComparison.OrdinalIgnoreCase);

        // Vision detection reports true when mmproj is wired and false when removed
        Assert.True(await LocalAgentProgram.ModelSupportsVisionAsync(settings, picked, CancellationToken.None));
        File.Delete(mmproj);
        Assert.False(await LocalAgentProgram.ModelSupportsVisionAsync(settings, picked, CancellationToken.None));

        // Legacy gguf-cache.json entries written before llama_incompatible existed are re-read so bad GGUFs aren't cached as compatible
        string cacheFile = Path.Combine(_dir, "legacy-gguf-cache.json");
        var fi = new FileInfo(bad);
        File.WriteAllText(cacheFile, new JsonObject
        {
            [bad] = new JsonObject
            {
                ["size"] = fi.Length,
                ["mtime"] = fi.LastWriteTimeUtc.Ticks,
                ["bytes"] = fi.Length,
                ["arch"] = "qwen35",
                ["name"] = "Qwen3.5-9B-abliterated-vision",
            }
        }.ToJsonString());
        var lib = new LocalModelLibrary(() => [modelsDir], cacheFile, null, () => 12 * GIB, () => null) { OllamaEnabled = false };
        lib.RefreshNow();
        LocalModel badModel = Assert.Single(lib.Models, m => m.Path == bad);
        Assert.True(badModel.Gguf?.LlamaCppIncompatible);
    }
}
