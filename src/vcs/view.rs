//! Source Control panel view model, actions, commit box, history, and diff state.
//!
//! Direct Rust port of C# `Hex.Dawn.HexGit.{SourceControl, CommitBox, Filter}` UX using plain,
//! serializable-friendly types that `app.rs` can render directly with `horizon_ui::TreeView`.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::blame::GitBlameLine;
use super::diff::{DiffText, UnifiedDiff};
use super::graph::{GitGraphCommit, GitGraphRow};
use super::merge::GitOperation;
use super::repository::BinaryVersions;
use super::stash::GitStashEntry;
use super::trust::Asked;
use super::status::{
    GitBranch, GitChange, GitCommitOfFile, GitFileState, GitLogCommit, GitStatus, GitTag,
    inside_of, path_key, repo_relative,
};

/// VS Code-style keyboard shortcuts matching C# `HexGit.BuildSourceControl`.
pub const SHORTCUT_VIEW: &str = "Ctrl+Shift+G";
pub const SHORTCUT_COMMIT: &str = "Ctrl+Alt+Enter";
pub const SHORTCUT_STAGE_TOGGLE: &str = "Space";
pub const SHORTCUT_DISCARD: &str = "Delete";

/// Section inside a repository's Source Control tree.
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

    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::Conflicts => "Merge Changes",
            Self::Staged => "Staged Changes",
            Self::Changes => "Changes",
        }
    }

    #[must_use]
    pub const fn key_suffix(self) -> &'static str {
        match self {
            Self::Conflicts => "Conflicts",
            Self::Staged => "Staged",
            Self::Changes => "Changes",
        }
    }
}

/// Visual tone for rows and notices (mapped by `app.rs` onto active `horizon_ui::Theme`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RowTone {
    #[default]
    Normal,
    Muted,
    Accent,
    Warning,
    Error,
    Added,
    Modified,
    Deleted,
    Renamed,
    Untracked,
    Conflict,
}

impl RowTone {
    #[must_use]
    pub const fn for_change(change: GitChange) -> Self {
        match change {
            GitChange::Added => Self::Added,
            GitChange::Modified => Self::Modified,
            GitChange::Deleted => Self::Deleted,
            GitChange::Renamed => Self::Renamed,
            GitChange::Untracked => Self::Untracked,
            GitChange::Conflicted => Self::Conflict,
            GitChange::Ignored => Self::Muted,
            GitChange::None => Self::Normal,
        }
    }
}

/// Semantic kind of a Source Control sidebar row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKind {
    Note,
    /// Sentences over the whole width, in as many lines as they need.
    Paragraph,
    Button,
    RepoHeading,
    Section(SectionKind),
    File,
    RepositoryItem,
}

/// Inline action button attached to a [`SourceControlRow`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowAction {
    pub id: String,
    pub icon: &'static str,
    pub tooltip: String,
    pub action: SourceControlAction,
}

/// Tree row rendered by the Source Control sidebar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceControlRow {
    pub id: String,
    pub kind: RowKind,
    pub text: String,
    pub detail: String,
    pub badge: String,
    pub icon: &'static str,
    pub tone: RowTone,
    pub badge_tone: RowTone,
    pub tooltip: String,
    pub expandable: bool,
    pub expanded: bool,
    pub primary_action: Option<SourceControlAction>,
    pub actions: Vec<RowAction>,
    pub children: Vec<SourceControlRow>,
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
    ToggleSection { repo: PathBuf, section: SectionKind },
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

/// Active pane shown inside [`crate::vcs::SourceControlView`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SidebarMode {
    #[default]
    Changes,
    Graph,
    Stashes,
}

/// Entry inside a right-click context menu for a Source Control row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContextMenuItem {
    pub label: String,
    pub icon: &'static str,
    pub destructive: bool,
    pub separator_before: bool,
    pub action: SourceControlAction,
}

/// An action that waits for a yes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingConfirm {
    pub message: String,
    pub confirm_label: String,
    pub action: SourceControlAction,
}

impl PendingConfirm {
    /// Whether a yes loses something, which gives the button the color of danger.
    #[must_use]
    pub fn loses_work(&self) -> bool {
        !matches!(self.action, SourceControlAction::CommitAll { .. })
    }
}

/// Text preview produced by `git show <hash>` or `git stash show -p`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DetailPreview {
    pub heading: String,
    pub body: String,
    pub is_patch: bool,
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
    pub selected_index: Option<usize>,
    pub loading: bool,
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
    if status.ahead > 0 || status.behind > 0 {
        format!("\u{2193}{} \u{2191}{}", status.behind, status.ahead)
    } else {
        "Synced".to_owned()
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
    }
    items
}

/// The other ways of committing and fixing a commit (C# `CommitChoices`): commit and push, commit
/// and sync, amend, undo the last commit, skip hooks, sign off.
#[must_use]
pub fn commit_menu(repo: &Path, has_remote: bool) -> Vec<ContextMenuItem> {
    let repo = repo.to_path_buf();
    let mut items = Vec::new();
    let item = |label: &str, icon: &'static str, action: SourceControlAction, sep: bool| {
        ContextMenuItem {
            label: label.to_owned(),
            icon,
            destructive: false,
            separator_before: sep,
            action,
        }
    };
    items.push(item(
        "Commit",
        "git-commit",
        SourceControlAction::Commit { repo: repo.clone(), no_verify: false, sign_off: false },
        false,
    ));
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
    items.push(item("Amend Last Commit", "edit", SourceControlAction::Amend { repo: repo.clone() }, true));
    items.push(item("Undo Last Commit", "discard", SourceControlAction::UndoLastCommit { repo: repo.clone() }, false));
    items.push(item(
        "Commit (No Verify)",
        "unverified",
        SourceControlAction::Commit { repo: repo.clone(), no_verify: true, sign_off: false },
        true,
    ));
    items.push(item(
        "Commit (Sign Off)",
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
    /// Whether the repository has a remote at all.
    pub has_remote: bool,
    /// What git is in the middle of (merge, rebase, cherry-pick, revert).
    pub operation: GitOperation,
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
            has_remote: false,
            operation: GitOperation::None,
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
        format!("Commit ({staged_count} staged)")
    } else if never {
        "Nothing Staged".to_owned()
    } else {
        format!("Commit ({})", crate::words::counted(change_count, "change"))
    };
    let branch = status.branch_display();
    let placeholder = if multiple_repos {
        format!("Message ({} on {branch})", repo.name())
    } else {
        format!("Message ({branch})")
    };
    // Amending takes a changed message alone, nothing staged needed; conflicts still stop it.
    let ready = if amend {
        conflict_count == 0
    } else {
        merging || (change_count > 0 && conflict_count == 0 && !never)
    };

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

/// Builds the full Source Control sidebar tree model matching C# `HexGit.SourceControlSide`.
#[must_use]
pub fn build_rows(
    enabled: bool,
    available: Option<bool>,
    workspace_roots: &[PathBuf],
    repos: &[RepositoryState],
    active_repo: Option<&Path>,
    filter: &str,
    closed_sections: &HashSet<String>,
    smart_commit: SmartCommitMode,
) -> Vec<SourceControlRow> {
    if !enabled {
        return vec![note_row("git:disabled", "Git support is turned off in HexRS.")];
    }
    if available == Some(false) {
        return vec![note_row("git:missing", "Git is not installed or not on PATH.")];
    }
    if repos.is_empty() {
        let mut items = vec![note_row("git:none", "No Git repository open.")];
        let button = |id: &str, text: &str, icon, tooltip, action| SourceControlRow {
            id: id.to_owned(),
            kind: RowKind::Button,
            text: text.to_owned(),
            detail: String::new(),
            badge: String::new(),
            icon,
            tone: RowTone::Accent,
            badge_tone: RowTone::Normal,
            tooltip,
            expandable: false,
            expanded: false,
            primary_action: Some(action),
            actions: Vec::new(),
            children: Vec::new(),
        };
        if let Some(first) = workspace_roots.first() {
            let tooltip = format!("Run git init in {}", first.display());
            items.push(button("git:init", "Initialize Repository", "add", tooltip, SourceControlAction::InitRepository { folder: first.clone() }));
        }
        let tooltip = "Copy a repository from a server into a new folder".to_owned();
        items.push(button("git:clone", "Clone Repository...", "repo_clone", tooltip, SourceControlAction::Clone));
        return items;
    }

    if repos.len() == 1 {
        return build_repo_rows(&repos[0], filter, closed_sections, false, smart_commit);
    }

    let roots: Vec<PathBuf> = repos.iter().map(|r| r.root.clone()).collect();
    let active_key = active_repo.map(path_key);
    let headings: Vec<SourceControlRow> = repos
        .iter()
        .map(|repo| {
            let is_active = active_key.as_deref() == Some(path_key(&repo.root).as_str());
            let children = build_repo_rows(repo, filter, closed_sections, true, smart_commit);
            let branch = repo
                .status
                .as_ref()
                .map(GitStatus::branch_display)
                .unwrap_or_default();
            let detail = match &repo.status {
                Some(s) if s.ahead > 0 || s.behind > 0 => {
                    format!("{branch}  ↑{} ↓{}", s.ahead, s.behind)
                }
                _ => branch,
            };
            let change_total = repo
                .status
                .as_ref()
                .map(|s| count_changes(s).1)
                .unwrap_or(0);
            let mut heading_actions = vec![RowAction {
                id: format!("git:{}:refresh", repo.root.display()),
                icon: "refresh",
                tooltip: "Refresh".to_owned(),
                action: SourceControlAction::Refresh {
                    repo: repo.root.clone(),
                },
            }];
            if is_active {
                heading_actions.push(RowAction {
                    id: format!("git:{}:history", repo.root.display()),
                    icon: "history",
                    tooltip: "Show History".to_owned(),
                    action: SourceControlAction::LoadHistory {
                        repo: repo.root.clone(),
                        revision: "HEAD".to_owned(),
                        max_count: 200,
                    },
                });
            }
            SourceControlRow {
                id: format!("git:repo:{}", repo.root.display()),
                kind: RowKind::RepoHeading,
                text: repo.name(),
                detail,
                badge: if change_total > 0 {
                    change_total.to_string()
                } else {
                    String::new()
                },
                icon: "repo",
                tone: if is_active {
                    RowTone::Accent
                } else {
                    RowTone::Normal
                },
                badge_tone: RowTone::Normal,
                tooltip: repo.root.to_string_lossy().into_owned(),
                expandable: true,
                expanded: true,
                primary_action: Some(SourceControlAction::SelectRepository {
                    repo: repo.root.clone(),
                }),
                actions: heading_actions,
                children,
            }
        })
        .collect();

    // Nest submodules / nested repositories under their nearest containing repository heading.
    // Attach deepest paths first so every parent is still in its original slot (no index shifting).
    let parents: Vec<Option<usize>> = roots.iter().map(|root| inside_of(root, &roots)).collect();
    let mut slots: Vec<Option<SourceControlRow>> = headings.into_iter().map(Some).collect();
    let mut order: Vec<usize> = (0..slots.len()).collect();
    order.sort_by_key(|&idx| (std::cmp::Reverse(roots[idx].as_os_str().len()), idx));
    for idx in order {
        if let Some(parent_idx) = parents[idx] {
            if let Some(child) = slots[idx].take() {
                if let Some(parent) = slots[parent_idx].as_mut() {
                    parent.children.push(child);
                } else {
                    slots[idx] = Some(child);
                }
            }
        }
    }
    slots.into_iter().flatten().collect()
}

fn build_repo_rows(
    repo: &RepositoryState,
    filter: &str,
    closed_sections: &HashSet<String>,
    include_commit_row: bool,
    smart_commit: SmartCommitMode,
) -> Vec<SourceControlRow> {
    let mut items = Vec::new();
    if let Some(asked) = &repo.asks {
        return question_rows(repo, asked);
    }
    let Some(status) = &repo.status else {
        items.push(note_row(
            &format!("git:{}:reading", repo.root.display()),
            "Reading repository...",
        ));
        return items;
    };

    let files_of = |kind: SectionKind| -> Vec<(&PathBuf, &GitFileState)> {
        status.files.values().filter(|(_, state)| kind.holds(state)).map(|(path, state)| (path, state)).collect()
    };
    let mut conflicts = files_of(SectionKind::Conflicts);
    let mut staged = files_of(SectionKind::Staged);
    let mut changes = files_of(SectionKind::Changes);
    let cmp_paths = |a: &(&PathBuf, &GitFileState), b: &(&PathBuf, &GitFileState)| {
        a.0.to_string_lossy()
            .to_ascii_lowercase()
            .cmp(&b.0.to_string_lossy().to_ascii_lowercase())
    };
    conflicts.sort_by(cmp_paths);
    staged.sort_by(cmp_paths);
    changes.sort_by(cmp_paths);

    if repo.operation != GitOperation::None {
        items.extend(operation_rows(repo));
    } else if repo.merge_message.is_some() {
        items.push(SourceControlRow {
            id: format!("git:{}:merging", repo.root.display()),
            kind: RowKind::Note,
            text: "Merge in progress".to_owned(),
            detail: String::new(),
            badge: String::new(),
            icon: "git-merge",
            tone: RowTone::Warning,
            badge_tone: RowTone::Warning,
            tooltip: "Resolve any conflicts and commit to finish the merge.".to_owned(),
            expandable: false,
            expanded: false,
            primary_action: None,
            actions: Vec::new(),
            children: Vec::new(),
        });
    }

    let before_push = repo.before_push.as_ref().filter(|_| repo.has_remote);
    for (part, told) in [("push", before_push), ("switch", repo.after_switch.as_ref())] {
        if let Some(told) = told {
            let id = format!("git:{}:{part}", repo.root.display());
            items.push(SourceControlRow { kind: RowKind::Paragraph, tone: RowTone::Warning, ..note_row(&id, told) });
        }
    }

    if include_commit_row {
        let box_state = build_commit_box(Some(repo), "", smart_commit, false, false, true, false, None);
        items.push(SourceControlRow {
            id: format!("git:{}:commit", repo.root.display()),
            kind: RowKind::Button,
            text: box_state.button_label,
            detail: String::new(),
            badge: String::new(),
            icon: "git-commit",
            tone: if box_state.ready {
                RowTone::Accent
            } else {
                RowTone::Muted
            },
            badge_tone: RowTone::Normal,
            tooltip: format!("Commit staged changes ({SHORTCUT_COMMIT})"),
            expandable: false,
            expanded: false,
            primary_action: Some(SourceControlAction::Commit {
                repo: repo.root.clone(),
                no_verify: false,
                sign_off: false,
            }),
            actions: Vec::new(),
            children: Vec::new(),
        });
    }

    let total = conflicts.len() + staged.len() + changes.len();
    if total == 0 {
        items.push(note_row(
            &format!("git:{}:clean", repo.root.display()),
            "No changes",
        ));
        return items;
    }

    let filter_lower = filter.trim().to_ascii_lowercase();
    let mut shown_any = false;
    for (kind, entries) in [
        (SectionKind::Conflicts, conflicts),
        (SectionKind::Staged, staged),
        (SectionKind::Changes, changes),
    ] {
        if entries.is_empty() {
            continue;
        }
        let section_row = build_section(repo, kind, &entries, &filter_lower, closed_sections);
        if !section_row.children.is_empty() {
            shown_any = true;
        }
        items.push(section_row);
    }

    if !filter_lower.is_empty() && !shown_any {
        items.push(note_row(
            &format!("git:{}:no_match", repo.root.display()),
            &format!("No changes match \"{filter}\""),
        ));
    }
    items
}

fn build_section(
    repo: &RepositoryState,
    kind: SectionKind,
    entries: &[(&PathBuf, &GitFileState)],
    filter_lower: &str,
    closed_sections: &HashSet<String>,
) -> SourceControlRow {
    let staged_side = kind == SectionKind::Staged;
    let id = section_id(&repo.root, kind);
    let all_paths: Vec<PathBuf> = entries.iter().map(|(p, _)| (*p).clone()).collect();
    let filtered: Vec<_> = if filter_lower.is_empty() {
        entries.to_vec()
    } else {
        entries
            .iter()
            .copied()
            .filter(|(path, state)| {
                let rel = repo_relative(&repo.root, path).to_ascii_lowercase();
                rel.contains(filter_lower)
                    || state.change.letter().to_ascii_lowercase() == filter_lower
            })
            .collect()
    };

    let mut section_actions = Vec::new();
    match kind {
        SectionKind::Staged => {
            section_actions.push(RowAction {
                id: format!("{id}:unstage_all"),
                icon: "remove",
                tooltip: "Unstage All Changes".to_owned(),
                action: SourceControlAction::Unstage {
                    repo: repo.root.clone(),
                    paths: all_paths,
                },
            });
        }
        SectionKind::Changes => {
            section_actions.push(RowAction {
                id: format!("{id}:discard_all"),
                icon: "discard",
                tooltip: "Discard All Changes".to_owned(),
                action: SourceControlAction::Discard {
                    repo: repo.root.clone(),
                    paths: all_paths.clone(),
                },
            });
            section_actions.push(RowAction {
                id: format!("{id}:stage_all"),
                icon: "add",
                tooltip: "Stage All Changes".to_owned(),
                action: SourceControlAction::Stage {
                    repo: repo.root.clone(),
                    paths: all_paths,
                },
            });
        }
        SectionKind::Conflicts => {
            section_actions.push(RowAction {
                id: format!("{id}:stage_all"),
                icon: "add",
                tooltip: "Stage All Resolved".to_owned(),
                action: SourceControlAction::Stage {
                    repo: repo.root.clone(),
                    paths: all_paths,
                },
            });
        }
    }

    let badge = if filter_lower.is_empty() {
        entries.len().to_string()
    } else {
        format!("{}/{}", filtered.len(), entries.len())
    };

    let children = filtered
        .into_iter()
        .map(|(path, state)| build_file_row(repo, kind, &id, path, state, staged_side))
        .collect();

    SourceControlRow {
        id: id.clone(),
        kind: RowKind::Section(kind),
        text: kind.title().to_owned(),
        detail: String::new(),
        badge,
        icon: if staged_side { "pass" } else { "diff" },
        tone: RowTone::Normal,
        badge_tone: RowTone::Normal,
        tooltip: kind.title().to_owned(),
        expandable: true,
        expanded: !closed_sections.contains(&id),
        primary_action: Some(SourceControlAction::ToggleSection {
            repo: repo.root.clone(),
            section: kind,
        }),
        actions: section_actions,
        children,
    }
}

fn build_file_row(
    repo: &RepositoryState,
    kind: SectionKind,
    section_id: &str,
    path: &PathBuf,
    state: &GitFileState,
    staged_side: bool,
) -> SourceControlRow {
    let rel = repo_relative(&repo.root, path);
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| rel.clone());
    let folder = Path::new(&rel)
        .parent()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_default();
    let from = state
        .from
        .as_ref()
        .and_then(|p| p.file_name())
        .map(|n| format!("from {}", n.to_string_lossy()))
        .unwrap_or_default();
    let detail = match (!from.is_empty(), !folder.is_empty()) {
        (true, true) => format!("{from}  {folder}"),
        (true, false) => from,
        (false, true) => folder,
        (false, false) => String::new(),
    };
    let tone = RowTone::for_change(state.change);
    let mut actions = vec![RowAction {
        id: format!("{section_id}:{rel}:open"),
        icon: "go-to-file",
        tooltip: "Open File".to_owned(),
        action: SourceControlAction::OpenFile { path: path.clone() },
    }];
    if kind == SectionKind::Conflicts {
        actions.push(RowAction {
            id: format!("{section_id}:{rel}:merge"),
            icon: "diff",
            tooltip: "Resolve in merge editor".to_owned(),
            action: SourceControlAction::OpenMerge {
                repo: repo.root.clone(),
                path: path.clone(),
            },
        });
    }
    if staged_side {
        actions.push(RowAction {
            id: format!("{section_id}:{rel}:unstage"),
            icon: "remove",
            tooltip: "Unstage Changes".to_owned(),
            action: SourceControlAction::Unstage {
                repo: repo.root.clone(),
                paths: vec![path.clone()],
            },
        });
    } else {
        if state.change != GitChange::Untracked {
            actions.push(RowAction {
                id: format!("{section_id}:{rel}:discard"),
                icon: "discard",
                tooltip: "Discard Changes".to_owned(),
                action: SourceControlAction::Discard {
                    repo: repo.root.clone(),
                    paths: vec![path.clone()],
                },
            });
        }
        actions.push(RowAction {
            id: format!("{section_id}:{rel}:stage"),
            icon: "add",
            tooltip: "Stage Changes".to_owned(),
            action: SourceControlAction::Stage {
                repo: repo.root.clone(),
                paths: vec![path.clone()],
            },
        });
    }
    SourceControlRow {
        id: format!("{section_id}:{rel}"),
        kind: if state.is_repository() {
            RowKind::RepositoryItem
        } else {
            RowKind::File
        },
        text: name,
        detail,
        badge: state.letter().to_owned(),
        icon: if state.is_repository() { "repo" } else { "file" },
        tone,
        badge_tone: tone,
        tooltip: rel,
        expandable: false,
        expanded: false,
        primary_action: Some(if kind == SectionKind::Conflicts {
            SourceControlAction::OpenMerge {
                repo: repo.root.clone(),
                path: path.clone(),
            }
        } else {
            SourceControlAction::OpenDiff {
                repo: repo.root.clone(),
                path: path.clone(),
                staged: staged_side,
            }
        }),
        actions,
        children: Vec::new(),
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

#[must_use]
pub fn section_id(repo: &Path, kind: SectionKind) -> String {
    format!("git:{}:{}", path_key(repo), kind.key_suffix())
}

/// Builds the context menu entries matching C# `HexGit.FileMenu` / `HexGit.SectionMenu`.
#[must_use]
pub fn context_menu_for_row(row: &SourceControlRow) -> Vec<ContextMenuItem> {
    let mut items = Vec::new();
    match row.kind {
        RowKind::File | RowKind::RepositoryItem => {
            if let Some(primary) = row.primary_action.clone() {
                match primary {
                    SourceControlAction::OpenDiff { .. } => {
                        items.push(ContextMenuItem {
                            label: "Open Changes".to_owned(),
                            icon: "diff",
                            destructive: false,
                            separator_before: false,
                            action: primary,
                        });
                    }
                    SourceControlAction::OpenMerge { .. } => {
                        items.push(ContextMenuItem {
                            label: "Resolve in merge editor".to_owned(),
                            icon: "diff",
                            destructive: false,
                            separator_before: false,
                            action: primary,
                        });
                    }
                    _ => {}
                }
            }
            for act in &row.actions {
                let destructive = matches!(act.action, SourceControlAction::Discard { .. });
                let separator_before = destructive && !items.is_empty();
                items.push(ContextMenuItem {
                    label: act.tooltip.clone(),
                    icon: act.icon,
                    destructive,
                    separator_before,
                    action: act.action.clone(),
                });
            }
        }
        RowKind::Section(_) => {
            for act in &row.actions {
                let destructive = matches!(act.action, SourceControlAction::Discard { .. });
                let separator_before = destructive && !items.is_empty();
                items.push(ContextMenuItem {
                    label: act.tooltip.clone(),
                    icon: act.icon,
                    destructive,
                    separator_before,
                    action: act.action.clone(),
                });
            }
        }
        RowKind::RepoHeading => {
            for act in &row.actions {
                items.push(ContextMenuItem {
                    label: act.tooltip.clone(),
                    icon: act.icon,
                    destructive: false,
                    separator_before: false,
                    action: act.action.clone(),
                });
            }
            if let Some(SourceControlAction::SelectRepository { repo }) =
                row.primary_action.clone()
            {
                items.push(ContextMenuItem {
                    label: "Show Commit Graph".to_owned(),
                    icon: "git-branch",
                    destructive: false,
                    separator_before: !items.is_empty(),
                    action: SourceControlAction::LoadGraph {
                        repo: repo.clone(),
                        revision: None,
                        max_count: 350,
                    },
                });
                items.push(ContextMenuItem {
                    label: "Stash Changes".to_owned(),
                    icon: "git-stash",
                    destructive: false,
                    separator_before: false,
                    action: SourceControlAction::StashPush {
                        repo: repo.clone(),
                        message: None,
                        include_untracked: false,
                    },
                });
                items.push(ContextMenuItem {
                    label: "Show Stashes".to_owned(),
                    icon: "list-flat",
                    destructive: false,
                    separator_before: false,
                    action: SourceControlAction::LoadStashes { repo: repo.clone() },
                });
                let remote_items = remote_menu(&repo, None, true);
                for (i, mut item) in remote_items.into_iter().enumerate() {
                    item.separator_before = i == 0;
                    items.push(item);
                }
            }
        }
        RowKind::Note | RowKind::Paragraph | RowKind::Button => {}
    }
    items
}

/// What git is in the middle of, and the ways out of it. The commit button above finishes a merge.
fn operation_rows(repo: &RepositoryState) -> Vec<SourceControlRow> {
    let operation = repo.operation;
    let id = |part: &str| format!("git:{}:operation:{part}", repo.root.display());
    let button = |part: &str, text: &str, tooltip: &str, action| SourceControlRow {
        kind: RowKind::Button,
        icon: "",
        tone: RowTone::Normal,
        tooltip: tooltip.to_owned(),
        primary_action: Some(action),
        ..note_row(&id(part), text)
    };
    let mut doing = operation.doing().to_owned();
    doing[..1].make_ascii_uppercase();
    let root = || repo.root.clone();
    let mut rows = vec![SourceControlRow { icon: "git-merge", tone: RowTone::Warning, ..note_row(&id("what"), &doing) }];
    if operation != GitOperation::Merging {
        rows.push(button(
            "continue",
            operation.continue_label(),
            "Goes on once the conflicts are resolved and staged.",
            SourceControlAction::ContinueOperation { repo: root(), operation },
        ));
    }
    let abort = SourceControlAction::AbortOperation { repo: root(), operation };
    rows.push(button("abort", operation.abort_label(), operation.abort_warning(), abort));
    rows
}

/// The right-click menu of a commit in the graph.
#[must_use]
pub fn commit_row_menu(repo: &Path, commit: &GitGraphCommit) -> Vec<ContextMenuItem> {
    let (repo, hash, subject) = (|| repo.to_path_buf(), || commit.hash.clone(), || commit.subject.clone());
    let item = |label: &str, icon, separator_before, action| ContextMenuItem {
        label: label.to_owned(),
        icon,
        destructive: false,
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

/// How many settings the question names. The others are in the file that a button opens.
const MOST_ASKED: usize = 5;

/// The question whether git may run in a repository, in place of its changes.
fn question_rows(repo: &RepositoryState, asked: &Asked) -> Vec<SourceControlRow> {
    let id = |part: &str| format!("git:{}:trust:{part}", repo.root.display());
    let say = |part: &str, text: &str, tone| SourceControlRow { kind: RowKind::Paragraph, tone, ..note_row(&id(part), text) };
    let usual = "This repository has settings or files in .git that HexRS doesn't know as harmless. They can start programs.";
    let mut rows = vec![
        say("what", "HexRS doesn't run git here yet.", RowTone::Warning),
        say("why", asked.why.as_deref().unwrap_or(usual), RowTone::Normal),
    ];
    for (at, setting) in asked.shown.iter().take(MOST_ASKED).enumerate() {
        let mut row = note_row(&id(&format!("setting:{at}")), setting);
        row.tone = RowTone::Accent;
        rows.push(row);
    }
    if asked.shown.len() > MOST_ASKED {
        rows.push(note_row(&id("more"), &format!("and {} more", asked.shown.len() - MOST_ASKED)));
    }
    let button = |part: &str, text: &str, tooltip: &str, tone: RowTone, action: SourceControlAction| SourceControlRow {
        kind: RowKind::Button,
        icon: "",
        tone,
        tooltip: tooltip.to_owned(),
        primary_action: Some(action),
        ..note_row(&id(part), text)
    };
    if asked.can_be_trusted() {
        rows.push(say("then", "If you trust it, programs of this project may run.", RowTone::Muted));
        let holds = "It holds until one of these changes.";
        let action = SourceControlAction::TrustRepository { repo: repo.root.clone() };
        rows.push(button("yes", "Trust This Repository", holds, RowTone::Normal, action));
    } else {
        let action = SourceControlAction::Refresh { repo: repo.root.clone() };
        rows.push(button("again", "Look Again", "Reads the settings of the repository again.", RowTone::Normal, action));
    }
    if let Some(file) = &asked.file {
        let action = SourceControlAction::OpenFile { path: file.clone() };
        rows.push(button("show", "Show the Settings", &file.to_string_lossy(), RowTone::Normal, action));
    }
    rows
}

pub(super) fn note_row(id: &str, text: &str) -> SourceControlRow {
    SourceControlRow {
        id: id.to_owned(),
        kind: RowKind::Note,
        text: text.to_owned(),
        detail: String::new(),
        badge: String::new(),
        icon: "info",
        tone: RowTone::Muted,
        badge_tone: RowTone::Muted,
        tooltip: text.to_owned(),
        expandable: false,
        expanded: false,
        primary_action: None,
        actions: Vec::new(),
        children: Vec::new(),
    }
}
