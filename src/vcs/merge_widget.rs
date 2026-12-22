//! Interactive 3-way merge conflict resolution widget built on `horizon_ui::Widget`.
//!
//! Direct Rust port of C# `Hex.Dawn.MergeEditor` + `DawnScene.Conflicts`.
//!
//! - Supports 3-way (`Mine` | `Result` | `Theirs`) and optional `Base` ancestor panes when wide,
//!   automatically collapsing to stacked/tabbed layout when narrow.
//! - Supports per-conflict `Accept Current`, `Accept Incoming`, `Accept Both (Mine First)`,
//!   `Accept Both (Theirs First)`, `Reset`, `Accept All`, `Previous`/`Next`, inline editing of
//!   the Result buffer with bounded undo history, and binary/delete-modify side selection.
//! - Never writes files directly or executes Git: clicking Save or pressing `Ctrl+S` emits an
//!   explicit [`MergeSaveRequest`] drained via [`MergeConflictView::take_save_requests`].

use std::cell::Cell;
use std::collections::VecDeque;
use std::path::PathBuf;

use glam::Vec2;
use horizon_core::{Color, Rect};
use horizon_graphics::{Canvas, Font};
use horizon_input::{Event, InputEvent, Key, MouseButton, Phase};
use horizon_ui::theme::TextRole;
use horizon_ui::{Action, Cursor, EventCtx, Paint, Theme, Widget};

use super::merge::{
    DiskStamp, GitUnmergedFile, MergeBlock, MergeChoice, MergeSaveRequest, MergeSessionData,
    MergeSide,
};
use super::status::path_key;

const HEADER_HEIGHT: f32 = 34.0;
const ACTIONS_HEIGHT: f32 = 30.0;
const PANE_LABEL_HEIGHT: f32 = 24.0;
const LENS_HEIGHT: f32 = 20.0;
const GAP: f32 = 6.0;
const WIDE_THRESHOLD: f32 = 960.0;
const HISTORY_LIMIT: usize = 301;
const WHEEL_STEP: f32 = 42.0;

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

#[derive(Clone, Copy, Debug, PartialEq)]
struct LensHit {
    rect: Rect,
    block_idx: usize,
    choice: MergeChoice,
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

/// One restorable editor state: the resolved blocks plus caret and selected conflict.
#[derive(Clone, Debug)]
struct Snapshot {
    blocks: Vec<MergeBlock>,
    caret: usize,
    selected: usize,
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
    caret: usize,
    showing_base: bool,
    undo: VecDeque<Snapshot>,
    redo: Vec<Snapshot>,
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
    caret: usize,
    result_focused: bool,
    result_scroll: f32,
    side_scroll: f32,
    hover_pos: Option<Vec2>,
    /// States before each edit, oldest first; the last entry is what `undo` restores.
    history: VecDeque<Snapshot>,
    /// States undone and not yet overwritten by a new edit, for `redo`.
    redo_stack: Vec<Snapshot>,
    save_requests: Vec<MergeSaveRequest>,
    last_lenses: Vec<LensHit>,
    last_body_px: Cell<f32>,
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
            caret: 0,
            result_focused: false,
            result_scroll: 0.0,
            side_scroll: 0.0,
            hover_pos: None,
            history: VecDeque::new(),
            redo_stack: Vec::new(),
            save_requests: Vec::new(),
            last_lenses: Vec::new(),
            last_body_px: Cell::new(12.5),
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
        self.caret = self.block_start_byte(self.selected_block);
        self.result_focused = false;
        self.result_scroll = 0.0;
        self.side_scroll = 0.0;
        self.history.clear();
        self.redo_stack.clear();
        self.last_lenses.clear();
        self.session = Some(session);
    }

    pub fn clear_session(&mut self) {
        self.session = None;
        self.blocks.clear();
        self.history.clear();
        self.redo_stack.clear();
        self.last_lenses.clear();
    }

    /// Whether the user made any choice or edit that has not been undone back to the start.
    #[must_use]
    pub fn has_unsaved_changes(&self) -> bool {
        self.session.is_some() && !self.history.is_empty()
    }

    /// Whether [`Self::undo`] has a state to go back to.
    #[must_use]
    pub fn can_undo(&self) -> bool {
        !self.history.is_empty()
    }

    /// Whether [`Self::redo`] has an undone state to bring back.
    #[must_use]
    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    /// Copies the unsaved choices and edits so they can outlive this session, or `None` when
    /// there is nothing to keep.
    #[must_use]
    pub fn draft(&self) -> Option<MergeDraft> {
        let session = self.session.as_ref()?;
        if self.history.is_empty() {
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
            caret: self.caret,
            showing_base: self.showing_base,
            undo: self.history.clone(),
            redo: self.redo_stack.clone(),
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
        self.caret = draft.caret.min(self.result_text().len());
        self.showing_base = draft.showing_base;
        self.history = draft.undo.clone();
        self.redo_stack = draft.redo.clone();
        self.last_lenses.clear();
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
        let Some(previous) = self.history.pop_back() else {
            return false;
        };
        self.redo_stack.push(self.snapshot());
        self.apply_snapshot(previous);
        true
    }

    /// Re-applies the most recently undone edit or choice.
    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo_stack.pop() else {
            return false;
        };
        let current = self.snapshot();
        if self.history.len() >= HISTORY_LIMIT {
            self.history.pop_front();
        }
        self.history.push_back(current);
        self.apply_snapshot(next);
        true
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            blocks: self.blocks.clone(),
            caret: self.caret,
            selected: self.selected_block,
        }
    }

    fn apply_snapshot(&mut self, snap: Snapshot) {
        self.blocks = snap.blocks;
        self.selected_block = snap.selected.min(self.blocks.len().saturating_sub(1));
        self.caret = snap.caret.min(self.result_text().len());
        self.last_lenses.clear();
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

    /// Drains explicit user-initiated save requests for the host shell to execute safely.
    pub fn take_save_requests(&mut self) -> Vec<MergeSaveRequest> {
        std::mem::take(&mut self.save_requests)
    }

    /// Resolves `block_idx` with `choice`, recording an undo snapshot.
    pub fn accept_block(&mut self, block_idx: usize, choice: MergeChoice) {
        if !self
            .blocks
            .get(block_idx)
            .is_some_and(MergeBlock::is_conflict)
        {
            return;
        }
        self.push_undo();
        let next = self.blocks[block_idx].with_choice(choice);
        self.blocks[block_idx] = next;
        self.selected_block = block_idx;
        self.caret = self.block_start_byte(block_idx);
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
        if self.conflict_count() == 0 {
            return;
        }
        self.push_undo();
        for block in &mut self.blocks {
            if block.is_conflict() {
                *block = block.with_choice(choice);
            }
        }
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
                self.caret = self.block_start_byte(idx);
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

    /// Records the state before an edit so `undo` can return to it; a new edit ends any redo.
    fn push_undo(&mut self) {
        if self.history.len() >= HISTORY_LIMIT {
            self.history.pop_front();
        }
        let before = self.snapshot();
        self.history.push_back(before);
        self.redo_stack.clear();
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
                "Delete (Mine)"
            } else {
                "Keep Mine"
            };
            let theirs_lbl = if session.theirs_deleted {
                "Delete (Theirs)"
            } else {
                "Take Theirs"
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
        if x + 220.0 < bounds.right() - right_reserve {
            push_btn(
                &mut out,
                &mut x,
                y,
                h,
                "All Mine",
                72.0,
                HeaderAction::AllMine,
                false,
            );
            push_btn(
                &mut out,
                &mut x,
                y,
                h,
                "All Theirs",
                80.0,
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
        out.push((save_r, "Save Merged File", HeaderAction::Save, true));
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
            ("Both (Mine)", 88.0, HeaderAction::PickBothMine),
            ("Both (Theirs)", 94.0, HeaderAction::PickBothTheirs),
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

    fn result_pane_rect(&self, bounds: Rect) -> Rect {
        let body = self.body_rect(bounds);
        let wide = body.width >= WIDE_THRESHOLD;
        if self.showing_base {
            if wide {
                let half = (body.width - GAP) * 0.5;
                Rect::new(body.x + half + GAP, body.y, half, body.height)
            } else {
                let top_h = (body.height * 0.32).min(150.0);
                Rect::new(
                    body.x,
                    body.y + top_h + GAP,
                    body.width,
                    (body.height - top_h - GAP).max(0.0),
                )
            }
        } else if wide {
            let third = ((body.width - GAP * 2.0) / 3.0).max(0.0);
            Rect::new(body.x + third + GAP, body.y, third, body.height)
        } else {
            body
        }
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

    fn insert_text(&mut self, text: &str) {
        if self.session.as_ref().is_none_or(|s| s.model.is_binary()) {
            return;
        }
        let clean = text.replace("\r\n", "\n").replace('\r', "\n");
        if clean.is_empty() {
            return;
        }
        self.push_undo();
        MergeBlock::apply_edit(
            &mut self.blocks,
            self.caret,
            self.caret,
            &clean,
            &mut self.selected_block,
        );
        self.caret = (self.caret + clean.len()).min(self.result_text().len());
    }

    fn backspace(&mut self) {
        if self.caret == 0 || self.session.as_ref().is_none_or(|s| s.model.is_binary()) {
            return;
        }
        let full = self.result_text();
        let mut prev = self.caret.min(full.len());
        if prev == 0 {
            return;
        }
        prev -= 1;
        while prev > 0 && !full.is_char_boundary(prev) {
            prev -= 1;
        }
        self.push_undo();
        MergeBlock::apply_edit(
            &mut self.blocks,
            prev,
            self.caret.min(full.len()),
            "",
            &mut self.selected_block,
        );
        self.caret = prev;
    }
}

impl Widget for MergeConflictView {
    fn focusable(&self) -> bool {
        true
    }

    fn accepts_text(&self) -> bool {
        self.result_focused
    }

    fn accepts_scroll(&self) -> bool {
        true
    }

    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        Vec2::new(available.x.max(360.0), available.y.max(240.0))
    }

    fn cursor(&self, bounds: Rect, point: Vec2) -> Option<Cursor> {
        if self.result_pane_rect(bounds).contains(point)
            && !self.last_lenses.iter().any(|l| l.rect.contains(point))
        {
            Some(Cursor::Text)
        } else {
            Some(Cursor::Pointer)
        }
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        if self.session.is_none() {
            return;
        }
        match &event.event {
            InputEvent::Pointer(ptr) => match ptr.phase {
                Phase::Move => {
                    let prev_in = self.hover_pos.is_some_and(|p| ctx.bounds.contains(p));
                    let next_in = ctx.bounds.contains(ptr.position);
                    self.hover_pos = next_in.then_some(ptr.position);
                    if prev_in || next_in {
                        ctx.redraw();
                    }
                }
                Phase::Down if ptr.button == MouseButton::Left => {
                    ctx.focus();
                    for (rect, _, action, _) in self.header_buttons(ctx.bounds) {
                        if rect.contains(ptr.position) {
                            self.run_header_action(action, ctx);
                            ctx.consume();
                            return;
                        }
                    }
                    for (rect, _, action) in self.conflict_action_buttons(ctx.bounds) {
                        if rect.contains(ptr.position) {
                            self.run_header_action(action, ctx);
                            ctx.consume();
                            return;
                        }
                    }
                    self.refresh_lens_hits(&ctx.font, ctx.bounds, self.last_body_px.get());
                    let lens_hit = self
                        .last_lenses
                        .iter()
                        .find(|l| l.rect.contains(ptr.position))
                        .copied();
                    if let Some(hit) = lens_hit {
                        self.accept_block(hit.block_idx, hit.choice);
                        ctx.redraw();
                        ctx.consume();
                        return;
                    }
                    let result_rect = self.result_pane_rect(ctx.bounds);
                    self.result_focused = result_rect.contains(ptr.position);
                    ctx.redraw();
                    ctx.consume();
                }
                _ => {}
            },
            InputEvent::Scroll(scroll) => {
                let result_rect = self.result_pane_rect(ctx.bounds);
                let dy = scroll.pixels(ctx.bounds.size()).y;
                let delta = if dy.abs() > 0.01 {
                    dy
                } else {
                    scroll.delta.y * WHEEL_STEP
                };
                if result_rect.contains(event.mouse) {
                    self.result_scroll = (self.result_scroll - delta).max(0.0);
                } else {
                    self.side_scroll = (self.side_scroll - delta).max(0.0);
                }
                ctx.redraw();
                ctx.consume();
            }
            InputEvent::Key {
                key, down: true, ..
            } => {
                let m = event.modifiers;
                if m.alt && *key == Key::Number1 {
                    self.accept_block(self.selected_block, MergeChoice::Mine);
                } else if m.alt && *key == Key::Number2 {
                    self.accept_block(self.selected_block, MergeChoice::Theirs);
                } else if m.alt && *key == Key::Number3 {
                    self.accept_block(self.selected_block, MergeChoice::BothMineFirst);
                } else if m.alt && *key == Key::Number4 {
                    self.accept_block(self.selected_block, MergeChoice::BothTheirsFirst);
                } else if m.alt && *key == Key::F5 {
                    self.step_conflict(if m.shift { -1 } else { 1 });
                } else if m.primary() && *key == Key::S {
                    if self.queue_save(true) {
                        ctx.emit(Action::Custom("vcs:merge_save".to_owned()));
                    }
                } else if m.primary() && *key == Key::Z && !m.shift {
                    let _ = self.undo();
                } else if (m.primary() && *key == Key::Y)
                    || (m.primary() && m.shift && *key == Key::Z)
                {
                    let _ = self.redo();
                } else if *key == Key::Escape {
                    ctx.emit(Action::Custom("vcs:merge_close".to_owned()));
                } else if self.result_focused && *key == Key::Backspace {
                    self.backspace();
                } else if self.result_focused && *key == Key::Enter {
                    self.insert_text("\n");
                } else {
                    return;
                }
                ctx.redraw();
                ctx.consume();
            }
            InputEvent::Text(text) if self.result_focused => {
                let clean: String = text
                    .chars()
                    .filter(|c| !c.is_control() || *c == '\t')
                    .collect();
                if !clean.is_empty() {
                    self.insert_text(&clean);
                    ctx.redraw();
                    ctx.consume();
                }
            }
            InputEvent::Paste(text) if self.result_focused => {
                self.insert_text(text);
                ctx.redraw();
                ctx.consume();
            }
            _ => {}
        }
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        if ctx.bounds.is_empty() {
            return;
        }
        let theme = ctx.theme;
        let font = ctx.font;
        let body_px = theme.text_size(12.5, TextRole::Body);
        let caption_px = theme.text_size(11.5, TextRole::Caption);
        let radius = theme.radius(4.0);
        self.last_body_px.set(body_px);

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

        // 3-way or Base + Result panes
        let body = self.body_rect(ctx.bounds);
        let wide = body.width >= WIDE_THRESHOLD;
        if self.showing_base {
            let (base_rect, res_rect) = if wide {
                let half = (body.width - GAP) * 0.5;
                (
                    Rect::new(body.x, body.y, half, body.height),
                    Rect::new(body.x + half + GAP, body.y, half, body.height),
                )
            } else {
                let top_h = (body.height * 0.32).min(150.0);
                (
                    Rect::new(body.x, body.y, body.width, top_h),
                    Rect::new(
                        body.x,
                        body.y + top_h + GAP,
                        body.width,
                        (body.height - top_h - GAP).max(0.0),
                    ),
                )
            };
            paint_readonly_pane(
                ctx.canvas,
                font,
                theme,
                base_rect,
                &session.base_label,
                session.model.base_text.as_deref().unwrap_or("(no base)"),
                self.side_scroll,
                body_px,
                caption_px,
            );
            self.paint_result_pane(ctx.canvas, font, theme, res_rect, body_px, caption_px);
        } else if wide {
            let third = ((body.width - GAP * 2.0) / 3.0).max(0.0);
            let mine_rect = Rect::new(body.x, body.y, third, body.height);
            let res_rect = Rect::new(body.x + third + GAP, body.y, third, body.height);
            let theirs_rect = Rect::new(body.x + (third + GAP) * 2.0, body.y, third, body.height);
            paint_readonly_pane(
                ctx.canvas,
                font,
                theme,
                mine_rect,
                &session.mine_label,
                session.model.mine_text.as_deref().unwrap_or(""),
                self.side_scroll,
                body_px,
                caption_px,
            );
            self.paint_result_pane(ctx.canvas, font, theme, res_rect, body_px, caption_px);
            paint_readonly_pane(
                ctx.canvas,
                font,
                theme,
                theirs_rect,
                &session.theirs_label,
                session.model.theirs_text.as_deref().unwrap_or(""),
                self.side_scroll,
                body_px,
                caption_px,
            );
        } else {
            self.paint_result_pane(ctx.canvas, font, theme, body, body_px, caption_px);
        }
    }
}

impl MergeConflictView {
    /// Recomputes lens hit rects after layout/scroll changes so clicks stay exact.
    pub fn refresh_lens_hits(&mut self, font: &Font, bounds: Rect, body_px: f32) {
        self.last_lenses.clear();
        let pane = self.result_pane_rect(bounds);
        let lh = font.line_height(body_px).max(16.0);
        let mut y = pane.y + PANE_LABEL_HEIGHT + 4.0 - self.result_scroll;
        for (idx, block) in self.blocks.iter().enumerate() {
            if block.is_conflict() {
                let mut lx = pane.x + 8.0;
                for (label, choice) in [
                    ("Current", MergeChoice::Mine),
                    ("Incoming", MergeChoice::Theirs),
                    ("Both", MergeChoice::BothMineFirst),
                    ("Reset", MergeChoice::Unresolved),
                ] {
                    let w = (label.len() as f32 * 6.8 + 10.0).max(42.0);
                    let r = Rect::new(lx, y + 1.0, w, LENS_HEIGHT - 2.0);
                    self.last_lenses.push(LensHit {
                        rect: r,
                        block_idx: idx,
                        choice,
                    });
                    lx += w + 4.0;
                }
                y += LENS_HEIGHT;
            }
            let lines = block_line_count(&block.text);
            y += lines as f32 * lh;
        }
    }

    fn paint_result_pane(
        &self,
        canvas: &mut Canvas,
        font: &Font,
        theme: &Theme,
        pane: Rect,
        body_px: f32,
        caption_px: f32,
    ) {
        canvas.fill_rect(pane, theme.background);
        canvas.stroke_rect(
            pane,
            0.0,
            if self.result_focused { 1.5 } else { 1.0 },
            if self.result_focused {
                theme.accent
            } else {
                theme.border
            },
        );
        let title_bar = Rect::new(pane.x, pane.y, pane.width, PANE_LABEL_HEIGHT);
        canvas.fill_rect(title_bar, theme.surface);
        draw_text_mid(
            canvas,
            font,
            "Result",
            title_bar.x + 8.0,
            title_bar.center().y,
            caption_px,
            theme.text,
        );

        let content = Rect::new(
            pane.x + 1.0,
            pane.y + PANE_LABEL_HEIGHT,
            (pane.width - 2.0).max(0.0),
            (pane.height - PANE_LABEL_HEIGHT - 1.0).max(0.0),
        );
        let lh = font.line_height(body_px).max(16.0);
        canvas.clipped(content, |c| {
            let mut y = content.y + 4.0 - self.result_scroll;
            for (idx, block) in self.blocks.iter().enumerate() {
                if block.is_conflict() {
                    let tint = if block.resolved {
                        theme.success
                    } else {
                        theme.warning()
                    };
                    let lens_bar = Rect::new(content.x, y, content.width, LENS_HEIGHT);
                    c.fill_rect(lens_bar, tint.with_alpha(0.14));
                    let mut lx = content.x + 8.0;
                    for (label, _) in [
                        ("Current", MergeChoice::Mine),
                        ("Incoming", MergeChoice::Theirs),
                        ("Both", MergeChoice::BothMineFirst),
                        ("Reset", MergeChoice::Unresolved),
                    ] {
                        let w = (label.len() as f32 * 6.8 + 10.0).max(42.0);
                        let r = Rect::new(lx, y + 1.0, w, LENS_HEIGHT - 2.0);
                        c.rounded_rect(r, 3.0, tint.with_alpha(0.24));
                        draw_text_mid(
                            c,
                            font,
                            label,
                            r.x + 5.0,
                            r.center().y,
                            caption_px,
                            theme.text,
                        );
                        lx += w + 4.0;
                    }
                    y += LENS_HEIGHT;
                }

                let lines: Vec<&str> = if block.text.is_empty() {
                    Vec::new()
                } else {
                    block
                        .text
                        .strip_suffix('\n')
                        .unwrap_or(&block.text)
                        .split('\n')
                        .collect()
                };
                let block_h = lines.len().max(1) as f32 * lh;
                if block.is_conflict() {
                    let border_col = if block.resolved {
                        theme.success.with_alpha(0.45)
                    } else if idx == self.selected_block {
                        theme.warning()
                    } else {
                        theme.warning().with_alpha(0.6)
                    };
                    c.stroke_rect(
                        Rect::new(content.x + 2.0, y, (content.width - 4.0).max(0.0), block_h),
                        2.0,
                        1.0,
                        border_col,
                    );
                }
                for (li, line) in lines.iter().enumerate() {
                    c.text(
                        font,
                        line,
                        Vec2::new(content.x + 8.0, y + li as f32 * lh),
                        body_px,
                        theme.text,
                    );
                }
                y += lines.len().max(1) as f32 * lh;
            }
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_readonly_pane(
    canvas: &mut Canvas,
    font: &Font,
    theme: &Theme,
    pane: Rect,
    title: &str,
    text: &str,
    scroll: f32,
    body_px: f32,
    caption_px: f32,
) {
    canvas.fill_rect(pane, theme.surface.lerp(theme.background, 0.4));
    canvas.stroke_rect(pane, 0.0, 1.0, theme.border);
    let title_bar = Rect::new(pane.x, pane.y, pane.width, PANE_LABEL_HEIGHT);
    canvas.fill_rect(title_bar, theme.surface);
    draw_text_mid(
        canvas,
        font,
        title,
        title_bar.x + 8.0,
        title_bar.center().y,
        caption_px,
        theme.muted,
    );
    let content = Rect::new(
        pane.x + 1.0,
        pane.y + PANE_LABEL_HEIGHT,
        (pane.width - 2.0).max(0.0),
        (pane.height - PANE_LABEL_HEIGHT - 1.0).max(0.0),
    );
    let lh = font.line_height(body_px).max(16.0);
    canvas.clipped(content, |c| {
        let mut y = content.y + 4.0 - scroll;
        for line in text.lines() {
            if y + lh >= content.y && y <= content.bottom() {
                c.text(
                    font,
                    line,
                    Vec2::new(content.x + 8.0, y),
                    body_px,
                    theme.muted,
                );
            }
            y += lh;
        }
    });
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

fn block_line_count(text: &str) -> usize {
    if text.is_empty() {
        1
    } else {
        text.strip_suffix('\n')
            .unwrap_or(text)
            .split('\n')
            .count()
            .max(1)
    }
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
