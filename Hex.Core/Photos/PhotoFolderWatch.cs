using System.Collections.Concurrent;

namespace Hex.Core.Photos;

/// <summary>
/// The folder of the pictures watched, so one saved into it shows up in the list and one deleted (in Explorer, by another
/// program) goes from it. The watcher's events come on its own threads and wait in a queue for the simulation thread,
/// which takes them with <see cref="Apply"/>. A watcher that loses events (its buffer overflows on a big copy) asks for
/// the folder to be read again whole. Nothing is watched until <see cref="Start"/>, and <see cref="Dispose"/> lets go of it.
/// </summary>
internal sealed class PhotoFolderWatch : IDisposable
{
    private readonly ConcurrentQueue<Change> changes = new();
    private FileSystemWatcher? watcher;
    private volatile bool rescan;

    /// <summary>What happened to one file, From set for a rename.</summary>
    internal readonly record struct Change(WatcherChangeTypes Kind, string Path, string? From = null);

    /// <summary>Told on the watcher's thread that something changed, to wake the simulation thread.</summary>
    public Action? Changed { get; set; }

    /// <summary>The folder watched, null for none.</summary>
    public string? Folder { get; private set; }

    /// <summary>Watches a folder in place of whatever was watched, false when it can't be (it's gone, or no rights).</summary>
    public bool Start(string folder)
    {
        Stop();
        try
        {
            var made = new FileSystemWatcher(folder)
            {
                IncludeSubdirectories = false,
                NotifyFilter = NotifyFilters.FileName | NotifyFilters.LastWrite | NotifyFilters.Size,
                InternalBufferSize = 64 * 1024
            };
            made.Created += (_, e) => Note(new Change(WatcherChangeTypes.Created, e.FullPath));
            made.Deleted += (_, e) => Note(new Change(WatcherChangeTypes.Deleted, e.FullPath));
            made.Changed += (_, e) => Note(new Change(WatcherChangeTypes.Changed, e.FullPath));
            made.Renamed += (_, e) => Note(new Change(WatcherChangeTypes.Renamed, e.FullPath, e.OldFullPath));
            made.Error += (_, _) =>
            {
                rescan = true;
                Changed?.Invoke();
            };
            made.EnableRaisingEvents = true;
            watcher = made;
            Folder = folder;
            return true;
        }
        catch (Exception e) when (e is IOException or ArgumentException or UnauthorizedAccessException or PlatformNotSupportedException)
        {
            return false;
        }
    }

    /// <summary>Stops watching and forgets what was waiting.</summary>
    public void Stop()
    {
        watcher?.Dispose();
        watcher = null;
        Folder = null;
        changes.Clear();
        rescan = false;
    }

    private void Note(Change change)
    {
        changes.Enqueue(change);
        Changed?.Invoke();
    }

    /// <summary>
    /// What happened since the last time, put to the list on the simulation thread. True when the list changed, or when a
    /// picture in it was written again (<paramref name="rewritten"/> has those, for their decodes to be thrown away).
    /// </summary>
    public bool Apply(PhotoFolder folder, List<string> rewritten)
    {
        bool changed = false;
        if (rescan)
        {
            rescan = false;
            changes.Clear();
            folder.Arrange(PhotoFolder.Scan(folder.Folder));
            return true;
        }

        while (changes.TryDequeue(out Change change))
            changed |= Apply(folder, change, rewritten);
        return changed;
    }

    /// <summary>One change put to the list, see <see cref="Apply(PhotoFolder, List{string})"/>.</summary>
    internal static bool Apply(PhotoFolder folder, in Change change, List<string> rewritten)
    {
        switch (change.Kind)
        {
            case WatcherChangeTypes.Created:
                return folder.Added(change.Path);
            case WatcherChangeTypes.Deleted:
                return folder.Removed(change.Path);
            case WatcherChangeTypes.Renamed when change.From is not null:
                return folder.Renamed(change.From, change.Path);
            case WatcherChangeTypes.Changed when folder.IndexOf(change.Path) >= 0:
                if (!rewritten.Contains(change.Path, PhotoFolder.PathComparer))
                    rewritten.Add(change.Path);
                return true;
            default:
                return false;
        }
    }

    public void Dispose() => Stop();
}
