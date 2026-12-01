namespace Hex.Core.Photos;

/// <summary>
/// The pictures of one folder in the order Explorer lists them, and which of them is shown. Walking stops at either end
/// (a step past it says false, for the viewer's nudge), files coming and going keep the one shown where it is, and what to
/// decode ahead is the next ones in the way the person is going, then the ones behind. Simulation thread only.
/// </summary>
internal sealed class PhotoFolder
{
    private readonly List<string> files = [];
    private readonly Func<string, bool> isPhoto;
    private readonly StringComparer paths;

    /// <summary>The folder, the one the first picture is in.</summary>
    public string Folder { get; }

    /// <summary>Every picture of the folder in order, full paths.</summary>
    public IReadOnlyList<string> Files => files;

    /// <summary>Which is shown, -1 for none (an empty folder, or the one shown went with nothing left).</summary>
    public int Index { get; private set; } = -1;

    /// <summary>The picture shown, null for none.</summary>
    public string? Current => Index >= 0 && Index < files.Count ? files[Index] : null;

    /// <summary>How many pictures there are.</summary>
    public int Count => files.Count;

    /// <summary>The last way it was walked, 1 forward and -1 back, which way to decode ahead first.</summary>
    public int Heading { get; private set; } = 1;

    /// <param name="folder">The folder the pictures are in.</param>
    /// <param name="isPhoto">Which files are pictures, <see cref="PhotoKinds.IsPhoto"/> usually.</param>
    /// <param name="paths">How two paths are told apart, without case on Windows and a Mac.</param>
    public PhotoFolder(string folder, Func<string, bool>? isPhoto = null, StringComparer? paths = null)
    {
        Folder = folder;
        this.isPhoto = isPhoto ?? PhotoKinds.IsPhoto;
        this.paths = paths ?? PathComparer;
    }

    /// <summary>How paths compare on this system, Windows' and a Mac's names have no case.</summary>
    public static StringComparer PathComparer { get; } =
        OperatingSystem.IsWindows() || OperatingSystem.IsMacOS() ? StringComparer.OrdinalIgnoreCase : StringComparer.Ordinal;

    /// <summary>The folder a picture is in, read from the disk, with that picture shown.</summary>
    public static PhotoFolder Of(string picture)
    {
        string full = Path.GetFullPath(picture);
        var folder = new PhotoFolder(Path.GetDirectoryName(full) ?? full);
        folder.Arrange(Scan(folder.Folder), full);
        return folder;
    }

    /// <summary>
    /// The files of a folder Explorer shows by default, hidden and system ones left out, nothing for a folder that can't
    /// be read. Off the simulation thread for a big folder, it's the disk.
    /// </summary>
    public static List<string> Scan(string folder)
    {
        List<string> found = [];
        try
        {
            var options = new EnumerationOptions
            {
                IgnoreInaccessible = true,
                AttributesToSkip = FileAttributes.Hidden | FileAttributes.System | FileAttributes.Directory,
                RecurseSubdirectories = false
            };
            found.AddRange(Directory.EnumerateFiles(folder, "*", options));
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or System.Security.SecurityException)
        {
        }
        return found;
    }

    /// <summary>
    /// The list made anew out of these files, the pictures among them in order, and <paramref name="show"/> the one
    /// shown (the same one as before when it's null and still there). A picture asked for that isn't among them (a file
    /// the scan didn't see, hidden or just made) is put in its place in the order.
    /// </summary>
    public void Arrange(IEnumerable<string> candidates, string? show = null)
    {
        string? keep = show ?? Current;
        int was = Index;
        files.Clear();
        var seen = new HashSet<string>(paths);
        foreach (string file in candidates)
            if (isPhoto(file) && seen.Add(file))
                files.Add(file);
        if (show is not null && seen.Add(show))
            files.Add(show);
        files.Sort(PhotoOrder.ComparePaths);
        Index = keep is null ? -1 : IndexOf(keep);
        // The one shown went from the disk meanwhile, the one now in its place is shown
        if (Index < 0 && files.Count > 0)
            Index = Math.Clamp(was, 0, files.Count - 1);
    }

    /// <summary>Where a path is in the list, -1 when it isn't.</summary>
    public int IndexOf(string path)
    {
        for (int i = 0; i < files.Count; i++)
            if (paths.Equals(files[i], path))
                return i;
        return -1;
    }

    /// <summary>Shows the picture at an index, false when there's none there or it is the one shown.</summary>
    public bool Go(int index)
    {
        if (index < 0 || index >= files.Count || index == Index)
            return false;
        Heading = index > Index ? 1 : -1;
        Index = index;
        return true;
    }

    /// <summary>
    /// Walks by so many pictures, forward for more than none. False at the end it was going to, nothing moved: there is
    /// no going round from the last picture to the first. A step of several stops at the end rather than not going.
    /// </summary>
    public bool Step(int by)
    {
        if (by == 0 || files.Count == 0)
            return false;
        int to = Math.Clamp(Index + by, 0, files.Count - 1);
        if (to == Index)
        {
            Heading = by > 0 ? 1 : -1;
            return false;
        }
        Heading = by > 0 ? 1 : -1;
        Index = to;
        return true;
    }

    /// <summary>The first picture, false when it's shown already.</summary>
    public bool First() => Go(0);

    /// <summary>The last picture, false when it's shown already.</summary>
    public bool Last() => Go(files.Count - 1);

    /// <summary>A picture that came into the folder, in its place. False for one that's not a picture or there already.</summary>
    public bool Added(string path)
    {
        if (!isPhoto(path) || IndexOf(path) >= 0)
            return false;
        string? current = Current;
        int at = files.BinarySearch(path, Comparer<string>.Create(PhotoOrder.ComparePaths));
        files.Insert(at < 0 ? ~at : at, path);
        Index = current is null ? 0 : IndexOf(current);
        return true;
    }

    /// <summary>
    /// A picture that went. When it was the one shown, the one after it is shown now (the one before for the last), the way
    /// Explorer's viewer goes on after a delete. False when it wasn't in the list.
    /// </summary>
    public bool Removed(string path)
    {
        int at = IndexOf(path);
        if (at < 0)
            return false;
        files.RemoveAt(at);
        if (files.Count == 0)
            Index = -1;
        else if (at < Index)
            Index--;
        else if (at == Index)
            Index = Math.Min(at, files.Count - 1);
        return true;
    }

    /// <summary>
    /// A picture renamed, put in its new place and still shown when it was. A name that's no picture any more goes, a
    /// file renamed into a picture comes. False when nothing in the list changed.
    /// </summary>
    public bool Renamed(string from, string to)
    {
        bool shown = Current is { } current && paths.Equals(current, from);
        bool removed = Removed(from);
        bool added = Added(to);
        if (shown && added)
            Index = IndexOf(to);
        return removed || added;
    }

    /// <summary>
    /// Which pictures to have decoded beside the one shown, nearest first and the way the walk is heading before the way
    /// back: with a heading forward and two each way, i+1, i-1, i+2, i-2. Never the one shown, never past either end.
    /// </summary>
    public IEnumerable<int> Around(int ahead, int behind)
    {
        if (Index < 0)
            yield break;
        int most = Math.Max(ahead, behind);
        for (int distance = 1; distance <= most; distance++)
        {
            int forward = Index + Heading * distance, back = Index - Heading * distance;
            if (distance <= ahead && forward >= 0 && forward < files.Count)
                yield return forward;
            if (distance <= behind && back >= 0 && back < files.Count)
                yield return back;
        }
    }

    /// <summary>"3 of 12", one based, for the info overlay, "0 of 0" for none.</summary>
    public (int Position, int Of) Place => (Index + 1, files.Count);
}
