//! The merge editor: what both sides made of a file beside each other, and the result, which is written in like any other text.
//!
//! - The texts are code editors, see `merge_panes`. What lies over them, such as the card with the values both sides changed, is in
//!   `merge_over`.
//! - Per conflict one side can be taken, or both in either order, or the lines are written by hand. All of it is one history of
//!   steps to go back. A file without lines, and one that a side deleted, is a question for one of the two.
//! - It never writes files and never runs git: `Ctrl+S` makes an explicit [`MergeSaveRequest`], which the app takes with
//!   [`MergeConflictView::take_save_requests`].

use std::ops::Range;
use std::path::PathBuf;

use glam::Vec2;
use horizon_core::Rect;
use horizon_graphics::Font;
use horizon_input::{Event, InputEvent, Key, MouseButton, Phase};
use horizon_text::{TextDocument, TextEdit};
use horizon_ui::editor::CodeEditor;
use horizon_ui::look::{height, parts, space, text};
use horizon_ui::{Action, ContextMenuEntry, Cursor, EventCtx, Paint, Theme, Widget};

use super::merge::{
    DiskStamp, GitUnmergedFile, LineEnding, MergeBlock, MergeChoice, MergeSaveRequest, MergeSessionData,
    MergeSide, MergeSideName,
};
use super::merge_over::{Over, Question, Spot};
use super::merge_panes::{MergePanes, layout};
use super::status::path_key;

/// The steps that are kept, as many as the text of the result keeps.
const HISTORY_LIMIT: usize = 300;

/// How far the merge of the open file is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MergeStanding {
    /// Which conflict is looked at, from 1, among those that somebody has to decide. `None` for one that Hex put together.
    pub at: Option<usize>,
    /// How many conflicts somebody has to decide or had to, and how many there are with those that Hex put together.
    pub needed: usize,
    pub all: usize,
    /// How many aren't decided.
    pub open: usize,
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
    pointer: Vec2,
    /// What the pointer is at, and the conflict of a side that it is beside.
    lit: Option<Spot>,
    near: Option<usize>,
    /// The conflict whose card was put away.
    without_card: Option<usize>,
    /// How high a row of the card is.
    row: f32,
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
            pointer: Vec2::ZERO,
            lit: None,
            near: None,
            without_card: None,
            row: height::CHIP,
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
        let first = self.blocks.iter().position(|block| block.is_conflict() && !block.resolved);
        self.selected_block = first.or_else(|| self.blocks.iter().position(MergeBlock::is_conflict)).unwrap_or(0);
        self.showing_base = false;
        self.look_away();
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
        self.look_away();
        self.forget_steps();
        self.panes.close();
        self.version = self.panes.result().document().version();
    }

    /// Forgets what the pointer was at and which card was put away, since they are of another text.
    fn look_away(&mut self) {
        self.lit = None;
        self.near = None;
        self.without_card = None;
    }

    /// Whether what both sides began with stands in their place.
    #[must_use]
    pub const fn shows_base(&self) -> bool {
        self.showing_base
    }

    pub fn toggle_base(&mut self) {
        self.showing_base = !self.showing_base;
        self.look_away();
    }

    /// How far the merge is, for the row above the texts.
    #[must_use]
    pub fn standing(&self) -> MergeStanding {
        let needed = || self.blocks.iter().enumerate().filter(|(_, block)| block.needs_somebody());
        MergeStanding {
            at: needed().position(|(at, _)| at == self.selected_block).map(|at| at + 1),
            needed: needed().count(),
            all: self.conflict_count(),
            open: self.unresolved_count(),
        }
    }

    /// What the own side and the other one are called.
    #[must_use]
    pub fn sides(&self) -> Option<&[MergeSideName; 3]> {
        self.session.as_ref().map(|session| &session.sides)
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

    /// The language of the result, its encoding and the end of its lines, as the status bar names them.
    pub(crate) fn format(&self) -> Option<(&'static str, &'static str, &'static str)> {
        let session = self.session.as_ref().filter(|_| self.has_texts())?;
        let ending = match session.model.line_ending {
            LineEnding::Lf => "LF",
            LineEnding::Crlf => "CRLF",
            LineEnding::Cr => "CR",
        };
        Some((self.panes.result().language().name(), session.model.encoding.label(), ending))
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

    /// Whether there is something for the host to take: a request to save, or why there is none.
    #[must_use]
    pub fn asks_host(&self) -> bool {
        !self.save_requests.is_empty() || self.not_saved.is_some()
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
        self.choose_where(block_idx..block_idx + 1, choice, MergeBlock::is_conflict);
        self.selected_block = block_idx;
        self.show_selected();
        self.panes.mark(&self.blocks, self.selected_block);
    }

    /// Resolves the blocks among `places` that `is_meant` with `choice`.
    fn choose_where(&mut self, places: Range<usize>, choice: MergeChoice, is_meant: impl Fn(&MergeBlock) -> bool) {
        self.follow();
        let old = &self.blocks[places.clone()];
        let new = old.iter().map(|block| if is_meant(block) { block.with_choice(choice) } else { block.clone() }).collect();
        self.put(places, new);
    }

    /// Makes the file what it was when the merge was opened, as one step that can be undone.
    pub fn start_over(&mut self) {
        self.follow();
        let Some(session) = self.session.as_ref().filter(|_| self.has_texts()) else { return };
        let new = MergeBlock::from_model(&session.model);
        self.put(0..self.blocks.len(), new);
        self.without_card = None;
        self.caret = self.caret_at();
        self.panes.mark(&self.blocks, self.selected_block);
    }

    /// Puts others in the place of the blocks among `places`, in the text as well.
    fn put(&mut self, places: Range<usize>, new: Vec<MergeBlock>) {
        if self.blocks[places.clone()] == *new {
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

    /// Resolves the currently selected conflict with `choice` (what `Alt+1..4` do). Returns `false` when no conflict is selected.
    pub fn accept_selected(&mut self, choice: MergeChoice) -> bool {
        let idx = self.selected_block;
        if !self.blocks.get(idx).is_some_and(MergeBlock::is_conflict) {
            return false;
        }
        self.accept_block(idx, choice);
        true
    }

    /// Decides every conflict that is still open with `choice`, as one step.
    pub fn accept_open(&mut self, choice: MergeChoice) {
        let is_open = |block: &MergeBlock| block.is_conflict() && !block.resolved;
        let (Some(first), Some(last)) = (self.blocks.iter().position(is_open), self.blocks.iter().rposition(is_open)) else { return };
        self.choose_where(first..last + 1, choice, is_open);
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

    /// What stands around and over the texts in `bounds`.
    fn over<'a>(&'a self, sides: &'a [MergeSideName; 3], bounds: Rect) -> Over<'a> {
        // The card is there for as long as the caret is in the conflict, and out of the way otherwise.
        let looks_at = self.conflict_at(self.caret).filter(|at| *at == self.selected_block);
        Over {
            panes: &self.panes,
            blocks: &self.blocks,
            sides,
            rooms: layout(bounds, self.showing_base),
            selected: self.selected_block,
            card: looks_at.filter(|at| self.without_card != Some(*at)),
            near: self.near,
            row: self.row,
        }
    }

    /// What is at `point` over the texts, see [`Over::at`].
    fn spot_at(&self, bounds: Rect, point: Vec2) -> Option<Option<Spot>> {
        let session = self.session.as_ref()?;
        match Question::of(session, bounds) {
            Some(question) => Some(question.at(point)),
            None => self.over(&session.sides, bounds).at(point),
        }
    }

    /// Takes over where the pointer is. Answers whether that looks different.
    fn point_at(&mut self, bounds: Rect, point: Vec2) -> bool {
        self.pointer = point;
        let near = self.session.as_ref().filter(|_| self.has_texts()).and_then(|session| self.over(&session.sides, bounds).conflict_at(point));
        let was = (std::mem::replace(&mut self.near, near), self.lit);
        self.lit = self.spot_at(bounds, point).flatten();
        was != (self.near, self.lit)
    }

    fn press(&mut self, spot: Spot, ctx: &mut EventCtx) {
        match spot {
            Spot::Take(at, choice) => self.accept_block(at, choice),
            Spot::Look(at) => self.look_at(at),
            Spot::Side(side) => {
                if self.queue_binary_side(side) {
                    ctx.emit(Action::Custom("vcs:merge_save".to_owned()));
                }
            }
        }
    }

    fn look_at(&mut self, at: usize) {
        if self.blocks.get(at).is_some_and(MergeBlock::is_conflict) {
            self.selected_block = at;
            self.without_card = None;
            self.show_selected();
            self.panes.mark(&self.blocks, at);
        }
    }

    /// Where a place in the result is on the screen.
    #[cfg(test)]
    pub(crate) fn place_on_screen(&self, bounds: Rect, font: &Font, at: horizon_text::TextPosition) -> Option<Vec2> {
        use super::merge_panes::{Pane, below_title};
        let rooms = layout(bounds, self.showing_base);
        let (_, room) = rooms.into_iter().find(|(pane, _)| *pane == Pane::Result)?;
        self.panes.result().position_screen_pos(below_title(room), font, at)
    }

    /// Whether the file has lines that can be merged.
    #[must_use]
    pub fn has_texts(&self) -> bool {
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
        } else if key == Key::Escape && self.puts_card_away() {
            self.without_card = Some(self.selected_block);
        } else {
            return false;
        }
        ctx.redraw();
        ctx.consume();
        true
    }

    /// Escape ends a search, a selection or further carets in the text first.
    fn puts_card_away(&self) -> bool {
        let code = self.panes.holder();
        let is_busy = code.is_find_open() || code.document().has_selection() || code.document().has_extra_carets();
        let is_open = self.blocks.get(self.selected_block).is_some_and(|block| block.is_conflict() && !block.resolved);
        is_open && !is_busy && self.without_card != Some(self.selected_block)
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
        self.row = theme.rows().list;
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
        match self.spot_at(bounds, point) {
            Some(Some(_)) => Some(Cursor::Pointer),
            Some(None) => None,
            None if self.has_texts() => self.panes.cursor(bounds, self.showing_base, point),
            None => None,
        }
    }

    fn tooltip_at(&self, bounds: Rect, point: Vec2) -> Option<String> {
        if let Some(spot) = self.spot_at(bounds, point) {
            return spot.zip(self.sides()).and_then(|(spot, sides)| spot.tip(sides));
        }
        if !self.has_texts() {
            return None;
        }
        let (code, room) = self.panes.text_at(bounds, self.showing_base, point)?;
        code.tooltip_at(room, point)
    }

    fn context_menu_at(&self, bounds: Rect, point: Vec2) -> Vec<ContextMenuEntry> {
        if !self.has_texts() || self.spot_at(bounds, point).is_some() {
            return Vec::new();
        }
        self.panes.menu(bounds, self.showing_base, point)
    }

    fn on_context_menu_action(&mut self, id: &str, ctx: &mut EventCtx) -> bool {
        let done = self.has_texts() && self.panes.menu_action(ctx.bounds, self.showing_base, id, ctx);
        self.follow();
        done
    }

    fn tick(&mut self, ctx: &mut EventCtx, dt: f32) {
        if self.has_texts() {
            self.panes.tick(ctx.bounds, self.showing_base, ctx, dt);
            self.follow();
        }
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        if self.session.is_none() {
            return;
        }
        let bounds = ctx.bounds;
        let moved = match &event.event {
            InputEvent::Pointer(pointer) if pointer.phase == Phase::Move => Some(pointer.position),
            InputEvent::MouseMotion(point) => Some(*point),
            _ => None,
        };
        if let Some(point) = moved
            && self.point_at(bounds, point)
        {
            ctx.redraw();
        }
        match &event.event {
            InputEvent::Pointer(pointer) if pointer.phase == Phase::Down => {
                // Nothing under a button or the card hears of the press.
                if let Some(spot) = self.spot_at(bounds, pointer.position) {
                    ctx.focus();
                    if let Some(spot) = spot.filter(|_| pointer.button == MouseButton::Left) {
                        self.press(spot, ctx);
                        self.point_at(bounds, pointer.position);
                    }
                    ctx.redraw();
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
        self.panes.keep_holder(bounds, self.showing_base);
        self.panes.event(bounds, self.showing_base, ctx, event);
        self.follow();
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        self.paint_between(ctx, 1.0);
    }

    fn paint_between(&self, ctx: &mut Paint<'_>, fraction: f32) {
        if ctx.bounds.is_empty() {
            return;
        }
        let over = self.lit.filter(|_| ctx.hovered);
        let Some(session) = &self.session else {
            // Only seen while the tab is on its way out.
            let theme = ctx.theme;
            ctx.canvas.fill_rect(ctx.bounds, theme.background);
            let row = Rect::new(ctx.bounds.x + space::EDGE, ctx.bounds.y, (ctx.bounds.width - 2.0 * space::EDGE).max(0.0), height::HEAD);
            parts::word(ctx.canvas, &Font::ui(), row, "No merge is open", text::NAME, theme.quiet());
            return;
        };
        if let Some(question) = Question::of(session, ctx.bounds) {
            question.paint(ctx, over);
            return;
        }
        self.panes.paint(ctx.bounds, self.showing_base, ctx, fraction);
        // Where the lines are is known once the texts are painted.
        self.over(&session.sides, ctx.bounds).paint(ctx, over);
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
    /// Where nobody has decided yet, the own lines stand.
    const START: &str = "a\nb1\nb2\nc\nmine\ne\nnew here\nf\n";

    fn session() -> MergeSessionData {
        session_of(BASE, MINE, THEIRS)
    }

    fn session_of(base: &str, mine: &str, theirs: &str) -> MergeSessionData {
        MergeSessionData {
            repo: None,
            path: PathBuf::from("a.rs"),
            title: "a.rs".to_owned(),
            sides: [("main", "yours"), ("gate", "theirs"), ("Before", "")].map(|(name, says)| MergeSideName::new(name, says)),
            model: MergeModel::from_three_bytes(
                base.as_bytes(),
                mine.as_bytes(),
                theirs.as_bytes(),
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
        assert_eq!(view.result_text(), START.replace("\nmine", "\nxymine"));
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

        view.step_conflict(1);
        write(&mut view, |text| text.insert("one\n"));
        assert_eq!(view.result_text(), "a!\nb1\nb2\nc\nxymine\ne\none\nnew here\nf\n");
        assert_eq!(view.unresolved_count(), 0);
    }

    #[test]
    fn a_conflict_without_a_line_gets_what_is_typed_where_it_stands() {
        let mut view = MergeConflictView::new();
        // The own side took the line out that the other one changed.
        view.set_session(session_of("a\nb\nc\n", "a\nc\n", "a\nchanged\nc\n"));
        assert_eq!((view.result_text().as_str(), view.unresolved_count()), ("a\nc\n", 1));
        assert!(view.blocks[view.selected_block].text.is_empty());
        write(&mut view, |text| text.insert("one\n"));
        assert_eq!((view.result_text().as_str(), view.unresolved_count()), ("a\none\nc\n", 0));
        assert!(view.undo());
        assert!(view.accept_selected(MergeChoice::Mine), "that it stays out can be decided too");
        assert_eq!((view.result_text().as_str(), view.unresolved_count()), ("a\nc\n", 0));
        assert!(view.undo() && view.accept_selected(MergeChoice::Theirs));
        assert_eq!(view.result_text(), "a\nchanged\nc\n");
    }

    #[test]
    fn a_choice_is_a_step_like_a_word_that_was_typed() {
        let mut view = view();
        let with = |lines: &str| START.replace("mine\n", lines);
        write(&mut view, |text| text.type_char('x'));
        for (choice, lines) in [
            (MergeChoice::Theirs, "theirs\ntoo\n"),
            (MergeChoice::BothMineFirst, "mine\ntheirs\ntoo\n"),
            (MergeChoice::Mine, "mine\n"),
        ] {
            assert!(view.accept_selected(choice));
            assert_eq!(view.result_text(), with(lines));
        }
        for (lines, column) in [("mine\ntheirs\ntoo\n", 0), ("theirs\ntoo\n", 0), ("xmine\n", 1), ("mine\n", 0)] {
            assert!(view.undo());
            assert_eq!(view.result_text(), with(lines));
            // The caret is where it was before that step, behind the letter that was typed.
            assert_eq!(view.panes.result().document().caret(), TextPosition::new(4, column), "{lines}");
        }
        assert_eq!(view.unresolved_count(), 2);
        assert!(view.redo() && view.redo());
        assert_eq!(view.result_text(), with("theirs\ntoo\n"));

        // What is decided stays when a side is taken for the rest.
        view.accept_open(MergeChoice::Mine);
        assert_eq!((view.result_text(), view.unresolved_count()), (with("theirs\ntoo\n"), 0));
        assert!(!view.can_redo());
        while view.undo() {}
        view.accept_open(MergeChoice::Theirs);
        assert_eq!((view.result_text().as_str(), view.unresolved_count()), ("a\nb1\nb2\nc\ntheirs\ntoo\ne\nnew there\nf\n", 0));
        assert!(view.undo(), "both came and went in one step");
        assert_eq!((view.result_text().as_str(), view.unresolved_count()), (START, 2));

        view.accept_selected(MergeChoice::Theirs);
        write(&mut view, |text| text.type_char('x'));
        let decided = view.result_text();
        view.start_over();
        assert_eq!((view.result_text().as_str(), view.unresolved_count()), (START, 2));
        assert!(view.undo(), "starting over is a step too");
        assert_eq!((view.result_text(), view.unresolved_count()), (decided, 1));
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
        assert_eq!(marked(&view, Pane::Result), ["mine", "new here"], "the own lines stand there for now");
        assert_eq!(marked(&view, Pane::Base), ["d"]);
        assert!(view.accept_selected(MergeChoice::Theirs));
        assert_eq!(marked(&view, Pane::Result), ["theirs too", "new here"]);
        assert!(view.panes.result().language() == horizon_syntax::Language::Rust);
    }

    const BOUNDS: Rect = Rect::new(0.0, 0.0, 1500.0, 900.0);

    /// The editor in a window.
    struct Shown {
        ui: horizon_ui::Ui,
        id: horizon_ui::WidgetId,
        input: horizon_input::InputState,
    }

    impl Shown {
        fn new(session: MergeSessionData) -> Self {
            let mut ui = horizon_ui::Ui::new();
            let id = ui.add(MergeConflictView::new());
            ui.style_mut(id).unwrap().size = BOUNDS.size();
            ui.set_focus(Some(id));
            let mut shown = Self { ui, id, input: horizon_input::InputState::default() };
            shown.view().set_session(session);
            shown.frame();
            shown.frame();
            shown
        }

        fn view(&mut self) -> &mut MergeConflictView {
            self.ui.get_mut(self.id).unwrap()
        }

        fn frame(&mut self) {
            self.ui.update(&self.input, BOUNDS, 0.016);
            self.input.end_frame();
            self.ui.draw(&mut horizon_graphics::Canvas::new(), 1.0);
        }

        fn look<R>(&mut self, look: impl FnOnce(&Over<'_>, &Theme) -> R) -> R {
            let theme = self.ui.theme;
            let view = self.view();
            let sides = view.session.as_ref().expect("a merge").sides.clone();
            look(&view.over(&sides, BOUNDS), &theme)
        }

        fn spots(&mut self) -> Vec<Spot> {
            self.look(|over, _| over.spots().into_iter().map(|(spot, _)| spot).collect())
        }

        fn said(&mut self) -> Vec<String> {
            self.look(|over, _| (0..over.blocks.len()).filter(|&at| over.blocks[at].is_conflict()).map(|at| over.said(at)).collect())
        }

        fn heads(&mut self) -> [String; 2] {
            self.look(|over, theme| over.heads(theme))
        }

        fn press(&mut self, spot: Spot) {
            let spots = self.look(|over, _| over.spots());
            let (_, place) = spots.iter().find(|(there, _)| *there == spot).unwrap_or_else(|| panic!("{spot:?} in {spots:?}"));
            for down in [true, false] {
                self.input.push(InputEvent::mouse(MouseButton::Left, down, place.center()));
                self.frame();
            }
        }

        fn key(&mut self, key: Key) {
            self.input.push(InputEvent::key(key, true));
            self.input.push(InputEvent::key(key, false));
            self.frame();
        }
    }

    #[test]
    fn values_that_only_one_side_changed_are_merged_and_the_rest_is_asked_for() {
        const BEFORE: &str = "f(depth: 2, time: 2);\nbetween\nweather.change(clouds: 0.7, wind: 0.5, time: 6);\nend\n";
        const OWN: &str = "f(depth: 2, time: 3);\nbetween\nweather.change(clouds: 0.9, wind: 0.8, time: 6);\nend\n";
        const OTHER: &str = "f(depth: 3, time: 2);\nbetween\nweather.change(clouds: 0.4, wind: 0.5, time: 10);\nend\n";
        let mut shown = Shown::new(session_of(BEFORE, OWN, OTHER));
        let result = OWN.replace("depth: 2", "depth: 3");
        assert_eq!(shown.view().result_text(), result);
        assert_eq!(shown.view().standing(), MergeStanding { at: Some(1), needed: 1, all: 2, open: 1 });
        assert!(!shown.view().has_unsaved_changes(), "nobody has done anything yet");
        assert_eq!(shown.heads(), ["Both sides changed weather.change in line 3", "1 merged by itself  \u{b7}  1 needs you"]);
        assert_eq!(shown.said(), ["depth from gate, time from main", "not decided yet, main stands here for now"]);
        let take = |choice| Spot::Take(2, choice);
        let (mine, theirs, both) = (take(MergeChoice::Mine), take(MergeChoice::Theirs), take(MergeChoice::BothMineFirst));
        assert_eq!(shown.spots(), [mine, theirs, both, mine, theirs], "three on the card, and one over each side");

        // Escape puts the card away, and a side can still be taken above.
        shown.key(Key::Escape);
        assert_eq!(shown.spots(), [mine, theirs]);
        shown.press(theirs);
        assert_eq!(shown.view().result_text(), OTHER.replace("time: 2", "time: 3"));
        assert_eq!(shown.said()[1], "from gate");
        assert_eq!(shown.heads(), ["", "1 merged by itself  \u{b7}  all decided"]);
        assert_eq!(shown.spots(), [mine], "the other one can still be had");
        assert!(shown.view().undo());
        shown.frame();
        shown.press(mine);
        assert_eq!((shown.view().result_text(), shown.view().unresolved_count()), (result, 0));

        // What Hex put together can be taken apart again.
        shown.view().step_conflict(1);
        shown.frame();
        assert_eq!(shown.view().standing().at, None);
        shown.press(Spot::Take(0, MergeChoice::Mine));
        assert_eq!((shown.view().result_text().as_str(), shown.said()[0].as_str()), (OWN, "from main"));
    }

    #[test]
    fn a_line_that_one_side_took_out_has_a_row_to_press() {
        let mut shown = Shown::new(session_of("a\nb\nc\nd\n", "a\nc\nd\n", "a\nchanged\nc\nd\n"));
        assert_eq!(shown.said(), ["not decided yet, main has nothing here"]);
        assert_eq!(shown.heads()[0], "main took out what gate changed before line 2");
        write(shown.view(), |text| text.move_to(TextPosition::new(2, 0), false));
        shown.frame();
        let look = Spot::Look(1);
        assert_eq!(shown.spots(), [Spot::Take(1, MergeChoice::Mine), Spot::Take(1, MergeChoice::Theirs), look], "the caret is elsewhere");
        shown.press(look);
        assert_eq!(shown.spots().len(), 6, "the card is there again: {:?}", shown.spots());
        shown.press(Spot::Take(1, MergeChoice::Mine));
        assert_eq!(shown.said(), ["taken out, as in main"]);
    }

    #[test]
    fn a_file_without_lines_is_a_question() {
        let mut session = session();
        session.model = MergeModel::binary(vec![0], vec![0, 1], vec![0, 1, 2]);
        let mut shown = Shown::new(session);
        for (deleted, side, bytes) in [
            ([false, false], MergeSide::Mine, vec![0, 1]),
            ([false, false], MergeSide::Theirs, vec![0, 1, 2]),
            ([true, false], MergeSide::Mine, vec![0, 1]),
            ([true, false], MergeSide::Theirs, vec![0, 1, 2]),
        ] {
            let session = shown.view().session.as_mut().expect("a merge");
            [session.mine_deleted, session.theirs_deleted] = deleted;
            shown.frame();
            let question = shown.view().session.as_ref().and_then(|session| Question::of(session, BOUNDS)).expect("a question");
            let at = question.button(side).center();
            for down in [true, false] {
                shown.input.push(InputEvent::mouse(MouseButton::Left, down, at));
                shown.frame();
            }
            let saved = shown.view().take_save_requests();
            assert_eq!(saved.len(), 1);
            assert_eq!((saved[0].delete_file, &saved[0].bytes), (deleted[0] && side == MergeSide::Mine, &bytes));
        }
    }
}
