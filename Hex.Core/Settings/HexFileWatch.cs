using System.Diagnostics;

namespace Hex.Core;

/// <summary>
/// A file watched for changes from outside Hex, a burst of them (an editor's save is several) taken as one once it has
/// settled. The watcher tells on a thread of the pool, the editor asks every tick on its own whether there's a settled
/// change to take in. What the settings file and the workspace's each kept a copy of, and Hex Photos follows the settings
/// Dawn writes with.
/// </summary>
internal sealed class HexFileWatch(double wakeAfterQuietSeconds = 0.0) : IDisposable
{
    private readonly object gate = new();
    private FileSystemWatcher? watcher;
    private Timer? settledWake;
    private long changedAt;

    /// <summary>
    /// Watches <paramref name="filter"/> in <paramref name="folder"/> from now on, what was watched before let go of. The
    /// reason it couldn't, null when it could.
    /// </summary>
    public string? Watch(string folder, string filter, NotifyFilters notify, bool deletes = false)
    {
        Stop();
        try
        {
            var made = new FileSystemWatcher(folder, filter) { NotifyFilter = notify };
            made.Changed += Touched;
            made.Created += Touched;
            made.Renamed += Touched;
            made.Error += Failed;
            if (deletes)
                made.Deleted += Touched;
            lock (gate)
            {
                watcher = made;
                if (wakeAfterQuietSeconds > 0.0)
                    settledWake = new Timer(WakeWhenSettled, made, Timeout.Infinite, Timeout.Infinite);
                made.EnableRaisingEvents = true;
            }
            return null;
        }
        catch (Exception e)
        {
            Stop();
            return e.Message;
        }
    }

    /// <summary>Nothing watched, and a change heard and not taken in forgotten.</summary>
    public void Stop()
    {
        FileSystemWatcher? stoppedWatcher;
        Timer? stoppedWake;
        lock (gate)
        {
            stoppedWatcher = watcher;
            watcher = null;
            stoppedWake = settledWake;
            settledWake = null;
            Interlocked.Exchange(ref changedAt, 0);
        }
        stoppedWake?.Dispose();
        stoppedWatcher?.Dispose();
    }

    public void Dispose() => Stop();

    /// <summary>
    /// Whether a change from outside has settled for <paramref name="seconds"/> and is to be taken in now, once. Every
    /// tick on the editor's thread; while one is still settling the frames go on so it's looked at again.
    /// </summary>
    public bool TakeSettled(double seconds)
    {
        long touched = Interlocked.Read(ref changedAt);
        if (touched == 0)
            return false;

        double remaining = seconds - Stopwatch.GetElapsedTime(touched).TotalSeconds;
        if (remaining > 0.0)
        {
            Horizon.Engine.GameEngine.Instance?.WindowManager.RequestTickIn(remaining);
            return false;
        }

        // A new write may have arrived while the previous burst was being checked.
        if (Interlocked.CompareExchange(ref changedAt, 0, touched) == touched)
            return true;

        long newer = Interlocked.Read(ref changedAt);
        if (newer != 0)
        {
            double next = Math.Max(0.001, seconds - Stopwatch.GetElapsedTime(newer).TotalSeconds);
            Horizon.Engine.GameEngine.Instance?.WindowManager.RequestTickIn(next);
        }
        return false;
    }

    // On a thread of the pool, noted for the editor's thread to take in once the burst settles.
    private void Touched(object sender, FileSystemEventArgs e) => RecordChange(sender);

    private void Failed(object sender, ErrorEventArgs e) => RecordChange(sender);

    private void RecordChange(object sender)
    {
        lock (gate)
        {
            if (!ReferenceEquals(sender, watcher))
                return;

            Interlocked.Exchange(ref changedAt, Stopwatch.GetTimestamp());
            if (settledWake is not null)
                ScheduleWake(wakeAfterQuietSeconds);
            else
                Horizon.Engine.GameEngine.Instance?.WindowManager.Wake();
        }
    }

    private void ScheduleWake(double remainingSeconds) =>
        settledWake!.Change(Math.Max(1, (int)Math.Ceiling(remainingSeconds * 1000.0)), Timeout.Infinite);

    // A dormant window ignores tick deadlines. Wake it once the file is ready to read.
    private void WakeWhenSettled(object? watched)
    {
        lock (gate)
        {
            if (!ReferenceEquals(watched, watcher))
                return;

            long touched = Interlocked.Read(ref changedAt);
            if (touched == 0)
                return;

            double remaining = wakeAfterQuietSeconds - Stopwatch.GetElapsedTime(touched).TotalSeconds;
            if (remaining > 0.0)
                ScheduleWake(remaining);
            else
                Horizon.Engine.GameEngine.Instance?.WindowManager.Wake();
        }
    }
}
