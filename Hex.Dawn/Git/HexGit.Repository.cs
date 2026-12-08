using Hex.Core.Git;

namespace Hex.Dawn;

internal sealed partial class HexGit
{
    /// <summary>One repository, what git last said of it, and whether it needs asking again.</summary>
    private sealed class Repository(HexGit owner, GitRepository git)
    {
        public GitRepository Git { get; } = git;

        public GitStatus? Status { get; private set; }

        /// <summary>Whether it has a remote to fetch from and push to, as of the last look.</summary>
        public bool HasRemote { get; private set; }

        /// <summary>What git is in the middle of, a merge or a rebase stopped on conflicts, as of the last look.</summary>
        public GitOperation Operation { get; private set; }

        /// <summary>Whether anything is changed, staged or not or new, as of the last look (the star after the branch).</summary>
        public bool HasChanges { get; private set; }

        // Bumped every time git is asked about it, so what comes back from an older ask is let go of
        public int Generation { get; private set; }

        /// <summary>The name of its folder, what its heading and the status bar call it.</summary>
        public string Name { get; } = Path.GetFileName(git.Root);

        /// <summary>Whether it was let go of, its .git gone from the disk.</summary>
        public bool Gone { get; set; }

        private float settleIn = 0.01f;
        private bool asking;

        // The files a look stats and when each was last written. HEAD and the index are the worktree's own, the branch's
        // ref, its upstream's, FETCH_HEAD and packed-refs are where every worktree shares them (the common folder)
        private const int HEAD = 0, INDEX = 1, BRANCH = 2, UPSTREAM = 3, FETCHED = 4, PACKED = 5;
        private readonly string?[] watched = new string?[6];
        private readonly DateTime[] stamps = new DateTime[6];
        private string? commonPath, branchFor, upstreamFor;

        /// <summary>Asked again soon, or straight away.</summary>
        public void Dirty(bool now = false) => settleIn = now ? 0.01f : Math.Max(settleIn, SETTLE);

        /// <summary>
        /// HEAD, the index, the branch's own ref and the remote's, which a commit, a switch, a stage, a pull or a fetch in
        /// the terminal all touch. A fetch writes FETCH_HEAD and a push the upstream's ref, and a gc packs them into packed-refs.
        /// </summary>
        public bool LookForMoves() => LookForMovesWithRefs(Status?.Branch, Status?.Upstream, dirtyNow: true);

        public bool ProbeMovesOnWorker(string? branch, string? upstream) => LookForMovesWithRefs(branch, upstream, dirtyNow: false);

        private readonly Lock watchLock = new();

        private bool LookForMovesWithRefs(string? branch, string? upstream, bool dirtyNow)
        {
            bool moved = false;
            lock (watchLock)
            {
                // Where the files are is worked out once (and the refs when the branch changes), every second it was a read of
                // the .git file and a handful of paths put together, garbage for a look that finds nothing most times
                if (commonPath is null)
                {
                    string dot = DotGit();
                    string common = CommonDir(dot);
                    commonPath = common;
                    watched[HEAD] = Path.Combine(dot, "HEAD");
                    watched[INDEX] = Path.Combine(dot, "index");
                    watched[FETCHED] = Path.Combine(common, "FETCH_HEAD");
                    watched[PACKED] = Path.Combine(common, "packed-refs");
                }

                if (!string.Equals(branch, branchFor, StringComparison.Ordinal))
                {
                    branchFor = branch;
                    watched[BRANCH] = branch is null ? null : Path.Combine(commonPath, "refs", "heads", branch);
                }

                // origin/main is refs/remotes/origin/main
                if (!string.Equals(upstream, upstreamFor, StringComparison.Ordinal))
                {
                    upstreamFor = upstream;
                    watched[UPSTREAM] = upstream is null ? null : Path.Combine(commonPath, "refs", "remotes", upstream);
                }

                for (int i = 0; i < watched.Length; i++)
                {
                    DateTime stamp = watched[i] is { } file ? Stamp(file) : default;
                    if (stamp != stamps[i])
                    {
                        stamps[i] = stamp;
                        moved = true;
                    }
                }
            }

            if (moved && dirtyNow)
                Dirty(now: true);
            return moved;
        }

        public void Update(float dt)
        {
            if (settleIn <= 0.0f || asking || (settleIn -= dt) > 0.0f)
                return;

            settleIn = 0.0f;
            asking = true;
            // What git is in the middle of is read with the status, a merge stopping or being called off moves the index too
            owner.context.Work.InBackground("git status", () =>
            {
                GitStatus? status = Git.Status();
                bool changes = false;
                if (status is not null)
                {
                    foreach (GitFileState state in status.Files.Values)
                    {
                        if (state.Change != GitChange.Ignored && (state.Staged || state.Unstaged))
                        {
                            changes = true;
                            break;
                        }
                    }
                }
                return (Status: status, Changes: changes, Remote: Git.HasRemote(), Operation: Git.Operation());
            }, found =>
            {
                asking = false;
                if (Gone || !owner.Enabled || found.Status is not { } status)
                    return;

                Status = status;
                HasChanges = found.Changes;
                HasRemote = found.Remote;
                Operation = found.Operation;
                Generation++;
                owner.FollowOperation();
                owner.Version++;
                owner.Changed?.Invoke();
                owner.context.Redraw();
            }, quiet: true);
        }

        // Where git keeps its things, .git, or the folder a submodule's or a worktree's .git file points at
        private string DotGit()
        {
            string dot = Path.Combine(Git.Root, ".git");
            if (File.Exists(dot))
            {
                try
                {
                    string line = File.ReadAllText(dot).Trim();
                    if (line.StartsWith("gitdir:", StringComparison.Ordinal))
                        return Path.GetFullPath(Path.Combine(Git.Root, line["gitdir:".Length..].Trim()));
                }
                catch (IOException) { }
            }

            return dot;
        }

        // Where the refs every worktree shares are, a linked worktree's folder says in its commondir file, anything else
        // has them in its own folder
        private static string CommonDir(string dot)
        {
            try
            {
                string file = Path.Combine(dot, "commondir");
                if (File.Exists(file))
                    return Path.GetFullPath(Path.Combine(dot, File.ReadAllText(file).Trim()));
            }
            catch (IOException) { }

            return dot;
        }

        // One stat, a file that isn't there has the same far off time every look (1601), so it never counts as a move
        private static DateTime Stamp(string file)
        {
            try { return File.GetLastWriteTimeUtc(file); }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException) { return default; }
        }
    }
}
