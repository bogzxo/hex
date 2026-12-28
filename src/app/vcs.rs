//! Hex IDE application integration for Source Control, real editor diffs, 3-way merge conflict
//! resolution, commit/stash previews, and inline Git blame annotations.
//!
//! The app calls `vcs_poll` in every frame. It takes what git has read in the background, and puts the bars of changed lines and the
//! note on the line of the caret on the active `CodeEditor`. The lists of branches and tags are in `branches`, the changes of a file
//! in `changes`.
//!
//! There is one merge editor, a `MergeConflictView` in the center `Ui`, addressed only through `VcsState::merge_widget`, and one tab
//! for it, see `merge_tab`. Its session, history and text live in that widget alone. `VcsState` keeps only the path of the file, so
//! there is no second view or buffer to drift. Going to another tab keeps the text, closing the tab keeps unsaved work as a draft.
//! Only a successful save or an explicit discard drops it.
//!
//! Merge save flow (never writes or stages on the UI thread's say-so alone):
//! 1. Save in the merge editor queues a `MergeSaveRequest` (after explicit confirmation when
//!    conflicts remain unresolved).
//! 2. The Git worker verifies the unmerged index stages and the on-disk file against what the
//!    session was opened from, and that the path belongs to the session and repository.
//! 3. Only on a clean answer is the file written (atomic, encoding/EOL preserved), read back, and
//!    any clean open editor tab reloaded. A tab with unsaved edits blocks the save.
//! 4. If requested, the worker re-verifies and runs `git add` for exactly the written file.
//!
//! Every refusal or failure is shown as an error and leaves the merge editor open with all
//! choices intact. Closing the editor, or opening another conflict, keeps unsaved work as a draft
//! that is restored only against the same index stages and file content.

#[cfg(test)]
mod branch_tests;
mod branches;
mod changes;
mod clone;
mod merge_tab;
mod refused;
mod trust;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant, UNIX_EPOCH};

use horizon::layout::{Fill, Style};
use horizon::prelude::*;
use horizon::ui::editor::{CodeEditor, CodeLensItem, InlineHint, LineChange, LineChangeKind};
use horizon::ui::commands::KeyStroke;
use horizon::ui::compare::CompareSide;
use horizon::ui::{Action, WidgetId};
use horizon_text::TextPosition;

use crate::bridge::AppAction;
use crate::dock::{DockWorkbenchHost, SIDEBAR_ID};
use crate::editor::{ChangeAction, DiffKind, EditorTab, EditorViewConfig, TabId, write_atomic};
use crate::preview::{file_size_text, is_picture_path};
use crate::vcs::permalink::{LinkUse, LinkedPlace};
use crate::words::counted;
use crate::vcs::repository::GitRepository;
use crate::vcs::{
    BinaryVersions, ChangedFile, CommitChanges, CommitVersions, DetailPreview, DiskKind, DiskStamp, GRAPH_COMMITS, GitStatus, GutterChange, GutterKind,
    MergeConflictView, MergeDraft, MergeRefusal, MergeSaveRequest, MergeSession, MergeSessionData,
    MergeWorkResult, Notice, OpenRequest, SourceControlView, format_relative_time, merge_draft_key, now_unix_secs,
    path_key,
};

/// Merge-editor commands for the palette/menus: `(id, title, category)`. Register each with the
/// command table and route the id to `HexApp::vcs_run_command`. Shortcuts shown by the merge
/// editor itself while focused: `Alt+1` current, `Alt+2` incoming, `Alt+3` both (mine first),
/// `Alt+4` both (theirs first), `Alt+F5` / `Shift+Alt+F5` next / previous, `Ctrl+S` save,
/// `Ctrl+Z` undo, `Ctrl+Y` / `Ctrl+Shift+Z` redo, `Esc` close (keeps a draft).
pub(super) const VCS_MERGE_COMMANDS: &[(&str, &str, &str)] = &[
    ("vcs.show_merge", "Git: Open Merge Editor", "Git"),
    ("vcs.close_merge", "Git: Close Merge Editor", "Git"),
    (
        "vcs.discard_merge",
        "Git: Discard Unsaved Merge Result",
        "Git",
    ),
    ("vcs.merge.next", "Git: Next Conflict", "Git"),
    ("vcs.merge.prev", "Git: Previous Conflict", "Git"),
    (
        "vcs.merge.accept_current",
        "Git: Accept Current Change",
        "Git",
    ),
    (
        "vcs.merge.accept_incoming",
        "Git: Accept Incoming Change",
        "Git",
    ),
    (
        "vcs.merge.accept_both",
        "Git: Accept Both Changes (Current First)",
        "Git",
    ),
    (
        "vcs.merge.accept_both_theirs_first",
        "Git: Accept Both Changes (Incoming First)",
        "Git",
    ),
    ("vcs.merge.reset", "Git: Reset Conflict", "Git"),
    ("vcs.merge.rest_current", "Git: Accept Current for All Open Conflicts", "Git"),
    ("vcs.merge.rest_incoming", "Git: Accept Incoming for All Open Conflicts", "Git"),
    ("vcs.merge.start_over", "Git: Start the Merge of This File Over", "Git"),
    ("vcs.merge.base", "Git: Show What Both Sides Began With", "Git"),
    ("vcs.merge.undo", "Git: Undo Merge Edit", "Git"),
    ("vcs.merge.redo", "Git: Redo Merge Edit", "Git"),
    ("vcs.merge.save", "Git: Complete Merge", "Git"),
    (
        "vcs.structural_merge_hor",
        "Git: Structural Merge (.hor)",
        "Git",
    ),
    ("vcs.commit", "Git: Commit", "Git"),
    ("vcs.open_changes", "Git: Open Changes", "Git"),
    ("vcs.stage_file", "Git: Stage Changes", "Git"),
    ("vcs.unstage_file", "Git: Unstage Changes", "Git"),
    ("vcs.discard_file", "Git: Discard Changes", "Git"),
    ("vcs.stage_all", "Git: Stage All Changes", "Git"),
    ("vcs.unstage_all", "Git: Unstage All Changes", "Git"),
    ("vcs.discard_all", "Git: Discard All Changes", "Git"),
    ("vcs.fetch", "Git: Fetch", "Git"),
    ("vcs.pull", "Git: Pull", "Git"),
    ("vcs.pull_rebase", "Git: Pull (Rebase)", "Git"),
    ("vcs.push", "Git: Push", "Git"),
    ("vcs.sync", "Git: Sync (Pull then Push)", "Git"),
    ("vcs.toggle_amend", "Git: Toggle Amend Last Commit", "Git"),
    ("vcs.undo_commit", "Git: Undo Last Commit", "Git"),
    ("vcs.stash_push", "Git: Stash Changes", "Git"),
    ("vcs.stash_pop", "Git: Pop Latest Stash", "Git"),
    ("vcs.stage_change", "Git: Stage Change at Cursor", "Git"),
    ("vcs.unstage_change", "Git: Unstage Change at Cursor", "Git"),
    ("vcs.revert_change", "Git: Revert Change at Cursor", "Git"),
    ("vcs.file_history", "Git: Show File History", "Git"),
    (
        "vcs.show_line_commit",
        "Git: Show Commit of Current Line",
        "Git",
    ),
    ("vcs.copy_permalink", "Git: Copy Permalink to Line", "Git"),
    ("vcs.open_permalink", "Git: Open Permalink to Line", "Git"),
    ("vcs.open_on_the_web", "Git: Open the Branch on the Web", "Git"),
    ("vcs.compare_file_of_commit", "Git: Compare the File of the Commit at the Caret", "Git"),
    (
        "vcs.create_checkpoint",
        "Git: Create Workspace Checkpoint",
        "Git",
    ),
    (
        "vcs.restore_checkpoint",
        "Git: Restore Latest Checkpoint",
        "Git",
    ),
    (
        "vcs.interactive_rebase",
        "Git: Interactive Rebase...",
        "Git",
    ),
    ("vcs.clone", "Git: Clone Repository...", "Git"),
    ("vcs.cancel_clone", "Git: Cancel Cloning", "Git"),
    ("vcs.trusted", "Git: Show Trusted Repositories", "Git"),
    ("vcs.switch_branch", "Git: Switch Branch...", "Git"),
    ("vcs.new_branch", "Git: New Branch...", "Git"),
    ("vcs.rename_branch", "Git: Rename Branch...", "Git"),
    ("vcs.delete_branch", "Git: Delete Branch...", "Git"),
    ("vcs.merge_branch", "Git: Merge a Branch...", "Git"),
    ("vcs.rebase_branch", "Git: Rebase onto a Branch...", "Git"),
    ("vcs.new_tag", "Git: New Tag...", "Git"),
    ("vcs.delete_tag", "Git: Delete Tag...", "Git"),
    ("vcs.continue", "Git: Continue Merge or Rebase", "Git"),
    ("vcs.abort", "Git: Abort Merge or Rebase", "Git"),
];

/// How long the text must stay still before the gutter is measured again, in seconds.
const GUTTER_DELAY: f32 = 0.25;
/// How long the gutter waits after another file comes up, in seconds.
const GUTTER_DELAY_NEW_FILE: f32 = 0.01;
/// How many commits the file history lists.
const FILE_HISTORY_MAX: usize = 200;

/// How long a merge save may wait on the Git worker before the host gives up and says so.
const MERGE_FLOW_TIMEOUT: Duration = Duration::from_secs(120);

/// Per-instance host state for VCS integration inside `HexApp`.
///
/// Cheap and side-effect-free: spawns no threads, reads no files, and starts no Git commands.
#[derive(Default)]
pub(super) struct VcsState {
    /// How long until the next fetch in the background.
    pub(super) fetches_in: Option<Duration>,
    /// The file and document version blame was last asked for, so a version git cannot answer is
    /// asked for once and not on every poll.
    blame_asked: Option<(PathBuf, u64)>,
    /// The comparison whose versions were read last, whether it is one of staged changes, and the status they belong to.
    versions_of: [Option<(PathBuf, bool, u64)>; 2],
    /// The file and document version the gutter last saw, and how long until it is measured.
    gutter_seen: Option<(PathBuf, u64)>,
    gutter_quiet: f32,
    /// The line of the change bar last pressed in the gutter.
    change_line: Option<usize>,
    /// The file whose history is being loaded for a preview tab.
    pending_file_history: Option<PathBuf>,
    pending_diff: Option<(PathBuf, PathBuf, bool)>,
    /// Its tab stays when the next one is looked at.
    keeps_diff: bool,
    /// The tabs with a commit or a stash.
    commits: Vec<(TabId, Rc<CommitChanges>)>,
    last_notice_seen: Option<Notice>,
    /// The single mounted merge editor in the center `Ui` (created on first use, never duplicated).
    merge_widget: Option<WidgetId>,
    /// Path of the session loaded in that widget (mirror, so `&self` queries need no widget access).
    merge_path: Option<PathBuf>,
    /// Repository of that session (mirror); with `merge_path` it forms the draft identity.
    merge_repo: Option<PathBuf>,
    /// Last known "the loaded session has unsaved choices" (refreshed every `vcs_poll`), so
    /// `&self` queries such as `vcs_has_unsaved_drafts` need no widget access.
    merge_dirty_hint: bool,
    /// The tab of that session, and the place the editor was given there.
    merge_tab: Option<TabId>,
    merge_place: Option<Rect>,
    /// The look of the editors that the merge editor has too, and its zoom.
    merge_look: Option<(EditorViewConfig, f32)>,
    /// Sessions that arrived before the center `Ui` could host the widget; retried on poll.
    deferred_sessions: Vec<MergeSessionData>,
    pending_save_confirm: Option<MergeSaveRequest>,
    /// Unsaved merge choices and edits by [`merge_draft_key`] (repository + file), kept until the
    /// file is saved, explicitly discarded, or the draft turns out to be stale. Never cleared by a
    /// workspace switch, and only ever restored into a session of the same repository and file.
    merge_drafts: HashMap<String, MergeDraft>,
    /// The merge save currently waiting on the Git worker, if any (at most one at a time).
    merge_flow: Option<MergeFlow>,
    next_merge_ticket: u64,
    ci_checks: super::ci_checks::CiChecks,
    rebase_widget: Option<WidgetId>,
    rebase_open: bool,
    has_read_trusted: bool,
    question: Option<trust::Shown>,
    /// A list of branches or tags that opens when git has read it.
    list: Option<branches::Waiting>,
    offer: Option<branches::Offer>,
    /// How often git had refused something before what the user last wanted from a list or a command.
    failures_before: Option<u64>,
    /// The failures that were looked at for one that leaves changes in a stash.
    failures_seen: u64,
    clones: clone::Clones,
}

/// A merge save in progress: verify (index + file) -> write -> optional stage.
struct MergeFlow {
    ticket: u64,
    started: Instant,
    req: MergeSaveRequest,
    stage: MergeFlowStage,
}

enum MergeFlowStage {
    /// Waiting for the worker to confirm the index stages and file are unchanged.
    Verifying,
    /// The result is on disk; waiting for the worker to re-verify and `git add` it.
    Staging,
}

impl super::HexApp {
    /// When the checks of the pull request are asked for again, for the status bar.
    pub(super) fn vcs_checks_ask_in(&self) -> Option<std::time::Duration> {
        self.vcs_state.ci_checks.asks_in()
    }

    /// Replaces the inline `vcs.pump()` block in `HexApp::poll_background_modules`.
    ///
    /// Drains background VCS events without running Git on the UI thread, mirrors notices to the
    /// status bar and Output log, opens real before/after editor diffs, attaches 3-way merge
    /// sessions, opens commit/stash previews, updates inline blame inlays, and handles explicit
    /// user-initiated merge save requests.
    pub(super) fn vcs_poll(&mut self, dt: f32) {
        self.vcs_read_trusted();
        let (open_requests, merge_sessions, merge_results, previews, versions, news, notice) = {
            let mut vcs = self.vcs.borrow_mut();
            vcs.pump();
            self.vcs_state.fetches_in = vcs.tick(Instant::now());
            (
                vcs.take_open_requests(),
                vcs.take_merge_sessions(),
                vcs.take_merge_results(),
                vcs.take_detail_previews(),
                vcs.take_commit_versions(),
                vcs.take_news(),
                vcs.last_notice()
                    .filter(|notice| self.vcs_state.last_notice_seen.as_ref() != Some(*notice))
                    .cloned(),
            )
        };

        if let Some(news) = news {
            self.set_status(news, false);
        }
        if let Some(next_notice) = notice {
            self.vcs_state.last_notice_seen = Some(next_notice.clone());
            let is_error = next_notice.is_error();
            self.set_status(next_notice.text, is_error);
        }

        for req in open_requests {
            match req {
                OpenRequest::File(path) => {
                    self.queue.push(AppAction::OpenFile(path));
                }
                OpenRequest::Diff { repo, path, staged } => {
                    self.vcs_state.pending_diff = Some((repo, path, staged));
                    self.vcs_state.keeps_diff = false;
                }
                OpenRequest::KeepDiff => self.vcs_state.keeps_diff = true,
                OpenRequest::Name(repo, name) => self.vcs_ask_for_name(repo, name),
                OpenRequest::Sync(repo) => self.vcs_ask_to_sync(repo),
                OpenRequest::Copy(text) => self.tools_state.pending_clipboard = Some(text),
                OpenRequest::Browse(page) => {
                    if let Err(why) = super::previews::open_external_url(&page) {
                        self.set_status(format!("The page wasn't opened: {why}"), true);
                    }
                }
                OpenRequest::Clone => self.vcs_ask_what_to_clone(),
            }
        }

        self.vcs_follow_clone();
        self.vcs_open_list_when_ready();
        self.vcs_offer_when_refused();
        self.vcs_apply_diff_when_ready();
        self.vcs_follow_versions();
        self.vcs_name_sides();
        self.vcs_show_question();

        let mut sessions = std::mem::take(&mut self.vcs_state.deferred_sessions);
        sessions.extend(merge_sessions);
        for session in sessions {
            self.vcs_attach_merge_session(session);
        }

        for preview in previews {
            self.vcs_open_preview_tab(preview);
        }
        for versions in versions {
            self.vcs_show_commit_versions(versions);
        }
        self.vcs_follow_commit();

        for result in merge_results {
            self.vcs_handle_merge_result(result);
        }
        self.vcs_check_merge_flow_timeout();
        self.vcs_dress_merge();
        self.vcs_drain_merge_saves();
        let is_dirty = self.vcs_merge_dirty();
        if self.vcs_state.merge_dirty_hint != is_dirty {
            self.vcs_state.merge_dirty_hint = is_dirty;
            // Its tab has a dot.
            self.tabs_dirty = true;
        }
        self.vcs_tell_merge_standing();

        self.vcs_sync_gutter(dt);
        if self.settings.borrow().git_blame {
            self.vcs_sync_blame_inlay();
        }
        self.vcs_open_file_history_when_ready();
    }

    /// `gh` starts a git of its own in the folder, which Hex can't tell anything.
    fn vcs_may_ask_github(&self, root: &Path) -> bool {
        let vcs = self.vcs.borrow();
        let is_known = |repo: &crate::vcs::RepositoryState| repo.asks.is_none() && repo.status.is_some() && root.starts_with(&repo.root);
        self.tools.policy.trusts(root) && vcs.repositories().iter().any(is_known)
    }

    /// What the checks of the pull request on GitHub say, for the status bar, as in `6/6 CI`.
    pub(super) fn vcs_ci_status_item(&mut self) -> String {
        let root = self.primary_root().filter(|root| self.vcs_may_ask_github(root));
        self.vcs_state.ci_checks.summary(root.as_deref()).to_owned()
    }

    /// How many files are changed in the repository that is in use.
    pub(super) fn vcs_changes(&self) -> usize {
        let vcs = self.vcs.borrow();
        let active = vcs.active_repository();
        let used = active.and_then(|root| vcs.repositories().iter().find(|repository| repository.root == root));
        let used = used.or_else(|| vcs.repositories().first());
        used.and_then(|repository| repository.status.as_ref()).map_or(0, GitStatus::changed_files)
    }

    /// The branch of the repository that is in use, without anything else. Empty if there is none.
    pub(super) fn vcs_branch(&self) -> String {
        let vcs = self.vcs.borrow();
        let active = vcs.active_repository();
        let used = active.and_then(|root| vcs.repositories().iter().find(|repository| repository.root == root));
        let status = used.or_else(|| vcs.repositories().first()).and_then(|repository| repository.status.as_ref());
        status.and_then(|status| status.branch.clone()).unwrap_or_default()
    }

    /// Returns the active repository's branch label for the status bar (handles detached HEAD).
    pub(super) fn vcs_branch_label(&self) -> String {
        let vcs = self.vcs.borrow();
        let active = vcs.active_repository();
        let status = active
            .and_then(|root| vcs.repositories().iter().find(|r| r.root == root))
            .or_else(|| vcs.repositories().first())
            .and_then(|r| r.status.as_ref());
        let label = status
            .map(GitStatus::branch_display)
            .filter(|label| !label.is_empty())
            .unwrap_or_default();
        let doing = active
            .and_then(|root| vcs.repositories().iter().find(|r| r.root == root))
            .or_else(|| vcs.repositories().first())
            .map_or("", |r| r.operation.doing());
        let label = match doing {
            "" => label,
            _ if label.is_empty() => label,
            doing => format!("{label} ({doing})"),
        };
        if label.is_empty() {
            return label;
        }
        let label = match status.map_or(0, GitStatus::changed_files) {
            0 => label,
            count => format!("{label}, {}", counted(count, "change")),
        };
        let sync = vcs.sync_label();
        if sync.is_empty() || sync == "Synced" {
            label
        } else {
            format!("{label}  {sync}")
        }
    }

    /// Lets go of what the gutter holds for a tab that closed.
    pub(super) fn vcs_forget_tab(&mut self, path: &Path) {
        self.vcs.borrow_mut().forget_gutter(path);
        if self
            .vcs_state
            .gutter_seen
            .as_ref()
            .is_some_and(|(p, _)| p == path)
        {
            self.vcs_state.gutter_seen = None;
        }
    }

    /// The root of the repository commands act on: the active one, else the one the active file
    /// is in, else the first.
    pub(super) fn vcs_active_repo_root(&self) -> Option<PathBuf> {
        let vcs = self.vcs.borrow();
        if let Some(root) = vcs.active_repository() {
            return Some(root.to_path_buf());
        }
        if let Some(path) = self.editor.active_tab().and_then(|tab| tab.path()) {
            if let Some(repo) = vcs.repo_for_path(path) {
                return Some(repo.root.clone());
            }
        }
        vcs.repositories().first().map(|r| r.root.clone())
    }

    /// Find searches in the lists of the panel while that has the keyboard. False where somebody works in something else.
    pub(super) fn vcs_takes_find(&mut self) -> bool {
        if self.keyboard_pane().as_deref() != Some(SIDEBAR_ID) {
            return false;
        }
        let panel = self.vcs_panel;
        let found = self.with_sidebar_ui(|ui| {
            let panel = panel.filter(|panel| ui.focused() == Some(*panel))?;
            ui.get_mut::<SourceControlView>(panel).map(|panel| panel.search())
        });
        found.flatten().is_some()
    }

    /// Routes `Action::Custom("vcs:...")` emitted by `SourceControlView` or `MergeConflictView`.
    /// Returns `true` when the action was handled.
    pub(super) fn vcs_handle_custom_action(&mut self, raw: &str) -> bool {
        if let Some(command) = raw.strip_prefix("vcs:run:") {
            self.queue.push(AppAction::RunCommand(command.to_owned()));
            return true;
        }
        if let Some(path_str) = raw.strip_prefix("vcs:open_file:") {
            self.queue
                .push(AppAction::OpenFile(PathBuf::from(path_str)));
            return true;
        }
        if raw.starts_with("vcs:open_diff:")
            || raw.starts_with("vcs:open_merge:")
            || raw.starts_with("vcs:show_commit:")
        {
            // Concrete request payloads are drained cleanly on vcs_poll().
            return true;
        }
        if raw == "vcs:merge_save" {
            self.vcs_drain_merge_saves();
            return true;
        }
        false
    }

    /// Closes the active 3-way merge conflict view without saving or modifying any files.
    ///
    /// Unsaved choices and edits are kept as a draft for that file and come back when the same
    /// conflict is opened again against the same index stages and file content.
    pub(super) fn vcs_close_merge(&mut self) {
        if self.vcs_state.merge_path.is_none() {
            return;
        }
        let kept = self.vcs_stash_merge_draft();
        self.vcs_clear_merge_session();
        if let Some(name) = kept {
            self.set_status(
                format!(
                    "Merge editor closed. Your unsaved choices for {name} are kept; open the conflict again to continue."
                ),
                false,
            );
        }
    }

    /// Closes the merge editor and throws away its unsaved choices and any stored draft for that
    /// file. Only for an explicit "close without saving" decision.
    pub(super) fn vcs_discard_merge(&mut self) {
        let Some(path) = self.vcs_state.merge_path.clone() else {
            return;
        };
        let key = merge_draft_key(self.vcs_state.merge_repo.as_deref(), &path);
        self.vcs_state.merge_drafts.remove(&key);
        self.vcs_clear_merge_session();
        self.set_status(
            format!(
                "Discarded the unsaved merge result of {}.",
                merge_file_name(&path)
            ),
            false,
        );
    }

    /// Whether a merge save is waiting on the Git worker (a second save is refused meanwhile).
    pub(super) fn vcs_merge_busy(&self) -> bool {
        self.vcs_state.merge_flow.is_some()
    }

    /// Whether a merge session is loaded (shown or hidden behind a document).
    pub(super) fn vcs_has_active_merge(&self) -> bool {
        self.vcs_state.merge_path.is_some()
    }

    /// Whether the open merge session holds choices or edits that are not saved.
    pub(super) fn vcs_merge_dirty(&self) -> bool {
        self.vcs_look_at_merge(MergeConflictView::has_unsaved_changes).unwrap_or(false)
    }

    /// Whether the tab of the merge has a dot.
    pub(super) fn vcs_merge_has_dot(&self) -> bool {
        self.vcs_state.merge_dirty_hint
    }

    /// Brings the tab with the merge to the front.
    pub(super) fn vcs_show_merge(&mut self) {
        if self.vcs_open_merge_of_text() {
            return;
        }
        if self.vcs_state.merge_path.is_none() {
            self.set_status(
                "No merge conflict is open. Open one from Source Control.",
                false,
            );
            return;
        }
        self.vcs_select_merge_tab();
    }

    /// Opens the merge editor for the file on show, when it has a conflict and isn't the one that is open there already.
    fn vcs_open_merge_of_text(&mut self) -> bool {
        if self.vcs_merge_visible() || !self.conflicts_are_here() {
            return false;
        }
        let Some(tab) = self.editor.active_tab() else { return false };
        let Some(path) = tab.path().map(Path::to_path_buf) else { return false };
        let unsaved = self.documents_is_unsaved(tab);
        let repo = self.vcs.borrow().repo_for_path(&path).map(|repo| repo.root.clone());
        let Some(repo) = repo else { return false };
        if self.vcs_view_shows(Some(&repo), &path) {
            return false;
        }
        if unsaved {
            // It reads the file, and would take the conflicts back that were settled in the text.
            let name = merge_file_name(&path);
            self.set_status(format!("Save {name} first, the merge editor works on the file."), false);
            return true;
        }
        self.vcs.borrow_mut().request_open_merge(repo, path);
        true
    }

    /// Removes the merge editor from the center `Ui` (workspace close, window rebuild, quit).
    /// Unsaved choices stay in memory as a draft; nothing is written.
    pub(super) fn vcs_teardown_merge(&mut self) {
        self.vcs_stash_merge_draft();
        self.vcs_drop_merge_tab();
        let id = self.vcs_state.merge_widget.take();
        self.vcs_state.merge_path = None;
        self.vcs_state.merge_repo = None;
        self.vcs_state.merge_dirty_hint = false;
        self.vcs_state.pending_save_confirm = None;
        if let Some(id) = id {
            self.with_center_ui(|center_ui| {
                center_ui.remove(id);
            });
        }
    }

    /// Routes an action emitted by a center-`Ui` widget. Returns `true` when `widget` is the
    /// merge editor and the action was consumed, so it is never dispatched twice.
    pub(super) fn vcs_handle_center_action(&mut self, widget: WidgetId, action: &Action) -> bool {
        if self.vcs_state.merge_widget != Some(widget) {
            return false;
        }
        match action {
            Action::Custom(raw) => self.vcs_handle_custom_action(raw) || raw.starts_with("vcs:"),
            _ => false,
        }
    }

    /// Runs a merge-editor palette/menu command by id. Returns `false` for unknown ids.
    /// See [`VCS_MERGE_COMMANDS`] for the ids and titles to register.
    pub(super) fn vcs_run_command(&mut self, id: &str) -> bool {
        use horizon_ui::merge::MergeChoice;
        let known = VCS_MERGE_COMMANDS.iter().any(|(cmd, _, _)| *cmd == id);
        if !known {
            return false;
        }
        if self.vcs_run_git_command(id) {
            return true;
        }
        match id {
            "vcs.show_merge" => self.vcs_show_merge(),
            "vcs.close_merge" => self.vcs_close_merge(),
            "vcs.discard_merge" => self.vcs_discard_merge(),
            _ => {
                if !self.vcs_merge_visible() {
                    if !self.conflicts_run(id) {
                        self.set_status("There is no conflict in this file, and no merge editor is open.", false);
                    }
                    return true;
                }
                let applied = match id {
                    "vcs.merge.next" => self.vcs_merge_mut(|v| v.step_conflict(1)).is_some(),
                    "vcs.merge.prev" => self.vcs_merge_mut(|v| v.step_conflict(-1)).is_some(),
                    "vcs.merge.accept_current" => self
                        .vcs_merge_mut(|v| v.accept_selected(MergeChoice::Mine))
                        .unwrap_or(false),
                    "vcs.merge.accept_incoming" => self
                        .vcs_merge_mut(|v| v.accept_selected(MergeChoice::Theirs))
                        .unwrap_or(false),
                    "vcs.merge.accept_both" => self
                        .vcs_merge_mut(|v| v.accept_selected(MergeChoice::BothMineFirst))
                        .unwrap_or(false),
                    "vcs.merge.accept_both_theirs_first" => self
                        .vcs_merge_mut(|v| v.accept_selected(MergeChoice::BothTheirsFirst))
                        .unwrap_or(false),
                    "vcs.merge.reset" => self
                        .vcs_merge_mut(|v| v.accept_selected(MergeChoice::Unresolved))
                        .unwrap_or(false),
                    "vcs.merge.rest_current" => self.vcs_merge_mut(|v| v.accept_open(MergeChoice::Mine)).is_some(),
                    "vcs.merge.rest_incoming" => self.vcs_merge_mut(|v| v.accept_open(MergeChoice::Theirs)).is_some(),
                    "vcs.merge.start_over" => self.vcs_merge_mut(MergeConflictView::start_over).is_some(),
                    "vcs.merge.base" => self.vcs_merge_mut(MergeConflictView::toggle_base).is_some(),
                    "vcs.merge.undo" => {
                        self.vcs_merge_mut(MergeConflictView::undo).unwrap_or(false)
                    }
                    "vcs.merge.redo" => {
                        self.vcs_merge_mut(MergeConflictView::redo).unwrap_or(false)
                    }
                    "vcs.structural_merge_hor" => {
                        self.vcs_structural_merge_hor();
                        true
                    }
                    "vcs.merge.save" => {
                        let queued = self.vcs_merge_mut(|v| v.queue_save(true)).unwrap_or(false);
                        if queued {
                            self.vcs_drain_merge_saves();
                        }
                        queued
                    }
                    _ => false,
                };
                if !applied
                    && matches!(
                        id,
                        "vcs.merge.accept_current"
                            | "vcs.merge.accept_incoming"
                            | "vcs.merge.accept_both"
                            | "vcs.merge.accept_both_theirs_first"
                            | "vcs.merge.reset"
                    )
                {
                    self.set_status("Select a conflict in the merge editor first.", false);
                }
            }
        }
        true
    }

    /// Runs a remote, stash, commit or editor-change command. Returns `false` for the merge
    /// editor's own commands, which the caller handles.
    fn vcs_run_git_command(&mut self, id: &str) -> bool {
        if self.vcs_run_branch_command(id) || self.vcs_run_change_command(id) || self.vcs_run_clone_command(id) {
            return true;
        }
        match id {
            "vcs.fetch" | "vcs.pull" | "vcs.pull_rebase" | "vcs.push" | "vcs.sync"
            | "vcs.toggle_amend" | "vcs.undo_commit" | "vcs.stash_push" | "vcs.stash_pop" => {
                let Some(repo) = self.vcs_active_repo_root() else {
                    self.set_status("No Git repository is open.", true);
                    return true;
                };
                let mut vcs = self.vcs.borrow_mut();
                self.vcs_state.failures_before = Some(vcs.failures());
                match id {
                    "vcs.fetch" => vcs.fetch(repo),
                    "vcs.pull" => vcs.pull(repo, false),
                    "vcs.pull_rebase" => vcs.pull(repo, true),
                    "vcs.push" => vcs.push(repo),
                    "vcs.sync" => vcs.sync(repo),
                    "vcs.toggle_amend" => {
                        let on = !vcs.is_amending();
                        vcs.set_amend(on);
                    }
                    "vcs.undo_commit" => vcs.undo_last_commit(repo),
                    "vcs.stash_push" => vcs.stash_push(repo, None, false),
                    _ => vcs.pop_latest_stash(repo),
                }
                true
            }
            "vcs.stage_change" => {
                if !self.vcs_act_in_diff(ChangeAction::Stage) {
                    self.vcs_stage_change();
                }
                true
            }
            "vcs.unstage_change" => {
                if !self.vcs_act_in_diff(ChangeAction::Unstage) {
                    self.set_status("Open the staged changes of a file to unstage one of them.", true);
                }
                true
            }
            "vcs.revert_change" => {
                if !self.vcs_act_in_diff(ChangeAction::Revert) {
                    self.vcs_revert_change();
                }
                true
            }
            "vcs.file_history" => {
                self.vcs_request_file_history();
                true
            }
            "vcs.show_line_commit" => {
                self.vcs_show_line_commit();
                true
            }
            "vcs.copy_permalink" => {
                self.vcs_make_permalink(LinkUse::Copy);
                true
            }
            "vcs.open_permalink" => {
                self.vcs_make_permalink(LinkUse::Open);
                true
            }
            "vcs.open_on_the_web" => {
                match self.vcs_active_repo_root() {
                    Some(repo) => self.vcs.borrow_mut().open_on_the_web(repo),
                    None => self.set_status("No Git repository is open.", true),
                }
                true
            }
            "vcs.compare_file_of_commit" => {
                if !self.vcs_compare_file_of_commit() {
                    self.set_status("Open a commit first, from the history in Source Control.", false);
                }
                true
            }
            "vcs.create_checkpoint" => {
                self.vcs_create_checkpoint();
                true
            }
            "vcs.restore_checkpoint" => {
                self.vcs_restore_checkpoint();
                true
            }
            "vcs.interactive_rebase" => {
                self.vcs_open_interactive_rebase();
                true
            }
            "vcs.trusted" => {
                self.vcs_list_trusted();
                true
            }
            _ => false,
        }
    }

    fn vcs_create_checkpoint(&mut self) {
        let Some(repo) = self
            .vcs
            .borrow()
            .active_repository()
            .map(std::path::Path::to_path_buf)
            .or_else(|| self.primary_root())
        else {
            self.set_status("No Git repository open for checkpoint.", true);
            return;
        };
        if !self.vcs.borrow_mut().may_write(&repo) {
            return;
        }
        match crate::vcs::create_checkpoint(&repo, None) {
            Ok(cp) => self.set_status(
                format!(
                    "Saved checkpoint '{}' ({})",
                    cp.label,
                    &cp.oid[..cp.oid.len().min(7)]
                ),
                false,
            ),
            Err(err) => self.set_status(format!("Checkpoint failed: {err}"), true),
        }
    }

    fn vcs_restore_checkpoint(&mut self) {
        let Some(repo) = self
            .vcs
            .borrow()
            .active_repository()
            .map(std::path::Path::to_path_buf)
            .or_else(|| self.primary_root())
        else {
            self.set_status("No Git repository open for checkpoint restore.", true);
            return;
        };
        if !self.vcs.borrow_mut().may_write(&repo) {
            return;
        }
        match crate::vcs::restore_checkpoint(&repo, None) {
            Ok(cp) => {
                self.vcs
                    .borrow_mut()
                    .dispatch(crate::vcs::SourceControlAction::RefreshAll);
                self.set_status(format!("Restored checkpoint '{}'", cp.label), false);
            }
            Err(err) => self.set_status(format!("Restore checkpoint failed: {err}"), true),
        }
    }

    fn vcs_open_interactive_rebase(&mut self) {
        let Some(repo) = self
            .vcs
            .borrow()
            .active_repository()
            .map(std::path::Path::to_path_buf)
            .or_else(|| self.primary_root())
        else {
            self.set_status("No Git repository open for interactive rebase.", true);
            return;
        };
        // Asked before the plan is made, so that it isn't lost.
        if !self.vcs.borrow_mut().may_write(&repo) {
            return;
        }
        let plan = match crate::vcs::load_rebase_plan(&repo, crate::vcs::PLANNED_COMMITS) {
            Ok(plan) => plan,
            Err(err) => {
                self.set_status(err, true);
                return;
            }
        };
        let widget = match self.vcs_state.rebase_widget {
            Some(id) => {
                if let Some(view) = self.ui.get_mut::<crate::vcs::RebaseView>(id) {
                    view.set_plan(plan);
                }
                id
            }
            None => {
                let id = self.ui.add(crate::vcs::RebaseView::of(crate::vcs::RebasePlanner::new(plan)));
                self.vcs_state.rebase_widget = Some(id);
                id
            }
        };
        let z = self.popup_next_z();
        self.ui.set_z(widget, z);
        self.ui.set_visible(widget, true);
        self.ui.set_focus(Some(widget));
        self.vcs_state.rebase_open = true;
        self.layout_dirty = true;
        self.ui.request_redraw();
    }

    #[allow(dead_code)] // for `fit_layout` in `app.rs`
    pub(super) fn vcs_rebase_visible(&self) -> bool {
        self.vcs_state.rebase_open
    }

    #[allow(dead_code)] // for `fit_layout` in `app.rs`
    pub(super) fn vcs_rebase_layout(&mut self, viewport: horizon_core::Rect) {
        if !self.vcs_state.rebase_open {
            return;
        }
        let Some(id) = self.vcs_state.rebase_widget else {
            return;
        };
        let (size, least) = (glam::vec2(680.0, 460.0), glam::vec2(320.0, 220.0));
        super::workspace::in_the_middle(&mut self.ui, id, viewport, size, least);
    }

    #[allow(dead_code)] // for action routing in `app.rs`
    pub(super) fn vcs_handle_rebase_action(&mut self, widget: WidgetId, action: &Action) -> bool {
        if self.vcs_state.rebase_widget != Some(widget) {
            return false;
        }
        let Action::Custom(cmd) = action else {
            return false;
        };
        match cmd.as_str() {
            crate::vcs::REBASE_CANCEL => self.vcs_close_rebase(widget),
            crate::vcs::REBASE_RUN => {
                let plan = self.ui.get::<crate::vcs::RebaseView>(widget).map(|view| view.plan().clone());
                self.vcs_close_rebase(widget);
                if let Some(plan) = plan {
                    self.vcs.borrow_mut().dispatch(crate::vcs::SourceControlAction::Rebase { plan });
                }
            }
            _ => return false,
        }
        true
    }

    fn vcs_close_rebase(&mut self, widget: WidgetId) {
        self.vcs_state.rebase_open = false;
        self.ui.set_visible(widget, false);
        self.focus_editor_slot();
        self.ui.request_redraw();
    }

    /// Whether a key is one that the merge editor has for its answers. The views of the agents are on the same ones, and somebody
    /// who merges means the answer.
    pub(super) fn vcs_merge_takes(&self, stroke: KeyStroke) -> bool {
        let answers = [Key::Number1, Key::Number2, Key::Number3, Key::Number4, Key::F5];
        let only_alt = stroke.alt && !stroke.control && !stroke.raw_control;
        if !(only_alt && answers.contains(&stroke.key) && self.vcs_merge_visible() && self.ui.focused() == self.workbench_host) {
            return false;
        }
        let workbench = self.workbench_host.and_then(|id| self.ui.get::<DockWorkbenchHost>(id));
        workbench.is_some_and(|workbench| {
            workbench.keyboard_pane().is_none()
                && workbench.read_center_ui(|center| center.focused() == self.vcs_state.merge_widget) == Some(true)
        })
    }

    /// Runs `f` on the mounted merge editor, if it exists.
    pub(super) fn vcs_merge_mut<R>(&mut self, f: impl FnOnce(&mut MergeConflictView) -> R) -> Option<R> {
        let id = self.vcs_state.merge_widget?;
        let wb_id = self.workbench_host?;
        let wb = self.ui.get_mut::<DockWorkbenchHost>(wb_id)?;
        let center_ui = wb.center_ui_mut()?;
        center_ui.get_mut::<MergeConflictView>(id).map(f)
    }

    /// Creates the single merge editor in the center `Ui` (hidden) on first use.
    fn vcs_ensure_merge_widget(&mut self) -> Option<WidgetId> {
        if let Some(id) = self.vcs_state.merge_widget {
            return Some(id);
        }
        let id = self.with_center_ui(|center_ui| {
            let id = center_ui.add(MergeConflictView::default());
            center_ui.set_style(
                id,
                Style {
                    anchor: Origin::TopLeft,
                    pivot: Some(Origin::TopLeft),
                    fill: Fill::Both,
                    ..Default::default()
                },
            );
            center_ui.set_visible(id, false);
            id
        })?;
        self.vcs_state.merge_widget = Some(id);
        self.vcs_state.merge_look = None;
        Some(id)
    }

    /// Gives the merge editor the font size and the other settings of the editors, when they changed.
    fn vcs_dress_merge(&mut self) {
        if !self.vcs_merge_visible() {
            return;
        }
        let is_known = |(config, zoom): &(EditorViewConfig, f32)| config == self.editor.config() && *zoom == self.editor.zoom();
        if self.vcs_state.merge_look.as_ref().is_some_and(is_known) {
            return;
        }
        let look = (self.editor.config().clone(), self.editor.zoom());
        let Some(id) = self.vcs_state.merge_widget else { return };
        let host = self.workbench_host.and_then(|host| self.ui.get_mut::<DockWorkbenchHost>(host));
        let Some(center) = host.and_then(DockWorkbenchHost::center_ui_mut) else { return };
        let Some(view) = center.get_mut::<MergeConflictView>(id) else { return };
        view.dress(|code| self.editor.dress(code));
        self.vcs_state.merge_look = Some(look);
        self.ui.request_redraw();
    }

    /// The size the wheel zoomed the texts of the merge editor to, once.
    pub(super) fn vcs_take_merge_zoom(&mut self) -> Option<f32> {
        if !self.vcs_merge_visible() {
            return None;
        }
        self.vcs_merge_mut(MergeConflictView::take_zoomed_font_size).flatten()
    }

    /// Takes and processes the Save requests the merge editor queued (each exactly once).
    fn vcs_drain_merge_saves(&mut self) {
        if self.vcs_look_at_merge(|view| view.asks_host()) != Some(true) {
            return;
        }
        let requests = self
            .vcs_merge_mut(|view| view.take_save_requests())
            .unwrap_or_default();
        for req in requests {
            self.vcs_apply_merge_save(req);
        }
        if let Some(why) = self.vcs_merge_mut(|view| view.take_not_saved()).flatten() {
            self.set_status(why, true);
        }
    }

    /// Unloads the merge session from the single widget and hides it. Callers decide beforehand
    /// whether the buffer is kept as a draft.
    fn vcs_clear_merge_session(&mut self) {
        self.vcs_merge_mut(MergeConflictView::clear_session);
        self.vcs_state.merge_path = None;
        self.vcs_state.merge_repo = None;
        self.vcs_state.merge_dirty_hint = false;
        self.vcs_state.pending_save_confirm = None;
        self.vcs_drop_merge_tab();
    }

    /// Explicitly resolves a save paused because conflict markers were still unresolved.
    pub(super) fn vcs_confirm_pending_merge_save(&mut self, proceed: bool) {
        let Some(req) = self.vcs_state.pending_save_confirm.take() else {
            return;
        };
        if !proceed {
            self.set_status("Merge save cancelled; file unchanged.", false);
            return;
        }
        self.vcs_begin_merge_save(req);
    }

    /// Whether a merge save is waiting for explicit confirmation despite unresolved conflicts.
    pub(super) fn vcs_pending_merge_save(&self) -> Option<&MergeSaveRequest> {
        self.vcs_state.pending_save_confirm.as_ref()
    }

    /// Turns the setting for the blame in the line of the caret on or off.
    pub(super) fn vcs_toggle_blame(&mut self) {
        let on = !self.settings.borrow().git_blame;
        self.settings.borrow_mut().git_blame = on;
        self.session_state.controller.mark_dirty();
        self.set_status(if on { "Inline Git blame enabled." } else { "Inline Git blame disabled." }, false);
    }

    /// The setting is another one now, wherever it was changed.
    pub(super) fn vcs_blame_switched(&mut self, on: bool) {
        if on {
            self.vcs_request_active_blame();
        } else {
            self.vcs_clear_blame_inlay();
        }
    }

    /// Explicitly requests Git blame for the currently active editor buffer (non-blocking).
    pub(super) fn vcs_request_active_blame(&mut self) {
        let Some(path) = self.vcs_active_file() else {
            return;
        };
        let Some((text, version)) =
            self.vcs_with_code_editor(|ed| (ed.document().text(), ed.document().version()))
        else {
            return;
        };
        let repo = self
            .vcs
            .borrow()
            .repo_for_path(&path)
            .map(|r| r.root.clone());
        let Some(repo) = repo else {
            return;
        };
        self.vcs_state.blame_asked = Some((path.clone(), version));
        self.vcs
            .borrow_mut()
            .request_blame(repo, path, text, version);
    }

    fn vcs_apply_diff_when_ready(&mut self) {
        let Some((want_repo, want_path, want_staged)) = self.vcs_state.pending_diff.clone() else {
            return;
        };
        let ready = {
            let vcs = self.vcs.borrow();
            let diff = vcs.diff_view();
            if diff.loading {
                None
            } else if diff.repo.as_deref() == Some(want_repo.as_path())
                && diff.path.as_deref() == Some(want_path.as_path())
                && diff.staged == want_staged
            {
                Some((diff.before.clone(), diff.after.clone()))
            } else {
                None
            }
        };
        let Some((before, after)) = ready else {
            return;
        };
        self.vcs_state.pending_diff = None;
        let binary = self.vcs.borrow_mut().take_binary_versions();
        let name = want_path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| want_path.to_string_lossy().into_owned());
        let kind = if want_staged { DiffKind::Staged } else { DiffKind::Changes };
        let known = self.open_tabs();
        match binary {
            Some(versions) if is_picture_path(&want_path) => {
                self.previews_compare_versions(&want_path, want_staged, name, versions);
                if self.look_at_new_tab(&known) {
                    self.after_tab_change();
                }
                self.vcs_keep_diff();
                return;
            }
            Some(versions) => {
                self.set_status(about_binary(&name, &versions), false);
                return;
            }
            None => {}
        }
        self.with_editor(|ed| {
            ed.open_diff(&want_path, kind, name, &before, &after, None);
        });
        if self.look_at_new_tab(&known) {
            self.layout_dirty = true;
        }
        self.tabs_dirty = true;
        self.vcs_keep_diff();
        self.mount_active_editor();
    }

    fn vcs_keep_diff(&mut self) {
        if std::mem::take(&mut self.vcs_state.keeps_diff) {
            self.keep_tab(self.editor.active_tab().map(crate::editor::EditorTab::id));
        }
    }

    /// The file of the comparison in the window was written, which is a change for a comparison that isn't an editor.
    pub(super) fn vcs_read_versions_again(&mut self) {
        self.vcs_state.versions_of = Default::default();
    }

    /// The comparisons in the window go along with what is staged and committed, in Hex or by another program.
    fn vcs_follow_versions(&mut self) {
        let loaded = self.vcs.borrow_mut().take_versions();
        let [front, second] = self.previews_shown_pairs_of_git();
        let shown = [self.documents_shown_diff_of_git(false).or(front), self.documents_shown_diff_of_git(true).or(second)];
        for (beside, shown) in [false, true].into_iter().zip(shown) {
            let Some((path, staged)) = shown else {
                self.vcs_state.versions_of[usize::from(beside)] = None;
                continue;
            };
            for versions in loaded.iter().filter(|versions| versions.staged == staged && versions.path == path) {
                if let Some(binary) = versions.binary.clone() {
                    self.previews_renew_versions(&path, staged, binary);
                    continue;
                }
                let after = staged.then_some(versions.after.as_str());
                self.documents_with_diff(beside, |diff| diff.take_versions(&versions.before, after));
            }
            let Some(serial) = self.vcs.borrow().status_serial(&path) else { continue };
            let now = Some((path, staged, serial));
            let of = &mut self.vcs_state.versions_of[usize::from(beside)];
            if *of != now {
                *of = now;
                if let Some((path, ..)) = of {
                    self.vcs.borrow_mut().request_versions(path, staged);
                }
            }
        }
    }

    /// Says above the two sides of a comparison which commit the old one is of, and when the file was written.
    fn vcs_name_sides(&mut self) {
        for beside in [false, true] {
            let Some((path, staged)) = self.documents_shown_diff_of_git(beside) else { continue };
            let sides = self.vcs_sides_of(&path, staged);
            if self.documents_look_at_diff(beside, |diff| *diff.sides() != sides) == Some(true) {
                self.documents_with_diff(beside, |diff| diff.set_sides(sides));
            }
        }
    }

    fn vcs_sides_of(&mut self, path: &Path, staged: bool) -> [CompareSide; 2] {
        let mut vcs = self.vcs.borrow_mut();
        let root = vcs.repo_for_path(path).map(|repository| repository.root.clone());
        let commit = root.and_then(|root| {
            let is_of_it = vcs.graph().repo.as_ref().is_some_and(|of| path_key(of) == path_key(&root));
            if !is_of_it && !vcs.graph().loading {
                vcs.request_graph(root, None, GRAPH_COMMITS);
                return None;
            }
            let head = vcs.graph().rows.iter().filter(|_| is_of_it).map(|row| &row.commit).find(|commit| commit.is_head)?;
            Some(format!("{}, {}", head.subject, format_relative_time(head.timestamp_secs, now_unix_secs())))
        });
        let commit = commit.unwrap_or_else(|| "the last commit".to_owned());
        if staged {
            return [CompareSide::new("Before", commit), CompareSide::new("Now", "staged")];
        }
        let before = if vcs.file_state(path).staged { "staged".to_owned() } else { commit };
        let tab = self.editor.tabs().iter().find(|tab| tab.note() == DiffKind::Changes.note() && tab.is_of(path));
        let saved = tab.and_then(EditorTab::saved_at).and_then(|at| at.duration_since(UNIX_EPOCH).ok());
        let now = saved.map_or_else(|| "in the folder".to_owned(), |at| format!("saved {}", format_relative_time(at.as_secs() as i64, now_unix_secs())));
        [CompareSide::new("Before", before), CompareSide::new("Now", now)]
    }

    /// Does something with one change of the comparison in the window, the one that the caret is in. `false` when there is none.
    fn vcs_act_in_diff(&mut self, action: ChangeAction) -> bool {
        let refused = self.documents_with_shown_diff(|diff| {
            let Some(at) = diff.change_at_caret() else { return Some("There is no change on this line.") };
            (!diff.act(action, at)).then_some(match action {
                ChangeAction::Stage => "Only changes that aren't staged yet can be staged.",
                ChangeAction::Unstage => "Only changes that are staged can be unstaged.",
                ChangeAction::Revert => "This side can't be edited, so nothing can be reverted.",
            })
        });
        if let Some(Some(why)) = refused {
            self.set_status(why, true);
        }
        refused.is_some()
    }

    /// Shows a text of git in a tab that has its name. One that is only looked at gives its place to the next one, as a file
    /// does, and a commit that has a tab already comes to the front in it.
    fn vcs_open_preview_tab(&mut self, preview: DetailPreview) {
        let DetailPreview { name, text, commit, stays } = preview;
        let known = self.open_tabs();
        self.vcs_state.commits.retain(|(id, _)| known.contains(id));
        let is_it = |of: &CommitChanges| commit.as_ref().is_some_and(|it| it.hash == of.hash && path_key(&it.repo) == path_key(&of.repo));
        let open = self.vcs_state.commits.iter().find(|(_, of)| is_it(of)).map(|(id, _)| *id);
        let language = if commit.is_some() { "diff" } else { "plaintext" };
        let id = self.with_editor(|ed| match open.and_then(|id| ed.tab_by_id(id)).map(|(index, _)| index) {
            Some(index) => {
                ed.select_tab(index);
                open
            }
            None => Some(ed.open_text(&name, language, &text)),
        });
        if let (Some(id), Some(commit), None) = (id, commit, open) {
            self.vcs_state.commits.push((id, Rc::new(commit)));
        }
        if stays {
            self.keep_tab(id);
        } else if self.look_at_new_tab(&known) {
            self.layout_dirty = true;
        }
        self.tabs_dirty = true;
        self.mount_active_editor();
    }

    /// The commit in the tab in front, if that shows one.
    fn vcs_shown_commit(&self) -> Option<(TabId, Rc<CommitChanges>)> {
        let id = self.editor.active_tab()?.id();
        self.vcs_state.commits.iter().find(|(of, _)| *of == id).map(|(id, commit)| (*id, Rc::clone(commit)))
    }

    /// Above each file of the commit in front there is a button that compares its two versions.
    fn vcs_follow_commit(&mut self) {
        let Some((_, commit)) = self.vcs_shown_commit() else { return };
        let pressed = self.with_mounted_editor(|code| {
            if code.lenses().is_empty() && !commit.files.is_empty() {
                let texts = commit.files.iter().filter(|file| file.is_text);
                let lens = |file: &ChangedFile| CodeLensItem {
                    line: file.line,
                    title: format!("Compare {} Side by Side", file.name()),
                    above: true,
                    command: String::new(),
                };
                code.set_lenses(texts.map(lens).collect());
            }
            code.take_clicked_lens()
        });
        if let Some(lens) = pressed.flatten() {
            self.vcs_compare_in_commit(lens.line);
        }
    }

    /// Compares the two versions of the file whose changes the caret is in. False when the tab in front has no commit.
    pub(super) fn vcs_compare_file_of_commit(&mut self) -> bool {
        if self.vcs_shown_commit().is_none() {
            return false;
        }
        let line = self.with_mounted_editor(|code| code.caret_position().line);
        self.vcs_compare_in_commit(line.unwrap_or_default());
        true
    }

    fn vcs_compare_in_commit(&mut self, line: usize) {
        let Some((tab, commit)) = self.vcs_shown_commit() else { return };
        // Above the first one is what the commit is about.
        let Some(file) = commit.files.iter().rfind(|file| file.line <= line).or(commit.files.first()) else {
            self.set_status("This commit changes no file.", false);
            return;
        };
        // Somebody works with the commit, so the comparison doesn't take its place.
        self.keep_tab(Some(tab));
        self.vcs.borrow_mut().compare_in_commit(commit.repo.clone(), commit.hash.clone(), file.clone());
    }

    fn vcs_show_commit_versions(&mut self, versions: CommitVersions) {
        let name = versions.file.name().to_owned();
        let Some([before, after]) = versions.texts else {
            self.set_status(format!("{name} isn't a text, so its versions can't be compared."), false);
            return;
        };
        let short = versions.commit.get(..7).unwrap_or(&versions.commit).to_owned();
        let path: PathBuf = versions.repo.iter().chain(Path::new(versions.file.path())).collect();
        let known = self.open_tabs();
        self.compare_show(&path, format!("{name} ({short})"), &before, &after);
        let sides = [CompareSide::new("Before", format!("as it was before {short}")), CompareSide::new("After", format!("as {short} left it"))];
        self.documents_with_shown_diff(|diff| diff.set_sides(sides));
        if self.look_at_new_tab(&known) {
            self.layout_dirty = true;
        }
    }

    /// Entry point for a Save request from the merge editor. Nothing is written here: unresolved
    /// conflicts need explicit confirmation, then the Git worker verifies the index and the file.
    fn vcs_apply_merge_save(&mut self, req: MergeSaveRequest) {
        if self.vcs_merge_busy() {
            self.set_status(
                "A merge save is still in progress. Wait for it to finish, then save again.",
                true,
            );
            return;
        }
        if !self.vcs_view_shows(req.repo.as_deref(), &req.path) {
            self.set_status(
                format!(
                    "The merge editor no longer shows {}; nothing was saved.",
                    req.path.display()
                ),
                true,
            );
            return;
        }
        if req.unresolved_count > 0 && !req.delete_file {
            let count = req.unresolved_count;
            self.vcs_state.pending_save_confirm = Some(req);
            self.set_status(
                format!(
                    "{} left. Confirm the save to keep the text as it is.",
                    crate::words::counted(count, "unresolved conflict")
                ),
                true,
            );
            return;
        }
        self.vcs_begin_merge_save(req);
    }

    /// Why `path` cannot be overwritten right now because an editor tab holds unsaved work.
    fn vcs_open_tab_blocks_merge(&mut self, path: &Path) -> Option<String> {
        let dirty = self.with_editor(|ed| {
            let is_of = |tab: &crate::editor::EditorTab| tab.path().is_some_and(|it| crate::workspace::paths_same(it, path));
            ed.tabs().iter().any(|tab| is_of(tab) && tab.is_dirty())
        });
        dirty.then(|| {
            format!(
                "{} is open in the editor with unsaved changes. Save or close that tab, then save the merge again. Nothing was written.",
                path.display()
            )
        })
    }

    fn vcs_alloc_merge_ticket(&mut self) -> u64 {
        self.vcs_state.next_merge_ticket += 1;
        self.vcs_state.next_merge_ticket
    }

    /// Step 1: asks the Git worker to confirm the index stages and the on-disk file are still the
    /// ones the merge was built from. The file is written only after a clean answer.
    fn vcs_begin_merge_save(&mut self, req: MergeSaveRequest) {
        let name = req
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| req.path.display().to_string());
        let Some(repo) = req.repo.clone() else {
            self.set_status(
                format!("{name} is not inside a Git repository, so its index cannot be checked. Nothing was saved."),
                true,
            );
            return;
        };
        if let Some(reason) = self.vcs_open_tab_blocks_merge(&req.path) {
            self.set_status(reason, true);
            return;
        }
        let ticket = self.vcs_alloc_merge_ticket();
        let queued = self.vcs.borrow_mut().verify_merge_save(
            repo,
            req.path.clone(),
            req.expected_stages.clone(),
            req.expected_disk,
            ticket,
        );
        if !queued {
            self.set_status(
                "Source control is turned off, so the Git index cannot be checked. Nothing was saved.",
                true,
            );
            return;
        }
        self.vcs_state.merge_flow = Some(MergeFlow {
            ticket,
            started: Instant::now(),
            req,
            stage: MergeFlowStage::Verifying,
        });
        self.set_status(
            format!("Checking the Git index and {name} before saving..."),
            false,
        );
    }

    fn vcs_take_flow(&mut self, ticket: u64, stage_is_verifying: bool) -> Option<MergeFlow> {
        let matches = self.vcs_state.merge_flow.as_ref().is_some_and(|flow| {
            flow.ticket == ticket
                && matches!(flow.stage, MergeFlowStage::Verifying) == stage_is_verifying
        });
        if matches {
            self.vcs_state.merge_flow.take()
        } else {
            None
        }
    }

    fn vcs_handle_merge_result(&mut self, result: MergeWorkResult) {
        match result {
            MergeWorkResult::SaveVerified { ticket, result, .. } => {
                let Some(flow) = self.vcs_take_flow(ticket, true) else {
                    return;
                };
                match result {
                    Ok(current) => self.vcs_write_verified_merge(flow.req, current),
                    Err(refusal) => self.vcs_report_merge_refusal(&flow.req, &refusal, false),
                }
            }
            MergeWorkResult::Staged { ticket, result, .. } => {
                let Some(flow) = self.vcs_take_flow(ticket, false) else {
                    return;
                };
                match result {
                    Ok(()) => {
                        let name = merge_file_name(&flow.req.path);
                        self.vcs_finish_merge(&flow.req, format!("Resolved and staged {name}."));
                    }
                    Err(refusal) => self.vcs_report_merge_refusal(&flow.req, &refusal, true),
                }
            }
        }
    }

    /// Shows a refusal as an error and keeps the merge editor, with every choice and edit, open.
    fn vcs_report_merge_refusal(
        &mut self,
        req: &MergeSaveRequest,
        refusal: &MergeRefusal,
        after_write: bool,
    ) {
        let name = merge_file_name(&req.path);
        let text = if after_write {
            format!(
                "{name} was saved but not staged: {} Your choices stay in the merge editor; save again to retry, or stage the file from Source Control.",
                refusal.message
            )
        } else {
            refusal.message.clone()
        };
        self.set_status(text, true);
    }

    /// Step 2: the worker confirmed nothing changed. Re-checks the open tab and the file once more,
    /// writes the result, reloads any clean open tab, and (when requested) asks the worker to stage
    /// exactly what was written.
    fn vcs_write_verified_merge(&mut self, req: MergeSaveRequest, verified: DiskStamp) {
        let name = merge_file_name(&req.path);
        if let Some(reason) = self.vcs_open_tab_blocks_merge(&req.path) {
            self.set_status(reason, true);
            return;
        }
        // Narrow the race between the worker's check and the write: the file must still be the
        // exact state the worker verified.
        match DiskStamp::capture(&req.path) {
            Ok(now) if now.matches(&verified) => {}
            Ok(_) => {
                self.set_status(
                    format!("{name} changed while the save was being prepared. Nothing was written; save again to re-check."),
                    true,
                );
                return;
            }
            Err(err) => {
                self.set_status(
                    format!("Could not re-read {name} before writing: {err}. Nothing was written."),
                    true,
                );
                return;
            }
        }

        let written = if req.delete_file {
            match std::fs::remove_file(&req.path) {
                Ok(()) => {}
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => {
                    self.set_status(
                        format!(
                            "Failed to delete {}: {err}. Your choices stay in the merge editor.",
                            req.path.display()
                        ),
                        true,
                    );
                    return;
                }
            }
            DiskStamp::MISSING
        } else {
            if let Err(err) = write_atomic(&req.path, &req.bytes) {
                self.set_status(
                    format!("Failed to save merged file {}: {err}. Your choices stay in the merge editor.", req.path.display()),
                    true,
                );
                return;
            }
            match DiskStamp::capture(&req.path) {
                Ok(stamp)
                    if stamp.kind == DiskKind::File
                        && stamp.hash == Some(DiskStamp::content_hash(&req.bytes)) =>
                {
                    stamp
                }
                Ok(_) => {
                    self.set_status(
                        format!("{name} was written but its content changed immediately afterwards. It was not staged; check the file and save again."),
                        true,
                    );
                    return;
                }
                Err(err) => {
                    self.set_status(
                        format!("{name} was written but could not be read back: {err}. It was not staged."),
                        true,
                    );
                    return;
                }
            }
        };

        let mut reload_error: Option<String> = None;
        self.with_editor(|ed| {
            if let Some(idx) = ed.index_of_path(&req.path) {
                if let Err(err) = ed.reload_tab(idx) {
                    reload_error = Some(err.to_string());
                    ed.close_diffs_for_path(&req.path);
                }
            }
        });
        self.tabs_dirty = true;
        if let Some(err) = reload_error {
            self.set_status(
                format!("Saved {name}, but reloading its editor tab failed: {err}"),
                true,
            );
        }
        // The buffer matches the file now; a retry must verify against this state.
        if self.vcs_view_shows(req.repo.as_deref(), &req.path) {
            self.vcs_merge_mut(|view| view.set_disk_stamp(written));
        }

        if req.stage_after {
            if let Some(repo) = req.repo.clone() {
                let ticket = self.vcs_alloc_merge_ticket();
                let queued = self.vcs.borrow_mut().stage_merge_resolution(
                    repo,
                    req.path.clone(),
                    req.expected_stages.clone(),
                    written,
                    ticket,
                );
                if !queued {
                    self.set_status(
                        format!("Saved {name}, but source control is turned off so it was not staged. Your choices stay in the merge editor."),
                        true,
                    );
                    return;
                }
                self.vcs_state.merge_flow = Some(MergeFlow {
                    ticket,
                    started: Instant::now(),
                    req,
                    stage: MergeFlowStage::Staging,
                });
                self.set_status(format!("Saved {name}. Staging it in Git..."), false);
                return;
            }
        }
        let message = if req.delete_file {
            format!(
                "Deleted {name} to resolve the conflict. Stage the deletion from Source Control when ready."
            )
        } else {
            format!("Saved merged file {name}. Stage it from Source Control when ready.")
        };
        if let Some(repo) = req.repo.clone() {
            self.vcs.borrow_mut().request_refresh(repo);
        }
        self.vcs_finish_merge(&req, message);
    }

    /// The save fully succeeded: drop the draft, close the editor if it still shows this file.
    fn vcs_finish_merge(&mut self, req: &MergeSaveRequest, message: String) {
        self.vcs_state
            .merge_drafts
            .remove(&merge_draft_key(req.repo.as_deref(), &req.path));
        if self.vcs_view_shows(req.repo.as_deref(), &req.path) {
            self.vcs_clear_merge_session();
        }
        self.set_status(message, false);
    }

    /// How long until something that was asked of Git counts as not answered.
    pub(super) fn vcs_gives_up_in(&self) -> Option<Duration> {
        let merge = self.vcs_state.merge_flow.as_ref().map(|flow| MERGE_FLOW_TIMEOUT.saturating_sub(flow.started.elapsed()));
        let list = self.vcs_state.list.as_ref().map(branches::Waiting::gives_up_in);
        merge.into_iter().chain(list).min()
    }

    fn vcs_check_merge_flow_timeout(&mut self) {
        let expired = self
            .vcs_state
            .merge_flow
            .as_ref()
            .is_some_and(|flow| flow.started.elapsed() > MERGE_FLOW_TIMEOUT);
        if !expired {
            return;
        }
        let Some(flow) = self.vcs_state.merge_flow.take() else {
            return;
        };
        let name = merge_file_name(&flow.req.path);
        let text = match flow.stage {
            MergeFlowStage::Verifying => format!(
                "Git did not answer in time while checking {name}. Nothing was saved; your merge result stays in the merge editor."
            ),
            MergeFlowStage::Staging => format!(
                "Git did not answer in time while staging {name}. The merged file is saved; check Source Control before saving again."
            ),
        };
        self.set_status(text, true);
    }

    /// Whether the merge editor has `path` of repository `repo` loaded (shown or hidden).
    fn vcs_view_shows(&self, repo: Option<&Path>, path: &Path) -> bool {
        self.vcs_state.merge_path.as_deref().is_some_and(|open| {
            merge_draft_key(self.vcs_state.merge_repo.as_deref(), open)
                == merge_draft_key(repo, path)
        })
    }

    /// Keeps the open merge editor's unsaved work as a draft under its repository + file
    /// identity. Returns the file name when kept.
    fn vcs_stash_merge_draft(&mut self) -> Option<String> {
        let draft = self.vcs_merge_mut(|view| view.draft()).flatten()?;
        let name = merge_file_name(&draft.path);
        self.vcs_state.merge_drafts.insert(draft.key(), draft);
        Some(name)
    }

    /// Whether any merge choices would be lost on quit: the loaded merge session's unsaved
    /// choices (as of the last `vcs_poll`) or any stashed draft of another conflict, in any
    /// repository. Use it to arm the quit prompt; list them with `vcs_unsaved_merge_files`.
    pub(super) fn vcs_has_unsaved_drafts(&self) -> bool {
        self.vcs_state.merge_dirty_hint || !self.vcs_state.merge_drafts.is_empty()
    }

    /// Every file with unsaved merge choices, loaded session first, then stashed drafts sorted
    /// by repository and path. Reads the live widget, so it is exact even between polls.
    pub(super) fn vcs_unsaved_merge_files(&mut self) -> Vec<PathBuf> {
        let mut files = Vec::new();
        if self.vcs_merge_dirty() {
            files.extend(self.vcs_state.merge_path.clone());
        }
        let mut drafts: Vec<(&String, &MergeDraft)> = self.vcs_state.merge_drafts.iter().collect();
        drafts.sort_by(|a, b| a.0.cmp(b.0));
        files.extend(drafts.into_iter().map(|(_, draft)| draft.path.clone()));
        files
    }

    /// Throws away every unsaved merge choice (loaded session and all stashed drafts) after the
    /// user confirmed leaving without saving. Nothing is written to any file.
    pub(super) fn vcs_discard_all_merge_drafts(&mut self) {
        self.vcs_state.merge_drafts.clear();
        self.vcs_state.merge_dirty_hint = false;
        if self.vcs_state.merge_path.is_some() {
            self.vcs_clear_merge_session();
        }
    }

    /// Shows a freshly opened merge session, never discarding unsaved work: the current editor's
    /// edits are stashed, and a stashed draft for this file is restored when it still fits.
    fn vcs_attach_merge_session(&mut self, session: MergeSessionData) {
        let key = merge_draft_key(session.repo.as_deref(), &session.path);
        let name = merge_file_name(&session.path);
        // One widget, one buffer: mount it once, here, before anything is loaded into it.
        if self.vcs_ensure_merge_widget().is_none() {
            self.vcs_state.deferred_sessions.push(session);
            return;
        }
        if self.vcs_view_shows(session.repo.as_deref(), &session.path) {
            // The same conflict is already loaded: its live buffer wins over the fresh read.
            self.vcs_show_merge();
            self.set_status(
                format!("The merge editor for {name} is already open; your edits are kept."),
                false,
            );
            return;
        }
        if self.vcs_state.merge_path.is_some() {
            // Another conflict is loaded: keep its unsaved work before replacing it.
            self.vcs_stash_merge_draft();
            self.vcs_state.pending_save_confirm = None;
        }
        let draft = self.vcs_state.merge_drafts.remove(&key);
        let path = session.path.clone();
        let repo = session.repo.clone();
        self.vcs_merge_mut(|view| view.set_session(session));
        self.vcs_state.merge_path = Some(path);
        self.vcs_state.merge_repo = repo;
        self.vcs_open_merge_tab(name.clone());
        self.vcs_dress_merge();
        let restored = match &draft {
            Some(draft) => self
                .vcs_merge_mut(|view| view.restore_draft(draft))
                .unwrap_or(false),
            None => false,
        };
        match draft {
            None => self.set_status(format!("Opened merge editor for {name}"), false),
            Some(_) if restored => {
                self.set_status(
                    format!("Restored your unsaved merge result of {name}."),
                    false,
                );
            }
            Some(draft) => {
                // The index or file changed since those choices were made: never apply them to
                // different content, but never lose them either.
                self.vcs_open_preview_tab(DetailPreview {
                    name: format!("Unsaved merge result for {name} (out of date)"),
                    text: draft.work.text(),
                    commit: None,
                    stays: true,
                });
                self.set_status(
                    format!("{name} changed in Git or on disk since you made those choices. The conflict was reopened fresh; your earlier result is in a read-only tab."),
                    true,
                );
            }
        }
    }

    /// The path of the file in the active tab, when it is a real file and not a diff.
    fn vcs_active_file(&self) -> Option<PathBuf> {
        let tab = self.editor.active_tab()?;
        if tab.is_diff() {
            return None;
        }
        tab.path().map(PathBuf::from)
    }

    /// Runs `f` on the code editor the user is looking at: the mounted widget when there is one,
    /// else the active tab's own editor. Never unmounts or swaps anything.
    fn vcs_with_code_editor<R>(&mut self, f: impl FnOnce(&mut CodeEditor) -> R) -> Option<R> {
        if self.mounted_tab.is_some() {
            let wb_id = self.workbench_host?;
            let id = self.editor_slot?;
            let wb = self.ui.get_mut::<DockWorkbenchHost>(wb_id)?;
            wb.ensure_center_ui().get_mut::<CodeEditor>(id).map(f)
        } else {
            self.editor.active_tab_mut().map(|tab| f(tab.editor_mut()))
        }
    }

    /// Keeps the gutter bars of the active file as git's lines say: measures the text a moment
    /// after it stops changing (or git's copy changes), then puts the bars on the editor. A press
    /// on a bar remembers its line for the change commands.
    fn vcs_sync_gutter(&mut self, dt: f32) {
        let Some(path) = self.vcs_active_file() else {
            self.vcs_state.gutter_seen = None;
            return;
        };
        let Some(version) = self.vcs_with_code_editor(|ed| ed.document().version()) else {
            return;
        };

        let new_file = self
            .vcs_state
            .gutter_seen
            .as_ref()
            .is_none_or(|(seen, _)| *seen != path);
        let changed = new_file
            || self
                .vcs_state
                .gutter_seen
                .as_ref()
                .is_none_or(|(_, seen)| *seen != version);
        if changed {
            self.vcs_state.gutter_quiet = if new_file {
                GUTTER_DELAY_NEW_FILE
            } else {
                GUTTER_DELAY
            };
            self.vcs_state.gutter_seen = Some((path.clone(), version));
        }
        if self.vcs_state.gutter_quiet > 0.0 {
            self.vcs_state.gutter_quiet -= dt;
        }

        if self.vcs_state.gutter_quiet <= 0.0 && self.vcs.borrow().gutter_wants(&path, version) {
            if let Some(text) = self.vcs_with_code_editor(|ed| ed.document().text()) {
                self.vcs.borrow_mut().request_gutter(&path, version, text);
            }
        }

        // Bars measured for another version of the text are not put on this one; the editor keeps
        // what it has until the new measure comes in, unless it is for another file.
        let marks: Option<Vec<LineChange>> = {
            let vcs = self.vcs.borrow();
            match vcs.gutter_changes(&path) {
                Some((measured, changes)) if measured == version => Some(
                    changes
                        .iter()
                        .map(|c| LineChange {
                            line: c.line,
                            count: c.count,
                            kind: match c.kind {
                                GutterKind::Added => LineChangeKind::Added,
                                GutterKind::Modified => LineChangeKind::Modified,
                                GutterKind::Deleted => LineChangeKind::Deleted,
                            },
                        })
                        .collect(),
                ),
                Some(_) => None,
                None => Some(Vec::new()),
            }
        };
        let pressed = self.vcs_with_code_editor(|ed| {
            if let Some(marks) = marks {
                if ed.line_changes() != marks.as_slice() {
                    ed.set_line_changes(marks);
                }
            }
            ed.set_change_presses(true);
            ed.take_change_press()
        });
        if let Some(Some(change)) = pressed {
            self.vcs_state.change_line = Some(change.line);
            // What was there before opens under the change, for the two Git commands to act on.
            self.rooms_peek_change(Some(change.line));
        }
    }

    /// Shows who last changed the caret's line, as a note after it, and asks for blame again when
    /// the text moved on from what blame was measured for.
    fn vcs_sync_blame_inlay(&mut self) {
        let Some(path) = self.vcs_active_file() else {
            self.vcs_clear_blame_inlay();
            return;
        };
        let Some((line, version)) =
            self.vcs_with_code_editor(|ed| (ed.caret_position().line, ed.document().version()))
        else {
            return;
        };

        let note = {
            let vcs = self.vcs.borrow();
            let blame = vcs.blame();
            if blame.loading
                || blame.version != version
                || blame
                    .path
                    .as_deref()
                    .is_none_or(|p| path_key(p) != path_key(&path))
            {
                None
            } else {
                blame
                    .lines
                    .get(line)
                    .map(|bl| bl.inline_note(now_unix_secs()))
            }
        };

        if note.is_none()
            && self.vcs_state.gutter_quiet <= 0.0
            && !self.vcs.borrow().blame().loading
            && self.vcs_state.blame_asked.as_ref() != Some(&(path.clone(), version))
        {
            self.vcs_request_active_blame();
        }

        let wanted = note.map(|text| InlineHint { line, text });
        self.vcs_with_code_editor(|ed| {
            let same = match (ed.line_note(), wanted.as_ref()) {
                (None, None) => true,
                (Some(have), Some(want)) => have.line == want.line && have.text == want.text,
                _ => false,
            };
            if !same {
                ed.set_line_note(wanted);
            }
        });
    }

    fn vcs_clear_blame_inlay(&mut self) {
        self.vcs_state.blame_asked = None;
        self.vcs_with_code_editor(|ed| {
            if ed.line_note().is_some() {
                ed.set_line_note(None);
            }
        });
    }

    /// The caret line and the editor's whole text, for the change commands.
    fn vcs_caret_line_and_text(&mut self) -> Option<(PathBuf, usize, String)> {
        let path = self.vcs_active_file()?;
        let (line, text) =
            self.vcs_with_code_editor(|ed| (ed.caret_position().line, ed.document().text()))?;
        Some((path, line, text))
    }

    /// Stages the change the caret (or the last pressed bar) is in. The file on disk is left alone.
    fn vcs_stage_change(&mut self) {
        let Some((path, caret, text)) = self.vcs_caret_line_and_text() else {
            self.set_status("Open a file to stage a change.", false);
            return;
        };
        let line = self.vcs_state.change_line.take().unwrap_or(caret);
        let line = if self.vcs_line_in_change(&path, line) {
            line
        } else {
            caret
        };
        self.vcs.borrow_mut().stage_change(&path, &text, line);
    }

    /// Puts the change the caret (or the last pressed bar) is in back to git's lines, as one undo
    /// step in the editor.
    fn vcs_revert_change(&mut self) {
        let Some((path, caret, text)) = self.vcs_caret_line_and_text() else {
            self.set_status("Open a file to revert a change.", false);
            return;
        };
        let line = self.vcs_state.change_line.take().unwrap_or(caret);
        let line = if self.vcs_line_in_change(&path, line) {
            line
        } else {
            caret
        };
        let reverted = self
            .vcs
            .borrow_mut()
            .text_with_change_reverted(&path, &text, line);
        let Some(reverted) = reverted else {
            return;
        };
        let applied = self.vcs_with_code_editor(|ed| {
            let end = {
                let doc = ed.document();
                let last = doc.line_count().saturating_sub(1);
                TextPosition::new(last, doc.line_at(last).len())
            };
            ed.replace_range(TextPosition::new(0, 0), end, &reverted)
        });
        if applied != Some(true) {
            self.set_status("The change could not be reverted in the editor.", true);
        }
    }

    /// Whether `line` is inside a change the gutter measured for `path`.
    fn vcs_line_in_change(&self, path: &Path, line: usize) -> bool {
        let vcs = self.vcs.borrow();
        vcs.gutter_changes(path).is_some_and(|(_, changes)| {
            changes.iter().any(|c: &GutterChange| {
                if c.kind == GutterKind::Deleted {
                    c.line == line
                } else {
                    line >= c.line && line < c.line + c.count
                }
            })
        })
    }

    /// Asks for the history of the active file; it opens in a read-only tab when it arrives.
    fn vcs_request_file_history(&mut self) {
        let Some(path) = self.vcs_active_file() else {
            self.set_status("Open a file to see its history.", false);
            return;
        };
        let repo = self
            .vcs
            .borrow()
            .repo_for_path(&path)
            .map(|r| r.root.clone());
        let Some(repo) = repo else {
            self.set_status("This file is not in a Git repository.", false);
            return;
        };
        self.vcs_state.pending_file_history = Some(path.clone());
        self.vcs
            .borrow_mut()
            .request_file_history(repo, path, FILE_HISTORY_MAX);
        self.set_status("Loading file history...", false);
    }

    fn vcs_open_file_history_when_ready(&mut self) {
        let Some(want) = self.vcs_state.pending_file_history.clone() else {
            return;
        };
        let ready = {
            let vcs = self.vcs.borrow();
            let history = vcs.history();
            if history.loading || history.file_path.as_deref() != Some(want.as_path()) {
                None
            } else {
                Some(history.file_commits.clone())
            }
        };
        let Some(commits) = ready else {
            return;
        };
        self.vcs_state.pending_file_history = None;
        let name = merge_file_name(&want);
        if commits.is_empty() {
            self.set_status(format!("{name} has no commits yet."), false);
            return;
        }
        let now = now_unix_secs();
        let mut body = String::new();
        for commit in &commits {
            body.push_str(&format!(
                "{}  {:<14}  {}  {}\n",
                commit.short_hash(),
                format_relative_time(commit.timestamp_secs, now),
                commit.author,
                commit.subject,
            ));
        }
        self.vcs_open_preview_tab(DetailPreview { name: format!("History of {name}"), text: body, commit: None, stays: false });
    }

    /// Opens the commit that last changed the caret's line, from the blame of the active file.
    /// Asks for the address of the selected lines, or of the one with the caret, on the web pages of the remote.
    fn vcs_make_permalink(&mut self, then: LinkUse) {
        let place = self.vcs_active_file().and_then(|path| {
            let repo = self.vcs.borrow().repo_for_path(&path).map(|repo| repo.root.clone())?;
            let file = GitRepository::new(&repo).relative(&path);
            Some((path, (repo, file)))
        });
        let Some((path, (repo, file))) = place else {
            self.set_status("Only a file in a Git repository has a permalink.", false);
            return;
        };
        let lines = self.vcs_with_code_editor(|code| {
            let document = code.document();
            let (start, end) = (document.selection_start(), document.selection_end());
            // A selection that ends at the start of a line doesn't mean that line.
            let last = if end.line > start.line && end.column == 0 { end.line - 1 } else { end.line };
            (start.line + 1, last + 1)
        });
        let unsaved = self.documents_state.shown_unsaved.iter().any(|id| {
            self.editor.tab_by_id(*id).is_some_and(|(_, tab)| tab.is_of(&path))
        });
        let place = LinkedPlace { file, lines: lines.unwrap_or((1, 1)), unsaved };
        self.vcs.borrow_mut().make_permalink(repo, place, then);
    }

    fn vcs_show_line_commit(&mut self) {
        let Some(path) = self.vcs_active_file() else {
            return;
        };
        let Some((line, version)) =
            self.vcs_with_code_editor(|ed| (ed.caret_position().line, ed.document().version()))
        else {
            return;
        };
        let hash = {
            let vcs = self.vcs.borrow();
            let blame = vcs.blame();
            let fits = !blame.loading
                && blame.version == version
                && blame
                    .path
                    .as_deref()
                    .is_some_and(|p| path_key(p) == path_key(&path));
            fits.then(|| blame.lines.get(line).and_then(|l| l.commit.clone()))
                .flatten()
        };
        let repo = self
            .vcs
            .borrow()
            .repo_for_path(&path)
            .map(|r| r.root.clone());
        match (hash, repo) {
            (Some(hash), Some(repo)) => self.vcs.borrow_mut().show_commit(repo, hash),
            _ => {
                self.vcs_request_active_blame();
                self.set_status(
            "That line is not committed yet, or blame is still loading. Try again in a moment.",
            false,
        );
            }
        }
    }

    /// Runs `hidl-git` semantic 3-way auto-merge on the active `.hor` merge session.
    pub(super) fn vcs_structural_merge_hor(&mut self) {
        let Some((path, base, ours, theirs)) = self
            .vcs_merge_mut(|v| {
                let session = v.session()?;
                let texts = session.file.texts().cloned().unwrap_or_default();
                let [base, mine, theirs] = [texts.base, texts.mine, texts.theirs].map(Option::unwrap_or_default);
                Some((session.path.clone(), base, mine, theirs))
            })
            .flatten()
        else {
            self.set_status("Open a .hor file in the merge editor first.", false);
            return;
        };
        if !crate::vcs::is_hor_path(&path) {
            self.set_status("Structural merge is only available for .hor files.", false);
            return;
        }
        let outcome = crate::vcs::merge_hor_three_way(&base, &ours, &theirs);
        let msg = crate::vcs::format_hor_merge_status(&outcome);
        let is_err = !outcome.is_clean();
        self.set_status(msg, is_err);
    }
}

/// File name of `path` for user-facing messages (falls back to the full path).
/// What is said about a change that can't be shown because the file is no text.
fn about_binary(name: &str, versions: &BinaryVersions) -> String {
    let size = |bytes: &Option<Vec<u8>>| bytes.as_ref().map(|bytes| file_size_text(bytes.len() as u64));
    let how = match (size(&versions.before), size(&versions.after)) {
        (Some(before), Some(after)) if before == after => format!("It still has {after}."),
        (Some(before), Some(after)) => format!("It had {before} and has {after} now."),
        (None, Some(after)) => format!("It's new and has {after}."),
        (Some(before), None) => format!("It had {before} and was deleted."),
        (None, None) => String::new(),
    };
    format!("{name} isn't a text file, so its changes can't be shown. {how}")
}

fn merge_file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}
