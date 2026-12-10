// The engine's debugger (Horizon.Engine.Debugging) is only in a Debug build of it, and so is every test here that stands on it
#if DEBUG
using System.Diagnostics;
using System.Numerics;
using System.Text;
using System.Text.Json.Nodes;

using Hex.Core;
using Hex.Core.Projects;

using Horizon.Core;
using Horizon.Engine.Bridge;
using Horizon.Engine.Debugging;
using Horizon.Platform;

using Xunit.Abstractions;

namespace Hex.Tests;

[Trait("Category", "Integration")]
public sealed class DotnetHotReloadTests(ITestOutputHelper output)
{
    [Fact]
    public void MergeEnvironment_sets_modifiable_assemblies_preserves_existing_hooks_and_pipe()
    {
        string hookPath = Path.Combine(Path.GetTempPath(), "Horizon.HotReload.Hook.dll");
        string otherHook = Path.Combine(Path.GetTempPath(), "Existing.Hook.dll");

        Dictionary<string, string> fresh = DotnetHotReloadPaths.MergeEnvironment(null, hookPath, "hex-hr-123");
        Assert.Equal("debug", fresh[DotnetHotReloadPaths.MODIFIABLE_ASSEMBLIES_ENV]);
        Assert.Equal("hex-hr-123", fresh[DotnetHotReloadPaths.PIPE_ENVIRONMENT_VARIABLE]);
        Assert.Equal(Path.GetFullPath(hookPath), fresh[DotnetHotReloadPaths.STARTUP_HOOKS_ENV]);

        var existing = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase)
        {
            ["FOO"] = "bar",
            [DotnetHotReloadPaths.STARTUP_HOOKS_ENV] = otherHook
        };

        Dictionary<string, string> merged = DotnetHotReloadPaths.MergeEnvironment(existing, hookPath, "hex-hr-456");
        Assert.Equal("bar", merged["FOO"]);
        Assert.Equal("debug", merged[DotnetHotReloadPaths.MODIFIABLE_ASSEMBLIES_ENV]);
        Assert.Equal("hex-hr-456", merged[DotnetHotReloadPaths.PIPE_ENVIRONMENT_VARIABLE]);
        Assert.Equal($"{otherHook}{Path.PathSeparator}{Path.GetFullPath(hookPath)}", merged[DotnetHotReloadPaths.STARTUP_HOOKS_ENV]);

        // Deduplicates when hook is already present cleanly
        Dictionary<string, string> second = DotnetHotReloadPaths.MergeEnvironment(merged, hookPath, "hex-hr-456");
        Assert.Equal(merged[DotnetHotReloadPaths.STARTUP_HOOKS_ENV], second[DotnetHotReloadPaths.STARTUP_HOOKS_ENV]);
    }

    [Fact]
    public async Task Session_live_reloads_v1_to_v2_reports_compile_error_and_detects_rude_edit_on_net11_app()
    {
        Assert.True(
            DotnetHotReloadPaths.TryLocateArtifacts(out string hookDll, out string reloaderDll),
            $"Could not locate {DotnetHotReloadPaths.HOOK_DLL_NAME} and {DotnetHotReloadPaths.RELOADER_DLL_NAME}.");

        string dir = Path.Combine(Path.GetTempPath(), "hex-dotnet-hr-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(dir);
        Process? child = null;

        try
        {
            string csproj = Path.Combine(dir, "HotTarget.csproj");
            File.WriteAllText(csproj, """
                <Project Sdk="Microsoft.NET.Sdk">
                  <PropertyGroup>
                    <OutputType>Exe</OutputType>
                    <TargetFramework>net11.0</TargetFramework>
                    <ImplicitUsings>enable</ImplicitUsings>
                    <Nullable>enable</Nullable>
                  </PropertyGroup>
                </Project>
                """);

            string programCs = Path.Combine(dir, "Program.cs");
            string v1 = """
                using System;
                using System.Threading;

                public static class Program
                {
                    public static void Main()
                    {
                        while (true)
                        {
                            Console.WriteLine("TICK:" + Banner.Text());
                            Console.Out.Flush();
                            Thread.Sleep(25);
                        }
                    }
                }

                public static class Banner
                {
                    public static string Text() => "v1";
                }
                """;
            File.WriteAllText(programCs, v1, Encoding.UTF8);

            // Build target app + portable PDB (multiple properties ensures MSBuild JSON output)
            var (buildExit, buildOut) = await DotnetCli.Run(
                dir,
                DotnetDebugTarget.BuildWithPropertiesArguments(csproj, "Debug", "net11.0", "TargetPath,OutDir"),
                TimeSpan.FromMinutes(2));
            Assert.True(buildExit == 0, $"Target build failed:\n{buildOut}");
            DotnetDebugTarget.SplitBuildProperties(csproj, buildOut, out DotnetEvaluation? eval);
            Assert.NotNull(eval);
            Assert.True(File.Exists(eval!.TargetPath));

            using var session = new DotnetHotReloadSession(hookDll, reloaderDll);
            session.StartPipeServer();

            var sawV1 = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
            var sawV2 = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);

            var psi = new ProcessStartInfo("dotnet")
            {
                WorkingDirectory = dir,
                UseShellExecute = false,
                RedirectStandardOutput = true,
                RedirectStandardError = true,
                CreateNoWindow = true
            };
            psi.ArgumentList.Add(eval.TargetPath);
            foreach (KeyValuePair<string, string> pair in session.BuildEnvironment())
                psi.Environment[pair.Key] = pair.Value;

            child = Process.Start(psi) ?? throw new InvalidOperationException("Failed to start target app.");
            child.OutputDataReceived += (_, e) =>
            {
                if (e.Data is null) return;
                if (e.Data.Contains("TICK:v1", StringComparison.Ordinal))
                    sawV1.TrySetResult();
                else if (e.Data.Contains("TICK:v2", StringComparison.Ordinal))
                    sawV2.TrySetResult();
            };
            child.BeginOutputReadLine();

            bool loaded = await session.LoadProjectFromCsprojAsync(csproj, eval.TargetPath, "Debug", "net11.0");
            Assert.True(loaded);
            await session.HookConnectedTask.WaitAsync(TimeSpan.FromSeconds(10));
            await sawV1.Task.WaitAsync(TimeSpan.FromSeconds(10));

            // 1. Live method body edit v1 -> v2
            string v2 = v1.Replace("\"v1\"", "\"v2\"", StringComparison.Ordinal);
            File.WriteAllText(programCs, v2, Encoding.UTF8);
            DotnetHotReloadOutcome applied = await session.ApplyFileEditAsync(programCs);

            Assert.Equal(DotnetHotReloadOutcomeKind.Applied, applied.Kind);
            Assert.True(applied.Generation >= 1);
            await sawV2.Task.WaitAsync(TimeSpan.FromSeconds(10));
            Assert.True(session.ApplyCount >= 1);
            output.WriteLine($"Hot reload applied in {applied.TotalMs:F2} ms (emit {applied.EmitMs:F2} ms, apply {applied.ApplyMs:F2} ms).");

            // 2. Compile error returns diagnostics cleanly without crashing target process
            string broken = v2.Replace("public static string Text() => \"v2\";", "public static string Text() => ;", StringComparison.Ordinal);
            DotnetHotReloadOutcome compileErr = await session.ApplyFileEditAsync(programCs, broken);
            Assert.Equal(DotnetHotReloadOutcomeKind.CompileError, compileErr.Kind);
            Assert.NotEmpty(compileErr.Diagnostics);
            Assert.False(child.HasExited);

            // 3. Structural change (adding new top-level type / static field pattern or changing signature) => RudeEdit
            string rude = v2 + "\npublic sealed class NewlyAddedStructuralType { public int X; }\n";
            DotnetHotReloadOutcome rudeOutcome = await session.ApplyFileEditAsync(programCs, rude);
            if (rudeOutcome.Kind != DotnetHotReloadOutcomeKind.RudeEdit)
            {
                // Some EnC versions allow new types; test changing Banner.Text return type (classic ENCs0100+ rude edit)
                string sigChange = v2.Replace("public static string Text() => \"v2\";", "public static int Text() => 2;", StringComparison.Ordinal);
                rudeOutcome = await session.ApplyFileEditAsync(programCs, sigChange);
            }
            Assert.Equal(DotnetHotReloadOutcomeKind.RudeEdit, rudeOutcome.Kind);
            Assert.False(string.IsNullOrWhiteSpace(rudeOutcome.Reason));
        }
        finally
        {
            if (child is not null)
            {
                try { if (!child.HasExited) child.Kill(entireProcessTree: true); } catch { }
                child.Dispose();
            }
            try { Directory.Delete(dir, recursive: true); } catch { }
        }
    }

    [Fact]
    public void SetProjectDirectory_tracks_ownership_before_load_and_LoadProject_survives_build_cts_disposal()
    {
        Assert.True(
            DotnetHotReloadPaths.TryLocateArtifacts(out string hookDll, out string reloaderDll),
            $"Could not locate {DotnetHotReloadPaths.HOOK_DLL_NAME} and {DotnetHotReloadPaths.RELOADER_DLL_NAME}.");

        string dir = Path.Combine(Path.GetTempPath(), "hex-dotnet-hr-dir-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(dir);
        try
        {
            string csFile = Path.Combine(dir, "GameScript.cs");
            string objFile = Path.Combine(dir, "obj", "Debug", "GameScript.g.cs");
            using var session = new DotnetHotReloadSession(hookDll, reloaderDll);

            Assert.False(session.OwnsSourceFile(csFile));
            session.SetProjectDirectory(dir);
            Assert.True(session.OwnsSourceFile(csFile));
            Assert.False(session.OwnsSourceFile(objFile));

            // Disposing a short-lived launch CTS (as StartDebugging's finally block does) must NOT abort
            // LoadProjectFromCsprojAsync when CancellationToken.None is passed for session-lifetime ownership.
            using var launchCts = new CancellationTokenSource();
            string csproj = Path.Combine(dir, "Missing.csproj");
            Task<bool> loadTask = session.LoadProjectFromCsprojAsync(csproj, Path.Combine(dir, "Missing.dll"), "Debug", "net11.0", CancellationToken.None);
            launchCts.Cancel();
            launchCts.Dispose();
            Assert.False(loadTask.IsCanceled);
        }
        finally
        {
            try { Directory.Delete(dir, recursive: true); } catch { }
        }
    }

    [Fact]
    public async Task Bridge_captures_and_restores_state_snapshot_across_session_restart()
    {
        using var server = new HorizonBridgeServer(initialWidth: 640, initialHeight: 360);
        server.Start();

        var winCfg = WindowManagerConfiguration.Default1600x900 with { WindowSize = new Vector2(640, 360) };
        using var previewHost = new HexPreviewHost(new PlatformHostRequest(winCfg, WindowManager.BehaviourOf(winCfg), ReadsGamepads: false));
        var target = new SnapshotBridgeTarget();
        using var agent = new HorizonBridgeAgent(target, previewHost, server.Endpoint);

        var appliedTcs = new TaskCompletionSource<HorizonHotReloadAppliedEvent>(TaskCreationOptions.RunContinuationsAsynchronously);
        server.HotReloadApplied += ev => appliedTcs.TrySetResult(ev);

        agent.Start();
        await server.HelloTask.WaitAsync(TimeSpan.FromSeconds(5));
        await agent.HandshakeTask.WaitAsync(TimeSpan.FromSeconds(5));

        JsonObject? snapshot = await server.CaptureStateSnapshotAsync();
        Assert.NotNull(snapshot);
        Assert.Equal("MainLevel", HorizonBridgeProtocol.TryGetString(snapshot!, "sceneType"));

        HorizonStateRestoredResult restored = await server.RestoreStateSnapshotAsync(snapshot!);
        Assert.True(restored.Ok);
        Assert.Equal(3, restored.RestoredCount);
        Assert.NotNull(target.LastRestoredSnapshot);
        Assert.Equal("MainLevel", HorizonBridgeProtocol.TryGetString(target.LastRestoredSnapshot!, "sceneType"));

        HorizonHotReload.UpdateApplication([typeof(DotnetHotReloadTests)]);
        HorizonHotReloadAppliedEvent hrEv = await appliedTcs.Task.WaitAsync(TimeSpan.FromSeconds(5));
        Assert.Contains(hrEv.UpdatedTypes, t => t.Contains(nameof(DotnetHotReloadTests), StringComparison.Ordinal));
    }

    [Fact]
    public async Task HotReload_waits_for_continue_startup_captures_TargetProcessId_and_wraps_only_delta_apply()
    {
        Assert.True(
            DotnetHotReloadPaths.TryLocateArtifacts(out string hookDll, out string reloaderDll),
            $"Could not locate {DotnetHotReloadPaths.HOOK_DLL_NAME} and {DotnetHotReloadPaths.RELOADER_DLL_NAME}.");

        string dir = Path.Combine(Path.GetTempPath(), "hex-dotnet-hr-wait-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(dir);
        Process? child = null;
        try
        {
            string csproj = Path.Combine(dir, "HotWaitTarget.csproj");
            File.WriteAllText(csproj, """
                <Project Sdk="Microsoft.NET.Sdk">
                  <PropertyGroup>
                    <OutputType>Exe</OutputType>
                    <TargetFramework>net11.0</TargetFramework>
                    <ImplicitUsings>enable</ImplicitUsings>
                    <Nullable>enable</Nullable>
                  </PropertyGroup>
                </Project>
                """);

            string programCs = Path.Combine(dir, "Program.cs");
            string v1 = """
                using System;
                using System.Threading;

                public static class Program
                {
                    public static void Main()
                    {
                        while (true)
                        {
                            Console.WriteLine("TICK:" + Banner.Text());
                            Console.Out.Flush();
                            Thread.Sleep(25);
                        }
                    }
                }

                public static class Banner
                {
                    public static string Text() => "v1";
                }
                """;
            File.WriteAllText(programCs, v1, Encoding.UTF8);

            var (buildExit, buildOut) = await DotnetCli.Run(
                dir,
                DotnetDebugTarget.BuildWithPropertiesArguments(csproj, "Debug", "net11.0", "TargetPath,OutDir"),
                TimeSpan.FromMinutes(2));
            Assert.True(buildExit == 0, $"Target build failed:\n{buildOut}");
            DotnetDebugTarget.SplitBuildProperties(csproj, buildOut, out DotnetEvaluation? eval);
            Assert.NotNull(eval);
            Assert.True(File.Exists(eval!.TargetPath));

            using var session = new DotnetHotReloadSession(hookDll, reloaderDll);
            int aroundCalls = 0;
            session.AroundApplyDeltaAsync = async apply =>
            {
                Interlocked.Increment(ref aroundCalls);
                return await apply().ConfigureAwait(false);
            };
            session.StartPipeServer();

            var sawV1 = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
            var sawV2 = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);

            var psi = new ProcessStartInfo("dotnet")
            {
                WorkingDirectory = dir,
                UseShellExecute = false,
                RedirectStandardOutput = true,
                RedirectStandardError = true,
                CreateNoWindow = true
            };
            psi.ArgumentList.Add(eval.TargetPath);
            foreach (KeyValuePair<string, string> pair in session.BuildEnvironment())
                psi.Environment[pair.Key] = pair.Value;
            psi.Environment[DotnetHotReloadPaths.WAIT_FOR_DEBUGGER_ENV] = "1";

            child = Process.Start(psi) ?? throw new InvalidOperationException("Failed to start target app.");
            child.OutputDataReceived += (_, e) =>
            {
                if (e.Data is null) return;
                if (e.Data.Contains("TICK:v1", StringComparison.Ordinal))
                    sawV1.TrySetResult();
                else if (e.Data.Contains("TICK:v2", StringComparison.Ordinal))
                    sawV2.TrySetResult();
            };
            child.BeginOutputReadLine();

            bool loaded = await session.LoadProjectFromCsprojAsync(csproj, eval.TargetPath, "Debug", "net11.0");
            Assert.True(loaded);
            await session.HookConnectedTask.WaitAsync(TimeSpan.FromSeconds(10));

            Assert.Equal(child.Id, session.TargetProcessId);

            // StartupHook must hold execution before Main() runs until SendContinueStartupAsync is sent.
            await Task.Delay(250);
            Assert.False(sawV1.Task.IsCompleted);

            await session.SendContinueStartupAsync();
            await sawV1.Task.WaitAsync(TimeSpan.FromSeconds(10));

            // 1. Compile error must NOT invoke AroundApplyDeltaAsync
            string broken = v1.Replace("public static string Text() => \"v1\";", "public static string Text() => ;", StringComparison.Ordinal);
            DotnetHotReloadOutcome compileErr = await session.ApplyFileEditAsync(programCs, broken);
            Assert.Equal(DotnetHotReloadOutcomeKind.CompileError, compileErr.Kind);
            Assert.Equal(0, Volatile.Read(ref aroundCalls));

            // 2. Rude edit must NOT invoke AroundApplyDeltaAsync
            string rude = v1.Replace("public static string Text() => \"v1\";", "public static int Text() => 2;", StringComparison.Ordinal);
            DotnetHotReloadOutcome rudeOutcome = await session.ApplyFileEditAsync(programCs, rude);
            Assert.Equal(DotnetHotReloadOutcomeKind.RudeEdit, rudeOutcome.Kind);
            Assert.Equal(0, Volatile.Read(ref aroundCalls));

            // 3. Valid delta invokes AroundApplyDeltaAsync once and reaches live process
            string v2 = v1.Replace("\"v1\"", "\"v2\"", StringComparison.Ordinal);
            File.WriteAllText(programCs, v2, Encoding.UTF8);
            DotnetHotReloadOutcome applied = await session.ApplyFileEditAsync(programCs);
            Assert.Equal(DotnetHotReloadOutcomeKind.Applied, applied.Kind);
            Assert.Equal(1, Volatile.Read(ref aroundCalls));
            await sawV2.Task.WaitAsync(TimeSpan.FromSeconds(10));
        }
        finally
        {
            if (child is not null)
            {
                try { if (!child.HasExited) child.Kill(entireProcessTree: true); } catch { }
                child.Dispose();
            }
            try { Directory.Delete(dir, recursive: true); } catch { }
        }
    }

    private sealed class DummyRoot : Entity { }

    private sealed class SnapshotBridgeTarget : IBridgeTarget
    {
        private readonly SnapshotDebugger debugger;

        public SnapshotBridgeTarget() => debugger = new SnapshotDebugger(this);

        public string ProcessName => "SnapshotGame";
        public string SceneName => "MainLevel";
        public bool Paused { get; set; }
        public float TimeScale { get; set; } = 1.0f;
        public bool Muted { get; set; }
        public double LastFrameMs => 16.0;
        public IBridgeDebugger? Debugger => debugger;
        public JsonObject? LastRestoredSnapshot { get; private set; }

        public void Step() { }
        public void RequestStop() { }

        private sealed class SnapshotDebugger(SnapshotBridgeTarget owner) : IBridgeDebugger
        {
            private readonly SkylineBridgeService inner = new(new DummyRoot());

            public bool Paused { get => owner.Paused; set => owner.Paused = value; }
            public float TimeScale { get => owner.TimeScale; set => owner.TimeScale = value; }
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
            public JsonObject PickEntity(double x, double y, double viewportWidth, double viewportHeight, long? requestId) => inner.PickEntity(x, y, viewportWidth, viewportHeight, requestId);
            public JsonObject GetGizmoState(long id, double viewportWidth, double viewportHeight, long? requestId) => inner.GetGizmoState(id, viewportWidth, viewportHeight, requestId);
            public JsonObject ApplyGizmoTransform(long id, double? worldX, double? worldY, double? worldZ, double? rotation, double? scaleX, double? scaleY, double? scaleZ, long? requestId) =>
                inner.ApplyGizmoTransform(id, worldX, worldY, worldZ, rotation, scaleX, scaleY, scaleZ, requestId);
            public JsonObject SetDebugOverlay(string overlay, bool? enabled, int? detail = null, long? requestId = null) => inner.SetDebugOverlay(overlay, enabled, detail, requestId);
            public JsonObject SaveSceneHor(string path, long? requestId) => HorizonBridgeProtocol.CreateSceneSavedResult(false, path, 0, requestId: requestId);
            public void Step() => owner.Step();

            public JsonObject CaptureStateSnapshot() => new()
            {
                ["sceneType"] = owner.SceneName,
                ["paused"] = owner.Paused,
                ["timeScale"] = owner.TimeScale,
                ["overrides"] = new JsonArray
                {
                    (JsonNode)new JsonObject { ["path"] = "Player", ["member"] = "Speed", ["value"] = 12.5 }
                }
            };

            public int RestoreStateSnapshot(JsonObject snapshot)
            {
                owner.LastRestoredSnapshot = snapshot.DeepClone() as JsonObject;
                return 3;
            }
        }
    }
}
#endif
