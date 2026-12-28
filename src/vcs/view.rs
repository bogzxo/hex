//! What the Source Control panel and the commands of Git share: what can be asked of a repository, what is known of it, and the
//! menus with the ways of committing, pushing and pulling.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::blame::GitBlameLine;
use super::commits::ChangedFile;
use super::diff::{DiffText, UnifiedDiff};
use super::graph::{GitGraphCommit, GitGraphRow};
use super::merge::GitOperation;
use super::merge_sides::MergeCommits;
use super::rebase::RebasePlan;
use super::repository::BinaryVersions;
use super::stash::GitStashEntry;
use super::trust::Asked;
use super::status::{
    GitBranch, GitChange, GitCommitOfFile, GitFileState, GitLogCommit, GitStatus, GitTag,
};

/// The parts of the files that are changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SectionKind {
    Conflicts,
    Staged,
    Changes,
}

impl SectionKind {
    /// Whether a file in this state is listed in the section. One with staged and other changes is in both.
    #[must_use]
    pub fn holds(self, state: &GitFileState) -> bool {
        match (self, state.change) {
            (_, GitChange::Ignored) => false,
            (kind, GitChange::Conflicted) => kind == Self::Conflicts,
            (Self::Conflicts, _) => false,
            (Self::Staged, _) => state.staged,
            (Self::Changes, _) => state.unstaged,
        }
    }

    /// What it is called in the panel.
    #[must_use]
    pub const fn title(self, operation: GitOperation) -> &'static str {
        match self {
            Self::Conflicts => "Conflicts",
            // What git has merged by itself is staged, and what was resolved too.
            Self::Staged if matches!(operation, GitOperation::Merging) => "Merged",
            Self::Staged => "Staged",
            Self::Changes => "Changes",
        }
    }
}

/// Explicit UI request dispatched through [`crate::vcs::SourceControl::dispatch`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SourceControlAction {
    Refresh { repo: PathBuf },
    RefreshAll,
    OpenDiff { repo: PathBuf, path: PathBuf, staged: bool },
    OpenFile { path: PathBuf },
    Stage { repo: PathBuf, paths: Vec<PathBuf> },
    Unstage { repo: PathBuf, paths: Vec<PathBuf> },
    Discard { repo: PathBuf, paths: Vec<PathBuf> },
    Commit { repo: PathBuf, no_verify: bool, sign_off: bool },
    Amend { repo: PathBuf },
    UndoLastCommit { repo: PathBuf },
    SwitchBranch { repo: PathBuf, name: String, kind: RefKind },
    CreateBranch { repo: PathBuf, name: String, at: Option<String> },
    DeleteBranch { repo: PathBuf, name: String, force: bool },
    RenameBranch { repo: PathBuf, from: String, to: String },
    LoadHistory { repo: PathBuf, revision: String, max_count: usize },
    LoadFileHistory { repo: PathBuf, path: PathBuf, max_count: usize },
    LoadBlame { repo: PathBuf, path: PathBuf, text: String, version: u64 },
    LoadGraph { repo: PathBuf, revision: Option<String>, max_count: usize },
    ShowCommit { repo: PathBuf, hash: String },
    /// The page of the branch that is checked out, in the browser.
    OpenOnTheWeb { repo: PathBuf },
    LoadStashes { repo: PathBuf },
    StashPush { repo: PathBuf, message: Option<String>, include_untracked: bool },
    StashApply { repo: PathBuf, index: usize },
    StashPop { repo: PathBuf, index: usize },
    StashDrop { repo: PathBuf, index: usize },
    StashShow { repo: PathBuf, index: usize },
    StagePatch { repo: PathBuf, patch: String },
    UnstagePatch { repo: PathBuf, patch: String },
    RevertPatch { repo: PathBuf, patch: String },
    OpenMerge { repo: PathBuf, path: PathBuf },
    ContinueOperation { repo: PathBuf, operation: GitOperation },
    AbortOperation { repo: PathBuf, operation: GitOperation },
    InitRepository { folder: PathBuf },
    Clone,
    SelectRepository { repo: PathBuf },
    /// What the remotes have, fetched without touching a branch.
    Fetch { repo: PathBuf },
    /// The branch brought up to date with what it follows (`rebase` pulls with `--rebase`; else
    /// the way the Source Control pull mode setting says).
    Pull { repo: PathBuf, rebase: bool },
    /// Commits sent to what the branch follows, or a branch published for the first time.
    Push { repo: PathBuf },
    /// A pull and then a push (a publish for a branch that follows nothing).
    Sync { repo: PathBuf },
    /// The same after the question about it. Without `asks_again` it isn't asked any more.
    SyncNow { repo: PathBuf, asks_again: bool },
    /// A pull refused for changes in the way: stash them, pull, bring them back.
    StashAndPull { repo: PathBuf },
    /// A switch refused for changes in the way: stash them, switch, and keep the stash or bring them back there.
    StashAndSwitch { repo: PathBuf, name: String, kind: RefKind, brings: bool },
    /// Commit with what is typed in the commit box, then push or sync.
    CommitThen { repo: PathBuf, then: CommitThen, no_verify: bool, sign_off: bool },
    /// The same with nothing staged: `paths`, every change the button counts, are staged first.
    CommitAll { repo: PathBuf, paths: Vec<PathBuf>, then: CommitThen, no_verify: bool, sign_off: bool },
    MergeBranch { repo: PathBuf, name: String },
    RebaseOnto { repo: PathBuf, name: String },
    /// The commits rebased after a plan.
    Rebase { plan: RebasePlan },
    CreateTag { repo: PathBuf, name: String, message: Option<String>, at: Option<String> },
    DeleteTag { repo: PathBuf, name: String },
    CherryPick { repo: PathBuf, hash: String, subject: String },
    RevertCommit { repo: PathBuf, hash: String, subject: String },
    /// Stage the diff-view lines `[start_line..=end_line]` (0-based in the new side) of the file
    /// the diff view shows; a hunk is the range [`line_diff::hunk_line_range`] gives.
    StageLines { repo: PathBuf, path: PathBuf, start_line: usize, end_line: usize },
    /// Unstage those lines (staged diff view).
    UnstageLines { repo: PathBuf, path: PathBuf, start_line: usize, end_line: usize },
    /// Throw those lines away in the working tree (unstaged diff view). Destructive.
    DiscardLines { repo: PathBuf, path: PathBuf, start_line: usize, end_line: usize },
    /// Amend the last commit with the next commit (the commit box's Amend checkbox).
    SetAmend { amend: bool },
    /// Put an older (`older`) or newer message from the recent commit messages in the box.
    RecallMessage { repo: PathBuf, older: bool },
    /// The newest stash brought back and dropped.
    PopLatestStash { repo: PathBuf },
    /// All of git's words about the last failure, in a read-only preview.
    ShowFailureDetails,
    /// The settings that the panel shows for this repository may start programs from now on.
    TrustRepository { repo: PathBuf },
    /// The window asks for a name and goes on with it.
    AskForName { repo: PathBuf, name: NameFor },
    /// Puts a text on the clipboard.
    Copy { text: String },
}

/// What a name is asked for. `at` is the commit, HEAD without one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NameFor {
    Branch { at: Option<String> },
    Tag { at: Option<String> },
    Rename { from: String },
}

/// Entry inside a right-click context menu for a Source Control row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContextMenuItem {
    pub label: String,
    pub icon: &'static str,
    pub destructive: bool,
    /// Whether it is switched on.
    pub checked: bool,
    pub separator_before: bool,
    pub action: SourceControlAction,
}

/// A text of git that gets a tab of its own, in which nobody writes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DetailPreview {
    /// What its tab is called.
    pub name: String,
    pub text: String,
    /// The commit that it is, or the stash.
    pub commit: Option<CommitChanges>,
    /// It isn't only looked at, so its tab doesn't make room for the next one.
    pub stays: bool,
}

/// The files of a commit that is on show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitChanges {
    pub repo: PathBuf,
    pub hash: String,
    pub files: Vec<ChangedFile>,
}

/// Per-file blame snapshot matching C# `HexGit.Blamed`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BlameState {
    pub repo: Option<PathBuf>,
    pub path: Option<PathBuf>,
    pub version: u64,
    pub lines: Vec<GitBlameLine>,
    pub loading: bool,
}

/// Commit DAG graph state for the active repository.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GraphState {
    pub repo: Option<PathBuf>,
    pub revision: Option<String>,
    pub rows: Vec<GitGraphRow>,
    pub loading: bool,
    /// How many commits were asked for.
    pub limit: usize,
    /// There are older ones than those.
    pub has_older: bool,
    /// The start of a hash that was looked for in all of the history, and the commits that have it.
    pub by_hash: Option<(String, Vec<GitGraphCommit>)>,
}

/// Stash list state for the active repository.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StashState {
    pub repo: Option<PathBuf>,
    pub entries: Vec<GitStashEntry>,
    pub loading: bool,
}

/// Request handed back to `app.rs` so the editor opens a file or diff tab.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OpenRequest {
    /// The comparison that was asked for last isn't only looked at, so its tab stays.
    KeepDiff,
    File(PathBuf),
    Diff {
        repo: PathBuf,
        path: PathBuf,
        staged: bool,
    },
    Name(PathBuf, NameFor),
    /// Whether to pull and push now.
    Sync(PathBuf),
    Copy(String),
    /// A page to show in the browser.
    Browse(String),
    /// To ask where the repository is that somebody wants a copy of.
    Clone,
}

/// Status-bar/toast notification emitted by Source Control.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub text: String,
    pub kind: NoticeKind,
}

impl Notice {
    #[must_use]
    pub fn is_error(&self) -> bool {
        self.kind == NoticeKind::Error
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoticeKind {
    /// Git is still at it.
    UnderWay,
    Info,
    /// Git did what it could, and the rest is left to the user.
    Warning,
    Error,
}

/// What happens once a commit went in (C# `CommitThen`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CommitThen {
    #[default]
    Nothing,
    Push,
    Sync,
}

/// What the remote work of a repository needs to know about its branch.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RemotePlan {
    pub branch: String,
    pub has_upstream: bool,
    /// How a pull pulls: `merge`, `rebase`, `ff_only`, anything else for git's own config.
    pub pull_mode: String,
}

/// A button a failure card offers (stash and pull again, pull before pushing again).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FailureAction {
    pub label: String,
    pub action: SourceControlAction,
}

/// The last thing that went wrong, with all of git's words a button away (C# `FailureCard`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub repo: PathBuf,
    /// What was run, `git push`.
    pub doing: String,
    /// What didn't work, in the words of Hex. `None` if there is only what git said.
    pub title: Option<String>,
    /// The reason, or git's first line, which fits a card.
    pub why: String,
    /// The files it is about, from the root of the repository.
    pub files: Vec<PathBuf>,
    /// Everything git said.
    pub details: String,
    pub actions: Vec<FailureAction>,
    /// Changes of the user are in a stash now, which `why` names.
    pub keeps_a_stash: bool,
}

impl Failure {
    /// Whether Hex says it in words of its own.
    #[must_use]
    pub const fn is_in_words(&self) -> bool {
        self.title.is_some()
    }

    /// All of it in one line, for a card without buttons.
    #[must_use]
    pub fn sentence(&self) -> String {
        match &self.title {
            // The reason says it already.
            Some(_) if self.keeps_a_stash => self.why.clone(),
            Some(title) => format!("{title}. {}", self.why),
            None => self.why.clone(),
        }
    }
}

/// What a list of branches is picked from for (C# `PickBranch` and the Switch Branch list).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BranchPick {
    Switch,
    Merge,
    Rebase,
    Delete,
}

/// What a name to switch to is a name of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefKind {
    Branch,
    /// A branch of a remote, which gets a branch here that follows it.
    Remote,
    /// Nothing is checked out as a branch then.
    Tag,
}

/// One row of a branch picker; `action` is what picking it does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BranchChoice {
    pub name: String,
    pub remote: bool,
    pub current: bool,
    pub icon: &'static str,
    /// Where it is: `checked out`, `remote`, or how long ago it last moved.
    pub where_: String,
    pub upstream: String,
    pub subject: String,
    pub action: Option<SourceControlAction>,
}

impl BranchChoice {
    /// The row as one searchable line (C# `UIChoice.Id`).
    #[must_use]
    pub fn line(&self) -> String {
        format!("{}: {}   {}", self.where_, self.name, self.subject)
    }
}

/// The branches to pick one from for `pick`, rows built like C# `HexGit.BranchesOf` /
/// `PickBranch`: Switch lists every branch (a remote branch that has a local one is left out),
/// the rest all but the one checked out, with remotes only where they are any use.
#[must_use]
pub fn branch_choices(repo: &Path, branches: &[GitBranch], pick: BranchPick) -> Vec<BranchChoice> {
    let remotes = !matches!(pick, BranchPick::Delete);
    let mut local: HashSet<&str> = HashSet::new();
    for branch in branches.iter().filter(|b| !b.remote) {
        local.insert(branch.name.as_str());
        if let Some(upstream) = &branch.upstream {
            local.insert(upstream.as_str());
        }
    }

    let mut out = Vec::new();
    for branch in branches {
        if pick == BranchPick::Switch {
            let without_remote = branch.name.split_once('/').map_or(branch.name.as_str(), |x| x.1);
            if branch.remote && (local.contains(branch.name.as_str()) || local.contains(without_remote)) {
                continue;
            }
        } else if branch.current || (branch.remote && !remotes) {
            continue;
        }

        let where_ = if branch.current {
            "checked out".to_owned()
        } else if branch.remote {
            "remote".to_owned()
        } else {
            branch.when.clone()
        };
        let repo = repo.to_path_buf();
        let name = branch.name.clone();
        let action = match pick {
            BranchPick::Switch if branch.current => None,
            BranchPick::Switch => Some(SourceControlAction::SwitchBranch {
                repo,
                name,
                kind: if branch.remote { RefKind::Remote } else { RefKind::Branch },
            }),
            BranchPick::Merge => Some(SourceControlAction::MergeBranch { repo, name: branch.as_commit.clone() }),
            BranchPick::Rebase => Some(SourceControlAction::RebaseOnto { repo, name: branch.as_commit.clone() }),
            BranchPick::Delete => Some(SourceControlAction::DeleteBranch {
                repo,
                name,
                force: false,
            }),
        };
        out.push(BranchChoice {
            name: branch.name.clone(),
            remote: branch.remote,
            current: branch.current,
            icon: if branch.current {
                "check"
            } else if branch.remote {
                "cloud"
            } else {
                "git-branch"
            },
            where_,
            upstream: branch.upstream.clone().unwrap_or_default(),
            subject: branch.subject.clone(),
            action,
        });
    }
    out
}

/// What the sync item next to the branch says, C# `HexGit.SyncText`: behind and ahead for a
/// branch that follows one, publish for one that does not, nothing without a remote.
#[must_use]
pub fn sync_text(status: &GitStatus, has_remote: bool, syncing: bool) -> String {
    if !has_remote || status.branch.is_none() {
        return String::new();
    }
    if syncing {
        return "Syncing...".to_owned();
    }
    if status.upstream.is_none() {
        return "Publish".to_owned();
    }
    match (status.behind, status.ahead) {
        (0, 0) => "Synced".to_owned(),
        (0, ahead) => format!("\u{2191}{ahead}"),
        (behind, 0) => format!("\u{2193}{behind}"),
        (behind, ahead) => format!("\u{2193}{behind} \u{2191}{ahead}"),
    }
}

/// The remote items of a repository's menus (fetch, pull, push, sync, publish), the same as
/// C# `Git/menus/remote`.
#[must_use]
pub fn remote_menu(repo: &Path, status: Option<&GitStatus>, has_remote: bool) -> Vec<ContextMenuItem> {
    if !has_remote {
        return Vec::new();
    }
    let repo = repo.to_path_buf();
    let item = |label: &str, icon: &'static str, action: SourceControlAction, sep: bool| {
        ContextMenuItem {
            label: label.to_owned(),
            icon,
            destructive: false,
            checked: false,
            separator_before: sep,
            action,
        }
    };
    let mut items = vec![
        item("Fetch", "cloud-download", SourceControlAction::Fetch { repo: repo.clone() }, false),
        item("Pull", "arrow-down", SourceControlAction::Pull { repo: repo.clone(), rebase: false }, false),
        item("Pull (Rebase)", "arrow-down", SourceControlAction::Pull { repo: repo.clone(), rebase: true }, false),
        item("Push", "arrow-up", SourceControlAction::Push { repo: repo.clone() }, false),
        item("Sync", "sync", SourceControlAction::Sync { repo: repo.clone() }, false),
    ];
    if status.is_some_and(|s| s.branch.is_some() && s.upstream.is_none()) {
        items.push(item("Publish Branch", "cloud-upload", SourceControlAction::Push { repo }, false));
    } else if status.is_some_and(|s| s.branch.is_some()) {
        items.push(item("Open on the Web", "link-external", SourceControlAction::OpenOnTheWeb { repo }, true));
    }
    items
}

/// The other ways of committing and of mending the last commit.
#[must_use]
pub fn commit_menu(repo: &Path, has_remote: bool, is_amending: bool) -> Vec<ContextMenuItem> {
    let repo = repo.to_path_buf();
    let mut items = Vec::new();
    let item = |label: &str, icon: &'static str, action: SourceControlAction, sep: bool| {
        ContextMenuItem {
            label: label.to_owned(),
            icon,
            destructive: false,
            checked: false,
            separator_before: sep,
            action,
        }
    };
    if has_remote {
        items.push(item(
            "Commit and Push",
            "repo-push",
            SourceControlAction::CommitThen { repo: repo.clone(), then: CommitThen::Push, no_verify: false, sign_off: false },
            false,
        ));
        items.push(item(
            "Commit and Sync",
            "repo-sync",
            SourceControlAction::CommitThen { repo: repo.clone(), then: CommitThen::Sync, no_verify: false, sign_off: false },
            false,
        ));
    }
    items.push(ContextMenuItem {
        checked: is_amending,
        ..item("Amend the Last Commit", "edit", SourceControlAction::SetAmend { amend: !is_amending }, !items.is_empty())
    });
    items.push(item("Undo the Last Commit", "discard", SourceControlAction::UndoLastCommit { repo: repo.clone() }, false));
    items.push(item(
        "Commit Without Hooks",
        "unverified",
        SourceControlAction::Commit { repo: repo.clone(), no_verify: true, sign_off: false },
        true,
    ));
    items.push(item(
        "Commit With a Sign-Off",
        "verified",
        SourceControlAction::Commit { repo, no_verify: false, sign_off: true },
        false,
    ));
    items
}

/// Behavior when committing with nothing staged (matches C# `GitSmartCommit`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SmartCommitMode {
    #[default]
    Ask,
    Always,
    Never,
}

/// Commit box view model displayed above the Source Control tree.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommitBoxState {
    pub repo: Option<PathBuf>,
    pub message: String,
    pub placeholder: String,
    pub button_label: String,
    pub ready: bool,
    pub staged_count: usize,
    pub change_count: usize,
    pub conflict_count: usize,
    pub merging: bool,
    pub smart_commit: SmartCommitMode,
    pub no_verify: bool,
    pub sign_off: bool,
    /// The Amend checkbox: the next commit rewrites the last one.
    pub amend: bool,
    /// What the sync item says (`↓1 ↑2`, `Publish`, `Synced`, `Syncing...`), empty with no remote.
    pub sync_label: String,
    pub has_remote: bool,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    /// The slow step the repository is busy with (`Pushing...`), if any.
    pub busy: Option<String>,
}

/// History view state for the active repository.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HistoryState {
    pub repo: Option<PathBuf>,
    pub revision: String,
    pub commits: Vec<GitLogCommit>,
    pub selected_hash: Option<String>,
    pub file_path: Option<PathBuf>,
    pub file_commits: Vec<GitCommitOfFile>,
    pub loading: bool,
}

/// Diff preview state for the selected file change.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DiffState {
    pub repo: Option<PathBuf>,
    pub path: Option<PathBuf>,
    pub staged: bool,
    pub before: String,
    pub after: String,
    pub unified: UnifiedDiff,
    pub inline: Option<DiffText>,
    /// What the versions hold when they aren't texts. The comparison takes it.
    pub binary: Option<BinaryVersions>,
    pub active_change: usize,
    pub loading: bool,
}

/// Per-repository snapshot stored inside [`crate::vcs::SourceControl`].
#[derive(Clone, Debug)]
pub struct RepositoryState {
    pub root: PathBuf,
    pub status: Option<GitStatus>,
    pub branches: Vec<GitBranch>,
    /// How often the branches were read, so that who asked for them knows when they are there.
    pub branches_serial: u64,
    pub tags: Vec<GitTag>,
    pub tags_serial: u64,
    pub merge_message: Option<String>,
    pub undone_message: Option<String>,
    pub loading: bool,
    /// Files changed while git was reading the status, so it is read once more afterwards.
    pub is_stale: bool,
    /// Whether the repository has a remote at all.
    pub has_remote: bool,
    /// What git is in the middle of (merge, rebase, cherry-pick, revert).
    pub operation: GitOperation,
    /// What each side of a merge has that the other one hasn't.
    pub merge_commits: Option<MergeCommits>,
    /// How many conflicts there are in the files that have some.
    pub conflicts: HashMap<PathBuf, usize>,
    /// Counts the status answers applied, so per-file caches know when git has said something new.
    pub status_serial: u64,
    /// What Hex said about programs that the repository's own config names and that it doesn't start.
    pub left_out: Option<String>,
    /// What to know before a push, for whoever has set that it looks after the submodules.
    pub before_push: Option<String>,
    /// The same for a switch or a pull.
    pub after_switch: Option<String>,
    /// Why Hex runs no git here yet, and what the user can say yes to.
    pub asks: Option<Arc<Asked>>,
}

impl RepositoryState {
    #[must_use]
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            status: None,
            branches: Vec::new(),
            branches_serial: 0,
            tags: Vec::new(),
            tags_serial: 0,
            merge_message: None,
            undone_message: None,
            loading: false,
            is_stale: false,
            has_remote: false,
            operation: GitOperation::None,
            merge_commits: None,
            conflicts: HashMap::new(),
            status_serial: 0,
            left_out: None,
            before_push: None,
            after_switch: None,
            asks: None,
        }
    }

    #[must_use]
    pub fn name(&self) -> String {
        self.root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| self.root.to_string_lossy().into_owned())
    }
}

/// Computes the commit box state for `active` repository.
#[must_use]
pub fn build_commit_box(
    active: Option<&RepositoryState>,
    draft_message: &str,
    smart_commit: SmartCommitMode,
    no_verify: bool,
    sign_off: bool,
    multiple_repos: bool,
    amend: bool,
    busy: Option<&str>,
) -> CommitBoxState {
    let Some(repo) = active else {
        return CommitBoxState {
            smart_commit,
            no_verify,
            sign_off,
            amend,
            button_label: if amend { "Amend Commit" } else { "Commit" }.to_owned(),
            ..CommitBoxState::default()
        };
    };
    let Some(status) = &repo.status else {
        return CommitBoxState {
            repo: Some(repo.root.clone()),
            message: draft_message.to_owned(),
            placeholder: if repo.asks.is_some() { "Git doesn't run here yet" } else { "Reading repository status..." }
                .to_owned(),
            button_label: if amend { "Amend Commit" } else { "Commit" }.to_owned(),
            ready: false,
            smart_commit,
            no_verify,
            sign_off,
            amend,
            ..CommitBoxState::default()
        };
    };

    let (staged_count, change_count, conflict_count) = count_changes(status);
    let merging = repo.merge_message.is_some();
    let never = staged_count == 0 && smart_commit == SmartCommitMode::Never;
    let button_label = if amend {
        "Amend Commit".to_owned()
    } else if merging {
        "Commit Merge".to_owned()
    } else if change_count == 0 {
        "Commit".to_owned()
    } else if staged_count > 0 {
        format!("Commit {}", crate::words::counted(staged_count, "File"))
    } else if never {
        "Nothing Staged".to_owned()
    } else if change_count == 1 {
        "Commit 1 File".to_owned()
    } else {
        format!("Commit All {change_count} Files")
    };
    let placeholder = if multiple_repos {
        format!("What is new in {}", repo.name())
    } else {
        "What is new".to_owned()
    };
    // Amending takes a changed message alone, and a merge needs nothing more than itself. Open conflicts stop them all.
    let ready = conflict_count == 0 && (amend || merging || (change_count > 0 && !never));

    CommitBoxState {
        repo: Some(repo.root.clone()),
        message: draft_message.to_owned(),
        placeholder,
        button_label,
        ready,
        staged_count,
        change_count,
        conflict_count,
        merging,
        smart_commit,
        no_verify,
        sign_off,
        amend,
        sync_label: sync_text(status, repo.has_remote, busy.is_some()),
        has_remote: repo.has_remote,
        upstream: status.upstream.clone(),
        ahead: status.ahead,
        behind: status.behind,
        busy: busy.map(str::to_owned),
    }
}

/// Returns `(staged_count, total_non_ignored_count, conflict_count)`.
#[must_use]
pub fn count_changes(status: &GitStatus) -> (usize, usize, usize) {
    let mut staged = 0usize;
    let mut total = 0usize;
    let mut conflicts = 0usize;
    for (_, state) in status.files.values() {
        if state.change == GitChange::Ignored {
            continue;
        }
        if state.change == GitChange::Conflicted {
            conflicts += 1;
            total += 1;
        } else if state.staged || state.unstaged {
            total += 1;
            if state.staged {
                staged += 1;
            }
        }
    }
    (staged, total, conflicts)
}

/// The right-click menu of a commit in the graph.
#[must_use]
pub fn commit_row_menu(repo: &Path, commit: &GitGraphCommit) -> Vec<ContextMenuItem> {
    let (repo, hash, subject) = (|| repo.to_path_buf(), || commit.hash.clone(), || commit.subject.clone());
    let item = |label: &str, icon, separator_before, action| ContextMenuItem {
        label: label.to_owned(),
        icon,
        destructive: false,
        checked: false,
        separator_before,
        action,
    };
    let at = || Some(hash());
    let mut items = vec![
        item("Show Commit", "git-commit", false, SourceControlAction::ShowCommit { repo: repo(), hash: hash() }),
        item("New Branch Here...", "git-branch", true, SourceControlAction::AskForName { repo: repo(), name: NameFor::Branch { at: at() } }),
        item("New Tag Here...", "tag", false, SourceControlAction::AskForName { repo: repo(), name: NameFor::Tag { at: at() } }),
    ];
    // Git would have to be told which side of a merge is meant.
    if commit.parents.len() < 2 {
        items.push(item("Cherry-Pick", "git-commit", true, SourceControlAction::CherryPick { repo: repo(), hash: hash(), subject: subject() }));
        items.push(item("Revert", "discard", false, SourceControlAction::RevertCommit { repo: repo(), hash: hash(), subject: subject() }));
    }
    items.push(item("Copy Hash", "copy", true, SourceControlAction::Copy { text: hash() }));
    items.push(item("Copy Message", "copy", false, SourceControlAction::Copy { text: subject() }));
    items
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_branch_that_was_pushed_has_a_page_and_another_one_is_published() {
        let mut status = GitStatus::empty("yard");
        let mut last = |branch: Option<&str>, upstream: Option<&str>| {
            (status.branch, status.upstream) = (branch.map(str::to_owned), upstream.map(str::to_owned));
            remote_menu(Path::new("yard"), Some(&status), true).pop().map(|item| item.label)
        };
        assert_eq!(last(Some("main"), Some("origin/main")).as_deref(), Some("Open on the Web"));
        assert_eq!(last(Some("mine"), None).as_deref(), Some("Publish Branch"));
        assert_eq!(last(None, None).as_deref(), Some("Sync"));
    }

    #[test]
    fn the_status_bar_says_only_what_there_is_to_push_and_to_pull() {
        let mut status = GitStatus::empty("yard");
        (status.branch, status.upstream) = (Some("main".to_owned()), Some("origin/main".to_owned()));
        for (ahead, behind, says) in [(0, 0, "Synced"), (4, 0, "\u{2191}4"), (0, 2, "\u{2193}2"), (1, 3, "\u{2193}3 \u{2191}1")] {
            (status.ahead, status.behind) = (ahead, behind);
            assert_eq!(sync_text(&status, true, false), says);
        }
        assert_eq!(sync_text(&status, true, true), "Syncing...");
        assert_eq!(sync_text(&status, false, false), "");
    }
}
