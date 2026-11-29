using System.Collections.Concurrent;
using System.Numerics;

using Hex.Core;

using Horizon.Platform;
using Horizon.UI;
using Horizon.UI.Components;

namespace Hex.Dawn;

// macOS Finder-style color tags for workspace files and folders. Tags persist in HexWorkspace.FileTags, appear as
// zero-allocation status dots in the Explorer tree and open document tabs, sync two-way with macOS Finder xattrs
// off the simulation thread, and can filter the Explorer to tagged items.
internal sealed partial class DawnScene
{
    private const int FINDER_TAG_SCAN_LIMIT = 600;

    private HexFinderTag? explorerTagFilter;
    private readonly ConcurrentQueue<(string Path, HexFinderTag Tags)> finderTagSyncQueue = new();
    private int finderTagScanVersion;

    /// <summary>Active Finder tag filter on the Explorer tree, or null when all files are shown.</summary>
    internal HexFinderTag? ExplorerTagFilter => explorerTagFilter;

    private void BuildFinderTags()
    {
        explorer.TagsMenuOf = AddFinderTagsMenu;

        // Command Palette actions and Ctrl+Alt+1..7 / Ctrl+Alt+0 shortcuts.
        // Ctrl+Alt+1..5 are shared with the Merge Editor when a merge view is active.
        for (int i = 0; i < HexFinderTags.All.Length; i++)
        {
            HexFinderTag tag = HexFinderTags.All[i];
            string name = HexFinderTags.NameOf(tag);
            string shortcut = $"Ctrl+Alt+{i + 1}";
            MenuItem item = commands.Add(
                "File/path",
                $"Tag {name}",
                () => ToggleActiveFinderTag(tag),
                shortcut,
                "tag",
                UIKeyUse.BoundWhileTyping);
            item.PaletteOnly = true;
            item.IsEnabled = () => document.Merge is null && ActiveFinderTagTarget() is not null;

            if (i < 5)
                BindShared(shortcut, whileTyping: true, first: null);
        }

        MenuItem clear = commands.Add(
            "File/path",
            "Clear Tags",
            ClearActiveFinderTags,
            "Ctrl+Alt+0",
            "clear-all",
            UIKeyUse.BoundWhileTyping);
        clear.PaletteOnly = true;
        clear.IsEnabled = () => document.Merge is null && ActiveFinderTagTarget() is { } target && GetFinderTags(target) != HexFinderTag.None;

        MenuItem filter = commands.Add(
            "View/sides",
            "Filter Explorer by Tag",
            ShowExplorerTagFilterPicker,
            icon: "filter");
        filter.PaletteOnly = true;
    }

    /// <summary>Returns the Finder color tags attached to <paramref name="path"/>.</summary>
    internal HexFinderTag GetFinderTags(string? path)
    {
        if (string.IsNullOrWhiteSpace(path))
            return HexFinderTag.None;

        if (explorer.workspace.FileTags.TryGetValue(path, out HexFinderTag direct))
            return direct;

        string normalized = NormalizeTagPath(path);
        return !string.Equals(normalized, path, StringComparison.Ordinal)
            && explorer.workspace.FileTags.TryGetValue(normalized, out HexFinderTag full)
            ? full
            : HexFinderTag.None;
    }

    /// <summary>Toggles a single Finder tag on <paramref name="path"/>, triggers subtle alignment haptics, and persists the workspace.</summary>
    internal void ToggleFinderTag(string path, HexFinderTag tag)
    {
        if (string.IsNullOrWhiteSpace(path) || tag == HexFinderTag.None)
            return;

        HexFinderTag current = GetFinderTags(path);
        SetFinderTags(path, HexFinderTags.Toggle(current, tag));
    }

    /// <summary>Replaces the Finder tag bitmask on <paramref name="path"/> and refreshes the Explorer and tabs.</summary>
    internal void SetFinderTags(string path, HexFinderTag tags)
    {
        if (string.IsNullOrWhiteSpace(path))
            return;

        string key = NormalizeTagPath(path);
        if (tags == HexFinderTag.None)
            explorer.workspace.FileTags.Remove(key);
        else
            explorer.workspace.FileTags[key] = tags;

        PlatformHaptics.Perform(HapticPattern.Alignment);
        treeDirty = tabsDirty = true;
        explorer.KeepWorkspace();

        if (OperatingSystem.IsMacOS() && !options.SelfTest)
            OffThread("syncing Finder tags", () => HexFinderTagsMac.TryWriteTags(key, tags));
    }

    /// <summary>
    /// Schedules a non-blocking background scan of workspace roots to import native macOS Finder color tags.
    /// Safe no-op off macOS and during self-tests.
    /// </summary>
    internal void ScheduleFinderTagSync()
    {
        if (!OperatingSystem.IsMacOS() || options.SelfTest)
            return;

        IReadOnlyList<string> roots = explorer.workspace.Folders;
        if (roots.Count == 0)
            return;

        string[] snapshot = [.. roots];
        int scanId = Interlocked.Increment(ref finderTagScanVersion);

        OffThread("reading macOS Finder tags", () =>
        {
            int scanned = 0;
            bool foundAny = false;
            var enumOptions = new EnumerationOptions
            {
                IgnoreInaccessible = true,
                RecurseSubdirectories = true,
                AttributesToSkip = FileAttributes.ReparsePoint
            };

            for (int i = 0; i < snapshot.Length && scanned < FINDER_TAG_SCAN_LIMIT; i++)
            {
                if (Volatile.Read(ref finderTagScanVersion) != scanId)
                    return;

                string root = snapshot[i];
                if (!Directory.Exists(root))
                    continue;

                if (HexFinderTagsMac.TryReadTags(root, out HexFinderTag rootTags) && rootTags != HexFinderTag.None)
                {
                    finderTagSyncQueue.Enqueue((NormalizeTagPath(root), rootTags));
                    foundAny = true;
                }

                try
                {
                    foreach (string entry in Directory.EnumerateFileSystemEntries(root, "*", enumOptions))
                    {
                        if (Volatile.Read(ref finderTagScanVersion) != scanId || ++scanned > FINDER_TAG_SCAN_LIMIT)
                            break;

                        // Skip common heavy build/VCS directories.
                        if (entry.Contains("/.git/", StringComparison.Ordinal)
                            || entry.Contains("/bin/", StringComparison.Ordinal)
                            || entry.Contains("/obj/", StringComparison.Ordinal)
                            || entry.Contains("/node_modules/", StringComparison.Ordinal))
                        {
                            continue;
                        }

                        if (HexFinderTagsMac.TryReadTags(entry, out HexFinderTag nativeTags) && nativeTags != HexFinderTag.None)
                        {
                            finderTagSyncQueue.Enqueue((NormalizeTagPath(entry), nativeTags));
                            foundAny = true;
                        }
                    }
                }
                catch (Exception)
                {
                    // Inaccessible or transient workspace folders are skipped cleanly.
                }
            }

            if (foundAny)
                Engine.WindowManager?.Wake();
        });
    }

    /// <summary>Drains native Finder tag reads discovered in the background onto the simulation thread with zero idle allocations.</summary>
    internal void DrainFinderTagSync()
    {
        if (finderTagSyncQueue.IsEmpty)
            return;

        bool changed = false;
        while (finderTagSyncQueue.TryDequeue(out var item))
        {
            if (item.Tags == HexFinderTag.None)
                continue;

            HexFinderTag existing = GetFinderTags(item.Path);
            HexFinderTag merged = existing | item.Tags;
            if (merged != existing)
            {
                explorer.workspace.FileTags[item.Path] = merged;
                changed = true;
            }
        }

        if (changed)
            treeDirty = tabsDirty = true;
    }

    /// <summary>Removes all Finder color tags from <paramref name="path"/>.</summary>
    internal void ClearFinderTags(string path) => SetFinderTags(path, HexFinderTag.None);

    /// <summary>Filters the Explorer tree to files and folders carrying <paramref name="filter"/>, or clears the filter when null.</summary>
    internal void SetExplorerTagFilter(HexFinderTag? filter)
    {
        HexFinderTag? next = filter is { } value && value != HexFinderTag.None ? value : null;
        if (explorerTagFilter == next)
            return;

        explorerTagFilter = next;
        treeDirty = true;
        if (next is { } active)
            Say($"Explorer filtered by {HexFinderTags.NameOf(active)} tag.");
        else
            Say("Explorer tag filter cleared.");
    }

    /// <summary>Returns the status dots for an Explorer row (Finder tags merged with live Link presence) with zero allocations when idle.</summary>
    internal IReadOnlyList<Vector4>? ExplorerStatusDots(string path) =>
        HexFinderTags.MergeExplorerDots(linkExplorerPresence?.GetValueOrDefault(path), GetFinderTags(path));

    /// <summary>Whether an Explorer file or folder should remain visible under the active Finder tag filter.</summary>
    private bool MatchesExplorerTagFilter(string path, bool isFolder)
    {
        if (explorerTagFilter is not { } filter)
            return true;

        if ((GetFinderTags(path) & filter) != 0)
            return true;

        if (!isFolder)
            return false;

        foreach (var (taggedPath, tags) in explorer.workspace.FileTags)
        {
            if ((tags & filter) != 0 && PlatformPaths.IsUnder(taggedPath, path))
                return true;
        }

        return false;
    }

    /// <summary>Whether a folder has any descendant matching the active Finder tag filter so filtered folders auto-expand cleanly.</summary>
    private bool FolderHasFilteredTaggedDescendant(string folder)
    {
        if (explorerTagFilter is not { } filter)
            return false;

        foreach (var (taggedPath, tags) in explorer.workspace.FileTags)
        {
            if ((tags & filter) != 0 && PlatformPaths.IsUnder(taggedPath, folder) && !PlatformPaths.Same(taggedPath, folder))
                return true;
        }

        return false;
    }

    private void AddFinderTagsMenu(Menu menu, string path)
    {
        menu.AddSeparator();
        Menu tagsMenu = menu.AddMenu("Tags", "tag");
        HexFinderTag current = GetFinderTags(path);

        foreach (HexFinderTag tag in HexFinderTags.All)
        {
            HexFinderTag picked = tag;
            bool active = (current & picked) != 0;
            string name = HexFinderTags.NameOf(picked);
            string label = active ? $"[x] {name}" : name;
            MenuItem item = tagsMenu.Add(label, () => ToggleFinderTag(path, picked), icon: "circle-filled", iconColor: HexFinderTags.ColorOf(picked));
            item.IsChecked = () => (GetFinderTags(path) & picked) != 0;
        }

        tagsMenu.AddSeparator();
        tagsMenu.Add("Clear Tags", () => ClearFinderTags(path), icon: "clear-all").IsEnabled = () => GetFinderTags(path) != HexFinderTag.None;
    }

    private void ToggleActiveFinderTag(HexFinderTag tag)
    {
        if (ActiveFinderTagTarget() is { } target)
            ToggleFinderTag(target, tag);
    }

    private void ClearActiveFinderTags()
    {
        if (ActiveFinderTagTarget() is { } target)
            ClearFinderTags(target);
    }

    private string? ActiveFinderTagTarget()
    {
        if (Side == HexSide.Explorer && sideTree.Selected is { } selected
            && !solutionHeads.ContainsKey(selected) && selected.Tooltip is { Length: > 0 } treePath)
        {
            return treePath;
        }

        return document?.Path is { Length: > 0 } docPath ? docPath : null;
    }

    private void ShowExplorerTagFilterPicker()
    {
        var choices = new List<UIChoice>(HexFinderTags.All.Length + 1)
        {
            new("All Files (Clear Tag Filter)", () => SetExplorerTagFilter(null))
            {
                Detail = explorerTagFilter is null ? "Active" : "Show all workspace files",
                Icon = "clear-all"
            }
        };

        foreach (HexFinderTag tag in HexFinderTags.All)
        {
            HexFinderTag picked = tag;
            int count = CountTaggedFiles(picked);
            string name = HexFinderTags.NameOf(picked);
            choices.Add(new UIChoice(name, () =>
            {
                ShowSide(HexSide.Explorer);
                SetExplorerTagFilter(picked);
            })
            {
                Detail = explorerTagFilter == picked ? $"{count} tagged · Active" : $"{count} tagged",
                Icon = "circle-filled",
                IconColor = HexFinderTags.ColorOf(picked)
            });
        }

        ChooseFrom("Filter Explorer by Tag", string.Empty, choices);
    }

    private int CountTaggedFiles(HexFinderTag tag)
    {
        int count = 0;
        foreach (HexFinderTag value in explorer.workspace.FileTags.Values)
        {
            if ((value & tag) != 0)
                count++;
        }
        return count;
    }

    private static string NormalizeTagPath(string path)
    {
        try
        {
            return Path.TrimEndingDirectorySeparator(Path.GetFullPath(path));
        }
        catch (Exception)
        {
            return path;
        }
    }
}
