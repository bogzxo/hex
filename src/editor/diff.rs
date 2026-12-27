//! Two versions of a file, beside each other or as one text.
//!
//! What stands on the screen are ordinary editors. The lines that only one side has are blank rows in the other, so that whatever
//! is the same in both is level, and long stretches of it can be folded away.

mod compared;
mod meaning;
mod view;

#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};

use glam::Vec2;
use horizon_core::Color;
use horizon_text::TextPosition;
use horizon_ui::Theme;
use horizon_ui::editor::{BlankRows, CodeEditor, LineHighlight, RangeHighlight};

pub(crate) use self::compared::{WordMark, changed_words};
use self::compared::{Compared, Same, lines_of, new_of, old_of, with_lines};
use self::meaning::Meaning;
use super::{EditorViewConfig, apply_view_config};
use crate::vcs::diff::{DiffHunk, DiffText};
use crate::vcs::hidl_structural::SemanticChange;

/// Whose the blank rows of an editor are: those that keep the sides level, and the one that stands for lines that are folded away.
const LEVEL: &str = "level";
const HIDDEN: &str = "unchanged";

/// Display mode for a diff tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum DiffMode {
    Unified,
    #[default]
    SideBySide,
}

/// How comparisons are shown. The user's choice, and the same for all of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DiffLook {
    pub unified: bool,
    /// Lines with other whitespace at their start or end are the same.
    pub ignore_space: bool,
    /// Long stretches without a change are folded.
    pub hide_unchanged: bool,
}

/// What two texts a diff tab compares.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum DiffKind {
    /// Working copy vs staged index (editable right pane).
    #[default]
    Changes,
    /// Staged index vs `HEAD` (read-only).
    Staged,
    /// In-memory buffer vs file on disk (editable right pane).
    Saved,
    /// Arbitrary comparison between two texts (read-only).
    Compare,
}

/// What can be done with a single change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeAction {
    Stage,
    Unstage,
    Revert,
}

impl DiffKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Changes => "changes",
            Self::Staged => "staged",
            Self::Saved => "saved",
            Self::Compare => "compare",
        }
    }

    pub const fn is_editable(self) -> bool {
        matches!(self, Self::Changes | Self::Saved)
    }

    /// The word behind the name of the file in its tab.
    pub const fn note(self) -> &'static str {
        match self {
            Self::Changes => "changes",
            Self::Staged => "staged",
            Self::Saved => "not saved",
            Self::Compare => "",
        }
    }

    /// What the sides are as long as nobody knows more about them.
    fn sides(self, title: &str) -> [DiffSide; 2] {
        let says = match self {
            Self::Changes => ["as it was staged or committed last", "in the folder"],
            Self::Staged => ["the last commit", "staged"],
            Self::Saved => ["saved in the folder", "not saved yet"],
            Self::Compare => {
                let (one, other) = title.split_once(" \u{2194} ").unwrap_or(("Before", "Now"));
                return [one, other].map(|name| DiffSide { name: name.to_owned(), says: String::new() });
            }
        };
        [DiffSide::new("Before", says[0]), DiffSide::new("Now", says[1])]
    }

    const fn actions(self) -> &'static [ChangeAction] {
        match self {
            Self::Changes => &[ChangeAction::Stage, ChangeAction::Revert],
            Self::Staged => &[ChangeAction::Unstage],
            Self::Saved => &[ChangeAction::Revert],
            Self::Compare => &[],
        }
    }
}

/// What stands above one side of a comparison.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DiffSide {
    pub name: String,
    /// What it is, in quiet words.
    pub says: String,
}

impl DiffSide {
    pub fn new(name: impl Into<String>, says: impl Into<String>) -> Self {
        Self { name: name.into(), says: says.into() }
    }
}

/// Where [`SideBySideDiff::step_change`] went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeStep {
    /// To the change with this index (0-based, in the order of the hunks).
    Moved(usize),
    /// There is no change further that way: "that's the last change" / "that's the first change".
    AtEnd,
}

/// What a comparison wants from its host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiffViewAction {
    /// The user wants to see it, and every other one, like this.
    Look(DiffLook),
    /// A change was staged or unstaged: `text` is what the staged version is to be instead of `was`. `whole` when nothing is left of
    /// the file's changes on this side, so that a new file or a deleted one can be staged as such.
    Stage { was: String, text: String, whole: bool },
}

/// The colors behind changed lines, behind the words in them that changed, and of the numbers of those lines.
#[derive(Clone, Copy, PartialEq)]
struct Colors {
    added: Color,
    removed: Color,
    added_words: Color,
    removed_words: Color,
    added_number: Color,
    removed_number: Color,
}

impl Colors {
    /// A light page needs about twice as much of a color as a dark one before a line stands out from the white.
    fn of(theme: &Theme) -> Self {
        let (line, words) = if theme.is_dark() { (0.11, 0.30) } else { (0.20, 0.34) };
        Self {
            added: theme.success.with_alpha(line),
            removed: theme.danger.with_alpha(line),
            added_words: theme.success.with_alpha(words),
            removed_words: theme.danger.with_alpha(words),
            added_number: theme.go(),
            removed_number: theme.wrong(),
        }
    }
}

/// The two versions with what is different between them.
pub struct SideBySideDiff {
    pub path: PathBuf,
    pub title: String,
    pub kind: DiffKind,
    look: DiffLook,
    before_text: String,
    /// The right side as it was saved last.
    after_text: String,
    compared: Compared,
    /// Both versions as one text, made when it is on screen.
    unified: Option<DiffText>,
    /// Nothing is different but the whitespace that isn't looked at.
    only_space: bool,
    /// The stretches that are folded away now.
    hidden: Vec<Same>,
    /// The change that the caret is at, or that was gone to last.
    current: usize,
    focus_right: bool,
    drag_pane: Option<bool>,
    live_version: u64,
    /// How far each side was scrolled, and the line of the caret, when they were looked at last.
    scrolled: [Vec2; 2],
    caret_line: usize,
    left_editor: CodeEditor,
    right_editor: CodeEditor,
    unified_editor: CodeEditor,
    meaning: Meaning,
    actions: Vec<DiffViewAction>,
    /// What the right side shows can't be written back.
    not_text: bool,
    colors: Colors,
    pointer: Vec2,
    /// The change that the pointer is at.
    over: Option<usize>,
    sides: [DiffSide; 2],
}

fn show_change_lines(editor: &mut CodeEditor, lines: Vec<LineHighlight>, words: Vec<RangeHighlight>) {
    editor.set_line_highlights(lines);
    editor.set_range_highlights(words);
}

fn word(mark: &WordMark, line: usize, color: Color) -> RangeHighlight {
    RangeHighlight { line, column: mark.column, length: mark.length, color }
}

impl SideBySideDiff {
    /// Builds a diff viewer for real `before` and `after` source contents.
    pub fn new(
        path: impl Into<PathBuf>,
        title: impl Into<String>,
        kind: DiffKind,
        before: impl Into<String>,
        after: impl Into<String>,
    ) -> Self {
        let path = path.into();
        let (before_text, after_text) = (before.into(), after.into());
        let path_str = path.to_string_lossy().into_owned();
        let editor = |text: &str, read_only: bool| {
            let mut editor = CodeEditor::new(text);
            // Both sides stay level while one of them is searched.
            editor.set_find_over_text(true);
            editor.read_only = read_only;
            editor.check_syntax = false;
            // A fold on one side would have to be one on the other, where the lines may be others.
            editor.set_folding(false);
            editor.set_file_path(&path_str);
            editor
        };
        let right_editor = editor(&after_text, !kind.is_editable());
        let title = title.into();
        let mut diff = Self {
            sides: kind.sides(&title),
            title,
            kind,
            look: DiffLook::default(),
            compared: Compared::default(),
            unified: None,
            only_space: false,
            hidden: Vec::new(),
            current: 0,
            focus_right: true,
            drag_pane: None,
            live_version: right_editor.document().version(),
            scrolled: [Vec2::ZERO; 2],
            caret_line: 0,
            left_editor: editor(&before_text, true),
            right_editor,
            unified_editor: editor("", true),
            meaning: Meaning::wanted(),
            actions: Vec::new(),
            not_text: false,
            colors: Colors::of(&Theme::default()),
            pointer: Vec2::new(-1.0, -1.0),
            over: None,
            path,
            before_text,
            after_text,
        };
        diff.set_view(&EditorViewConfig::default(), 1.0);
        let after = diff.after_text.clone();
        diff.compare(&after);
        // What changes later on may be the first thing that has a meaning. It stays with the lines then.
        diff.meaning.on = !diff.meaning.changes.is_empty();
        diff
    }

    /// The file isn't text that Hex can write back, so the right side is only shown.
    pub(super) fn lock_right(&mut self) {
        self.not_text = true;
        self.right_editor.read_only = true;
    }

    /// The look of the editors, with what only suits a text by itself left out.
    pub(super) fn set_view(&mut self, config: &EditorViewConfig, zoom: f32) {
        for editor in [&mut self.left_editor, &mut self.right_editor, &mut self.unified_editor] {
            apply_view_config(editor, config, zoom);
            editor.set_minimap(false);
            editor.line_numbers = true;
            editor.sticky_scroll = false;
            editor.problem_text = false;
        }
        for editor in [&mut self.left_editor, &mut self.right_editor] {
            // A line that takes more rows on one side than on the other would put the rest out of step.
            editor.set_word_wrap(false);
        }
        self.set_look(config.diff);
    }

    pub fn look(&self) -> DiffLook {
        self.look
    }

    pub fn set_look(&mut self, look: DiffLook) {
        let was = std::mem::replace(&mut self.look, look);
        if was == look {
            return;
        }
        if was.ignore_space != look.ignore_space {
            let live = self.right_editor.document().text();
            self.compare(&live);
        }
        if (was.ignore_space, was.hide_unchanged) != (look.ignore_space, look.hide_unchanged) {
            self.hidden = if look.hide_unchanged { self.compared.same() } else { Vec::new() };
        }
        if was.unified != look.unified {
            self.unified = None;
        }
        self.show_unified();
        self.mark();
        self.fold();
    }

    /// Asks the host for another look, which it remembers and gives to every comparison.
    fn want_look(&mut self, look: DiffLook) {
        self.meaning.on = false;
        if look != self.look {
            self.set_look(look);
            self.actions.push(DiffViewAction::Look(look));
        }
    }

    pub fn mode(&self) -> DiffMode {
        if self.look.unified { DiffMode::Unified } else { DiffMode::SideBySide }
    }

    pub fn set_mode(&mut self, mode: DiffMode) {
        self.want_look(DiffLook { unified: mode == DiffMode::Unified, ..self.look });
    }

    pub fn toggle_mode(&mut self) -> DiffMode {
        let next = match self.mode() {
            DiffMode::Unified => DiffMode::SideBySide,
            DiffMode::SideBySide => DiffMode::Unified,
        };
        self.set_mode(next);
        next
    }

    /// Whether lines with other whitespace at their ends count as the same from now on.
    pub fn toggle_ignore_space(&mut self) -> bool {
        self.want_look(DiffLook { ignore_space: !self.look.ignore_space, ..self.look });
        self.look.ignore_space
    }

    /// Whether long stretches without a change are folded from now on.
    pub fn toggle_hide_unchanged(&mut self) -> bool {
        self.want_look(DiffLook { hide_unchanged: !self.look.hide_unchanged, ..self.look });
        self.look.hide_unchanged
    }

    /// The properties that differ, for `.prefab.hor`, `.scene.hor` and `.layout.hor` files.
    pub fn semantic_changes(&self) -> &[SemanticChange] {
        &self.meaning.changes
    }

    pub fn showing_meaning(&self) -> bool {
        self.meaning.shows()
    }

    /// Goes between the meaning view and the lines. `false` when the file has no meaning view.
    pub fn toggle_meaning(&mut self) -> bool {
        if self.meaning.changes.is_empty() {
            return false;
        }
        self.meaning.on = !self.meaning.on;
        true
    }

    pub fn before_text(&self) -> &str {
        &self.before_text
    }

    pub fn after_text(&self) -> &str {
        &self.after_text
    }

    pub fn is_editable(&self) -> bool {
        self.kind.is_editable() && !self.not_text
    }

    pub fn is_right_dirty(&self) -> bool {
        self.is_editable() && !self.right_editor.document().text_equals(&self.after_text)
    }

    pub fn sides(&self) -> &[DiffSide; 2] {
        &self.sides
    }

    /// What stands above the two sides from now on.
    pub fn set_sides(&mut self, sides: [DiffSide; 2]) {
        self.sides = sides;
    }

    pub fn hunks(&self) -> &[DiffHunk] {
        &self.compared.hunks
    }

    /// Which of the changes it is at.
    pub fn summary(&self) -> String {
        match self.compared.hunks.len() {
            0 if self.only_space => "only whitespace changed".to_owned(),
            0 => "no changes".to_owned(),
            count => format!("change {} of {count}", self.current.min(count - 1) + 1),
        }
    }

    pub fn left_editor(&self) -> &CodeEditor {
        &self.left_editor
    }

    pub fn right_editor(&self) -> &CodeEditor {
        &self.right_editor
    }

    pub fn right_editor_mut(&mut self) -> &mut CodeEditor {
        &mut self.right_editor
    }

    pub fn wants_something(&self) -> bool {
        !self.actions.is_empty()
    }

    pub fn take_actions(&mut self) -> Vec<DiffViewAction> {
        std::mem::take(&mut self.actions)
    }

    /// Compares again with the right side as it is now. What was saved last stays the same, so unsaved edits do too.
    pub fn sync_from_right_editor(&mut self) {
        self.live_version = self.right_editor.document().version();
        let live = self.right_editor.document().text();
        self.compare(&live);
        // The lines of the left side are where they were. A stretch that the caret came into opens.
        let caret = self.right_editor.caret_position().line;
        self.keep_hidden(false);
        self.hidden.retain(|same| !(same.new + 1..=same.new + same.lines).contains(&caret));
        self.fold();
    }

    /// The file was read again. What was typed on the right goes, and one step of undo brings it back.
    pub(super) fn take_file(&mut self, text: &str) {
        if self.kind == DiffKind::Saved {
            self.before_text = text.to_owned();
            self.left_editor.document_mut().replace(text);
        }
        self.right_editor.document_mut().replace(text);
        self.sync_from_right_editor();
        self.mark_saved();
    }

    /// The versions that Git has were read again, after something was staged or committed. The right one comes with it when it
    /// is one of Git's too. Whether anything is different from before.
    pub fn take_versions(&mut self, before: &str, after: Option<&str>) -> bool {
        let after = after.filter(|after| **after != self.after_text);
        if before == self.before_text && after.is_none() {
            return false;
        }
        if before != self.before_text {
            self.before_text = before.to_owned();
            self.left_editor.document_mut().replace(before);
        }
        if let Some(after) = after {
            self.right_editor.document_mut().replace(after);
            self.after_text = after.to_owned();
        }
        self.live_version = self.right_editor.document().version();
        let live = self.right_editor.document().text();
        self.compare(&live);
        if after.is_none() {
            self.keep_hidden(true);
        } else if self.look.hide_unchanged {
            self.hidden = self.compared.same();
        } else {
            self.hidden.clear();
        }
        self.fold();
        true
    }

    /// Marks the current right-side text as the saved baseline (`after_text`).
    pub fn mark_saved(&mut self) {
        self.after_text = self.right_editor.document().text();
    }

    fn compare(&mut self, after: &str) {
        self.compared = Compared::new(&self.before_text, after, self.look.ignore_space);
        self.only_space =
            self.look.ignore_space && self.compared.hunks.is_empty() && lines_of(&self.before_text) != lines_of(after);
        self.current = self.current.min(self.compared.hunks.len().saturating_sub(1));
        self.over = None;
        let [old, new] = self.compared.blanks();
        self.left_editor.set_blank_rows(LEVEL, &old);
        self.right_editor.set_blank_rows(LEVEL, &new);
        self.unified = None;
        self.show_unified();
        self.mark();
        self.meaning.read(&self.path, &self.before_text, after);
    }

    /// Wears the colors of a theme that may be another one than when it was seen last.
    pub(crate) fn take_colors(&mut self, theme: &Theme) {
        let colors = Colors::of(theme);
        if self.colors != colors {
            self.colors = colors;
            self.mark();
        }
    }

    fn show_unified(&mut self) {
        if !self.look.unified || self.unified.is_some() {
            return;
        }
        let live = self.right_editor.document().text();
        let text = DiffText::with_hunks(&self.before_text, &live, &self.compared.hunks);
        let editor = &mut self.unified_editor;
        if !editor.document().text_equals(&text.text) {
            let scroll = editor.scroll_offset();
            editor.document_mut().replace(&text.text);
            editor.set_scroll_offset(scroll);
        }
        editor.set_diff_line_numbers(Some(text.numbers()));
        self.unified = Some(text);
    }

    /// Colors what changed.
    fn mark(&mut self) {
        let Colors { added, removed, added_words, removed_words, added_number, removed_number } = self.colors;
        let Compared { hunks, old_words, new_words, .. } = &self.compared;
        let run = |lines: std::ops::Range<usize>, color, number| {
            (!lines.is_empty()).then(|| LineHighlight { line: lines.start, count: lines.len(), color, number: Some(number) })
        };
        show_change_lines(
            &mut self.left_editor,
            hunks.iter().filter_map(|hunk| run(old_of(hunk), removed, removed_number)).collect(),
            old_words.iter().map(|mark| word(mark, mark.line, removed_words)).collect(),
        );
        show_change_lines(
            &mut self.right_editor,
            hunks.iter().filter_map(|hunk| run(new_of(hunk), added, added_number)).collect(),
            new_words.iter().map(|mark| word(mark, mark.line, added_words)).collect(),
        );
        let Some(text) = &self.unified else { return };
        let runs = text.runs.iter().map(|run| LineHighlight {
            line: run.line,
            count: run.count,
            color: if run.added { added } else { removed },
            number: Some(if run.added { added_number } else { removed_number }),
        });
        // Where in the one text a line of a change is: first come the old lines, and then the new ones.
        let place = |mark: &WordMark, right: bool| {
            let of = if right { new_of } else { old_of };
            let at = hunks.partition_point(|hunk| of(hunk).end <= mark.line);
            let before = if right { hunks[at].old_count } else { 0 };
            text.changes[at] + before + mark.line - of(&hunks[at]).start
        };
        let mut words: Vec<RangeHighlight> =
            old_words.iter().map(|mark| word(mark, place(mark, false), removed_words)).collect();
        words.extend(new_words.iter().map(|mark| word(mark, place(mark, true), added_words)));
        show_change_lines(&mut self.unified_editor, runs.collect(), words);
    }

    /// Drops the folded stretches that something changed in, and finds the others in the side that has new lines. `by_right` when
    /// the right side is as it was.
    fn keep_hidden(&mut self, by_right: bool) {
        let compared = &self.compared;
        self.hidden.retain_mut(|same| {
            let from = if by_right { same.new } else { same.old };
            let beside = compared.beside(from, by_right).filter(|_| compared.is_same(from, from + same.lines, by_right));
            let Some(beside) = beside else { return false };
            *(if by_right { &mut same.old } else { &mut same.new }) = beside;
            true
        });
    }

    /// The line that a folded stretch begins after, in each of the editors.
    fn header(&self, same: &Same) -> [usize; 3] {
        let unified = self.unified.as_ref().and_then(|text| text.new_lines.get(same.new)).copied();
        [same.old, same.new, unified.unwrap_or(0)]
    }

    fn fold(&mut self) {
        let headers: Vec<[usize; 3]> = self.hidden.iter().map(|same| self.header(same)).collect();
        let unified = self.unified.is_some();
        let editors = [&mut self.left_editor, &mut self.right_editor, &mut self.unified_editor];
        for (pane, editor) in editors.into_iter().enumerate().take(if unified { 3 } else { 2 }) {
            let want: Vec<(usize, usize)> =
                headers.iter().zip(&self.hidden).map(|(at, same)| (at[pane], at[pane] + same.lines)).collect();
            let has = |line: &usize| want.binary_search_by_key(line, |fold| fold.0).is_ok();
            let folded = editor.folded_lines();
            let open: Vec<usize> = folded.iter().copied().filter(|line| !has(line)).collect();
            if !open.is_empty() {
                editor.unfold_lines(&open);
            }
            let missing: Vec<_> = want.iter().copied().filter(|fold| !folded.contains(&fold.0)).collect();
            editor.fold_lines(&missing);
            let rows: Vec<BlankRows> = want.iter().map(|fold| BlankRows { line: fold.0, above: false, rows: 1 }).collect();
            editor.set_blank_rows(HIDDEN, &rows);
        }
    }

    /// What was opened on one side, by the pointer or because the caret went there, is opened on the other.
    fn follow_folds(&mut self) {
        if self.hidden.is_empty() {
            return;
        }
        let folded = [&self.left_editor, &self.right_editor, &self.unified_editor].map(CodeEditor::folded_lines);
        let panes = if self.look.unified { 2..3 } else { 0..2 };
        let headers: Vec<[usize; 3]> = self.hidden.iter().map(|same| self.header(same)).collect();
        let mut stays = headers.iter().map(|at| panes.clone().all(|pane| folded[pane].contains(&at[pane])));
        let before = self.hidden.len();
        self.hidden.retain(|_| stays.next().unwrap_or(false));
        if self.hidden.len() != before {
            self.fold();
        }
    }

    fn open_hidden(&mut self, at: usize) {
        if at < self.hidden.len() {
            self.hidden.remove(at);
            self.fold();
        }
    }

    /// Both sides show the same place, whichever was scrolled.
    fn follow_scroll(&mut self) {
        if self.look.unified {
            return;
        }
        let now = [self.left_editor.scroll_offset(), self.right_editor.scroll_offset()];
        if now == self.scrolled {
            return;
        }
        let moved = [now[0] != self.scrolled[0], now[1] != self.scrolled[1]];
        let leads = usize::from(moved[1] && (self.focus_right || !moved[0]));
        // The other side may have shorter lines and not go as far to the right. That doesn't bring this one back.
        let mut to = now[1 - leads];
        if now[leads].x != self.scrolled[leads].x {
            to.x = now[leads].x;
        }
        if now[leads].y != self.scrolled[leads].y {
            to.y = now[leads].y;
        }
        let other = if leads == 1 { &mut self.left_editor } else { &mut self.right_editor };
        other.set_scroll_offset(to);
        self.scrolled = [self.left_editor.scroll_offset(), self.right_editor.scroll_offset()];
    }

    /// The change that the caret is in, or the last one before it, is the one that is counted.
    fn follow_caret(&mut self) {
        let line = self.focused_caret().line;
        if line == self.caret_line {
            return;
        }
        self.caret_line = line;
        self.current = self.starts().partition_point(|&start| start <= line).saturating_sub(1);
    }

    /// After anything that may have changed or moved one of the editors.
    fn settle(&mut self) {
        if self.right_editor.document().version() != self.live_version {
            self.sync_from_right_editor();
        } else {
            self.follow_folds();
        }
        self.follow_scroll();
        self.follow_caret();
    }

    /// The first line of every change in the editor that has the keyboard.
    fn starts(&self) -> Vec<usize> {
        match &self.unified {
            Some(text) if self.look.unified => text.changes.clone(),
            _ if self.focus_right => self.compared.hunks.iter().map(|hunk| hunk.new_start).collect(),
            _ => self.compared.hunks.iter().map(|hunk| hunk.old_start).collect(),
        }
    }

    /// Navigates to the hunk containing or nearest after 0-based `line`.
    pub fn jump_to_line(&mut self, line: usize) {
        let at = self.compared.hunks.iter().position(|hunk| new_of(hunk).end >= line);
        self.go_to_hunk(at.unwrap_or(0));
    }

    /// On to the next change after the caret, or back to the one before it, in the editor that has the keyboard. Unlike
    /// [`Self::next_hunk`] it does not wrap round: past the last (or first) change it stays put and says [`ChangeStep::AtEnd`].
    pub fn step_change(&mut self, forward: bool) -> ChangeStep {
        let caret = self.focused_caret().line;
        let starts = self.starts();
        let target = if forward {
            starts.iter().position(|&start| start > caret)
        } else {
            starts.iter().rposition(|&start| start < caret)
        };
        match target {
            Some(index) => {
                self.go_to_hunk(index);
                ChangeStep::Moved(index)
            }
            None => ChangeStep::AtEnd,
        }
    }

    pub fn next_hunk(&mut self) -> Option<usize> {
        match self.step_change(true) {
            ChangeStep::Moved(index) => Some(index),
            ChangeStep::AtEnd => self.go_to_hunk(0),
        }
    }

    pub fn prev_hunk(&mut self) -> Option<usize> {
        match self.step_change(false) {
            ChangeStep::Moved(index) => Some(index),
            ChangeStep::AtEnd => self.go_to_hunk(self.compared.hunks.len().checked_sub(1)?),
        }
    }

    pub fn go_to_hunk(&mut self, index: usize) -> Option<usize> {
        let hunk = *self.compared.hunks.get(index)?;
        // Stepping through changes is a matter of lines
        self.meaning.on = false;
        let place = |editor: &mut CodeEditor, line| {
            let at = editor.document().clamp(TextPosition::new(line, 0));
            editor.document_mut().move_to(at, false);
        };
        place(&mut self.left_editor, hunk.old_start);
        place(&mut self.right_editor, hunk.new_start);
        if let Some(text) = &self.unified {
            place(&mut self.unified_editor, text.changes[index]);
        }
        let shown = match self.mode() {
            DiffMode::Unified => &mut self.unified_editor,
            DiffMode::SideBySide if self.focus_right => &mut self.right_editor,
            DiffMode::SideBySide => &mut self.left_editor,
        };
        shown.reveal_caret_in_the_middle();
        self.current = index;
        self.caret_line = self.focused_caret().line;
        Some(index)
    }

    /// What can be done with a change here.
    pub fn change_actions(&self) -> impl Iterator<Item = ChangeAction> + use<> {
        let editable = self.is_editable();
        self.kind.actions().iter().copied().filter(move |action| editable || *action != ChangeAction::Revert)
    }

    /// Makes a change the one that commands mean, unless the caret is in it already. What is in view stays.
    fn choose(&mut self, index: usize) {
        self.current = index;
        if self.change_at_caret() == Some(index) {
            return;
        }
        let hunk = self.compared.hunks[index];
        let line = match (&self.unified, self.focus_right) {
            (Some(text), _) if self.look.unified => text.changes[index],
            (_, true) => hunk.new_start,
            (_, false) => hunk.old_start,
        };
        let editor = self.focused_editor_mut();
        let at = editor.document().clamp(TextPosition::new(line, 0));
        editor.document_mut().move_to(at, false);
        self.caret_line = self.focused_caret().line;
    }

    /// The line of the file on the right that belongs to where the caret is.
    pub fn line_in_file(&self) -> usize {
        let line = self.focused_caret().line;
        match &self.unified {
            Some(text) if self.look.unified => text.new_lines.partition_point(|&at| at < line),
            _ if self.focus_right => line,
            _ => self.compared.beside(line, false).unwrap_or_else(|| {
                let at = self.compared.hunks.partition_point(|hunk| old_of(hunk).end <= line);
                self.compared.hunks.get(at).map_or(0, |hunk| hunk.new_start)
            }),
        }
    }

    /// The change that the caret is in.
    pub fn change_at_caret(&self) -> Option<usize> {
        let line = self.focused_caret().line;
        let start = *self.starts().get(self.current)?;
        let hunk = self.compared.hunks[self.current];
        let count = match self.mode() {
            DiffMode::Unified => hunk.old_count + hunk.new_count,
            DiffMode::SideBySide if self.focus_right => hunk.new_count,
            DiffMode::SideBySide => hunk.old_count,
        };
        // Where lines were only taken out, the caret is on the line after them.
        (start..start + count.max(1)).contains(&line).then_some(self.current)
    }

    /// Stages, unstages or reverts one change. `false` if there is no such change or it can't be done with it here.
    pub fn act(&mut self, action: ChangeAction, index: usize) -> bool {
        let Some(&hunk) = self.compared.hunks.get(index) else { return false };
        if !self.change_actions().any(|can| can == action) {
            return false;
        }
        let live = self.right_editor.document().text();
        let (old, new) = (old_of(&hunk), new_of(&hunk));
        match action {
            ChangeAction::Stage => {
                let text = with_lines(&self.before_text, old, &live, new);
                let whole = lines_of(&text) == lines_of(&live) && !self.is_right_dirty();
                self.actions.push(DiffViewAction::Stage { was: self.before_text.clone(), text, whole });
            }
            ChangeAction::Unstage => {
                let text = with_lines(&self.after_text, new, &self.before_text, old);
                let whole = lines_of(&text) == lines_of(&self.before_text);
                self.actions.push(DiffViewAction::Stage { was: self.after_text.clone(), text, whole });
            }
            ChangeAction::Revert => {
                let lines: Vec<&str> = lines_of(&self.before_text)[old].to_vec();
                put_lines(&mut self.right_editor, new, &lines);
                self.settle();
            }
        }
        true
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Empty stand-in a host leaves in its `Ui` while the real diff of a tab is swapped out.
    pub fn placeholder() -> Self {
        Self::new("", "", DiffKind::Compare, "", "")
    }

    /// Whether the working-copy (right) pane has the keyboard.
    pub fn focus_right(&self) -> bool {
        self.focus_right
    }

    /// The editor that currently has the caret (unified view always uses the unified pane).
    pub fn focused_editor(&self) -> &CodeEditor {
        match self.mode() {
            DiffMode::Unified => &self.unified_editor,
            DiffMode::SideBySide if self.focus_right => &self.right_editor,
            DiffMode::SideBySide => &self.left_editor,
        }
    }

    pub fn focused_editor_mut(&mut self) -> &mut CodeEditor {
        match self.mode() {
            DiffMode::Unified => &mut self.unified_editor,
            DiffMode::SideBySide if self.focus_right => &mut self.right_editor,
            DiffMode::SideBySide => &mut self.left_editor,
        }
    }

    /// The left side, the right one and the one text.
    pub(crate) fn editors_mut(&mut self) -> [&mut CodeEditor; 3] {
        [&mut self.left_editor, &mut self.right_editor, &mut self.unified_editor]
    }

    /// Caret of the pane that has the keyboard, for the status bar.
    pub fn focused_caret(&self) -> TextPosition {
        self.focused_editor().caret_position()
    }

    /// The size that Ctrl with the wheel gave the text of one of the editors, once.
    pub fn take_zoomed_font_size(&mut self) -> Option<f32> {
        let editors = [&mut self.left_editor, &mut self.right_editor, &mut self.unified_editor];
        editors.into_iter().filter_map(CodeEditor::take_zoomed_font_size).next()
    }

    /// Points the diff (and its three panes' language detection) at a renamed file. No I/O.
    pub fn retarget_path(&mut self, new: &Path) {
        self.path = new.to_path_buf();
        let key = new.to_string_lossy().into_owned();
        self.left_editor.set_file_path(&key);
        self.right_editor.set_file_path(&key);
        self.unified_editor.set_file_path(&key);
    }

    /// Ends a drag in one of its texts. What it has reached stays.
    pub(crate) fn end_drag(&mut self) {
        for code in [&mut self.left_editor, &mut self.right_editor, &mut self.unified_editor] {
            code.end_drag();
        }
    }
}

/// Puts `lines` in place of the lines `at` of the text, as one step that can be undone.
fn put_lines(editor: &mut CodeEditor, at: std::ops::Range<usize>, lines: &[&str]) -> bool {
    let document = editor.document();
    let count = document.line_count();
    let end_of = |line: usize| TextPosition::new(line, document.line_at(line).len());
    // An empty text has a line all the same, and it goes with the first ones that come in.
    let empty = count == 1 && document.line_at(0).is_empty();
    let mut text = lines.join("\n");
    let (from, to) = if at.end < count && !empty {
        if !lines.is_empty() {
            text.push('\n');
        }
        (TextPosition::new(at.start, 0), TextPosition::new(at.end, 0))
    } else if at.start > 0 {
        if !lines.is_empty() {
            text.insert(0, '\n');
        }
        (end_of(at.start - 1), end_of(count - 1))
    } else {
        (TextPosition::new(0, 0), end_of(count - 1))
    };
    editor.replace_range(from, to, &text)
}
