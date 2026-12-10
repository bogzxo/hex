using System.Buffers.Binary;
using System.Net;
using System.Net.Sockets;
using System.Text;
using System.Text.Json.Nodes;

using Hex.Core;
using Hex.Core.Notebooks;
using Hex.Dawn;
using Hex.Module.Notebooks;

using Horizon.UI.Scripting;

namespace Hex.Tests;

[Trait("Category", "Integration")]
public sealed class HarnessAndNotebooksFixesTests : IDisposable
{
    private readonly string folder = Path.Combine(Path.GetTempPath(), "hex-fixes-" + Guid.NewGuid().ToString("N")[..8]);

    public HarnessAndNotebooksFixesTests()
    {
        Directory.CreateDirectory(folder);
    }

    public void Dispose()
    {
        try { Directory.Delete(folder, true); } catch (Exception) { }
    }

    [Theory]
    [InlineData(0x8000_0000_0000_0000UL)]
    [InlineData(ulong.MaxValue)]
    [InlineData((ulong)int.MaxValue + 1UL)]
    public void Zmtp_oversized_ulong_frame_length_throws_io_exception_instead_of_overflow(ulong size)
    {
        Assert.Throws<IOException>(() => ZmtpSocket.ValidateFrameLength(size));
    }

    [Fact]
    public async Task Zmtp_socket_rejects_msb_ulong_frame_on_wire_without_overflow_exception()
    {
        using var listener = new TcpListener(IPAddress.Loopback, 0);
        listener.Start();
        int port = ((IPEndPoint)listener.LocalEndpoint).Port;

        using var cts = new CancellationTokenSource(TimeSpan.FromSeconds(10));
        Task serverTask = Task.Run(async () =>
        {
            using TcpClient peer = await listener.AcceptTcpClientAsync(cts.Token);
            using NetworkStream stream = peer.GetStream();

            byte[] greeting = new byte[64];
            greeting[0] = 0xFF;
            greeting[9] = 0x7F;
            greeting[10] = 3;
            greeting[11] = 0;
            "NULL"u8.CopyTo(greeting.AsSpan(12));
            await stream.WriteAsync(greeting, cts.Token);

            byte[] theirs = new byte[64];
            await stream.ReadExactlyAsync(theirs, cts.Token);

            // Read client READY command frame (command flag + 1-byte length + body)
            byte[] readyHead = new byte[2];
            await stream.ReadExactlyAsync(readyHead, cts.Token);
            byte[] readyBody = new byte[readyHead[1]];
            await stream.ReadExactlyAsync(readyBody, cts.Token);

            // Send server READY command
            byte[] ready = [0x04, 6, 5, (byte)'R', (byte)'E', (byte)'A', (byte)'D', (byte)'Y'];
            await stream.WriteAsync(ready, cts.Token);

            // Send a LONG frame whose 64-bit length has the MSB set (negative if cast to signed long)
            byte[] badFrameHeader = new byte[9];
            badFrameHeader[0] = 0x02;
            BinaryPrimitives.WriteUInt64BigEndian(badFrameHeader.AsSpan(1, 8), 0x8000_0000_0000_0001UL);
            await stream.WriteAsync(badFrameHeader, cts.Token);
            await stream.FlushAsync(cts.Token);
        }, cts.Token);

        await using var socket = new ZmtpSocket(ZmtpKind.Dealer, "test"u8.ToArray());
        await socket.ConnectAsync("127.0.0.1", port, cts.Token);
        await Assert.ThrowsAsync<IOException>(() => socket.ReceiveAsync(cts.Token));
        await serverTask;
    }

    [Fact]
    public void Unindexed_file_read_cache_invalidates_when_modified_on_disk()
    {
        File.WriteAllText(Path.Combine(folder, "Indexed.cs"), "class Indexed { }\n");
        string outside = Path.Combine(Path.GetTempPath(), "hex-unindexed-fix-" + Guid.NewGuid().ToString("N")[..8] + ".txt");
        File.WriteAllText(outside, "first line\nsecond line\n");
        try
        {
            var index = new HexCodeIndex(() => [folder]) { StaleAfter = 60_000 };
            long generationBefore = index.Current().Generation;

            string first = index.Read(outside, null, 1, 10, true, 4000).Text;
            Assert.Contains("first line", first);

            File.WriteAllText(outside, "updated line\nsecond line\n");
            File.SetLastWriteTimeUtc(outside, DateTime.UtcNow.AddMinutes(1));

            // Index generation did not advance because no indexed workspace file changed.
            Assert.Equal(generationBefore, index.Current().Generation);
            string second = index.Read(outside, null, 1, 10, true, 4000).Text;
            Assert.Contains("updated line", second);
            Assert.DoesNotContain("first line", second);
        }
        finally
        {
            File.Delete(outside);
        }
    }

    [Fact]
    public void Overlapping_workspace_roots_and_server_symbol_updates_work_without_errors()
    {
        string sub = Path.Combine(folder, "Sub");
        Directory.CreateDirectory(sub);
        string cs = Path.Combine(sub, "Widget.cs");
        string csproj = Path.Combine(sub, "Sub.csproj");
        File.WriteAllText(cs, "namespace Demo;\nclass Widget\n{\n    public void Draw() { }\n}\n");
        File.WriteAllText(csproj, "<Project Sdk=\"Microsoft.NET.Sdk\"><PropertyGroup><TargetFramework>net11.0</TargetFramework></PropertyGroup></Project>\n");

        var index = new HexCodeIndex(() => [folder, sub]) { StaleAfter = 60_000 };
        HexIndexSnapshot snapshot = index.Current();
        HexIndexedFile indexed = snapshot.Files.Single(file => file.Path.Equals(cs, StringComparison.OrdinalIgnoreCase));

        Assert.NotNull(snapshot.File(cs));
        Assert.Contains("Widget.cs", index.Files("Widget", 10, 4000).Text);
        Assert.Contains("Widget.Draw", index.Symbols("Draw", null, null, 10, 4000).Text);
        Assert.Contains("Sub", index.Projects(null, false, 4000).Text);

        // Skim caches From=[indexed]; updating server symbols at the same length/timestamp must invalidate StillSo.
        string beforeSkim = index.Skim("Widget.cs", 2, 4000).Text;
        Assert.DoesNotContain("symbols from its language server", beforeSkim);

        index.TakeServerSymbols(indexed.Path, indexed.Length, indexed.Written, HexCodeIndex.FromServer(
        [
            new LanguageServerSymbol("Widget", "Class", string.Empty, 1, 6,
            [
                new LanguageServerSymbol("Draw()", "Method", string.Empty, 1, 27, [])
            ])
        ]));

        string afterSkim = index.Skim("Widget.cs", 2, 4000).Text;
        Assert.Contains("symbols from its language server", afterSkim);
    }

    [Theory]
    [InlineData("prefix\n10%\r", "50%\r", "prefix\n50%\r")]
    [InlineData("hello\r", "\nworld", "hello\nworld")]
    [InlineData("10%\r", "\r50%", "50%")]
    [InlineData("10%", "\r\r", "10%\r")]
    [InlineData("line1\nline2\n", "ab\bc\rxy", "line1\nline2\nxy")]
    public void Carried_handles_carriage_returns_across_chunks_and_lines(string was, string more, string expected) =>
        Assert.Equal(expected, NotebookRun.Carried(was, more));

    [Fact]
    public void Execute_reply_and_iopub_error_emit_only_one_error_regardless_of_order()
    {
        static KernelEvent Event(string parent, string type, JsonObject content, string channel = Kernel.IOPUB) =>
            new(channel, new JupyterMessage
            {
                Header = new JsonObject { ["msg_type"] = type, ["msg_id"] = Guid.NewGuid().ToString("N") },
                ParentHeader = new JsonObject { ["msg_id"] = parent },
                Content = content
            });

        // Order 1: execute_reply error arrives before iopub error
        var run = new NotebookRun();
        var cell1 = new NotebookCell { Kind = CellKind.Code };
        run.Sent(cell1, "exec-1");
        run.Take(Event("exec-1", "execute_reply", new JsonObject
        {
            ["status"] = "error",
            ["ename"] = "ValueError",
            ["evalue"] = "bad"
        }, Kernel.SHELL));
        run.Take(Event("exec-1", "error", new JsonObject
        {
            ["ename"] = "ValueError",
            ["evalue"] = "bad",
            ["traceback"] = new JsonArray("line 1", "ValueError: bad")
        }));
        run.Take(Event("exec-1", "status", new JsonObject { ["execution_state"] = "idle" }));

        JsonObject only1 = Assert.Single(cell1.Outputs);
        Assert.Equal("error", only1["output_type"]!.GetValue<string>());
        Assert.Equal(2, only1["traceback"]!.AsArray().Count);

        // Order 2: iopub error arrives before execute_reply error
        var cell2 = new NotebookCell { Kind = CellKind.Code };
        run.Sent(cell2, "exec-2");
        run.Take(Event("exec-2", "error", new JsonObject
        {
            ["ename"] = "ZeroDivisionError",
            ["evalue"] = "division by zero",
            ["traceback"] = new JsonArray("ZeroDivisionError: division by zero")
        }));
        run.Take(Event("exec-2", "execute_reply", new JsonObject
        {
            ["status"] = "error",
            ["ename"] = "ZeroDivisionError",
            ["evalue"] = "division by zero"
        }, Kernel.SHELL));
        run.Take(Event("exec-2", "status", new JsonObject { ["execution_state"] = "idle" }));

        JsonObject only2 = Assert.Single(cell2.Outputs);
        Assert.Equal("ZeroDivisionError", only2["ename"]!.GetValue<string>());

        // Order 3: status dead with missing ParentId aborts queued cells and clears pending input
        var cell3 = new NotebookCell { Kind = CellKind.Code };
        run.Sent(cell3, "exec-3");
        run.Take(Event("exec-3", "input_request", new JsonObject { ["prompt"] = "name: " }, Kernel.STDIN));
        Assert.NotNull(run.Input);
        run.Take(Event("", "status", new JsonObject { ["execution_state"] = "dead" }));
        Assert.False(run.IsQueued(cell3));
        Assert.True(run.Failed(cell3));
        Assert.Null(run.Input);
    }

    [Fact]
    public void Output_text_tail_slicing_keeps_tail_and_avoids_splitting_surrogates_or_ansi_escapes()
    {
        Assert.Equal("fghij", NotebookController.TruncateOutputText("abcdefghij", tail: true, limit: 5));
        Assert.Equal("abcde", NotebookController.TruncateOutputText("abcdefghij", tail: false, limit: 5));

        // Surrogate pair "\U0001F600" has length 2; slicing right on the low surrogate must skip it cleanly.
        string emoji = "\U0001F600";
        string withSurrogate = "aaaa" + emoji + "tail";
        // Length = 4 + 2 + 4 = 10; limit = 5 starts at index 5 (the low surrogate of emoji).
        string surrogateSafe = NotebookController.TruncateOutputText(withSurrogate, tail: true, limit: 5);
        Assert.Equal("tail", surrogateSafe);
        Assert.False(char.IsLowSurrogate(surrogateSafe[0]));

        // Slicing inside "\x1b[38;5;196m" must advance past the escape so plain text has no CSI fragment.
        string ansi = "12345\x1b[38;5;196mhello";
        // Length = 5 + 11 + 5 = 21; limit = 10 starts at index 11 ('5' inside "\x1b[38;5;196m").
        string escapeSafe = NotebookController.TruncateOutputText(ansi, tail: true, limit: 10);
        Assert.Equal("hello", escapeSafe);
        Assert.Equal("hello", AnsiText.Read(escapeSafe).Text);
    }
}
