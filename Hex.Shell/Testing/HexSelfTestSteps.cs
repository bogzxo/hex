namespace Hex.Shell;

/// <summary>Runs a queue of self-test steps and collects their check results.</summary>
internal sealed class HexSelfTestSteps<TStep>(string label, Action<string> write, string summaryEnding = "checks passed.")
    where TStep : notnull
{
    private readonly Queue<TStep> pending = new();
    private TStep current = default!;
    private bool hasCurrent;

    internal int Passed { get; private set; }
    internal int Failed { get; private set; }
    internal bool IsFinished { get; private set; }

    internal void Enqueue(TStep step) => pending.Enqueue(step);

    /// <summary>Returns the current step. A scene can begin it now or wait until its next tick.</summary>
    internal bool TryCurrent(out TStep step, out bool starting)
    {
        starting = !hasCurrent;
        if (starting && !pending.TryDequeue(out current!))
        {
            if (!IsFinished)
                write($"[{label}] {Passed} of {Passed + Failed} {summaryEnding}");
            IsFinished = true;
            step = default!;
            return false;
        }

        hasCurrent = true;
        step = current;
        return true;
    }

    internal void Complete()
    {
        hasCurrent = false;
        current = default!;
    }

    internal void Report(string detail) => write($"[{label}] {detail}");

    internal void Check(string name, bool passed)
    {
        if (passed)
            Passed++;
        else
            Failed++;
        Report($"{(passed ? "pass" : "FAIL")}: {name}");
    }

    internal void Check(string name, Func<bool> assertion, Action<Exception>? onException = null)
    {
        bool passed;
        try
        {
            passed = assertion();
        }
        catch (Exception e)
        {
            onException?.Invoke(e);
            passed = false;
        }
        Check(name, passed);
    }
}
