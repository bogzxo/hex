using System.Diagnostics;
using System.IO.Pipes;
using System.Text;
using System.Text.Json.Nodes;

using Hex.Core;
using Hex.Dawn;
using Horizon.UI.Scripting;

namespace Hex.Tests;

public sealed class DebugPhase0Tests
{
    private static void Write(Stream to, JsonObject message)
    {
        byte[] body = Encoding.UTF8.GetBytes(message.ToJsonString());
        to.Write(Encoding.ASCII.GetBytes($"Content-Length: {body.Length}\r\n\r\n"));
        to.Write(body);
        to.Flush();
    }

    private static JsonObject ReadRequest(Stream from)
    {
        Task<JsonObject> reading = Task.Run(() =>
        {
            var header = new StringBuilder();
            int length = -1;
            while (true)
            {
                int b = from.ReadByte();
                if (b < 0) throw new EndOfStreamException("pipe closed");
                if (b == '\n')
                {
                    string line = header.ToString().TrimEnd('\r');
                    header.Clear();
                    if (line.Length == 0 && length >= 0) break;
                    if (line.StartsWith("Content-Length:")) length = int.Parse(line[15..].Trim());
                    continue;
                }
                header.Append((char)b);
            }

            byte[] body = new byte[length];
            from.ReadExactly(body);
            return JsonNode.Parse(body)!.AsObject();
        });
        if (!reading.Wait(TimeSpan.FromSeconds(10)))
            throw new TimeoutException("Timed out waiting for DAP request.");
        return reading.Result;
    }

    private static void Answer(Stream to, JsonObject request, JsonObject? body = null) =>
        Write(to, new JsonObject { ["seq"] = 0, ["type"] = "response", ["request_seq"] = request["seq"]!.GetValue<int>(), ["command"] = request["command"]!.GetValue<string>(), ["success"] = true, ["body"] = body });

    private static JsonObject Event(string name, JsonObject? body = null) =>
        new() { ["seq"] = 0, ["type"] = "event", ["event"] = name, ["body"] = body };

    private static bool WaitFor(Func<bool> until, int milliseconds = 5000)
    {
        var clock = Stopwatch.StartNew();
        while (clock.ElapsedMilliseconds < milliseconds)
        {
            if (until()) return true;
            Thread.Sleep(10);
        }
        return until();
    }

    [Fact]
    public async Task FileBreakpointVerificationStateAndMovedEventsSurfaceToSession()
    {
        using var toAdapter = new AnonymousPipeServerStream(PipeDirection.Out);
        using var adapterIn = new AnonymousPipeClientStream(PipeDirection.In, toAdapter.ClientSafePipeHandle);
        using var fromAdapter = new AnonymousPipeServerStream(PipeDirection.Out);
        using var sessionIn = new AnonymousPipeClientStream(PipeDirection.In, fromAdapter.ClientSafePipeHandle);
        using var session = DebugSession.Over(sessionIn, toAdapter);

        const string file = @"C:\app\Program.cs";
        var launching = session.Launch(@"C:\app\bin\app.dll", [], @"C:\app",
            new Dictionary<string, IReadOnlyCollection<DebugBreakpoint>> { [file] = [new DebugBreakpoint(10)] });

        Answer(fromAdapter, ReadRequest(adapterIn));
        JsonObject launch = ReadRequest(adapterIn);
        Write(fromAdapter, Event("initialized"));

        JsonObject initialSet = ReadRequest(adapterIn);
        Answer(fromAdapter, initialSet, new JsonObject
        {
            ["breakpoints"] = new JsonArray(new JsonObject
            {
                ["id"] = 7,
                ["verified"] = false,
                ["line"] = 11,
                ["message"] = "The breakpoint will not currently be hit. No symbols have been loaded."
            })
        });
        Answer(fromAdapter, ReadRequest(adapterIn)); // configurationDone
        Answer(fromAdapter, launch);
        Assert.True(await launching);

        // Initial unverified response should emit BreakpointsChanged and expose status
        Assert.True(WaitFor(() => session.TryTake(out var ev) && ev.Kind == DebugEventKind.BreakpointsChanged));
        DebugFileBreakpointStatus? initial = session.BreakpointStatus(file, 10);
        Assert.NotNull(initial);
        Assert.False(initial.Verified);
        Assert.Equal(10, initial.BoundLine);
        Assert.Equal("The breakpoint will not currently be hit. No symbols have been loaded.", initial.Message);

        // Adapter later verifies and moves the breakpoint via a DAP 'breakpoint' event (without resending message)
        Write(fromAdapter, Event("breakpoint", new JsonObject
        {
            ["reason"] = "changed",
            ["breakpoint"] = new JsonObject
            {
                ["id"] = 7,
                ["verified"] = true,
                ["line"] = 13
            }
        }));
        Assert.True(WaitFor(() => session.TryTake(out var ev) && ev.Kind == DebugEventKind.BreakpointsChanged));
        DebugFileBreakpointStatus? verified = session.BreakpointStatus(file, 10);
        Assert.NotNull(verified);
        Assert.True(verified.Verified);
        Assert.Equal(12, verified.BoundLine);
        Assert.Null(verified.Message);
        Assert.Single(session.FileBreakpoints(file));

        fromAdapter.Dispose();
    }

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public async Task CoreClrLaunchAndAttachIncludeJustMyCodeAndEnableStepFiltering(bool justMyCode)
    {
        // Launch check
        using (var toAdapter = new AnonymousPipeServerStream(PipeDirection.Out))
        using (var adapterIn = new AnonymousPipeClientStream(PipeDirection.In, toAdapter.ClientSafePipeHandle))
        using (var fromAdapter = new AnonymousPipeServerStream(PipeDirection.Out))
        using (var sessionIn = new AnonymousPipeClientStream(PipeDirection.In, fromAdapter.ClientSafePipeHandle))
        using (var session = DebugSession.Over(sessionIn, toAdapter))
        {
            session.JustMyCode = justMyCode;
            var launching = session.Launch(@"C:\app\app.dll", [], @"C:\app", new Dictionary<string, IReadOnlyCollection<int>>(), DebugSession.CORECLR);
            Answer(fromAdapter, ReadRequest(adapterIn));
            JsonObject launch = ReadRequest(adapterIn);
            Assert.Equal(justMyCode, launch["arguments"]!["justMyCode"]!.GetValue<bool>());
            Assert.Equal(justMyCode, launch["arguments"]!["enableStepFiltering"]!.GetValue<bool>());
            Write(fromAdapter, Event("initialized"));
            Answer(fromAdapter, ReadRequest(adapterIn));
            Answer(fromAdapter, launch);
            Assert.True(await launching);
            fromAdapter.Dispose();
        }

        // Attach check
        using (var toAdapter = new AnonymousPipeServerStream(PipeDirection.Out))
        using (var adapterIn = new AnonymousPipeClientStream(PipeDirection.In, toAdapter.ClientSafePipeHandle))
        using (var fromAdapter = new AnonymousPipeServerStream(PipeDirection.Out))
        using (var sessionIn = new AnonymousPipeClientStream(PipeDirection.In, fromAdapter.ClientSafePipeHandle))
        using (var session = DebugSession.Over(sessionIn, toAdapter, terminateDebuggeeOnStop: false))
        {
            session.JustMyCode = justMyCode;
            var attaching = session.Attach(1234, new Dictionary<string, IReadOnlyCollection<int>>(), DebugSession.CORECLR);
            Answer(fromAdapter, ReadRequest(adapterIn));
            JsonObject attach = ReadRequest(adapterIn);
            Assert.Equal(justMyCode, attach["arguments"]!["justMyCode"]!.GetValue<bool>());
            Assert.Equal(justMyCode, attach["arguments"]!["enableStepFiltering"]!.GetValue<bool>());
            Write(fromAdapter, Event("initialized"));
            Answer(fromAdapter, ReadRequest(adapterIn));
            Answer(fromAdapter, attach);
            Assert.True(await attaching);
            fromAdapter.Dispose();
        }
    }

    [Fact]
    public void DebugJustMyCodeSettingDefaultsTrueAndPersists()
    {
        string root = Path.Combine(Path.GetTempPath(), "hex-jmc-settings-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(root);
        try
        {
            string path = Path.Combine(root, "settings.hor");
            var settings = new HexSettings(path);
            Assert.True(settings.DebugJustMyCode);
            settings.DebugJustMyCode = false;
            Assert.Null(settings.Save());

            var reloaded = new HexSettings(path);
            Assert.False(reloaded.DebugJustMyCode);
        }
        finally
        {
            Directory.Delete(root, recursive: true);
        }
    }

    [Fact]
    public void HexDebugProcessLabelsClassifyManagedHorizonAndWorkspaceProcesses()
    {
        DateTime started = new(2026, 12, 6, 12, 0, 0, DateTimeKind.Utc);
        Assert.Equal("MyGame (42)", new HexDebugProcess(42, "MyGame", started).Label);
        Assert.Equal("dotnet (42) [.NET]", new HexDebugProcess(42, "dotnet", started, HexDebugProcessKind.DotNet).Label);
        Assert.Equal("HelloGame (42) [Horizon, Workspace]", new HexDebugProcess(42, "HelloGame", started, HexDebugProcessKind.Horizon, InWorkspace: true).Label);
    }

    [Fact]
    public void HexDebuggingProgrammaticAttachAndLaunchHooksExistWithExpectedSignatures()
    {
        // Compile-time verification of Phase 2 integration signatures on HexDebugging
        Action<HexDebugging, int, string, bool, Action<bool>?> attachHook =
            static (debugging, pid, label, terminateOnStop, onDone) => debugging.AttachToProcessId(pid, label, terminateOnStop, onDone);
        Action<HexDebugging, string, IReadOnlyDictionary<string, string>?> launchHook =
            static (debugging, project, env) => debugging.StartDebugging(project, extraEnvironment: env);

        Assert.NotNull(attachHook);
        Assert.NotNull(launchHook);
    }

    [Fact]
    public async Task PersistedExceptionBreakpointPreferencesApplyBeforeLaunch()
    {
        string root = Path.Combine(Path.GetTempPath(), "hex-exc-prelaunch-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(root);
        try
        {
            string settingsPath = Path.Combine(root, "settings.hor");
            var saved = new HexSettings(settingsPath);
            saved.ExceptionBreakpoints[DebugSession.CORECLR + "/all"] = true;
            saved.ExceptionBreakpoints[DebugSession.CORECLR + "/user-unhandled"] = false;
            Assert.Null(saved.Save());

            var loaded = new HexSettings(settingsPath);
            var defaults = HexDebugging.DefaultCoreClrExceptionFilters(static key => key);
            Assert.Equal(["all", "user-unhandled"], defaults.Select(filter => filter.Id));
            Assert.False(defaults[0].Default);
            Assert.True(defaults[1].Default);

            using var toAdapter = new AnonymousPipeServerStream(PipeDirection.Out);
            using var adapterIn = new AnonymousPipeClientStream(PipeDirection.In, toAdapter.ClientSafePipeHandle);
            using var fromAdapter = new AnonymousPipeServerStream(PipeDirection.Out);
            using var sessionIn = new AnonymousPipeClientStream(PipeDirection.In, fromAdapter.ClientSafePipeHandle);
            using var session = DebugSession.Over(sessionIn, toAdapter);

            session.BreakOnException = filter => loaded.ExceptionBreakpoints.GetValueOrDefault(DebugSession.CORECLR + "/" + filter.Id, filter.Default);
            var launching = session.Launch(@"C:\app\app.dll", [], @"C:\app", new Dictionary<string, IReadOnlyCollection<int>>(), DebugSession.CORECLR);
            Answer(fromAdapter, ReadRequest(adapterIn), new JsonObject
            {
                ["exceptionBreakpointFilters"] = new JsonArray(
                    new JsonObject { ["filter"] = "all", ["label"] = "All Exceptions", ["default"] = false },
                    new JsonObject { ["filter"] = "user-unhandled", ["label"] = "User-Unhandled Exceptions", ["default"] = true })
            });
            JsonObject launch = ReadRequest(adapterIn);
            Write(fromAdapter, Event("initialized"));
            JsonObject exceptionRequest = ReadRequest(adapterIn);
            Assert.Equal("setExceptionBreakpoints", exceptionRequest["command"]!.GetValue<string>());
            Assert.Equal(["all"], exceptionRequest["arguments"]!["filters"]!.AsArray().Select(node => node!.GetValue<string>()));
            Answer(fromAdapter, exceptionRequest);
            Answer(fromAdapter, ReadRequest(adapterIn)); // configurationDone
            Answer(fromAdapter, launch);
            Assert.True(await launching);
            fromAdapter.Dispose();
        }
        finally
        {
            Directory.Delete(root, recursive: true);
        }
    }
}
