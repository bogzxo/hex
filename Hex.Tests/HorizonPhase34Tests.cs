// The engine's debugger (Horizon.Engine.Debugging) is only in a Debug build of it, and so is every test here that stands on it
#if DEBUG
using System.Diagnostics;
using System.Numerics;
using System.Text.Json.Nodes;

using Hex.Core;
using Hex.Core.Modules;
using Hex.Dawn;

using Horizon.Core;
using Horizon.Core.Components;
using Horizon.Engine.Bridge;
using Horizon.Engine.Debugging;
using Horizon.Platform;

namespace Hex.Tests;

[Collection("HexModules")]
public sealed class HorizonPhase34Tests : IDisposable
{
    public HorizonPhase34Tests() => HexModules.ResetForTests();

    public void Dispose() => HexModules.ResetForTests();

    [Fact]
    public async Task Correlated_phase3_and_4_ipc_round_trips_scene_tree_inspector_mutations_metrics_content_and_reload()
    {
        using var server = new HorizonBridgeServer(initialWidth: 1280, initialHeight: 720, initialScale: 1.0f);
        server.Start();

        var winCfg = WindowManagerConfiguration.Default1600x900 with
        {
            WindowSize = new Vector2(1280, 720)
        };
        using var previewHost = new HexPreviewHost(new PlatformHostRequest(winCfg, WindowManager.BehaviourOf(winCfg), ReadsGamepads: false));

        var rootEntity = new TestEntity("RootScene");
        var playerEntity = new TestEntity("Player");
        var comp = new PlayerTestComponent();
        playerEntity.AddComponent(comp);
        rootEntity.AddEntity(playerEntity);
        rootEntity.Enabled = true;
        playerEntity.Enabled = true;

        var target = new Phase34FakeTarget(rootEntity);
        using var agent = new HorizonBridgeAgent(target, previewHost, server.Endpoint);
        agent.Start();

        await server.HelloTask.WaitAsync(TimeSpan.FromSeconds(5));
        await agent.HandshakeTask.WaitAsync(TimeSpan.FromSeconds(5));

        // 1. get_scene_tree
        HorizonSceneTreeSnapshot tree = await server.RequestSceneTreeAsync();
        Assert.Equal("LevelOne", tree.SceneName);
        Assert.NotNull(tree.Root);
        Assert.Equal("RootScene", tree.Root.Name);
        HorizonSceneNode playerNode = Assert.Single(tree.Root.Children);
        Assert.Equal("Player", playerNode.Name);
        Assert.True(playerNode.Enabled);
        HorizonSceneComponent compNode = Assert.Single(playerNode.Components);
        Assert.Equal("PlayerTestComponent", compNode.Type);

        // 2. inspect_object + set_member across bool, ranged float, string, enum, color, vec3, and nested path
        HorizonInspectedObject inspected = await server.InspectObjectAsync(compNode.Id);
        Assert.True(inspected.Found);
        Assert.Equal(compNode.Id, inspected.Id);

        HorizonInspectedMember healthMember = inspected.Members.Single(m => m.Name == nameof(PlayerTestComponent.Health));
        Assert.Equal("float", healthMember.Kind);
        Assert.True(healthMember.HasRange);
        Assert.Equal(0.0f, healthMember.Min);
        Assert.Equal(100.0f, healthMember.Max);

        HorizonInspectedMember modeMember = inspected.Members.Single(m => m.Name == nameof(PlayerTestComponent.Mode));
        Assert.Equal("enum", modeMember.Kind);
        Assert.Equal(["Idle", "Running", "Jumping"], modeMember.EnumNames);

        HorizonSetMemberResult setHealth = await server.SetMemberAsync(compNode.Id, null, nameof(PlayerTestComponent.Health), JsonValue.Create(42.5f));
        Assert.True(setHealth.Ok);
        Assert.Equal(42.5f, comp.Health, 2);

        HorizonSetMemberResult setMode = await server.SetMemberAsync(compNode.Id, null, nameof(PlayerTestComponent.Mode), JsonValue.Create("Jumping"));
        Assert.True(setMode.Ok);
        Assert.Equal(MovementMode.Jumping, comp.Mode);

        HorizonSetMemberResult setLabel = await server.SetMemberAsync(compNode.Id, null, nameof(PlayerTestComponent.Title), JsonValue.Create("Hero"));
        Assert.True(setLabel.Ok);
        Assert.Equal("Hero", comp.Title);

        HorizonSetMemberResult setVel = await server.SetMemberAsync(compNode.Id, null, nameof(PlayerTestComponent.Velocity), new JsonObject
        {
            ["x"] = 1.5f,
            ["y"] = -2.0f,
            ["z"] = 3.25f
        });
        Assert.True(setVel.Ok);
        Assert.Equal(new Vector3(1.5f, -2.0f, 3.25f), comp.Velocity);

        HorizonSetMemberResult setTint = await server.SetMemberAsync(compNode.Id, null, nameof(PlayerTestComponent.Tint), new JsonObject
        {
            ["x"] = 0.25f,
            ["y"] = 0.5f,
            ["z"] = 0.75f,
            ["w"] = 1.0f
        });
        Assert.True(setTint.Ok);
        Assert.Equal(new Vector4(0.25f, 0.5f, 0.75f, 1.0f), comp.Tint);

        HorizonInspectedObject nested = await server.InspectObjectAsync(compNode.Id, [nameof(PlayerTestComponent.Stats)]);
        Assert.True(nested.Found);
        Assert.Equal(["Stats"], nested.Path);
        HorizonSetMemberResult setNested = await server.SetMemberAsync(compNode.Id, [nameof(PlayerTestComponent.Stats)], nameof(PlayerStats.Stamina), JsonValue.Create(77));
        Assert.True(setNested.Ok);
        Assert.Equal(77, comp.Stats.Stamina);

        // 3. set_entity_enabled / create_entity / destroy_entity
        HorizonEntityMutationResult disableRes = await server.SetEntityEnabledAsync(playerNode.Id, false);
        Assert.True(disableRes.Ok);
        Assert.False(disableRes.Enabled);
        Assert.False(playerEntity.Enabled);

        HorizonEntityMutationResult createRes = await server.CreateEntityAsync(rootEntity.Id > 0 ? rootEntity.Id : tree.Root.Id, "SpawnedCoin");
        Assert.True(createRes.Ok);
        Assert.Equal("SpawnedCoin", createRes.Name);
        Assert.True(createRes.Id > 0);
        Assert.Contains(rootEntity.Children, c => c.Name == "SpawnedCoin");

        HorizonEntityMutationResult destroyRes = await server.DestroyEntityAsync(createRes.Id);
        Assert.True(destroyRes.Ok);

        // 4. get_metrics
        HorizonMetricsSnapshot metrics = await server.RequestMetricsAsync();
        Assert.Equal(120.5, metrics.RenderFps, 1);
        Assert.Equal(60.0, metrics.SimRate, 1);
        Assert.Equal(24, metrics.DrawCalls);
        Assert.Single(metrics.GpuScopes);
        Assert.Equal("ForwardPass", metrics.GpuScopes[0].Name);
        Assert.Equal(1.85, metrics.GpuScopes[0].Ms, 2);

        // 5. get_content
        HorizonContentSnapshot content = await server.RequestContentAsync();
        HorizonContentTexture tex = Assert.Single(content.Textures);
        Assert.Equal("albedo.png", tex.Name);
        Assert.Equal(512, tex.Width);
        HorizonContentRenderTarget rt = Assert.Single(content.RenderTargets);
        Assert.Equal("MainColor", rt.Name);
        HorizonContentShader shd = Assert.Single(content.Shaders);
        Assert.Equal("pbr.slang", shd.Name);
        HorizonContentBuffer buf = Assert.Single(content.Buffers);
        Assert.Equal("CameraUBO", buf.Name);

        // 6. reload_asset with shader diagnostics
        HorizonReloadResult failReload = await server.ReloadAssetAsync("shaders/broken.slang");
        Assert.False(failReload.Ok);
        Assert.Equal("shader", failReload.Kind);
        HorizonShaderDiagnostic diag = Assert.Single(failReload.Diagnostics);
        Assert.Equal(14, diag.Line);
        Assert.Equal(9, diag.Column);
        Assert.Contains("undeclared identifier", diag.Message);

        HorizonReloadResult okReload = await server.ReloadAssetAsync("shaders/fixed.slang");
        Assert.True(okReload.Ok);
        Assert.Equal(1, okReload.ReloadedCount);
        Assert.Empty(okReload.Diagnostics);
    }

    [Fact]
    public void Asset_reloader_classifies_extensions_debounces_and_routes_shader_diagnostics()
    {
        Assert.True(HorizonAssetReloader.IsReloadableAsset("shaders/water.slang"));
        Assert.True(HorizonAssetReloader.IsReloadableAsset("shaders/post.HLSL"));
        Assert.True(HorizonAssetReloader.IsReloadableAsset("textures/hero.png"));
        Assert.True(HorizonAssetReloader.IsReloadableAsset("textures/hero.jpg"));
        Assert.True(HorizonAssetReloader.IsReloadableAsset("textures/hero.webp"));
        Assert.True(HorizonAssetReloader.IsReloadableAsset("ui/hud.hor"));
        Assert.False(HorizonAssetReloader.IsReloadableAsset("Assets/scenes/Main.scene.hor"));
        Assert.True(HorizonAssetReloader.IsReloadableAsset("maps/level.tmx"));
        Assert.True(HorizonAssetReloader.IsReloadableAsset("maps/tiles.tsx"));
        Assert.True(HorizonAssetReloader.IsReloadableAsset("audio/hit.wav"));
        Assert.True(HorizonAssetReloader.IsReloadableAsset("audio/theme.ogg"));
        Assert.False(HorizonAssetReloader.IsReloadableAsset("Scripts/Player.cs"));
        Assert.False(HorizonAssetReloader.IsReloadableAsset("README.md"));
        Assert.False(HorizonAssetReloader.IsReloadableAsset(null));

        Assert.True(HorizonAssetReloader.ShouldAutoReload("on_save"));
        Assert.False(HorizonAssetReloader.ShouldAutoReload("manual"));
        Assert.False(HorizonAssetReloader.ShouldAutoReload("off"));
        Assert.True(HorizonAssetReloader.IsHotReloadEnabled("manual"));
        Assert.False(HorizonAssetReloader.IsHotReloadEnabled("off"));

        using var host = new HorizonSessionHost();
        var reloader = new HorizonAssetReloader(null, host);

        // Apply shader reload failure and verify structured diagnostic is indexed per file
        string shaderPath = Path.GetFullPath(Path.Combine(Path.GetTempPath(), "test_pbr.slang"));
        reloader.ApplyReloadResult(new HorizonReloadResult(
            shaderPath,
            "shader",
            Ok: false,
            ReloadedCount: 0,
            Diagnostics: [new HorizonShaderDiagnostic(shaderPath, Line: 22, Column: 5, Message: "syntax error")],
            Error: null));

        IReadOnlyList<HexProblem> problems = reloader.ProblemsElsewhere([]);
        HexProblem problem = Assert.Single(problems);
        Assert.Equal(shaderPath, problem.Path);
        Assert.Equal(21, problem.Line); // 1-based -> 0-based line
        Assert.Equal(4, problem.Column);
        Assert.Equal("syntax error", problem.Text);

        // Subsequent successful reload clears diagnostics cleanly
        reloader.ApplyReloadResult(new HorizonReloadResult(
            shaderPath,
            "shader",
            Ok: true,
            ReloadedCount: 1,
            Diagnostics: [],
            Error: null));
        Assert.Empty(reloader.ProblemsElsewhere([]));

        // Debounce burst per path (~80ms) merges rapid saves and emits once after window
        long t0 = 10_000_000L;
        long halfWindow = (long)(40.0 * Stopwatch.Frequency / 1000.0);
        long fullWindow = (long)(85.0 * Stopwatch.Frequency / 1000.0);
        Assert.True(reloader.QueueAutoReload(shaderPath, t0, requireConnected: false));
        Assert.False(reloader.QueueAutoReload("Program.cs", t0, requireConnected: false));
        Assert.Empty(reloader.DrainDueForTests(t0 + halfWindow));
        // Second burst resets deadline cleanly
        Assert.True(reloader.QueueAutoReload(shaderPath, t0 + halfWindow, requireConnected: false));
        Assert.Empty(reloader.DrainDueForTests(t0 + fullWindow));
        IReadOnlyList<string> due = reloader.DrainDueForTests(t0 + halfWindow + fullWindow);
        Assert.Equal([shaderPath], due);
    }

    private enum MovementMode { Idle, Running, Jumping }

    private sealed class PlayerStats
    {
        public int Stamina { get; set; } = 50;
    }

    private sealed class PlayerTestComponent : GameComponent
    {
        [Inspect(0.0f, 100.0f)]
        public float Health { get; set; } = 100.0f;

        public string Title { get; set; } = "Default";
        public MovementMode Mode { get; set; } = MovementMode.Idle;
        public Vector3 Velocity { get; set; } = Vector3.Zero;

        [Inspect(Color = true)]
        public Vector4 Tint { get; set; } = Vector4.One;

        public PlayerStats Stats { get; } = new();
    }

    private sealed class TestEntity : Entity
    {
        public new long Id { get; set; }

        public TestEntity(string name)
        {
            Name = name;
        }
    }

    private sealed class Phase34FakeTarget : IBridgeTarget
    {
        private readonly TestEntity root;
        private readonly Phase34Debugger debugger;

        public Phase34FakeTarget(TestEntity root)
        {
            this.root = root;
            var service = new SkylineBridgeService(root);
            root.Id = service.GetOrAssignId(root);
            debugger = new Phase34Debugger(this, service);
        }

        public string ProcessName => "FakePhase34Game";
        public string SceneName => "LevelOne";
        public bool Paused { get; set; }
        public float TimeScale { get; set; } = 1.0f;
        public bool Muted { get; set; }
        public double LastFrameMs => 8.3;
        public IBridgeDebugger? Debugger => debugger;

        public void Step() { }
        public void RequestStop() { }

        private sealed class Phase34Debugger(Phase34FakeTarget owner, SkylineBridgeService inner) : IBridgeDebugger
        {
            public bool Paused { get => owner.Paused; set => owner.Paused = value; }
            public float TimeScale { get => owner.TimeScale; set => owner.TimeScale = value; }
            public void AttachBridge(IBridgeDebugSink? sink) => inner.AttachBridge(sink);
            public JsonObject GetDebugState() => inner.GetDebugState();
            public int DrainPendingMutations() => inner.DrainPendingMutations();
            public void EnqueueMutation(Action mutation) => inner.EnqueueMutation(mutation);
            public void ClearCache() => inner.ClearCache();
            public JsonObject BuildSceneTree() => inner.BuildEntityTree(owner.root, owner.SceneName);
            public JsonObject InspectObject(long id, string[]? path = null) => inner.InspectObject(id, path);
            public JsonObject ApplySetMember(long id, string[]? path, string memberName, JsonNode? value) => inner.ApplySetMember(id, path, memberName, value);
            public JsonObject SetEntityEnabled(long id, bool enabled) => inner.SetEntityEnabled(id, enabled);
            public JsonObject CreateEntity(long? parentId, string? name) => inner.CreateEntity(parentId, name);
            public JsonObject DestroyEntity(long id) => inner.DestroyEntity(id);
            public JsonObject SelectObject(long id) => inner.SelectObject(id);
            public JsonObject PickEntity(double x, double y, double viewportWidth, double viewportHeight, long? requestId) => inner.PickEntity(x, y, viewportWidth, viewportHeight, requestId);
            public JsonObject GetGizmoState(long id, double viewportWidth, double viewportHeight, long? requestId) => inner.GetGizmoState(id, viewportWidth, viewportHeight, requestId);
            public JsonObject ApplyGizmoTransform(long id, double? worldX, double? worldY, double? worldZ, double? rotation, double? scaleX, double? scaleY, double? scaleZ, long? requestId) =>
                inner.ApplyGizmoTransform(id, worldX, worldY, worldZ, rotation, scaleX, scaleY, scaleZ, requestId);
            public JsonObject CaptureStateSnapshot() => inner.CaptureStateSnapshot();
            public int RestoreStateSnapshot(JsonObject snapshot) => inner.RestoreStateSnapshot(snapshot);
            public JsonObject SaveSceneHor(string path, long? requestId) => inner.SaveSceneHor(path, requestId);
            public JsonObject SetDebugOverlay(string overlay, bool? enabled, int? detail = null, long? requestId = null) => inner.SetDebugOverlay(overlay, enabled, detail, requestId);
            public void Step() => owner.Step();

            public JsonObject BuildMetrics() => new()
            {
                ["type"] = "metrics",
                ["renderFps"] = 120.5,
                ["renderCpuMs"] = 2.4,
                ["simRate"] = 60.0,
                ["simTargetRate"] = 60.0,
                ["simCpuMs"] = 1.1,
                ["logicCpuMs"] = 0.6,
                ["physicsCpuMs"] = 0.4,
                ["gpuFrameMs"] = 3.2,
                ["paused"] = owner.Paused,
                ["timeScale"] = owner.TimeScale,
                ["drawCalls"] = 24,
                ["instances"] = 140,
                ["dispatches"] = 2,
                ["memoryInUseBytes"] = 64L * 1024 * 1024,
                ["memoryBlocks"] = 4,
                ["gcHeapBytes"] = 18L * 1024 * 1024,
                ["textures"] = 1,
                ["renderTargets"] = 1,
                ["shaders"] = 1,
                ["buffers"] = 1,
                ["pipelines"] = 5,
                ["gpuScopes"] = new JsonArray
                {
                    (JsonNode)new JsonObject { ["name"] = "ForwardPass", ["ms"] = 1.85, ["depth"] = 0 }
                }
            };

            public JsonObject BuildContent() => new()
            {
                ["type"] = "content",
                ["textures"] = new JsonArray
                {
                    (JsonNode)new JsonObject { ["id"] = 1001L, ["name"] = "albedo.png", ["width"] = 512, ["height"] = 512, ["format"] = "R8G8B8A8Unorm", ["valid"] = true }
                },
                ["renderTargets"] = new JsonArray
                {
                    (JsonNode)new JsonObject { ["id"] = 1002L, ["name"] = "MainColor", ["width"] = 1280, ["height"] = 720, ["format"] = "B8G8R8A8Unorm", ["attachments"] = 1, ["valid"] = true }
                },
                ["shaders"] = new JsonArray
                {
                    (JsonNode)new JsonObject { ["id"] = 1003L, ["name"] = "pbr.slang", ["generation"] = 2L, ["isCompute"] = false, ["valid"] = true, ["dependencies"] = new JsonArray() }
                },
                ["buffers"] = new JsonArray
                {
                    (JsonNode)new JsonObject { ["id"] = 1004L, ["name"] = "CameraUBO", ["sizeBytes"] = 256L, ["capacityBytes"] = 256L, ["usage"] = "Uniform", ["valid"] = true }
                }
            };
        }

        public Task<JsonObject> ReloadAssetAsync(string path, long? requestId, CancellationToken cancellationToken)
        {
            if (path.Contains("broken", StringComparison.OrdinalIgnoreCase))
            {
                var diags = new JsonArray
                {
                    (JsonNode)new JsonObject
                    {
                        ["file"] = path,
                        ["line"] = 14,
                        ["column"] = 9,
                        ["message"] = "undeclared identifier 'foo'"
                    }
                };
                return Task.FromResult(HorizonBridgeProtocol.CreateReloadResult(path, "shader", ok: false, reloadedCount: 0, diags, requestId: requestId));
            }

            return Task.FromResult(HorizonBridgeProtocol.CreateReloadResult(path, "shader", ok: true, reloadedCount: 1, requestId: requestId));
        }
    }
}
#endif
