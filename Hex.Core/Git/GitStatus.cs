namespace Hex.Core.Git;

/// <summary>What git thinks of a file, the strongest thing first when a folder takes the colour of what's in it.</summary>
internal enum GitChange
{
    None,
    Ignored,
    Untracked,
    Added,
    Renamed,
    Modified,
    Deleted,
    Conflicted
}

/// <summary>
/// What a row that isn't a plain file is, a submodule (another repository whose commit this one keeps) and what moved in
/// it, or a repository of its own inside this one that nobody added. None for a plain file.
/// </summary>
[Flags]
internal enum GitSubmodule
{
    None = 0,

    /// <summary>A submodule, its path is a folder and what changed is a commit of another repository.</summary>
    Module = 1,

    /// <summary>Its HEAD isn't on the commit this repository keeps for it, new commits in it or another one checked out.</summary>
    Commits = 2,

    /// <summary>Files git knows in it are changed.</summary>
    Modified = 4,

    /// <summary>It has files nobody added.</summary>
    Untracked = 8,

    /// <summary>A repository inside this one that nobody added, git lists it as one folder and looks no further.</summary>
    Nested = 16
}

/// <summary>A file's change, and whether it's staged (in the index, what the next commit takes) or only in the working tree.</summary>
/// <param name="Staged">Some of it is in the index.</param>
/// <param name="Unstaged">Some of it is still only in the working tree.</param>
/// <param name="From">Where a renamed file was, the full path, null for anything else.</param>
/// <param name="Submodule">What it is when it isn't a plain file, a submodule or a repository nobody added.</param>
internal readonly record struct GitFileState(GitChange Change, bool Staged, bool Unstaged, string? From = null, GitSubmodule Submodule = GitSubmodule.None)
{
    /// <summary>Whether it's a submodule or a repository inside this one, a folder of another repository and not a file.</summary>
    public bool IsRepository => Submodule != GitSubmodule.None;

    /// <summary>The letter VS Code puts next to a file, M, A, D, R, U, C (conflict) or I.</summary>
    public string Letter => Change switch
    {
        GitChange.Modified => "M",
        GitChange.Added => "A",
        GitChange.Deleted => "D",
        GitChange.Renamed => "R",
        GitChange.Untracked => "U",
        GitChange.Conflicted => "C",
        GitChange.Ignored => "I",
        _ => string.Empty
    };
}

/// <summary>
/// One look at a repository, its branch and how far it is from its upstream, and every file that isn't as it was
/// committed, by full path. Read out of <c>git status --porcelain=v2</c>, which is made for programs to read and stays
/// the same from one git to the next. Never changed once made, a new one replaces it whole.
/// </summary>
internal sealed partial class GitStatus
{
    /// <summary>The folder the repository is, where .git is.</summary>
    public required string Root { get; init; }

    /// <summary>The branch checked out, null when HEAD isn't on one (detached, a rebase going on).</summary>
    public string? Branch { get; init; }

    /// <summary>The commit HEAD is on, its full hash, null in a repository with nothing committed yet.</summary>
    public string? Commit { get; init; }

    /// <summary>The branch this one pushes to and pulls from, "origin/main", null when it has none.</summary>
    public string? Upstream { get; init; }

    /// <summary>How many commits this branch has that its upstream doesn't, and the other way round.</summary>
    public int Ahead { get; init; }

    public int Behind { get; init; }

    /// <summary>Every file that isn't as committed, by full path. Ignored files only when a whole folder isn't.</summary>
    public IReadOnlyDictionary<string, GitFileState> Files { get; init; } = System.Collections.ObjectModel.ReadOnlyDictionary<string, GitFileState>.Empty;

    // The folders git ignores as a whole (bin, obj), each with a separator on the end
    private string[] ignoredFolders = [];

    // What a folder looks like from the outside, the strongest change of anything in it
    private readonly Dictionary<string, GitChange> folders = new(PlatformPaths.Comparer);

    /// <summary>What git thinks of a file, None when it's as committed.</summary>
    public GitFileState StateOf(string path)
    {
        string full = Path.GetFullPath(path);
        if (Files.TryGetValue(full, out GitFileState state))
            return state;

        return ignoredFolders.Length > 0 && IsIgnored(full) ? new GitFileState(GitChange.Ignored, false, false) : default;
    }

    /// <summary>The colour a folder takes, the strongest change of anything under it (nothing for being ignored, that's its own).</summary>
    public GitChange FolderChange(string folder)
    {
        string full = Path.TrimEndingDirectorySeparator(Path.GetFullPath(folder));
        if (folders.TryGetValue(full, out GitChange change))
            return change;

        return ignoredFolders.Length > 0 && IsIgnoredFolder(full) ? GitChange.Ignored : GitChange.None;
    }

    private bool IsIgnored(string full)
    {
        foreach (string folder in ignoredFolders)
        {
            if (full.StartsWith(folder, PlatformPaths.Comparison))
                return true;
        }

        return false;
    }

    private bool IsIgnoredFolder(string fullWithoutTrailingSep)
    {
        ReadOnlySpan<char> fullSpan = fullWithoutTrailingSep.AsSpan();
        foreach (string folder in ignoredFolders)
        {
            // Each ignored folder ends with Path.DirectorySeparatorChar.
            if (fullSpan.Length >= folder.Length)
            {
                if (fullSpan.StartsWith(folder.AsSpan(), PlatformPaths.Comparison))
                    return true;
            }
            else if (folder.Length == fullSpan.Length + 1
                && folder.AsSpan(0, fullSpan.Length).Equals(fullSpan, PlatformPaths.Comparison))
            {
                return true;
            }
        }

        return false;
    }

    // Every folder from a changed file up to the root takes its change if it's stronger than what it has. A submodule or a
    // repository nobody added is a folder itself, so it takes the change too
    private void ColourFolders()
    {
        var lookup = folders.GetAlternateLookup<ReadOnlySpan<char>>();
        foreach (var (path, state) in Files)
        {
            if (state.Change is GitChange.Ignored or GitChange.None)
                continue;

            ReadOnlySpan<char> folder = state.IsRepository ? path.AsSpan() : Path.GetDirectoryName(path.AsSpan());
            while (!folder.IsEmpty && folder.Length >= Root.Length)
            {
                if (lookup.TryGetValue(folder, out GitChange had) && had >= state.Change)
                    break;

                lookup[folder] = state.Change;
                folder = Path.GetDirectoryName(folder);
            }
        }
        folders.TrimExcess();
    }
}
