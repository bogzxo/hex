using System.Text;

namespace Hex.Core.Git;

/// <summary>
/// Isolated local <c>git worktree</c> lifecycle for parallel agent workers (<c>worktree: "local"</c>) without
/// requiring <c>Hex.Module.Link</c>. Lets parallel workers edit, build, and test independently with zero
/// <c>obj/</c>/<c>bin/</c> collisions, then inspect (<c>hex_agent_diff</c>) and apply changes back cleanly
/// (<c>hex_agent_merge</c>).
/// </summary>
internal static class HexLocalWorktrees
{
    public static string? Create(string sourceFolder, string worktreePath, string branchName, out string? sourceRepo)
    {
        sourceRepo = HexCheckpoints.TopOf(sourceFolder);
        if (sourceRepo is null)
            return $"'{sourceFolder}' is not inside a git repository.";

        try
        {
            Directory.CreateDirectory(Path.GetDirectoryName(worktreePath)!);
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            return $"Could not prepare worktree directory: {e.Message}";
        }

        GitResult added = GitProcess.Run(sourceRepo, ["worktree", "add", "-b", branchName, worktreePath, "HEAD"], patience: TimeSpan.FromMinutes(2));
        return added.Ok ? null : added.Why;
    }

    public static (IReadOnlyList<(string Status, string Path)> Files, string Diff, string? Error) Diff(string worktreePath, int maxChars = 16000)
    {
        if (!Directory.Exists(worktreePath))
            return ([], string.Empty, $"Worktree directory no longer exists: {worktreePath}");

        GitResult status = GitProcess.Run(worktreePath, ["status", "--porcelain", "-uall"]);
        if (!status.Ok)
            return ([], string.Empty, status.Why);

        var files = new List<(string Status, string Path)>();
        foreach (string line in status.Output.Split('\n', StringSplitOptions.RemoveEmptyEntries))
        {
            string trimmed = line.TrimEnd('\r');
            if (trimmed.Length < 4)
                continue;
            string relPath = trimmed[3..].Trim();
            if (relPath.Equals(".agents/mcp_config.json", StringComparison.OrdinalIgnoreCase)
                || relPath.Equals(".agents/", StringComparison.OrdinalIgnoreCase))
                continue;
            files.Add((trimmed[..2].Trim(), relPath));
        }

        if (files.Count == 0)
            return (files, string.Empty, null);

        GitResult patch = GitProcess.Run(worktreePath, ["diff", "--no-color", "HEAD"]);
        if (!patch.Ok)
            return (files, string.Empty, patch.Why);

        string diff = patch.Output;
        if (diff.Length > maxChars)
            diff = diff[..maxChars] + $"\n... (truncated at {maxChars} chars)";
        return (files, diff, null);
    }

    /// <summary>
    /// Applies tracked diffs (via <c>git apply --3way</c>) and copies untracked non-ignored files from
    /// <paramref name="worktreePath"/> back into <paramref name="sourceRepo"/> without polluting git history.
    /// </summary>
    public static (int AppliedFiles, string? Error) ApplyToSource(string sourceRepo, string worktreePath)
    {
        if (!Directory.Exists(sourceRepo) || !Directory.Exists(worktreePath))
            return (0, "Source repository or worktree path does not exist.");

        var (files, _, diffErr) = Diff(worktreePath, maxChars: 0);
        if (diffErr is not null)
            return (0, diffErr);
        if (files.Count == 0)
            return (0, null);

        GitResult patch = GitProcess.Run(worktreePath, ["diff", "--binary", "HEAD"]);
        if (!patch.Ok)
            return (0, patch.Why);

        if (!string.IsNullOrEmpty(patch.Output))
        {
            string patchFile = Path.Combine(Path.GetTempPath(), $"hex-wt-{Guid.NewGuid():N}.patch");
            try
            {
                File.WriteAllText(patchFile, patch.Output, new UTF8Encoding(false));
                GitResult applied = GitProcess.Run(sourceRepo, ["apply", "--3way", "--whitespace=nowarn", patchFile]);
                if (!applied.Ok)
                    return (0, $"git apply failed: {applied.Why}");
            }
            finally
            {
                try { File.Delete(patchFile); } catch (Exception) { }
            }
        }

        // Copy newly created untracked files into the source repository
        foreach (var (status, relPath) in files)
        {
            if (status != "??")
                continue;
            string src = Path.Combine(worktreePath, relPath);
            string dst = Path.Combine(sourceRepo, relPath);
            if (!File.Exists(src))
                continue;
            try
            {
                Directory.CreateDirectory(Path.GetDirectoryName(dst)!);
                File.Copy(src, dst, overwrite: true);
            }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException)
            {
                return (0, $"Failed copying new file '{relPath}': {e.Message}");
            }
        }

        return (files.Count, null);
    }

    public static string? Remove(string sourceRepo, string worktreePath, string? branchName)
    {
        GitResult removed = GitProcess.Run(sourceRepo, ["worktree", "remove", "--force", worktreePath]);
        if (!string.IsNullOrWhiteSpace(branchName))
            GitProcess.Run(sourceRepo, ["branch", "-D", branchName]);
        if (!removed.Ok && Directory.Exists(worktreePath))
        {
            try { Directory.Delete(worktreePath, recursive: true); } catch (Exception) { }
            GitProcess.Run(sourceRepo, ["worktree", "prune"]);
        }
        return null;
    }
}
