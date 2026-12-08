using System.Collections.Concurrent;

using Horizon.UI.Scripting;

namespace Hex.Dawn;

/// <summary>
/// What is in the folders the explorer shows, read once a folder and kept until a watcher on the folders of the
/// workspace says something in one changed. The explorer read the disk every time it was put together, which was every
/// time anything was selected.
/// </summary>
internal sealed class HexFolders : IDisposable
{
    private readonly Dictionary<string, (string[] Folders, string[] Files)> read = new(PlatformPaths.Comparer);
    private readonly Dictionary<string, FileSystemWatcher> watchers = new(PlatformPaths.Comparer);
    private readonly HashSet<string> wantedRoots = new(PlatformPaths.Comparer);
    private readonly List<string> staleWatchers = [];

    // The folders something changed in, from the watchers' threads, let go of on the editor's
    private readonly ConcurrentQueue<string> changed = new();

    // What happened to files, for the language servers (DawnScene.Linting), the most kept between two looks at them
    private readonly ConcurrentQueue<(string Path, LanguageServerFileChange Change)> files = new();
    private const int MOST_FILE_CHANGES = 2000;

    /// <summary>Called on a watcher thread when queued folder or file changes transition from empty.</summary>
    public Action? Woken { get; set; }

    /// <summary>The folders inside of a folder and its files, sorted by name, nothing for one that can't be read.</summary>
    public (string[] Folders, string[] Files) In(string folder)
    {
        if (read.TryGetValue(folder, out var known))
            return known;

        try
        {
            known = (
                [.. Directory.GetDirectories(folder).Order(StringComparer.OrdinalIgnoreCase)],
                [.. Directory.GetFiles(folder).Order(StringComparer.OrdinalIgnoreCase)]);
        }
        catch (Exception)
        {
            known = ([], []);
        }

        read[folder] = known;
        return known;
    }

    /// <summary>Watches the folders of a workspace (and only them, the ones taken out of it stop being watched).</summary>
    public void Watch(IEnumerable<string> roots)
    {
        wantedRoots.Clear();
        foreach (string root in roots)
            wantedRoots.Add(Path.GetFullPath(root));

        staleWatchers.Clear();
        foreach (string root in watchers.Keys)
        {
            if (!wantedRoots.Contains(root))
                staleWatchers.Add(root);
        }

        for (int i = 0; i < staleWatchers.Count; i++)
        {
            string gone = staleWatchers[i];
            watchers[gone].Dispose();
            watchers.Remove(gone);
        }

        foreach (string root in wantedRoots)
        {
            if (watchers.ContainsKey(root) || !Directory.Exists(root))
                continue;

            try
            {
                var watcher = new FileSystemWatcher(root)
                {
                    IncludeSubdirectories = true,
                    NotifyFilter = NotifyFilters.FileName | NotifyFilters.DirectoryName | NotifyFilters.LastWrite,

                    // The most Windows allows, a build writes its bin and obj folders all at once and the 8 KB it comes
                    // with ran over, a restore's assets among what was lost
                    InternalBufferSize = 64 * 1024
                };
                watcher.Created += (_, e) =>
                {
                    Changed(e.FullPath);
                    FileChanged(root, e.FullPath, LanguageServerFileChange.Created);
                };
                watcher.Deleted += (_, e) =>
                {
                    Changed(e.FullPath);
                    FileChanged(root, e.FullPath, LanguageServerFileChange.Deleted);
                };
                watcher.Renamed += (_, e) =>
                {
                    Changed(e.OldFullPath);
                    Changed(e.FullPath);
                    FileChanged(root, e.OldFullPath, LanguageServerFileChange.Deleted);
                    FileChanged(root, e.FullPath, LanguageServerFileChange.Created);
                };

                // What's in a file changing changes nothing the explorer shows, only what a server knows
                watcher.Changed += (_, e) => FileChanged(root, e.FullPath, LanguageServerFileChange.Changed);

                // Too much at once (a build, a checkout), it says nothing about what, so everything is read again
                watcher.Error += (_, _) => EnqueueChanged(string.Empty);
                watcher.EnableRaisingEvents = true;
                watchers[root] = watcher;
            }
            catch (Exception)
            {
                // A folder that can't be watched is read again when the explorer is told to, F5 on it
            }
        }
    }

    private void FileChanged(string root, string path, LanguageServerFileChange change)
    {
        if (files.Count >= MOST_FILE_CHANGES)
            return;

        // Anything in a folder files_exclude or search_exclude leaves out (a build's, git's, node_modules) changes all
        // the time and means nothing to a server. Except a project's assets in obj, written as its packages are
        // restored, which has a server that loads projects start again (HexLanguages.Restore)
        if (!IsAssets(path) && HexSearch.Excluded().InSkippedFolder(HexExcludes.Relative(root, path)))
            return;

        // A folder's own writes (its time changing) are nothing
        if (change == LanguageServerFileChange.Changed && Directory.Exists(path))
            return;

        bool wake = files.IsEmpty;
        files.Enqueue((path, change));
        if (wake)
            Woken?.Invoke();
    }

    // Whether a file is a project's assets, what a restore writes in its obj folder
    private static bool IsAssets(string path) => Path.GetFileName(path).Equals(HexLanguages.ASSETS, StringComparison.OrdinalIgnoreCase);

    /// <summary>What happened to files since the last time this was asked, each file once with what happened last. On the editor's thread.</summary>
    public IReadOnlyList<(string Path, LanguageServerFileChange Change)> TakeFileChanges()
    {
        // Asked every tick, nothing made when nothing happened
        if (files.IsEmpty)
            return [];

        var latest = new Dictionary<string, LanguageServerFileChange>(PlatformPaths.Comparer);
        while (files.TryDequeue(out var file))
        {
            // Made and written to before anybody looked is made
            latest[file.Path] = file.Change == LanguageServerFileChange.Changed && latest.TryGetValue(file.Path, out var before) && before == LanguageServerFileChange.Created
                ? LanguageServerFileChange.Created
                : file.Change;
        }

        return [.. latest.Select(pair => (pair.Key, pair.Value))];
    }

    private void Changed(string path)
    {
        if (Path.GetDirectoryName(path) is { } folder)
            EnqueueChanged(folder);
    }

    private void EnqueueChanged(string folder)
    {
        bool wake = changed.IsEmpty;
        changed.Enqueue(folder);
        if (wake)
            Woken?.Invoke();
    }

    /// <summary>
    /// Lets go of what was read of the folders the watchers said changed. Any is whether anything changed at all, Read
    /// whether a folder that had been read did (or the watchers lost count), the explorer is put together again then.
    /// What it shows is all read through here, so a change in a folder nobody read changes nothing it shows. A build writing
    /// into bin and obj, or an agent into its scratch folder, put the whole explorer together again every tick it wrote.
    /// On the editor's thread.
    /// </summary>
    public (bool Any, bool Read) TakeChanges()
    {
        bool any = false, wasRead = false;
        while (changed.TryDequeue(out string? folder))
        {
            any = true;
            if (folder.Length == 0)
            {
                read.Clear();
                wasRead = true;
            }
            else
            {
                wasRead |= read.Remove(folder);
            }
        }

        return (any, wasRead);
    }

    /// <summary>Forgets everything that was read, the next look reads the disk again.</summary>
    public void Forget() => read.Clear();

    public void Dispose()
    {
        foreach (var watcher in watchers.Values)
            watcher.Dispose();
        watchers.Clear();
    }
}
