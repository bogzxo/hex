// The engine's debugger (Horizon.Engine.Debugging) is only in a Debug build of it, and so is every test here that stands on it
#if DEBUG
using System.Numerics;
using System.Text.Json.Nodes;

using Hex.Core;
using Hex.Core.Modules;
using Hex.Core.Projects;
using Hex.Dawn;
using Hex.Module.Agentic;

using Horizon.Core;
using Horizon.Engine.Bridge;
using Horizon.Engine.Debugging;
using Horizon.Graphics;
using Horizon.Platform;
using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Drawing;
using Horizon.UI.Skinning;

namespace Hex.Tests;

[Collection("HexModules")]
public sealed class HorizonPhase6Tests : IDisposable
{
    public HorizonPhase6Tests() => HexModules.ResetForTests();

    public void Dispose() => HexModules.ResetForTests();

    [Fact]
    public async Task Vulkan_shared_handshake_negotiation_and_external_handle_delivery()
    {
        // 1. Auto/vulkan_shared + local supportsExternalMemoryImport=true + preferHdr=true -> vulkan_shared + hdr
        using var server = new HorizonBridgeServer(
            initialWidth: 1280,
            initialHeight: 720,
            initialScale: 1.0f,
            transportPreference: "auto",
            supportsExternalMemoryImport: true,
            preferHdr: true);

        var externalFrameTcs = new TaskCompletionSource<HorizonExternalFrameReadyData>(TaskCreationOptions.RunContinuationsAsynchronously);
        server.ExternalFrameReady += frame => externalFrameTcs.TrySetResult(frame);
        server.Start();

        var winCfg = WindowManagerConfiguration.Default1600x900 with { WindowSize = new Vector2(1280, 720) };
        using var previewHost = new HexPreviewHost(new PlatformHostRequest(winCfg, WindowManager.BehaviourOf(winCfg), ReadsGamepads: false));
        var target = new Phase6FakeTarget();
        using var agent = new HorizonBridgeAgent(target, previewHost, server.Endpoint);

        // Simulate agent reporting Win32 NT handle + HDR in hello via raw SendMessage or agent start
        // Notice HorizonBridgeAgent negotiates based on GPU caps; override test via direct CreateHello if needed,
        // or verify full server negotiation when both peer & server advertise externalMemoryKind:
        agent.Start();
        await server.ConnectedTask.WaitAsync(TimeSpan.FromSeconds(5));
        await server.HelloTask.WaitAsync(TimeSpan.FromSeconds(5));
        await agent.HandshakeTask.WaitAsync(TimeSpan.FromSeconds(5));

        // Send a vulkan_shared frame_ready directly from PreviewSurface.OnExternalFrameCompleted
        ((IPlatformOffscreenSurface)previewHost.Surface).OnExternalFrameCompleted(
            1280,
            720,
            generation: 7,
            transportKind: (int)ExternalMemoryTransportKind.Win32NtHandle,
            nativeHandle: (nint)0x12345678,
            sourceProcessId: Environment.ProcessId,
            allocationSize: 1280UL * 720UL * 8UL,
            pixelFormat: (int)PixelFormat.Rgba16F);

        HorizonExternalFrameReadyData ext = await externalFrameTcs.Task.WaitAsync(TimeSpan.FromSeconds(5));
        Assert.Equal(ExternalMemoryTransportKind.Win32NtHandle, ext.Handle.Kind);
        Assert.Equal((nint)0x12345678, ext.Handle.Handle);
        Assert.Equal(7L, ext.Handle.Generation);
        Assert.Equal(1280u, ext.Handle.Width);
        Assert.Equal(720u, ext.Handle.Height);
        Assert.Equal(PixelFormat.Rgba16F, ext.Handle.Format);
        Assert.Equal("vulkan_shared", server.ActiveTransport);
        Assert.True(server.ActiveHdr);

        // 2. shared_memory preference always negotiates shared_memory even if import is supported
        using var shmServer = new HorizonBridgeServer(
            initialWidth: 640,
            initialHeight: 360,
            transportPreference: "shared_memory",
            supportsExternalMemoryImport: true,
            preferHdr: true);
        shmServer.Start();

        using var shmHost = new HexPreviewHost(new PlatformHostRequest(winCfg, WindowManager.BehaviourOf(winCfg), ReadsGamepads: false));
        using var shmAgent = new HorizonBridgeAgent(new Phase6FakeTarget(), shmHost, shmServer.Endpoint);
        shmAgent.Start();

        HorizonBridgeHelloInfo shmHello = await shmServer.HelloTask.WaitAsync(TimeSpan.FromSeconds(5));
        await shmAgent.HandshakeTask.WaitAsync(TimeSpan.FromSeconds(5));
        Assert.Equal("shared_memory", shmHello.NegotiatedTransport);
        Assert.Equal("shared_memory", shmServer.ActiveTransport);
        Assert.False(shmServer.ActiveHdr);
    }

    [Fact]
    public async Task Correlated_phase6_pick_gizmo_and_save_scene_round_trips()
    {
        using var server = new HorizonBridgeServer(initialWidth: 800, initialHeight: 600);
        server.Start();

        var winCfg = WindowManagerConfiguration.Default1600x900 with { WindowSize = new Vector2(800, 600) };
        using var previewHost = new HexPreviewHost(new PlatformHostRequest(winCfg, WindowManager.BehaviourOf(winCfg), ReadsGamepads: false));
        var target = new Phase6FakeTarget();
        using var agent = new HorizonBridgeAgent(target, previewHost, server.Endpoint);
        agent.Start();

        await server.HelloTask.WaitAsync(TimeSpan.FromSeconds(5));
        await agent.HandshakeTask.WaitAsync(TimeSpan.FromSeconds(5));

        HorizonPickEntityResult picked = await server.PickEntityAsync(400.0, 300.0, 800.0, 600.0);
        Assert.True(picked.Found);
        Assert.Equal(42L, picked.Id);
        Assert.Equal("HeroShip", picked.Name);
        Assert.Equal("SpriteEntity", picked.EntityType);

        HorizonGizmoStateResult gizmo = await server.GetGizmoStateAsync(42L, 800.0, 600.0);
        Assert.True(gizmo.Found);
        Assert.Equal(42L, gizmo.Id);
        Assert.Equal(400.0, gizmo.ScreenX, 1);
        Assert.Equal(300.0, gizmo.ScreenY, 1);
        Assert.Equal(10.0, gizmo.WorldX, 1);

        HorizonGizmoAppliedResult applied = await server.ApplyGizmoTransformAsync(
            42L,
            worldX: 55.0f,
            worldY: 72.5f,
            rotation: 45.0f,
            scaleX: 2.0f,
            scaleY: 1.5f);
        Assert.True(applied.Ok);
        Assert.Equal(55.0, target.WorldX, 1);
        Assert.Equal(72.5, target.WorldY, 1);
        Assert.Equal(45.0, target.Rotation, 1);
        Assert.Equal(2.0, target.ScaleX, 1);

        string targetPath = Path.Combine(Path.GetTempPath(), "LevelTest.scene.hor");
        HorizonSceneSavedResult saved = await server.SaveSceneHorAsync(targetPath);
        Assert.True(saved.Ok);
        Assert.Equal(targetPath, saved.Path);
        Assert.Equal(7, saved.EntityCount);
    }

    [Fact]
    public void Viewport_gizmo_hit_test_and_drag_transform_math()
    {
        var drawRect = new UIRect(new Vector2(0.0f, 0.0f), new Vector2(800.0f, 600.0f));
        Vector2 uiCenter = HorizonViewportView.GameScreenToUiPoint(400.0, 300.0, drawRect, 800, 600);
        Assert.Equal(400.0f, uiCenter.X, 2);
        Assert.Equal(300.0f, uiCenter.Y, 2);

        // Move handles
        Assert.Equal(HorizonGizmoHandle.None, HorizonViewportView.HitTestGizmoHandle(uiCenter, uiCenter, HorizonGizmoMode.Off));
        Assert.Equal(HorizonGizmoHandle.Center, HorizonViewportView.HitTestGizmoHandle(uiCenter, uiCenter, HorizonGizmoMode.Move));
        Assert.Equal(HorizonGizmoHandle.AxisX, HorizonViewportView.HitTestGizmoHandle(uiCenter + new Vector2(40.0f, 0.0f), uiCenter, HorizonGizmoMode.Move));
        Assert.Equal(HorizonGizmoHandle.AxisY, HorizonViewportView.HitTestGizmoHandle(uiCenter + new Vector2(0.0f, 40.0f), uiCenter, HorizonGizmoMode.Move));

        // Rotate handle ring (radius 44)
        Assert.Equal(HorizonGizmoHandle.RotateRing, HorizonViewportView.HitTestGizmoHandle(uiCenter + new Vector2(44.0f, 0.0f), uiCenter, HorizonGizmoMode.Rotate));
        Assert.Equal(HorizonGizmoHandle.None, HorizonViewportView.HitTestGizmoHandle(uiCenter, uiCenter, HorizonGizmoMode.Rotate));

        // Scale handles
        Assert.Equal(HorizonGizmoHandle.ScaleX, HorizonViewportView.HitTestGizmoHandle(uiCenter + new Vector2(45.0f, 0.0f), uiCenter, HorizonGizmoMode.Scale));
        Assert.Equal(HorizonGizmoHandle.ScaleY, HorizonViewportView.HitTestGizmoHandle(uiCenter + new Vector2(0.0f, 45.0f), uiCenter, HorizonGizmoMode.Scale));

        var startState = new HorizonGizmoStateResult(true, 42, false, 400, 300, 10.0, 20.0, 0.0, 15.0, 1.0, 1.0, 1.0);
        var moveX = HorizonViewportView.ComputeGizmoDragTransform(
            HorizonGizmoHandle.AxisX,
            startState,
            uiCenter + new Vector2(30.0f, 0.0f),
            uiCenter + new Vector2(80.0f, 0.0f),
            uiCenter,
            drawRect,
            800,
            600);
        Assert.Equal(60.0f, moveX.WorldX!.Value, 1);
        Assert.Null(moveX.WorldY);

        var rot = HorizonViewportView.ComputeGizmoDragTransform(
            HorizonGizmoHandle.RotateRing,
            startState,
            uiCenter + new Vector2(44.0f, 0.0f),
            uiCenter + new Vector2(0.0f, 44.0f),
            uiCenter,
            drawRect,
            800,
            600);
        Assert.Equal(105.0f, rot.Rotation!.Value, 1); // +90 deg from 15 deg

        var scaleX = HorizonViewportView.ComputeGizmoDragTransform(
            HorizonGizmoHandle.ScaleX,
            startState,
            uiCenter + new Vector2(40.0f, 0.0f),
            uiCenter + new Vector2(90.0f, 0.0f),
            uiCenter,
            drawRect,
            800,
            600);
        Assert.Equal(1.5f, scaleX.ScaleX!.Value, 2);
    }

    [Fact]
    public void ComputeGizmoDragTransform_scales_by_UnitsPerPixel_and_parses_unitsPerPixel_json()
    {
        double upp = 5.36 / 919.0;
        var json = new JsonObject
        {
            ["found"] = true,
            ["id"] = 77L,
            ["is3D"] = false,
            ["screenX"] = 640.0,
            ["screenY"] = 460.0,
            ["worldX"] = 1.0,
            ["worldY"] = 2.0,
            ["worldZ"] = 0.0,
            ["rotation"] = 0.0,
            ["scaleX"] = 1.0,
            ["scaleY"] = 1.0,
            ["scaleZ"] = 1.0,
            ["unitsPerPixelX"] = upp,
            ["unitsPerPixelY"] = upp
        };
        HorizonGizmoStateResult parsed = HorizonBridgeJsonParsers.ParseGizmoStateResult(json);
        Assert.Equal(upp, parsed.UnitsPerPixelX, 6);
        Assert.Equal(upp, parsed.UnitsPerPixelY, 6);

        var drawRect = new UIRect(new Vector2(0.0f, 0.0f), new Vector2(1280.0f, 919.0f));
        var centerUi = new Vector2(640.0f, 459.5f);
        var moveCenter = HorizonViewportView.ComputeGizmoDragTransform(
            HorizonGizmoHandle.Center,
            parsed,
            centerUi,
            centerUi + new Vector2(30.0f, 30.0f),
            centerUi,
            drawRect,
            1280,
            919);
        Assert.Equal(1.0f + 30.0f * (float)upp, moveCenter.WorldX!.Value, 3);
        Assert.Equal(2.0f + 30.0f * (float)upp, moveCenter.WorldY!.Value, 3);
    }

    [Fact]
    public void TryCopyCachedFramePixels_returns_false_in_vulkan_shared_external_mode()
    {
        var project = new HorizonGameProject(
            Path.Combine(Path.GetTempPath(), "FakeGame.csproj"),
            "FakeGame",
            Path.GetTempPath(),
            "net11.0");

        using var server = new HorizonBridgeServer(
            initialWidth: 64,
            initialHeight: 64,
            transportPreference: "vulkan_shared",
            supportsExternalMemoryImport: true,
            preferHdr: true);
        server.Start();

        using var host = new HorizonSessionHost();
        using var viewport = new HorizonViewportView(
            host,
            key => key,
            () => { },
            () => { },
            () => { },
            () => { },
            () => { },
            () => { },
            () => { },
            (_, _) => { });

        // Even if host is idle before startup, once ActiveTransport is vulkan_shared (simulated via server negotiation),
        // TryCopyCachedFramePixels must return false so vulkan_shared screenshots always capture the rendered surface.
        host.Start(project, initialWidth: 64, initialHeight: 64, transportPreference: "vulkan_shared", supportsExternalMemoryImport: true, preferHdr: true);
        try
        {
            var mi = typeof(HorizonSessionHost).GetMethod("OnExternalFrameReady", System.Reflection.BindingFlags.Instance | System.Reflection.BindingFlags.NonPublic);
            Assert.NotNull(mi);
            var extFrame = new HorizonExternalFrameReadyData(
                new ExternalTextureHandle(
                    Kind: ExternalMemoryTransportKind.Win32NtHandle,
                    Handle: (nint)0x1234,
                    SourceProcessId: Environment.ProcessId,
                    AllocationSize: 64UL * 64UL * 8UL,
                    Width: 64,
                    Height: 64,
                    Format: PixelFormat.Rgba16F,
                    Generation: 1),
                8.3,
                120.0,
                1L);
            mi!.Invoke(host, [extFrame]);

            viewport.Visible = true;
            viewport.UpdateViewport(0.016f);

            Assert.Equal("vulkan_shared", host.ActiveTransport);
            Assert.False(viewport.TryCopyCachedFramePixels(out _, out _, out _));
        }
        finally
        {
            host.Stop();
            Assert.Equal(0.0, host.Fps);
            Assert.Equal(0.0, host.FrameTimeMs);
            Assert.Equal(string.Empty, host.SceneName);
            Assert.Equal(0, host.GameProcessId);
        }
    }

    [Fact]
    public void Scale_gizmo_is_proportional_to_current_scale()
    {
        var drawRect = new UIRect(Vector2.Zero, new Vector2(800.0f, 600.0f));
        var centerUi = new Vector2(400.0f, 300.0f);
        var startState = new HorizonGizmoStateResult(true, 99, false, 400, 300, 0.0, 0.0, 0.0, 0.0, 0.08, 0.08, 1.0);

        var growX = HorizonViewportView.ComputeGizmoDragTransform(
            HorizonGizmoHandle.ScaleX,
            startState,
            centerUi + new Vector2(40.0f, 0.0f),
            centerUi + new Vector2(90.0f, 0.0f),
            centerUi,
            drawRect,
            800,
            600);
        Assert.Equal(0.12f, growX.ScaleX!.Value, 3);

        var growY = HorizonViewportView.ComputeGizmoDragTransform(
            HorizonGizmoHandle.ScaleY,
            startState,
            centerUi + new Vector2(0.0f, 40.0f),
            centerUi + new Vector2(0.0f, 90.0f),
            centerUi,
            drawRect,
            800,
            600);
        Assert.Equal(0.12f, growY.ScaleY!.Value, 3);

        // Inward negative drags (-25 px and -40 px) shrink proportionally, and extreme drags stay above 0.005f.
        var unitState = new HorizonGizmoStateResult(true, 99, false, 400, 300, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0);
        var shrinkX = HorizonViewportView.ComputeGizmoDragTransform(
            HorizonGizmoHandle.ScaleX,
            unitState,
            centerUi + new Vector2(56.0f, 0.0f),
            centerUi + new Vector2(31.0f, 0.0f),
            centerUi,
            drawRect,
            800,
            600);
        Assert.Equal(0.75f, shrinkX.ScaleX!.Value, 3);

        var shrinkY = HorizonViewportView.ComputeGizmoDragTransform(
            HorizonGizmoHandle.ScaleY,
            unitState,
            centerUi + new Vector2(0.0f, 56.0f),
            centerUi + new Vector2(0.0f, 16.0f),
            centerUi,
            drawRect,
            800,
            600);
        Assert.Equal(0.60f, shrinkY.ScaleY!.Value, 3);

        var clamped = HorizonViewportView.ComputeGizmoDragTransform(
            HorizonGizmoHandle.ScaleX,
            startState,
            centerUi + new Vector2(56.0f, 0.0f),
            centerUi + new Vector2(-150.0f, 0.0f),
            centerUi,
            drawRect,
            800,
            600);
        Assert.True(clamped.ScaleX!.Value >= 0.004f);
        Assert.True(clamped.ScaleX!.Value < 0.01f);
    }

    [Fact]
    public void SessionHost_prefers_exception_headline_over_trailing_stack_frames()
    {
        string? cur = null;
        cur = HorizonSessionHost.PreferCrashHeadline(cur, "Unhandled exception. System.InvalidOperationException: Boom in update");
        cur = HorizonSessionHost.PreferCrashHeadline(cur, "at Fighter2D.Game.MainMenuScene.Update(Single dt)");
        cur = HorizonSessionHost.PreferCrashHeadline(cur, "at System.Threading.Thread.StartCallback()");
        Assert.Equal("Unhandled exception. System.InvalidOperationException: Boom in update", cur);
    }

    [Fact]
    public void NumberBox_preserves_float_decimals_on_blur()
    {
        var num = new Horizon.UI.Components.NumberBox(1.0f) { AllowDecimals = true };
        num.Text = "2.5";
        num.OnFocusLost();
        Assert.Equal(2.5f, num.Value, 4);
        Assert.Equal("2.5", num.Text);

        num.Text = "2,5";
        num.OnFocusLost();
        Assert.Equal(2.5f, num.Value, 4);
        Assert.True(num.TryParseValue("2.5", out float parsed));
        Assert.Equal(2.5f, parsed, 4);
    }

    [Fact]
    public void DotnetHotReload_discovers_user_sibling_projects_excludes_horizon_and_snapshots_baseline()
    {
        string root = Path.Combine(Path.GetTempPath(), $"hex-hr-multi-{Guid.NewGuid():N}");
        try
        {
            string entryDir = Path.Combine(root, "Fighter2D");
            string gameDir = Path.Combine(root, "Fighter2D.Game", "Menus");
            string engineDir = Path.Combine(root, "Horizon");
            Directory.CreateDirectory(entryDir);
            Directory.CreateDirectory(gameDir);
            Directory.CreateDirectory(engineDir);

            string engineProj = Path.Combine(engineDir, "Horizon.csproj");
            string gameProj = Path.Combine(root, "Fighter2D.Game", "Fighter2D.Game.csproj");
            string entryProj = Path.Combine(entryDir, "Fighter2D.csproj");
            string menuCs = Path.Combine(gameDir, "MainMenuScene.cs");

            File.WriteAllText(engineProj, "<Project Sdk=\"Microsoft.NET.Sdk\" />");
            File.WriteAllText(gameProj, "<Project Sdk=\"Microsoft.NET.Sdk\"><ItemGroup><ProjectReference Include=\"..\\Horizon\\Horizon.csproj\" /></ItemGroup></Project>");
            File.WriteAllText(entryProj, "<Project Sdk=\"Microsoft.NET.Sdk\"><ItemGroup><ProjectReference Include=\"..\\Fighter2D.Game\\Fighter2D.Game.csproj\" /><ProjectReference Include=\"..\\Horizon\\Horizon.csproj\" /></ItemGroup></Project>");
            File.WriteAllText(menuCs, "namespace Fighter2D.Game.Menus { class MainMenuScene { int x = 1; } }");

            IReadOnlyList<string> discovered = DotnetHotReloadSession.DiscoverUserProjectPaths(entryProj);
            Assert.Equal(2, discovered.Count);
            Assert.Equal(Path.GetFullPath(entryProj), discovered[0]);
            Assert.Equal(Path.GetFullPath(gameProj), discovered[1]);
            Assert.DoesNotContain(discovered, p => p.EndsWith("Horizon.csproj", StringComparison.OrdinalIgnoreCase));

            using var session = new DotnetHotReloadSession("dummy-hook.dll", "dummy-reloader.dll");
            session.PrepareBaselineFromCsproj(entryProj);
            Assert.True(session.OwnsSourceFile(menuCs));
            Assert.False(session.OwnsSourceFile(Path.Combine(engineDir, "Engine.cs")));
            Assert.True(session.BaselineSources.TryGetValue(Path.GetFullPath(menuCs), out string? baselineText));
            Assert.Contains("int x = 1;", baselineText);
        }
        finally
        {
            try { if (Directory.Exists(root)) Directory.Delete(root, recursive: true); } catch { }
        }
    }

    [Fact]
    public void SessionHost_normalizes_and_deduplicates_stdout_and_bridge_logs_and_breakpoint_status_zeroes_fps()
    {
        var (lvl, msg) = HorizonSessionHost.NormalizeLogLine("info", "[Info] [ShaderManager] Compiled 3 shaders");
        Assert.Equal("info", lvl);
        Assert.Equal("[ShaderManager] Compiled 3 shaders", msg);

        var (wlvl, wmsg) = HorizonSessionHost.NormalizeLogLine("info", "[Warning] Low VRAM");
        Assert.Equal("warn", wlvl);
        Assert.Equal("Low VRAM", wmsg);

        using var host = new HorizonSessionHost();
        host.Activate();
        var enq = typeof(HorizonSessionHost).GetMethod("EnqueueLogInternal", System.Reflection.BindingFlags.Instance | System.Reflection.BindingFlags.NonPublic);
        Assert.NotNull(enq);

        var received = new List<HorizonLogEntry>();
        host.LogAdded += received.Add;
        enq!.Invoke(host, ["info", "[Info] [ShaderManager] Loaded", false, false]);
        enq!.Invoke(host, ["info", "[ShaderManager] Loaded", true, false]);
        // Repeated same-source log must NOT be suppressed.
        enq!.Invoke(host, ["info", "TICK", false, false]);
        enq!.Invoke(host, ["info", "TICK", false, false]);
        host.Tick(0.016f);

        Assert.Equal(3, received.Count);
        Assert.Equal("[ShaderManager] Loaded", received[0].Message);
        Assert.Equal("TICK", received[1].Message);
        Assert.Equal("TICK", received[2].Message);

        // Verify SerializeGameStatus reports fps=0 / frameTimeMs=0 / paused=true at breakpoint & propagates detachedByHotReload.
        var setState = typeof(HorizonSessionHost).GetMethod("SetState", System.Reflection.BindingFlags.Instance | System.Reflection.BindingFlags.NonPublic);
        Assert.NotNull(setState);
        setState!.Invoke(host, [HorizonSessionState.Running]);
        host.SetDetachedByHotReload(true);
        JsonObject bpStatus = HorizonMcpTools.SerializeGameStatus(host, pausedAtBreakpoint: true);
        Assert.True(HorizonBridgeProtocol.TryGetBool(bpStatus, "paused", false));
        Assert.True(HorizonBridgeProtocol.TryGetBool(bpStatus, "pausedAtBreakpoint", false));
        Assert.True(HorizonBridgeProtocol.TryGetBool(bpStatus, "detachedByHotReload", false));
        Assert.Equal(0.0, HorizonBridgeProtocol.TryGetDouble(bpStatus, "fps") ?? -1.0);
        Assert.Equal(0.0, HorizonBridgeProtocol.TryGetDouble(bpStatus, "frameTimeMs") ?? -1.0);
    }

    [Fact]
    public void Mcp_game_tools_status_and_schema_smoke_check()
    {
        using var host = new HorizonSessionHost();
        JsonObject status = HorizonMcpTools.SerializeGameStatus(host);
        Assert.Equal("Stopped", HorizonBridgeProtocol.TryGetString(status, "state"));
        Assert.Equal("shared_memory", HorizonBridgeProtocol.TryGetString(status, "transport"));
        Assert.False(HorizonBridgeProtocol.TryGetBool(status, "hdr", true));
        Assert.False(HorizonBridgeProtocol.TryGetBool(status, "paused", true));
        Assert.Equal(1.0f, HorizonBridgeProtocol.TryGetSingle(status, "timeScale") ?? 0.0f, 2);

        // Verify DawnScene declares all five hex_game_* MCP tools when HorizonModule is enabled.
        string[] expectedNames = ["hex_game_play", "hex_game_scene_tree", "hex_game_inspect", "hex_game_set", "hex_game_screenshot"];
        string mcpSource = File.ReadAllText(Path.Combine(HexRootFromTestFile(), "Hex.Dawn", "Mcp", "DawnScene.McpHorizon.cs"));
        foreach (string toolName in expectedNames)
            Assert.Contains($"\"{toolName}\"", mcpSource, StringComparison.Ordinal);
        Assert.Contains("\"overlay\"", mcpSource, StringComparison.Ordinal);
    }

    [Fact]
    public async Task Skyline_bridge_end_to_end_propagates_debugger_hello_overlays_and_selection()
    {
        using var server = new HorizonBridgeServer(initialWidth: 960, initialHeight: 540);
        var selectionTcs = new TaskCompletionSource<HorizonSelectionChangedEvent>(TaskCreationOptions.RunContinuationsAsynchronously);
        var debugStateTcs = new TaskCompletionSource<HorizonDebugState>(TaskCreationOptions.RunContinuationsAsynchronously);
        server.SelectionChanged += ev => selectionTcs.TrySetResult(ev);
        server.DebugStateChanged += st => debugStateTcs.TrySetResult(st);
        server.Start();

        var winCfg = WindowManagerConfiguration.Default1600x900 with { WindowSize = new Vector2(960, 540) };
        using var previewHost = new HexPreviewHost(new PlatformHostRequest(winCfg, WindowManager.BehaviourOf(winCfg), ReadsGamepads: false));
        var root = new TestEntity("RootWorld");
        var hero = new TestEntity("HeroShip");
        root.AddEntity(hero);

        var target = new SkylinePhase8Target(root);
        long heroId = target.Service.GetOrAssignId(hero);
        using var agent = new HorizonBridgeAgent(target, previewHost, server.Endpoint);
        agent.Start();

        HorizonBridgeHelloInfo hello = await server.HelloTask.WaitAsync(TimeSpan.FromSeconds(5));
        await agent.HandshakeTask.WaitAsync(TimeSpan.FromSeconds(5));
        Assert.Equal("skyline", hello.Debugger);

        HorizonDebugState initialDebugState = await debugStateTcs.Task.WaitAsync(TimeSpan.FromSeconds(5));
        Assert.False(initialDebugState.LayoutOutlines);
        Assert.False(initialDebugState.PhysicsOutlines);
        Assert.Equal(0, initialDebugState.PerformanceOverlayDetail);

        var latestDebugState = new TaskCompletionSource<HorizonDebugState>(TaskCreationOptions.RunContinuationsAsynchronously);
        server.DebugStateChanged += st =>
        {
            if (st.LayoutOutlines && st.PhysicsOutlines && st.PerformanceOverlayDetail == 2)
                latestDebugState.TrySetResult(st);
        };

        HorizonDebugOverlayResult layoutRes = await server.SetDebugOverlayAsync("layout_outlines", enabled: true);
        Assert.True(layoutRes.Ok);
        Assert.True(layoutRes.LayoutOutlines);

        HorizonDebugOverlayResult physicsRes = await server.SetDebugOverlayAsync("physics_outlines", enabled: true);
        Assert.True(physicsRes.Ok);
        Assert.True(physicsRes.PhysicsOutlines);

        HorizonDebugOverlayResult perfRes = await server.SetDebugOverlayAsync("performance_overlay", detail: 2);
        Assert.True(perfRes.Ok);
        Assert.Equal(2, perfRes.PerformanceOverlayDetail);

        HorizonDebugState updatedState = await latestDebugState.Task.WaitAsync(TimeSpan.FromSeconds(5));
        Assert.True(updatedState.LayoutOutlines);
        Assert.True(updatedState.PhysicsOutlines);
        Assert.Equal(2, updatedState.PerformanceOverlayDetail);

        JsonObject selectReply = await server.SelectObjectAsync(heroId);
        Assert.True(HorizonBridgeProtocol.TryGetBool(selectReply, "ok", false));

        HorizonSelectionChangedEvent selEv = await selectionTcs.Task.WaitAsync(TimeSpan.FromSeconds(5));
        Assert.Equal(heroId, selEv.Id);
        Assert.Equal("HeroShip", selEv.Name);
        Assert.Equal("entity", selEv.Kind);
    }

    [Fact]
    public void Viewport_and_all_horizon_panels_arrange_to_non_zero_bounds()
    {
        var font = new UIFont(Path.Combine(AppContext.BaseDirectory, "Assets", "fonts", "cascadia_mono"), "cascadia_mono.ttf");
        var skin = new UISkin(font);

        using var host = new HorizonSessionHost();
        using var viewport = new HorizonViewportView(
            host,
            key => key,
            () => { },
            () => { },
            () => { },
            () => { },
            () => { },
            () => { },
            () => { },
            (_, _) => { },
            showGizmosDefault: true);

        viewport.Visible = true;
        viewport.ToggleHierarchy();
        viewport.ToggleInspector();
        viewport.ToggleTools();

        var fullBounds = new UIRect(Vector2.Zero, new Vector2(1200.0f, 700.0f));
        viewport.MeasureTree(skin);
        viewport.ArrangeTree(fullBounds);

        Assert.True(viewport.Surface.Bounds.Width > 500.0f, $"Surface width was {viewport.Surface.Bounds.Width}");
        Assert.True(viewport.Surface.Bounds.Height > 400.0f, $"Surface height was {viewport.Surface.Bounds.Height}");
        Assert.True(viewport.HierarchyPanel.Bounds.Width >= 170.0f, $"Hierarchy width was {viewport.HierarchyPanel.Bounds.Width}");
        Assert.True(viewport.HierarchyPanel.Bounds.Height > 400.0f, $"Hierarchy height was {viewport.HierarchyPanel.Bounds.Height}");
        Assert.True(viewport.InspectorPanel.Bounds.Width >= 190.0f, $"Inspector width was {viewport.InspectorPanel.Bounds.Width}");
        Assert.True(viewport.InspectorPanel.Bounds.Height > 400.0f, $"Inspector height was {viewport.InspectorPanel.Bounds.Height}");
        Assert.True(viewport.ToolsPanel.Bounds.Height >= 110.0f, $"Tools height was {viewport.ToolsPanel.Bounds.Height}");

        int treeViews = 0;
        int scrollPanels = 0;
        CollectDescendants<TreeView>(viewport.HierarchyPanel, tv =>
        {
            treeViews++;
            Assert.True(tv.Bounds.Width > 100.0f, $"TreeView width was {tv.Bounds.Width}");
            Assert.True(tv.Bounds.Height > 100.0f, $"TreeView height was {tv.Bounds.Height}");
        });
        foreach (UIComponent openPane in new UIComponent[] { viewport.HierarchyPanel, viewport.InspectorPanel, viewport.ToolsPanel })
        {
            CollectDescendants<ScrollPanel>(openPane, sp =>
            {
                scrollPanels++;
                Assert.True(sp.Bounds.Width > 100.0f, $"ScrollPanel width was {sp.Bounds.Width}");
                Assert.True(sp.Bounds.Height > 100.0f, $"ScrollPanel height was {sp.Bounds.Height}");
            });
        }
        Assert.True(treeViews >= 1);
        Assert.True(scrollPanels >= 4);

        // Verify the 4th dockable Assets panel and its scroll view also arrange cleanly when toggled on.
        viewport.ToggleAssets();
        viewport.MeasureTree(skin);
        viewport.ArrangeTree(fullBounds);
        Assert.True(viewport.AssetsPanel.Bounds.Width > 100.0f, $"Assets width was {viewport.AssetsPanel.Bounds.Width}");
        Assert.True(viewport.AssetsPanel.Bounds.Height >= 110.0f, $"Assets height was {viewport.AssetsPanel.Bounds.Height}");
        int assetScrolls = 0;
        CollectDescendants<ScrollPanel>(viewport.AssetsPanel, sp =>
        {
            assetScrolls++;
            Assert.True(sp.Bounds.Width > 100.0f, $"Assets ScrollPanel width was {sp.Bounds.Width}");
            Assert.True(sp.Bounds.Height > 40.0f, $"Assets ScrollPanel height was {sp.Bounds.Height}");
        });
        Assert.True(assetScrolls >= 1);
        viewport.ToggleAssets();
        viewport.MeasureTree(skin);
        viewport.ArrangeTree(fullBounds);

        UIComponent toolbar = viewport.Children[0];
        var toolbarLabels = new List<Label>();
        CollectDescendants<Label>(toolbar, toolbarLabels.Add);
        Assert.Contains(toolbarLabels, l => l.Visible);
        foreach (Label label in toolbarLabels)
        {
            if (label.Visible)
                Assert.True(label.Bounds.Width > 50.0f && label.Bounds.Height >= 18.0f, $"Toolbar label bounds: {label.Bounds}");
        }

        // Toggle all side/bottom drawers OFF and re-arrange -> surface reclaims full workspace area.
        viewport.ToggleHierarchy();
        viewport.ToggleInspector();
        viewport.ToggleTools();

        viewport.MeasureTree(skin);
        viewport.ArrangeTree(fullBounds);

        Assert.Equal(1200.0f, viewport.Surface.Bounds.Width, 1);
        Assert.True(viewport.Surface.Bounds.Height > 650.0f, $"Unclamped surface height was {viewport.Surface.Bounds.Height}");
    }

    [Fact]
    public void Viewport_toolbar_applies_semantic_tones_and_tinted_pills()
    {
        var font = new UIFont(Path.Combine(AppContext.BaseDirectory, "Assets", "fonts", "cascadia_mono"), "cascadia_mono.ttf");
        var skin = new UISkin(font);

        using var host = new HorizonSessionHost();
        using var viewport = new HorizonViewportView(
            host,
            key => key,
            () => { },
            () => { },
            () => { },
            () => { },
            () => { },
            () => { },
            () => { },
            (_, _) => { });

        viewport.Visible = true;
        viewport.MeasureTree(skin);
        viewport.ArrangeTree(new UIRect(Vector2.Zero, new Vector2(1400.0f, 700.0f)));

        var buttons = new List<Button>();
        CollectDescendants<Button>(viewport.Children[0], buttons.Add);

        Button playStop = Assert.Single(buttons, b => b.Label == "Play");
        Assert.Equal("play", playStop.Icon);
        Assert.Equal(UITone.Success, playStop.Tone);
        Assert.True(playStop.Tinted);
        Assert.True(playStop.Bounds.Width >= 68.0f);

        Button hotReload = Assert.Single(buttons, b => b.Label == "Reload");
        Assert.Equal("flame", hotReload.Icon);
        Assert.Equal(UITone.Warning, hotReload.Tone);
        Assert.True(hotReload.Tinted);
        Assert.True(hotReload.Bounds.Width >= 76.0f);

        Button popOut = Assert.Single(buttons, b => b.Icon == "link-external");
        Button reloadAssets = Assert.Single(buttons, b => b.Icon == "refresh");
        Button attachDebugger = Assert.Single(buttons, b => b.Icon == "plug");
        Button saveScene = Assert.Single(buttons, b => b.Icon == "save");
        Button layoutBtn = Assert.Single(buttons, b => b.Icon == "layout");
        Button layersBtn = Assert.Single(buttons, b => b.Icon == "layers");
        Button perfBtn = Assert.Single(buttons, b => b.Icon == "dashboard");

        Assert.False(popOut.Enabled);
        Assert.Equal(UITone.Neutral, popOut.Tone);
        Assert.Equal(UITone.Neutral, reloadAssets.Tone);
        Assert.Equal(UITone.Neutral, attachDebugger.Tone);
        Assert.Equal(UITone.Neutral, saveScene.Tone);
        Assert.Contains(buttons, b => b.Icon == "settings" && b.Tone == UITone.Accent);
        Assert.Contains(buttons, b => b.Icon == "debug-console" && b.Tone == UITone.Accent);

        // Unified Skyline Overlays: neutral flat when off.
        Assert.Equal(UITone.Neutral, layoutBtn.Tone);
        Assert.False(layoutBtn.Tinted);
        Assert.Equal(UITone.Neutral, layersBtn.Tone);
        Assert.False(layersBtn.Tinted);
        Assert.Equal(UITone.Neutral, perfBtn.Tone);
        Assert.False(perfBtn.Tinted);

        var setState = typeof(HorizonSessionHost).GetMethod("SetState", System.Reflection.BindingFlags.Instance | System.Reflection.BindingFlags.NonPublic);
        var applyDebugState = typeof(HorizonSessionHost).GetMethod("OnBridgeDebugStateChanged", System.Reflection.BindingFlags.Instance | System.Reflection.BindingFlags.NonPublic);
        Assert.NotNull(setState);
        Assert.NotNull(applyDebugState);

        setState!.Invoke(host, [HorizonSessionState.Running]);
        applyDebugState!.Invoke(host, [new HorizonDebugState(true, true, 1)]);
        host.SetDetachedByHotReload(true);
        viewport.RefreshChrome();

        Assert.True(popOut.Enabled);
        Assert.Equal(UITone.Info, layoutBtn.Tone);
        Assert.True(layoutBtn.Tinted);
        Assert.Equal(UITone.Info, layersBtn.Tone);
        Assert.True(layersBtn.Tinted);
        Assert.Equal(UITone.Info, perfBtn.Tone);
        Assert.True(perfBtn.Tinted);
        Assert.Equal(UITone.Warning, attachDebugger.Tone);
        Assert.True(attachDebugger.Tinted);

        setState.Invoke(host, [HorizonSessionState.Paused]);
        viewport.RefreshChrome();

        Assert.Equal("Stop", playStop.Label);
        Assert.Equal("debug-stop", playStop.Icon);
        Assert.Equal(UITone.Danger, playStop.Tone);
        Assert.True(playStop.Tinted);

        Button pauseResume = Assert.Single(buttons, b => b.Icon == "debug-continue");
        Assert.Equal(UITone.Success, pauseResume.Tone);
        Assert.True(pauseResume.Tinted);
    }

    [Fact]
    public void Toolbar_status_collapses_gracefully_and_narrow_viewport_preserves_center()
    {
        var font = new UIFont(Path.Combine(AppContext.BaseDirectory, "Assets", "fonts", "cascadia_mono"), "cascadia_mono.ttf");
        var skin = new UISkin(font);
        Func<string, float> measure = text => font.MeasureLine(text, 0.125f, UITextStyle.None, default);

        string full = HorizonViewportView.SelectStatusText("Running", "MainScene", 60, 16.6, "GPU HDR", true, false, 600.0f, measure);
        Assert.Contains("MainScene", full);
        Assert.Contains("60 FPS", full);
        Assert.Contains("GPU HDR", full);

        string medium = HorizonViewportView.SelectStatusText("Running", "MainScene", 60, 16.6, "GPU HDR", true, false, 220.0f, measure);
        Assert.DoesNotContain("GPU HDR", medium);
        Assert.Contains("60 FPS", medium);
        Assert.True(measure(medium) <= 220.0f);

        string compact = HorizonViewportView.SelectStatusText("Running", "MainScene", 60, 16.6, "GPU HDR", true, false, 115.0f, measure);
        Assert.Contains("FPS", compact);
        Assert.True(measure(compact) <= 115.0f);

        string hidden = HorizonViewportView.SelectStatusText("Running", "MainScene", 60, 16.6, "GPU HDR", true, false, 40.0f, measure);
        Assert.Equal(string.Empty, hidden);

        using var host = new HorizonSessionHost();
        using var viewport = new HorizonViewportView(
            host,
            key => key,
            () => { },
            () => { },
            () => { },
            () => { },
            () => { },
            () => { },
            () => { },
            (_, _) => { });

        viewport.Visible = true;
        viewport.ToggleHierarchy();
        viewport.ToggleInspector();
        viewport.ToggleTools();

        // At 1000 px width, no visible toolbar controls overlap statusLabel or one another.
        viewport.MeasureTree(skin);
        viewport.ArrangeTree(new UIRect(Vector2.Zero, new Vector2(1000.0f, 700.0f)));

        UIComponent toolbar = viewport.Children[0];
        Label statusLabel = Assert.Single(toolbar.Children.OfType<Label>());
        var visibleItems = new List<UIComponent>();
        foreach (UIComponent child in toolbar.Children)
        {
            if (child.Visible && child != statusLabel && child is not Divider)
                visibleItems.Add(child);
        }

        if (statusLabel.Visible && !string.IsNullOrEmpty(statusLabel.Text))
        {
            foreach (UIComponent item in visibleItems)
            {
                bool overlaps = item.Bounds.Min.X < statusLabel.Bounds.Max.X
                    && statusLabel.Bounds.Min.X < item.Bounds.Max.X
                    && item.Bounds.Min.Y < statusLabel.Bounds.Max.Y
                    && statusLabel.Bounds.Min.Y < item.Bounds.Max.Y;
                Assert.False(overlaps, $"Toolbar item overlapped statusLabel: {item.GetType().Name} {item.Bounds} vs {statusLabel.Bounds}");
            }
        }

        for (int i = 0; i < visibleItems.Count - 1; i++)
            Assert.True(visibleItems[i].Bounds.Max.X <= visibleItems[i + 1].Bounds.Min.X + 0.5f);

        // At 720 px width, secondary toolbar dropdowns collapse cleanly and center viewport keeps >= 280 px at 820 px.
        viewport.MeasureTree(skin);
        viewport.ArrangeTree(new UIRect(Vector2.Zero, new Vector2(720.0f, 700.0f)));
        var dropdowns = new List<Dropdown>();
        CollectDescendants<Dropdown>(toolbar, dropdowns.Add);
        Assert.Contains(dropdowns, d => !d.Visible);

        viewport.MeasureTree(skin);
        viewport.ArrangeTree(new UIRect(Vector2.Zero, new Vector2(820.0f, 700.0f)));
        Assert.True(viewport.Surface.Bounds.Width >= 280.0f, $"Narrow surface width was {viewport.Surface.Bounds.Width}");
    }

    [Fact]
    public void Crash_card_and_console_and_agent_contrast_respect_themes()
    {
        var font = new UIFont(Path.Combine(AppContext.BaseDirectory, "Assets", "fonts", "cascadia_mono"), "cascadia_mono.ttf");
        var darkSkin = new UISkin(font);
        darkSkin.Palette.Text = new Vector4(0.92f, 0.94f, 0.97f, 1.0f);
        darkSkin.Palette.Panel = new Vector4(0.10f, 0.12f, 0.17f, 1.0f);
        darkSkin.Palette.Error = new Vector4(1.0f, 0.48f, 0.50f, 1.0f);

        var lightSkin = new UISkin(font);
        lightSkin.Palette.Text = new Vector4(0.08f, 0.09f, 0.13f, 1.0f);
        lightSkin.Palette.Panel = new Vector4(0.95f, 0.96f, 0.98f, 1.0f);
        lightSkin.Palette.Error = new Vector4(0.70f, 0.14f, 0.21f, 1.0f);

        var (darkFill, darkBorder) = HorizonViewportView.CrashCardColors(darkSkin);
        var (lightFill, lightBorder) = HorizonViewportView.CrashCardColors(lightSkin);
        Assert.True(darkFill.X < 0.30f);
        Assert.True(lightFill.X > 0.80f);
        Assert.Equal(darkSkin.ErrorColor, darkBorder);
        Assert.Equal(lightSkin.ErrorColor, lightBorder);

        Assert.Equal("Input captured · Shift+Esc", HorizonViewportView.ViewportInputHintText(focused: true));
        Assert.Equal("Click viewport for input · Shift+Esc", HorizonViewportView.ViewportInputHintText(focused: false));
        Assert.Equal("Input captured · Shift+Esc", HorizonViewportView.ViewportInputHintText(focused: true, HorizonGizmoMode.Off));
        Assert.Contains("Gizmo: Move", HorizonViewportView.ViewportInputHintText(focused: false, HorizonGizmoMode.Move));
        Assert.Contains("press Q for game input", HorizonViewportView.ViewportInputHintText(focused: false, HorizonGizmoMode.Rotate));

        using var host = new HorizonSessionHost();
        using var viewport = new HorizonViewportView(
            host,
            key => key,
            () => { },
            () => { },
            () => { },
            () => { },
            () => { },
            () => { },
            () => { },
            (_, _) => { });

        viewport.InspectorPanel.SelectRoot(42, "Player");
        Assert.True(viewport.InspectorPanel.HasTarget);
        viewport.InspectorPanel.ClearSessionState(crashed: true);
        Assert.False(viewport.InspectorPanel.HasTarget);

        var toolButtons = new List<Button>();
        CollectDescendants<Button>(viewport.ToolsPanel, toolButtons.Add);
        Assert.Contains(toolButtons, b => b.Label == "Warn+");
        Assert.Contains(toolButtons, b => b.Icon == "trash");

        // Dark agent badge tint (#1E2028) is lifted to readable luminance on dark backgrounds.
        Vector4 darkCodex = new(30.0f / 255.0f, 32.0f / 255.0f, 40.0f / 255.0f, 1.0f);
        Vector4 lifted = AgenticController.EnsureAgentBadgeContrast(darkCodex, lightSurface: false);
        float liftedLum = 0.2126f * lifted.X + 0.7152f * lifted.Y + 0.0722f * lifted.Z;
        Assert.True(liftedLum >= 0.34f, $"Lifted luminance was {liftedLum}");
    }

    [Fact]
    public void HexRunTarget_horizon_preview_round_trips_and_run_choices_include_game_preview()
    {
        string tempDir = Path.Combine(Path.GetTempPath(), $"hex-run-preview-{Guid.NewGuid():N}");
        Directory.CreateDirectory(tempDir);
        try
        {
            string gameDir = Path.Combine(tempDir, "Fighter2D");
            string cliDir = Path.Combine(tempDir, "HelperTool");
            Directory.CreateDirectory(gameDir);
            Directory.CreateDirectory(cliDir);

            string gameCsproj = Path.Combine(gameDir, "Fighter2D.csproj");
            string cliCsproj = Path.Combine(cliDir, "HelperTool.csproj");
            File.WriteAllText(gameCsproj, """
                <Project Sdk="Microsoft.NET.Sdk">
                  <PropertyGroup>
                    <OutputType>Exe</OutputType>
                    <TargetFramework>net11.0</TargetFramework>
                  </PropertyGroup>
                  <ItemGroup>
                    <ProjectReference Include="..\..\horizon\Horizon\Horizon.csproj" />
                  </ItemGroup>
                </Project>
                """);
            File.WriteAllText(cliCsproj, """
                <Project Sdk="Microsoft.NET.Sdk">
                  <PropertyGroup>
                    <OutputType>Exe</OutputType>
                    <TargetFramework>net11.0</TargetFramework>
                  </PropertyGroup>
                </Project>
                """);

            string wsFile = Path.Combine(tempDir, "game.hex-workspace");
            var target = new HexRunTarget(HexRunTarget.HORIZON_PREVIEW, gameCsproj, "Fighter2D (Game Preview)");
            var ws = new HexWorkspace { RunTarget = target };
            ws.Add(tempDir);
            ws.Save(wsFile);

            HexWorkspace reloaded = HexWorkspace.Load(wsFile);
            Assert.NotNull(reloaded.RunTarget);
            Assert.Equal(HexRunTarget.HORIZON_PREVIEW, reloaded.RunTarget!.Kind);
            Assert.True(target.Same(reloaded.RunTarget));

            var choices = new List<HexRunChoice> { new(null, "Current File", "Run the active document") };
            HexTasks.AppendHorizonPreviewChoices(
                choices,
                [gameCsproj, cliCsproj],
                HorizonProjectDetector.IsHorizonGameProject,
                p => Path.GetRelativePath(tempDir, p));

            Assert.Equal(2, choices.Count);
            Assert.Equal("Current File", choices[0].Label);
            Assert.Equal("Fighter2D (Game Preview)", choices[1].Label);
            Assert.Equal(HexRunTarget.HORIZON_PREVIEW, choices[1].Target?.Kind);
            Assert.Equal(gameCsproj, choices[1].Project);
            Assert.Contains("Horizon Game Preview", choices[1].Detail);
        }
        finally
        {
            if (Directory.Exists(tempDir))
                Directory.Delete(tempDir, recursive: true);
        }
    }

    [Fact]
    public void Persistent_game_preview_tab_stays_open_across_view_switches_until_closed()
    {
        var state = new HorizonPreviewTabState();
        Assert.False(state.IsTabOpen);
        Assert.False(state.IsPreviewShown);

        // Opening the tab makes it open & active
        var opened = state.Open(activate: true);
        Assert.True(opened.TabChanged);
        Assert.True(opened.PreviewChanged);
        Assert.True(state.IsTabOpen);
        Assert.True(state.IsPreviewShown);

        // Switching to a C# file hides viewport without closing the tab
        var switchedAway = state.SetPreviewShown(false);
        Assert.False(switchedAway.TabChanged);
        Assert.True(switchedAway.PreviewChanged);
        Assert.True(state.IsTabOpen);
        Assert.False(state.IsPreviewShown);

        // Reactivating the tab restores the viewport
        var switchedBack = state.Open(activate: true);
        Assert.False(switchedBack.TabChanged);
        Assert.True(switchedBack.PreviewChanged);
        Assert.True(state.IsTabOpen);
        Assert.True(state.IsPreviewShown);

        // Explicit close clears both IsTabOpen and IsPreviewShown
        var closed = state.Close();
        Assert.True(closed.TabChanged);
        Assert.True(closed.PreviewChanged);
        Assert.False(state.IsTabOpen);
        Assert.False(state.IsPreviewShown);
    }

    private static void CollectDescendants<T>(UIComponent root, Action<T> visit) where T : UIComponent
    {
        foreach (UIComponent child in root.Children)
        {
            if (child is T match)
                visit(match);
            CollectDescendants(child, visit);
        }
    }

    private static string HexRootFromTestFile([System.Runtime.CompilerServices.CallerFilePath] string at = "") =>
        Path.GetFullPath(Path.Combine(Path.GetDirectoryName(at)!, ".."));

    private sealed class DummyRoot : Entity { }

    private sealed class TestEntity : Entity
    {
        public TestEntity(string name) => Name = name;
    }

    private sealed class SkylinePhase8Target : IBridgeTarget
    {
        public SkylineBridgeService Service { get; }
        private readonly OverlayBridgeDebugger debugger;

        public SkylinePhase8Target(Entity root)
        {
            Service = new SkylineBridgeService(root);
            debugger = new OverlayBridgeDebugger(this, Service);
        }

        public string ProcessName => "SkylinePhase8Game";
        public string SceneName => "SkylineTestScene";
        public bool Paused { get; set; }
        public float TimeScale { get; set; } = 1.0f;
        public bool Muted { get; set; }
        public double LastFrameMs => 4.2;
        public IBridgeDebugger? Debugger => debugger;
        public void Step() { }
        public void RequestStop() { }

        private sealed class OverlayBridgeDebugger(SkylinePhase8Target owner, SkylineBridgeService inner) : IBridgeDebugger
        {
            private IBridgeDebugSink? sink;
            private bool layout;
            private bool physics;
            private int perfDetail;

            public bool Paused { get => owner.Paused; set => owner.Paused = value; }
            public float TimeScale { get => owner.TimeScale; set => owner.TimeScale = value; }
            public void Step() => owner.Step();

            public void AttachBridge(IBridgeDebugSink? bridgeSink)
            {
                sink = bridgeSink;
                inner.AttachBridge(bridgeSink);
            }

            public JsonObject GetDebugState() => HorizonBridgeProtocol.CreateDebugState(layout, physics, perfDetail);
            public int DrainPendingMutations() => inner.DrainPendingMutations();
            public void EnqueueMutation(Action mutation) => inner.EnqueueMutation(mutation);
            public void ClearCache() => inner.ClearCache();
            public JsonObject BuildSceneTree() => inner.BuildSceneTree();
            public JsonObject InspectObject(long id, string[]? path = null) => inner.InspectObject(id, path);
            public JsonObject ApplySetMember(long id, string[]? path, string memberName, JsonNode? value) => inner.ApplySetMember(id, path, memberName, value);
            public JsonObject SetEntityEnabled(long id, bool enabled) => inner.SetEntityEnabled(id, enabled);
            public JsonObject CreateEntity(long? parentId, string? name) => inner.CreateEntity(parentId, name);
            public JsonObject DestroyEntity(long id) => inner.DestroyEntity(id);
            public JsonObject SelectObject(long id) => inner.SelectObject(id);
            public JsonObject BuildMetrics() => inner.BuildMetrics();
            public JsonObject BuildContent() => inner.BuildContent();
            public JsonObject PickEntity(double x, double y, double viewportWidth, double viewportHeight, long? requestId) => inner.PickEntity(x, y, viewportWidth, viewportHeight, requestId);
            public JsonObject GetGizmoState(long id, double viewportWidth, double viewportHeight, long? requestId) => inner.GetGizmoState(id, viewportWidth, viewportHeight, requestId);
            public JsonObject ApplyGizmoTransform(long id, double? worldX, double? worldY, double? worldZ, double? rotation, double? scaleX, double? scaleY, double? scaleZ, long? requestId) =>
                inner.ApplyGizmoTransform(id, worldX, worldY, worldZ, rotation, scaleX, scaleY, scaleZ, requestId);
            public JsonObject CaptureStateSnapshot() => inner.CaptureStateSnapshot();
            public int RestoreStateSnapshot(JsonObject snapshot) => inner.RestoreStateSnapshot(snapshot);
            public JsonObject SaveSceneHor(string path, long? requestId) => inner.SaveSceneHor(path, requestId);

            public JsonObject SetDebugOverlay(string overlay, bool? enabled, int? detail = null, long? requestId = null)
            {
                switch (overlay)
                {
                    case "layout_outlines":
                        layout = enabled ?? !layout;
                        break;
                    case "physics_outlines":
                        physics = enabled ?? !physics;
                        break;
                    case "performance_overlay":
                        perfDetail = detail ?? (enabled.HasValue ? (enabled.Value ? 1 : 0) : ((perfDetail + 1) % 3));
                        break;
                    default:
                        return HorizonBridgeProtocol.CreateDebugOverlayResult(false, layout, physics, perfDetail, error: $"Unknown overlay '{overlay}'", requestId: requestId);
                }

                sink?.SendDebugState(GetDebugState());
                return HorizonBridgeProtocol.CreateDebugOverlayResult(true, layout, physics, perfDetail, requestId: requestId);
            }
        }
    }

    private sealed class Phase6FakeTarget : IBridgeTarget
    {
        private readonly Phase6Debugger debugger;

        public Phase6FakeTarget() => debugger = new Phase6Debugger(this);

        public string ProcessName => "Phase6Game";
        public string SceneName => "SpaceLevel";
        public bool Paused { get; set; }
        public float TimeScale { get; set; } = 1.0f;
        public bool Muted { get; set; }
        public double LastFrameMs => 4.2;
        public IBridgeDebugger? Debugger => debugger;

        public double WorldX { get; private set; } = 10.0;
        public double WorldY { get; private set; } = 20.0;
        public double WorldZ { get; private set; }
        public double Rotation { get; private set; }
        public double ScaleX { get; private set; } = 1.0;
        public double ScaleY { get; private set; } = 1.0;
        public double ScaleZ { get; private set; } = 1.0;

        public void Step() { }
        public void RequestStop() { }

        public JsonObject SaveSceneHor(string path, long? requestId) =>
            HorizonBridgeProtocol.CreateSceneSavedResult(true, path, entityCount: 7, requestId: requestId);

        private sealed class Phase6Debugger(Phase6FakeTarget owner) : IBridgeDebugger
        {
            private readonly SkylineBridgeService inner = new(new DummyRoot());

            public bool Paused { get => owner.Paused; set => owner.Paused = value; }
            public float TimeScale { get => owner.TimeScale; set => owner.TimeScale = value; }
            public void Step() => owner.Step();
            public void AttachBridge(IBridgeDebugSink? sink) => inner.AttachBridge(sink);
            public JsonObject GetDebugState() => inner.GetDebugState();
            public int DrainPendingMutations() => inner.DrainPendingMutations();
            public void EnqueueMutation(Action mutation) => inner.EnqueueMutation(mutation);
            public void ClearCache() => inner.ClearCache();
            public JsonObject BuildSceneTree() => inner.BuildSceneTree();
            public JsonObject InspectObject(long id, string[]? path = null) => inner.InspectObject(id, path);
            public JsonObject ApplySetMember(long id, string[]? path, string memberName, JsonNode? value) => inner.ApplySetMember(id, path, memberName, value);
            public JsonObject SetEntityEnabled(long id, bool enabled) => inner.SetEntityEnabled(id, enabled);
            public JsonObject CreateEntity(long? parentId, string? name) => inner.CreateEntity(parentId, name);
            public JsonObject DestroyEntity(long id) => inner.DestroyEntity(id);
            public JsonObject SelectObject(long id) => inner.SelectObject(id);
            public JsonObject BuildMetrics() => inner.BuildMetrics();
            public JsonObject BuildContent() => inner.BuildContent();
            public JsonObject CaptureStateSnapshot() => inner.CaptureStateSnapshot();
            public int RestoreStateSnapshot(JsonObject snapshot) => inner.RestoreStateSnapshot(snapshot);
            public JsonObject SetDebugOverlay(string overlay, bool? enabled, int? detail = null, long? requestId = null) => inner.SetDebugOverlay(overlay, enabled, detail, requestId);

            public JsonObject PickEntity(double x, double y, double viewportWidth, double viewportHeight, long? requestId) =>
                HorizonBridgeProtocol.CreateEntityPickedResult(true, 42L, "HeroShip", "SpriteEntity", owner.WorldX, owner.WorldY, owner.WorldZ, requestId);

            public JsonObject GetGizmoState(long id, double viewportWidth, double viewportHeight, long? requestId) =>
                HorizonBridgeProtocol.CreateGizmoStateResult(
                    id == 42L,
                    id,
                    is3D: false,
                    screenX: viewportWidth * 0.5,
                    screenY: viewportHeight * 0.5,
                    worldX: owner.WorldX,
                    worldY: owner.WorldY,
                    worldZ: owner.WorldZ,
                    rotation: owner.Rotation,
                    scaleX: owner.ScaleX,
                    scaleY: owner.ScaleY,
                    scaleZ: owner.ScaleZ,
                    requestId: requestId);

            public JsonObject ApplyGizmoTransform(
                long id,
                double? worldX,
                double? worldY,
                double? worldZ,
                double? rotation,
                double? scaleX,
                double? scaleY,
                double? scaleZ,
                long? requestId)
            {
                if (id != 42L)
                    return HorizonBridgeProtocol.CreateGizmoAppliedResult(false, "Entity not found", requestId);
                if (worldX.HasValue) owner.WorldX = worldX.Value;
                if (worldY.HasValue) owner.WorldY = worldY.Value;
                if (worldZ.HasValue) owner.WorldZ = worldZ.Value;
                if (rotation.HasValue) owner.Rotation = rotation.Value;
                if (scaleX.HasValue) owner.ScaleX = scaleX.Value;
                if (scaleY.HasValue) owner.ScaleY = scaleY.Value;
                if (scaleZ.HasValue) owner.ScaleZ = scaleZ.Value;
                return HorizonBridgeProtocol.CreateGizmoAppliedResult(true, requestId: requestId);
            }

            public JsonObject SaveSceneHor(string path, long? requestId) => owner.SaveSceneHor(path, requestId);
        }
    }

    [Fact]
    public void Game_preview_tab_can_be_rearranged_freely_among_unpinned_tabs()
    {
        var docs = new List<(string Name, bool Pinned)>
        {
            ("Pinned.cs", true),
            ("Alpha.cs", false),
            ("Beta.cs", false),
            ("Gamma.cs", false)
        };
        int horizonIndex = int.MaxValue;

        // Default placement: at the end (index 4).
        Assert.Equal(4, DawnScene.ResolveHorizonTabSlot(docs.Count, pinnedCount: 1, hasHorizonTab: true, horizonIndex));

        // Drag Game Preview left between Alpha and Beta (4 -> 2).
        Assert.True(DawnScene.ReorderTabs(docs, static d => d.Pinned, hasHorizonTab: true, ref horizonIndex, from: 4, to: 2, out bool clamped));
        Assert.False(clamped);
        Assert.Equal(2, horizonIndex);
        Assert.Equal(["Pinned.cs", "Alpha.cs", "Beta.cs", "Gamma.cs"], docs.Select(static d => d.Name).ToArray());

        // Tab mapping resolves preview at slot 2 and shifts Beta/Gamma to slots 3 and 4.
        Assert.Equal((false, 0), DawnScene.ResolveTabTarget(0, docs.Count, horizonIndex));
        Assert.Equal((false, 1), DawnScene.ResolveTabTarget(1, docs.Count, horizonIndex));
        Assert.Equal((true, -1), DawnScene.ResolveTabTarget(2, docs.Count, horizonIndex));
        Assert.Equal((false, 2), DawnScene.ResolveTabTarget(3, docs.Count, horizonIndex));
        Assert.Equal((false, 3), DawnScene.ResolveTabTarget(4, docs.Count, horizonIndex));
        Assert.Equal(3, DawnScene.DocumentToTabIndex(2, horizonIndex));

        // Dragging Gamma across Game Preview to the left (4 -> 1) shifts Game Preview right to slot 3.
        Assert.True(DawnScene.ReorderTabs(docs, static d => d.Pinned, hasHorizonTab: true, ref horizonIndex, from: 4, to: 1, out clamped));
        Assert.False(clamped);
        Assert.Equal(3, horizonIndex);
        Assert.Equal(["Pinned.cs", "Gamma.cs", "Alpha.cs", "Beta.cs"], docs.Select(static d => d.Name).ToArray());

        // Trying to drag Game Preview before a pinned tab (3 -> 0) clamps cleanly after pinned tabs (slot 1).
        Assert.True(DawnScene.ReorderTabs(docs, static d => d.Pinned, hasHorizonTab: true, ref horizonIndex, from: 3, to: 0, out clamped));
        Assert.True(clamped);
        Assert.Equal(1, horizonIndex);
    }
}
#endif
