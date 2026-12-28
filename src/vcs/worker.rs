//! Lazy-spawned background worker for non-blocking Git operations.
//!
//! No thread or subprocess is ever started until the UI submits a request. Results arrive over an
//! `mpsc` channel and trigger an optional wake callback (`WindowManager::wake`).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use super::blame::GitBlameLine;
use super::trust::{self, Asked, Verdict};
use super::commits::{ChangedFile, CommitVersions, ShownCommit};
use super::diff::{DiffHunk, DiffText, UnifiedDiff};
use super::graph::{GitGraphCommit, GitGraphRow};
use super::guard::LeftOut;
use super::line_diff::{self, StructuralDiff};
use super::merge::{
    DiskStamp, GitOperation, GitUnmergedFile, MergeRefusal, MergeRefusalKind, MergeSessionData,
};
use super::merge_sides::{MergeCommits, conflicts_in};
use super::permalink::{LinkUse, LinkedPage, Permalink, page_of};
use super::{guard, process};
use super::rebase::{RebasePlan, execute_rebase};
use super::refs::RefsStamp;
use super::repository::{BinaryVersions, GitRepository, Refs, Standing};
use super::stash::GitStashEntry;
use super::status::{
    GitBranch, GitCommitOfFile, GitLogCommit, GitStatus, GitTag, discover_repositories,
};
use super::view::{CommitThen, RefKind, RemotePlan};
use crate::words::counted;

/// Callback invoked after the worker enqueues a [`VcsEvent`] to wake the UI event loop.
pub type WakeCallback = Arc<dyn Fn() + Send + Sync>;

/// The wake callback as the thread sees it. The window hands it over on its first frame, and the
/// folder of the last session starts the thread before that.
type WakeSlot = Arc<OnceLock<WakeCallback>>;

/// Explicit request sent from the UI thread to the background VCS worker.
#[derive(Debug)]
pub enum VcsRequest {
    Discover {
        paths: Vec<PathBuf>,
        generation: u64,
    },
    RefreshStatus {
        repo: PathBuf,
        generation: u64,
    },
    LoadRefs {
        repo: PathBuf,
        which: Refs,
        generation: u64,
    },
    LoadHistory {
        repo: PathBuf,
        revision: String,
        max_count: usize,
        generation: u64,
    },
    LoadFileHistory {
        repo: PathBuf,
        path: PathBuf,
        max_count: usize,
        generation: u64,
    },
    LoadDiff {
        repo: PathBuf,
        path: PathBuf,
        staged: bool,
        generation: u64,
    },
    Stage {
        repo: PathBuf,
        paths: Vec<PathBuf>,
        generation: u64,
    },
    Unstage {
        repo: PathBuf,
        paths: Vec<PathBuf>,
        generation: u64,
    },
    Discard {
        repo: PathBuf,
        paths: Vec<PathBuf>,
        generation: u64,
    },
    Commit {
        repo: PathBuf,
        message: String,
        /// Staged first, for a commit of everything.
        paths: Vec<PathBuf>,
        no_verify: bool,
        sign_off: bool,
        then: CommitThen,
        plan: RemotePlan,
        generation: u64,
    },
    Amend {
        repo: PathBuf,
        message: String,
        generation: u64,
    },
    UndoLastCommit {
        repo: PathBuf,
        generation: u64,
    },
    SwitchBranch {
        repo: PathBuf,
        name: String,
        kind: RefKind,
        generation: u64,
    },
    CreateBranch {
        repo: PathBuf,
        name: String,
        at: Option<String>,
        generation: u64,
    },
    DeleteBranch {
        repo: PathBuf,
        name: String,
        force: bool,
        generation: u64,
    },
    RenameBranch {
        repo: PathBuf,
        from: String,
        to: String,
        generation: u64,
    },
    InitRepository {
        folder: PathBuf,
        generation: u64,
    },
    LoadBlame {
        repo: PathBuf,
        path: PathBuf,
        text: String,
        version: u64,
        generation: u64,
    },
    LoadGraph {
        repo: PathBuf,
        revision: Option<String>,
        max_count: usize,
        generation: u64,
    },
    ShowCommit {
        repo: PathBuf,
        hash: String,
        generation: u64,
    },
    /// Reads the two versions of a file that a commit changed.
    LoadCommitVersions {
        repo: PathBuf,
        commit: String,
        file: ChangedFile,
    },
    /// Looks in all of the history for the commits whose hash starts like this.
    FindCommits {
        repo: PathBuf,
        hash: String,
    },
    MakeLink {
        repo: PathBuf,
        page: LinkedPage,
        then: LinkUse,
    },
    LoadStashes {
        repo: PathBuf,
        generation: u64,
    },
    StashPush {
        repo: PathBuf,
        message: Option<String>,
        include_untracked: bool,
        generation: u64,
    },
    StashApply {
        repo: PathBuf,
        index: usize,
        generation: u64,
    },
    StashPop {
        repo: PathBuf,
        index: usize,
        generation: u64,
    },
    StashDrop {
        repo: PathBuf,
        index: usize,
        generation: u64,
    },
    StashShow {
        repo: PathBuf,
        index: usize,
        generation: u64,
    },
    StagePatch {
        repo: PathBuf,
        patch: String,
        generation: u64,
    },
    UnstagePatch {
        repo: PathBuf,
        patch: String,
        generation: u64,
    },
    RevertPatch {
        repo: PathBuf,
        patch: String,
        generation: u64,
    },
    OpenMerge {
        repo: PathBuf,
        path: PathBuf,
        generation: u64,
    },
    ContinueOperation {
        repo: PathBuf,
        operation: GitOperation,
        generation: u64,
    },
    AbortOperation {
        repo: PathBuf,
        operation: GitOperation,
        generation: u64,
    },
    /// Read-only: checks the index stages and working-tree file before a merge result is written.
    VerifyMergeSave {
        repo: PathBuf,
        path: PathBuf,
        expected_stages: Option<GitUnmergedFile>,
        expected_disk: DiskStamp,
        ticket: u64,
    },
    /// Re-verifies, then stages exactly the merge result the host just wrote (`git add`).
    StageMergeResolution {
        repo: PathBuf,
        path: PathBuf,
        expected_stages: Option<GitUnmergedFile>,
        written: DiskStamp,
        ticket: u64,
    },
    /// `unattended` is the periodic background fetch: no progress note, failures stay quiet.
    Fetch {
        repo: PathBuf,
        unattended: bool,
        generation: u64,
    },
    Pull {
        repo: PathBuf,
        plan: RemotePlan,
        generation: u64,
    },
    Push {
        repo: PathBuf,
        plan: RemotePlan,
        generation: u64,
    },
    /// A pull and then a push.
    Sync {
        repo: PathBuf,
        plan: RemotePlan,
        generation: u64,
    },
    /// Stash everything (untracked too), pull, pop the stash again.
    StashAndPull {
        repo: PathBuf,
        plan: RemotePlan,
        message: String,
        generation: u64,
    },
    /// Stash everything (untracked too) and switch. The changes come back if the switch fails, or on the other branch
    /// if `brings` says so.
    StashAndSwitch {
        repo: PathBuf,
        name: String,
        kind: RefKind,
        brings: bool,
        message: String,
        generation: u64,
    },
    MergeBranch {
        repo: PathBuf,
        name: String,
        generation: u64,
    },
    /// Rebases commits after the plan that somebody made.
    Rebase {
        plan: RebasePlan,
        generation: u64,
    },
    RebaseOnto {
        repo: PathBuf,
        name: String,
        generation: u64,
    },
    CreateTag {
        repo: PathBuf,
        name: String,
        message: Option<String>,
        at: Option<String>,
        generation: u64,
    },
    DeleteTag {
        repo: PathBuf,
        name: String,
        generation: u64,
    },
    CherryPick {
        repo: PathBuf,
        hash: String,
        subject: String,
        generation: u64,
    },
    RevertCommit {
        repo: PathBuf,
        hash: String,
        subject: String,
        generation: u64,
    },
    /// Writes `text` into the index as the staged version of `path`, for a single change. Nothing is written when
    /// another version than `was` is staged by now.
    StageText {
        repo: PathBuf,
        path: PathBuf,
        was: String,
        text: String,
        summary: &'static str,
        generation: u64,
    },
    /// Reads the two versions of `path` that a comparison shows once more.
    LoadVersions {
        repo: PathBuf,
        path: PathBuf,
        staged: bool,
    },
    /// Counts the conflicts in `files`, and reads the commits of both sides of a merge if they aren't those between `known`.
    LookIntoMerge {
        repo: PathBuf,
        head: String,
        known: Option<[String; 2]>,
        files: Vec<PathBuf>,
    },
    /// Measures the editor's `text` against Git's copy of `path` for the gutter. `staged` is the
    /// copy the host already holds; with `read_staged` the worker reads it from the index first.
    MeasureLines {
        repo: PathBuf,
        path: PathBuf,
        staged: Option<Arc<String>>,
        read_staged: bool,
        text: String,
        version: u64,
        status_serial: u64,
        structural: Option<Arc<dyn StructuralDiff>>,
    },
    LoadRecentMessages {
        repo: PathBuf,
        generation: u64,
    },
    /// The last commit's message, for the amend box.
    LoadLastMessage {
        repo: PathBuf,
        generation: u64,
    },
    /// What it holds, with the hooks of the project left out.
    WithoutHooks(Box<VcsRequest>),
    Shutdown,
}

impl VcsRequest {
    /// The repository it is for. There is no `_` arm for the same reason as in [`Self::must_finish`].
    #[must_use]
    pub fn repo(&self) -> Option<&Path> {
        match self {
            Self::RefreshStatus { repo, .. }
            | Self::LoadRefs { repo, .. }
            | Self::LoadHistory { repo, .. }
            | Self::LoadFileHistory { repo, .. }
            | Self::LoadDiff { repo, .. }
            | Self::LoadVersions { repo, .. }
            | Self::LookIntoMerge { repo, .. }
            | Self::Stage { repo, .. }
            | Self::Unstage { repo, .. }
            | Self::Discard { repo, .. }
            | Self::Commit { repo, .. }
            | Self::Amend { repo, .. }
            | Self::UndoLastCommit { repo, .. }
            | Self::SwitchBranch { repo, .. }
            | Self::CreateBranch { repo, .. }
            | Self::DeleteBranch { repo, .. }
            | Self::RenameBranch { repo, .. }
            | Self::LoadBlame { repo, .. }
            | Self::LoadGraph { repo, .. }
            | Self::ShowCommit { repo, .. }
            | Self::LoadCommitVersions { repo, .. }
            | Self::FindCommits { repo, .. }
            | Self::MakeLink { repo, .. }
            | Self::LoadStashes { repo, .. }
            | Self::StashPush { repo, .. }
            | Self::StashApply { repo, .. }
            | Self::StashPop { repo, .. }
            | Self::StashDrop { repo, .. }
            | Self::StashShow { repo, .. }
            | Self::StagePatch { repo, .. }
            | Self::UnstagePatch { repo, .. }
            | Self::RevertPatch { repo, .. }
            | Self::OpenMerge { repo, .. }
            | Self::ContinueOperation { repo, .. }
            | Self::AbortOperation { repo, .. }
            | Self::VerifyMergeSave { repo, .. }
            | Self::StageMergeResolution { repo, .. }
            | Self::Fetch { repo, .. }
            | Self::Pull { repo, .. }
            | Self::Push { repo, .. }
            | Self::Sync { repo, .. }
            | Self::StashAndPull { repo, .. }
            | Self::StashAndSwitch { repo, .. }
            | Self::MergeBranch { repo, .. }
            | Self::RebaseOnto { repo, .. }
            | Self::Rebase { plan: RebasePlan { repo, .. }, .. }
            | Self::CreateTag { repo, .. }
            | Self::DeleteTag { repo, .. }
            | Self::CherryPick { repo, .. }
            | Self::RevertCommit { repo, .. }
            | Self::StageText { repo, .. }
            | Self::MeasureLines { repo, .. }
            | Self::LoadRecentMessages { repo, .. }
            | Self::LoadLastMessage { repo, .. } => Some(repo),
            Self::WithoutHooks(request) => request.repo(),
            Self::Discover { .. } | Self::InitRepository { .. } | Self::Shutdown => None,
        }
    }

    /// Whether it sends something to a remote.
    #[must_use]
    pub fn pushes(&self) -> bool {
        match self {
            Self::Push { .. } | Self::Sync { .. } => true,
            Self::Commit { then, .. } => *then != CommitThen::Nothing,
            Self::WithoutHooks(request) => request.pushes(),
            _ => false,
        }
    }

    /// What a button says that goes on with it.
    #[must_use]
    pub fn doing(&self) -> &'static str {
        match self {
            Self::Commit { .. } | Self::Amend { .. } => "Commit",
            Self::Push { .. } => "Push",
            Self::Pull { .. } | Self::StashAndPull { .. } => "Pull",
            Self::Sync { .. } => "Sync",
            Self::Fetch { .. } => "Fetch",
            Self::SwitchBranch { .. } | Self::StashAndSwitch { .. } => "Switch",
            Self::MergeBranch { .. } => "Merge",
            Self::RebaseOnto { .. } | Self::Rebase { .. } => "Rebase",
            Self::WithoutHooks(request) => request.doing(),
            _ => "Continue",
        }
    }

    /// Whether this changes the repository or its remotes, or was asked for by the user in a way
    /// that must be finished. Such a request always runs to its end, also while Hex closes; the
    /// others only read and are dropped then. There is no `_` arm on purpose: whoever adds a
    /// request decides which it is.
    #[must_use]
    pub fn must_finish(&self) -> bool {
        match self {
            Self::Discover { .. }
            | Self::RefreshStatus { .. }
            | Self::LoadRefs { .. }
            | Self::LoadHistory { .. }
            | Self::LoadFileHistory { .. }
            | Self::LoadDiff { .. }
            | Self::LoadVersions { .. }
            | Self::LookIntoMerge { .. }
            | Self::LoadBlame { .. }
            | Self::LoadGraph { .. }
            | Self::ShowCommit { .. }
            | Self::LoadCommitVersions { .. }
            | Self::FindCommits { .. }
            | Self::MakeLink { .. }
            | Self::LoadStashes { .. }
            | Self::StashShow { .. }
            | Self::OpenMerge { .. }
            | Self::VerifyMergeSave { .. }
            | Self::MeasureLines { .. }
            | Self::LoadRecentMessages { .. }
            | Self::LoadLastMessage { .. }
            | Self::Shutdown => false,
            // The periodic fetch comes round again; one the user asked for is finished.
            Self::Fetch { unattended, .. } => !*unattended,
            Self::WithoutHooks(request) => request.must_finish(),
            Self::Stage { .. }
            | Self::Unstage { .. }
            | Self::Discard { .. }
            | Self::Commit { .. }
            | Self::Amend { .. }
            | Self::UndoLastCommit { .. }
            | Self::SwitchBranch { .. }
            | Self::CreateBranch { .. }
            | Self::DeleteBranch { .. }
            | Self::RenameBranch { .. }
            | Self::InitRepository { .. }
            | Self::StashPush { .. }
            | Self::StashApply { .. }
            | Self::StashPop { .. }
            | Self::StashDrop { .. }
            | Self::StagePatch { .. }
            | Self::UnstagePatch { .. }
            | Self::RevertPatch { .. }
            | Self::ContinueOperation { .. }
            | Self::AbortOperation { .. }
            | Self::StageMergeResolution { .. }
            | Self::Pull { .. }
            | Self::Push { .. }
            | Self::Sync { .. }
            | Self::StashAndPull { .. }
            | Self::StashAndSwitch { .. }
            | Self::MergeBranch { .. }
            | Self::RebaseOnto { .. }
            | Self::Rebase { .. }
            | Self::CreateTag { .. }
            | Self::DeleteTag { .. }
            | Self::CherryPick { .. }
            | Self::RevertCommit { .. }
            | Self::StageText { .. } => true,
        }
    }
}

/// Two versions of a file as Git has them, or as Git and the folder have them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileVersions {
    pub path: PathBuf,
    /// The last commit and what is staged. Otherwise what is staged and the file in the folder.
    pub staged: bool,
    pub before: String,
    pub after: String,
    /// What the versions hold when they aren't texts. `before` and `after` are empty then.
    pub binary: Option<BinaryVersions>,
}

/// Event delivered back to the UI thread when a background request completes.
#[derive(Debug)]
pub enum VcsEvent {
    Availability(bool),
    /// Git isn't started for this repository before the user trusts its settings.
    NotTrusted {
        repo: PathBuf,
        asked: Arc<Asked>,
    },
    /// What the user wants would run hooks, or git would go into a repository, that nobody has trusted. The request
    /// comes back, so that it can go on after the answer.
    AsksFirst {
        repo: PathBuf,
        asked: Vec<Arc<Asked>>,
        request: Box<VcsRequest>,
    },
    Discovered {
        roots: Vec<PathBuf>,
        generation: u64,
    },
    StatusLoaded {
        repo: PathBuf,
        status: GitStatus,
        merge_message: Option<String>,
        has_remote: bool,
        left_out: LeftOut,
        operation: GitOperation,
        generation: u64,
    },
    RefsLoaded {
        repo: PathBuf,
        which: Refs,
        branches: Vec<GitBranch>,
        tags: Vec<GitTag>,
        generation: u64,
    },
    HistoryLoaded {
        repo: PathBuf,
        revision: String,
        commits: Vec<GitLogCommit>,
        generation: u64,
    },
    FileHistoryLoaded {
        repo: PathBuf,
        path: PathBuf,
        commits: Vec<GitCommitOfFile>,
        generation: u64,
    },
    DiffLoaded {
        repo: PathBuf,
        path: PathBuf,
        staged: bool,
        before: String,
        after: String,
        unified: UnifiedDiff,
        inline: DiffText,
        /// What the versions hold when they aren't texts.
        binary: Option<BinaryVersions>,
        generation: u64,
    },
    VersionsLoaded(FileVersions),
    MergeLookedInto {
        repo: PathBuf,
        /// Nothing when they are the known ones.
        commits: Option<MergeCommits>,
        conflicts: Vec<(PathBuf, usize)>,
    },
    LinkMade {
        link: Result<Permalink, String>,
        then: LinkUse,
    },
    BlameLoaded {
        repo: PathBuf,
        path: PathBuf,
        lines: Vec<GitBlameLine>,
        version: u64,
        generation: u64,
    },
    GraphLoaded {
        repo: PathBuf,
        rows: Vec<GitGraphRow>,
        /// How many were asked for. There can be more when there are so many.
        max_count: usize,
        generation: u64,
    },
    /// A commit or a stash as a text.
    CommitShown {
        repo: PathBuf,
        shown: ShownCommit,
    },
    CommitVersionsLoaded(CommitVersions),
    CommitsFound {
        repo: PathBuf,
        hash: String,
        commits: Vec<GitGraphCommit>,
    },
    StashesLoaded {
        repo: PathBuf,
        entries: Vec<GitStashEntry>,
        generation: u64,
    },
    MergeOpened {
        session: MergeSessionData,
        generation: u64,
    },
    /// Result of [`VcsRequest::VerifyMergeSave`]; carries the current disk fingerprint when clean.
    MergeSaveVerified {
        repo: PathBuf,
        path: PathBuf,
        ticket: u64,
        result: Result<DiskStamp, MergeRefusal>,
    },
    /// Result of [`VcsRequest::StageMergeResolution`].
    MergeResolutionStaged {
        repo: PathBuf,
        path: PathBuf,
        ticket: u64,
        result: Result<(), MergeRefusal>,
    },
    /// A slow step (a network call) began, so the UI can say what it is waiting for.
    ActionStarted {
        repo: PathBuf,
        action: &'static str,
        text: String,
    },
    /// Result of [`VcsRequest::MeasureLines`]; never dropped as stale (the host compares
    /// `version` and `status_serial` itself).
    LinesMeasured {
        repo: PathBuf,
        path: PathBuf,
        staged: Option<Arc<String>>,
        version: u64,
        status_serial: u64,
        hunks: Vec<DiffHunk>,
    },
    /// The periodic background fetch finished (`error` is kept out of the user's face).
    BackgroundFetched {
        repo: PathBuf,
        error: Option<String>,
    },
    RecentMessagesLoaded {
        repo: PathBuf,
        messages: Vec<String>,
    },
    LastMessageLoaded {
        repo: PathBuf,
        message: Option<String>,
    },
    /// Something other than Hex committed, checked out, pulled or stashed in `repo`.
    RefsMoved {
        repo: PathBuf,
    },
    ActionSucceeded {
        repo: PathBuf,
        action: &'static str,
        summary: String,
        restored_message: Option<String>,
        generation: u64,
    },
    /// A merge, rebase, cherry-pick or revert waits for the user to resolve what git couldn't.
    StoppedOnConflicts {
        repo: PathBuf,
        action: &'static str,
        summary: String,
        generation: u64,
    },
    ActionFailed {
        repo: PathBuf,
        action: &'static str,
        error: String,
        generation: u64,
    },
}

/// Owns the lazily spawned background thread and channels.
pub struct VcsWorker {
    tx: Option<Sender<VcsRequest>>,
    rx: Option<Receiver<VcsEvent>>,
    handle: Option<JoinHandle<()>>,
    wake: WakeSlot,
    /// Set once Hex closes; shared with the thread, `None` until there is one.
    closing: Option<Arc<AtomicBool>>,
}

impl Default for VcsWorker {
    fn default() -> Self {
        Self::new()
    }
}

impl VcsWorker {
    /// Creates an idle worker handle with no thread spawned yet.
    #[must_use]
    pub fn new() -> Self {
        Self {
            tx: None,
            rx: None,
            handle: None,
            wake: WakeSlot::default(),
            closing: None,
        }
    }

    /// Sets what wakes the window when a result is ready. It also reaches a thread that already
    /// runs; the first callback stays.
    pub fn set_wake_callback(&self, wake: WakeCallback) {
        let _ = self.wake.set(wake);
    }

    pub fn wake_callback(&self) -> Option<WakeCallback> {
        self.wake.get().cloned()
    }

    /// Whether [`Self::set_wake_callback`] was called.
    #[must_use]
    pub fn has_wake_callback(&self) -> bool {
        self.wake.get().is_some()
    }

    /// Sends a request, spawning the worker thread on first use.
    pub fn send(&mut self, request: VcsRequest) {
        if self.tx.is_none() {
            let (req_tx, req_rx) = mpsc::channel::<VcsRequest>();
            let (evt_tx, evt_rx) = mpsc::channel::<VcsEvent>();
            let wake = Arc::clone(&self.wake);
            let closing = Arc::new(AtomicBool::new(false));
            let seen = Arc::clone(&closing);
            let handle = thread::Builder::new()
                .name("hex-vcs".to_owned())
                .spawn(move || worker_loop(req_rx, evt_tx, wake, seen));
            if let Ok(handle) = handle {
                self.tx = Some(req_tx);
                self.rx = Some(evt_rx);
                self.handle = Some(handle);
                self.closing = Some(closing);
            } else {
                return;
            }
        }
        if let Some(tx) = &self.tx {
            let _ = tx.send(request);
        }
    }

    /// Hex is closing: what only reads (a status, a diff, the periodic fetch) is dropped or ended
    /// at once, and what writes (a commit, a push, a merge) still runs to its end. The thread is
    /// waited for when this is dropped.
    pub fn close(&self) {
        if let Some(closing) = &self.closing {
            closing.store(true, Ordering::Release);
        }
    }

    /// Drains all completed events without blocking the UI thread.
    pub fn drain(&self) -> Vec<VcsEvent> {
        let Some(rx) = &self.rx else {
            return Vec::new();
        };
        let mut events = Vec::new();
        while let Ok(evt) = rx.try_recv() {
            events.push(evt);
        }
        events
    }
}

impl Drop for VcsWorker {
    fn drop(&mut self) {
        self.close();
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(VcsRequest::Shutdown);
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn emit(tx: &Sender<VcsEvent>, wake: &WakeSlot, event: VcsEvent) {
    if tx.send(event).is_ok() {
        if let Some(cb) = wake.get() {
            cb();
        }
    }
}

/// How often the refs of the repositories on screen are looked at.
const REFS_LOOK_EVERY: Duration = Duration::from_secs(2);

fn worker_loop(
    rx: Receiver<VcsRequest>,
    tx: Sender<VcsEvent>,
    wake: WakeSlot,
    closing: Arc<AtomicBool>,
) {
    let mut probed = false;
    // The repositories on screen, each with its refs as of its last status. Looked at here rather
    // than in a frame, because a window nobody touches has no frames: only a change wakes it.
    let mut watched: Vec<(PathBuf, RefsStamp)> = Vec::new();
    let mut next_look = Instant::now();
    loop {
        let received = if watched.is_empty() {
            rx.recv().map_err(|_| RecvTimeoutError::Disconnected)
        } else {
            rx.recv_timeout(next_look.saturating_duration_since(Instant::now()))
        };
        let req = match received {
            Ok(req) => req,
            Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {
                next_look = Instant::now() + REFS_LOOK_EVERY;
                for (repo, seen) in &mut watched {
                    let now = RefsStamp::read(repo);
                    if *seen != now {
                        *seen = now;
                        emit(&tx, &wake, VcsEvent::RefsMoved { repo: repo.clone() });
                    }
                }
                continue;
            }
        };
        match &req {
            VcsRequest::Shutdown => break,
            VcsRequest::Discover { .. } => watched.clear(),
            VcsRequest::RefreshStatus { repo, .. } => {
                // Read before git runs, so that a commit made while it runs is seen by the next look.
                let now = RefsStamp::read(repo);
                match watched.iter_mut().find(|(known, _)| known == repo) {
                    Some((_, seen)) => *seen = now,
                    None => watched.push((repo.clone(), now)),
                }
            }
            _ => {}
        }
        let must_finish = req.must_finish();
        if !must_finish && closing.load(Ordering::Acquire) {
            continue;
        }
        process::cancel_with(None);
        if !process::is_enabled() {
            emit(&tx, &wake, VcsEvent::Availability(false));
            refuse_merge_request(&req, DISABLED_MERGE_REASON, &tx, &wake);
            continue;
        }
        if !probed {
            probed = true;
            let installed = process::probe_installed();
            emit(&tx, &wake, VcsEvent::Availability(installed));
            if !installed {
                refuse_merge_request(&req, MISSING_GIT_MERGE_REASON, &tx, &wake);
                continue;
            }
        }
        process::cancel_with((!must_finish).then(|| Arc::clone(&closing)));
        let (req, is_without) = match req {
            VcsRequest::WithoutHooks(req) => (*req, true),
            req => (req, false),
        };
        let Some(req) = with_trust(req, is_without, &tx, &wake) else { continue };
        guard::leave_hooks_out(is_without);
        handle_request(req, &tx, &wake);
        guard::leave_hooks_out(false);
        if must_finish {
            // The window asks for the status after that by itself. A look before it came would ask for another one.
            next_look = Instant::now() + REFS_LOOK_EVERY;
        }
    }
}

/// Gives the request back if git may run for it, and asks the user otherwise.
fn with_trust(req: VcsRequest, is_without: bool, tx: &Sender<VcsEvent>, wake: &WakeSlot) -> Option<VcsRequest> {
    let Some(repo) = req.repo().map(Path::to_path_buf) else { return Some(req) };
    if let Verdict::Unknown(asked) = trust::look(&repo) {
        let why = asked.told();
        emit(tx, wake, VcsEvent::NotTrusted { repo, asked });
        refuse_merge_request(&req, &why, tx, wake);
        return None;
    }
    if !req.must_finish() || is_without {
        return Some(req);
    }
    let asked = trust::before_writing(&repo, req.pushes(), true);
    if asked.is_empty() {
        return Some(req);
    }
    emit(tx, wake, VcsEvent::AsksFirst { repo, asked, request: Box::new(req) });
    None
}

fn texts_or_bytes(git: &GitRepository, path: &Path, staged: bool) -> (String, String, Option<BinaryVersions>) {
    match git.diff_texts(path, staged) {
        Ok((before, after)) => (before, after, None),
        Err(bytes) => (String::new(), String::new(), Some(bytes)),
    }
}

fn handle_request(req: VcsRequest, tx: &Sender<VcsEvent>, wake: &WakeSlot) {
    match req {
        VcsRequest::Discover { paths, generation } => {
            let roots = discover_repositories(&paths);
            emit(tx, wake, VcsEvent::Discovered { roots, generation });
        }
        VcsRequest::RefreshStatus { repo, generation } => {
            let git = GitRepository::new(&repo);
            match git.status() {
                Ok(status) => {
                    let Standing { operation, merge_message, has_remote } = git.standing();
                    let left_out = LeftOut::of(git.root());
                    emit(
                        tx,
                        wake,
                        VcsEvent::StatusLoaded {
                            repo,
                            status,
                            merge_message,
                            has_remote,
                            left_out,
                            operation,
                            generation,
                        },
                    );
                }
                Err(error) => emit(
                    tx,
                    wake,
                    VcsEvent::ActionFailed {
                        repo,
                        action: "git status",
                        error,
                        generation,
                    },
                ),
            }
        }
        VcsRequest::LoadRefs { repo, which, generation } => {
            let event = match GitRepository::new(&repo).refs(which) {
                Ok((branches, tags)) => VcsEvent::RefsLoaded { repo, which, branches, tags, generation },
                Err(error) => VcsEvent::ActionFailed { repo, action: "git for-each-ref", error, generation },
            };
            emit(tx, wake, event);
        }
        VcsRequest::LoadHistory {
            repo,
            revision,
            max_count,
            generation,
        } => {
            let git = GitRepository::new(&repo);
            match git.log(&revision, max_count) {
                Ok(commits) => emit(
                    tx,
                    wake,
                    VcsEvent::HistoryLoaded {
                        repo,
                        revision,
                        commits,
                        generation,
                    },
                ),
                Err(error) => emit(
                    tx,
                    wake,
                    VcsEvent::ActionFailed {
                        repo,
                        action: "git log",
                        error,
                        generation,
                    },
                ),
            }
        }
        VcsRequest::LoadFileHistory {
            repo,
            path,
            max_count,
            generation,
        } => {
            let git = GitRepository::new(&repo);
            match git.file_log(&path, max_count) {
                Ok(commits) => emit(
                    tx,
                    wake,
                    VcsEvent::FileHistoryLoaded {
                        repo,
                        path,
                        commits,
                        generation,
                    },
                ),
                Err(error) => emit(
                    tx,
                    wake,
                    VcsEvent::ActionFailed {
                        repo,
                        action: "git log --follow",
                        error,
                        generation,
                    },
                ),
            }
        }
        VcsRequest::MakeLink { repo, page, then } => {
            emit(tx, wake, VcsEvent::LinkMade { link: page_of(&repo, &page), then });
        }
        VcsRequest::LoadCommitVersions { repo, commit, file } => {
            let event = match GitRepository::new(&repo).commit_versions(&commit, &file) {
                Ok(texts) => VcsEvent::CommitVersionsLoaded(CommitVersions { repo, commit, file, texts }),
                // Whoever asked is waiting for it, so what git says isn't out of date.
                Err(error) => VcsEvent::ActionFailed { repo, action: "git show", error, generation: u64::MAX },
            };
            emit(tx, wake, event);
        }
        VcsRequest::FindCommits { repo, hash } => {
            // Without an answer it is as if there were none, which is what the list says.
            let commits = GitRepository::new(&repo).commits_by_hash(&hash).unwrap_or_default();
            emit(tx, wake, VcsEvent::CommitsFound { repo, hash, commits });
        }
        VcsRequest::LoadVersions { repo, path, staged } => {
            let (before, after, binary) = texts_or_bytes(&GitRepository::new(&repo), &path, staged);
            emit(tx, wake, VcsEvent::VersionsLoaded(FileVersions { path, staged, before, after, binary }));
        }
        VcsRequest::LookIntoMerge { repo, head, known, files } => {
            let conflicts = files.into_iter().filter_map(|path| conflicts_in(&path).map(|count| (path, count))).collect();
            let commits = GitRepository::new(&repo).merge_commits(&head, known.as_ref());
            emit(tx, wake, VcsEvent::MergeLookedInto { repo, commits, conflicts });
        }
        VcsRequest::LoadDiff {
            repo,
            path,
            staged,
            generation,
        } => {
            let git = GitRepository::new(&repo);
            match git.diff_file(&path, staged) {
                Ok(unified) => {
                    let (before, after, binary) = texts_or_bytes(&git, &path, staged);
                    let inline = DiffText::of(&before, &after);
                    emit(
                        tx,
                        wake,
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
                        },
                    );
                }
                Err(error) => emit(
                    tx,
                    wake,
                    VcsEvent::ActionFailed {
                        repo,
                        action: "git diff",
                        error,
                        generation,
                    },
                ),
            }
        }
        VcsRequest::Stage {
            repo,
            paths,
            generation,
        } => {
            let git = GitRepository::new(&repo);
            finish_action(
                tx,
                wake,
                repo,
                "git add",
                "Staged changes.",
                None,
                generation,
                git.stage(&paths),
            );
        }
        VcsRequest::Unstage {
            repo,
            paths,
            generation,
        } => {
            let git = GitRepository::new(&repo);
            finish_action(
                tx,
                wake,
                repo,
                "git unstage",
                "Unstaged changes.",
                None,
                generation,
                git.unstage(&paths),
            );
        }
        VcsRequest::Discard {
            repo,
            paths,
            generation,
        } => {
            let git = GitRepository::new(&repo);
            finish_action(
                tx,
                wake,
                repo,
                "git discard",
                "Discarded changes.",
                None,
                generation,
                git.discard(&paths),
            );
        }
        VcsRequest::Commit {
            repo,
            message,
            paths,
            no_verify,
            sign_off,
            then,
            plan,
            generation,
        } => {
            let git = GitRepository::new(&repo);
            let staged = if paths.is_empty() { Ok(()) } else { git.stage(&paths) };
            let committed = staged.and_then(|()| git.commit(&message, no_verify, sign_off));
            let first = message.lines().next().unwrap_or("").trim().to_owned();
            let result = match (committed, &then) {
                (Err(error), _) => Err(error),
                (Ok(()), CommitThen::Nothing) => Ok(()),
                (Ok(()), CommitThen::Push) => {
                    started(tx, wake, &repo, "git push", &format!("Committed. Pushing...{}", without_submodules(&repo)));
                    require_remote(&git).and_then(|()| git.push(&plan.branch, plan.has_upstream))
                }
                (Ok(()), CommitThen::Sync) => {
                    started(tx, wake, &repo, "git push", &format!("Committed. Syncing...{}", without_submodules(&repo)));
                    require_remote(&git)
                        .and_then(|()| git.pull(&plan.pull_mode))
                        .and_then(|()| git.push(&plan.branch, plan.has_upstream))
                }
            };
            let summary = match then {
                CommitThen::Nothing => format!("Committed: {first}"),
                CommitThen::Push => format!("Committed and pushed: {first}"),
                CommitThen::Sync => format!("Committed and synced: {first}"),
            };
            // A commit that went in but whose push failed must say so: the commit is not undone.
            let result = result.map_err(|error| {
                if then == CommitThen::Nothing {
                    error
                } else {
                    format!("The commit went in, but the remote step failed. {error}")
                }
            });
            finish_action(
                tx,
                wake,
                repo,
                if then == CommitThen::Nothing {
                    "git commit"
                } else {
                    "git commit, remote"
                },
                &summary,
                None,
                generation,
                result,
            );
        }
        VcsRequest::Amend {
            repo,
            message,
            generation,
        } => {
            let git = GitRepository::new(&repo);
            finish_action(
                tx,
                wake,
                repo,
                "git commit --amend",
                "Amended last commit.",
                None,
                generation,
                git.amend(&message),
            );
        }
        VcsRequest::UndoLastCommit { repo, generation } => {
            let git = GitRepository::new(&repo);
            let previous_message = git.last_message();
            let result = git.undo_last_commit();
            let restored = result.is_ok().then_some(previous_message).flatten();
            finish_action(
                tx,
                wake,
                repo,
                "git reset --soft HEAD~1",
                "Undid last commit; changes remain staged.",
                restored,
                generation,
                result,
            );
        }
        VcsRequest::SwitchBranch {
            repo,
            name,
            kind,
            generation,
        } => {
            let git = GitRepository::new(&repo);
            let summary = match kind {
                RefKind::Tag => format!("Switched to the tag {name}. A commit made here is in no branch until you make one."),
                _ => format!("Switched to {name}."),
            };
            finish_action(
                tx,
                wake,
                repo,
                "git switch",
                &summary,
                None,
                generation,
                git.switch_branch(&name, kind),
            );
        }
        VcsRequest::CreateBranch {
            repo,
            name,
            at,
            generation,
        } => {
            let git = GitRepository::new(&repo);
            let summary = format!("Created branch {name}.");
            finish_action(
                tx,
                wake,
                repo,
                "git switch -c",
                &summary,
                None,
                generation,
                git.create_branch(&name, at.as_deref()),
            );
        }
        VcsRequest::DeleteBranch {
            repo,
            name,
            force,
            generation,
        } => {
            let git = GitRepository::new(&repo);
            let summary = format!("Deleted branch {name}.");
            finish_action(
                tx,
                wake,
                repo,
                "git branch -d",
                &summary,
                None,
                generation,
                git.delete_branch(&name, force),
            );
        }
        VcsRequest::RenameBranch {
            repo,
            from,
            to,
            generation,
        } => {
            let git = GitRepository::new(&repo);
            let summary = format!("Renamed branch {from} to {to}.");
            finish_action(
                tx,
                wake,
                repo,
                "git branch -m",
                &summary,
                None,
                generation,
                git.rename_branch(&from, &to),
            );
        }
        VcsRequest::InitRepository { folder, generation } => {
            let result = GitRepository::init(&folder);
            finish_action(
                tx,
                wake,
                folder,
                "git init",
                "Initialized Git repository.",
                None,
                generation,
                result,
            );
        }
        VcsRequest::LoadBlame {
            repo,
            path,
            text,
            version,
            generation,
        } => {
            let git = GitRepository::new(&repo);
            match git.blame(&path, &text) {
                Ok(lines) => emit(
                    tx,
                    wake,
                    VcsEvent::BlameLoaded {
                        repo,
                        path,
                        lines,
                        version,
                        generation,
                    },
                ),
                Err(error) => emit(
                    tx,
                    wake,
                    VcsEvent::ActionFailed {
                        repo,
                        action: "git blame",
                        error,
                        generation,
                    },
                ),
            }
        }
        VcsRequest::LoadGraph {
            repo,
            revision,
            max_count,
            generation,
        } => {
            let git = GitRepository::new(&repo);
            match git.graph(max_count, revision.as_deref()) {
                Ok(rows) => emit(
                    tx,
                    wake,
                    VcsEvent::GraphLoaded {
                        repo,
                        rows,
                        max_count,
                        generation,
                    },
                ),
                Err(error) => emit(
                    tx,
                    wake,
                    VcsEvent::ActionFailed {
                        repo,
                        action: "git log --graph",
                        error,
                        generation,
                    },
                ),
            }
        }
        VcsRequest::ShowCommit {
            repo,
            hash,
            generation,
        } => {
            let git = GitRepository::new(&repo);
            match git.show_commit(&hash) {
                Ok(shown) => emit(tx, wake, VcsEvent::CommitShown { repo, shown }),
                Err(error) => emit(
                    tx,
                    wake,
                    VcsEvent::ActionFailed {
                        repo,
                        action: "git show",
                        error,
                        generation,
                    },
                ),
            }
        }
        VcsRequest::LoadStashes { repo, generation } => {
            let git = GitRepository::new(&repo);
            match git.stash_list() {
                Ok(entries) => emit(
                    tx,
                    wake,
                    VcsEvent::StashesLoaded {
                        repo,
                        entries,
                        generation,
                    },
                ),
                Err(error) => emit(
                    tx,
                    wake,
                    VcsEvent::ActionFailed {
                        repo,
                        action: "git stash list",
                        error,
                        generation,
                    },
                ),
            }
        }
        VcsRequest::StashPush {
            repo,
            message,
            include_untracked,
            generation,
        } => {
            let git = GitRepository::new(&repo);
            match git.stash_push(message.as_deref(), include_untracked) {
                Ok(Some(nothing)) => emit(
                    tx,
                    wake,
                    VcsEvent::ActionSucceeded {
                        repo,
                        action: "git stash",
                        summary: nothing,
                        restored_message: None,
                        generation,
                    },
                ),
                Ok(None) => emit(
                    tx,
                    wake,
                    VcsEvent::ActionSucceeded {
                        repo,
                        action: "git stash",
                        summary: "Stashed local changes.".to_owned(),
                        restored_message: None,
                        generation,
                    },
                ),
                Err(error) => emit(
                    tx,
                    wake,
                    VcsEvent::ActionFailed {
                        repo,
                        action: "git stash",
                        error,
                        generation,
                    },
                ),
            }
        }
        VcsRequest::StashApply {
            repo,
            index,
            generation,
        } => {
            let git = GitRepository::new(&repo);
            let summary = format!("Applied stash@{{{index}}}.");
            finish_action(
                tx,
                wake,
                repo,
                "git stash apply",
                &summary,
                None,
                generation,
                git.stash_apply(index),
            );
        }
        VcsRequest::StashPop {
            repo,
            index,
            generation,
        } => {
            let git = GitRepository::new(&repo);
            let summary = format!("Popped stash@{{{index}}}.");
            finish_action(
                tx,
                wake,
                repo,
                "git stash pop",
                &summary,
                None,
                generation,
                git.stash_pop(index),
            );
        }
        VcsRequest::StashDrop {
            repo,
            index,
            generation,
        } => {
            let git = GitRepository::new(&repo);
            let summary = format!("Dropped stash@{{{index}}}.");
            finish_action(
                tx,
                wake,
                repo,
                "git stash drop",
                &summary,
                None,
                generation,
                git.stash_drop(index),
            );
        }
        VcsRequest::StashShow {
            repo,
            index,
            generation,
        } => {
            let git = GitRepository::new(&repo);
            match git.stash_show(index) {
                Ok(shown) => emit(tx, wake, VcsEvent::CommitShown { repo, shown }),
                Err(error) => emit(
                    tx,
                    wake,
                    VcsEvent::ActionFailed {
                        repo,
                        action: "git stash show",
                        error,
                        generation,
                    },
                ),
            }
        }
        VcsRequest::StagePatch {
            repo,
            patch,
            generation,
        } => {
            let git = GitRepository::new(&repo);
            finish_action(
                tx,
                wake,
                repo,
                "git apply --cached",
                "Staged selected lines.",
                None,
                generation,
                git.stage_patch(&patch),
            );
        }
        VcsRequest::UnstagePatch {
            repo,
            patch,
            generation,
        } => {
            let git = GitRepository::new(&repo);
            finish_action(
                tx,
                wake,
                repo,
                "git apply --cached -R",
                "Unstaged selected lines.",
                None,
                generation,
                git.unstage_patch(&patch),
            );
        }
        VcsRequest::RevertPatch {
            repo,
            patch,
            generation,
        } => {
            let git = GitRepository::new(&repo);
            finish_action(
                tx,
                wake,
                repo,
                "git apply -R",
                "Reverted selected lines.",
                None,
                generation,
                git.revert_patch(&patch),
            );
        }
        VcsRequest::OpenMerge {
            repo,
            path,
            generation,
        } => {
            let git = GitRepository::new(&repo);
            match git.open_merge_session(&path) {
                Ok(session) => emit(
                    tx,
                    wake,
                    VcsEvent::MergeOpened {
                        session,
                        generation,
                    },
                ),
                Err(error) => emit(
                    tx,
                    wake,
                    VcsEvent::ActionFailed {
                        repo,
                        action: "open merge editor",
                        error,
                        generation,
                    },
                ),
            }
        }
        VcsRequest::ContinueOperation {
            repo,
            operation,
            generation,
        } => {
            let git = GitRepository::new(&repo);
            let summary = format!("{} finished.", operation.continue_label());
            let result = git.continue_operation(operation);
            finish_branch_work(tx, wake, &git, repo, "git continue", &summary, generation, result);
        }
        VcsRequest::AbortOperation {
            repo,
            operation,
            generation,
        } => {
            let git = GitRepository::new(&repo);
            let summary = format!("{} finished.", operation.abort_label());
            finish_action(
                tx,
                wake,
                repo,
                "git abort",
                &summary,
                None,
                generation,
                git.abort_operation(operation),
            );
        }
        VcsRequest::VerifyMergeSave {
            repo,
            path,
            expected_stages,
            expected_disk,
            ticket,
        } => {
            let git = GitRepository::new(&repo);
            let result = git.verify_merge_state(&path, expected_stages.as_ref(), &expected_disk);
            emit(
                tx,
                wake,
                VcsEvent::MergeSaveVerified {
                    repo,
                    path,
                    ticket,
                    result,
                },
            );
        }
        VcsRequest::StageMergeResolution {
            repo,
            path,
            expected_stages,
            written,
            ticket,
        } => {
            let git = GitRepository::new(&repo);
            let result = git.stage_merge_resolution(&path, expected_stages.as_ref(), &written);
            emit(
                tx,
                wake,
                VcsEvent::MergeResolutionStaged {
                    repo,
                    path,
                    ticket,
                    result,
                },
            );
        }
        VcsRequest::Fetch {
            repo,
            unattended,
            generation,
        } => {
            let git = GitRepository::new(&repo);
            if unattended {
                let error = require_remote(&git).and_then(|()| git.fetch_unasked()).err();
                emit(tx, wake, VcsEvent::BackgroundFetched { repo, error });
                return;
            }
            started(tx, wake, &repo, "git fetch", "Fetching from the remotes...");
            let result = require_remote(&git).and_then(|()| git.fetch());
            finish_action(
                tx,
                wake,
                repo,
                "git fetch",
                "Fetched from the remotes.",
                None,
                generation,
                result,
            );
        }
        VcsRequest::Pull {
            repo,
            plan,
            generation,
        } => {
            let git = GitRepository::new(&repo);
            started(tx, wake, &repo, "git pull", "Pulling...");
            let result = require_remote(&git).and_then(|()| git.pull(&plan.pull_mode));
            finish_action(
                tx,
                wake,
                repo,
                "git pull",
                "Pulled the latest changes.",
                None,
                generation,
                result,
            );
        }
        VcsRequest::Push {
            repo,
            plan,
            generation,
        } => {
            let git = GitRepository::new(&repo);
            let doing = if plan.has_upstream {
                "Pushing...".to_owned()
            } else {
                format!("Publishing {}...", plan.branch)
            };
            started(tx, wake, &repo, "git push", &(doing + without_submodules(&repo)));
            let result =
                require_remote(&git).and_then(|()| git.push(&plan.branch, plan.has_upstream));
            let summary = if plan.has_upstream {
                "Pushed.".to_owned()
            } else {
                format!("Published {} and set it to follow the remote.", plan.branch)
            };
            finish_action(
                tx, wake, repo, "git push", &summary, None, generation, result,
            );
        }
        VcsRequest::Sync {
            repo,
            plan,
            generation,
        } => {
            let git = GitRepository::new(&repo);
            started(tx, wake, &repo, "git pull, git push", &format!("Syncing...{}", without_submodules(&repo)));
            let result = require_remote(&git)
                .and_then(|()| git.pull(&plan.pull_mode))
                .and_then(|()| git.push(&plan.branch, plan.has_upstream));
            finish_action(
                tx,
                wake,
                repo,
                "git pull, git push",
                "Synced with the remote.",
                None,
                generation,
                result,
            );
        }
        VcsRequest::StashAndPull {
            repo,
            plan,
            message,
            generation,
        } => {
            let git = GitRepository::new(&repo);
            started(
                tx,
                wake,
                &repo,
                "git stash, git pull, git stash pop",
                "Stashing, pulling and bringing your changes back...",
            );
            let result = stash_around(&git, &message, true, || {
                require_remote(&git).and_then(|()| git.pull(&plan.pull_mode))
            });
            finish_action(
                tx,
                wake,
                repo,
                "git stash, git pull, git stash pop",
                "Pulled, and your stashed changes are back.",
                None,
                generation,
                result,
            );
        }
        VcsRequest::StashAndSwitch {
            repo,
            name,
            kind,
            brings,
            message,
            generation,
        } => {
            let git = GitRepository::new(&repo);
            started(
                tx,
                wake,
                &repo,
                "git stash, git switch",
                "Stashing your changes and switching...",
            );
            let result = stash_around(&git, &message, brings, || git.switch_branch(&name, kind));
            let summary = if brings {
                format!("Switched to {name}, and your changes came along.")
            } else {
                format!("Switched to {name}. Your changes are in stash@{{0}}.")
            };
            finish_action(
                tx,
                wake,
                repo,
                "git stash, git switch",
                &summary,
                None,
                generation,
                result,
            );
        }
        VcsRequest::MergeBranch {
            repo,
            name,
            generation,
        } => {
            let git = GitRepository::new(&repo);
            let summary = format!("Merged {name} into the current branch.");
            let result = git.merge_branch(&name);
            finish_branch_work(
                tx,
                wake,
                &git,
                repo,
                "git merge",
                &summary,
                generation,
                result,
            );
        }
        VcsRequest::Rebase { plan, generation } => {
            let git = GitRepository::new(&plan.repo);
            let summary = format!("Rebased {}.", counted(plan.commits.len(), "commit"));
            let result = execute_rebase(&plan);
            finish_branch_work(tx, wake, &git, plan.repo, "git rebase", &summary, generation, result);
        }
        VcsRequest::RebaseOnto {
            repo,
            name,
            generation,
        } => {
            let git = GitRepository::new(&repo);
            let summary = format!("Rebased the current branch onto {name}.");
            let result = git.rebase_onto(&name);
            finish_branch_work(
                tx,
                wake,
                &git,
                repo,
                "git rebase",
                &summary,
                generation,
                result,
            );
        }
        VcsRequest::CreateTag {
            repo,
            name,
            message,
            at,
            generation,
        } => {
            let git = GitRepository::new(&repo);
            let what = at.as_ref().map_or("HEAD".to_owned(), |hash| hash.chars().take(8).collect());
            let summary = format!("Tagged {what} as {name}.");
            let result = git.create_tag(&name, message.as_deref(), at.as_deref());
            finish_action(
                tx, wake, repo, "git tag", &summary, None, generation, result,
            );
        }
        VcsRequest::DeleteTag {
            repo,
            name,
            generation,
        } => {
            let git = GitRepository::new(&repo);
            let summary = format!("Deleted tag {name}.");
            let result = git.delete_tag(&name);
            finish_action(
                tx,
                wake,
                repo,
                "git tag -d",
                &summary,
                None,
                generation,
                result,
            );
        }
        VcsRequest::CherryPick {
            repo,
            hash,
            subject,
            generation,
        } => {
            let git = GitRepository::new(&repo);
            let summary = format!("Cherry-picked: {subject}");
            let result = git.cherry_pick(&hash);
            finish_branch_work(
                tx,
                wake,
                &git,
                repo,
                "git cherry-pick",
                &summary,
                generation,
                result,
            );
        }
        VcsRequest::RevertCommit {
            repo,
            hash,
            subject,
            generation,
        } => {
            let git = GitRepository::new(&repo);
            let summary = format!("Reverted: {subject}");
            let result = git.revert_commit(&hash);
            finish_branch_work(
                tx,
                wake,
                &git,
                repo,
                "git revert",
                &summary,
                generation,
                result,
            );
        }
        VcsRequest::StageText {
            repo,
            path,
            was,
            text,
            summary,
            generation,
        } => {
            let git = GitRepository::new(&repo);
            let result = if git.staged_content(&path).unwrap_or_default() == was {
                git.stage_text(&path, &text)
            } else {
                Err("Another version of this file was staged in the meantime. Nothing was changed, try again.".to_owned())
            };
            finish_action(
                tx,
                wake,
                repo,
                "git update-index",
                summary,
                None,
                generation,
                result,
            );
        }
        VcsRequest::MeasureLines {
            repo,
            path,
            staged,
            read_staged,
            text,
            version,
            status_serial,
            structural,
        } => {
            let git = GitRepository::new(&repo);
            let staged = if read_staged {
                git.staged_content(&path).map(Arc::new)
            } else {
                staged
            };
            let hunks = match staged.as_deref() {
                None => Vec::new(),
                Some(before) => structural
                    .as_ref()
                    .filter(|provider| provider.handles(&path))
                    .and_then(|provider| provider.diff(before, &text))
                    .unwrap_or_else(|| line_diff::hunks_of(Some(before), &text)),
            };
            emit(
                tx,
                wake,
                VcsEvent::LinesMeasured {
                    repo,
                    path,
                    staged,
                    version,
                    status_serial,
                    hunks,
                },
            );
        }
        VcsRequest::LoadRecentMessages {
            repo,
            generation: _,
        } => {
            let git = GitRepository::new(&repo);
            let messages = git.recent_messages(20);
            emit(tx, wake, VcsEvent::RecentMessagesLoaded { repo, messages });
        }
        VcsRequest::LoadLastMessage {
            repo,
            generation: _,
        } => {
            let git = GitRepository::new(&repo);
            let message = git.last_message();
            emit(tx, wake, VcsEvent::LastMessageLoaded { repo, message });
        }
        // Taken apart before.
        VcsRequest::WithoutHooks(_) | VcsRequest::Shutdown => {}
    }
}

/// Says a slow step has begun.
fn started(
    tx: &Sender<VcsEvent>,
    wake: &WakeSlot,
    repo: &std::path::Path,
    action: &'static str,
    text: &str,
) {
    emit(
        tx,
        wake,
        VcsEvent::ActionStarted {
            repo: repo.to_path_buf(),
            action,
            text: text.to_owned(),
        },
    );
}

/// For a push from the palette, where nobody sees the line in Source Control.
fn without_submodules(repo: &Path) -> &'static str {
    guard::push_mode(repo).map_or("", |_| " The submodules aren't checked or pushed.")
}

/// Nothing to fetch from, pull from or push to without a remote.
fn require_remote(git: &GitRepository) -> Result<(), String> {
    if git.standing().has_remote {
        Ok(())
    } else {
        Err(
            "This repository has no remote. Add one with `git remote add origin <url>` first."
                .to_owned(),
        )
    }
}

/// Stashes everything and runs `work`. The stash comes back if `brings` says so, and always if `work` fails, so that
/// nothing is left stashed for a step that never happened. What doesn't come back stays in the stash, and the error
/// says so first.
fn stash_around(
    git: &GitRepository,
    message: &str,
    brings: bool,
    work: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    if git.stash_push(Some(message), true)?.is_some() {
        // There was nothing to stash.
        return work();
    }
    let worked = work();
    if worked.is_ok() && !brings {
        return worked;
    }
    match (git.stash_bring_back(message), worked) {
        (Ok(()), worked) => worked,
        (Err(kept), Ok(())) => Err(kept),
        (Err(kept), Err(first)) => Err(format!("{kept}\n\n{first}")),
    }
}

/// Like [`finish_action`] for merge, rebase, cherry-pick and revert: stopped on conflicts is not
/// a failure but a merge state the rest of Hex knows, so it is said as such (with how many files).
#[allow(clippy::too_many_arguments)]
fn finish_branch_work(
    tx: &Sender<VcsEvent>,
    wake: &WakeSlot,
    git: &GitRepository,
    repo: PathBuf,
    action: &'static str,
    summary: &str,
    generation: u64,
    result: Result<(), String>,
) {
    if result.is_err() {
        let operation = git.standing().operation;
        // Without a conflict it is something else, which git says itself.
        let conflicts = git.conflict_count();
        if operation != GitOperation::None && conflicts > 0 {
            let (count, them) = match conflicts {
                1 => ("1 conflicted file".to_owned(), "it"),
                _ => (format!("{conflicts} conflicted files"), "them"),
            };
            let summary = format!("{action} stopped on {count}. Resolve {them} in Source Control, then continue or abort.");
            emit(tx, wake, VcsEvent::StoppedOnConflicts { repo, action, summary, generation });
            return;
        }
    }
    finish_action(tx, wake, repo, action, summary, None, generation, result);
}

const DISABLED_MERGE_REASON: &str =
    "Source control is turned off, so the Git index cannot be checked. Nothing was saved.";
const MISSING_GIT_MERGE_REASON: &str =
    "Git is not installed or not on PATH, so the Git index cannot be checked. Nothing was saved.";

/// Answers a merge verification/stage request that cannot run (Git disabled or missing) so the
/// host never waits on a result that will not arrive.
fn refuse_merge_request(
    req: &VcsRequest,
    reason: &str,
    tx: &Sender<VcsEvent>,
    wake: &WakeSlot,
) {
    let refusal = || MergeRefusal::new(MergeRefusalKind::Git, reason);
    match req {
        VcsRequest::VerifyMergeSave {
            repo, path, ticket, ..
        } => emit(
            tx,
            wake,
            VcsEvent::MergeSaveVerified {
                repo: repo.clone(),
                path: path.clone(),
                ticket: *ticket,
                result: Err(refusal()),
            },
        ),
        VcsRequest::StageMergeResolution {
            repo, path, ticket, ..
        } => emit(
            tx,
            wake,
            VcsEvent::MergeResolutionStaged {
                repo: repo.clone(),
                path: path.clone(),
                ticket: *ticket,
                result: Err(refusal()),
            },
        ),
        VcsRequest::MeasureLines {
            repo,
            path,
            version,
            status_serial,
            ..
        } => emit(
            tx,
            wake,
            VcsEvent::LinesMeasured {
                repo: repo.clone(),
                path: path.clone(),
                staged: None,
                version: *version,
                status_serial: *status_serial,
                hunks: Vec::new(),
            },
        ),
        _ => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn finish_action(
    tx: &Sender<VcsEvent>,
    wake: &WakeSlot,
    repo: PathBuf,
    action: &'static str,
    summary: &str,
    restored_message: Option<String>,
    generation: u64,
    result: Result<(), String>,
) {
    match result {
        Ok(()) => emit(
            tx,
            wake,
            VcsEvent::ActionSucceeded {
                repo,
                action,
                summary: summary.to_owned(),
                restored_message,
                generation,
            },
        ),
        Err(error) => emit(
            tx,
            wake,
            VcsEvent::ActionFailed {
                repo,
                action,
                error,
                generation,
            },
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vcs::test_repository::make;

    #[test]
    fn closing_drops_what_reads_and_finishes_what_writes() {
        let repo = PathBuf::from("repo");
        let fetch = |unattended| VcsRequest::Fetch {
            repo: repo.clone(),
            unattended,
            generation: 0,
        };
        assert!(!fetch(true).must_finish());
        assert!(fetch(false).must_finish());
        assert!(
            !VcsRequest::RefreshStatus {
                repo: repo.clone(),
                generation: 0,
            }
            .must_finish()
        );
        assert!(
            VcsRequest::Amend {
                repo: repo.clone(),
                message: "Say why".to_owned(),
                generation: 0,
            }
            .must_finish()
        );
        assert!(
            VcsRequest::Stage {
                repo,
                paths: Vec::new(),
                generation: 0,
            }
            .must_finish()
        );
    }

    /// A scratch repository with a tracked and an untracked change.
    fn with_changes(name: &str) -> (PathBuf, GitRepository, impl Fn(&[&str]) -> String) {
        let folder = std::env::temp_dir().join(format!("hex-stash-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let at = folder.clone();
        let git = move |arguments: &[&str]| {
            let done = std::process::Command::new("git").arg("-C").arg(&at).args(arguments).output().unwrap();
            assert!(done.status.success(), "{arguments:?}: {}", String::from_utf8_lossy(&done.stderr));
            String::from_utf8_lossy(&done.stdout).trim_end().to_owned()
        };
        make(&folder, &[("main", "one", &[("a", "1\n2\n3\n4\n5\n")])]);
        std::fs::write(folder.join("a"), "1\n2\n3\n4\nfive\n").unwrap();
        std::fs::write(folder.join("new"), "mine\n").unwrap();
        let repository = GitRepository::new(&folder);
        (folder, repository, git)
    }

    #[test]
    fn a_commit_of_nothing_says_why_and_one_of_all_takes_what_it_counts() {
        let (folder, repository, git) = with_changes("commit");
        let said = repository.commit("two", false, false).unwrap_err();
        assert_eq!(said, "Nothing is staged. Stage the changes to commit first.");
        let paths = vec![folder.join("a"), folder.join("new")];
        repository.stage(&paths).and_then(|()| repository.commit("two", false, false)).unwrap();
        assert_eq!(git(&["status", "--short"]), "");
        assert_eq!(git(&["show", "--name-only", "--format=%s", "HEAD"]), "two\n\na\nnew");
        assert_eq!(repository.commit("three", false, false).unwrap_err(), "There are no changes to commit.");
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn changes_that_do_not_come_back_stay_in_the_stash_and_the_error_names_it() {
        let (folder, repository, git) = with_changes("kept");
        // A step that fails has everything back as it was, the staged part too.
        git(&["add", "a"]);
        let said = stash_around(&repository, "Set aside", false, || Err("no".to_owned())).unwrap_err();
        assert_eq!(said, "no");
        assert_eq!(git(&["status", "--short"]), "M  a\n?? new");
        assert_eq!(git(&["stash", "list"]), "");

        let in_the_way = || {
            std::fs::write(folder.join("new"), "somebody else's\n").unwrap();
            // Another stash that came on top isn't taken for ours.
            std::fs::write(folder.join("a"), "other\n").unwrap();
            git(&["stash", "push", "-q", "-m", "another"]);
            Err("The switch was refused".to_owned())
        };
        let said = stash_around(&repository, "Set aside", false, in_the_way).unwrap_err();
        assert!(said.starts_with("Your changes are in stash@{1} \"Set aside\", since"), "{said}");
        assert!(said.ends_with("The switch was refused"), "{said}");
        assert_eq!(git(&["stash", "list", "--format=%s"]), "On main: another\nOn main: Set aside");
        assert_eq!(git(&["show", "stash@{1}:a"]), "1\n2\n3\n4\nfive");
        assert_eq!(git(&["show", "stash@{1}^3:new"]), "mine");
        assert_eq!(std::fs::read_to_string(folder.join("new")).unwrap(), "somebody else's\n");
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_staged_version_that_is_nowhere_else_is_not_dropped() {
        let (folder, repository, git) = with_changes("staged");
        let near = || {
            std::fs::write(folder.join("a"), "1\n2\n3\nfour\n5\n").unwrap();
            git(&["commit", "-q", "-a", "-m", "near"]);
            Ok(())
        };
        git(&["add", "a"]);
        std::fs::write(folder.join("a"), "one\n2\n3\n4\n5\n").unwrap();
        let said = stash_around(&repository, "Set aside", true, near).unwrap_err();
        assert!(said.starts_with("Your changes are in stash@{0} \"Set aside\""), "{said}");
        assert_eq!(git(&["show", "stash@{0}^2:a"]), "1\n2\n3\n4\nfive");
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[cfg(windows)]
    #[test]
    fn a_stash_that_a_held_file_stops_is_named() {
        use std::os::windows::fs::OpenOptionsExt;

        let (folder, repository, git) = with_changes("held");
        // Others may read and write it, but not delete it.
        let held = std::fs::OpenOptions::new().read(true).share_mode(3).open(folder.join("new")).unwrap();
        let said = stash_around(&repository, "Set aside", false, || panic!("nothing goes on after that")).unwrap_err();
        assert!(said.starts_with("Your changes are in stash@{0}, but git could not finish."), "{said}");
        assert_eq!(git(&["show", "stash@{0}^3:new"]), "mine");
        drop(held);
        let _ = std::fs::remove_dir_all(&folder);
    }
}
