using System.IO.Pipes;
using System.Text;

using Hex.Shell;

namespace Hex.Tests;

[Trait("Category", "Integration")]
public sealed class HexResidentWireTests
{
    [Fact]
    public async Task Photos_accepts_legacy_picture_and_show_lines()
    {
        const string picture = "photo|/Pictures/caf\u00e9|summer.png";
        await VerifyResident(["photo", "show"], [picture, "ping", "show"], [picture, "show"]);
    }

    [Fact]
    public async Task Dusk_accepts_legacy_toggle_and_tab_lines_with_a_pipeline()
    {
        const string tab = @"tab|C:\Working Folder|pwsh|Get-ChildItem | Select-Object Name";
        await VerifyResident(["toggle", "tab"], ["toggle", tab], ["toggle", tab]);
    }

    [Fact]
    public async Task Dawn_accepts_legacy_editor_lines_on_its_synchronous_receiver()
    {
        string[] commands = [@"open|C:\Work\one.cs|2|8", @"folder|C:\Work", "show", "ping"];
        string pipe = NewPipe();
        using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(15));
        using var stop = new CancellationTokenSource();
        List<string> received = [];
        Task server = Task.Run(() => HexInstance.Serve(pipe, line =>
        {
            received.Add(line);
            if (received.Count == commands.Length)
                stop.Cancel();
        }, stop.Token, options: PipeOptions.None));

        try
        {
            await WriteLegacyLines(pipe, commands, timeout.Token);
            await server.WaitAsync(timeout.Token);
            Assert.Equal(commands, received);
        }
        finally
        {
            stop.Cancel();
            // Dawn uses synchronous accepts. Unblock the accept if an assertion or timeout ended the test early.
            if (!server.IsCompleted)
            {
                using var wake = new NamedPipeClientStream(".", pipe, PipeDirection.Out);
                try { await wake.ConnectAsync(250); }
                catch (TimeoutException) { }
            }
        }
    }

    private static async Task VerifyResident(string[] verbs, string[] commands, string[] expected)
    {
        string pipe = NewPipe();
        using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(15));
        using var resident = new HexResident(pipe, static () => { });
        List<string> received = [];
        foreach (string verb in verbs)
            resident.OnVerb(verb, received.Add);
        resident.Start();

        await WriteLegacyLines(pipe, commands, timeout.Token);
        while (received.Count < expected.Length)
        {
            await Task.Delay(10, timeout.Token);
            resident.Tick(0.0f);
        }

        Assert.Equal(expected, received);
    }

    private static string NewPipe() => "hex-legacy-wire-test-" + Guid.NewGuid().ToString("N");

    private static async Task WriteLegacyLines(string pipe, string[] commands, CancellationToken token)
    {
        foreach (string line in commands)
        {
            using var sender = new NamedPipeClientStream(".", pipe, PipeDirection.Out);
            await sender.ConnectAsync(token);
            // The previous sender wrote UTF-8 without a BOM, one LF-terminated line per connection.
            await sender.WriteAsync(Encoding.UTF8.GetBytes(line + "\n"), token);
            await sender.FlushAsync(token);
        }
    }
}
