using System.Numerics;

using Hex.Core.Git;

namespace Hex.Dawn;

// Source Control, VS Code's side of that name. The files of every repository of the workspace that aren't as committed,
// what's staged for the next commit apart from what isn't, and what a merge left in conflict above both. A file's row is
// its name in the colour of its change, its folder dim after it and the letter of the change at the right end. The
// pointer on a row brings up its buttons (open, discard, stage or unstage), Space stages or unstages the picked one and
// Delete throws its changes away. A click shows what changed in it, the right click has the same and more, and Commit
// at the top takes what's staged with a message (everything, when nothing's staged and that's what's asked for). Every
// one of them is git itself in the background, and the side is put together again from what git says after.
internal sealed partial class HexGit
{
    private void BuildSourceControl()
    {
        context.Panels.AddSide(HexSide.SourceControl, context.Strings.Said("git.side_title"), SourceControlSide);
        Changed += () => context.Panels.RefreshSide(HexSide.SourceControl);

        context.Commands.Add("View/sides", context.Strings.Said("git.side_command"), () => context.Panels.ShowSide(HexSide.SourceControl), "Ctrl+Shift+G", "source-control", UIKeyUse.BoundWhileTyping);
        context.Commands.Add("Git/commit", context.Strings.Said("git.commit_command"), () => AskCommit(ActiveRepository()), "Ctrl+Alt+Enter", "git-commit", UIKeyUse.BoundWhileTyping);
        BuildCommits();
        context.Commands.Add("Git/menus/changes:file", context.Strings.Said("git.stage_file"), () => StageCurrent(true), icon: "add");
        context.Commands.Add("Git/menus/changes:file", context.Strings.Said("git.unstage_file"), () => StageCurrent(false), icon: "remove");
        context.Commands.Add("Git/menus/changes:file", context.Strings.Said("git.discard_file"), DiscardCurrent, icon: "discard");
        context.Commands.Add("Git/menus/changes:all", context.Strings.Said("git.stage_all"), () => StageEverything(ActiveRepository(), true), icon: "add");
        context.Commands.Add("Git/menus/changes:all", context.Strings.Said("git.unstage_all"), () => StageEverything(ActiveRepository(), false), icon: "remove");
        context.Commands.Add("Git/menus/changes:all", context.Strings.Said("git.discard_all_command"), () => DiscardEverything(ActiveRepository()), icon: "discard");
        context.Commands.Add("Git/menus/branches:switch", context.Strings.Said("git.branches_command"), () => BranchesOf(ActiveRepository()), icon: "git-branch");
        BuildBranchOps();
    }

    /// <summary>The rows of the side, a repository's changes under its heading when there's more than one.</summary>
    private List<UITreeItem> SourceControlSide()
    {
        var items = new List<UITreeItem>();
        if (!Enabled)
        {
            items.Add(Note(context.Strings.Said("git.support_off")));
            return items;
        }
        foreach (string root in context.Workspace.Roots)
            RepositoryOf(root);
        List<Repository> shown = [.. WorkspaceRepositories()];

        if (OpenRepository() is { } openRepository && !shown.Contains(openRepository))
            shown.Add(openRepository);

        if (!Available)
            items.Add(Note(context.Strings.Said("git.not_installed")));
        else if (shown.Count == 0)
            AddNoRepository(items);

        if (shown.Count == 1)
        {
            AddRepositoryRows(items, shown[0], commitRow: false);
            return items;
        }

        // A submodule or a repository cloned inside another goes under that one's heading, after its changes, rather than
        // beside it. A folder of three projects each with the engine in it was three horizons and three HIDLs in a row
        Repository? active = ActiveRepository();
        var headings = new Dictionary<Repository, UITreeItem>();
        foreach (Repository repository in shown)
            headings[repository] = Heading(repository, repository == active);
        foreach (Repository repository in shown)
        {
            if (Inside(repository, shown) is { } outer)
                headings[outer].Children!.Add(headings[repository]);
            else
                items.Add(headings[repository]);
        }

        return items;
    }

    // The nearest of the repositories a repository is inside of, null for one inside none of them
    private static Repository? Inside(Repository repository, List<Repository> shown)
    {
        Repository? nearest = null;
        foreach (Repository other in shown)
        {
            if (other != repository && PlatformPaths.IsUnder(repository.Git.Root, other.Git.Root)
                && (nearest is null || other.Git.Root.Length > nearest.Git.Root.Length))
                nearest = other;
        }

        return nearest;
    }

    /// <summary>
    /// A repository's rows, its sections of files and how many changes there are (-1 before git said). Under a heading
    /// Commit is a row of its own drawn as a button, with one repository it's the button under the box over the side.
    /// </summary>
    private int AddRepositoryRows(List<UITreeItem> items, Repository repository, bool commitRow)
    {
        GitStatus? status = repository.Status;
        if (status is null)
        {
            items.Add(Note(context.Strings.Said("git.reading")));
            return -1;
        }

        var conflicts = new List<(string Path, GitFileState State)>();
        var staged = new List<(string Path, GitFileState State)>();
        var changes = new List<(string Path, GitFileState State)>();
        bool anyConflicted = false;
        foreach (var (path, state) in status.Files)
        {
            if (state.Change == GitChange.Conflicted)
                anyConflicted = true;
            if (!Listed(path, state))
                continue;
            if (state.Change == GitChange.Conflicted)
                conflicts.Add((path, state));
            else
            {
                if (state.Staged) staged.Add((path, state));
                if (state.Unstaged) changes.Add((path, state));
            }
        }
        static int ComparePaths((string Path, GitFileState State) a, (string Path, GitFileState State) b) => string.Compare(a.Path, b.Path, StringComparison.OrdinalIgnoreCase);
        conflicts.Sort(ComparePaths);
        staged.Sort(ComparePaths);
        changes.Sort(ComparePaths);

        // A merge going on says so above Commit, which finishes it once the conflicts are settled
        if (repository.Operation != GitOperation.None && !anyConflicted)
        {
            string label = ContinueLabel(repository.Operation);
            items.Add(new UITreeItem(label, "debug-continue")
            {
                Button = true,
                Tooltip = label,
                Tag = new SideTag(Pressed: () => ContinueOperation(repository), Id: SideId(repository, "continue"))
            });
        }

        bool merge = MergeOf(repository) is not null;
        if (merge)
        {
            items.Add(new UITreeItem(context.Strings.Said("git.merging"), "git-merge")
            {
                Color = context.Panels.Warning,
                IconColor = context.Panels.Warning,
                Tooltip = context.Strings.Said("git.merging_tip"),
                Tag = new SideTag(Id: SideId(repository, "merging"))
            });
        }

        int count = conflicts.Count + staged.Count + changes.Count;
        if (commitRow)
        {
            var (commit, ready) = CommitLabel(repository, status);
            items.Add(new UITreeItem(commit, "git-commit")
            {
                Button = true,
                Color = ready ? null : context.Panels.Dim,
                Tooltip = context.Strings.Said("git.commit_tip"),
                Actions = [new UITreeAction("ellipsis", context.Strings.Said("git.commit_more"), () => CommitMenu(repository))],
                Tag = new SideTag(Pressed: () => AskCommit(repository), Menu: _ => CommitMenu(repository), Id: SideId(repository, "commit"))
            });
        }

        if (count == 0)
        {
            // Short enough for the side as narrow as it comes, the whole of it on the pointer
            UITreeItem none = Note(context.Strings.Said("git.no_changes"));
            none.Tooltip = context.Strings.Said("git_branch.nothing_to_commit");
            items.Add(none);
            return 0;
        }

        if (conflicts.Count > 0)
            items.Add(Section(repository, context.Strings.Said("git.merge_changes"), conflicts, SectionKind.Conflicts));
        if (staged.Count > 0)
            items.Add(Section(repository, context.Strings.Said("git.staged_changes"), staged, SectionKind.Staged));
        if (changes.Count > 0)
            items.Add(Section(repository, context.Strings.Said("git.changes"), changes, SectionKind.Changes));

        // Narrowed down to nothing it says so, rather than three empty sections nobody can tell from a side still reading
        if (changesFilter.Length > 0 && !AnyShown(repository, conflicts) && !AnyShown(repository, staged) && !AnyShown(repository, changes))
            items.Add(Note(context.Strings.Said("git.no_changes_match", ("filter", changesFilter))));
        return count;
    }

    private bool AnyShown(Repository repository, List<(string Path, GitFileState State)> files)
    {
        for (int i = 0; i < files.Count; i++)
            if (Shown(repository, files[i].Path, files[i].State)) return true;
        return false;
    }

    // Whether a file of a repository's status has a row, not when it's ignored, nor when it's a repository nobody added
    // that's on the side under its own heading already
    private bool Listed(string path, GitFileState state) =>
        state.Change != GitChange.Ignored && !(state.Submodule == GitSubmodule.Nested && repositories.ContainsKey(path));

    // Which of the three a section is, what a merge left in conflict, what's staged and what isn't
    private enum SectionKind { Conflicts, Staged, Changes }

    // The sections that were closed, by repository and which section. The side is made again every time git says
    // something, and a section made open every time came open again under the pointer a moment after it was closed
    private readonly HashSet<string> closedSections = new(PlatformPaths.Comparer);

    // What a row of the side is known by when it's made again, so it keeps its selection and the side its scroll
    private static string SideId(Repository repository, string what) => $"git:{repository.Git.Root}:{what}";

    // A section of files, how many there are at its right end, its buttons and its right click every file of it at once
    private UITreeItem Section(Repository repository, string title, List<(string Path, GitFileState State)> files, SectionKind kind)
    {
        bool stagedSide = kind == SectionKind.Staged;
        var paths = new string[files.Count];
        for (int i = 0; i < files.Count; i++)
            paths[i] = files[i].Path;

        // What the filter lets through, with how many of how many on the section. Its buttons are still for all of them
        List<(string Path, GitFileState State)> shown = changesFilter.Length == 0 ? files : FilterShown(repository, files);
        string id = SideId(repository, kind.ToString());
        var section = new UITreeItem(title, stagedSide ? "pass" : "diff")
        {
            Badge = shown.Count == files.Count ? files.Count.ToString() : $"{shown.Count}/{files.Count}",
            Expandable = true,
            Expanded = !closedSections.Contains(id),
            Children = [],
            Actions = SectionActions(repository, paths, kind),
            Tag = new SideTag(Menu: _ => SectionMenu(repository, paths, stagedSide), Key: key => SectionKey(repository, paths, stagedSide, key), Id: id, Toggled: row =>
            {
                if (row.Expanded) closedSections.Remove(id);
                else closedSections.Add(id);
            })
        };

        foreach (var (path, state) in shown)
        {
            if (state.IsRepository)
            {
                section.Children.Add(RepositoryRow(repository, path, state, kind));
                continue;
            }

            string folder = Path.GetRelativePath(repository.Git.Root, Path.GetDirectoryName(path) ?? repository.Git.Root);

            // A renamed file says what it was called, or nobody can tell it from a new one
            string from = state.From is { } was ? $"from {Path.GetFileName(was)}" : string.Empty;
            string where = folder == "." ? string.Empty : folder.Replace('\\', '/');
            section.Children.Add(new UITreeItem(Path.GetFileName(path), HexExplorer.FileIcon(path))
            {
                Detail = from.Length > 0 && where.Length > 0 ? $"{from}  {where}" : from + where,
                Color = ColourOf?.Invoke(state.Change),
                Badge = state.Letter,
                BadgeColor = ColourOf?.Invoke(state.Change),
                Tooltip = Path.GetRelativePath(repository.Git.Root, path).Replace('\\', '/'),
                Actions = FileActions(repository, path, state, kind),
                Tag = new SideTag(Pressed: () => OpenChange(repository, path, stagedSide), Menu: _ => FileMenu(repository, path, state, stagedSide),
                    Key: key => FileKey(repository, path, state, stagedSide, key), Id: $"{id}:{path}")
            });
        }

        return section;
    }

    private List<(string Path, GitFileState State)> FilterShown(Repository repository, List<(string Path, GitFileState State)> files)
    {
        var shown = new List<(string Path, GitFileState State)>(files.Count);
        for (int i = 0; i < files.Count; i++)
            if (Shown(repository, files[i].Path, files[i].State)) shown.Add(files[i]);
        return shown;
    }

    // Whether the filter over the side lets a file of a repository through
    private bool Shown(Repository repository, string path, GitFileState state) =>
        Matches(changesFilter, Path.GetRelativePath(repository.Git.Root, path), state.From is { } was ? Path.GetFileName(was) : null);

    /// <summary>The colour of a change, the explorer's, given by the scene that knows the skin.</summary>
    public Func<GitChange, Vector4?>? ColourOf { get; set; }

    /// <summary>Shows a changed file, what changed in it when there's a way to (the diff), the file itself otherwise.</summary>
    public Action<GitRepository, string, bool>? ShowChange { get; set; }
    public Action<GitRepository, string>? ShowMergeConflict { get; set; }

    // A deleted file has a diff too, all of it red, what was taken out
    private void OpenChange(Repository repository, string path, bool staged)
    {
        if (ShowChange is { } show)
            show(repository.Git, path, staged);
        else if (File.Exists(path))
            context.Documents.Open(path);
    }

    // The buttons of a file's row, left to right the way VS Code has them. Stage on a file in conflict marks it settled
    private List<UITreeAction> FileActions(Repository repository, string path, GitFileState state, SectionKind kind)
    {
        var actions = new List<UITreeAction>();
        if (File.Exists(path))
            actions.Add(new UITreeAction("go-to-file", context.Strings.Said("git.open_file"), () => context.Documents.Open(path)));

        switch (kind)
        {
            case SectionKind.Staged:
                actions.Add(new UITreeAction("remove", context.Strings.Said("git.unstage_changes"), () => StageFiles(repository, [path], false)));
                break;
            case SectionKind.Conflicts:
                if (ShowMergeConflict is { } resolve)
                    actions.Add(new UITreeAction("diff", "Resolve in merge editor", () => resolve(repository.Git, path)));
                actions.Add(new UITreeAction("add", context.Strings.Said("git.stage_resolved"), () => StageFiles(repository, [path], true)));
                break;
            default:
                actions.Add(new UITreeAction("discard", context.Strings.Said("git.discard"), () => DiscardFile(repository, path, state)));
                actions.Add(new UITreeAction("add", context.Strings.Said("git.stage_changes"), () => StageFiles(repository, [path], true)));
                break;
        }

        return actions;
    }

    // The buttons of a section's heading, every file of it at once
    private List<UITreeAction> SectionActions(Repository repository, string[] paths, SectionKind kind)
    {
        if (kind == SectionKind.Staged)
            return [new UITreeAction("remove", context.Strings.Said("git.unstage_all"), () => StageFiles(repository, paths, false))];
        if (kind == SectionKind.Conflicts)
            return [new UITreeAction("add", context.Strings.Said("git.stage_all_resolved"), () => StageFiles(repository, paths, true))];

        return
        [
            new UITreeAction("discard", context.Strings.Said("git.discard_all"), () => DiscardAll(repository, paths)),
            new UITreeAction("add", context.Strings.Said("git.stage_all"), () => StageFiles(repository, paths, true))
        ];
    }

    // Space stages or unstages the picked file, Delete throws its changes away (asking first)
    private bool FileKey(Repository repository, string path, GitFileState state, bool stagedSide, char key)
    {
        switch (key)
        {
            case ' ':
                StageFiles(repository, [path], !stagedSide);
                return true;
            case UIKeyboard.DELETE when !stagedSide && state.Change != GitChange.Conflicted:
                DiscardFile(repository, path, state);
                return true;
            default:
                return false;
        }
    }

    // The same on a section's heading, every file of it
    private bool SectionKey(Repository repository, string[] paths, bool stagedSide, char key)
    {
        if (key != ' ')
            return false;

        StageFiles(repository, paths, !stagedSide);
        return true;
    }

    private void StageFiles(Repository repository, string[] paths, bool stage)
    {
        if (stage)
            Run(repository, "git add", () => repository.Git.Stage(paths));
        else
            Run(repository, "git restore --staged", () => repository.Git.Unstage(paths));
    }

    private void DiscardFile(Repository repository, string path, GitFileState state) =>
        AskDiscard(repository, [path], state.Change == GitChange.Untracked ? [path] : []);

    private void DiscardAll(Repository repository, string[] paths)
    {
        // A submodule or a repository nobody added isn't thrown away with the files, a whole clone in the trash for Discard
        // All was never what anybody meant
        var filtered = new List<string>(paths.Length);
        var fresh = new List<string>();
        GitStatus? status = repository.Status;
        for (int i = 0; i < paths.Length; i++)
        {
            GitFileState state = status?.StateOf(paths[i]) ?? default;
            if (state.IsRepository) continue;
            filtered.Add(paths[i]);
            if (state.Change == GitChange.Untracked) fresh.Add(paths[i]);
        }
        if (filtered.Count > 0)
            AskDiscard(repository, filtered.ToArray(), fresh.Count == 0 ? [] : fresh.ToArray());
    }

    private void FileMenu(Repository repository, string path, GitFileState state, bool stagedSide)
    {
        // Opening it first, then staging, and throwing its changes away last on its own in the error colour
        var menu = new Menu("git_file");
        if (state.Change == GitChange.Conflicted && ShowMergeConflict is { } resolve)
            menu.Add("Resolve in merge editor", () => resolve(repository.Git, path), icon: "diff");
        if (File.Exists(path))
        {
            menu.Add(context.Strings.Said("git.open_file"), () => context.Documents.Open(path), icon: "go-to-file");
            menu.AddSeparator();
        }

        if (stagedSide)
            menu.Add(context.Strings.Said("git.unstage"), () => StageFiles(repository, [path], false), icon: "remove");
        else
            menu.Add(context.Strings.Said("git.stage"), () => StageFiles(repository, [path], true), icon: "add");
        if (!stagedSide && state.Change != GitChange.Conflicted)
        {
            menu.AddSeparator();
            menu.Add(context.Strings.Said("git.discard"), () => DiscardFile(repository, path, state), icon: "discard", destructive: true);
        }
        context.Windows.Menu(menu);
    }

    private void SectionMenu(Repository repository, string[] paths, bool stagedSide)
    {
        var menu = new Menu("git_section");
        if (stagedSide)
            menu.Add(context.Strings.Said("git.unstage_all"), () => StageFiles(repository, paths, false), icon: "remove");
        else
        {
            menu.Add(context.Strings.Said("git.stage_all"), () => StageFiles(repository, paths, true), icon: "add");
            menu.AddSeparator();
            menu.Add(context.Strings.Said("git.discard_all"), () => DiscardAll(repository, paths), icon: "discard", destructive: true);
        }
        context.Windows.Menu(menu);
    }

    /// <summary>The file on screen staged or taken out of the stage, from the command palette.</summary>
    private void StageCurrent(bool stage)
    {
        if (context.Documents.Current.Path is not { } path || RepositoryOf(path) is not { } repository)
            return;

        StageFiles(repository, [path], stage);
    }

    /// <summary>
    /// The changes to the file on screen thrown away, asking first, from the Git menu. A diff on screen is its file's,
    /// the menu on a "(changes)" tab did nothing at all because the tab is of no file of its own.
    /// </summary>
    private void DiscardCurrent()
    {
        HexDocument current = context.Documents.Current;
        if ((current.Path ?? current.DiffOf) is not { } path || RepositoryOf(path) is not { Status: { } status } repository)
            return;

        GitFileState state = status.StateOf(path);
        if (state.Unstaged && state.Change != GitChange.Conflicted)
            DiscardFile(repository, path, state);
        else
            context.Notices.Say(context.Strings.Said("git.nothing_to_discard", ("name", Path.GetFileName(path))));
    }

    /// <summary>Some files' changes were thrown away, a diff of what isn't staged in them has nothing left to show.</summary>
    public event Action<string[]>? Discarded;

    /// <summary>Every change of a repository staged, or everything staged taken out of the stage, the Changes sections' buttons from the Git menu.</summary>
    private void StageEverything(Repository? repository, bool stage)
    {
        if (repository?.Status is not { } status)
            return;

        string[] paths = CollectPaths(status, stage
            ? static state => state.Change != GitChange.Ignored && (state.Unstaged || state.Change == GitChange.Conflicted)
            : static state => state.Change != GitChange.Ignored && state.Staged);
        if (paths.Length > 0)
            StageFiles(repository, paths, stage);
    }

    /// <summary>Every change not staged thrown away, asking first, the Changes section's button from the Git menu.</summary>
    private void DiscardEverything(Repository? repository)
    {
        if (repository?.Status is not { } status)
            return;

        string[] paths = CollectPaths(status, static state => state.Unstaged && state.Change is not GitChange.Ignored and not GitChange.Conflicted);
        if (paths.Length > 0)
            DiscardAll(repository, paths);
    }

    private static string[] CollectPaths(GitStatus status, Func<GitFileState, bool> include)
    {
        var paths = new List<string>();
        foreach (var (path, state) in status.Files)
            if (include(state)) paths.Add(path);
        return paths.ToArray();
    }

    /// <summary>
    /// Throwing changes away asks first, it can't be undone in Hex. Files git doesn't know go to the trash, the rest go back
    /// to what the index has.
    /// </summary>
    private void AskDiscard(Repository repository, string[] paths, string[] fresh)
    {
        string what = paths.Length == 1 ? Path.GetFileName(paths[0]) : HexText.Count("file", paths.Length);
        string yes = context.Strings.Said("git.discard_yes");
        context.Windows.Ask(context.Strings.Said("git.discard_title"), context.Strings.Said("git.discard_text", ("what", what)), [context.Strings.Said("git.discard_no"), yes], risky: yes, answered: answer =>
        {
            if (answer != yes)
                return;

            string[] known = fresh.Length == 0 ? paths : KnownPaths(paths, fresh);
            Run(repository, "git restore", () =>
            {
                foreach (string path in fresh)
                    HexTrash.Discard(path);
                return known.Length > 0 ? repository.Git.Discard(known) : null;
            }, then: () => Discarded?.Invoke(paths));
        });
    }

    private static string[] KnownPaths(string[] paths, string[] fresh)
    {
        var freshSet = new HashSet<string>(fresh, PlatformPaths.Comparer);
        var list = new List<string>(paths.Length);
        for (int i = 0; i < paths.Length; i++)
            if (!freshSet.Contains(paths[i])) list.Add(paths[i]);
        return list.ToArray();
    }

    // The card of the last thing of git's that went wrong, taken down by the next one that goes right or wrong, so cards
    // of the same failure don't stack up and one that's been put right doesn't stay
    private UINotification? failureCard;

    private void FailureCard(string message, bool error, params (string Label, Action Pressed)[] actions)
    {
        failureCard?.Close();
        failureCard = context.Notices.Notify(message, error, actions);
    }

    private void ClearFailure()
    {
        failureCard?.Close();
        failureCard = null;
    }

    /// <summary>
    /// Runs something of git's in the background, then has git asked again, what went wrong on a card with all of it a
    /// button away. What comes after it (a push after a commit) only once it went right.
    /// </summary>
    private void Run(Repository repository, string doing, Func<string?> work, string? done = null, Action? then = null)
    {
        context.Work.InBackground(doing, work, failed =>
        {
            repository.Dirty(now: true);
            if (failed is null)
            {
                ClearFailure();
                if (done is not null)
                    context.Notices.Say(done);
                then?.Invoke();
                return;
            }

            string first = FirstLine(failed);
            FailureCard(context.Strings.Said("git.failed", ("doing", doing), ("why", first)), error: true,
                (context.Strings.Said("git.details"), () => context.Windows.ShowText(doing, $"```\n{failed}\n```\n")));
        }, quiet: true);
    }

    private UITreeItem Note(string text) => HexNotes.Note(text, context.Panels.Dim);
}
