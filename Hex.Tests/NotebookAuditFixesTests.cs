using System.Net;
using System.Net.Sockets;
using System.Numerics;
using System.Text;

using Hex.Core;
using Hex.Core.Notebooks;
using Hex.Dawn;
using Hex.Module.Notebooks;

using Horizon.Engine;
using Horizon.UI;

namespace Hex.Tests;

[Trait("Category", "Integration")]
public class NotebookAuditFixesTests
{
    [Fact]
    public void Kernel_default_environment_sets_pydevd_flag_when_unset_and_respects_user_value()
    {
        var env = new Dictionary<string, string?>(StringComparer.OrdinalIgnoreCase);
        Kernel.ApplyDefaultEnvironment(env);
        Assert.Equal("1", env["PYDEVD_DISABLE_FILE_VALIDATION"]);

        var custom = new Dictionary<string, string?>(StringComparer.OrdinalIgnoreCase)
        {
            ["PYDEVD_DISABLE_FILE_VALIDATION"] = "0"
        };
        Kernel.ApplyDefaultEnvironment(custom);
        Assert.Equal("0", custom["PYDEVD_DISABLE_FILE_VALIDATION"]);

        var cleared = new Dictionary<string, string?>(StringComparer.OrdinalIgnoreCase)
        {
            ["PYDEVD_DISABLE_FILE_VALIDATION"] = null
        };
        Kernel.ApplyDefaultEnvironment(cleared);
        Assert.Equal("1", cleared["PYDEVD_DISABLE_FILE_VALIDATION"]);
    }

    [Fact]
    public void Kernel_log_is_thread_safe_under_concurrent_writes_and_reads()
    {
        var spec = new KernelSpec("python3", "Python 3", "python", ["python"], new Dictionary<string, string>(), false, string.Empty);
        var kernel = new Kernel(spec, Path.GetTempPath());

        using var start = new ManualResetEventSlim(false);
        var tasks = new List<Task>();
        for (int w = 0; w < 4; w++)
        {
            int writer = w;
            tasks.Add(Task.Run(() =>
            {
                start.Wait();
                for (int i = 0; i < 400; i++)
                    kernel.Note($"writer-{writer}-line-{i}");
            }));
        }
        for (int r = 0; r < 4; r++)
        {
            tasks.Add(Task.Run(() =>
            {
                start.Wait();
                for (int i = 0; i < 400; i++)
                {
                    string snapshot = kernel.Log;
                    Assert.NotNull(snapshot);
                }
            }));
        }

        start.Set();
        Task.WaitAll([.. tasks]);
        Assert.Contains("writer-", kernel.Log);
    }

    [Fact]
    public void KernelSpecs_deduplicates_by_executable_path_and_keeps_additional_python_environments()
    {
        string root = Path.Combine(Path.GetTempPath(), "hex-kernel-specs-test-" + Guid.NewGuid().ToString("N"));
        try
        {
            string projA = Path.Combine(root, "projA");
            string projB = Path.Combine(root, "projB");
            string envA = Path.Combine(projA, ".venv");
            string envB = Path.Combine(projB, ".venv");
            string condaA = Path.Combine(projA, ".conda");

            string pyA = CreateFakePythonEnv(envA, isCondaLayout: false, withKernelJson: true);
            string pyB = CreateFakePythonEnv(envB, isCondaLayout: false, withKernelJson: true);
            string pyConda = CreateFakePythonEnv(condaA, isCondaLayout: true, withKernelJson: false);

            List<string> discoveredA = PythonDiscovery.FindPythons([projA]);
            Assert.Contains(discoveredA, p => Horizon.Core.Platform.PlatformPaths.Same(p, pyA));
            Assert.Contains(discoveredA, p => Horizon.Core.Platform.PlatformPaths.Same(p, pyConda));

            // Duplicate pyA (with a non-normalized relative segment) + pyB + pyConda
            string unnormalizedA = Path.Combine(Path.GetDirectoryName(pyA)!, ".", Path.GetFileName(pyA));
            List<KernelSpec> specs = KernelSpecs.FindFromPythons([pyA, unnormalizedA, pyB, pyConda], includeSystemFolders: false);

            Assert.Equal(3, specs.Count);
            Assert.Equal("python3", specs[0].Name);
            Assert.Equal(3, specs.Select(s => s.Name).Distinct(StringComparer.OrdinalIgnoreCase).Count());
            Assert.Equal(3, specs.Select(s => s.DisplayName).Distinct(StringComparer.OrdinalIgnoreCase).Count());
            Assert.Contains(specs, s => Horizon.Core.Platform.PlatformPaths.Same(s.Argv[0], pyA));
            Assert.Contains(specs, s => Horizon.Core.Platform.PlatformPaths.Same(s.Argv[0], pyB));
            Assert.Contains(specs, s => Horizon.Core.Platform.PlatformPaths.Same(s.Argv[0], pyConda));
        }
        finally
        {
            if (Directory.Exists(root))
                Directory.Delete(root, recursive: true);
        }
    }

    [Fact]
    public void Notebook_debounce_marks_modified_immediately_and_flush_writes_to_document()
    {
        using var compositor = new UICompositor(new Camera2D(new Vector2(800, 600)));
        string initialJson = NotebookFile.Write(Notebook.Empty());
        var doc = new HexDocument("sample", compositor.CreateModule())
        {
            IsText = true,
            Path = "sample.ipynb",
            SavedCode = initialJson
        };
        doc.Editor.Text = initialJson;
        doc.Modified = false;

        var notebook = new HexNotebook
        {
            Document = doc,
            Model = NotebookFile.Read(initialJson),
            Json = initialJson,
            JsonVersion = doc.Editor.Document.Version
        };

        notebook.Model.Cells[0].Source = "x = 42";
        int tabsDirtyCount = 0;
        NotebookController.MarkNotebookChanged(notebook, now: false, () => tabsDirtyCount++);

        Assert.True(notebook.Changed);
        Assert.True(notebook.WriteIn > 0.0f);
        Assert.True(doc.Modified);
        Assert.Equal(1, tabsDirtyCount);

        NotebookController.FlushNotebookModel(notebook, (d, text) => d.Editor.Document.Replace(text), () => tabsDirtyCount++);

        Assert.False(notebook.Changed);
        Assert.Contains("x = 42", doc.Editor.Text);
        Assert.True(doc.Modified);

        // Reverting back to saved source clears Modified on flush
        notebook.Model.Cells[0].Source = string.Empty;
        NotebookController.MarkNotebookChanged(notebook, now: false, () => tabsDirtyCount++);
        NotebookController.FlushNotebookModel(notebook, (d, text) => d.Editor.Document.Replace(text), () => tabsDirtyCount++);

        Assert.False(doc.Modified);
    }

    [Fact]
    public void Unmagic_only_strips_python_magics_and_handles_cell_magics_cleanly()
    {
        // Non-Python notebooks must never be rewritten
        string[] js = HexLanguages.UnmagicCellLines("!ready\n%flag\n%%raw", ".js");
        Assert.Equal(["!ready", "%flag", "%%raw"], js);

        // Python line magics keep indentation and continuation lines
        string[] pyLines = HexLanguages.UnmagicCellLines("if True:\n    %pip install numpy\n    !echo hi \\\n        world\n    x = 1", ".py");
        Assert.Equal(["if True:", "    pass", "    pass", "", "    x = 1"], pyLines);

        // Python-body cell magics keep subsequent Python lines intact
        string[] timeCell = HexLanguages.UnmagicCellLines("%%time\nx = 1\ny = x + 2", ".py");
        Assert.Equal(["pass", "x = 1", "y = x + 2"], timeCell);

        // Non-Python cell magics neutralize the entire cell body while preserving line count
        string[] bashCell = HexLanguages.UnmagicCellLines("%%bash\necho hello\nls -la", ".py");
        Assert.Equal(["pass", "", ""], bashCell);

        // %% inside a Python multiline string after code started is not treated as a cell magic
        string[] stringCell = HexLanguages.UnmagicCellLines("s = \"\"\"\n%%not_magic\n\"\"\"", ".py");
        Assert.Equal(["s = \"\"\"", "%%not_magic", "\"\"\""], stringCell);
    }

    [Fact]
    public async Task ZmtpSocket_replies_pong_with_ping_context_and_continues_receiving_data()
    {
        using var listener = new TcpListener(IPAddress.Loopback, 0);
        listener.Start();
        int port = ((IPEndPoint)listener.LocalEndpoint).Port;

        using var cts = new CancellationTokenSource(TimeSpan.FromSeconds(10));
        Task serverTask = Task.Run(async () =>
        {
            using TcpClient accepted = await listener.AcceptTcpClientAsync(cts.Token);
            using NetworkStream stream = accepted.GetStream();

            // Greeting exchange
            byte[] clientGreeting = new byte[64];
            await stream.ReadExactlyAsync(clientGreeting, cts.Token);
            byte[] serverGreeting = new byte[64];
            serverGreeting[0] = 0xFF;
            serverGreeting[9] = 0x7F;
            serverGreeting[10] = 3;
            "NULL"u8.CopyTo(serverGreeting.AsSpan(12));
            await stream.WriteAsync(serverGreeting, cts.Token);
            await stream.FlushAsync(cts.Token);

            // Read client READY command
            var (clientReady, readyFlags) = await ReadRawFrameAsync(stream, cts.Token);
            Assert.Equal(0x04, readyFlags & 0x04);
            Assert.True(clientReady.Length > 5);

            // Send server READY command
            await WriteRawFrameAsync(stream, [5, (byte)'R', (byte)'E', (byte)'A', (byte)'D', (byte)'Y'], 0x04, cts.Token);

            // Send ZMTP PING with 2-byte TTL + 2-byte context, followed by a data frame
            byte[] pingBody = [4, (byte)'P', (byte)'I', (byte)'N', (byte)'G', 0x00, 0x0A, 0xCA, 0xFE];
            await WriteRawFrameAsync(stream, pingBody, 0x04, cts.Token);
            await WriteRawFrameAsync(stream, Encoding.UTF8.GetBytes("hello"), 0x00, cts.Token);
            await stream.FlushAsync(cts.Token);

            // Expect PONG with the same context
            var (pongBody, pongFlags) = await ReadRawFrameAsync(stream, cts.Token);
            Assert.Equal(0x04, pongFlags & 0x04);
            Assert.Equal([4, (byte)'P', (byte)'O', (byte)'N', (byte)'G', 0xCA, 0xFE], pongBody);
        }, cts.Token);

        await using var client = new ZmtpSocket(ZmtpKind.Dealer, Encoding.ASCII.GetBytes("test-session"));
        await client.ConnectAsync("127.0.0.1", port, cts.Token);
        List<byte[]> received = await client.ReceiveAsync(cts.Token);
        Assert.Single(received);
        Assert.Equal("hello", Encoding.UTF8.GetString(received[0]));

        await serverTask;
    }

    private static string CreateFakePythonEnv(string envFolder, bool isCondaLayout, bool withKernelJson)
    {
        string exePath;
        if (OperatingSystem.IsWindows())
        {
            exePath = isCondaLayout
                ? Path.Combine(envFolder, "python.exe")
                : Path.Combine(envFolder, "Scripts", "python.exe");
            Directory.CreateDirectory(Path.GetDirectoryName(exePath)!);
            File.WriteAllBytes(exePath, []);
            Directory.CreateDirectory(Path.Combine(envFolder, "Lib", "site-packages", "ipykernel"));
        }
        else
        {
            exePath = Path.Combine(envFolder, "bin", "python");
            Directory.CreateDirectory(Path.GetDirectoryName(exePath)!);
            File.WriteAllBytes(exePath, []);
            Directory.CreateDirectory(Path.Combine(envFolder, "lib", "python3.12", "site-packages", "ipykernel"));
        }

        if (withKernelJson)
        {
            string kernelDir = Path.Combine(envFolder, "share", "jupyter", "kernels", "python3");
            Directory.CreateDirectory(kernelDir);
            File.WriteAllText(Path.Combine(kernelDir, "kernel.json"),
                "{\"argv\":[\"python\",\"-m\",\"ipykernel_launcher\",\"-f\",\"{connection_file}\"],\"display_name\":\"Python 3 (ipykernel)\",\"language\":\"python\"}");
        }

        return exePath;
    }

    private static async Task WriteRawFrameAsync(NetworkStream stream, byte[] body, byte flags, CancellationToken cancel)
    {
        byte[] header = [flags, (byte)body.Length];
        await stream.WriteAsync(header, cancel);
        if (body.Length > 0)
            await stream.WriteAsync(body, cancel);
    }

    private static async Task<(byte[] Body, byte Flags)> ReadRawFrameAsync(NetworkStream stream, CancellationToken cancel)
    {
        byte[] head = new byte[2];
        await stream.ReadExactlyAsync(head, cancel);
        byte flags = head[0];
        int length = head[1];
        byte[] body = length == 0 ? [] : new byte[length];
        if (length > 0)
            await stream.ReadExactlyAsync(body, cancel);
        return (body, flags);
    }
}
