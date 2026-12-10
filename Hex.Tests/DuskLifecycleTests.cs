using System.Diagnostics;
using System.Runtime.InteropServices;

using Hex.Dusk;
using Hex.Shell;

using Horizon.Core.Processes;

namespace Hex.Tests;

[Collection("default terminal")]
[Trait("Category", "Integration")]
public sealed unsafe class DuskLifecycleTests
{
    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool CreatePipe(out nint read, out nint write, nint attributes, uint size);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool CloseHandle(nint handle);

    [DllImport("kernel32.dll")]
    private static extern nint GetCurrentProcess();

    [Fact]
    public void DuskHandoff_listen_and_stop_can_repeat_cleanly()
    {
        if (!OperatingSystem.IsWindows())
            return;

        DuskHandoff.Stop();
        try
        {
            for (int i = 0; i < 2; i++)
            {
                DuskHandoff.Listen();
                DuskHandoff.Stop();
                Assert.False(DuskHandoff.Listening);
            }
        }
        finally
        {
            DuskHandoff.Stop();
        }
    }

    [Fact]
    public void DuskHandoff_establish_failure_cleans_partial_handles_and_queues_nothing()
    {
        if (!OperatingSystem.IsWindows())
            return;

        DuskHandoff.Drain();
        Assert.True(CreatePipe(out nint signalRead, out nint signalWrite, 0, 0));
        try
        {
            nint input = 0, output = 0;
            int hr = DuskHandoff.Establish(&input, &output, signalWrite, 0, 0, 0, null);
            Assert.NotEqual(0, hr);
            Assert.Equal(0, input);
            Assert.Equal(0, output);
            Assert.False(DuskHandoff.TryTake(out _, out _));
        }
        finally
        {
            CloseHandle(signalRead);
            CloseHandle(signalWrite);
        }
    }

    [Fact]
    public void DuskHandoff_drain_disposes_untaken_consoles()
    {
        if (!OperatingSystem.IsWindows())
            return;

        DuskHandoff.Drain();
        string tempFile = Path.Combine(Path.GetTempPath(), $"dusk-handoff-ref-{Guid.NewGuid():N}");
        Assert.True(CreatePipe(out nint signalRead, out nint signalWrite, 0, 0));
        nint input = 0, output = 0;
        try
        {
            using var reference = File.Create(tempFile);
            using var program = Process.Start(new ProcessStartInfo("cmd.exe", "/c exit 0")
            {
                CreateNoWindow = true,
                UseShellExecute = false
            })!;
            program.WaitForExit(5000);

            int hr = DuskHandoff.Establish(&input, &output, signalWrite, reference.SafeFileHandle.DangerousGetHandle(),
                GetCurrentProcess(), program.Handle, null);
            Assert.Equal(0, hr);

            DuskHandoff.Drain();
            Assert.False(DuskHandoff.TryTake(out PseudoTerminal _, out _));
        }
        finally
        {
            if (input != 0)
                CloseHandle(input);
            if (output != 0)
                CloseHandle(output);
            CloseHandle(signalRead);
            CloseHandle(signalWrite);
            try { File.Delete(tempFile); } catch (IOException) { }
        }
    }

    [Fact]
    public void HexModes_forget_clears_close_callback_when_not_together()
    {
        bool invoked = false;
        HexModes.OnClose(HexMode.Dusk, () =>
        {
            invoked = true;
            return false;
        });

        HexModes.Forget(HexMode.Dusk);
        Assert.False(invoked);
    }
}
