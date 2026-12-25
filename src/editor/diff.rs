//! Unified and side-by-side diff viewer built on real Horizon `CodeEditor` widgets.
//!
//! Direct Rust port of `Hex.Dawn/Git/DawnScene.Diff.cs` (reusing
//! `crate::vcs::diff` for line diffing and hunk computation).

use std::path::{Path, PathBuf};

use glam::Vec2;
use horizon_core::{Color, Rect};
use horizon_graphics::Font;
use horizon_input::{Event, InputEvent, Key, MouseButton, Phase};
use horizon_text::TextPosition;
use horizon_ui::editor::CodeEditor;
use horizon_ui::widget::{Cursor, EventCtx, Paint, Widget};
use horizon_ui::{Elevation, paint_elevation};

use crate::vcs::diff::{DiffHunk, DiffText, diff_lines, split_diff_lines};
use crate::vcs::hidl_structural::{SemanticChange, color_of, is_meaning_path, semantic_changes};

const DIFF_STRIP_HEIGHT: f32 = 38.0;
const DIFF_PANE_HEADER_HEIGHT: f32 = 22.0;
/// The strength of the band behind a changed line. A light page needs about twice as much of the
/// colour as a dark one before the band stands out from the white.
const DIFF_LINE_WASH_ALPHA_DARK: f32 = 0.16;
const DIFF_LINE_WASH_ALPHA_LIGHT: f32 = 0.30;
/// The solid bar down the left edge of a changed line, which doesn't depend on the band's tint.
const DIFF_EDGE_BAR_WIDTH: f32 = 3.0;
const DIFF_LABEL_PX: f32 = 12.0;
/// The height of a row of the meaning view.
const MEANING_ROW_H: f32 = 22.0;
const MEANING_PAD: f32 = 12.0;
const SWATCH: f32 = 12.0;

/// The height of a text row of `editor`, by the rule `CodeEditor` lays its rows out with. The test
/// `bands_sit_on_the_rows_they_mark` compares the two.
fn row_height(editor: &CodeEditor, font: &Font) -> f32 {
    let px = editor.font_size();
    (px * 1.5).round().max(font.line_height(px).ceil()).max(1.0)
}

fn wash_alpha(dark: bool) -> f32 {
    if dark {
        DIFF_LINE_WASH_ALPHA_DARK
    } else {
        DIFF_LINE_WASH_ALPHA_LIGHT
    }
}

/// Paints the band of a run of changed lines: a tint over the text and a solid bar at the left.
fn paint_change_band(canvas: &mut horizon_graphics::Canvas, band: Rect, color: Color, dark: bool) {
    canvas.fill_rect(band, color.with_alpha(wash_alpha(dark)));
    canvas.fill_rect(
        Rect::new(band.x, band.y, DIFF_EDGE_BAR_WIDTH, band.height),
        color,
    );
}

/// Display mode for a diff tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum DiffMode {
    Unified,
    #[default]
    SideBySide,
}

/// Kind of comparison shown by a diff tab (matches C# `HexDocument.DiffKind`).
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

    pub const fn left_label(self) -> &'static str {
        match self {
            Self::Changes => "Index (Staged)",
            Self::Staged => "HEAD (Committed)",
            Self::Saved => "Saved on Disk",
            Self::Compare => "Original",
        }
    }

    pub const fn right_label(self) -> &'static str {
        match self {
            Self::Changes => "Working Copy",
            Self::Staged => "Index (Staged)",
            Self::Saved => "Unsaved Buffer",
            Self::Compare => "Modified",
        }
    }
}

/// Visual classification of a side-by-side row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffRowKind {
    Context,
    Added,
    Removed,
    Modified,
}

/// One aligned row for side-by-side diff rendering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SideBySideRow {
    pub old_line: Option<usize>,
    pub new_line: Option<usize>,
    pub old_text: String,
    pub new_text: String,
    pub kind: DiffRowKind,
}

/// Where [`SideBySideDiff::step_change`] went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeStep {
    /// To the change with this index (0-based, in the order of the hunks).
    Moved(usize),
    /// There is no change further that way: "that's the last change" / "that's the first change".
    AtEnd,
}

/// A row of the meaning view, with its texts made once.
enum MeaningRow {
    Entity(String),
    Property {
        /// Which of the changes this is.
        change: usize,
        name: String,
        before: String,
        after: String,
        before_color: Option<Color>,
        after_color: Option<Color>,
    },
}

fn meaning_rows(changes: &[SemanticChange]) -> Vec<MeaningRow> {
    let mut rows = Vec::new();
    // Removed properties come after the rest, so group by entity in the order first met
    let mut entities: Vec<&str> = Vec::new();
    for change in changes {
        if !entities.contains(&change.entity.as_str()) {
            entities.push(&change.entity);
        }
    }
    for entity in entities {
        rows.push(MeaningRow::Entity(if entity.is_empty() {
            "File".to_owned()
        } else {
            entity.to_owned()
        }));
        for (at, change) in changes.iter().enumerate() {
            if change.entity != entity {
                continue;
            }
            let property = change.property.trim_end_matches('.');
            let swatch = |value: Option<&String>| {
                value
                    .and_then(|value| color_of(property, value))
                    .map(|[r, g, b, a]| Color::rgba8(r, g, b, a))
            };
            rows.push(MeaningRow::Property {
                change: at,
                name: if property.is_empty() {
                    "line".to_owned()
                } else {
                    property.to_owned()
                },
                before: change.before.clone().unwrap_or_else(|| "added".to_owned()),
                after: change.after.clone().unwrap_or_else(|| "removed".to_owned()),
                before_color: swatch(change.before.as_ref()),
                after_color: swatch(change.after.as_ref()),
            });
        }
    }
    rows
}

/// Actions emitted by [`SideBySideDiff`] toolbar controls for the host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffViewAction {
    ToggleMode(DiffMode),
    NavigateHunk(usize),
    SaveWorkingCopy,
}

/// Side-by-side & unified diff model owning real Horizon [`CodeEditor`] widgets.
pub struct SideBySideDiff {
    pub path: PathBuf,
    pub title: String,
    pub kind: DiffKind,
    mode: DiffMode,
    before_text: String,
    after_text: String,
    diff_text: DiffText,
    hunks: Vec<DiffHunk>,
    rows: Vec<SideBySideRow>,
    added_lines: usize,
    removed_lines: usize,
    current_hunk: usize,
    focus_right: bool,
    drag_pane: Option<bool>,
    live_version: u64,
    left_editor: CodeEditor,
    right_editor: CodeEditor,
    unified_editor: CodeEditor,
    /// The meaning view is on screen in place of the lines.
    meaning: bool,
    changes: Vec<SemanticChange>,
    meaning_rows: Vec<MeaningRow>,
    meaning_scroll: f32,
    actions: Vec<DiffViewAction>,
    /// What the right side shows can't be written back.
    not_text: bool,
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
        let title = title.into();
        let before_text = before.into();
        let after_text = after.into();
        let path_str = path.to_string_lossy().into_owned();

        let (diff_text, hunks, rows, added_lines, removed_lines) =
            compute_diff_data(&before_text, &after_text);

        let mut left_editor = CodeEditor::new(&before_text);
        left_editor.read_only = true;
        left_editor.check_syntax = false;
        left_editor.set_minimap(false);
        left_editor.set_file_path(&path_str);

        let mut right_editor = CodeEditor::new(&after_text);
        right_editor.read_only = !kind.is_editable();
        right_editor.check_syntax = false;
        right_editor.set_minimap(false);
        right_editor.set_file_path(&path_str);

        let mut unified_editor = CodeEditor::new(&diff_text.text);
        unified_editor.read_only = true;
        unified_editor.check_syntax = false;
        unified_editor.set_minimap(false);
        unified_editor.set_file_path(&path_str);

        let live_version = right_editor.document().version();
        let changes = if is_meaning_path(&path) {
            semantic_changes(&before_text, &after_text)
        } else {
            Vec::new()
        };
        Self {
            meaning: !changes.is_empty(),
            meaning_rows: meaning_rows(&changes),
            meaning_scroll: 0.0,
            changes,
            path,
            title,
            kind,
            mode: DiffMode::SideBySide,
            before_text,
            after_text,
            diff_text,
            hunks,
            rows,
            added_lines,
            removed_lines,
            current_hunk: 0,
            focus_right: true,
            drag_pane: None,
            live_version,
            left_editor,
            right_editor,
            unified_editor,
            actions: Vec::new(),
            not_text: false,
        }
    }

    /// The file isn't text that Hex can write back, so the right side is only shown.
    pub(super) fn lock_right(&mut self) {
        self.not_text = true;
        self.right_editor.read_only = true;
    }

    pub fn mode(&self) -> DiffMode {
        self.mode
    }

    /// The properties that differ, for `.prefab.hor`, `.scene.hor` and `.layout.hor` files.
    pub fn semantic_changes(&self) -> &[SemanticChange] {
        &self.changes
    }

    pub fn showing_meaning(&self) -> bool {
        self.meaning && !self.changes.is_empty()
    }

    /// Goes between the meaning view and the lines. `false` when the file has no meaning view.
    pub fn toggle_meaning(&mut self) -> bool {
        if self.changes.is_empty() {
            return false;
        }
        self.meaning = !self.meaning;
        true
    }

    fn refresh_meaning(&mut self, after: &str) {
        if !is_meaning_path(&self.path) {
            return;
        }
        self.changes = semantic_changes(&self.before_text, after);
        self.meaning_rows = meaning_rows(&self.changes);
    }

    pub fn set_mode(&mut self, mode: DiffMode) {
        self.meaning = false;
        if self.mode == mode {
            return;
        }
        if mode == DiffMode::Unified {
            self.sync_from_right_editor();
        }
        self.mode = mode;
        self.actions.push(DiffViewAction::ToggleMode(mode));
    }

    pub fn toggle_mode(&mut self) -> DiffMode {
        let next = match self.mode {
            DiffMode::Unified => DiffMode::SideBySide,
            DiffMode::SideBySide => DiffMode::Unified,
        };
        self.set_mode(next);
        next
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

    pub fn diff_text(&self) -> &DiffText {
        &self.diff_text
    }

    pub fn hunks(&self) -> &[DiffHunk] {
        &self.hunks
    }

    pub fn rows(&self) -> &[SideBySideRow] {
        &self.rows
    }

    pub fn added_lines(&self) -> usize {
        self.added_lines
    }

    pub fn removed_lines(&self) -> usize {
        self.removed_lines
    }

    pub fn current_hunk_index(&self) -> usize {
        self.current_hunk
    }

    pub fn summary(&self) -> String {
        let count = self.hunks.len();
        if count == 0 {
            return "No changes".to_owned();
        }
        let noun = if count == 1 { "change" } else { "changes" };
        format!(
            "{}/{} {noun}   +{} -{}",
            self.current_hunk.min(count - 1) + 1,
            count,
            self.added_lines,
            self.removed_lines
        )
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

    pub fn unified_editor(&self) -> &CodeEditor {
        &self.unified_editor
    }

    pub fn take_actions(&mut self) -> Vec<DiffViewAction> {
        std::mem::take(&mut self.actions)
    }

    /// Recomputes unified and side-by-side diffs from the live right-hand editor text.
    ///
    /// Keeps the saved baseline (`after_text`), so unsaved edits stay dirty.
    pub fn sync_from_right_editor(&mut self) {
        self.rebuild_from_live();
    }

    /// Updates the right-side contents and rebuilds hunks, rows, and unified text.
    pub fn refresh_after(&mut self, after: &str) {
        self.after_text = after.to_owned();
        let (diff_text, hunks, rows, added, removed) =
            compute_diff_data(&self.before_text, &self.after_text);
        self.diff_text = diff_text;
        self.hunks = hunks;
        self.rows = rows;
        self.added_lines = added;
        self.removed_lines = removed;
        if self.current_hunk >= self.hunks.len() {
            self.current_hunk = self.hunks.len().saturating_sub(1);
        }
        self.unified_editor.set_text(&self.diff_text.text);
        if !self.right_editor.document().text_equals(&self.after_text) {
            self.right_editor.set_text(&self.after_text);
        }
        self.live_version = self.right_editor.document().version();
        let after = std::mem::take(&mut self.after_text);
        self.refresh_meaning(&after);
        self.after_text = after;
    }

    /// The file was read again. What was typed on the right goes, and one step of undo brings it back.
    pub(super) fn take_file(&mut self, text: &str) {
        if self.kind == DiffKind::Saved {
            self.before_text = text.to_owned();
            self.left_editor.set_text(text);
        }
        self.right_editor.document_mut().replace(text);
        self.sync_from_right_editor();
        self.mark_saved();
    }

    /// Marks the current right-side text as the saved baseline (`after_text`).
    pub fn mark_saved(&mut self) {
        self.after_text = self.right_editor.document().text();
    }

    /// Navigates to the hunk containing or nearest after 0-based `line`.
    pub fn jump_to_line(&mut self, line: usize) {
        if self.hunks.is_empty() {
            return;
        }
        let idx = self
            .hunks
            .iter()
            .position(|h| h.new_start + h.new_count >= line)
            .unwrap_or(0);
        self.go_to_hunk(idx);
    }

    /// Alt+F5 / Shift+Alt+F5 (`GoToChange` in C# `DawnScene.Diff.cs`): on to the next change after
    /// the caret, or back to the one before it, in the pane on screen. Unlike
    /// [`Self::next_hunk`] it does not wrap round: past the last (or first) change it stays put and
    /// says [`ChangeStep::AtEnd`].
    pub fn step_change(&mut self, forward: bool) -> ChangeStep {
        let target = match self.mode {
            DiffMode::SideBySide => {
                let caret = self.right_editor.caret_position().line;
                if forward {
                    self.hunks.iter().position(|h| h.new_start > caret)
                } else {
                    self.hunks.iter().rposition(|h| h.new_start < caret)
                }
            }
            DiffMode::Unified => {
                let caret = self.unified_editor.caret_position().line;
                let count = self.hunks.len().min(self.diff_text.changes.len());
                let starts = &self.diff_text.changes[..count];
                if forward {
                    starts.iter().position(|&start| start > caret)
                } else {
                    starts.iter().rposition(|&start| start < caret)
                }
            }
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
        if self.hunks.is_empty() {
            return None;
        }
        let next = (self.current_hunk + 1) % self.hunks.len();
        self.go_to_hunk(next)
    }

    pub fn prev_hunk(&mut self) -> Option<usize> {
        if self.hunks.is_empty() {
            return None;
        }
        let prev = if self.current_hunk == 0 {
            self.hunks.len() - 1
        } else {
            self.current_hunk - 1
        };
        self.go_to_hunk(prev)
    }

    pub fn go_to_hunk(&mut self, index: usize) -> Option<usize> {
        let hunk = *self.hunks.get(index)?;
        self.current_hunk = index;

        let left_pos = self
            .left_editor
            .document()
            .clamp(TextPosition::new(hunk.old_start, 0));
        self.left_editor.document_mut().move_to(left_pos, false);

        let right_pos = self
            .right_editor
            .document()
            .clamp(TextPosition::new(hunk.new_start, 0));
        self.right_editor.document_mut().move_to(right_pos, false);

        if let Some(&unified_line) = self.diff_text.changes.get(index) {
            let uni_pos = self
                .unified_editor
                .document()
                .clamp(TextPosition::new(unified_line, 0));
            self.unified_editor.document_mut().move_to(uni_pos, false);
        }

        let line_h = row_height(&self.right_editor, &Font::mono());
        let target_y = hunk.new_start.saturating_sub(3) as f32 * line_h;
        self.left_editor.set_scroll_pixels(target_y);
        self.right_editor.set_scroll_pixels(target_y);
        if let Some(&unified_line) = self.diff_text.changes.get(index) {
            let uni_y = unified_line.saturating_sub(3) as f32 * line_h;
            self.unified_editor.set_scroll_pixels(uni_y);
        }
        self.actions.push(DiffViewAction::NavigateHunk(index));
        Some(hunk.new_start)
    }

    pub fn set_font_size(&mut self, px: f32) {
        self.left_editor.set_font_size(px);
        self.right_editor.set_font_size(px);
        self.unified_editor.set_font_size(px);
    }

    pub fn set_tab_size(&mut self, size: usize) {
        self.left_editor.set_tab_size(size);
        self.right_editor.set_tab_size(size);
        self.unified_editor.set_tab_size(size);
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

    pub fn set_focus_right(&mut self, right: bool) {
        self.focus_right = right;
    }

    /// The editor that currently has the caret (unified view always uses the unified pane).
    pub fn focused_editor(&self) -> &CodeEditor {
        match self.mode {
            DiffMode::Unified => &self.unified_editor,
            DiffMode::SideBySide if self.focus_right => &self.right_editor,
            DiffMode::SideBySide => &self.left_editor,
        }
    }

    /// Caret of the pane that has the keyboard, for the status bar.
    pub fn focused_caret(&self) -> TextPosition {
        self.focused_editor().caret_position()
    }

    /// Points the diff (and its three panes' language detection) at a renamed file. No I/O.
    pub fn retarget_path(&mut self, new: &Path) {
        self.path = new.to_path_buf();
        let key = new.to_string_lossy().into_owned();
        self.left_editor.set_file_path(&key);
        self.right_editor.set_file_path(&key);
        self.unified_editor.set_file_path(&key);
    }

    fn strip_layout(bounds: Rect) -> StripButtons {
        let track = Rect::new(bounds.x + 10.0, bounds.y + 4.0, 174.0, 30.0);
        let side = Rect::new(track.x + 3.0, track.y + 3.0, 96.0, 24.0);
        let unified = Rect::new(side.right() + 2.0, track.y + 3.0, 70.0, 24.0);
        let save_w = 58.0;
        let btn_w = 28.0;
        let by = bounds.y + (DIFF_STRIP_HEIGHT - btn_w) * 0.5;
        let next = Rect::new(bounds.right() - 10.0 - btn_w, by, btn_w, btn_w);
        let prev = Rect::new(next.x - 4.0 - btn_w, by, btn_w, btn_w);
        let save = Rect::new(prev.x - 8.0 - save_w, by, save_w, btn_w);
        let meaning = Rect::new(track.right() + 8.0, track.y + 3.0, 74.0, 24.0);
        StripButtons {
            track,
            meaning,
            unified,
            side_by_side: side,
            prev,
            next,
            save,
        }
    }

    fn pane_layout(bounds: Rect) -> (Rect, Rect, Rect, Rect) {
        let body_y = bounds.y + DIFF_STRIP_HEIGHT;
        let body_h = (bounds.height - DIFF_STRIP_HEIGHT).max(0.0);
        let half = ((bounds.width - 1.0) * 0.5).max(0.0);
        let left_header = Rect::new(bounds.x, body_y, half, DIFF_PANE_HEADER_HEIGHT);
        let right_header = Rect::new(bounds.x + half + 1.0, body_y, half, DIFF_PANE_HEADER_HEIGHT);
        let editor_y = body_y + DIFF_PANE_HEADER_HEIGHT;
        let editor_h = (body_h - DIFF_PANE_HEADER_HEIGHT).max(0.0);
        let left_editor = Rect::new(bounds.x, editor_y, half, editor_h);
        let right_editor = Rect::new(bounds.x + half + 1.0, editor_y, half, editor_h);
        (left_header, right_header, left_editor, right_editor)
    }

    fn sync_scroll_from(&mut self, from_right: bool) {
        if from_right {
            let y = self.right_editor.scroll_pixels();
            if (self.left_editor.scroll_pixels() - y).abs() > 0.5 {
                self.left_editor.set_scroll_pixels(y);
            }
        } else {
            let y = self.left_editor.scroll_pixels();
            if (self.right_editor.scroll_pixels() - y).abs() > 0.5 {
                self.right_editor.set_scroll_pixels(y);
            }
        }
    }

    fn paint_diff_washes(&self, ctx: &mut Paint<'_>, left_rect: Rect, right_rect: Rect) {
        let line_h = row_height(&self.right_editor, ctx.font);
        let left_scroll = self.left_editor.scroll_pixels();
        let right_scroll = self.right_editor.scroll_pixels();
        let dark = ctx.theme.is_dark();
        let (added, removed) = (ctx.theme.success, ctx.theme.danger);
        let filler_wash = ctx
            .theme
            .text
            .with_alpha(if ctx.theme.is_dark() { 0.05 } else { 0.04 });
        let filler_rule = ctx.theme.border.with_alpha(0.55);

        ctx.canvas.clipped(left_rect, |canvas| {
            for hunk in &self.hunks {
                let y = left_rect.y + hunk.old_start as f32 * line_h - left_scroll;
                if hunk.old_count > 0 {
                    let h = hunk.old_count as f32 * line_h;
                    if y + h >= left_rect.y && y <= left_rect.bottom() {
                        paint_change_band(
                            canvas,
                            Rect::new(left_rect.x, y, left_rect.width, h),
                            removed,
                            dark,
                        );
                    }
                } else if y >= left_rect.y - 2.0 && y <= left_rect.bottom() + 2.0 {
                    // Aligned marker & subtle filler band opposite a pure insertion.
                    let fh = (line_h * 0.25).max(3.0);
                    canvas.fill_rect(
                        Rect::new(left_rect.x, y - 1.0, left_rect.width, fh),
                        filler_wash,
                    );
                    canvas.fill_rect(
                        Rect::new(left_rect.x, y - 1.0, left_rect.width, 1.5),
                        ctx.theme.success.with_alpha(0.55),
                    );
                }
                if hunk.old_count > 0 && hunk.old_count < hunk.new_count {
                    let fy = y + hunk.old_count as f32 * line_h;
                    let fh = (hunk.new_count - hunk.old_count) as f32 * line_h;
                    if fy + fh >= left_rect.y && fy <= left_rect.bottom() {
                        canvas.fill_rect(
                            Rect::new(left_rect.x, fy, left_rect.width, 1.0),
                            filler_rule,
                        );
                    }
                }
            }
        });
        ctx.canvas.clipped(right_rect, |canvas| {
            for hunk in &self.hunks {
                let y = right_rect.y + hunk.new_start as f32 * line_h - right_scroll;
                if hunk.new_count > 0 {
                    let h = hunk.new_count as f32 * line_h;
                    if y + h >= right_rect.y && y <= right_rect.bottom() {
                        paint_change_band(
                            canvas,
                            Rect::new(right_rect.x, y, right_rect.width, h),
                            added,
                            dark,
                        );
                    }
                } else if y >= right_rect.y - 2.0 && y <= right_rect.bottom() + 2.0 {
                    // Aligned marker & subtle filler band opposite a pure deletion.
                    let fh = (line_h * 0.25).max(3.0);
                    canvas.fill_rect(
                        Rect::new(right_rect.x, y - 1.0, right_rect.width, fh),
                        filler_wash,
                    );
                    canvas.fill_rect(
                        Rect::new(right_rect.x, y - 1.0, right_rect.width, 1.5),
                        ctx.theme.danger.with_alpha(0.55),
                    );
                }
                if hunk.new_count > 0 && hunk.new_count < hunk.old_count {
                    let fy = y + hunk.new_count as f32 * line_h;
                    let fh = (hunk.old_count - hunk.new_count) as f32 * line_h;
                    if fy + fh >= right_rect.y && fy <= right_rect.bottom() {
                        canvas.fill_rect(
                            Rect::new(right_rect.x, fy, right_rect.width, 1.0),
                            filler_rule,
                        );
                    }
                }
            }
        });
    }

    fn paint_unified_washes(&self, ctx: &mut Paint<'_>, body: Rect) {
        let line_h = row_height(&self.unified_editor, ctx.font);
        let scroll = self.unified_editor.scroll_pixels();
        let dark = ctx.theme.is_dark();
        let (added, removed) = (ctx.theme.success, ctx.theme.danger);
        ctx.canvas.clipped(body, |canvas| {
            for run in &self.diff_text.runs {
                let y = body.y + run.line as f32 * line_h - scroll;
                let h = run.count as f32 * line_h;
                if y + h >= body.y && y <= body.bottom() {
                    let color = if run.added { added } else { removed };
                    paint_change_band(canvas, Rect::new(body.x, y, body.width, h), color, dark);
                }
            }
        });
    }
}

struct StripButtons {
    track: Rect,
    meaning: Rect,
    unified: Rect,
    side_by_side: Rect,
    prev: Rect,
    next: Rect,
    save: Rect,
}

impl Widget for SideBySideDiff {
    fn measure(&self, _font: &horizon_graphics::Font, available: Vec2) -> Vec2 {
        Vec2::new(available.x.max(320.0), available.y.max(160.0))
    }

    fn focusable(&self) -> bool {
        true
    }

    fn accepts_text(&self) -> bool {
        !self.showing_meaning()
            && self.mode == DiffMode::SideBySide
            && self.focus_right
            && self.is_editable()
    }

    fn wants_tab(&self) -> bool {
        if self.showing_meaning() {
            return false;
        }
        match self.mode {
            DiffMode::Unified => false,
            DiffMode::SideBySide => self.focus_right && self.right_editor.wants_tab(),
        }
    }

    fn accepts_scroll(&self) -> bool {
        true
    }

    fn prepare_measure(&mut self, font: &horizon_graphics::Font) -> bool {
        let mut repaint = false;
        match self.mode {
            DiffMode::Unified => repaint |= self.unified_editor.prepare_measure(font),
            DiffMode::SideBySide => {
                repaint |= self.left_editor.prepare_measure(font);
                repaint |= self.right_editor.prepare_measure(font);
            }
        }
        repaint
    }

    fn interpolating(&self) -> bool {
        match self.mode {
            DiffMode::Unified => self.unified_editor.interpolating(),
            DiffMode::SideBySide => {
                self.left_editor.interpolating() || self.right_editor.interpolating()
            }
        }
    }

    fn cursor(&self, bounds: Rect, point: Vec2) -> Option<Cursor> {
        let btns = Self::strip_layout(bounds);
        if btns.unified.contains(point)
            || btns.side_by_side.contains(point)
            || btns.prev.contains(point)
            || btns.next.contains(point)
            || (self.is_right_dirty() && btns.save.contains(point))
            || (!self.changes.is_empty() && btns.meaning.contains(point))
        {
            return Some(Cursor::Pointer);
        }
        if self.showing_meaning() {
            return None;
        }
        if point.y >= bounds.y + DIFF_STRIP_HEIGHT + DIFF_PANE_HEADER_HEIGHT {
            return Some(Cursor::Text);
        }
        None
    }

    fn tooltip_at(&self, bounds: Rect, point: Vec2) -> Option<String> {
        if !self.showing_meaning() || point.y < bounds.y + DIFF_STRIP_HEIGHT {
            return None;
        }
        let row = (point.y - bounds.y - DIFF_STRIP_HEIGHT + self.meaning_scroll) / MEANING_ROW_H;
        match self.meaning_rows.get(row as usize)? {
            MeaningRow::Property { change, .. } => {
                let path = self.changes.get(*change)?.sprite_path()?;
                Some(format!("Sprite: {path}"))
            }
            MeaningRow::Entity(_) => None,
        }
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        self.paint_between(ctx, 1.0);
    }

    fn paint_between(&self, ctx: &mut Paint<'_>, fraction: f32) {
        let b = ctx.bounds;
        let ui_font = Font::ui();
        let ui_semi = ui_font.semibold();
        let strip = Rect::new(b.x, b.y, b.width, DIFF_STRIP_HEIGHT);
        ctx.canvas.fill_rect(strip, ctx.theme.elevated);
        ctx.canvas.fill_rect(
            Rect::new(b.x, strip.bottom() - 1.0, b.width, 1.0),
            ctx.theme.border,
        );

        let btns = Self::strip_layout(b);
        let icons = Font::icons();
        // 30px sunken segmented track with elevated raised active pill.
        ctx.canvas.rounded_rect(btns.track, 7.0, ctx.theme.sunken());
        ctx.canvas
            .stroke_rect(btns.track, 7.0, 1.0, ctx.theme.hairline());
        let draw_seg =
            |canvas: &mut horizon_graphics::Canvas, rect: Rect, label: &str, active: bool| {
                if active {
                    paint_elevation(
                        canvas,
                        rect,
                        5.0,
                        ctx.theme.raised(),
                        Elevation::E1,
                        ctx.theme,
                    );
                }
                let f = if active { &ui_semi } else { &ui_font };
                let fg = if active {
                    ctx.theme.text
                } else {
                    ctx.theme.muted
                };
                let measured = f.measure(label, DIFF_LABEL_PX);
                let tx = (rect.x + (rect.width - measured.x) * 0.5).round();
                let ty = (rect.y + (rect.height - f.line_height(DIFF_LABEL_PX)) * 0.5).round();
                canvas.text(f, label, Vec2::new(tx, ty), DIFF_LABEL_PX, fg);
            };
        let draw_icon_btn =
            |canvas: &mut horizon_graphics::Canvas, rect: Rect, icon: &str, fallback: &str| {
                canvas.rounded_rect(rect, 6.0, ctx.theme.sunken());
                canvas.stroke_rect(rect, 6.0, 1.0, ctx.theme.hairline_strong());
                if let Some(ch) = crate::theme::Theme::codicon(icon) {
                    let mut buf = [0u8; 4];
                    let s = ch.encode_utf8(&mut buf);
                    let px = 14.0;
                    let m = icons.measure(s, px);
                    canvas.text(
                        &icons,
                        s,
                        Vec2::new(
                            (rect.x + (rect.width - m.x) * 0.5).round(),
                            (rect.y + (rect.height - icons.line_height(px)) * 0.5).round(),
                        ),
                        px,
                        ctx.theme.text,
                    );
                } else {
                    let m = ui_font.measure(fallback, DIFF_LABEL_PX);
                    canvas.text(
                        &ui_font,
                        fallback,
                        Vec2::new(
                            (rect.x + (rect.width - m.x) * 0.5).round(),
                            (rect.y + (rect.height - ui_font.line_height(DIFF_LABEL_PX)) * 0.5)
                                .round(),
                        ),
                        DIFF_LABEL_PX,
                        ctx.theme.text,
                    );
                }
            };

        draw_seg(
            ctx.canvas,
            btns.side_by_side,
            "Side-by-Side",
            self.mode == DiffMode::SideBySide && !self.showing_meaning(),
        );
        draw_seg(
            ctx.canvas,
            btns.unified,
            "Unified",
            self.mode == DiffMode::Unified && !self.showing_meaning(),
        );
        if !self.changes.is_empty() {
            draw_seg(ctx.canvas, btns.meaning, "Meaning", self.showing_meaning());
        }
        draw_icon_btn(ctx.canvas, btns.prev, "arrow_up", "\u{2191}");
        draw_icon_btn(ctx.canvas, btns.next, "arrow_down", "\u{2193}");
        if self.is_right_dirty() {
            ctx.canvas
                .rounded_rect(btns.save, 6.0, ctx.theme.accent_tint());
            ctx.canvas
                .stroke_rect(btns.save, 6.0, 1.0, ctx.theme.accent.with_alpha(0.45));
            let measured = ui_semi.measure("Save", DIFF_LABEL_PX);
            ctx.canvas.text(
                &ui_semi,
                "Save",
                Vec2::new(
                    (btns.save.x + (btns.save.width - measured.x) * 0.5).round(),
                    (btns.save.y + (btns.save.height - ui_semi.line_height(DIFF_LABEL_PX)) * 0.5)
                        .round(),
                ),
                DIFF_LABEL_PX,
                ctx.theme.accent_text(),
            );
        }

        let summary = self.summary();
        let sum_size = ui_font.measure(&summary, DIFF_LABEL_PX);
        let sx = if self.changes.is_empty() {
            btns.track.right() + 12.0
        } else {
            btns.meaning.right() + 12.0
        };
        let sy = (strip.y + (strip.height - ui_font.line_height(DIFF_LABEL_PX)) * 0.5).round();
        if sx + sum_size.x < btns.save.x - 8.0 {
            ctx.canvas.text(
                &ui_font,
                &summary,
                Vec2::new(sx, sy),
                DIFF_LABEL_PX,
                ctx.theme.muted,
            );
        }

        if self.showing_meaning() {
            self.paint_meaning(ctx, Self::unified_body(b));
            return;
        }

        if self.mode == DiffMode::Unified {
            let body = Rect::new(
                b.x,
                strip.bottom(),
                b.width,
                (b.height - DIFF_STRIP_HEIGHT).max(0.0),
            );
            ctx.canvas.clipped(body, |canvas| {
                let mut child = Paint {
                    canvas,
                    font: ctx.font,
                    theme: ctx.theme,
                    bounds: body,
                    viewport: ctx.viewport,
                    scale: ctx.scale,
                    focused: ctx.focused,
                    hovered: ctx.hovered,
                    pressed: ctx.pressed,
                    enabled: ctx.enabled,
                };
                self.unified_editor.paint_between(&mut child, fraction);
            });
            self.paint_unified_washes(ctx, body);
            return;
        }

        let (left_hdr, right_hdr, left_rect, right_rect) = Self::pane_layout(b);
        for (hdr, label, active) in [
            (left_hdr, self.kind.left_label(), !self.focus_right),
            (right_hdr, self.kind.right_label(), self.focus_right),
        ] {
            ctx.canvas.fill_rect(hdr, ctx.theme.surface);
            ctx.canvas.fill_rect(
                Rect::new(hdr.x, hdr.bottom() - 1.0, hdr.width, 1.0),
                if active && ctx.focused {
                    ctx.theme.accent
                } else {
                    ctx.theme.border
                },
            );
            let ty = (hdr.y + (hdr.height - ui_font.line_height(DIFF_LABEL_PX)) * 0.5).round();
            ctx.canvas.text(
                if active && ctx.focused {
                    &ui_semi
                } else {
                    &ui_font
                },
                label,
                Vec2::new(hdr.x + 10.0, ty),
                DIFF_LABEL_PX,
                if active && ctx.focused {
                    ctx.theme.text
                } else {
                    ctx.theme.muted
                },
            );
        }

        ctx.canvas.fill_rect(
            Rect::new(
                left_rect.right(),
                strip.bottom(),
                1.0,
                b.height - DIFF_STRIP_HEIGHT,
            ),
            ctx.theme.border,
        );

        ctx.canvas.clipped(left_rect, |canvas| {
            let mut child = Paint {
                canvas,
                font: ctx.font,
                theme: ctx.theme,
                bounds: left_rect,
                viewport: ctx.viewport,
                scale: ctx.scale,
                focused: ctx.focused && !self.focus_right,
                hovered: ctx.hovered,
                pressed: ctx.pressed,
                enabled: ctx.enabled,
            };
            self.left_editor.paint_between(&mut child, fraction);
        });
        ctx.canvas.clipped(right_rect, |canvas| {
            let mut child = Paint {
                canvas,
                font: ctx.font,
                theme: ctx.theme,
                bounds: right_rect,
                viewport: ctx.viewport,
                scale: ctx.scale,
                focused: ctx.focused && self.focus_right,
                hovered: ctx.hovered,
                pressed: ctx.pressed,
                enabled: ctx.enabled,
            };
            self.right_editor.paint_between(&mut child, fraction);
        });
        self.paint_diff_washes(ctx, left_rect, right_rect);
    }

    fn tick(&mut self, ctx: &mut EventCtx, dt: f32) {
        if self.showing_meaning() {
            return;
        }
        let focused = ctx.focused;
        match self.mode {
            DiffMode::Unified => {
                let body = Self::unified_body(ctx.bounds);
                ctx.forward(body, |c| {
                    c.focused = focused;
                    self.unified_editor.tick(c, dt);
                });
            }
            DiffMode::SideBySide => {
                let (_, _, left_rect, right_rect) = Self::pane_layout(ctx.bounds);
                let focus_right = self.focus_right;
                ctx.forward(left_rect, |c| {
                    c.focused = focused && !focus_right;
                    self.left_editor.tick(c, dt);
                });
                ctx.forward(right_rect, |c| {
                    c.focused = focused && focus_right;
                    self.right_editor.tick(c, dt);
                });
                self.sync_scroll_from(focus_right);
            }
        }
        self.recompute_if_edited();
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        let btns = Self::strip_layout(ctx.bounds);
        if let InputEvent::Pointer(ptr) = &event.event
            && ptr.button == MouseButton::Left
            && ptr.phase == Phase::Down
        {
            let position = ptr.position;
            if btns.meaning.contains(position) && self.toggle_meaning() {
                ctx.consume();
                ctx.redraw();
                return;
            }
            if (btns.prev.contains(position) || btns.next.contains(position)) && self.meaning {
                // Stepping through changes is a matter of lines
                self.meaning = false;
            }
            if btns.unified.contains(position) {
                self.set_mode(DiffMode::Unified);
                ctx.consume();
                ctx.redraw();
                return;
            }
            if btns.side_by_side.contains(position) {
                self.set_mode(DiffMode::SideBySide);
                ctx.consume();
                ctx.redraw();
                return;
            }
            if btns.prev.contains(position) {
                self.prev_hunk();
                ctx.consume();
                ctx.redraw();
                return;
            }
            if btns.next.contains(position) {
                self.next_hunk();
                ctx.consume();
                ctx.redraw();
                return;
            }
            if self.is_right_dirty() && btns.save.contains(position) {
                self.actions.push(DiffViewAction::SaveWorkingCopy);
                ctx.consume();
                ctx.redraw();
                return;
            }
        }

        if let InputEvent::Key {
            key: Key::F5,
            down: true,
            ..
        } = &event.event
            && event.modifiers.alt
        {
            if event.modifiers.shift {
                self.prev_hunk();
            } else {
                self.next_hunk();
            }
            ctx.consume();
            ctx.redraw();
            return;
        }

        if let InputEvent::Key {
            key: Key::F4,
            down: true,
            ..
        } = &event.event
            && self.toggle_meaning()
        {
            ctx.consume();
            ctx.redraw();
            return;
        }
        if self.showing_meaning() {
            if let InputEvent::Scroll(scroll) = &event.event {
                let body = Self::unified_body(ctx.bounds);
                let most = (self.meaning_rows.len() as f32 * MEANING_ROW_H - body.height).max(0.0);
                self.meaning_scroll = (self.meaning_scroll
                    - scroll.pixels(Vec2::new(body.width, body.height)).y)
                    .clamp(0.0, most);
                ctx.consume();
                ctx.redraw();
            }
            return;
        }

        let focused = ctx.focused;

        // Focus changes reach every pane so each editor can drop its caret, popups and drags.
        if matches!(event.event, InputEvent::Focus(_)) {
            let (_, _, left_rect, right_rect) = Self::pane_layout(ctx.bounds);
            let body = Self::unified_body(ctx.bounds);
            for (rect, editor) in [
                (left_rect, &mut self.left_editor),
                (right_rect, &mut self.right_editor),
                (body, &mut self.unified_editor),
            ] {
                ctx.forward(rect, |c| {
                    c.focused = focused;
                    editor.event(c, event);
                });
            }
            self.drag_pane = None;
            ctx.redraw();
            return;
        }

        if self.mode == DiffMode::Unified {
            let body = Self::unified_body(ctx.bounds);
            ctx.forward(body, |c| {
                c.focused = focused;
                self.unified_editor.event(c, event);
            });
            ctx.redraw();
            return;
        }

        let (_, _, left_rect, right_rect) = Self::pane_layout(ctx.bounds);
        if let InputEvent::Pointer(ptr) = &event.event {
            // A middle press starts autoscroll, not a drag: the pane never sees its release.
            if ptr.phase == Phase::Down && ptr.button != MouseButton::Middle {
                if left_rect.contains(ptr.position) {
                    self.focus_right = false;
                    self.drag_pane = Some(false);
                } else if right_rect.contains(ptr.position) {
                    self.focus_right = true;
                    self.drag_pane = Some(true);
                }
            }
        }

        // A drag that started in one pane keeps going to it, even once the pointer leaves it.
        let route_right = match &event.event {
            InputEvent::Pointer(ptr) => self
                .drag_pane
                .unwrap_or_else(|| right_rect.contains(ptr.position)),
            InputEvent::MouseMotion(point) => self
                .drag_pane
                .unwrap_or_else(|| right_rect.contains(*point)),
            InputEvent::Scroll(_) => right_rect.contains(event.mouse),
            _ => self.focus_right,
        };

        if let InputEvent::Pointer(ptr) = &event.event
            && matches!(ptr.phase, Phase::Up | Phase::Cancel)
        {
            // The release still goes to the pane that owned the drag (decided above).
            let pane = route_right;
            self.route_to_pane(ctx, event, pane, left_rect, right_rect, focused);
            self.drag_pane = None;
            return;
        }

        self.route_to_pane(ctx, event, route_right, left_rect, right_rect, focused);
    }
}

impl SideBySideDiff {
    /// Ends a drag in one of its texts. What it has reached stays.
    pub(crate) fn end_drag(&mut self) {
        for code in [&mut self.left_editor, &mut self.right_editor, &mut self.unified_editor] {
            code.end_drag();
        }
    }

    /// `Entity`, then `property  before → after` for each of its changes. Only the rows in view
    /// are drawn.
    fn paint_meaning(&self, ctx: &mut Paint<'_>, body: Rect) {
        ctx.canvas.fill_rect(body, ctx.theme.surface);
        let font = Font::ui();
        let semi = font.semibold();
        let first = (self.meaning_scroll / MEANING_ROW_H) as usize;
        let shown = (body.height / MEANING_ROW_H) as usize + 2;
        let text_h = font.line_height(DIFF_LABEL_PX);
        let name_w = (body.width * 0.28).clamp(120.0, 280.0);
        let value_w = ((body.width - name_w - MEANING_PAD * 4.0 - 20.0) * 0.5).max(80.0);
        ctx.canvas.clipped(body, |canvas| {
            for (at, row) in self.meaning_rows.iter().enumerate().skip(first).take(shown) {
                let y = body.y + at as f32 * MEANING_ROW_H - self.meaning_scroll;
                let ty = (y + (MEANING_ROW_H - text_h) * 0.5).round();
                match row {
                    MeaningRow::Entity(name) => {
                        canvas.text(
                            &semi,
                            name,
                            Vec2::new(body.x + MEANING_PAD, ty),
                            DIFF_LABEL_PX,
                            ctx.theme.text,
                        );
                    }
                    MeaningRow::Property {
                        name,
                        before,
                        after,
                        before_color,
                        after_color,
                        ..
                    } => {
                        let name_x = body.x + MEANING_PAD * 2.0;
                        canvas.clipped(Rect::new(name_x, y, name_w, MEANING_ROW_H), |canvas| {
                            canvas.text(
                                &font,
                                name,
                                Vec2::new(name_x, ty),
                                DIFF_LABEL_PX,
                                ctx.theme.muted,
                            );
                        });
                        let before_x = name_x + name_w + MEANING_PAD;
                        let after_x = before_x + value_w + 20.0;
                        for (mut x, value, color, ink) in [
                            (before_x, before, before_color, ctx.theme.muted),
                            (after_x, after, after_color, ctx.theme.text),
                        ] {
                            let cell = Rect::new(x, y, value_w, MEANING_ROW_H);
                            if let Some(color) = color {
                                let swatch = Rect::new(x, y + 5.0, SWATCH, SWATCH);
                                canvas.rounded_rect(swatch, 3.0, *color);
                                canvas.stroke_rect(swatch, 3.0, 1.0, ctx.theme.hairline_strong());
                                x += SWATCH + 5.0;
                            }
                            canvas.clipped(cell, |canvas| {
                                canvas.text(&font, value, Vec2::new(x, ty), DIFF_LABEL_PX, ink);
                            });
                        }
                        canvas.text(
                            &font,
                            "\u{2192}",
                            Vec2::new(after_x - 16.0, ty),
                            DIFF_LABEL_PX,
                            ctx.theme.muted,
                        );
                    }
                }
            }
        });
    }

    fn unified_body(bounds: Rect) -> Rect {
        Rect::new(
            bounds.x,
            bounds.y + DIFF_STRIP_HEIGHT,
            bounds.width,
            (bounds.height - DIFF_STRIP_HEIGHT).max(0.0),
        )
    }

    fn route_to_pane(
        &mut self,
        ctx: &mut EventCtx,
        event: &Event,
        right: bool,
        left_rect: Rect,
        right_rect: Rect,
        focused: bool,
    ) {
        if right {
            let pane_focused = focused && self.focus_right;
            ctx.forward(right_rect, |c| {
                c.focused = pane_focused;
                self.right_editor.event(c, event);
            });
            self.sync_scroll_from(true);
            self.recompute_if_edited();
        } else {
            let pane_focused = focused && !self.focus_right;
            ctx.forward(left_rect, |c| {
                c.focused = pane_focused;
                self.left_editor.event(c, event);
            });
            self.sync_scroll_from(false);
        }
        ctx.redraw();
    }

    /// Re-diffs against the live working copy whenever the right-hand document changed.
    fn recompute_if_edited(&mut self) {
        if self.right_editor.document().version() != self.live_version {
            self.rebuild_from_live();
        }
    }

    fn rebuild_from_live(&mut self) {
        self.live_version = self.right_editor.document().version();
        let live = self.right_editor.document().text();
        let (dt, hunks, rows, added, removed) = compute_diff_data(&self.before_text, &live);
        self.diff_text = dt;
        self.hunks = hunks;
        self.rows = rows;
        self.added_lines = added;
        self.removed_lines = removed;
        if self.current_hunk >= self.hunks.len() {
            self.current_hunk = self.hunks.len().saturating_sub(1);
        }
        self.unified_editor.set_text(&self.diff_text.text);
        self.refresh_meaning(&live);
    }
}

fn compute_diff_data(
    before: &str,
    after: &str,
) -> (DiffText, Vec<DiffHunk>, Vec<SideBySideRow>, usize, usize) {
    let diff_text = DiffText::of(before, after);
    let old_lines = if before.is_empty() {
        Vec::new()
    } else {
        split_diff_lines(before)
    };
    let new_lines = if after.is_empty() {
        Vec::new()
    } else {
        split_diff_lines(after)
    };
    let hunks = diff_lines(&old_lines, &new_lines);

    let mut rows = Vec::with_capacity(old_lines.len().max(new_lines.len()) + hunks.len());
    let mut old_at = 0usize;
    let mut new_at = 0usize;
    let mut added_lines = 0usize;
    let mut removed_lines = 0usize;

    for hunk in &hunks {
        while old_at < hunk.old_start && new_at < hunk.new_start {
            rows.push(SideBySideRow {
                old_line: Some(old_at + 1),
                new_line: Some(new_at + 1),
                old_text: old_lines[old_at].to_owned(),
                new_text: new_lines[new_at].to_owned(),
                kind: DiffRowKind::Context,
            });
            old_at += 1;
            new_at += 1;
        }
        let paired = hunk.old_count.max(hunk.new_count);
        added_lines += hunk.new_count;
        removed_lines += hunk.old_count;
        for i in 0..paired {
            let has_old = i < hunk.old_count;
            let has_new = i < hunk.new_count;
            let kind = match (has_old, has_new) {
                (true, true) => DiffRowKind::Modified,
                (false, true) => DiffRowKind::Added,
                (true, false) => DiffRowKind::Removed,
                (false, false) => DiffRowKind::Context,
            };
            rows.push(SideBySideRow {
                old_line: has_old.then_some(old_at + 1),
                new_line: has_new.then_some(new_at + 1),
                old_text: if has_old {
                    old_at += 1;
                    old_lines[old_at - 1].to_owned()
                } else {
                    String::new()
                },
                new_text: if has_new {
                    new_at += 1;
                    new_lines[new_at - 1].to_owned()
                } else {
                    String::new()
                },
                kind,
            });
        }
    }
    while old_at < old_lines.len() || new_at < new_lines.len() {
        let has_old = old_at < old_lines.len();
        let has_new = new_at < new_lines.len();
        rows.push(SideBySideRow {
            old_line: has_old.then_some(old_at + 1),
            new_line: has_new.then_some(new_at + 1),
            old_text: if has_old {
                old_at += 1;
                old_lines[old_at - 1].to_owned()
            } else {
                String::new()
            },
            new_text: if has_new {
                new_at += 1;
                new_lines[new_at - 1].to_owned()
            } else {
                String::new()
            },
            kind: DiffRowKind::Context,
        });
    }

    (diff_text, hunks, rows, added_lines, removed_lines)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bands_sit_on_the_rows_they_mark() {
        let line = 1000;
        let bounds = Rect::new(0.0, 0.0, 900.0, 600.0);
        let font = Font::mono();
        for px in [11.0, 13.0, 15.0, 22.0] {
            let mut editor = CodeEditor::new("x\n".repeat(line + 10));
            editor.set_font_size(px);
            // The editor answers with the bottom of the row, where the caret ends
            let bottom = editor
                .position_screen_pos(bounds, &font, TextPosition::new(line, 0))
                .expect("the line is in the text")
                .y;
            let height = row_height(&editor, &font);
            let band_top = line as f32 * height;
            assert!(
                (band_top + height - bottom).abs() < 0.5,
                "{px} px: the band starts at {band_top}, the row ends at {bottom}"
            );
        }
    }

    #[test]
    fn a_light_page_gets_a_stronger_band() {
        assert!(wash_alpha(false) > wash_alpha(true) * 1.5);
    }
}
