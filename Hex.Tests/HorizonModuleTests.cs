using System.Numerics;
using System.Text.Json.Nodes;

using Hex.Core;
using Hex.Core.Modules;
using Hex.Dawn;
using Hex.Shell;

using Horizon.Core;
using Horizon.Engine;
using Horizon.Engine.Bridge;
using Horizon.Input;
using Horizon.Platform;
using Horizon.UI;

namespace Hex.Tests;

[Collection("HexModules")]
public sealed class HorizonModuleTests : IDisposable
{
    public HorizonModuleTests() => HexModules.ResetForTests();

    public void Dispose() => HexModules.ResetForTests();

    [Fact]
    public void Catalog_and_runtime_policy_register_horizon_module_with_zero_alloc_gate()
    {
        HexModule descriptor = Assert.IsType<HexModule>(HexModuleCatalog.Find(HexModuleId.Horizon));
        Assert.Equal("horizon", descriptor.Id);
        Assert.Equal("module_horizon", descriptor.SettingKey);
        Assert.True(descriptor.DefaultEnabled);
        Assert.True(descriptor.RestartRequired);

        Assert.Same(HorizonModule.PreviewTransport, descriptor.Settings.Single(s => s.Key == "horizon_preview_transport"));
        Assert.Same(HorizonModule.HotReload, descriptor.Settings.Single(s => s.Key == "horizon_hot_reload"));
        Assert.Same(HorizonModule.AudioInPreview, descriptor.Settings.Single(s => s.Key == "horizon_audio_in_preview"));
        Assert.Same(HorizonModule.ShowGizmos, descriptor.Settings.Single(s => s.Key == "horizon_show_gizmos"));

        Assert.Equal(["auto", "shared_memory", "vulkan_shared"], HorizonModule.PreviewTransport.Choices);
        Assert.Equal(["on_save", "manual", "off"], HorizonModule.HotReload.Choices);
        Assert.True(HorizonModule.AudioInPreview.Default);
        Assert.False(HorizonModule.ShowGizmos.Default);

        var settings = new HexSettings(null);
        Assert.True(settings.ModuleHorizon);
        Assert.Equal("auto", settings.Get(HorizonModule.PreviewTransport));
        Assert.Equal("on_save", settings.Get(HorizonModule.HotReload));
        Assert.True(settings.Get(HorizonModule.AudioInPreview));
        Assert.False(settings.Get(HorizonModule.ShowGizmos));

        Assert.Contains(EditorSettingsCatalog.Settings, row => row.Key == "horizon_preview_transport" && row.Group == EditorSettingsCatalog.HORIZON);

        _ = HexModules.IsEnabled(HexModuleId.Horizon);
        long before = GC.GetAllocatedBytesForCurrentThread();
        for (int i = 0; i < 1000; i++)
            Assert.True(HexModules.IsEnabled(HexModuleId.Horizon));
        long allocated = GC.GetAllocatedBytesForCurrentThread() - before;
        Assert.Equal(0, allocated);
    }

    [Fact]
    public void Project_detector_identifies_horizon_game_executables_only()
    {
        string root = Path.Combine(Path.GetTempPath(), "hex-horizon-detect-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(root);
        try
        {
            string gameADir = Path.Combine(root, "Samples", "Platformer");
            string gameBDir = Path.Combine(root, "Tools", "Viewer");
            string libDir = Path.Combine(root, "GameCore");
            string nonHorizonDir = Path.Combine(root, "ConsoleTool");
            string binDir = Path.Combine(gameADir, "bin", "Debug");
            Directory.CreateDirectory(gameADir);
            Directory.CreateDirectory(gameBDir);
            Directory.CreateDirectory(libDir);
            Directory.CreateDirectory(nonHorizonDir);
            Directory.CreateDirectory(binDir);

            string gameAProj = Path.Combine(gameADir, "Platformer.csproj");
            File.WriteAllText(gameAProj, """
                <Project Sdk="Microsoft.NET.Sdk">
                  <PropertyGroup>
                    <OutputType>WinExe</OutputType>
                    <TargetFramework>net11.0</TargetFramework>
                  </PropertyGroup>
                  <ItemGroup>
                    <ProjectReference Include="..\..\Horizon\Horizon.csproj" />
                  </ItemGroup>
                </Project>
                """);

            string gameBProj = Path.Combine(gameBDir, "SceneViewer.csproj");
            File.WriteAllText(gameBProj, """
                <Project Sdk="Microsoft.NET.Sdk">
                  <PropertyGroup>
                    <OutputType>Exe</OutputType>
                    <TargetFrameworks>net11.0;net10.0</TargetFrameworks>
                  </PropertyGroup>
                  <ItemGroup>
                    <PackageReference Include="bogzxo.Horizon.Engine" Version="1.0.0" />
                  </ItemGroup>
                </Project>
                """);

            string libProj = Path.Combine(libDir, "GameCore.csproj");
            File.WriteAllText(libProj, """
                <Project Sdk="Microsoft.NET.Sdk">
                  <PropertyGroup>
                    <OutputType>Library</OutputType>
                    <TargetFramework>net11.0</TargetFramework>
                  </PropertyGroup>
                  <ItemGroup>
                    <ProjectReference Include="..\Horizon\Horizon.csproj" />
                  </ItemGroup>
                </Project>
                """);

            string consoleProj = Path.Combine(nonHorizonDir, "ConsoleTool.csproj");
            File.WriteAllText(consoleProj, """
                <Project Sdk="Microsoft.NET.Sdk">
                  <PropertyGroup>
                    <OutputType>Exe</OutputType>
                    <TargetFramework>net11.0</TargetFramework>
                  </PropertyGroup>
                </Project>
                """);

            // Should be ignored under bin/
            File.WriteAllText(Path.Combine(binDir, "Copied.csproj"), File.ReadAllText(gameAProj));

            Assert.True(HorizonProjectDetector.TryInspect(gameAProj, out HorizonGameProject? inspectedA));
            Assert.NotNull(inspectedA);
            Assert.Equal("Platformer", inspectedA.Name);
            Assert.Equal("net11.0", inspectedA.TargetFramework);

            Assert.True(HorizonProjectDetector.TryInspect(gameBProj, out HorizonGameProject? inspectedB));
            Assert.NotNull(inspectedB);
            Assert.Equal("net11.0", inspectedB.TargetFramework);

            Assert.False(HorizonProjectDetector.IsHorizonGameProject(libProj));
            Assert.False(HorizonProjectDetector.IsHorizonGameProject(consoleProj));

            string activeSource = Path.Combine(gameADir, "Player.cs");
            List<HorizonGameProject> found = HorizonProjectDetector.FindInWorkspace([root], activeFile: activeSource);
            Assert.Equal(2, found.Count);
            Assert.Equal(Path.GetFullPath(gameAProj), found[0].ProjectPath);
            Assert.Equal(Path.GetFullPath(gameBProj), found[1].ProjectPath);
        }
        finally
        {
            Directory.Delete(root, recursive: true);
        }
    }

    [Fact]
    public async Task Bridge_server_round_trips_handshake_controls_input_custom_messages_and_ring_frames()
    {
        using var server = new HorizonBridgeServer(initialWidth: 64, initialHeight: 32, initialScale: 1.5f);
        var frames = new TaskCompletionSource<byte[]>(TaskCreationOptions.RunContinuationsAsynchronously);
        var resizedFrame = new TaskCompletionSource<HorizonFrameReadyData>(TaskCreationOptions.RunContinuationsAsynchronously);
        var pausedState = new TaskCompletionSource<HorizonBridgeStateInfo>(TaskCreationOptions.RunContinuationsAsynchronously);
        var customSeen = new TaskCompletionSource<JsonObject>(TaskCreationOptions.RunContinuationsAsynchronously);

        int frameCount = 0;
        server.FrameReady += frame =>
        {
            int count = Interlocked.Increment(ref frameCount);
            byte[] copy = frame.RgbaPixels.ToArray();
            if (count == 1)
                frames.TrySetResult(copy);
            else if (frame.Width == 16 && frame.Height == 8)
                resizedFrame.TrySetResult(new HorizonFrameReadyData(frame.Width, frame.Height, copy, frame.FrameTimeMs, frame.Fps, frame.Sequence));
        };
        server.StateReceived += state =>
        {
            if (state.Paused && state.Muted && Math.Abs(state.TimeScale - 0.5f) < 0.01f)
                pausedState.TrySetResult(state);
        };
        server.MessageReceived += (type, msg) =>
        {
            if (type == "metrics")
                customSeen.TrySetResult(msg);
        };

        server.Start();

        var winCfg = WindowManagerConfiguration.Default1600x900 with
        {
            WindowSize = new Vector2(128, 128)
        };
        using var previewHost = new HexPreviewHost(new PlatformHostRequest(winCfg, WindowManager.BehaviourOf(winCfg), ReadsGamepads: false));
        var target = new FakeBridgeTarget();
        using var agent = new HorizonBridgeAgent(target, previewHost, server.Endpoint);

        var receivedInput = new TaskCompletionSource<InputEvent>(TaskCreationOptions.RunContinuationsAsynchronously);
        previewHost.Input.EventReceived += ev =>
        {
            if (ev.Kind == InputEventKind.PointerDown)
                receivedInput.TrySetResult(ev);
        };

        agent.Start();

        HorizonBridgeHelloInfo hello = await server.HelloTask.WaitAsync(TimeSpan.FromSeconds(5));
        await agent.HandshakeTask.WaitAsync(TimeSpan.FromSeconds(5));

        Assert.True(agent.IsHandshakeAccepted);
        Assert.Equal("FakeGame", hello.ProjectName);
        Assert.Equal("MainScene", hello.SceneName);
        Assert.Equal(HorizonBridgeProtocol.PROTOCOL_VERSION, hello.ProtocolVersion);
        Assert.Equal((64u, 32u), (previewHost.CurrentSize.Width, previewHost.CurrentSize.Height));

        // 1. Send RGBA8 frame #1 via PreviewFrameRing across IPC
        byte[] expectedPixels = new byte[64 * 32 * 4];
        for (int i = 0; i < expectedPixels.Length; i += 4)
        {
            expectedPixels[i] = 0x11;
            expectedPixels[i + 1] = 0x44;
            expectedPixels[i + 2] = 0xAA;
            expectedPixels[i + 3] = 0xFF;
        }
        ((IPlatformOffscreenSurface)previewHost.Surface).OnFrameCompleted(64, 32, expectedPixels);

        byte[] gotPixels = await frames.Task.WaitAsync(TimeSpan.FromSeconds(5));
        Assert.Equal(expectedPixels, gotPixels);

        // 2. Resize & ring generation rollover + frame #2
        Assert.True(server.SendResize(16, 8, 1.0f));
        SpinWait.SpinUntil(() => previewHost.CurrentSize.Width == 16 && previewHost.CurrentSize.Height == 8, TimeSpan.FromSeconds(5));
        Assert.Equal((16u, 8u), (previewHost.CurrentSize.Width, previewHost.CurrentSize.Height));

        byte[] secondPixels = new byte[16 * 8 * 4];
        Array.Fill(secondPixels, (byte)0x7C);
        ((IPlatformOffscreenSurface)previewHost.Surface).OnFrameCompleted(16, 8, secondPixels);

        HorizonFrameReadyData frame2 = await resizedFrame.Task.WaitAsync(TimeSpan.FromSeconds(5));
        Assert.Equal(16, frame2.Width);
        Assert.Equal(8, frame2.Height);
        Assert.Equal(secondPixels, frame2.RgbaPixels.ToArray());

        // 3. Control commands (pause / time_scale / mute / step)
        Assert.True(server.SendControl(BridgeControlAction.Pause));
        Assert.True(server.SendControl(BridgeControlAction.TimeScale, numericValue: 0.5));
        Assert.True(server.SendControl(BridgeControlAction.Mute, boolValue: true));
        Assert.True(server.SendControl(BridgeControlAction.Step));

        HorizonBridgeStateInfo st = await pausedState.Task.WaitAsync(TimeSpan.FromSeconds(5));
        Assert.True(st.Paused);
        Assert.True(st.Muted);
        Assert.Equal(0.5f, st.TimeScale, 2);
        Assert.True(target.Steps > 0);

        // 4. Input injection
        Assert.True(server.SendInput(new InputEvent
        {
            Kind = InputEventKind.PointerDown,
            PointerKind = PointerKind.Mouse,
            Button = MouseButton.Left,
            Position = new Vector2(12.5f, 6.25f)
        }));
        InputEvent injected = await receivedInput.Task.WaitAsync(TimeSpan.FromSeconds(5));
        Assert.Equal(12.5f, injected.Position.X);
        Assert.Equal(6.25f, injected.Position.Y);

        // 5. Extensibility message handler (get_metrics -> metrics)
        Assert.True(server.SendMessage(HorizonBridgeProtocol.CreateGetMetrics(requestId: 99)));
        JsonObject metrics = await customSeen.Task.WaitAsync(TimeSpan.FromSeconds(5));
        Assert.Equal("metrics", HorizonBridgeProtocol.TryGetString(metrics, "type"));
    }

    [Fact]
    public void Viewport_fits_aspect_ratios_and_remaps_pointer_top_down_coordinates()
    {
        var bounds = new UIRect(new Vector2(100.0f, 50.0f), new Vector2(900.0f, 650.0f)); // 800 x 600 UI area

        UIRect freeRect = HorizonViewportView.FitViewportRect(bounds, null, 0, 0, 2.0f, out int fw, out int fh);
        Assert.Equal(bounds, freeRect);
        Assert.Equal((1600, 1200), (fw, fh));

        // 16:9 inside 800x600 => width=800, height=450 centered vertically
        UIRect wideRect = HorizonViewportView.FitViewportRect(bounds, 16.0f / 9.0f, 0, 0, 1.0f, out int ww, out int wh);
        Assert.Equal(800.0f, wideRect.Width, 2);
        Assert.Equal(450.0f, wideRect.Height, 2);
        Assert.Equal(500.0f, wideRect.Center.X, 2);
        Assert.Equal(350.0f, wideRect.Center.Y, 2);
        Assert.Equal((800, 450), (ww, wh));

        // 9:16 inside 800x600 => height=600, width=337.5 centered horizontally
        UIRect portraitRect = HorizonViewportView.FitViewportRect(bounds, 9.0f / 16.0f, 0, 0, 1.0f, out int pw, out int ph);
        Assert.Equal(337.5f, portraitRect.Width, 1);
        Assert.Equal(600.0f, portraitRect.Height, 2);

        // Pointer remap: top-left in Horizon UI is (Min.X, Max.Y) => game (0, 0)
        Assert.True(HorizonViewportView.TryRemapPointerToGame(
            new Vector2(wideRect.Min.X, wideRect.Max.Y), wideRect, 1280, 720, out Vector2 topLeft, out bool insideTopLeft));
        Assert.True(insideTopLeft);
        Assert.Equal(0.0f, topLeft.X, 2);
        Assert.Equal(0.0f, topLeft.Y, 2);

        // Bottom-right in Horizon UI is (Max.X, Min.Y) => game (1280, 720)
        Assert.True(HorizonViewportView.TryRemapPointerToGame(
            new Vector2(wideRect.Max.X, wideRect.Min.Y), wideRect, 1280, 720, out Vector2 bottomRight, out bool insideBottomRight));
        Assert.True(insideBottomRight);
        Assert.Equal(1280.0f, bottomRight.X, 2);
        Assert.Equal(720.0f, bottomRight.Y, 2);

        // Outside clamps cleanly with inside == false
        Assert.True(HorizonViewportView.TryRemapPointerToGame(
            new Vector2(wideRect.Min.X - 50.0f, wideRect.Max.Y + 40.0f), wideRect, 1280, 720, out Vector2 clamped, out bool insideOutside));
        Assert.False(insideOutside);
        Assert.Equal(Vector2.Zero, clamped);
    }

    private sealed class FakeBridgeTarget : IBridgeTarget
    {
        public string ProcessName => "FakeGame";
        public string SceneName => "MainScene";
        public bool Paused { get; set; }
        public float TimeScale { get; set; } = 1.0f;
        public bool Muted { get; set; }
        public double LastFrameMs => 16.6;
        public int Steps { get; private set; }
        public bool StopRequested { get; private set; }

        public void Step() => Steps++;
        public void RequestStop() => StopRequested = true;
    }
}
