//! Interactive 3-way merge conflict resolution widget built on `horizon_ui::Widget`.
//!
//! - Current and incoming text beside the result, or over it when there is less room, or the common ancestor in their
//!   place. All of them are code editors, see `merge_panes`.
//! - Per conflict: accept current, incoming, or both in either order, reset, and writing in the result. All of it is one
//!   history of steps to go back. A side for binary files and files that one side deleted.
//! - Never writes files directly or executes Git: clicking Save or pressing `Ctrl+S` emits an
//!   explicit [`MergeSaveRequest`] drained via [`MergeConflictView::take_save_requests`].

use horizon_ui::look::corner;
use std::ops::Range;
use std::path::PathBuf;

use glam::Vec2;
use horizon_core::{Color, Rect};
use horizon_graphics::{Canvas, Font};
use horizon_input::{Event, InputEvent, Key, MouseButton, Phase};
use horizon_text::{TextDocument, TextEdit};
use horizon_ui::editor::CodeEditor;
use horizon_ui::theme::TextRole;
use horizon_ui::{Action, ContextMenuEntry, Cursor, EventCtx, Paint, Theme, Widget};

use super::merge::{
    DiskStamp, GitUnmergedFile, MergeBlock, MergeChoice, MergeSaveRequest, MergeSessionData,
    MergeSide,
};
use super::merge_panes::MergePanes;
use super::status::path_key;

const HEADER_HEIGHT: f32 = 34.0;
const ACTIONS_HEIGHT: f32 = 30.0;
const GAP: f32 = 6.0;
/// The steps that are kept, as many as the text of the result keeps.
const HISTORY_LIMIT: usize = 300;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HeaderAction {
    Prev,
    Next,
    AllMine,
    AllTheirs,
    ToggleBase,
    Save,
    Close,
    PickCurrent,
    PickIncoming,
    PickBothMine,
    PickBothTheirs,
    ResetCurrent,
    SideMine,
    SideTheirs,
    Undo,
    Redo,
}

/// Identity of a conflict file for draft bookkeeping: repository root plus file path, so the same
/// relative file in two repositories (or a nested repository) never shares a draft.
#[must_use]
pub fn merge_draft_key(repo: Option<&std::path::Path>, path: &std::path::Path) -> String {
    format!(
        "{}|{}",
        repo.map(path_key).unwrap_or_default(),
        path_key(path)
    )
}

/// What a step in the history of the result's text did to the blocks.
#[derive(Clone, Debug)]
struct Step {
    /// The name the text has for the step.
    id: u64,
    /// The blocks as they were before it, or as they were after it once it is taken back.
    blocks: Vec<(usize, MergeBlock)>,
}

/// Unsaved resolution choices and edits for one conflict file, kept so closing the editor or
/// opening another conflict never silently discards work. A draft is only restorable into a
/// session built from the same index stages and the same working-tree file.
#[derive(Clone, Debug)]
pub struct MergeDraft {
    /// Repository the conflict belongs to; a draft is never restored into another repository.
    pub repo: Option<PathBuf>,
    pub path: PathBuf,
    pub stages: Option<GitUnmergedFile>,
    pub disk: DiskStamp,
    /// The result text as it stood when the draft was taken (LF line endings).
    pub result_text: String,
    blocks: Vec<MergeBlock>,
    selected: usize,
    showing_base: bool,
    document: TextDocument,
    steps: Vec<Step>,
    done: usize,
    forgotten: usize,
}

impl MergeDraft {
    /// Repository + file identity of this draft (see [`merge_draft_key`]).
    #[must_use]
    pub fn key(&self) -> String {
        merge_draft_key(self.repo.as_deref(), &self.path)
    }
}

/// Interactive 3-way merge editor implementing `horizon_ui::Widget`.
pub struct MergeConflictView {
    session: Option<MergeSessionData>,
    blocks: Vec<MergeBlock>,
    selected_block: usize,
    showing_base: bool,
    hover_pos: Option<Vec2>,
    panes: MergePanes,
    /// The version of the result's text that the blocks have.
    version: u64,
    /// Where the caret was when it was last looked at.
    caret: usize,
    /// The steps of the result's history, oldest first. Those from `done` on are taken back.
    steps: Vec<Step>,
    done: usize,
    /// Steps that can't be gone back any more.
    forgotten: usize,
    save_requests: Vec<MergeSaveRequest>,
    /// Why the last save came to nothing, for the host to say.
    not_saved: Option<String>,
}

impl Default for MergeConflictView {
    fn default() -> Self {
        Self::new()
    }
}

impl MergeConflictView {
    #[must_use]
    pub fn new() -> Self {
        Self {
            session: None,
            blocks: Vec::new(),
            selected_block: 0,
            showing_base: false,
            hover_pos: None,
            panes: MergePanes::new(),
            version: 0,
            caret: 0,
            steps: Vec::new(),
            done: 0,
            forgotten: 0,
            save_requests: Vec::new(),
            not_saved: None,
        }
    }

    /// Opens a merge session, replacing any previous session state.
    pub fn set_session(&mut self, session: MergeSessionData) {
        self.blocks = if session.model.is_binary() {
            Vec::new()
        } else {
            MergeBlock::from_model(&session.model)
        };
        self.selected_block = self
            .blocks
            .iter()
            .position(MergeBlock::is_conflict)
            .unwrap_or(0);
        self.showing_base = false;
        self.forget_steps();
        let path = session.path.to_string_lossy();
        self.panes.open(&path, &session.model, &MergeBlock::join_all(&self.blocks));
        self.version = self.panes.result().document().version();
        self.session = Some(session);
        self.show_selected();
        self.panes.mark(&self.blocks, self.selected_block);
    }

    pub fn clear_session(&mut self) {
        self.session = None;
        self.blocks.clear();
        self.forget_steps();
        self.panes.close();
        self.version = self.panes.result().document().version();
    }

    fn forget_steps(&mut self) {
        self.steps.clear();
        self.done = 0;
        self.forgotten = 0;
    }

    /// Gives the texts the look that code has elsewhere.
    pub fn dress(&mut self, look: impl Fn(&mut CodeEditor)) {
        self.panes.dress(look);
    }

    /// The size the wheel zoomed one of the texts to, once.
    pub fn take_zoomed_font_size(&mut self) -> Option<f32> {
        self.panes.take_zoomed_font_size()
    }

    /// Whether the user made any choice or edit that has not been undone back to the start.
    #[must_use]
    pub fn has_unsaved_changes(&self) -> bool {
        self.session.is_some() && self.done + self.forgotten > 0
    }

    /// Whether [`Self::undo`] has a state to go back to.
    #[must_use]
    pub fn can_undo(&self) -> bool {
        self.done > 0
    }

    /// Whether [`Self::redo`] has an undone state to bring back.
    #[must_use]
    pub fn can_redo(&self) -> bool {
        self.done < self.steps.len()
    }

    /// Copies the unsaved choices and edits so they can outlive this session, or `None` when
    /// there is nothing to keep.
    #[must_use]
    pub fn draft(&self) -> Option<MergeDraft> {
        let session = self.session.as_ref()?;
        if !self.has_unsaved_changes() {
            return None;
        }
        Some(MergeDraft {
            repo: session.repo.clone(),
            path: session.path.clone(),
            stages: session.stages.clone(),
            disk: session.disk,
            result_text: self.result_text(),
            blocks: self.blocks.clone(),
            selected: self.selected_block,
            showing_base: self.showing_base,
            document: self.panes.result().document().clone(),
            steps: self.steps.clone(),
            done: self.done,
            forgotten: self.forgotten,
        })
    }

    /// Puts a previously taken draft back into the open session. Succeeds only when the session is
    /// for the same file, built from the same index stages, over the same working-tree content;
    /// otherwise the draft is stale and the session is left untouched.
    pub fn restore_draft(&mut self, draft: &MergeDraft) -> bool {
        let Some(session) = &self.session else {
            return false;
        };
        let same = merge_draft_key(session.repo.as_deref(), &session.path) == draft.key()
            && session.stages == draft.stages
            && session.disk.matches(&draft.disk)
            && !session.model.is_binary();
        if !same {
            return false;
        }
        self.blocks = draft.blocks.clone();
        self.selected_block = draft.selected.min(self.blocks.len().saturating_sub(1));
        self.showing_base = draft.showing_base;
        self.steps = draft.steps.clone();
        self.done = draft.done;
        self.forgotten = draft.forgotten;
        self.panes.put_back(&draft.path.to_string_lossy(), draft.document.clone());
        self.panes.result_mut().reveal_caret();
        self.version = self.panes.result().document().version();
        self.caret = self.caret_at();
        self.panes.mark(&self.blocks, self.selected_block);
        true
    }

    /// Records the working-tree fingerprint of the file after the host wrote this session's
    /// result, so a retry (for example of a failed `git add`) verifies against what is on disk now.
    pub fn set_disk_stamp(&mut self, stamp: DiskStamp) {
        if let Some(session) = &mut self.session {
            session.disk = stamp;
        }
    }

    /// Steps back one edit or choice. Returns `false` when there is nothing to undo.
    pub fn undo(&mut self) -> bool {
        self.step(self.can_undo(), TextDocument::undo)
    }

    /// Re-applies the most recently undone edit or choice.
    pub fn redo(&mut self) -> bool {
        self.step(self.can_redo(), TextDocument::redo)
    }

    fn step(&mut self, can: bool, step: impl FnOnce(&mut TextDocument)) -> bool {
        if can {
            let result = self.panes.result_mut();
            step(result.document_mut());
            result.reveal_caret();
            self.follow();
        }
        can
    }

    /// Takes over what happened to the text of the result since the last look, and which conflict the caret is in.
    fn follow(&mut self) {
        let document = self.panes.result().document();
        let changed = document.version() != self.version;
        if changed {
            let (back, forward) = (document.history_step(false), document.history_step(true));
            let text = document.text();
            self.version = document.version();
            let place = |id: Option<u64>| self.steps.iter().rposition(|step| Some(step.id) == id);
            // With everything taken back, the step that is next tells the place: older ones may be forgotten.
            let done = place(back).map(|at| at + 1).or_else(|| place(forward).filter(|_| back.is_none()));
            if let Some(done) = done {
                self.walk_to(done);
            }
            self.take_typed(&text, back);
        }
        let caret = self.caret_at();
        if !changed && caret == self.caret {
            return;
        }
        self.caret = caret;
        let before = self.selected_block;
        self.selected_block = self.conflict_at(caret).unwrap_or(before);
        if changed || self.selected_block != before {
            self.panes.mark(&self.blocks, self.selected_block);
        }
    }

    /// Goes back or forward until `done` steps are done.
    fn walk_to(&mut self, done: usize) {
        let mut swap = |step: &mut Step| {
            for (at, block) in &mut step.blocks {
                std::mem::swap(&mut self.blocks[*at], block);
            }
        };
        if done < self.done {
            self.steps[done..self.done].iter_mut().rev().for_each(&mut swap);
        } else {
            self.steps[self.done..done].iter_mut().for_each(&mut swap);
        }
        self.done = done;
    }

    /// Gives what was typed to the blocks it is in. It belongs to the step `id` of the text.
    fn take_typed(&mut self, text: &str, id: Option<u64>) {
        let old = self.result_text();
        if old == text {
            // A letter typed over the same one changes nothing, but it is a step of the text.
            return self.remember(id, Vec::new());
        }
        let (place, new) = difference(&old, text, self.caret_at());
        let were = MergeBlock::apply_edit(&mut self.blocks, place.start, place.end, new, &mut self.selected_block);
        self.remember(id, were);
    }

    /// Keeps the blocks as they were before the step `id`, which may have begun with an earlier letter.
    fn remember(&mut self, id: Option<u64>, were: Vec<(usize, MergeBlock)>) {
        let Some(id) = id else { return };
        if self.done == 0 || self.steps[self.done - 1].id != id {
            self.steps.truncate(self.done);
            self.steps.push(Step { id, blocks: Vec::new() });
            if self.steps.len() > HISTORY_LIMIT {
                self.steps.remove(0);
                self.forgotten += 1;
            }
            self.done = self.steps.len();
        }
        let step = &mut self.steps[self.done - 1];
        for (at, block) in were {
            if !step.blocks.iter().any(|(known, _)| *known == at) {
                step.blocks.push((at, block));
            }
        }
    }

    /// The line and the column in the result that the status bar names, both from 1.
    pub(crate) fn line_and_column(&self) -> (usize, usize) {
        let document = self.panes.result().document();
        let caret = document.caret();
        (caret.line + 1, document.grapheme_column(caret) + 1)
    }

    fn caret_at(&self) -> usize {
        let document = self.panes.result().document();
        document.offset_of(document.caret())
    }

    /// The conflict that has the byte `at` of the result, or stands there without a line.
    fn conflict_at(&self, at: usize) -> Option<usize> {
        let mut start = 0;
        self.blocks.iter().position(|block| {
            let end = start + block.text.len();
            let here = (start..end).contains(&at) || (start == end && start == at);
            start = end;
            here && block.is_conflict()
        })
    }

    #[must_use]
    pub fn session(&self) -> Option<&MergeSessionData> {
        self.session.as_ref()
    }

    #[must_use]
    pub fn conflict_count(&self) -> usize {
        self.blocks.iter().filter(|b| b.is_conflict()).count()
    }

    #[must_use]
    pub fn unresolved_count(&self) -> usize {
        self.blocks
            .iter()
            .filter(|b| b.is_conflict() && !b.resolved)
            .count()
    }

    #[must_use]
    pub fn result_text(&self) -> String {
        MergeBlock::join_all(&self.blocks)
    }

    /// Why a save that was asked for never became a request, once.
    pub fn take_not_saved(&mut self) -> Option<String> {
        self.not_saved.take()
    }

    /// Drains explicit user-initiated save requests for the host shell to execute safely.
    pub fn take_save_requests(&mut self) -> Vec<MergeSaveRequest> {
        std::mem::take(&mut self.save_requests)
    }

    /// Resolves `block_idx` with `choice`, as one step that can be undone.
    pub fn accept_block(&mut self, block_idx: usize, choice: MergeChoice) {
        if !self
            .blocks
            .get(block_idx)
            .is_some_and(MergeBlock::is_conflict)
        {
            return;
        }
        self.choose(block_idx..block_idx + 1, choice);
        self.selected_block = block_idx;
        self.show_selected();
        self.panes.mark(&self.blocks, self.selected_block);
    }

    /// Resolves the conflicts among `places` with `choice`.
    fn choose(&mut self, places: Range<usize>, choice: MergeChoice) {
        self.follow();
        let old = &self.blocks[places.clone()];
        let new: Vec<MergeBlock> =
            old.iter().map(|block| if block.is_conflict() { block.with_choice(choice) } else { block.clone() }).collect();
        if *old == *new {
            return;
        }
        let start = self.block_start_byte(places.start);
        let end = self.block_start_byte(places.end);
        let document = self.panes.result_mut().document_mut();
        let edit =
            TextEdit { start: document.position_of(start), end: document.position_of(end), text: MergeBlock::join_all(&new) };
        if !document.apply_edits(&[edit]) {
            return;
        }
        let id = document.history_step(false);
        self.version = document.version();
        let mut were = Vec::new();
        for (at, new) in places.zip(new) {
            if self.blocks[at] != new {
                were.push((at, std::mem::replace(&mut self.blocks[at], new)));
            }
        }
        self.remember(id, were);
    }

    /// Puts the caret into the selected conflict.
    fn show_selected(&mut self) {
        self.panes.go_to(self.block_start_byte(self.selected_block));
        self.caret = self.caret_at();
    }

    /// Resolves the currently selected conflict with `choice` (what the toolbar buttons and
    /// `Alt+1..4` do). Returns `false` when no conflict is selected.
    pub fn accept_selected(&mut self, choice: MergeChoice) -> bool {
        let idx = self.selected_block;
        if !self.blocks.get(idx).is_some_and(MergeBlock::is_conflict) {
            return false;
        }
        self.accept_block(idx, choice);
        true
    }

    /// Resolves every conflict block with `choice`.
    pub fn accept_all(&mut self, choice: MergeChoice) {
        let first = self.blocks.iter().position(MergeBlock::is_conflict);
        let last = self.blocks.iter().rposition(MergeBlock::is_conflict);
        let (Some(first), Some(last)) = (first, last) else { return };
        self.choose(first..last + 1, choice);
        self.caret = self.caret_at();
        self.panes.mark(&self.blocks, self.selected_block);
    }

    /// Steps selection to the next (`1`) or previous (`-1`) conflict block.
    pub fn step_conflict(&mut self, direction: isize) {
        let count = self.blocks.len();
        if count == 0 || self.conflict_count() == 0 {
            return;
        }
        let mut idx = self.selected_block;
        for _ in 0..count {
            idx = if direction >= 0 {
                (idx + 1) % count
            } else {
                (idx + count - 1) % count
            };
            if self.blocks[idx].is_conflict() {
                self.selected_block = idx;
                self.show_selected();
                self.panes.mark(&self.blocks, self.selected_block);
                return;
            }
        }
    }

    /// Emits an explicit [`MergeSaveRequest`] for the current text result (preserving encoding & EOL).
    pub fn queue_save(&mut self, stage_after: bool) -> bool {
        let Some(session) = &self.session else {
            return false;
        };
        if session.model.is_binary() {
            return false;
        }
        let joined = self.result_text();
        let (text, bytes) = session.model.encode_result(&joined);
        let bytes = match bytes {
            Ok(bytes) => bytes,
            Err(error) => {
                self.not_saved = Some(format!("The merge wasn't saved: {error}"));
                return false;
            }
        };
        self.save_requests.push(MergeSaveRequest {
            repo: session.repo.clone(),
            path: session.path.clone(),
            text,
            bytes,
            encoding: session.model.encoding,
            line_ending: session.model.line_ending,
            delete_file: false,
            stage_after,
            expected_stages: session.stages.clone(),
            expected_disk: session.disk,
            unresolved_count: self.unresolved_count(),
        });
        true
    }

    /// Emits an explicit [`MergeSaveRequest`] choosing `side` in a binary/delete-modify conflict.
    pub fn queue_binary_side(&mut self, side: MergeSide) -> bool {
        let Some(session) = &self.session else {
            return false;
        };
        let Some(sides) = &session.model.binary_sides else {
            return false;
        };
        let (delete_file, bytes) = match side {
            MergeSide::Mine => (session.mine_deleted, sides.mine.clone()),
            MergeSide::Theirs => (session.theirs_deleted, sides.theirs.clone()),
        };
        self.save_requests.push(MergeSaveRequest {
            repo: session.repo.clone(),
            path: session.path.clone(),
            text: String::new(),
            bytes,
            encoding: session.model.encoding,
            line_ending: session.model.line_ending,
            delete_file,
            stage_after: true,
            expected_stages: session.stages.clone(),
            expected_disk: session.disk,
            unresolved_count: 0,
        });
        true
    }

    fn block_start_byte(&self, target: usize) -> usize {
        self.blocks.iter().take(target).map(|b| b.text.len()).sum()
    }

    fn header_buttons(&self, bounds: Rect) -> Vec<(Rect, &'static str, HeaderAction, bool)> {
        let Some(session) = &self.session else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let mut x = bounds.x + GAP;
        let y = bounds.y + 5.0;
        let h = HEADER_HEIGHT - 10.0;

        if session.model.is_binary() {
            let mine_lbl = if session.mine_deleted {
                "Delete (Current)"
            } else {
                "Keep Current"
            };
            let theirs_lbl = if session.theirs_deleted {
                "Delete (Incoming)"
            } else {
                "Keep Incoming"
            };
            push_btn(
                &mut out,
                &mut x,
                y,
                h,
                mine_lbl,
                112.0,
                HeaderAction::SideMine,
                true,
            );
            push_btn(
                &mut out,
                &mut x,
                y,
                h,
                theirs_lbl,
                118.0,
                HeaderAction::SideTheirs,
                false,
            );
            push_btn(
                &mut out,
                &mut x,
                y,
                h,
                "Close",
                62.0,
                HeaderAction::Close,
                false,
            );
            return out;
        }

        // Leave space on the left for conflict count label
        x = (bounds.x + 150.0).min(bounds.right() - 60.0);
        let right_reserve = 220.0;
        if x + 64.0 < bounds.right() - right_reserve {
            push_btn(
                &mut out,
                &mut x,
                y,
                h,
                "Prev",
                52.0,
                HeaderAction::Prev,
                false,
            );
            push_btn(
                &mut out,
                &mut x,
                y,
                h,
                "Next",
                52.0,
                HeaderAction::Next,
                false,
            );
        }
        if x + 244.0 < bounds.right() - right_reserve {
            push_btn(
                &mut out,
                &mut x,
                y,
                h,
                "All Current",
                84.0,
                HeaderAction::AllMine,
                false,
            );
            push_btn(
                &mut out,
                &mut x,
                y,
                h,
                "All Incoming",
                92.0,
                HeaderAction::AllTheirs,
                false,
            );
            push_btn(
                &mut out,
                &mut x,
                y,
                h,
                if self.showing_base {
                    "Hide Base"
                } else {
                    "Base"
                },
                68.0,
                HeaderAction::ToggleBase,
                false,
            );
        }

        // Right-aligned Save / Close
        let close_w = 58.0;
        let save_w = 132.0;
        let close_r = Rect::new(bounds.right() - GAP - close_w, y, close_w, h);
        let save_r = Rect::new(close_r.x - GAP - save_w, y, save_w, h);
        out.push((save_r, "Complete Merge", HeaderAction::Save, true));
        out.push((close_r, "Close", HeaderAction::Close, false));
        out
    }

    fn conflict_action_buttons(&self, bounds: Rect) -> Vec<(Rect, &'static str, HeaderAction)> {
        let Some(session) = &self.session else {
            return Vec::new();
        };
        if session.model.is_binary() {
            return Vec::new();
        }
        let y = bounds.y + HEADER_HEIGHT + 3.0;
        let h = ACTIONS_HEIGHT - 6.0;
        let mut x = bounds.x + GAP;
        let items = [
            ("Accept Current", 104.0, HeaderAction::PickCurrent),
            ("Accept Incoming", 112.0, HeaderAction::PickIncoming),
            ("Both (Current First)", 138.0, HeaderAction::PickBothMine),
            ("Both (Incoming First)", 144.0, HeaderAction::PickBothTheirs),
            ("Reset", 58.0, HeaderAction::ResetCurrent),
            ("Undo", 54.0, HeaderAction::Undo),
            ("Redo", 54.0, HeaderAction::Redo),
        ];
        let mut out = Vec::with_capacity(items.len());
        for (label, w, act) in items {
            if x + w > bounds.right() - GAP {
                break;
            }
            out.push((Rect::new(x, y, w, h), label, act));
            x += w + GAP;
        }
        out
    }

    fn body_rect(&self, bounds: Rect) -> Rect {
        let top = if self.session.as_ref().is_some_and(|s| s.model.is_binary()) {
            HEADER_HEIGHT
        } else {
            HEADER_HEIGHT + ACTIONS_HEIGHT
        };
        Rect::new(
            bounds.x,
            bounds.y + top,
            bounds.width,
            (bounds.height - top).max(0.0),
        )
    }

    fn action_enabled(&self, action: HeaderAction) -> bool {
        match action {
            HeaderAction::Undo => self.can_undo(),
            HeaderAction::Redo => self.can_redo(),
            _ => true,
        }
    }

    fn run_header_action(&mut self, action: HeaderAction, ctx: &mut EventCtx) {
        if !self.action_enabled(action) {
            ctx.redraw();
            return;
        }
        match action {
            HeaderAction::Undo => {
                self.undo();
            }
            HeaderAction::Redo => {
                self.redo();
            }
            HeaderAction::Prev => self.step_conflict(-1),
            HeaderAction::Next => self.step_conflict(1),
            HeaderAction::AllMine => self.accept_all(MergeChoice::Mine),
            HeaderAction::AllTheirs => self.accept_all(MergeChoice::Theirs),
            HeaderAction::ToggleBase => self.showing_base = !self.showing_base,
            HeaderAction::PickCurrent => self.accept_block(self.selected_block, MergeChoice::Mine),
            HeaderAction::PickIncoming => {
                self.accept_block(self.selected_block, MergeChoice::Theirs);
            }
            HeaderAction::PickBothMine => {
                self.accept_block(self.selected_block, MergeChoice::BothMineFirst);
            }
            HeaderAction::PickBothTheirs => {
                self.accept_block(self.selected_block, MergeChoice::BothTheirsFirst);
            }
            HeaderAction::ResetCurrent => {
                self.accept_block(self.selected_block, MergeChoice::Unresolved);
            }
            HeaderAction::Save => {
                if self.queue_save(true) {
                    ctx.emit(Action::Custom("vcs:merge_save".to_owned()));
                }
            }
            HeaderAction::SideMine => {
                if self.queue_binary_side(MergeSide::Mine) {
                    ctx.emit(Action::Custom("vcs:merge_save".to_owned()));
                }
            }
            HeaderAction::SideTheirs => {
                if self.queue_binary_side(MergeSide::Theirs) {
                    ctx.emit(Action::Custom("vcs:merge_save".to_owned()));
                }
            }
            HeaderAction::Close => {
                ctx.emit(Action::Custom("vcs:merge_close".to_owned()));
            }
        }
        ctx.redraw();
    }

    /// Does what a row of buttons over a conflict offers.
    fn run_offer(&mut self, block: usize, word: &str) {
        let choice = match word {
            "current" => MergeChoice::Mine,
            "incoming" => MergeChoice::Theirs,
            "both" => MergeChoice::BothMineFirst,
            "reset" => MergeChoice::Unresolved,
            _ => {
                if self.blocks.get(block).is_some_and(MergeBlock::is_conflict) {
                    self.selected_block = block;
                    self.show_selected();
                    self.panes.mark(&self.blocks, block);
                }
                return;
            }
        };
        self.accept_block(block, choice);
    }

    /// Where a place in the result is on the screen.
    #[cfg(test)]
    pub(crate) fn place_on_screen(&self, bounds: Rect, font: &Font, at: horizon_text::TextPosition) -> Option<Vec2> {
        use super::merge_panes::{Pane, TITLE_HEIGHT, layout};
        let rooms = layout(self.body_rect(bounds), self.showing_base);
        let (_, room) = rooms.into_iter().find(|(pane, _)| *pane == Pane::Result)?;
        let room = Rect::new(room.x, room.y + TITLE_HEIGHT, room.width, room.height - TITLE_HEIGHT);
        self.panes.result().position_screen_pos(room, font, at)
    }

    fn has_texts(&self) -> bool {
        self.session.as_ref().is_some_and(|session| !session.model.is_binary())
    }

    /// The keys of the merge editor. The rest is for the text.
    fn run_key(&mut self, key: Key, event: &Event, ctx: &mut EventCtx) -> bool {
        let held = event.modifiers;
        let choice = match key {
            Key::Number1 => Some(MergeChoice::Mine),
            Key::Number2 => Some(MergeChoice::Theirs),
            Key::Number3 => Some(MergeChoice::BothMineFirst),
            Key::Number4 => Some(MergeChoice::BothTheirsFirst),
            _ => None,
        };
        let only_alt = held.alt && !held.primary();
        if let Some(choice) = choice.filter(|_| only_alt) {
            self.accept_block(self.selected_block, choice);
        } else if only_alt && key == Key::F5 {
            self.step_conflict(if held.shift { -1 } else { 1 });
        } else if held.primary() && !held.alt && key == Key::S {
            if self.queue_save(true) {
                ctx.emit(Action::Custom("vcs:merge_save".to_owned()));
            }
        } else if held.primary() && !held.alt && key == Key::Z {
            let _ = if held.shift { self.redo() } else { self.undo() };
        } else if held.primary() && !held.alt && key == Key::Y {
            let _ = self.redo();
        } else if key == Key::Escape && self.closes_with_escape() {
            ctx.emit(Action::Custom("vcs:merge_close".to_owned()));
        } else {
            return false;
        }
        ctx.redraw();
        ctx.consume();
        true
    }

    /// Escape ends a search, a selection or further carets in the text first.
    fn closes_with_escape(&self) -> bool {
        let code = self.panes.holder();
        let busy = code.is_find_open() || code.document().has_selection() || code.document().has_extra_carets();
        !self.has_texts() || !busy
    }
}

impl Widget for MergeConflictView {
    fn focusable(&self) -> bool {
        true
    }

    fn accepts_text(&self) -> bool {
        self.has_texts() && self.panes.holder().accepts_text()
    }

    fn wants_tab(&self) -> bool {
        self.has_texts() && self.panes.holder().wants_tab()
    }

    fn accepts_scroll(&self) -> bool {
        true
    }

    fn theme_changed(&mut self, theme: &Theme) {
        self.panes.theme_changed(theme);
        self.panes.mark(&self.blocks, self.selected_block);
    }

    fn scale_changed(&mut self, ui_scale: f32, display_scale: f32) {
        self.panes.scale_changed(ui_scale, display_scale);
    }

    fn prepare_measure(&mut self, font: &Font) -> bool {
        self.panes.prepare_measure(font)
    }

    fn interpolating(&self) -> bool {
        self.has_texts() && self.panes.interpolating()
    }

    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        Vec2::new(available.x.max(360.0), available.y.max(240.0))
    }

    fn cursor(&self, bounds: Rect, point: Vec2) -> Option<Cursor> {
        let on_header = self.header_buttons(bounds).iter().any(|(rect, ..)| rect.contains(point));
        if on_header || self.conflict_action_buttons(bounds).iter().any(|(rect, ..)| rect.contains(point)) {
            return Some(Cursor::Pointer);
        }
        if !self.has_texts() {
            return None;
        }
        self.panes.cursor(self.body_rect(bounds), self.showing_base, point)
    }

    fn tooltip_at(&self, bounds: Rect, point: Vec2) -> Option<String> {
        if !self.has_texts() {
            return None;
        }
        let (code, room) = self.panes.text_at(self.body_rect(bounds), self.showing_base, point)?;
        code.tooltip_at(room, point)
    }

    fn context_menu_at(&self, bounds: Rect, point: Vec2) -> Vec<ContextMenuEntry> {
        if !self.has_texts() {
            return Vec::new();
        }
        self.panes.menu(self.body_rect(bounds), self.showing_base, point)
    }

    fn on_context_menu_action(&mut self, id: &str, ctx: &mut EventCtx) -> bool {
        let body = self.body_rect(ctx.bounds);
        let done = self.has_texts() && self.panes.menu_action(body, self.showing_base, id, ctx);
        self.follow();
        done
    }

    fn tick(&mut self, ctx: &mut EventCtx, dt: f32) {
        if self.has_texts() {
            self.panes.tick(self.body_rect(ctx.bounds), self.showing_base, ctx, dt);
            self.follow();
        }
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        if self.session.is_none() {
            return;
        }
        match &event.event {
            InputEvent::Pointer(ptr) if ptr.phase == Phase::Move => {
                let prev_in = self.hover_pos.is_some_and(|p| ctx.bounds.contains(p));
                let next_in = ctx.bounds.contains(ptr.position);
                self.hover_pos = next_in.then_some(ptr.position);
                if prev_in || next_in {
                    ctx.redraw();
                }
            }
            InputEvent::Pointer(ptr) if ptr.phase == Phase::Down && ptr.button == MouseButton::Left => {
                let header = self.header_buttons(ctx.bounds).into_iter().map(|(rect, _, action, _)| (rect, action));
                let strip = self.conflict_action_buttons(ctx.bounds).into_iter().map(|(rect, _, action)| (rect, action));
                let pressed = header.chain(strip).find(|(rect, _)| rect.contains(ptr.position));
                if let Some((_, action)) = pressed {
                    ctx.focus();
                    self.run_header_action(action, ctx);
                    ctx.consume();
                    return;
                }
            }
            InputEvent::Key { key, down: true, .. } if self.run_key(*key, event, ctx) => return,
            _ => {}
        }
        if !self.has_texts() {
            return;
        }
        let body = self.body_rect(ctx.bounds);
        self.panes.keep_holder(body, self.showing_base);
        let offer = self.panes.event(body, self.showing_base, ctx, event);
        self.follow();
        if let Some((block, word)) = offer {
            self.run_offer(block, &word);
        }
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        self.paint_between(ctx, 1.0);
    }

    fn paint_between(&self, ctx: &mut Paint<'_>, fraction: f32) {
        if ctx.bounds.is_empty() {
            return;
        }
        let theme = ctx.theme;
        // The font of the center is the one code is written in while there is code on show.
        let font = &Font::ui();
        let body_px = theme.text_size(12.5, TextRole::Body);
        let caption_px = theme.text_size(11.5, TextRole::Caption);
        let radius = theme.radius(corner::FIELD);

        ctx.canvas.fill_rect(ctx.bounds, theme.background);

        let Some(session) = &self.session else {
            draw_text_mid(
                ctx.canvas,
                font,
                "No merge conflict open.",
                ctx.bounds.x + 14.0,
                ctx.bounds.center().y,
                body_px,
                theme.muted,
            );
            return;
        };

        // Header bar
        let header = Rect::new(ctx.bounds.x, ctx.bounds.y, ctx.bounds.width, HEADER_HEIGHT);
        ctx.canvas.fill_rect(header, theme.surface);
        ctx.canvas.line(
            Vec2::new(header.x, header.bottom()),
            Vec2::new(header.right(), header.bottom()),
            1.0,
            theme.border,
        );
        let status = if session.model.is_binary() {
            if session.mine_deleted || session.theirs_deleted {
                "One side deleted the file".to_owned()
            } else {
                "Binary conflict".to_owned()
            }
        } else {
            let total = self.conflict_count();
            let unresolved = self.unresolved_count();
            if total == 0 {
                "No conflicts".to_owned()
            } else if unresolved == 0 {
                format!("{total} resolved ({})", session.model.encoding.label())
            } else {
                format!(
                    "{unresolved}/{total} unresolved ({})",
                    session.model.encoding.label()
                )
            }
        };
        draw_text_mid(
            ctx.canvas,
            font,
            &status,
            header.x + 10.0,
            header.center().y,
            caption_px,
            if self.unresolved_count() > 0 {
                theme.warning()
            } else {
                theme.success
            },
        );
        for (rect, label, _, primary) in self.header_buttons(ctx.bounds) {
            let hovered = self.hover_pos.is_some_and(|p| rect.contains(p));
            let bg = if primary {
                if hovered {
                    theme.accent.lerp(Color::WHITE, 0.14)
                } else {
                    theme.accent
                }
            } else if hovered {
                theme.hover
            } else {
                theme.elevated
            };
            ctx.canvas.rounded_rect(rect, radius, bg);
            if !primary {
                ctx.canvas.stroke_rect(rect, radius, 1.0, theme.border);
            }
            let tw = font.measure(label, caption_px).x;
            draw_text_mid(
                ctx.canvas,
                font,
                label,
                rect.center().x - tw * 0.5,
                rect.center().y,
                caption_px,
                if primary { theme.on_accent } else { theme.text },
            );
        }

        if session.model.is_binary() {
            let info_y = ctx.bounds.y + HEADER_HEIGHT + 24.0;
            draw_text_mid(
                ctx.canvas,
                font,
                &format!("{} — choose a side to save.", session.title),
                ctx.bounds.x + 14.0,
                info_y,
                body_px,
                theme.text,
            );
            return;
        }

        // Resolution strip
        let strip = Rect::new(
            ctx.bounds.x,
            ctx.bounds.y + HEADER_HEIGHT,
            ctx.bounds.width,
            ACTIONS_HEIGHT,
        );
        ctx.canvas
            .fill_rect(strip, theme.surface.lerp(theme.background, 0.35));
        ctx.canvas.line(
            Vec2::new(strip.x, strip.bottom()),
            Vec2::new(strip.right(), strip.bottom()),
            1.0,
            theme.border.with_alpha(0.6),
        );
        for (rect, label, action) in self.conflict_action_buttons(ctx.bounds) {
            let enabled = self.action_enabled(action);
            let hovered = enabled && self.hover_pos.is_some_and(|p| rect.contains(p));
            ctx.canvas.rounded_rect(
                rect,
                radius,
                if hovered { theme.hover } else { theme.elevated },
            );
            ctx.canvas.stroke_rect(rect, radius, 1.0, theme.border);
            let tw = font.measure(label, caption_px).x;
            draw_text_mid(
                ctx.canvas,
                font,
                label,
                rect.center().x - tw * 0.5,
                rect.center().y,
                caption_px,
                if enabled { theme.text } else { theme.muted },
            );
        }

        let titles = [session.mine_label.as_str(), "Result", &session.theirs_label, &session.base_label];
        self.panes.paint(self.body_rect(ctx.bounds), self.showing_base, titles, ctx, fraction);
    }
}

/// The stretch in which `new` differs from `old`, and what stands there now. The caret, at the byte `caret` of `new`,
/// tells which of two equal letters beside each other was typed or taken away.
fn difference<'a>(old: &str, new: &'a str, caret: usize) -> (Range<usize>, &'a str) {
    let more = new.len().saturating_sub(old.len());
    let less = old.len().saturating_sub(new.len());
    let at = caret.saturating_sub(more);
    let same = |a: Option<&str>, b: Option<&str>| a.is_some() && a == b;
    if same(old.get(..at), new.get(..at)) && same(old.get(at + less..), new.get(at + more..)) {
        return (at..at + less, &new[at..at + more]);
    }
    let letters = old.chars().zip(new.chars());
    let start: usize = letters.take_while(|(a, b)| a == b).map(|(a, _)| a.len_utf8()).sum();
    let letters = old[start..].chars().rev().zip(new[start..].chars().rev());
    let end: usize = letters.take_while(|(a, b)| a == b).map(|(a, _)| a.len_utf8()).sum();
    (start..old.len() - end, &new[start..new.len() - end])
}

fn push_btn(
    out: &mut Vec<(Rect, &'static str, HeaderAction, bool)>,
    x: &mut f32,
    y: f32,
    h: f32,
    label: &'static str,
    w: f32,
    action: HeaderAction,
    primary: bool,
) {
    out.push((Rect::new(*x, y, w, h), label, action, primary));
    *x += w + GAP;
}

fn draw_text_mid(
    canvas: &mut Canvas,
    font: &Font,
    text: &str,
    x: f32,
    center_y: f32,
    px: f32,
    color: Color,
) {
    let lh = font.line_height(px);
    canvas.text(font, text, Vec2::new(x, center_y - lh * 0.5), px, color);
}

#[cfg(test)]
mod tests {
    use horizon_text::TextPosition;

    use super::*;
    use crate::vcs::merge::MergeModel;
    use crate::vcs::merge_panes::Pane;

    /// `b` and `g` are changed by one side, `d` and `f` by both. The second conflict has no line in the ancestor.
    const BASE: &str = "a\nb\nc\nd\ne\nf\ng\n";
    const MINE: &str = "a\nb1\nb2\nc\nmine\ne\nnew here\nf\ng\n";
    const THEIRS: &str = "a\nb\nc\ntheirs\ntoo\ne\nnew there\nf\n";
    const START: &str = "a\nb1\nb2\nc\nd\ne\nf\n";

    fn session() -> MergeSessionData {
        MergeSessionData {
            repo: None,
            path: PathBuf::from("a.rs"),
            title: "a.rs".to_owned(),
            mine_label: "Mine".to_owned(),
            theirs_label: "Theirs".to_owned(),
            base_label: "Base".to_owned(),
            model: MergeModel::from_three_bytes(
                BASE.as_bytes(),
                MINE.as_bytes(),
                THEIRS.as_bytes(),
                "Mine",
                "Base",
                "Theirs",
            ),
            stages: None,
            mine_deleted: false,
            theirs_deleted: false,
            disk: DiskStamp::default(),
        }
    }

    fn view() -> MergeConflictView {
        let mut view = MergeConflictView::new();
        view.set_session(session());
        assert_eq!(view.result_text(), START);
        assert_eq!((view.conflict_count(), view.unresolved_count()), (2, 2));
        view
    }

    fn write(view: &mut MergeConflictView, work: impl FnOnce(&mut TextDocument)) {
        work(view.panes.result_mut().document_mut());
        view.follow();
        assert_eq!(view.result_text(), view.panes.result().document().text());
    }

    #[test]
    fn what_is_typed_settles_the_conflict_it_is_in() {
        let mut view = view();
        // The caret begins at the first conflict.
        write(&mut view, |text| text.type_char('x'));
        write(&mut view, |text| text.type_char('y'));
        assert_eq!(view.result_text(), START.replace("\nd", "\nxyd"));
        assert_eq!(view.unresolved_count(), 1);
        assert!(view.undo(), "the word is one step");
        assert_eq!((view.result_text().as_str(), view.unresolved_count()), (START, 2));
        assert!(!view.can_undo() && !view.has_unsaved_changes());
        assert!(view.redo());
        assert_eq!(view.unresolved_count(), 1);

        write(&mut view, |text| {
            text.move_to(TextPosition::new(0, 1), false);
            text.type_char('!');
        });
        assert_eq!(view.unresolved_count(), 1, "that line is in no conflict");

        // The one without a line gets what is typed where it stands.
        view.step_conflict(1);
        assert!(view.blocks[view.selected_block].text.is_empty());
        write(&mut view, |text| text.insert("one\n"));
        assert_eq!(view.result_text(), "a!\nb1\nb2\nc\nxyd\ne\none\nf\n");
        assert_eq!(view.unresolved_count(), 0);
    }

    #[test]
    fn a_choice_is_a_step_like_a_word_that_was_typed() {
        let mut view = view();
        let with = |lines: &str| START.replace("d\n", lines);
        write(&mut view, |text| text.type_char('x'));
        for (choice, lines) in [
            (MergeChoice::Theirs, "theirs\ntoo\n"),
            (MergeChoice::BothMineFirst, "mine\ntheirs\ntoo\n"),
            (MergeChoice::Mine, "mine\n"),
        ] {
            assert!(view.accept_selected(choice));
            assert_eq!(view.result_text(), with(lines));
        }
        for (lines, column) in [("mine\ntheirs\ntoo\n", 0), ("theirs\ntoo\n", 0), ("xd\n", 1), ("d\n", 0)] {
            assert!(view.undo());
            assert_eq!(view.result_text(), with(lines));
            // The caret is where it was before that step, behind the letter that was typed.
            assert_eq!(view.panes.result().document().caret(), TextPosition::new(4, column), "{lines}");
        }
        assert_eq!(view.unresolved_count(), 2);
        assert!(view.redo() && view.redo());
        assert_eq!(view.result_text(), with("theirs\ntoo\n"));

        view.accept_all(MergeChoice::Mine);
        assert_eq!(view.result_text(), "a\nb1\nb2\nc\nmine\ne\nnew here\nf\n");
        assert_eq!(view.unresolved_count(), 0);
        assert!(!view.can_redo());
        view.accept_all(MergeChoice::Unresolved);
        assert_eq!((view.result_text().as_str(), view.unresolved_count()), (START, 2));
        assert!(view.undo(), "both came and went in one step");
        assert_eq!(view.unresolved_count(), 0);
    }

    #[test]
    fn a_draft_keeps_the_way_back() {
        let mut view = view();
        view.accept_selected(MergeChoice::Theirs);
        write(&mut view, |text| text.type_char('x'));
        let (text, draft) = (view.result_text(), view.draft().expect("something to keep"));
        view.clear_session();
        assert!(view.draft().is_none());
        view.set_session(session());
        assert!(view.restore_draft(&draft));
        assert_eq!(view.result_text(), text);
        assert_eq!(view.panes.result().document().text(), text);
        assert!(view.undo() && view.undo());
        assert_eq!((view.result_text().as_str(), view.unresolved_count()), (START, 2));
        assert!(!view.can_undo());
    }

    #[test]
    fn every_way_through_the_history_leads_back() {
        for seed in 0..60_u32 {
            let mut view = view();
            let blocks = view.blocks.clone();
            let mut random = seed.wrapping_mul(2_654_435_761) | 1;
            let mut next = |below: usize| {
                random ^= random << 13;
                random ^= random >> 17;
                random ^= random << 5;
                random as usize % below
            };
            for _ in 0..80 {
                match next(9) {
                    0 => drop(view.undo()),
                    1 => drop(view.redo()),
                    2 => view.step_conflict(if next(2) == 0 { 1 } else { -1 }),
                    3 => {
                        let choices = [
                            MergeChoice::Mine,
                            MergeChoice::Theirs,
                            MergeChoice::BothTheirsFirst,
                            MergeChoice::Unresolved,
                        ];
                        view.accept_selected(choices[next(4)]);
                    }
                    4 => {
                        let (line, column) = (next(12), next(4));
                        write(&mut view, |text| text.move_to(TextPosition::new(line, column), next(3) == 0));
                    }
                    5 => write(&mut view, TextDocument::backspace),
                    6 => write(&mut view, TextDocument::new_line),
                    _ => write(&mut view, |text| text.type_char(['a', 'b', 'é', '\u{1f389}'][next(4)])),
                }
                assert_eq!(view.result_text(), view.panes.result().document().text(), "seed {seed}");
            }
            let (text, unresolved) = (view.result_text(), view.unresolved_count());
            let mut steps = 0;
            while view.undo() {
                steps += 1;
            }
            assert!(view.blocks == blocks, "seed {seed}: {:?}", view.result_text());
            assert!(!view.has_unsaved_changes());
            for _ in 0..steps {
                assert!(view.redo());
            }
            assert_eq!((view.result_text(), view.unresolved_count()), (text, unresolved), "seed {seed}");
        }
    }

    #[test]
    fn the_caret_tells_equal_letters_apart() {
        assert_eq!(difference("a\n\nb", "a\n\n\nb", 2), (1..1, "\n"));
        assert_eq!(difference("a\n\nb", "a\n\n\nb", 3), (2..2, "\n"));
        assert_eq!(difference("aaa", "aa", 1), (1..2, ""));
        assert_eq!(difference("one two", "one 2", 5), (4..7, "2"));
        assert_eq!(difference("xéx", "xèx", 3), (1..3, "è"));
        assert_eq!(difference("same", "same", 2), (2..2, ""));
    }

    #[test]
    fn each_text_has_its_conflicts_marked() {
        let mut view = view();
        let marked = |view: &MergeConflictView, pane: Pane| {
            let code = view.panes.code(pane);
            let lines = code.document().lines();
            code.line_highlights().iter().map(|mark| lines[mark.line..mark.line + mark.count].join(" ")).collect::<Vec<_>>()
        };
        assert_eq!(marked(&view, Pane::Current), ["mine", "new here"]);
        assert_eq!(marked(&view, Pane::Incoming), ["theirs too", "new there"]);
        assert_eq!(marked(&view, Pane::Result), ["d"]);
        assert_eq!(marked(&view, Pane::Base), ["d"]);
        let offers = |view: &MergeConflictView| {
            let lenses = view.panes.result().lenses().iter();
            lenses.filter(|lens| lens.title == "Reset").map(|lens| lens.line).collect::<Vec<_>>()
        };
        assert!(offers(&view).is_empty());
        view.run_offer(4, "nothing that is known");
        let conflict = view.selected_block;
        view.run_offer(conflict, "incoming");
        assert_eq!(marked(&view, Pane::Result), ["theirs too"]);
        assert_eq!(offers(&view), [4]);
        assert!(view.panes.result().language() == horizon_syntax::Language::Rust);
    }
}
