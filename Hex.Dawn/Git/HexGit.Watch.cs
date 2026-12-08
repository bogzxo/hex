namespace Hex.Dawn;

internal sealed partial class HexGit
{
    // What's taken out of the caches of where a repository is, kept so a second with nothing to take makes no garbage
    private readonly List<string> forgetting = [];

    // Where a .git would be for every folder found to have no repository, its own and every folder's above it, so the
    // look every second for one having been made is a stat of each and not the walk up the disk with its paths again
    private readonly Dictionary<string, string[]> wouldBe = new(PlatformPaths.Comparer);

    /// <summary>
    /// Helper method to forget every folder and path that had no repository, for it to be looked for again. Every
    /// second only the ones where a .git turned up are, which is all of them as far as anybody can tell, and none
    /// makes any garbage while nothing turns up.
    /// </summary>
    private bool ForgetNone(bool all = true)
    {
        foreach (var (key, value) in foundFor)
            if (value is null && (all || GitTurnedUp(key))) forgetting.Add(key);
        foreach (string key in forgetting)
            foundFor.Remove(key);

        // Nothing turned up anywhere, the paths that had none still have none
        bool any = forgetting.Count > 0;
        forgetting.Clear();
        if (!all && !any)
            return false;

        foreach (var (key, value) in foundForPath)
            if (value is null) forgetting.Add(key);
        foreach (string key in forgetting)
            foundForPath.Remove(key);
        forgetting.Clear();
        return any;
    }

    private void StartMoveProbe(bool focused, List<string>? uncachedRoots)
    {
        List<(string Folder, string[]? Places)>? nonRepoTargets = null;
        foreach (var (key, value) in foundFor)
        {
            if (value is null)
            {
                wouldBe.TryGetValue(key, out string[]? places);
                (nonRepoTargets ??= []).Add((key, places));
            }
        }

        List<string>? newFolderTargets = null;
        if (newFolders.Count > 0)
        {
            long now = Environment.TickCount64;
            for (int i = newFolders.Count - 1; i >= 0; i--)
            {
                var (folder, until) = newFolders[i];
                if (now > until)
                {
                    newFolders.RemoveAt(i);
                    continue;
                }
                (newFolderTargets ??= []).Add(folder);
            }
        }

        var repoTargets = repositories.Count == 0
            ? []
            : new (Repository Repo, string? Branch, string? Upstream)[repositories.Count];
        if (repoTargets.Length > 0)
        {
            int repoIndex = 0;
            foreach (Repository repository in repositories.Values)
                repoTargets[repoIndex++] = (repository, repository.Status?.Branch, repository.Status?.Upstream);
        }

        if (nonRepoTargets is null && newFolderTargets is null && repoTargets.Length == 0)
        {
            bool moved = ResolveUncachedRoots(uncachedRoots);
            lookIn = NextLookDelay(focused, moved);
            return;
        }

        probingMoves = true;
        long probeGeneration = ++moveProbeGeneration;

        context.Work.InBackground("git watch", () =>
        {
            List<string>? turnedUp = null;
            if (nonRepoTargets is not null)
            {
                foreach (var (folder, places) in nonRepoTargets)
                {
                    if (places is null)
                    {
                        (turnedUp ??= []).Add(folder);
                        continue;
                    }
                    foreach (string place in places)
                    {
                        if (Path.Exists(place))
                        {
                            (turnedUp ??= []).Add(folder);
                            break;
                        }
                    }
                }
            }

            List<string>? adoptedFolders = null;
            if (newFolderTargets is not null)
            {
                foreach (string folder in newFolderTargets)
                {
                    if (Path.Exists(Path.Join(folder, ".git")))
                        (adoptedFolders ??= []).Add(folder);
                }
            }

            List<Repository>? movedRepos = null;
            for (int i = 0; i < repoTargets.Length; i++)
            {
                var (repo, branch, upstream) = repoTargets[i];
                if (repo.ProbeMovesOnWorker(branch, upstream))
                    (movedRepos ??= []).Add(repo);
            }

            return (TurnedUp: turnedUp, AdoptedFolders: adoptedFolders, MovedRepos: movedRepos);
        }, result =>
        {
            probingMoves = false;
            if (!Enabled || probeGeneration != moveProbeGeneration)
                return;

            bool moved = false;
            if (result.TurnedUp is { Count: > 0 } turnedUp)
            {
                foreach (string key in turnedUp)
                    foundFor.Remove(key);
                foreach (var (key, value) in foundForPath)
                    if (value is null) forgetting.Add(key);
                foreach (string key in forgetting)
                    foundForPath.Remove(key);
                forgetting.Clear();
                moved = true;
            }

            moved |= ResolveUncachedRoots(uncachedRoots);

            if (result.AdoptedFolders is { Count: > 0 } adoptedFolders)
            {
                bool anyAdopted = false;
                for (int i = 0; i < adoptedFolders.Count; i++)
                {
                    string folder = adoptedFolders[i];
                    for (int j = newFolders.Count - 1; j >= 0; j--)
                    {
                        if (PlatformPaths.Same(newFolders[j].Folder, folder))
                            newFolders.RemoveAt(j);
                    }
                    anyAdopted |= Adopt(folder);
                }
                if (anyAdopted)
                {
                    Adopted();
                    moved = true;
                }
            }

            if (result.MovedRepos is { Count: > 0 } movedRepos)
            {
                for (int i = 0; i < movedRepos.Count; i++)
                    movedRepos[i].Dirty(now: true);
                moved = true;
            }

            lookIn = NextLookDelay(focused, moved);
        }, quiet: true);
    }

    private bool ResolveUncachedRoots(List<string>? uncachedRoots)
    {
        if (uncachedRoots is not { Count: > 0 })
            return false;

        int repoCount = repositories.Count;
        for (int i = 0; i < uncachedRoots.Count; i++)
            RepositoryOf(uncachedRoots[i]);
        return repositories.Count != repoCount;
    }

    private float NextLookDelay(bool focused, bool moved)
    {
        if (moved)
            unchangedLooks = 0;
        else if (focused)
        {
            int maxLooks = repositories.Count == 0 ? NO_REPO_IDLE_LOOKS : IDLE_AFTER_LOOKS;
            if (unchangedLooks < maxLooks)
                unchangedLooks++;
        }

        if (!focused)
            return LOOK_UNFOCUSED;
        if (unchangedLooks < IDLE_AFTER_LOOKS)
            return LOOK_ACTIVE;
        if (repositories.Count == 0)
            return MathF.Min(LOOK_IDLE * 2.0f, LOOK_IDLE + (unchangedLooks - IDLE_AFTER_LOOKS) * 0.5f);
        return LOOK_IDLE;
    }

    // Whether a .git is there now where there was none, in a folder that had no repository or one above it
    private bool GitTurnedUp(string folder)
    {
        if (!wouldBe.TryGetValue(folder, out string[]? places))
            return true;

        foreach (string place in places)
        {
            if (Path.Exists(place))
                return true;
        }

        return false;
    }

    // Helper method to note where a .git would be for a folder that has no repository, the same places Find looked
    private void NoteNone(string folder)
    {
        var places = new List<string>();
        for (string? at = folder; at is not null; at = Path.GetDirectoryName(at))
            places.Add(Path.Combine(at, ".git"));
        wouldBe[folder] = [.. places];
    }
}
