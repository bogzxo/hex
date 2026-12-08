using System.Collections.Concurrent;

namespace Hex.Dawn;

/// <summary>
/// Watches the files that are open for being written by something else, the game saving its options, git, Syncthing
/// bringing an edit over from another machine. A watcher a folder with an open file in it, the files it says changed
/// kept until they've been left alone a moment (a write comes as a few events, and an editor's save as a delete and a
/// rename), then handed over on the editor's thread. Nothing is polled.
/// </summary>
internal sealed class HexDiskWatch : IDisposable
{
    // How long a file has to be left alone after it changed before it's read
    private const long SETTLE_MS = 250;

    private readonly Dictionary<string, (FileSystemWatcher Watcher, FileSystemEventHandler Changed, RenamedEventHandler Renamed, ErrorEventHandler Error)> watchers = new(PlatformPaths.Comparer);
    private readonly HashSet<string> watched = new(PlatformPaths.Comparer);
    private readonly HashSet<string> targetFolders = new(PlatformPaths.Comparer);
    private readonly List<string> staleWatchers = [];

    // From the watchers' threads
    private readonly ConcurrentQueue<string> changed = new();
    private readonly ConcurrentQueue<string> faultedFolders = new();
    private int pendingWake;
    private volatile bool disposed;

    // On the editor's thread, a file and when it last changed
    private readonly Dictionary<string, long> waiting = new(PlatformPaths.Comparer);
    private readonly List<string> settled = [];

    /// <summary>Called on a watcher thread when queued changes transition from empty so the editor wakes promptly.</summary>
    public Action? Woken { get; set; }

    /// <summary>The files to watch, the open ones with a file. The folders that have none of them any more stop being watched.</summary>
    public void Watch(IEnumerable<string> files)
    {
        if (disposed)
            return;

        watched.Clear();
        if (files is IReadOnlyList<string> list)
        {
            for (int i = 0; i < list.Count; i++)
                watched.Add(Path.GetFullPath(list[i]));
        }
        else
        {
            foreach (string file in files)
                watched.Add(Path.GetFullPath(file));
        }

        targetFolders.Clear();
        foreach (string file in watched)
        {
            if (Path.GetDirectoryName(file) is { } folder && Directory.Exists(folder))
                targetFolders.Add(folder);
        }

        staleWatchers.Clear();
        foreach (string folder in watchers.Keys)
        {
            if (!targetFolders.Contains(folder))
                staleWatchers.Add(folder);
        }

        for (int i = 0; i < staleWatchers.Count; i++)
        {
            string gone = staleWatchers[i];
            if (watchers.Remove(gone, out var entry))
                StopWatcher(entry);
        }

        foreach (string folder in targetFolders)
        {
            if (!watchers.ContainsKey(folder))
                CreateWatcher(folder);
        }
    }

    private void CreateWatcher(string folder)
    {
        try
        {
            var watcher = new FileSystemWatcher(folder)
            {
                IncludeSubdirectories = false,
                NotifyFilter = NotifyFilters.LastWrite | NotifyFilters.FileName | NotifyFilters.Size
            };
            FileSystemEventHandler onChanged = (_, e) => EnqueueChanged(e.FullPath);
            RenamedEventHandler onRenamed = (_, e) =>
            {
                EnqueueChanged(e.OldFullPath);
                EnqueueChanged(e.FullPath);
            };
            ErrorEventHandler onError = (_, _) => OnWatcherError(folder);
            watcher.Changed += onChanged;
            watcher.Created += onChanged;
            watcher.Deleted += onChanged;
            watcher.Renamed += onRenamed;
            watcher.Error += onError;
            watcher.EnableRaisingEvents = true;
            watchers[folder] = (watcher, onChanged, onRenamed, onError);
        }
        catch (Exception)
        {
            // a folder that can't be watched is checked when the file is saved, see DawnScene.SaveTo
        }
    }

    private static void StopWatcher((FileSystemWatcher Watcher, FileSystemEventHandler Changed, RenamedEventHandler Renamed, ErrorEventHandler Error) entry)
    {
        entry.Watcher.EnableRaisingEvents = false;
        entry.Watcher.Changed -= entry.Changed;
        entry.Watcher.Created -= entry.Changed;
        entry.Watcher.Deleted -= entry.Changed;
        entry.Watcher.Renamed -= entry.Renamed;
        entry.Watcher.Error -= entry.Error;
        entry.Watcher.Dispose();
    }

    internal void EnqueueChanged(string path)
    {
        if (disposed || string.IsNullOrEmpty(path))
            return;

        changed.Enqueue(path);
        if (Interlocked.Exchange(ref pendingWake, 1) == 0)
            Woken?.Invoke();
    }

    internal void OnWatcherError(string folder)
    {
        if (disposed || string.IsNullOrEmpty(folder))
            return;

        faultedFolders.Enqueue(folder);
        if (Interlocked.Exchange(ref pendingWake, 1) == 0)
            Woken?.Invoke();
    }

    /// <summary>
    /// The watched files that changed and have been left alone long enough to read, none most ticks. The list is the
    /// watch's own and good until the next call. On the editor's thread.
    /// </summary>
    public IReadOnlyList<string> Settled()
    {
        settled.Clear();
        if (disposed)
            return settled;

        RecoverFaultedWatchers();
        if (changed.IsEmpty && waiting.Count == 0)
        {
            Interlocked.Exchange(ref pendingWake, 0);
            if (changed.IsEmpty)
                return settled;
        }

        Interlocked.Exchange(ref pendingWake, 0);
        long now = Environment.TickCount64;
        while (changed.TryDequeue(out string? path))
        {
            if (watched.Contains(path))
                waiting[path] = now;
        }

        foreach (var (path, at) in waiting)
        {
            if (now - at >= SETTLE_MS)
                settled.Add(path);
        }

        foreach (string path in settled)
            waiting.Remove(path);
        return settled;
    }

    private void RecoverFaultedWatchers()
    {
        while (faultedFolders.TryDequeue(out string? folder))
        {
            if (watchers.Remove(folder, out var broken))
                StopWatcher(broken);
            if (!targetFolders.Contains(folder) || !Directory.Exists(folder))
                continue;

            CreateWatcher(folder);
            long now = Environment.TickCount64;
            foreach (string file in watched)
            {
                if (Path.GetDirectoryName(file) is { } dir && dir.Equals(folder, PlatformPaths.Comparison))
                    waiting[file] = now;
            }
        }
    }

    /// <summary>A file that couldn't be read yet (somebody still writing it) is looked at again a moment later.</summary>
    public void Again(string path)
    {
        if (!disposed)
            waiting[path] = Environment.TickCount64;
    }

    /// <summary>Seconds until the earliest pending file finishes settling, or false when nothing is waiting.</summary>
    public bool TryNextSettleSeconds(out float seconds)
    {
        if (disposed || waiting.Count == 0)
        {
            seconds = 0.0f;
            return false;
        }

        long now = Environment.TickCount64;
        long minRemaining = SETTLE_MS;
        foreach (long at in waiting.Values)
        {
            long remaining = SETTLE_MS - (now - at);
            if (remaining < minRemaining)
                minRemaining = remaining;
        }

        seconds = MathF.Max(0.01f, minRemaining / 1000.0f);
        return true;
    }

    public void Dispose()
    {
        if (disposed)
            return;

        disposed = true;
        Woken = null;
        foreach (var entry in watchers.Values)
            StopWatcher(entry);
        watchers.Clear();
        watched.Clear();
        targetFolders.Clear();
        staleWatchers.Clear();
        waiting.Clear();
        settled.Clear();
        changed.Clear();
        faultedFolders.Clear();
        Interlocked.Exchange(ref pendingWake, 0);
    }
}
