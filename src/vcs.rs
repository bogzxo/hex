//! Source Control backend and panel view model for Hex (`hex-ide`).
//!
//! Direct Rust port of C# `Hex.Core.Git` + `Hex.Dawn.HexGit.{SourceControl, CommitBox, Branches}`.
//!
//! - [`SourceControl::default`] is cheap and side-effect-free (no threads, no disk/git calls).
//! - All Git commands run lazily on a background worker thread with credential prompts disabled
//!   (`GIT_TERMINAL_PROMPT=0`, `GIT_ASKPASS=""`, `GCM_INTERACTIVE=never`, `-c credential.interactive=false`).
//! - Call [`SourceControl::pump`] each frame (or on wake callback) to apply completed events.
//! - Dispatch explicit UI requests through [`SourceControl::dispatch`] or the typed request methods.

pub mod blame;
pub mod clone;
mod commits;
pub mod diff;
pub mod graph;
pub mod guard;
mod harmless;
mod layout;
pub mod hidl_structural;
pub mod line_diff;
pub mod line_staging;
pub mod merge;
pub mod merge_editor;
mod merge_sides;
mod panel;
pub mod permalink;
pub mod process;
pub mod rebase;
mod rebase_planner;
mod refs;
mod refusals;
pub mod repository;
pub mod stash;
pub mod status;
pub mod stories;
#[cfg(test)]
pub(crate) mod test_repository;
pub mod trust;
pub mod view;
pub mod worker;

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use diff::{diff_lines, split_diff_lines};
use permalink::{LinkUse, LinkedBranch, LinkedPage, LinkedPlace};
use refusals::{local_changes_in_the_way, push_rejected};

pub use commits::{ChangedFile, CommitVersions, ShownCommit};
pub use blame::{GitBlameLine, format_relative_time, now_unix_secs, parse_blame_porcelain};
pub use diff::{
    DiffHunk, DiffRun, DiffText, UnifiedDiff, UnifiedHunk, UnifiedLine, UnifiedLineKind,
};
pub use graph::{
    GIT_GRAPH_LOG_FORMAT, GitGraphCommit, GitGraphEdge, GitGraphRow, build_graph_layout, max_lanes,
    parse_decorations, parse_graph_log,
};
pub use hidl_structural::{
    HidlStructuralDiff, format_hor_merge_status, is_hor_path, merge_hor_three_way,
    summarize_hor_diff,
};
pub use line_diff::{GitHunk, GutterChange, GutterKind, StructuralDiff};
pub use line_staging::{
    ParsedFileDiff, PatchHunk, PatchLine, PatchLineKind, build_patch, build_patch_for_line_range,
    build_patch_from_raw, parse_unified_diff_files,
};
pub use merge::{
    DiskKind, DiskStamp, GitConflict, GitConflictPick, GitIndexStage, GitOperation,
    GitUnmergedFile, LineEnding, MergeBinarySides, MergeFile, MergeRefusal, MergeRefusalKind,
    MergeSaveRequest, MergeSessionData, MergeSides, MergeWorkResult, find_conflicts,
    parse_unmerged_stages, settle_conflict,
};
pub use merge_editor::{MergeConflictView, MergeDraft, MergeSession, OpenMerge, merge_draft_key};
pub use merge_sides::{MergeCommits, merged_name};
pub use process::{DEFAULT_TIMEOUT, DISABLED_REASON, GitResult, validate_ref};

/// What git says to `arguments` in `folder`. Nothing if it failed, or where Hex doesn't run it.
#[must_use]
pub fn ask_git(folder: &Path, arguments: &[String], timeout: std::time::Duration) -> Option<String> {
    let done = process::run_owned(folder, arguments, None, timeout);
    done.ok().then_some(done.output)
}
pub use rebase::{
    GitCheckpoint, PLANNED_COMMITS, RebaseAction, RebaseCommit, RebasePlan, create_checkpoint, list_checkpoints,
    load_rebase_plan, restore_checkpoint,
};
pub use rebase_planner::{CANCEL as REBASE_CANCEL, RUN as REBASE_RUN, RebasePlanner, RebaseView};
pub use repository::{BinaryVersions, GitRepository, Refs, Standing};
pub use stash::{GitStashEntry, STASH_LIST_FORMAT};
pub use status::{
    GitBranch, GitChange, GitCommitOfFile, GitFileState, GitLogCommit, GitStatus, GitSubmodule,
    GitTag, discover_repositories, find_repository_root, inside_of, path_key, repo_relative,
};
pub use trust::Asked;
pub use view::{
    BlameState, BranchChoice, BranchPick, CommitBoxState, CommitChanges, CommitThen, ContextMenuItem,
    DetailPreview, DiffState, Failure, FailureAction, GraphState, HistoryState, NameFor, Notice, NoticeKind, RefKind,
    OpenRequest, RemotePlan, RepositoryState, SectionKind, SmartCommitMode, SourceControlAction, StashState,
    branch_choices, commit_menu, commit_row_menu, remote_menu, sync_text,
};
pub use panel::{SharedSourceControl, SourceControlPanel, SourceControlView};
pub use worker::{FileVersions, VcsEvent, VcsRequest, VcsWorker, WakeCallback};

/// How long after the first look at a repository its first fetch in the background comes.
const FIRST_FETCH: Duration = Duration::from_secs(5);

/// Top-level Source Control controller owned by the Hex application.
pub struct SourceControl {
    worker: VcsWorker,
    enabled: bool,
    available: Option<bool>,
    generation: u64,
    workspace_roots: Vec<PathBuf>,
    open_file: Option<PathBuf>,
    repos: Vec<RepositoryState>,
    repo_indices: HashMap<String, usize>,
    active_repo: Option<PathBuf>,
    commit_drafts: HashMap<String, String>,
    message_lengths: [usize; 2],
    smart_commit: SmartCommitMode,
    no_verify: bool,
    sign_off: bool,
    filter: String,
    history: HistoryState,
    diff: DiffState,
    blame: BlameState,
    graph: GraphState,
    stashes: StashState,
    detail_previews: Vec<DetailPreview>,
    commit_versions: Vec<CommitVersions>,
    /// The commit that was asked for gets a tab that stays.
    commit_stays: bool,
    merge_sessions: Vec<MergeSessionData>,
    merge_results: Vec<MergeWorkResult>,
    last_notice: Option<Notice>,
    /// Something for the status bar alone, since the panel says it already.
    news: Option<String>,
    open_requests: Vec<OpenRequest>,
    dirty: bool,
    /// Changes whenever something that the panel lists may have.
    rows_revision: u64,
    /// Counts whenever something the panel says may have changed.
    changes: u64,
    /// The commit box's Amend checkbox.
    amend: bool,
    /// Repositories (by key) busy with a slow remote step, and what it is.
    busy: HashMap<String, String>,
    last_failure: Option<Failure>,
    /// How often something went wrong, so that who waits for the outcome of one thing sees it.
    failures: u64,
    /// The branch that was last to be deleted, so a refusal can offer to do it all the same.
    last_delete: Option<(PathBuf, String)>,
    /// The switch that was last asked for, so a refusal can offer to stash and switch again.
    last_switch: Option<(PathBuf, String, RefKind)>,
    /// Per-file gutter state (git's copy of an open file and the lines that differ from it).
    gutter: HashMap<String, GutterEntry>,
    /// What was read again for a comparison and not fetched yet.
    versions: Vec<FileVersions>,
    /// The file in the merge editor, how many conflicts nobody has decided about there, and how many it had.
    open_merge: Option<(PathBuf, usize, usize)>,
    structural: Option<Arc<dyn StructuralDiff>>,
    history_cursor: HashMap<String, MessageHistory>,
    pull_mode: String,
    /// Whether a sync is asked about first.
    confirm_sync: bool,
    auto_fetch: bool,
    fetch_every: Duration,
    next_fetch: Option<Instant>,
    fetching: HashSet<String>,
    /// What waits for an answer about hooks or submodules, the first one first.
    questions: VecDeque<Question>,
}

/// What was asked before something that the user wants done.
#[derive(Debug)]
pub struct Question {
    pub repo: PathBuf,
    pub asked: Vec<Arc<Asked>>,
    /// What goes on after the answer. Empty if the user has to start it again.
    requests: Vec<VcsRequest>,
}

/// What the user says to a [`Question`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Trust,
    WithoutHooks,
    Cancel,
}

impl Question {
    #[must_use]
    pub fn can_be_trusted(&self) -> bool {
        self.asked.iter().all(|asked| asked.can_be_trusted())
    }

    /// Whether it is only about the hooks of the repository itself, which can be left out.
    #[must_use]
    pub fn can_go_without(&self) -> bool {
        let is_left_out = |asked: &Arc<Asked>| asked.about == trust::About::Hooks && asked.is_of(&self.repo);
        !self.requests.is_empty() && self.asked.iter().all(is_left_out)
    }

    /// What waits for the answer, in one or two words for a button.
    #[must_use]
    pub fn doing(&self) -> &'static str {
        self.requests.first().map_or("Continue", VcsRequest::doing)
    }
}

/// How many commits the graph has before older ones are asked for.
pub(crate) const GRAPH_COMMITS: usize = 350;
/// How many times as many it has after that.
const MORE_COMMITS: usize = 4;

/// What is known of an open file: git's copy of it and the runs of lines that differ.
#[derive(Clone, Debug, Default)]
struct GutterEntry {
    staged: Option<Arc<String>>,
    staged_serial: Option<u64>,
    /// The `(document version, status serial)` last asked for.
    requested: Option<(u64, u64)>,
    inflight: bool,
    pending: Option<(u64, String)>,
    version: Option<u64>,
    hunks: Vec<DiffHunk>,
    changes: Vec<GutterChange>,
}

/// Recent commit messages of a repository and where Up/Down has walked to in them.
#[derive(Clone, Debug, Default)]
struct MessageHistory {
    list: Vec<String>,
    loaded: bool,
    loading: bool,
    cursor: Option<usize>,
    /// What was typed before walking back, restored by walking forward past the newest.
    original: String,
}

/// A number no rows of any controller of this process have had.
fn next_rows_revision() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

impl Default for SourceControl {
    /// Creates an idle, side-effect-free Source Control controller with no worker thread started.
    fn default() -> Self {
        Self {
            worker: VcsWorker::new(),
            enabled: true,
            available: None,
            generation: 0,
            workspace_roots: Vec::new(),
            open_file: None,
            repos: Vec::new(),
            repo_indices: HashMap::new(),
            active_repo: None,
            commit_drafts: HashMap::new(),
            message_lengths: [50, 72],
            smart_commit: SmartCommitMode::Ask,
            no_verify: false,
            sign_off: false,
            filter: String::new(),
            history: HistoryState::default(),
            diff: DiffState::default(),
            blame: BlameState::default(),
            graph: GraphState::default(),
            stashes: StashState::default(),
            detail_previews: Vec::new(),
            commit_versions: Vec::new(),
            commit_stays: false,
            merge_sessions: Vec::new(),
            merge_results: Vec::new(),
            last_notice: None,
            news: None,
            open_requests: Vec::new(),
            dirty: false,
            rows_revision: next_rows_revision(),
            changes: 0,
            amend: false,
            busy: HashMap::new(),
            last_failure: None,
            last_switch: None,
            failures: 0,
            last_delete: None,
            gutter: HashMap::new(),
            versions: Vec::new(),
            open_merge: None,
            structural: Some(Arc::new(HidlStructuralDiff)),
            history_cursor: HashMap::new(),
            pull_mode: String::new(),
            confirm_sync: false,
            auto_fetch: false,
            fetch_every: Duration::from_secs(300),
            next_fetch: None,
            fetching: HashSet::new(),
            questions: VecDeque::new(),
        }
    }
}

impl SourceControl {
    /// Creates an idle Source Control controller (equivalent to [`Self::default`]).
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a wake callback invoked whenever background Git work finishes (e.g. `WindowManager::wake`).
    pub fn set_wake_callback(&self, wake: WakeCallback) {
        self.worker.set_wake_callback(wake);
    }

    pub fn wake_callback(&self) -> Option<WakeCallback> {
        self.worker.wake_callback()
    }

    /// Whether a wake callback is registered. Without one, results wait for the next frame.
    #[must_use]
    pub fn has_wake_callback(&self) -> bool {
        self.worker.has_wake_callback()
    }

    /// Enables or disables Git integration. Disabling clears pending notices and prevents subprocesses.
    pub fn set_enabled(&mut self, enabled: bool) {
        if self.enabled == enabled {
            return;
        }
        self.enabled = enabled;
        self.rows_changed();
        process::set_enabled(enabled);
        self.touched();
        if enabled {
            self.request_discovery();
        }
    }

    #[must_use]
    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// Hex is closing (see [`VcsWorker::close`]): a commit or push that runs is finished, what
    /// only reads is ended.
    pub fn close(&self) {
        self.worker.close();
    }

    /// Whether `git` is installed (`None` until the first background probe completes).
    #[must_use]
    pub fn is_available(&self) -> Option<bool> {
        self.available
    }

    /// Attaches workspace root folders and schedules non-blocking repository discovery.
    pub fn attach_workspace(&mut self, roots: Vec<PathBuf>) {
        self.workspace_roots = roots;
        self.forget_what_is_elsewhere();
        self.rows_changed();
        self.touched();
        if self.enabled {
            self.request_discovery();
        }
    }

    /// A repository of a folder that was closed is gone at once, and not only when the disk has been looked at again.
    fn forget_what_is_elsewhere(&mut self) {
        let here: Vec<PathBuf> = self.workspace_roots.iter().chain(&self.open_file).map(|path| PathBuf::from(path_key(path))).collect();
        let belongs = |root: &Path| {
            let root = PathBuf::from(path_key(root));
            here.iter().any(|path| path.starts_with(&root) || root.starts_with(path))
        };
        let kept = self.repos.iter().map(|repo| repo.root.clone()).filter(|root| belongs(root)).collect();
        self.sync_repositories(kept);
    }

    /// The first folder of the workspace, where a new repository would be.
    pub(crate) fn first_root(&self) -> Option<&Path> {
        self.workspace_roots.first().map(PathBuf::as_path)
    }

    /// Adds a workspace folder root and refreshes discovery.
    pub fn add_root(&mut self, root: PathBuf) {
        let key = path_key(&root);
        if self.workspace_roots.iter().any(|r| path_key(r) == key) {
            return;
        }
        self.workspace_roots.push(root);
        self.rows_changed();
        self.touched();
        if self.enabled {
            self.request_discovery();
        }
    }

    /// Removes a workspace folder root and refreshes discovery.
    pub fn remove_root(&mut self, root: &Path) {
        let key = path_key(root);
        let before = self.workspace_roots.len();
        self.workspace_roots.retain(|r| path_key(r) != key);
        self.forget_what_is_elsewhere();
        self.rows_changed();
        if self.workspace_roots.len() != before {
            self.touched();
            if self.enabled {
                self.request_discovery();
            }
        }
    }

    /// Updates the currently open editor file so repositories containing standalone files are discovered.
    pub fn set_open_file(&mut self, path: Option<PathBuf>) {
        self.open_file = path;
        if let Some(file) = &self.open_file {
            if self.enabled && self.repo_for_path(file).is_none() {
                self.request_discovery();
            }
        }
    }

    /// Sets the active repository shown in the commit box and history view.
    pub fn set_active_repository(&mut self, repo: Option<PathBuf>) {
        self.active_repo = repo;
        self.rows_changed();
        self.touched();
    }

    #[must_use]
    pub fn active_repository(&self) -> Option<&Path> {
        self.active_repo
            .as_deref()
            .or_else(|| self.repos.first().map(|r| r.root.as_path()))
    }

    #[must_use]
    pub fn repositories(&self) -> &[RepositoryState] {
        &self.repos
    }

    /// The files that the panel lists in a section of `repo`, only `file` when one is given.
    #[must_use]
    pub fn paths_in(&self, repo: &Path, kind: SectionKind, file: Option<&Path>) -> Vec<PathBuf> {
        let status = self.repo(repo).and_then(|repo| repo.status.as_ref());
        let files = status.into_iter().flat_map(|status| status.files.values());
        let wanted = files.filter(|(path, state)| kind.holds(state) && file.is_none_or(|file| path_key(file) == path_key(path)));
        let mut paths: Vec<PathBuf> = wanted.map(|(path, _)| path.clone()).collect();
        paths.sort();
        paths
    }

    /// Returns the discovered repository containing `path`, preferring the deepest match.
    #[must_use]
    pub fn repo_for_path(&self, path: &Path) -> Option<&RepositoryState> {
        let target = path_key(path);
        let sep = if cfg!(windows) { '\\' } else { '/' };
        self.repos
            .iter()
            .filter(|repo| {
                let rk = path_key(&repo.root);
                target == rk
                    || (target.starts_with(rk.as_str())
                        && target
                            .as_bytes()
                            .get(rk.len())
                            .is_some_and(|&b| b == sep as u8 || b == b'/'))
            })
            .max_by_key(|repo| repo.root.as_os_str().len())
    }

    /// Returns the Git file state of `path` for explorer coloring, or `GitChange::None`.
    #[must_use]
    pub fn file_state(&self, path: &Path) -> GitFileState {
        self.repo_for_path(path)
            .and_then(|r| r.status.as_ref())
            .map(|s| s.state_of(path))
            .unwrap_or_default()
    }

    /// Returns the strongest Git change inside `folder` for explorer coloring.
    #[must_use]
    pub fn folder_change(&self, folder: &Path) -> GitChange {
        self.repo_for_path(folder)
            .and_then(|r| r.status.as_ref())
            .map(|s| s.folder_change(folder))
            .unwrap_or(GitChange::None)
    }

    /// Schedules repository discovery across workspace roots and the open file.
    pub fn request_discovery(&mut self) {
        if !self.enabled {
            return;
        }
        let mut paths = self.workspace_roots.clone();
        if let Some(open) = &self.open_file {
            paths.push(open.clone());
        }
        let generation = self.bump_generation();
        self.worker.send(VcsRequest::Discover { paths, generation });
    }

    /// Requests a non-blocking status refresh for `repo`.
    pub fn request_refresh(&mut self, repo: PathBuf) {
        if !self.enabled {
            return;
        }
        if let Some(state) = self.repo_mut(&repo) {
            state.loading = true;
        }
        let key = path_key(&repo);
        let generation = self.generation;
        self.worker.send(VcsRequest::RefreshStatus {
            repo: repo.clone(),
            generation,
        });
        // The graph and the stashes on screen are of the same repository, and go stale with it.
        let shown = |of: &Option<PathBuf>| of.as_deref().is_some_and(|r| path_key(r) == key);
        if shown(&self.graph.repo) {
            let revision = self.graph.revision.clone();
            self.request_graph(repo.clone(), revision, self.graph.limit.max(GRAPH_COMMITS));
        }
        if shown(&self.stashes.repo) && !self.stashes.loading {
            self.request_stashes(repo);
        }
    }

    /// Files on the disk changed. A repository whose status is just being read gets it read once more afterwards, so that a program
    /// that writes all the time never has more than one request waiting.
    pub fn files_changed(&mut self) {
        let is_known = |repo: &&mut RepositoryState| repo.asks.is_none();
        let mut roots = Vec::new();
        for repo in self.repos.iter_mut().filter(is_known) {
            if repo.loading {
                repo.is_stale = true;
            } else {
                roots.push(repo.root.clone());
            }
        }
        for root in roots {
            self.request_refresh(root);
        }
    }

    /// Requests status refreshes for every discovered repository.
    pub fn request_refresh_all(&mut self) {
        let roots: Vec<PathBuf> = self.repos.iter().map(|r| r.root.clone()).collect();
        for root in roots {
            self.request_refresh(root);
        }
    }

    /// Reads the branches or tags of `repo` anew. Every list of them asks for that when it opens.
    pub fn request_refs(&mut self, repo: PathBuf, which: Refs) {
        if !self.enabled {
            return;
        }
        let generation = self.generation;
        self.worker.send(VcsRequest::LoadRefs { repo, which, generation });
    }

    pub fn request_history(&mut self, repo: PathBuf, revision: String, max_count: usize) {
        if !self.enabled {
            return;
        }
        self.history.repo = Some(repo.clone());
        self.history.revision = revision.clone();
        self.history.loading = true;
        self.touched();
        let generation = self.generation;
        self.worker.send(VcsRequest::LoadHistory {
            repo,
            revision,
            max_count,
            generation,
        });
    }

    pub fn request_file_history(&mut self, repo: PathBuf, path: PathBuf, max_count: usize) {
        if !self.enabled {
            return;
        }
        self.history.repo = Some(repo.clone());
        self.history.file_path = Some(path.clone());
        self.history.loading = true;
        self.touched();
        let generation = self.generation;
        self.worker.send(VcsRequest::LoadFileHistory {
            repo,
            path,
            max_count,
            generation,
        });
    }

    pub fn request_diff(&mut self, repo: PathBuf, path: PathBuf, staged: bool) {
        if !self.enabled {
            return;
        }
        self.diff.repo = Some(repo.clone());
        self.diff.path = Some(path.clone());
        self.diff.staged = staged;
        self.diff.loading = true;
        self.touched();
        let generation = self.generation;
        self.worker.send(VcsRequest::LoadDiff {
            repo,
            path,
            staged,
            generation,
        });
    }

    pub fn stage(&mut self, repo: PathBuf, paths: Vec<PathBuf>) {
        if !self.enabled || paths.is_empty() {
            return;
        }
        let generation = self.bump_generation();
        self.worker.send(VcsRequest::Stage {
            repo,
            paths,
            generation,
        });
    }

    pub fn unstage(&mut self, repo: PathBuf, paths: Vec<PathBuf>) {
        if !self.enabled || paths.is_empty() {
            return;
        }
        let generation = self.bump_generation();
        self.worker.send(VcsRequest::Unstage {
            repo,
            paths,
            generation,
        });
    }

    pub fn discard(&mut self, repo: PathBuf, paths: Vec<PathBuf>) {
        if !self.enabled || paths.is_empty() {
            return;
        }
        let generation = self.bump_generation();
        self.worker.send(VcsRequest::Discard {
            repo,
            paths,
            generation,
        });
    }

    pub fn commit(&mut self, repo: PathBuf, message: String, no_verify: bool, sign_off: bool) {
        self.commit_then(repo, message, no_verify, sign_off, CommitThen::Nothing);
    }

    /// Commits, then pushes or syncs when asked (C# `CommitThen`). The commit stays even when the
    /// remote step fails, and the notice says so.
    pub fn commit_then(
        &mut self,
        repo: PathBuf,
        message: String,
        no_verify: bool,
        sign_off: bool,
        then: CommitThen,
    ) {
        self.commit_with(repo, message, Vec::new(), no_verify, sign_off, then);
    }

    /// The same with `paths` staged first.
    fn commit_with(
        &mut self,
        repo: PathBuf,
        message: String,
        paths: Vec<PathBuf>,
        no_verify: bool,
        sign_off: bool,
        then: CommitThen,
    ) {
        if !self.enabled {
            return;
        }
        if then != CommitThen::Nothing && self.remote_busy(&repo) {
            return;
        }
        let plan = self.remote_plan(&repo);
        self.remember_message(&repo, &message);
        let generation = self.bump_generation();
        self.worker.send(VcsRequest::Commit {
            repo,
            message,
            paths,
            no_verify,
            sign_off,
            then,
            plan,
            generation,
        });
    }

    /// A commit with nothing staged becomes one of every change the button counts, unless the
    /// setting says never. Git refuses it otherwise.
    #[must_use]
    pub fn with_all_if_none_staged(&self, action: SourceControlAction) -> SourceControlAction {
        let (repo, then, no_verify, sign_off) = match &action {
            SourceControlAction::Commit { repo, no_verify, sign_off } => {
                (repo, CommitThen::Nothing, *no_verify, *sign_off)
            }
            SourceControlAction::CommitThen { repo, then, no_verify, sign_off } => (repo, *then, *no_verify, *sign_off),
            _ => return action,
        };
        let state = self.repo(repo);
        let merging = state.is_some_and(|state| state.merge_message.is_some());
        let Some(status) = state.and_then(|state| state.status.as_ref()) else {
            return action;
        };
        let amends = self.amend && matches!(action, SourceControlAction::Commit { .. });
        let (staged, changes, conflicts) = view::count_changes(status);
        let never = self.smart_commit == SmartCommitMode::Never;
        if never || amends || merging || staged > 0 || changes == 0 || conflicts > 0 {
            return action;
        }
        if self.commit_draft_for(repo).trim().is_empty() {
            return action;
        }
        let changed = status.files.values().filter(|(_, state)| state.unstaged && state.change != GitChange::Ignored);
        let mut paths: Vec<PathBuf> = changed.map(|(path, _)| path.clone()).collect();
        paths.sort();
        SourceControlAction::CommitAll { repo: repo.clone(), paths, then, no_verify, sign_off }
    }

    /// Whether a commit of everything is asked about first.
    #[must_use]
    pub fn asks_before_all(&self) -> bool {
        self.smart_commit == SmartCommitMode::Ask
    }

    pub fn amend(&mut self, repo: PathBuf, message: String) {
        if !self.enabled {
            return;
        }
        let generation = self.bump_generation();
        self.worker.send(VcsRequest::Amend {
            repo,
            message,
            generation,
        });
    }

    pub fn undo_last_commit(&mut self, repo: PathBuf) {
        if !self.enabled {
            return;
        }
        let generation = self.bump_generation();
        self.worker
            .send(VcsRequest::UndoLastCommit { repo, generation });
    }

    pub fn switch_branch(&mut self, repo: PathBuf, name: String, kind: RefKind) {
        if !self.enabled {
            return;
        }
        self.last_switch = Some((repo.clone(), name.clone(), kind));
        // Git may take some seconds over a large folder.
        self.last_notice = Some(Notice { text: format!("Switching to {name}..."), kind: NoticeKind::UnderWay });
        self.touched();
        let generation = self.bump_generation();
        self.worker.send(VcsRequest::SwitchBranch {
            repo,
            name,
            kind,
            generation,
        });
    }

    pub fn create_branch(&mut self, repo: PathBuf, name: String, at: Option<String>) {
        if !self.enabled {
            return;
        }
        self.last_switch = None;
        let generation = self.bump_generation();
        self.worker.send(VcsRequest::CreateBranch {
            repo,
            name,
            at,
            generation,
        });
    }

    pub fn delete_branch(&mut self, repo: PathBuf, name: String, force: bool) {
        if !self.enabled {
            return;
        }
        self.last_delete = Some((repo.clone(), name.clone()));
        let generation = self.bump_generation();
        self.worker.send(VcsRequest::DeleteBranch {
            repo,
            name,
            force,
            generation,
        });
    }

    pub fn rename_branch(&mut self, repo: PathBuf, from: String, to: String) {
        if !self.enabled {
            return;
        }
        let generation = self.bump_generation();
        self.worker.send(VcsRequest::RenameBranch {
            repo,
            from,
            to,
            generation,
        });
    }

    pub fn init_repository(&mut self, folder: PathBuf) {
        if !self.enabled {
            return;
        }
        let generation = self.bump_generation();
        self.worker
            .send(VcsRequest::InitRepository { folder, generation });
    }

    pub fn request_blame(&mut self, repo: PathBuf, path: PathBuf, text: String, version: u64) {
        if !self.enabled {
            return;
        }
        self.blame.repo = Some(repo.clone());
        self.blame.path = Some(path.clone());
        self.blame.loading = true;
        self.touched();
        let generation = self.generation;
        self.worker.send(VcsRequest::LoadBlame {
            repo,
            path,
            text,
            version,
            generation,
        });
    }

    pub fn request_graph(&mut self, repo: PathBuf, revision: Option<String>, max_count: usize) {
        if !self.enabled {
            return;
        }
        if !is_same(&self.graph.repo, &repo) {
            self.graph = GraphState::default();
            self.rows_changed();
        }
        self.graph.repo = Some(repo.clone());
        self.graph.revision = revision.clone();
        self.graph.limit = max_count;
        self.graph.loading = true;
        self.touched();
        let generation = self.generation;
        self.worker.send(VcsRequest::LoadGraph {
            repo,
            revision,
            max_count,
            generation,
        });
    }

    /// Loads older commits too.
    pub fn load_older_commits(&mut self) {
        if let Some(repo) = self.graph.repo.clone().filter(|_| self.graph.has_older && !self.graph.loading) {
            self.request_graph(repo, self.graph.revision.clone(), self.graph.limit.saturating_mul(MORE_COMMITS));
            self.rows_changed();
        }
    }

    /// Looks in all of the history for the commit whose hash is searched for, unless all commits are loaded.
    fn look_for_hash(&mut self) {
        let wanted = self.filter.trim().to_ascii_lowercase();
        if !self.enabled || !self.graph.has_older || !commits::is_hash(&wanted) {
            return;
        }
        // Those that start with a part of it are known, so there are no others that start with all of it.
        let is_known = self.graph.by_hash.as_ref().is_some_and(|(start, _)| wanted.starts_with(start));
        if let Some(repo) = self.graph.repo.clone().filter(|_| !is_known) {
            self.worker.send(VcsRequest::FindCommits { repo, hash: wanted });
        }
    }

    /// Asks for the address of a place on the web pages of the remote, to copy it or to open it.
    pub fn make_permalink(&mut self, repo: PathBuf, place: LinkedPlace, then: LinkUse) {
        if self.enabled {
            self.worker.send(VcsRequest::MakeLink { repo, page: LinkedPage::Lines(place), then });
        }
    }

    /// Opens the page of the branch that is checked out, where a pull request begins.
    pub fn open_on_the_web(&mut self, repo: PathBuf) {
        if !self.enabled {
            return;
        }
        let status = self.repo(&repo).and_then(|repository| repository.status.as_ref());
        let branch = status.and_then(|status| {
            Some(LinkedBranch { name: status.branch.clone()?, upstream: status.upstream.clone(), ahead: status.ahead })
        });
        match branch {
            Some(branch) => self.worker.send(VcsRequest::MakeLink { repo, page: LinkedPage::Branch(branch), then: LinkUse::Open }),
            None => self.news = Some("No branch is checked out, so there is no page to open.".to_owned()),
        }
    }

    /// Reads the two versions of a file that a commit changed, to compare them.
    pub fn compare_in_commit(&mut self, repo: PathBuf, commit: String, file: ChangedFile) {
        if self.enabled {
            self.worker.send(VcsRequest::LoadCommitVersions { repo, commit, file });
        }
    }

    pub fn show_commit(&mut self, repo: PathBuf, hash: String) {
        if !self.enabled {
            return;
        }
        self.commit_stays = false;
        let generation = self.generation;
        self.worker.send(VcsRequest::ShowCommit {
            repo,
            hash,
            generation,
        });
    }

    pub fn request_stashes(&mut self, repo: PathBuf) {
        if !self.enabled {
            return;
        }
        if !is_same(&self.stashes.repo, &repo) {
            self.stashes.entries.clear();
            self.rows_changed();
        }
        self.stashes.repo = Some(repo.clone());
        self.stashes.loading = true;
        self.touched();
        let generation = self.generation;
        self.worker
            .send(VcsRequest::LoadStashes { repo, generation });
    }

    pub fn stash_push(&mut self, repo: PathBuf, message: Option<String>, include_untracked: bool) {
        if !self.enabled {
            return;
        }
        let generation = self.bump_generation();
        self.worker.send(VcsRequest::StashPush {
            repo,
            message,
            include_untracked,
            generation,
        });
    }

    pub fn stash_apply(&mut self, repo: PathBuf, index: usize) {
        if !self.enabled {
            return;
        }
        let generation = self.bump_generation();
        self.worker.send(VcsRequest::StashApply {
            repo,
            index,
            generation,
        });
    }

    pub fn stash_pop(&mut self, repo: PathBuf, index: usize) {
        if !self.enabled {
            return;
        }
        let generation = self.bump_generation();
        self.worker.send(VcsRequest::StashPop {
            repo,
            index,
            generation,
        });
    }

    pub fn stash_drop(&mut self, repo: PathBuf, index: usize) {
        if !self.enabled {
            return;
        }
        let generation = self.bump_generation();
        self.worker.send(VcsRequest::StashDrop {
            repo,
            index,
            generation,
        });
    }

    pub fn stash_show(&mut self, repo: PathBuf, index: usize) {
        if !self.enabled {
            return;
        }
        self.commit_stays = false;
        let generation = self.generation;
        self.worker.send(VcsRequest::StashShow {
            repo,
            index,
            generation,
        });
    }

    pub fn stage_patch(&mut self, repo: PathBuf, patch: String) {
        if !self.enabled {
            return;
        }
        let generation = self.bump_generation();
        self.worker.send(VcsRequest::StagePatch {
            repo,
            patch,
            generation,
        });
    }

    pub fn unstage_patch(&mut self, repo: PathBuf, patch: String) {
        if !self.enabled {
            return;
        }
        let generation = self.bump_generation();
        self.worker.send(VcsRequest::UnstagePatch {
            repo,
            patch,
            generation,
        });
    }

    pub fn revert_patch(&mut self, repo: PathBuf, patch: String) {
        if !self.enabled {
            return;
        }
        let generation = self.bump_generation();
        self.worker.send(VcsRequest::RevertPatch {
            repo,
            patch,
            generation,
        });
    }

    pub fn request_open_merge(&mut self, repo: PathBuf, path: PathBuf) {
        if !self.enabled {
            return;
        }
        let generation = self.generation;
        self.worker.send(VcsRequest::OpenMerge {
            repo,
            path,
            generation,
        });
    }

    pub fn continue_operation(&mut self, repo: PathBuf, operation: GitOperation) {
        if !self.enabled {
            return;
        }
        let generation = self.bump_generation();
        self.worker.send(VcsRequest::ContinueOperation {
            repo,
            operation,
            generation,
        });
    }

    pub fn abort_operation(&mut self, repo: PathBuf, operation: GitOperation) {
        if !self.enabled {
            return;
        }
        let generation = self.bump_generation();
        self.worker.send(VcsRequest::AbortOperation {
            repo,
            operation,
            generation,
        });
    }

    /* The remotes: fetch, pull, push and sync, with honest progress and errors */

    /// How a pull pulls: `merge`, `rebase`, `ff_only`, anything else for git's own config.
    pub fn set_pull_mode(&mut self, mode: impl Into<String>) {
        self.pull_mode = mode.into();
    }

    /// Whether to ask before a sync, since it sends commits away.
    pub fn set_confirm_sync(&mut self, asks: bool) {
        self.confirm_sync = asks;
    }

    /// Fetches every repository that has a remote in the background every `minutes` while
    /// `enabled` (C# `git_autofetch`). Call [`Self::tick`] every frame.
    pub fn set_auto_fetch(&mut self, enabled: bool, minutes: u32) {
        self.auto_fetch = enabled;
        self.fetch_every = Duration::from_secs(u64::from(minutes.max(1)) * 60);
        self.next_fetch = None;
    }

    /// Fetches in the background when it is time. How long it is until the next time, `None` if there is nothing to
    /// fetch.
    pub fn tick(&mut self, now: Instant) -> Option<Duration> {
        // A repository that Hex has a question about gets no git until it is answered.
        let is_ready = |repo: &&RepositoryState| repo.has_remote && repo.asks.is_none() && repo.status.is_some();
        let roots: Vec<PathBuf> = self.repos.iter().filter(is_ready).map(|repo| repo.root.clone()).collect();
        if !self.enabled || !self.auto_fetch || roots.is_empty() {
            self.next_fetch = None;
            return None;
        }
        let next = *self.next_fetch.get_or_insert(now + FIRST_FETCH);
        if now < next {
            return Some(next - now);
        }
        self.next_fetch = Some(now + self.fetch_every);
        for root in roots {
            let key = path_key(&root);
            if self.busy.contains_key(&key) || !self.fetching.insert(key) {
                continue;
            }
            let generation = self.generation;
            self.worker.send(VcsRequest::Fetch {
                repo: root,
                unattended: true,
                generation,
            });
        }
        Some(self.fetch_every)
    }

    /// What the remote work of a repository needs: its branch, whether it follows one, and how
    /// a pull pulls.
    #[must_use]
    pub fn remote_plan(&self, repo: &Path) -> RemotePlan {
        let status = self.repo(repo).and_then(|r| r.status.as_ref());
        RemotePlan {
            branch: status.and_then(|s| s.branch.clone()).unwrap_or_default(),
            has_upstream: status.is_some_and(|s| s.upstream.is_some()),
            pull_mode: self.pull_mode.clone(),
        }
    }

    /// Whether a remote step of `repo` is running (a second is refused with a note, never queued).
    #[must_use]
    pub fn is_busy(&self, repo: &Path) -> bool {
        self.busy.contains_key(&path_key(repo))
    }

    fn remote_busy(&mut self, repo: &Path) -> bool {
        if let Some(text) = self.busy.get(&path_key(repo)) {
            self.last_notice = Some(Notice {
                text: format!("Still busy: {text}"),
                kind: NoticeKind::Info,
            });
            self.touched();
            return true;
        }
        false
    }

    /// What the status bar's sync item says for the active repository (`↓1 ↑2`, `Publish`,
    /// `Synced`, `Syncing...`), empty with no remote or no repository.
    #[must_use]
    pub fn sync_label(&self) -> String {
        let Some(repo) = self.active_repository().and_then(|root| self.repo(root)) else {
            return String::new();
        };
        let Some(status) = &repo.status else {
            return String::new();
        };
        sync_text(status, repo.has_remote, self.is_busy(&repo.root))
    }

    /// The status bar's sync item pressed: a sync of the active repository, or a publish for a
    /// branch that follows nothing.
    pub fn sync_pressed(&mut self) {
        let Some(root) = self.active_repository().map(Path::to_path_buf) else {
            return;
        };
        let plan = self.remote_plan(&root);
        if plan.has_upstream {
            self.sync(root);
        } else if !plan.branch.is_empty() {
            self.push(root);
        }
    }

    pub fn fetch(&mut self, repo: PathBuf) {
        if !self.enabled || self.remote_busy(&repo) {
            return;
        }
        let generation = self.bump_generation();
        self.worker.send(VcsRequest::Fetch {
            repo,
            unattended: false,
            generation,
        });
    }

    /// Pulls the way the pull mode says, or with `--rebase` when `rebase` is asked for this once.
    pub fn pull(&mut self, repo: PathBuf, rebase: bool) {
        if !self.enabled || self.remote_busy(&repo) {
            return;
        }
        let mut plan = self.remote_plan(&repo);
        if rebase {
            plan.pull_mode = "rebase".to_owned();
        }
        let generation = self.bump_generation();
        self.worker.send(VcsRequest::Pull {
            repo,
            plan,
            generation,
        });
    }

    /// Pushes, or publishes a branch that follows nothing yet and sets it to follow the remote.
    pub fn push(&mut self, repo: PathBuf) {
        if !self.enabled || self.remote_busy(&repo) {
            return;
        }
        let plan = self.remote_plan(&repo);
        if plan.branch.is_empty() {
            self.refuse("There is no branch checked out to push.");
            return;
        }
        let generation = self.bump_generation();
        self.worker.send(VcsRequest::Push {
            repo,
            plan,
            generation,
        });
    }

    /// A pull and then a push, asked about first if the settings say so.
    pub fn sync(&mut self, repo: PathBuf) {
        if self.enabled && self.confirm_sync && !self.is_busy(&repo) {
            self.open_requests.push(OpenRequest::Sync(repo));
            self.touched();
        } else {
            self.sync_now(repo);
        }
    }

    /// A pull and then a push.
    pub fn sync_now(&mut self, repo: PathBuf) {
        if !self.enabled || self.remote_busy(&repo) {
            return;
        }
        let plan = self.remote_plan(&repo);
        if plan.branch.is_empty() {
            self.refuse("There is no branch checked out to sync.");
            return;
        }
        let generation = self.bump_generation();
        self.worker.send(VcsRequest::Sync {
            repo,
            plan,
            generation,
        });
    }

    /// A pull refused for changes in the way: stash them (untracked too), pull, pop them back.
    pub fn stash_and_pull(&mut self, repo: PathBuf) {
        if !self.enabled || self.remote_busy(&repo) {
            return;
        }
        let plan = self.remote_plan(&repo);
        self.last_failure = None;
        let generation = self.bump_generation();
        self.worker.send(VcsRequest::StashAndPull {
            repo,
            plan,
            message: "Stashed by Hex to pull".to_owned(),
            generation,
        });
    }

    /// A switch refused for changes in the way: stash them (untracked too) and switch. They stay in the stash, or come
    /// along to the other branch.
    pub fn stash_and_switch(&mut self, repo: PathBuf, name: String, kind: RefKind, brings: bool) {
        if !self.enabled {
            return;
        }
        self.last_failure = None;
        let message = format!("Stashed by Hex to switch to {name}");
        let generation = self.bump_generation();
        self.worker.send(VcsRequest::StashAndSwitch {
            repo,
            name,
            kind,
            brings,
            message,
            generation,
        });
    }

    pub fn merge_branch(&mut self, repo: PathBuf, name: String) {
        if !self.enabled {
            return;
        }
        let generation = self.bump_generation();
        self.worker.send(VcsRequest::MergeBranch {
            repo,
            name,
            generation,
        });
    }

    pub fn rebase(&mut self, plan: RebasePlan) {
        if self.enabled {
            let generation = self.bump_generation();
            self.worker.send(VcsRequest::Rebase { plan, generation });
        }
    }

    pub fn rebase_onto(&mut self, repo: PathBuf, name: String) {
        if !self.enabled {
            return;
        }
        let generation = self.bump_generation();
        self.worker.send(VcsRequest::RebaseOnto {
            repo,
            name,
            generation,
        });
    }

    pub fn create_tag(&mut self, repo: PathBuf, name: String, message: Option<String>, at: Option<String>) {
        if !self.enabled {
            return;
        }
        let generation = self.bump_generation();
        self.worker.send(VcsRequest::CreateTag {
            repo,
            name,
            message,
            at,
            generation,
        });
    }

    pub fn delete_tag(&mut self, repo: PathBuf, name: String) {
        if !self.enabled {
            return;
        }
        let generation = self.bump_generation();
        self.worker.send(VcsRequest::DeleteTag {
            repo,
            name,
            generation,
        });
    }

    pub fn cherry_pick(&mut self, repo: PathBuf, hash: String, subject: String) {
        if !self.enabled {
            return;
        }
        let generation = self.bump_generation();
        self.worker.send(VcsRequest::CherryPick {
            repo,
            hash,
            subject,
            generation,
        });
    }

    pub fn revert_commit(&mut self, repo: PathBuf, hash: String, subject: String) {
        if !self.enabled {
            return;
        }
        let generation = self.bump_generation();
        self.worker.send(VcsRequest::RevertCommit {
            repo,
            hash,
            subject,
            generation,
        });
    }

    /// The branches of `repo` to pick one from for `pick` (loads them when they are not known
    /// yet, so ask again after the next [`Self::pump`]).
    pub fn branch_choices(&mut self, repo: &Path, pick: BranchPick) -> Vec<BranchChoice> {
        let known = self
            .repo(repo)
            .map(|r| r.branches.clone())
            .unwrap_or_default();
        if known.is_empty() {
            self.request_refs(repo.to_path_buf(), Refs::Branches);
        }
        branch_choices(repo, &known, pick)
    }

    /// The newest stash brought back and dropped (`git stash pop`, newest first).
    pub fn pop_latest_stash(&mut self, repo: PathBuf) {
        self.stash_pop(repo, 0);
    }

    fn refuse(&mut self, text: &str) {
        self.last_notice = Some(Notice {
            text: text.to_owned(),
            kind: NoticeKind::Error,
        });
        self.touched();
    }

    /// The last thing that went wrong, with its follow-up buttons and all of git's words.
    #[must_use]
    pub fn last_failure(&self) -> Option<&Failure> {
        self.last_failure.as_ref()
    }

    /// How often something went wrong since Hex started.
    #[must_use]
    pub const fn failures(&self) -> u64 {
        self.failures
    }

    /// Opens all of git's words about the last failure in a read-only preview.
    pub fn show_failure_details(&mut self) {
        if let Some(failure) = &self.last_failure {
            let (name, text) = (failure.doing.clone(), failure.details.clone());
            self.detail_previews.push(DetailPreview { name, text, commit: None, stays: false });
            self.touched();
        }
    }

    fn record_failure(&mut self, repo: &Path, action: &str, error: &str) {
        self.failures += 1;
        let names = refusals::Names {
            switch: self.last_switch.as_ref().map(|(_, name, _)| name.as_str()),
            delete: self.last_delete.as_ref().map(|(_, name)| name.as_str()),
        };
        let told = refusals::in_words(action, error, names);
        let (title, why, files) = match told {
            Some(told) => (Some(told.title), told.text, told.files),
            None => (None, the_reason(error).to_owned(), Vec::new()),
        };
        let mut actions = Vec::new();
        let stash = error.strip_prefix(repository::IN_THE_STASH).and_then(|rest| rest.strip_prefix("stash@{"));
        let stash: Option<usize> = stash.and_then(|rest| rest.split('}').next()?.parse().ok());
        if let Some(index) = stash {
            // The same again would only make a second stash.
            let action = SourceControlAction::StashShow { repo: repo.to_path_buf(), index };
            actions.push(FailureAction { label: "Show the Stash".to_owned(), action });
        } else if action.contains("git pull") && local_changes_in_the_way(error) {
            actions.push(FailureAction {
                label: "Stash and Pull".to_owned(),
                action: SourceControlAction::StashAndPull {
                    repo: repo.to_path_buf(),
                },
            });
        }
        if (action.contains("git push") || action.contains("remote")) && push_rejected(error) {
            actions.push(FailureAction {
                label: "Pull".to_owned(),
                action: SourceControlAction::Pull {
                    repo: repo.to_path_buf(),
                    rebase: false,
                },
            });
        }
        if action.starts_with("git switch") && local_changes_in_the_way(error) {
            if let Some((root, name, kind)) = self.last_switch.clone() {
                for (label, brings) in [("Stash and Switch", false), ("Take Changes Along", true)] {
                    let (repo, name) = (root.clone(), name.clone());
                    let action = SourceControlAction::StashAndSwitch { repo, name, kind, brings };
                    actions.push(FailureAction { label: label.to_owned(), action });
                }
            }
        }
        if action == "git branch -d"
            && error.contains("not fully merged")
            && let Some((root, name)) = self.last_delete.clone()
        {
            let action = SourceControlAction::DeleteBranch { repo: root, name, force: true };
            actions.push(FailureAction { label: "Delete It and Lose Its Commits".to_owned(), action });
        }
        self.last_failure = Some(Failure {
            repo: repo.to_path_buf(),
            doing: action.to_owned(),
            title,
            why,
            files,
            details: error.to_owned(),
            actions,
            keeps_a_stash: stash.is_some(),
        });
    }

    /* Amend and recent commit messages */

    /// The commit box's Amend checkbox. Turning it on with an empty box fills the box with the
    /// last commit's message to change.
    pub fn set_amend(&mut self, amend: bool) {
        if self.amend == amend || (amend && !self.can_amend()) {
            return;
        }
        self.amend = amend;
        self.touched();
        if amend {
            if let Some(repo) = self.active_repository().map(Path::to_path_buf) {
                if self.commit_draft_for(&repo).trim().is_empty() {
                    let generation = self.generation;
                    self.worker
                        .send(VcsRequest::LoadLastMessage { repo, generation });
                }
            }
        }
    }

    /// Whether git may run in the active repository at all.
    #[must_use]
    pub fn can_amend(&self) -> bool {
        let active = self.active_repository().and_then(|repo| self.repo(repo));
        active.is_none_or(|state| state.asks.is_none())
    }

    #[must_use]
    pub fn is_amending(&self) -> bool {
        self.amend
    }

    /// Remembers a message that was committed with, the newest first, each once.
    fn remember_message(&mut self, repo: &Path, message: &str) {
        let text = message.trim();
        if text.is_empty() {
            return;
        }
        let history = self.history_cursor.entry(path_key(repo)).or_default();
        history.list.retain(|old| old != text);
        history.list.insert(0, text.to_owned());
        history.list.truncate(50);
        history.cursor = None;
    }

    /// The recent commit messages of `repo`, the newest first (loaded on first use).
    pub fn recent_messages(&mut self, repo: &Path) -> &[String] {
        self.ensure_message_history(repo);
        self.history_cursor
            .get(&path_key(repo))
            .map_or(&[][..], |h| h.list.as_slice())
    }

    fn ensure_message_history(&mut self, repo: &Path) {
        let key = path_key(repo);
        let history = self.history_cursor.entry(key).or_default();
        if !history.loaded && !history.loading && self.enabled {
            history.loading = true;
            let generation = self.generation;
            self.worker.send(VcsRequest::LoadRecentMessages {
                repo: repo.to_path_buf(),
                generation,
            });
        }
    }

    /// Up/Down in the commit box: the next older (`older`) or newer recent message in the box,
    /// walking back past the newest to what was typed before.
    pub fn recall_message(&mut self, repo: &Path, older: bool) {
        self.ensure_message_history(repo);
        let key = path_key(repo);
        let current = self.commit_draft_for(repo).to_owned();
        let Some(history) = self.history_cursor.get_mut(&key) else {
            return;
        };
        if history.list.is_empty() {
            return;
        }
        let next = match (history.cursor, older) {
            (None, true) => {
                history.original = current;
                Some(0)
            }
            (None, false) => return,
            (Some(i), true) => Some((i + 1).min(history.list.len() - 1)),
            (Some(0), false) => None,
            (Some(i), false) => Some(i - 1),
        };
        history.cursor = next;
        let text = match next {
            Some(i) => history.list[i].clone(),
            None => history.original.clone(),
        };
        self.commit_drafts.insert(key, text);
        self.touched();
    }

    /* Hunk and line staging from the diff view, single changes from the editor's gutter */

    /// Hunks of the file the diff view shows, as `[start..=end]` ranges of its new side, one per
    /// change, ready for [`SourceControlAction::StageLines`] and friends.
    #[must_use]
    pub fn diff_hunk_ranges(&self) -> Vec<(usize, usize)> {
        let old = if self.diff.before.is_empty() {
            Vec::new()
        } else {
            split_diff_lines(&self.diff.before)
        };
        let now = if self.diff.after.is_empty() {
            Vec::new()
        } else {
            split_diff_lines(&self.diff.after)
        };
        diff_lines(&old, &now)
            .into_iter()
            .map(line_diff::hunk_line_range)
            .collect()
    }

    fn line_patch(
        &mut self,
        repo: &Path,
        path: &Path,
        start: usize,
        end: usize,
        reverse: bool,
        need_staged: bool,
    ) -> Option<String> {
        let shows = self
            .diff
            .path
            .as_deref()
            .is_some_and(|p| path_key(p) == path_key(path));
        if !shows || self.diff.loading {
            self.refuse("Open the file's changes first, then pick the lines.");
            return None;
        }
        if self.diff.staged != need_staged {
            self.refuse(if need_staged {
                "These changes are not staged; pick lines in the staged changes."
            } else {
                "These changes are already staged; pick lines in the working tree changes."
            });
            return None;
        }
        let rel = repo_relative(repo, path);
        let patch = line_staging::build_patch_for_line_range(
            &rel,
            &self.diff.before,
            &self.diff.after,
            start,
            end,
            reverse,
        );
        if patch.is_none() {
            self.refuse("No changed lines in the selection.");
        }
        patch
    }

    /// Stages the lines `[start..=end]` of the unstaged diff view (a hunk, or the picked lines).
    pub fn stage_lines(&mut self, repo: PathBuf, path: PathBuf, start: usize, end: usize) {
        if let Some(patch) = self.line_patch(&repo, &path, start, end, false, false) {
            self.stage_patch(repo, patch);
        }
    }

    /// Unstages the lines `[start..=end]` of the staged diff view.
    pub fn unstage_lines(&mut self, repo: PathBuf, path: PathBuf, start: usize, end: usize) {
        if let Some(patch) = self.line_patch(&repo, &path, start, end, true, true) {
            self.unstage_patch(repo, patch);
        }
    }

    /// Throws away the lines `[start..=end]` of the unstaged diff view in the working tree.
    pub fn discard_lines(&mut self, repo: PathBuf, path: PathBuf, start: usize, end: usize) {
        if let Some(patch) = self.line_patch(&repo, &path, start, end, true, false) {
            self.revert_patch(repo, patch);
        }
    }

    /// Whether the gutter of `path` should be measured again for document `version` (git said
    /// something new, or the text changed, since the last measure asked for).
    #[must_use]
    pub fn gutter_wants(&self, path: &Path, version: u64) -> bool {
        let Some(repo) = self.repo_for_path(path) else {
            return false;
        };
        if repo.status.is_none() || !self.enabled {
            return false;
        }
        match self.gutter.get(&path_key(path)) {
            None => true,
            Some(entry) => entry.requested != Some((version, repo.status_serial)),
        }
    }

    /// Measures the editor's `text` (document `version`) against git's copy of `path` in the
    /// background; the answer shows in [`Self::gutter_changes`] after the next [`Self::pump`].
    /// Git's copy is read once per look at the repository, never per keystroke.
    pub fn request_gutter(&mut self, path: &Path, version: u64, text: String) {
        if !self.enabled {
            return;
        }
        let (root, serial, fresh) = {
            let Some(repo) = self.repo_for_path(path) else {
                return;
            };
            let Some(status) = repo.status.as_ref() else {
                return;
            };
            (
                repo.root.clone(),
                repo.status_serial,
                status.state_of(path).change == GitChange::Untracked,
            )
        };
        let structural = self.structural.clone();
        let request = {
            let entry = self.gutter.entry(path_key(path)).or_default();
            entry.requested = Some((version, serial));
            if entry.inflight {
                entry.pending = Some((version, text));
                return;
            }
            let cached = entry.staged_serial == Some(serial);
            if fresh {
                entry.staged = None;
                entry.staged_serial = Some(serial);
            }
            entry.inflight = true;
            VcsRequest::MeasureLines {
                repo: root,
                path: path.to_path_buf(),
                staged: entry.staged.clone(),
                read_staged: !fresh && !cached,
                text,
                version,
                status_serial: serial,
                structural,
            }
        };
        self.worker.send(request);
    }

    /// The gutter marks of `path` and the document version they were measured for.
    #[must_use]
    pub fn gutter_changes(&self, path: &Path) -> Option<(u64, &[GutterChange])> {
        let entry = self.gutter.get(&path_key(path))?;
        Some((entry.version?, entry.changes.as_slice()))
    }

    /// The runs of lines of `path` that differ from git's copy, as last measured.
    #[must_use]
    pub fn gutter_hunks(&self, path: &Path) -> &[DiffHunk] {
        self.gutter
            .get(&path_key(path))
            .map_or(&[][..], |entry| entry.hunks.as_slice())
    }

    /// Git's copy of an open file as last read (`None` for a file git does not have).
    #[must_use]
    pub fn staged_copy(&self, path: &Path) -> Option<&str> {
        self.gutter
            .get(&path_key(path))
            .and_then(|entry| entry.staged.as_deref().map(String::as_str))
    }

    /// Forgets what is known of a file the editor closed.
    pub fn forget_gutter(&mut self, path: &Path) {
        self.gutter.remove(&path_key(path));
    }

    /// Asks hosts with a structural diff (HIDL `.hor` values) to diff what they understand
    /// instead of lines; `None` goes back to lines for every file.
    pub fn set_structural_diff(&mut self, provider: Option<Arc<dyn StructuralDiff>>) {
        self.structural = provider;
        self.gutter
            .values_mut()
            .for_each(|entry| entry.requested = None);
    }

    /// Stages the one change of the editor's `text` that line `line` is in: the index's text with
    /// just that change made to it, written into the index; the file on disk is left alone.
    /// Returns `false` (and says so) when the line is in no change.
    pub fn stage_change(&mut self, path: &Path, text: &str, line: usize) -> bool {
        if !self.enabled {
            return false;
        }
        let Some(repo) = self.repo_for_path(path).map(|r| r.root.clone()) else {
            return false;
        };
        let staged = self
            .gutter
            .get(&path_key(path))
            .and_then(|entry| entry.staged.clone())
            .map(|arc| (*arc).clone())
            .unwrap_or_default();
        let Some(written) = line_diff::staged_text_with_change(&staged, text, line) else {
            self.refuse("There is no change on this line.");
            return false;
        };
        let generation = self.bump_generation();
        self.worker.send(VcsRequest::StageText {
            repo,
            path: path.to_path_buf(),
            was: staged,
            text: written,
            summary: "Staged the change.",
            generation,
        });
        true
    }

    /// Stages one change of a comparison, or takes it out again: `text` is what is staged from now on instead of `was`. When it
    /// was the last one, the whole file is staged or unstaged, because it may be a new one or one that was deleted.
    pub fn stage_version(&mut self, path: &Path, unstages: bool, was: String, text: String, whole: bool) -> bool {
        if !self.enabled {
            return false;
        }
        let Some(repo) = self.repo_for_path(path).map(|repo| repo.root.clone()) else {
            return false;
        };
        let path = path.to_path_buf();
        match (whole, unstages) {
            (true, true) => self.unstage(repo, vec![path]),
            (true, false) => self.stage(repo, vec![path]),
            (false, _) => {
                let summary = if unstages { "Unstaged the change." } else { "Staged the change." };
                let generation = self.bump_generation();
                self.worker.send(VcsRequest::StageText { repo, path, was, text, summary, generation });
            }
        }
        true
    }

    /// How often the status of the repository that `path` is in was read. What is staged can only be another version when that
    /// is another number.
    #[must_use]
    pub fn status_serial(&self, path: &Path) -> Option<u64> {
        self.repo_for_path(path).filter(|repo| repo.status.is_some()).map(|repo| repo.status_serial)
    }

    /// Reads the two versions of `path` in a comparison again. They come out of [`Self::take_versions`].
    pub fn request_versions(&mut self, path: &Path, staged: bool) {
        if let Some(repo) = self.repo_for_path(path).filter(|_| self.enabled).map(|repo| repo.root.clone()) {
            self.worker.send(VcsRequest::LoadVersions { repo, path: path.to_path_buf(), staged });
        }
    }

    pub fn take_versions(&mut self) -> Vec<FileVersions> {
        std::mem::take(&mut self.versions)
    }

    /// The text as it would be without the change at `line`, for showing what was there. Unlike
    /// reverting, it says nothing and changes nothing. `None` while `path` has not been measured
    /// or the line has no change.
    #[must_use]
    pub fn text_before_change(&self, path: &Path, text: &str, line: usize) -> Option<String> {
        let entry = self.gutter.get(&path_key(path))?;
        let staged = entry.staged.as_deref().map_or("", String::as_str);
        line_diff::text_with_change_reverted(staged, text, line)
    }

    /// The editor's `text` with the change line `line` is in put back to git's lines, for the
    /// host to apply as one undoable replacement. `None` (and a note) when the line is in no change.
    pub fn text_with_change_reverted(
        &mut self,
        path: &Path,
        text: &str,
        line: usize,
    ) -> Option<String> {
        let entry = self.gutter.get(&path_key(path));
        let Some(staged) = entry.and_then(|entry| entry.staged.clone()) else {
            // All of it would count as the change, and nothing would be left.
            self.refuse("Git has no earlier version of this file to go back to.");
            return None;
        };
        let reverted = line_diff::text_with_change_reverted(&staged, text, line);
        if reverted.is_none() {
            self.refuse("There is no change on this line.");
        } else {
            self.last_notice = Some(Notice {
                text: "Reverted the change.".to_owned(),
                kind: NoticeKind::Info,
            });
            self.touched();
        }
        reverted
    }

    /// Drains opened 3-way merge sessions ready to attach to [`MergeConflictView`].
    pub fn take_merge_sessions(&mut self) -> Vec<MergeSessionData> {
        std::mem::take(&mut self.merge_sessions)
    }

    /// Asks the worker to check, without changing anything, that a merge result may still be
    /// written for `path`: the unmerged index stages equal `expected_stages` and the working-tree
    /// file still matches `expected_disk`. The answer arrives from [`Self::take_merge_results`]
    /// tagged with `ticket`. Returns `false` (nothing queued) when source control is disabled.
    pub fn verify_merge_save(
        &mut self,
        repo: PathBuf,
        path: PathBuf,
        expected_stages: Option<GitUnmergedFile>,
        expected_disk: DiskStamp,
        ticket: u64,
    ) -> bool {
        if !self.enabled {
            return false;
        }
        self.worker.send(VcsRequest::VerifyMergeSave {
            repo,
            path,
            expected_stages,
            expected_disk,
            ticket,
        });
        true
    }

    /// Asks the worker to re-verify and then stage (`git add`) the merge result the host wrote.
    /// `written` is the disk stamp of that written file. Returns `false` when disabled.
    pub fn stage_merge_resolution(
        &mut self,
        repo: PathBuf,
        path: PathBuf,
        expected_stages: Option<GitUnmergedFile>,
        written: DiskStamp,
        ticket: u64,
    ) -> bool {
        if !self.enabled {
            return false;
        }
        self.worker.send(VcsRequest::StageMergeResolution {
            repo,
            path,
            expected_stages,
            written,
            ticket,
        });
        true
    }

    /// Drains completed merge verification/staging results (never dropped as stale).
    pub fn take_merge_results(&mut self) -> Vec<MergeWorkResult> {
        std::mem::take(&mut self.merge_results)
    }

    /// Single entry point for explicit UI requests from tree rows, menus, commit box, or shortcuts.
    pub fn dispatch(&mut self, action: SourceControlAction) {
        match action {
            SourceControlAction::Refresh { repo } => self.request_refresh(repo),
            SourceControlAction::RefreshAll => self.request_refresh_all(),
            SourceControlAction::OpenDiff { repo, path, staged } => {
                self.request_diff(repo.clone(), path.clone(), staged);
                self.open_requests
                    .push(OpenRequest::Diff { repo, path, staged });
            }
            SourceControlAction::OpenFile { path } => {
                self.open_requests.push(OpenRequest::File(path));
            }
            SourceControlAction::Stage { repo, paths } => self.stage(repo, paths),
            SourceControlAction::Unstage { repo, paths } => self.unstage(repo, paths),
            SourceControlAction::Discard { repo, paths } => self.discard(repo, paths),
            SourceControlAction::Commit {
                repo,
                no_verify,
                sign_off,
            } => {
                let message = self.commit_draft_for(&repo).to_owned();
                if message.trim().is_empty() {
                    self.refuse(if self.amend {
                        "Enter the commit message to amend with."
                    } else {
                        "Enter a commit message before committing."
                    });
                } else if self.amend {
                    self.remember_message(&repo, &message);
                    self.amend(repo, message);
                } else {
                    self.commit(repo, message, no_verify, sign_off);
                }
            }
            SourceControlAction::CommitThen {
                repo,
                then,
                no_verify,
                sign_off,
            } => {
                let message = self.commit_draft_for(&repo).to_owned();
                if message.trim().is_empty() {
                    self.refuse("Enter a commit message before committing.");
                } else {
                    self.commit_then(repo, message, no_verify, sign_off, then);
                }
            }
            SourceControlAction::CommitAll { repo, paths, then, no_verify, sign_off } => {
                let message = self.commit_draft_for(&repo).to_owned();
                if message.trim().is_empty() {
                    self.refuse("Enter a commit message before committing.");
                } else {
                    self.commit_with(repo, message, paths, no_verify, sign_off, then);
                }
            }
            SourceControlAction::Amend { repo } => {
                let message = self.commit_draft_for(&repo).to_owned();
                if message.trim().is_empty() {
                    self.last_notice = Some(Notice {
                        text: "Enter a commit message before amending.".to_owned(),
                        kind: NoticeKind::Error,
                    });
                    self.touched();
                } else {
                    self.amend(repo, message);
                }
            }
            SourceControlAction::UndoLastCommit { repo } => self.undo_last_commit(repo),
            SourceControlAction::SwitchBranch { repo, name, kind } => {
                self.switch_branch(repo, name, kind)
            }
            SourceControlAction::CreateBranch { repo, name, at } => self.create_branch(repo, name, at),
            SourceControlAction::DeleteBranch { repo, name, force } => {
                self.delete_branch(repo, name, force)
            }
            SourceControlAction::RenameBranch { repo, from, to } => {
                self.rename_branch(repo, from, to)
            }
            SourceControlAction::LoadHistory {
                repo,
                revision,
                max_count,
            } => self.request_history(repo, revision, max_count),
            SourceControlAction::LoadFileHistory {
                repo,
                path,
                max_count,
            } => self.request_file_history(repo, path, max_count),
            SourceControlAction::LoadBlame {
                repo,
                path,
                text,
                version,
            } => self.request_blame(repo, path, text, version),
            SourceControlAction::LoadGraph {
                repo,
                revision,
                max_count,
            } => self.request_graph(repo, revision, max_count),
            SourceControlAction::ShowCommit { repo, hash } => self.show_commit(repo, hash),
            SourceControlAction::OpenOnTheWeb { repo } => self.open_on_the_web(repo),
            SourceControlAction::LoadStashes { repo } => self.request_stashes(repo),
            SourceControlAction::StashPush {
                repo,
                message,
                include_untracked,
            } => self.stash_push(repo, message, include_untracked),
            SourceControlAction::StashApply { repo, index } => self.stash_apply(repo, index),
            SourceControlAction::StashPop { repo, index } => self.stash_pop(repo, index),
            SourceControlAction::StashDrop { repo, index } => self.stash_drop(repo, index),
            SourceControlAction::StashShow { repo, index } => self.stash_show(repo, index),
            SourceControlAction::StagePatch { repo, patch } => self.stage_patch(repo, patch),
            SourceControlAction::UnstagePatch { repo, patch } => self.unstage_patch(repo, patch),
            SourceControlAction::RevertPatch { repo, patch } => self.revert_patch(repo, patch),
            SourceControlAction::OpenMerge { repo, path } => self.request_open_merge(repo, path),
            SourceControlAction::ContinueOperation { repo, operation } => {
                self.continue_operation(repo, operation)
            }
            SourceControlAction::AbortOperation { repo, operation } => {
                self.abort_operation(repo, operation)
            }
            SourceControlAction::InitRepository { folder } => self.init_repository(folder),
            SourceControlAction::SelectRepository { repo } => {
                self.set_active_repository(Some(repo));
            }
            SourceControlAction::Fetch { repo } => self.fetch(repo),
            SourceControlAction::Pull { repo, rebase } => self.pull(repo, rebase),
            SourceControlAction::Push { repo } => self.push(repo),
            SourceControlAction::Sync { repo } => self.sync(repo),
            SourceControlAction::SyncNow { repo, .. } => self.sync_now(repo),
            SourceControlAction::StashAndPull { repo } => self.stash_and_pull(repo),
            SourceControlAction::StashAndSwitch { repo, name, kind, brings } => {
                self.stash_and_switch(repo, name, kind, brings);
            }
            SourceControlAction::MergeBranch { repo, name } => self.merge_branch(repo, name),
            SourceControlAction::RebaseOnto { repo, name } => self.rebase_onto(repo, name),
            SourceControlAction::Rebase { plan } => self.rebase(plan),
            SourceControlAction::CreateTag {
                repo,
                name,
                message,
                at,
            } => self.create_tag(repo, name, message, at),
            SourceControlAction::DeleteTag { repo, name } => self.delete_tag(repo, name),
            SourceControlAction::CherryPick {
                repo,
                hash,
                subject,
            } => self.cherry_pick(repo, hash, subject),
            SourceControlAction::RevertCommit {
                repo,
                hash,
                subject,
            } => self.revert_commit(repo, hash, subject),
            SourceControlAction::StageLines {
                repo,
                path,
                start_line,
                end_line,
            } => self.stage_lines(repo, path, start_line, end_line),
            SourceControlAction::UnstageLines {
                repo,
                path,
                start_line,
                end_line,
            } => self.unstage_lines(repo, path, start_line, end_line),
            SourceControlAction::DiscardLines {
                repo,
                path,
                start_line,
                end_line,
            } => self.discard_lines(repo, path, start_line, end_line),
            SourceControlAction::SetAmend { amend } => self.set_amend(amend),
            SourceControlAction::RecallMessage { repo, older } => {
                self.recall_message(&repo, older);
            }
            SourceControlAction::PopLatestStash { repo } => self.pop_latest_stash(repo),
            SourceControlAction::ShowFailureDetails => self.show_failure_details(),
            SourceControlAction::TrustRepository { repo } => self.trust_repository(repo),
            SourceControlAction::AskForName { repo, name } => self.open_requests.push(OpenRequest::Name(repo, name)),
            SourceControlAction::Copy { text } => self.open_requests.push(OpenRequest::Copy(text)),
            SourceControlAction::Clone => self.open_requests.push(OpenRequest::Clone),
        }
    }

    /// The user says yes to the settings that the panel shows, and to nothing that has changed since.
    fn trust_repository(&mut self, repo: PathBuf) {
        let Some(asked) = self.repo(&repo).and_then(|state| state.asks.clone()) else { return };
        if let Err(why) = trust::give(&asked) {
            self.refuse(&format!("Hex can't keep that you trust this repository. {why}"));
        }
        self.request_refresh(repo);
    }

    /// The question to show now, if there is one.
    #[must_use]
    pub fn question(&self) -> Option<&Question> {
        self.questions.front()
    }

    /// Goes on with what waited for the answer, or gives it up.
    pub fn answer(&mut self, answer: Answer) {
        let Some(question) = self.questions.pop_front() else { return };
        let Question { repo, asked, requests } = question;
        match answer {
            Answer::Trust => {
                let kept = asked.iter().map(|asked| trust::give(asked)).fold(Ok(()), Result::and);
                if let Err(why) = kept {
                    self.refuse(&format!("Hex can't keep that you trust this. {why}"));
                } else if requests.is_empty() {
                    let text = "It is trusted now. Start it once more.".to_owned();
                    self.last_notice = Some(Notice { text, kind: NoticeKind::Info });
                }
                requests.into_iter().for_each(|request| self.worker.send(request));
            }
            Answer::WithoutHooks => {
                for request in requests {
                    self.worker.send(VcsRequest::WithoutHooks(Box::new(request)));
                }
            }
            Answer::Cancel => {
                for request in requests {
                    if let VcsRequest::StageMergeResolution { path, ticket, .. } = request {
                        let why = "The file is saved but not staged, since you cancelled it.";
                        let result = Err(MergeRefusal::new(MergeRefusalKind::Git, why));
                        self.merge_results.push(MergeWorkResult::Staged { repo: repo.clone(), path, ticket, result });
                    }
                }
                self.last_notice = Some(Notice { text: "Cancelled, git did nothing.".to_owned(), kind: NoticeKind::Info });
            }
        }
        self.touched();
    }

    /// Asks what has to be asked before something writes in `repo` that doesn't go through the worker. Whether it may
    /// start now.
    pub fn may_write(&mut self, repo: &Path) -> bool {
        let asked = trust::before_writing(repo, false, true);
        if asked.is_empty() {
            return true;
        }
        self.ask(repo.to_path_buf(), asked, None);
        false
    }

    fn ask(&mut self, repo: PathBuf, asked: Vec<Arc<Asked>>, request: Option<VcsRequest>) {
        // Several clicks behind each other wait for one answer.
        let is_same = |question: &&mut Question| question.repo == repo && question.asked == asked;
        match self.questions.iter_mut().find(is_same) {
            Some(question) => question.requests.extend(request),
            None => self.questions.push_back(Question { repo, asked, requests: request.into_iter().collect() }),
        }
        self.touched();
    }

    /// Non-blocking drain of completed background events. Returns `true` if UI state changed.
    pub fn pump(&mut self) -> bool {
        let mut came = false;
        for event in self.worker.drain() {
            came |= self.apply_event(event);
        }
        if came {
            self.changes += 1;
        }
        std::mem::take(&mut self.dirty) | came
    }

    /// Something else is to be shown.
    fn touched(&mut self) {
        self.dirty = true;
        self.changes += 1;
    }

    /// While it stays the same, so does everything that the panel says.
    pub(crate) const fn changes(&self) -> u64 {
        self.changes
    }

    fn apply_event(&mut self, event: VcsEvent) -> bool {
        match event {
            VcsEvent::Availability(installed) => {
                self.available = Some(installed);
                self.rows_changed();
                true
            }
            VcsEvent::NotTrusted { repo, asked } => {
                let key = path_key(&repo);
                self.busy.remove(&key);
                self.fetching.remove(&key);
                self.history.loading = false;
                self.diff.loading = false;
                self.blame.loading = false;
                self.graph.loading = false;
                self.stashes.loading = false;
                let Some(state) = self.repo_mut(&repo) else { return true };
                // What was read before may not be true any more, and nothing in it can be done.
                let new = RepositoryState::new(state.root.clone());
                let is_news = state.asks.as_ref() != Some(&asked);
                *state = RepositoryState { asks: Some(asked), status_serial: state.status_serial, ..new };
                if is_news {
                    self.news = Some(format!("Hex doesn't run git in {} yet. Source Control says why.", state.name()));
                    self.last_notice.take_if(|notice| !notice.is_error());
                }
                self.amend &= self.can_amend();
                true
            }
            VcsEvent::AsksFirst { repo, asked, request } => {
                self.ask(repo, asked, Some(*request));
                true
            }
            VcsEvent::Discovered { roots, generation } => {
                if generation < self.generation {
                    return false;
                }
                self.sync_repositories(roots);
                self.request_refresh_all();
                true
            }
            VcsEvent::StatusLoaded {
                repo,
                status,
                merge_message,
                has_remote,
                left_out,
                operation,
                generation,
            } => {
                if generation < self.generation {
                    return false;
                }
                let rk = path_key(&repo);
                let fetches = self.auto_fetch && has_remote;
                let hides_nothing = self.last_notice.as_ref().is_none_or(|notice| !notice.is_error());
                let mut is_stale = false;
                let is_known = if let Some(state) = self.repo_mut(&repo) {
                    state.status = Some(status);
                    state.asks = None;
                    state.loading = false;
                    is_stale = std::mem::take(&mut state.is_stale);
                    state.has_remote = has_remote;
                    state.operation = operation;
                    state.status_serial += 1;
                    let had_merge = state.merge_message.is_some();
                    state.merge_message = merge_message.clone();
                    state.before_push = left_out.told_of_push();
                    state.after_switch = left_out.told_of_switch();
                    let told = left_out.told(&state.name(), fetches);
                    // Behind an error it waits for the next status.
                    if told != state.left_out && (hides_nothing || told.is_none()) {
                        state.left_out.clone_from(&told);
                        if let Some(text) = told {
                            self.last_notice = Some(Notice { text, kind: NoticeKind::Info });
                        }
                    }
                    if !had_merge {
                        if let Some(msg) = merge_message {
                            self.commit_drafts.entry(rk).or_insert(msg);
                        }
                    }
                    true
                } else {
                    false
                };
                self.look_into_merge(&repo);
                if is_stale {
                    self.request_refresh(repo);
                }
                is_known
            }
            VcsEvent::MergeLookedInto { repo, commits, conflicts } => {
                let Some(state) = self.repo_mut(&repo) else { return false };
                let conflicts: HashMap<PathBuf, usize> = conflicts.into_iter().collect();
                let is_new = commits.is_some() || conflicts != state.conflicts;
                state.conflicts = conflicts;
                state.merge_commits = commits.or_else(|| state.merge_commits.take());
                if is_new {
                    self.rows_changed();
                }
                is_new
            }
            VcsEvent::RefsMoved { repo } => {
                self.request_refresh(repo);
                true
            }
            VcsEvent::RefsLoaded { repo, which, branches, tags, generation } => {
                if generation < self.generation {
                    // Something was done meanwhile, and who asked still waits.
                    if self.repo(&repo).is_some() {
                        self.request_refs(repo, which);
                    }
                    return false;
                }
                let Some(state) = self.repo_mut(&repo) else { return false };
                if which != Refs::Tags {
                    state.branches = branches;
                    state.branches_serial += 1;
                }
                if which != Refs::Branches {
                    state.tags = tags;
                    state.tags_serial += 1;
                }
                true
            }
            VcsEvent::HistoryLoaded {
                repo,
                revision,
                commits,
                generation,
            } => {
                let is_wanted = is_same(&self.history.repo, &repo) && self.history.revision == revision;
                if generation < self.generation && !is_wanted {
                    return false;
                }
                self.history.repo = Some(repo);
                self.history.revision = revision;
                self.history.commits = commits;
                self.history.loading = false;
                true
            }
            VcsEvent::FileHistoryLoaded {
                repo,
                path,
                commits,
                generation,
            } => {
                if generation < self.generation && !(is_same(&self.history.repo, &repo) && is_same(&self.history.file_path, &path)) {
                    return false;
                }
                self.history.repo = Some(repo);
                self.history.file_path = Some(path);
                self.history.file_commits = commits;
                self.history.loading = false;
                true
            }
            VcsEvent::LinkMade { link: Ok(link), then } => {
                let (request, done) = match then {
                    LinkUse::Copy => (OpenRequest::Copy(link.address), "Copied the permalink."),
                    LinkUse::Open => (OpenRequest::Browse(link.address), "Opened the page in the browser."),
                };
                self.open_requests.push(request);
                self.news = Some(link.note.map_or_else(|| done.to_owned(), |note| format!("{done} {note}")));
                true
            }
            VcsEvent::LinkMade { link: Err(why), .. } => {
                self.news = Some(why);
                true
            }
            VcsEvent::VersionsLoaded(versions) => {
                self.versions.push(versions);
                true
            }
            VcsEvent::DiffLoaded {
                repo,
                path,
                staged,
                before,
                after,
                unified,
                inline,
                binary,
                generation,
            } => {
                // What was asked for counts, whatever git was asked since. Dropping it would leave the diff loading for good.
                let is_wanted = is_same(&self.diff.repo, &repo) && is_same(&self.diff.path, &path) && self.diff.staged == staged;
                if generation < self.generation && !is_wanted {
                    return false;
                }
                self.diff.repo = Some(repo);
                self.diff.path = Some(path);
                self.diff.staged = staged;
                self.diff.before = before;
                self.diff.after = after;
                self.diff.unified = unified;
                self.diff.inline = Some(inline);
                self.diff.binary = binary;
                self.diff.active_change = 0;
                self.diff.loading = false;
                true
            }
            VcsEvent::BlameLoaded {
                repo,
                path,
                lines,
                version,
                generation,
            } => {
                if generation < self.generation && !(is_same(&self.blame.repo, &repo) && is_same(&self.blame.path, &path)) {
                    return false;
                }
                self.blame.repo = Some(repo);
                self.blame.path = Some(path);
                self.blame.lines = lines;
                self.blame.version = version;
                self.blame.loading = false;
                true
            }
            VcsEvent::GraphLoaded {
                repo,
                rows,
                max_count,
                generation,
            } => {
                // The answer for the repository on screen counts whatever else was asked for since:
                // dropping it would leave the graph loading for good.
                let shown = self.graph.repo.as_deref().map(path_key) == Some(path_key(&repo));
                if generation < self.generation && !shown {
                    return false;
                }
                self.graph.repo = Some(repo);
                self.graph.has_older = rows.len() >= max_count;
                self.graph.rows = rows;
                // One that was asked for before the older ones were has fewer.
                self.graph.loading = max_count < self.graph.limit;
                self.rows_changed();
                self.look_for_hash();
                true
            }
            VcsEvent::CommitShown { repo, shown } => {
                // The user asked for it, so a request that came after it doesn't take it away.
                let commit = Some(CommitChanges { repo, hash: shown.hash, files: shown.files });
                let stays = std::mem::take(&mut self.commit_stays);
                self.detail_previews.push(DetailPreview { name: shown.name, text: shown.text, commit, stays });
                true
            }
            VcsEvent::CommitVersionsLoaded(versions) => {
                self.commit_versions.push(versions);
                true
            }
            VcsEvent::CommitsFound { repo, hash, commits } => {
                if !is_same(&self.graph.repo, &repo) {
                    return false;
                }
                self.graph.by_hash = Some((hash, commits));
                self.rows_changed();
                true
            }
            VcsEvent::StashesLoaded {
                repo,
                entries,
                generation,
            } => {
                // As for the graph: a dropped answer would leave the list loading for good.
                let shown = self.stashes.repo.as_deref().map(path_key) == Some(path_key(&repo));
                if generation < self.generation && !shown {
                    return false;
                }
                self.stashes.repo = Some(repo);
                self.stashes.entries = entries;
                self.stashes.loading = false;
                self.rows_changed();
                true
            }
            VcsEvent::MergeOpened {
                session,
                generation: _,
            } => {
                // An explicit "open this conflict" click must not vanish because an unrelated
                // request bumped the generation while the session was being read.
                self.merge_sessions.push(session);
                true
            }
            VcsEvent::MergeSaveVerified {
                repo,
                path,
                ticket,
                result,
            } => {
                // Never gated on `generation`: dropping it would leave a save waiting forever.
                self.merge_results.push(MergeWorkResult::SaveVerified {
                    repo,
                    path,
                    ticket,
                    result,
                });
                true
            }
            VcsEvent::MergeResolutionStaged {
                repo,
                path,
                ticket,
                result,
            } => {
                if result.is_ok() {
                    self.request_refresh(repo.clone());
                }
                self.merge_results.push(MergeWorkResult::Staged {
                    repo,
                    path,
                    ticket,
                    result,
                });
                true
            }
            VcsEvent::ActionStarted { repo, action, text } => {
                self.busy.insert(path_key(&repo), text.clone());
                let _ = action;
                self.last_notice = Some(Notice {
                    text,
                    kind: NoticeKind::Info,
                });
                true
            }
            VcsEvent::BackgroundFetched { repo, error } => {
                self.fetching.remove(&path_key(&repo));
                // Quiet by design: a failed periodic fetch (offline, credentials) is not news.
                if error.is_none() {
                    self.request_refresh(repo);
                }
                true
            }
            VcsEvent::LinesMeasured {
                repo: _,
                path,
                staged,
                version,
                status_serial,
                hunks,
            } => {
                let key = path_key(&path);
                let next = {
                    let Some(entry) = self.gutter.get_mut(&key) else {
                        return false;
                    };
                    entry.inflight = false;
                    entry.staged = staged;
                    entry.staged_serial = Some(status_serial);
                    if entry.version.is_none_or(|known| version >= known) {
                        entry.version = Some(version);
                        entry.changes = line_diff::gutter_changes(&hunks);
                        entry.hunks = hunks;
                    }
                    entry.pending.take()
                };
                if let Some((pending_version, text)) = next {
                    self.request_gutter(&path, pending_version, text);
                }
                true
            }
            VcsEvent::RecentMessagesLoaded { repo, messages } => {
                let history = self.history_cursor.entry(path_key(&repo)).or_default();
                history.loading = false;
                history.loaded = true;
                // Messages committed with in this session are newer than what git listed.
                let mut merged = std::mem::take(&mut history.list);
                for message in messages {
                    if !merged.contains(&message) {
                        merged.push(message);
                    }
                }
                history.list = merged;
                true
            }
            VcsEvent::LastMessageLoaded { repo, message } => {
                let rk = path_key(&repo);
                let empty = self
                    .commit_drafts
                    .get(&rk)
                    .is_none_or(|d| d.trim().is_empty());
                if self.amend && empty {
                    if let Some(message) = message {
                        self.commit_drafts.insert(rk, message);
                    }
                }
                true
            }
            VcsEvent::ActionSucceeded {
                repo,
                action,
                summary,
                restored_message,
                generation,
            } => {
                let rk = path_key(&repo);
                if remote_action(action) {
                    self.busy.remove(&rk);
                }
                self.last_failure = None;
                if action == "git commit"
                    || action == "git commit --amend"
                    || action == "git commit, remote"
                {
                    self.commit_drafts.remove(&rk);
                    if action != "git commit, remote" || summary.starts_with("Committed") {
                        if let Some(history) = self.history_cursor.get_mut(&rk) {
                            history.cursor = None;
                        }
                    }
                    if action == "git commit --amend" {
                        self.amend = false;
                    }
                }
                if let Some(msg) = restored_message {
                    self.commit_drafts.insert(rk, msg);
                }
                self.last_notice = Some(Notice {
                    text: summary,
                    kind: NoticeKind::Info,
                });
                if generation >= self.generation || never_stale(action) {
                    if action == "git init" {
                        self.request_discovery();
                    } else if action.starts_with("git stash") {
                        self.request_stashes(repo.clone());
                        self.request_refresh(repo);
                    } else {
                        self.request_refresh(repo);
                    }
                }
                true
            }
            VcsEvent::StoppedOnConflicts { repo, action, summary, generation } => {
                let text = summary.clone();
                self.apply_event(VcsEvent::ActionSucceeded { repo, action, summary, restored_message: None, generation });
                self.last_notice = Some(Notice { text, kind: NoticeKind::Warning });
                true
            }
            VcsEvent::ActionFailed {
                repo,
                action,
                error,
                generation,
            } => {
                if remote_action(action) {
                    self.busy.remove(&path_key(&repo));
                }
                if action == "git status"
                    && let Some(state) = self.repo_mut(&repo)
                {
                    (state.loading, state.is_stale) = (false, false);
                }
                match action {
                    "git log --graph" => self.graph.loading = false,
                    "git stash list" => self.stashes.loading = false,
                    "git diff" => self.diff.loading = false,
                    "git blame" => self.blame.loading = false,
                    "git log" | "git log --follow" => self.history.loading = false,
                    _ => {}
                }
                if generation < self.generation && !never_stale(action) {
                    return false;
                }
                self.record_failure(&repo, action, &error);
                let told = self.last_failure.as_ref().filter(|failure| failure.is_in_words());
                let text = told.map_or_else(
                    || format!("{action} failed: {}", the_reason(&error)),
                    |failure| failure.sentence(),
                );
                self.last_notice = Some(Notice { text, kind: NoticeKind::Error });
                if self.last_failure.as_ref().is_some_and(|failure| failure.keeps_a_stash) {
                    self.request_stashes(repo.clone());
                    self.request_refresh(repo);
                } else if action.starts_with("git commit") {
                    // What was staged for it stays staged when a hook says no.
                    self.request_refresh(repo);
                }
                self.history.loading = false;
                self.diff.loading = false;
                self.blame.loading = false;
                self.graph.loading = false;
                self.stashes.loading = false;
                true
            }
        }
    }

    /// Updates the commit message draft for the active repository.
    pub fn set_commit_message(&mut self, message: String) {
        if let Some(repo) = self.active_repository().map(Path::to_path_buf) {
            self.commit_drafts.insert(path_key(&repo), message);
            self.touched();
        }
    }

    /// How long the first line of a message and the others may be before the panel says so.
    pub fn set_message_lengths(&mut self, subject: usize, line: usize) {
        self.message_lengths = [subject, line];
        self.touched();
    }

    pub(crate) fn message_lengths(&self) -> [usize; 2] {
        self.message_lengths
    }

    #[must_use]
    pub fn commit_draft_for(&self, repo: &Path) -> &str {
        self.commit_drafts
            .get(&path_key(repo))
            .map(String::as_str)
            .unwrap_or("")
    }

    pub fn set_smart_commit(&mut self, mode: SmartCommitMode) {
        self.smart_commit = mode;
        self.rows_changed();
        self.touched();
    }

    pub fn set_commit_flags(&mut self, no_verify: bool, sign_off: bool) {
        self.no_verify = no_verify;
        self.sign_off = sign_off;
        self.touched();
    }

    /// Sets the Source Control changes filter string.
    pub fn set_filter(&mut self, filter: String) {
        if self.filter != filter {
            self.filter = filter;
            self.rows_changed();
            self.touched();
            self.look_for_hash();
        }
    }

    #[must_use]
    pub fn filter(&self) -> &str {
        &self.filter
    }

    /// Says how far the merge editor is with its file, since the file itself has all conflicts until it is saved.
    pub fn set_open_merge(&mut self, open: Option<(PathBuf, usize, usize)>) {
        if self.open_merge != open {
            self.open_merge = open;
            self.touched();
            self.rows_changed();
        }
    }

    /// The files with conflicts, each with how many are left and how many there were where that is known.
    #[must_use]
    pub fn conflicts_left(&self, repository: &RepositoryState) -> Vec<(PathBuf, Option<(usize, usize)>)> {
        let files = repository.status.iter().flat_map(|status| status.files.values());
        let files = files.filter(|(_, state)| state.change == GitChange::Conflicted);
        let left = |path: &PathBuf| {
            let open = self.open_merge.as_ref().filter(|(of, ..)| path_key(of) == path_key(path));
            open.map(|(_, left, all)| (*left, *all)).or_else(|| repository.conflicts.get(path).map(|count| (*count, *count)))
        };
        files.map(|(path, _)| (path.clone(), left(path))).collect()
    }

    /// Asks for what the panel says about conflicts and about the two sides of a merge.
    fn look_into_merge(&mut self, repo: &Path) {
        let Some(state) = self.repo_mut(repo) else { return };
        let Some(status) = &state.status else { return };
        let files = status.files.values().filter(|(_, state)| state.change == GitChange::Conflicted);
        let files: Vec<PathBuf> = files.map(|(path, _)| path.clone()).collect();
        if state.operation != GitOperation::Merging {
            state.merge_commits = None;
        }
        if files.is_empty() {
            state.conflicts.clear();
        }
        let head = status.commit.clone().filter(|_| state.operation == GitOperation::Merging || !files.is_empty());
        let known = state.merge_commits.as_ref().map(|commits| commits.of.clone());
        if let Some(head) = head {
            self.worker.send(VcsRequest::LookIntoMerge { repo: repo.to_path_buf(), head, known, files });
        }
    }

    /// Returns the commit box view model for the active repository.
    #[must_use]
    pub fn commit_box(&self) -> CommitBoxState {
        let active = self.active_repository().and_then(|root| self.repo(root));
        let draft = active.map(|r| self.commit_draft_for(&r.root)).unwrap_or("");
        view::build_commit_box(
            active,
            draft,
            self.smart_commit,
            self.no_verify,
            self.sign_off,
            self.repos.len() > 1,
            self.amend,
            active
                .and_then(|r| self.busy.get(&path_key(&r.root)))
                .map(String::as_str),
        )
    }

    #[must_use]
    pub fn history(&self) -> &HistoryState {
        &self.history
    }

    #[must_use]
    pub fn diff_view(&self) -> &DiffState {
        &self.diff
    }

    /// What the versions of the comparison hold when they aren't texts.
    pub fn take_binary_versions(&mut self) -> Option<BinaryVersions> {
        self.diff.binary.take()
    }

    #[must_use]
    pub fn blame(&self) -> &BlameState {
        &self.blame
    }

    #[must_use]
    pub fn graph(&self) -> &GraphState {
        &self.graph
    }

    #[must_use]
    pub fn stashes(&self) -> &StashState {
        &self.stashes
    }

    /// Drains commit/stash text previews (`git show`, `git stash show -p`) for the host viewer.
    pub fn take_detail_previews(&mut self) -> Vec<DetailPreview> {
        std::mem::take(&mut self.detail_previews)
    }

    /// What is to be said in the status bar alone, once.
    pub fn take_news(&mut self) -> Option<String> {
        self.news.take()
    }

    #[must_use]
    pub fn last_notice(&self) -> Option<&Notice> {
        self.last_notice.as_ref()
    }

    /// What went wrong, when the last notice is about it.
    #[must_use]
    pub fn failure_told(&self) -> Option<&Failure> {
        let notice = self.last_notice.as_ref().filter(|notice| notice.is_error())?;
        self.last_failure.as_ref().filter(|failure| notice.text.ends_with(&failure.sentence()))
    }

    /// Somebody has read the notice.
    pub fn close_notice(&mut self) {
        if self.last_notice.take().is_some() {
            self.touched();
        }
    }

    /// What the slow step of a repository says about itself, such as `Pushing...`.
    #[must_use]
    pub fn busy_with(&self, repo: &Path) -> Option<&str> {
        self.busy.get(&path_key(repo)).map(String::as_str)
    }

    /// The commit or the stash that was asked for last gets a tab that stays.
    pub fn keep_commit(&mut self) {
        self.commit_stays = true;
    }

    /// The versions of files of a commit that were asked for.
    pub fn take_commit_versions(&mut self) -> Vec<CommitVersions> {
        std::mem::take(&mut self.commit_versions)
    }

    /// The comparison that was asked for last gets a tab that stays.
    pub fn keep_comparison(&mut self) {
        self.open_requests.push(OpenRequest::KeepDiff);
    }

    /// Drains pending file/diff open requests for the editor shell to handle.
    pub fn take_open_requests(&mut self) -> Vec<OpenRequest> {
        std::mem::take(&mut self.open_requests)
    }

    fn rows_changed(&mut self) {
        self.rows_revision = next_rows_revision();
    }

    /// While it stays the same, so do the files, commits and stashes that the panel lists.
    pub(crate) fn rows_revision(&self) -> u64 {
        self.rows_revision
    }

    fn bump_generation(&mut self) -> u64 {
        self.generation += 1;
        self.generation
    }

    fn sync_repositories(&mut self, roots: Vec<PathBuf>) {
        self.rows_changed();
        let mut old_by_key: HashMap<String, RepositoryState> = self
            .repos
            .drain(..)
            .map(|r| (path_key(&r.root), r))
            .collect();
        self.repo_indices.clear();
        for (idx, root) in roots.into_iter().enumerate() {
            let key = path_key(&root);
            let state = old_by_key
                .remove(&key)
                .unwrap_or_else(|| RepositoryState::new(root));
            self.repo_indices.insert(key, idx);
            self.repos.push(state);
        }
        if let Some(active) = &self.active_repo {
            if !self.repo_indices.contains_key(&path_key(active)) {
                self.active_repo = self.repos.first().map(|r| r.root.clone());
            }
        } else {
            self.active_repo = self.repos.first().map(|r| r.root.clone());
        }
    }

    fn repo(&self, root: &Path) -> Option<&RepositoryState> {
        let idx = *self.repo_indices.get(&path_key(root))?;
        self.repos.get(idx)
    }

    fn repo_mut(&mut self, root: &Path) -> Option<&mut RepositoryState> {
        self.rows_changed();
        let idx = *self.repo_indices.get(&path_key(root))?;
        self.repos.get_mut(idx)
    }
}

/// Whether an action name is one of the slow remote steps (the busy marker belongs to those only).
fn remote_action(action: &str) -> bool {
    action.starts_with("git fetch")
        || action.starts_with("git pull")
        || action.starts_with("git push")
        || action.starts_with("git commit, remote")
        || action.starts_with("git stash, git pull")
}

/// Whether an answer is about the folder or file that was asked for last.
fn is_same(asked: &Option<PathBuf>, of: &Path) -> bool {
    asked.as_deref().is_some_and(|asked| path_key(asked) == path_key(of))
}

/// Actions whose answer must never be dropped as stale: the user asked for them and is waiting.
fn never_stale(action: &str) -> bool {
    remote_action(action)
        || matches!(
            action,
            "git diff"
                | "git merge"
                | "git rebase"
                | "git cherry-pick"
                | "git revert"
                | "git tag"
                | "git tag -d"
                | "git update-index"
                | "git stash, git switch"
                | "git stash"
                | "git stash apply"
                | "git stash pop"
                | "git stash drop"
                | "git switch"
                | "git switch -c"
                | "git branch -d"
                | "git branch -m"
                | "git continue"
                | "git abort"
        )
}

/// The line of git's words that says why it failed. Warnings, hints and the address it talks to
/// come before it.
fn the_reason(error: &str) -> &str {
    let lines = || error.lines().map(str::trim).filter(|line| !line.is_empty());
    let starts = |line: &str, with: &[&str]| with.iter().any(|start| line.starts_with(start));
    lines()
        .find(|line| starts(line, &["! ["]))
        .or_else(|| lines().find(|line| starts(line, &["fatal:", "error:"])))
        .or_else(|| lines().find(|line| !starts(line, &["warning:", "hint:", "To ", "From "])))
        .unwrap_or(error.trim())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;
    use std::time::{Duration, Instant};

    fn git(folder: &Path, arguments: &[&str]) {
        let done = Command::new("git")
            .args(["-c", "user.name=T", "-c", "user.email=t@example.com"])
            .args(["-c", "commit.gpgsign=false"])
            .args(arguments)
            .current_dir(folder)
            .output()
            .unwrap();
        assert!(done.status.success(), "git {arguments:?}: {done:?}");
    }

    /// Runs the controller's frames until `done` says so.
    fn wait(vcs: &mut SourceControl, what: &str, done: impl Fn(&SourceControl) -> bool) {
        let start = Instant::now();
        while !done(vcs) {
            assert!(start.elapsed() < Duration::from_secs(30), "no {what}");
            vcs.tick(Instant::now());
            vcs.pump();
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn subjects(vcs: &SourceControl) -> Vec<&str> {
        let rows = vcs.graph().rows.iter();
        rows.map(|row| row.commit.subject.as_str()).collect()
    }

    #[test]
    fn the_line_about_what_is_left_out_waits_behind_an_error() {
        let folder = std::env::temp_dir().join(format!("hex-left-out-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        git(&folder, &["init", "-q", "-b", "main"]);
        git(&folder, &["commit", "-q", "--allow-empty", "-m", "one"]);
        let mut vcs = SourceControl::new();
        vcs.attach_workspace(vec![folder.clone()]);
        wait(&mut vcs, "status", |vcs| vcs.repositories().first().is_some_and(|repo| repo.status.is_some()));

        trust::switch_off(true);
        git(&folder, &["config", "filter.x.clean", "cat"]);
        let repo = vcs.repositories()[0].root.clone();
        let looked = |vcs: &mut SourceControl| {
            let event = VcsEvent::StatusLoaded {
                repo: repo.clone(),
                status: repository::GitRepository::new(&repo).status().unwrap(),
                merge_message: None,
                has_remote: false,
                left_out: guard::LeftOut::of(&repo),
                operation: repository::GitRepository::new(&repo).standing().operation,
                generation: vcs.generation,
            };
            vcs.apply_event(event);
        };
        vcs.last_notice = Some(Notice { text: "It went wrong".to_owned(), kind: NoticeKind::Error });
        looked(&mut vcs);
        assert_eq!(vcs.last_notice().unwrap().text, "It went wrong");
        vcs.last_notice = None;
        looked(&mut vcs);
        assert!(vcs.last_notice().unwrap().text.contains("filter.x.clean"));
        // Once is enough.
        vcs.last_notice = None;
        looked(&mut vcs);
        assert!(vcs.last_notice().is_none());
        trust::switch_off(false);
        drop(vcs);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn the_repository_of_a_closed_folder_is_gone_at_once() {
        let folder = std::env::temp_dir().join(format!("hex-closed-folder-{}", std::process::id()));
        let inside = folder.join("part");
        std::fs::create_dir_all(&inside).unwrap();
        git(&folder, &["init", "-q", "-b", "main"]);
        let mut vcs = SourceControl::new();
        vcs.attach_workspace(vec![inside.clone()]);
        wait(&mut vcs, "status", |vcs| vcs.repositories().first().is_some_and(|repo| repo.status.is_some()));
        vcs.attach_workspace(vec![folder.clone()]);
        assert!(vcs.repositories()[0].status.is_some(), "it is the same repository, so nothing blinks");
        vcs.attach_workspace(Vec::new());
        assert!(vcs.repositories().is_empty() && vcs.active_repository().is_none());
        drop(vcs);
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// Git is asked for something else before the answer is there, as each action and each look for repositories does.
    #[test]
    fn a_diff_that_was_asked_for_comes_whatever_git_is_asked_next() {
        let folder = std::env::temp_dir().join(format!("hex-diff-asked-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        git(&folder, &["init", "-q", "-b", "main"]);
        std::fs::write(folder.join("one.txt"), "one\n").unwrap();
        git(&folder, &["add", "one.txt"]);
        git(&folder, &["commit", "-q", "-m", "one"]);
        std::fs::write(folder.join("one.txt"), "two\n").unwrap();
        let mut vcs = SourceControl::new();
        vcs.attach_workspace(vec![folder.clone()]);
        wait(&mut vcs, "status", |vcs| vcs.repositories().first().is_some_and(|repo| repo.status.is_some()));
        let repo = vcs.repositories()[0].root.clone();
        let file = repo.join("one.txt");

        vcs.request_blame(repo.clone(), file.clone(), "two\n".to_owned(), 1);
        vcs.request_file_history(repo.clone(), file.clone(), 10);
        vcs.request_diff(repo.clone(), file.clone(), false);
        vcs.request_discovery();
        wait(&mut vcs, "diff", |vcs| !vcs.diff_view().loading);
        assert_eq!((vcs.diff_view().before.trim(), vcs.diff_view().after.trim()), ("one", "two"));
        wait(&mut vcs, "history", |vcs| !vcs.history().loading && !vcs.blame().loading);

        // The answer about a file that nobody looks at any more is still dropped.
        vcs.diff.path = Some(repo.join("other.txt"));
        let late = VcsEvent::DiffLoaded {
            repo,
            path: file,
            staged: false,
            before: String::new(),
            after: "late".to_owned(),
            unified: Default::default(),
            inline: vcs.diff_view().inline.clone().unwrap(),
            binary: None,
            generation: vcs.generation - 1,
        };
        assert!(!vcs.apply_event(late));
        assert_eq!(vcs.diff_view().after.trim(), "two");
        drop(vcs);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn the_page_of_a_branch_opens_where_the_branch_follows_one() {
        let folder = std::env::temp_dir().join(format!("hex-web-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        git(&folder, &["init", "-q", "-b", "main"]);
        git(&folder, &["commit", "-q", "--allow-empty", "-m", "one"]);
        git(&folder, &["remote", "add", "origin", "https://github.com/a/b.git"]);
        git(&folder, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
        let mut vcs = SourceControl::new();
        vcs.attach_workspace(vec![folder.clone()]);
        wait(&mut vcs, "status", |vcs| vcs.repositories().first().is_some_and(|repo| repo.status.is_some()));
        let repo = vcs.repositories()[0].root.clone();
        vcs.dispatch(SourceControlAction::OpenOnTheWeb { repo: repo.clone() });
        wait(&mut vcs, "answer", |vcs| vcs.news.is_some());
        assert!(vcs.take_news().unwrap().contains("isn't on 'origin' yet"));
        assert_eq!(vcs.take_open_requests(), []);

        git(&folder, &["branch", "-q", "--set-upstream-to=origin/main"]);
        vcs.request_refresh_all();
        let follows = |vcs: &SourceControl| vcs.repositories()[0].status.as_ref().is_some_and(|status| status.upstream.is_some());
        wait(&mut vcs, "remote branch", follows);
        vcs.dispatch(SourceControlAction::OpenOnTheWeb { repo });
        wait(&mut vcs, "page", |vcs| vcs.news.is_some());
        assert_eq!(vcs.take_open_requests(), [OpenRequest::Browse("https://github.com/a/b/tree/main".to_owned())]);
        drop(vcs);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn an_outside_commit_wakes_a_window_that_draws_no_frames() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let folder = std::env::temp_dir().join(format!("hex-wake-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        git(&folder, &["init", "-q", "-b", "main"]);
        git(&folder, &["commit", "-q", "--allow-empty", "-m", "one"]);

        // The folder of the last session starts the thread before the window has a wake to give.
        let mut vcs = SourceControl::new();
        vcs.attach_workspace(vec![folder.clone()]);
        assert!(!vcs.has_wake_callback());
        let wakes = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&wakes);
        vcs.set_wake_callback(Arc::new(move || {
            counted.fetch_add(1, Ordering::SeqCst);
        }));
        wait(&mut vcs, "repository", |v| {
            let root = v.active_repository();
            root.is_some_and(|r| v.repo(r).is_some_and(|r| r.status.is_some()))
        });
        let root = vcs.active_repository().unwrap().to_path_buf();
        vcs.request_graph(root, None, GRAPH_COMMITS);
        wait(&mut vcs, "graph", |v| subjects(v) == ["one"]);
        std::thread::sleep(Duration::from_millis(500));
        vcs.pump();

        // No tick and no pump from here on, as in an idle window.
        let before = wakes.load(Ordering::SeqCst);
        git(&folder, &["commit", "-q", "--allow-empty", "-m", "two"]);
        let start = Instant::now();
        while wakes.load(Ordering::SeqCst) == before {
            assert!(start.elapsed() < Duration::from_secs(30), "no wake");
            std::thread::sleep(Duration::from_millis(20));
        }
        wait(&mut vcs, "second commit", |v| subjects(v) == ["two", "one"]);
        drop(vcs);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn the_graph_and_stashes_follow_commits_checkouts_and_stashes_made_outside() {
        let folder = std::env::temp_dir().join(format!("hex-graph-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        git(&folder, &["init", "-q", "-b", "main"]);
        git(&folder, &["commit", "-q", "--allow-empty", "-m", "one"]);

        let mut vcs = SourceControl::new();
        vcs.attach_workspace(vec![folder.clone()]);
        wait(&mut vcs, "repository", |v| {
            let root = v.active_repository();
            root.is_some_and(|r| v.repo(r).is_some_and(|r| r.status.is_some()))
        });
        let root = vcs.active_repository().unwrap().to_path_buf();
        vcs.request_graph(root.clone(), None, GRAPH_COMMITS);
        vcs.request_stashes(root.clone());
        wait(&mut vcs, "first graph", |v| subjects(v) == ["one"]);

        git(&folder, &["commit", "-q", "--allow-empty", "-m", "two"]);
        wait(&mut vcs, "second commit", |v| subjects(v) == ["two", "one"]);
        git(&folder, &["checkout", "-q", "HEAD~1"]);
        wait(&mut vcs, "checkout", |v| {
            let rows = &v.graph().rows;
            rows.iter()
                .any(|r| r.commit.subject == "one" && r.commit.is_head)
        });

        std::fs::write(folder.join("a.txt"), "a").unwrap();
        git(&folder, &["add", "a.txt"]);
        git(&folder, &["stash", "push", "-q", "-m", "later"]);
        wait(&mut vcs, "stash", |v| v.stashes().entries.len() == 1);

        // An explicit refresh loads it again, and an answer overtaken by another request still ends the loading.
        vcs.request_refresh_all();
        assert!(vcs.graph().loading && vcs.stashes().loading);
        vcs.bump_generation();
        wait(&mut vcs, "answers after a newer request", |v| {
            !v.graph().loading && !v.stashes().loading
        });
        drop(vcs);
        let _ = std::fs::remove_dir_all(&folder);
    }
}
