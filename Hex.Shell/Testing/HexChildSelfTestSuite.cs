using System.Collections.Concurrent;
using System.Diagnostics;

namespace Hex.Shell;

/// <summary>A suite that exercises an app face in a child process.</summary>
internal sealed record HexChildSelfTestSuite(string Name, string About, Func<string[]> Arguments, string OutputPrefix,
    TimeSpan Timeout, string Check, string? PipeVariable = null);

internal sealed class HexChildSelfTestRun(HexChildSelfTestSuite suite) : IDisposable
{
    private readonly ConcurrentQueue<string> output = new();
    private Process? child;
    private volatile bool outputClosed;

    internal bool Finished => child is null || (child.HasExited && outputClosed);

    internal void Start()
    {
        if (Environment.ProcessPath is not { } exe)
            return;

        var start = new ProcessStartInfo(exe)
        {
            UseShellExecute = false,
            RedirectStandardOutput = true,
            CreateNoWindow = true
        };
        foreach (string argument in suite.Arguments())
            start.ArgumentList.Add(argument);
        if (suite.PipeVariable is { } variable)
            start.Environment[variable] = $"hex-{suite.Name}-selftest-{Environment.ProcessId}";

        child = Process.Start(start);
        if (child is null)
            return;

        child.OutputDataReceived += (_, line) =>
        {
            if (line.Data is not { } text)
                outputClosed = true;
            else if (text.StartsWith(suite.OutputPrefix, StringComparison.Ordinal))
                output.Enqueue(text);
        };
        child.BeginOutputReadLine();
    }

    internal bool ReportResult()
    {
        foreach (string line in output)
            Console.WriteLine("  " + line);

        return child is { HasExited: true, ExitCode: 0 } && outputClosed &&
            output.Any(line => line.Contains(" passed", StringComparison.Ordinal)) &&
            !output.Any(line => line.Contains("FAIL", StringComparison.Ordinal));
    }

    public void Dispose()
    {
        if (child is null)
            return;

        try
        {
            if (!child.HasExited)
                child.Kill();
        }
        finally
        {
            child.Dispose();
            child = null;
        }
    }
}
