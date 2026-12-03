using System.Diagnostics;
using System.IO.Pipes;

namespace Hex.Platform;

/// <summary>Graceful process shutdown for an installer replacing this exact executable.</summary>
public static class HexUpdateShutdown
{
    private static ReadOnlySpan<byte> Quit => "quit\n"u8;
    private static int request;

    public static bool Closing => Volatile.Read(ref request) == 2;
    public static bool TakeRequest() => Interlocked.CompareExchange(ref request, 2, 1) == 1;
    public static void CancelClose() => Interlocked.CompareExchange(ref request, 0, 2);

    internal static string PipeName(int pid, long started) =>
        FormattableString.Invariant($"hex-update-{pid}-{started:x}");

    public static IDisposable Listen(Action wake)
    {
        using var process = Process.GetCurrentProcess();
        string pipe = PipeName(process.Id, process.StartTime.ToUniversalTime().Ticks);
        var stop = new CancellationTokenSource();
        _ = Listen(pipe, wake, stop.Token);
        return new Listener(stop);
    }

    private sealed class Listener(CancellationTokenSource stop) : IDisposable
    {
        public void Dispose() => stop.Cancel();
    }

    private static async Task Listen(string pipe, Action wake, CancellationToken stop)
    {
        byte[] command = new byte[Quit.Length];
        try
        {
            while (!stop.IsCancellationRequested)
            {
                using var server = new NamedPipeServerStream(pipe, PipeDirection.In, 1, PipeTransmissionMode.Byte,
                    PipeOptions.Asynchronous | PipeOptions.CurrentUserOnly);
                await server.WaitForConnectionAsync(stop).ConfigureAwait(false);
                using var read = CancellationTokenSource.CreateLinkedTokenSource(stop);
                read.CancelAfter(TimeSpan.FromSeconds(1));
                try
                {
                    await server.ReadExactlyAsync(command, read.Token).ConfigureAwait(false);
                    if (command.AsSpan().SequenceEqual(Quit) && Interlocked.CompareExchange(ref request, 1, 0) == 0)
                        wake();
                }
                catch (IOException) { }
                catch (OperationCanceledException) when (!stop.IsCancellationRequested) { }
            }
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or OperationCanceledException)
        {
            // Setup can still diagnose a process that cannot open its control pipe.
        }
    }

    public static async Task<bool> AskToQuit(int pid, long started, CancellationToken cancel)
    {
        using var client = new NamedPipeClientStream(".", PipeName(pid, started), PipeDirection.Out, PipeOptions.Asynchronous);
        try
        {
            await client.ConnectAsync(200, cancel).ConfigureAwait(false);
            await client.WriteAsync("quit\n"u8.ToArray(), cancel).ConfigureAwait(false);
            return true;
        }
        catch (Exception e) when (e is TimeoutException or IOException or UnauthorizedAccessException)
        {
            return false;
        }
    }
}
