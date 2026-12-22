//! In-editor Find & Replace overlay bar matching C# `HexCodeEditing.FindBar.cs` and
//! `Assets/hex/find_bar.hor`.
//!
//! Integrates directly with `crate::editor::Editor`'s public hooks (`open_find`, `close_find`,
//! `set_find_query`, `find_next`, `replace_next`, `replace_all`, `active_tab`) without duplicating
//! document buffer state or undo history.

use crate::editor::{Editor, TabId};
use crate::search::engine::{all_matches_into, build_regex};
use glam::Vec2;
use horizon_core::Rect;
use horizon_graphics::{Canvas, Font};
use horizon_input::{Key, Modifiers};
use horizon_text::{FindOptions, TextPosition};
use horizon_ui::{Cursor, Theme};

const BAR_PAD: f32 = 6.0;
const BAR_GAP: f32 = 4.0;
const ROW_GAP: f32 = 2.0;
const INPUT_H: f32 = 26.0;
const BTN_W: f32 = 26.0;
const WIDE_INPUT_W: f32 = 220.0;
const COUNT_W: f32 = 76.0;
const FIND_BAR_GAP: f32 = 12.0;
const FONT_PX: f32 = 13.0;
const SMALL_PX: f32 = 11.5;

/// Focusable text field inside [`FindBar`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FindBarField {
    Query,
    Replace,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TabStop {
    Query,
    Replace,
    Case,
    Word,
    Regex,
    InSelection,
    Previous,
    Next,
    Close,
    ReplaceOne,
    ReplaceAll,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HitTarget {
    Chevron,
    Query,
    Replace,
    Case,
    Word,
    Regex,
    InSelection,
    Previous,
    Next,
    Close,
    ReplaceOne,
    ReplaceAll,
}

#[derive(Clone, Debug, Default)]
struct FieldInput {
    text: String,
    caret: usize,
    anchor: Option<usize>,
}

impl FieldInput {
    fn set(&mut self, text: impl Into<String>) {
        self.text = text.into();
        self.caret = self.text.len();
        self.anchor = None;
    }

    fn select_all(&mut self) {
        if self.text.is_empty() {
            self.caret = 0;
            self.anchor = None;
        } else {
            self.anchor = Some(0);
            self.caret = self.text.len();
        }
    }

    fn selection(&self) -> Option<(usize, usize)> {
        let a = self.anchor?;
        if a == self.caret {
            None
        } else {
            Some((a.min(self.caret), a.max(self.caret)))
        }
    }

    fn selected_text(&self) -> Option<&str> {
        let (lo, hi) = self.selection()?;
        self.text.get(lo..hi)
    }

    fn delete_selection(&mut self) -> bool {
        let Some((lo, hi)) = self.selection() else {
            return false;
        };
        if self.text.is_char_boundary(lo) && self.text.is_char_boundary(hi) {
            self.text.drain(lo..hi);
            self.caret = lo;
            self.anchor = None;
            return true;
        }
        false
    }

    fn insert(&mut self, incoming: &str) -> bool {
        let clean: String = incoming
            .chars()
            .filter(|c| !c.is_control() && !matches!(c, '\r' | '\n'))
            .collect();
        if clean.is_empty() {
            return false;
        }
        self.delete_selection();
        let at = clamp_char_boundary(&self.text, self.caret);
        self.text.insert_str(at, &clean);
        self.caret = at + clean.len();
        self.anchor = None;
        true
    }

    fn backspace(&mut self) -> bool {
        if self.delete_selection() {
            return true;
        }
        if self.caret == 0 {
            return false;
        }
        let prev = prev_char_boundary(&self.text, self.caret);
        self.text.drain(prev..self.caret);
        self.caret = prev;
        self.anchor = None;
        true
    }

    fn delete(&mut self) -> bool {
        if self.delete_selection() {
            return true;
        }
        if self.caret >= self.text.len() {
            return false;
        }
        let next = next_char_boundary(&self.text, self.caret);
        self.text.drain(self.caret..next);
        self.anchor = None;
        true
    }

    fn move_left(&mut self, extend: bool) {
        if !extend && let Some((lo, _)) = self.selection() {
            self.caret = lo;
            self.anchor = None;
            return;
        }
        if extend && self.anchor.is_none() {
            self.anchor = Some(self.caret);
        }
        self.caret = prev_char_boundary(&self.text, self.caret);
        if !extend {
            self.anchor = None;
        }
    }

    fn move_right(&mut self, extend: bool) {
        if !extend && let Some((_, hi)) = self.selection() {
            self.caret = hi;
            self.anchor = None;
            return;
        }
        if extend && self.anchor.is_none() {
            self.anchor = Some(self.caret);
        }
        self.caret = next_char_boundary(&self.text, self.caret);
        if !extend {
            self.anchor = None;
        }
    }

    fn move_home(&mut self, extend: bool) {
        if extend && self.anchor.is_none() {
            self.anchor = Some(self.caret);
        }
        self.caret = 0;
        if !extend {
            self.anchor = None;
        }
    }

    fn move_end(&mut self, extend: bool) {
        if extend && self.anchor.is_none() {
            self.anchor = Some(self.caret);
        }
        self.caret = self.text.len();
        if !extend {
            self.anchor = None;
        }
    }
}

struct FindBarLayout {
    panel: Rect,
    chevron: Rect,
    query: Rect,
    btn_case: Rect,
    btn_word: Rect,
    btn_regex: Rect,
    btn_in_sel: Rect,
    count: Rect,
    btn_prev: Rect,
    btn_next: Rect,
    btn_close: Rect,
    replace_input: Option<Rect>,
    btn_replace_one: Option<Rect>,
    btn_replace_all: Option<Rect>,
}

/// Overlay Find & Replace bar for the active `crate::editor::Editor` tab.
///
/// Cheap and side-effect-free on construction; holds only UI query/option/selection state and
/// delegates all buffer reads, searches, and edits to `Editor`.
#[derive(Clone, Debug, Default)]
pub struct FindBar {
    visible: bool,
    replace_visible: bool,
    focused_field: Option<FindBarField>,
    focus_stop: Option<TabStop>,
    query: FieldInput,
    replace: FieldInput,
    options: FindOptions,
    in_selection: bool,
    find_start: Option<TextPosition>,
    selection_scope: Option<(TextPosition, TextPosition)>,
    match_count: usize,
    current_index: Option<usize>,
    error: Option<String>,
    notice: Option<(String, bool)>,
    active_tab: Option<TabId>,
    hover: Option<HitTarget>,
}

impl FindBar {
    pub fn new() -> Self {
        Self::default()
    }

    // --- Accessors ---

    pub fn is_open(&self) -> bool {
        self.visible
    }

    pub fn is_replace_open(&self) -> bool {
        self.replace_visible
    }

    pub fn is_focused(&self) -> bool {
        self.visible && self.focused_field.is_some()
    }

    pub fn focused_field(&self) -> Option<FindBarField> {
        self.focused_field
    }

    pub fn query(&self) -> &str {
        &self.query.text
    }

    pub fn replace_text(&self) -> &str {
        &self.replace.text
    }

    pub fn options(&self) -> FindOptions {
        self.options
    }

    pub fn in_selection(&self) -> bool {
        self.in_selection
    }

    /// Position where the search began when opened or last stepped (`HexCodeEditing.findStart`).
    pub fn find_start(&self) -> Option<TextPosition> {
        self.find_start
    }

    pub fn match_count(&self) -> usize {
        self.match_count
    }

    /// 1-based index of the currently selected match, if any.
    pub fn current_match_number(&self) -> Option<usize> {
        self.current_index.map(|i| i + 1)
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Drains the latest status notice (message, is_error) produced by find/replace actions.
    pub fn take_notice(&mut self) -> Option<(String, bool)> {
        self.notice.take()
    }

    /// Formatted match readout matching C# `FindBar` (`"3 of 17"`, `"No results"`, error, or `""`).
    pub fn count_label(&self) -> String {
        if self.error.is_some() {
            return "Bad regex".to_owned();
        }
        if self.query.text.is_empty() {
            return String::new();
        }
        if self.match_count == 0 {
            return "No results".to_owned();
        }
        match self.current_index {
            Some(idx) => format!("{} of {}", idx + 1, self.match_count),
            None => format!("{} found", self.match_count),
        }
    }

    // --- Open / close / options ---

    /// Opens the Find Bar for `Ctrl+F` (preserving replace visibility if already open).
    pub fn open_find(&mut self, editor: &mut Editor) {
        self.open(editor, self.visible && self.replace_visible);
    }

    /// Opens the Find Bar with its Replace row expanded (`Ctrl+H`).
    pub fn open_replace(&mut self, editor: &mut Editor) {
        self.open(editor, true);
    }

    /// Opens the Find Bar against `editor`, seeding the query from a single-line selection or
    /// scoping to a multi-line selection (matching C# `HexCodeEditing.OpenFindBar`).
    pub fn open(&mut self, editor: &mut Editor, replacing: bool) {
        let Some(tab) = editor.active_tab() else {
            self.visible = false;
            return;
        };
        let doc = tab.document();
        let tab_id = tab.id();
        let has_sel = doc.has_selection();
        let sel_start = doc.selection_start();
        let sel_end = doc.selection_end();
        let selected = if has_sel {
            doc.selected_text()
        } else {
            String::new()
        };

        let on_existing_match =
            self.visible && !self.query.text.is_empty() && self.current_index.is_some();
        if has_sel && sel_start.line == sel_end.line && !selected.is_empty() && !on_existing_match {
            let seed = if self.options.regex {
                regex::escape(&selected)
            } else {
                selected
            };
            self.query.set(seed);
            self.in_selection = false;
            self.selection_scope = None;
        } else if has_sel && sel_start.line != sel_end.line {
            self.in_selection = true;
            self.selection_scope = Some((sel_start, sel_end));
        }

        self.find_start = Some(sel_start);
        self.active_tab = Some(tab_id);
        self.visible = true;
        self.replace_visible = replacing;
        self.focused_field = Some(FindBarField::Query);
        self.focus_stop = Some(TabStop::Query);
        self.query.select_all();

        editor.open_find(replacing);
        self.push_to_editor(editor);
        self.refresh_count(editor);
    }

    /// Closes the Find Bar and clears editor search highlights (`Escape` / close button).
    pub fn close(&mut self, editor: &mut Editor) {
        self.visible = false;
        self.focused_field = None;
        self.focus_stop = None;
        self.hover = None;
        self.error = None;
        self.selection_scope = None;
        self.in_selection = false;
        editor.set_find_query("", "", self.options, false);
        editor.close_find();
    }

    pub fn set_replace_open(&mut self, editor: &mut Editor, open: bool) {
        self.replace_visible = open;
        if open && self.visible && self.focused_field != Some(FindBarField::Query) {
            self.focused_field = Some(FindBarField::Replace);
            self.focus_stop = Some(TabStop::Replace);
        }
        if self.visible {
            editor.open_find(open);
            self.push_to_editor(editor);
            self.refresh_count(editor);
        }
    }

    pub fn set_query(&mut self, editor: &mut Editor, query: impl Into<String>) {
        self.query.set(query);
        if self.visible {
            self.push_to_editor(editor);
            self.refresh_count(editor);
        }
    }

    pub fn set_replace_text(&mut self, editor: &mut Editor, text: impl Into<String>) {
        self.replace.set(text);
        if self.visible {
            self.push_to_editor(editor);
        }
    }

    /// Updates options (e.g. when synchronized with workspace `SearchState`).
    pub fn set_options(&mut self, editor: &mut Editor, options: FindOptions) {
        if self.options == options {
            return;
        }
        self.options = options;
        if self.visible {
            self.push_to_editor(editor);
            self.refresh_count(editor);
        }
    }

    pub fn toggle_match_case(&mut self, editor: &mut Editor) {
        self.options.match_case = !self.options.match_case;
        if self.visible {
            self.push_to_editor(editor);
            self.refresh_count(editor);
        }
    }

    pub fn toggle_whole_word(&mut self, editor: &mut Editor) {
        self.options.whole_word = !self.options.whole_word;
        if self.visible {
            self.push_to_editor(editor);
            self.refresh_count(editor);
        }
    }

    pub fn toggle_regex(&mut self, editor: &mut Editor) {
        self.options.regex = !self.options.regex;
        if self.visible {
            self.push_to_editor(editor);
            self.refresh_count(editor);
        }
    }

    pub fn toggle_in_selection(&mut self, editor: &mut Editor) {
        if self.in_selection {
            self.in_selection = false;
            self.selection_scope = None;
        } else if let Some(tab) = editor.active_tab()
            && tab.document().has_selection()
        {
            let doc = tab.document();
            self.in_selection = true;
            self.selection_scope = Some((doc.selection_start(), doc.selection_end()));
        }
        if self.visible {
            self.push_to_editor(editor);
            self.refresh_count(editor);
        }
    }

    // --- Navigation & Replace ---

    /// Steps to the next (`forward = true`) or previous (`forward = false`) match.
    pub fn find_step(&mut self, editor: &mut Editor, forward: bool) -> bool {
        if self.query.text.is_empty() {
            if !self.visible {
                self.open_find(editor);
            }
            return false;
        }
        self.push_to_editor(editor);
        let found = editor.find_next(forward);
        self.refresh_count(editor);
        if !found {
            let msg = if let Some(err) = &self.error {
                (format!("Invalid regex '{}': {err}", self.query.text), true)
            } else {
                let file = editor
                    .active_tab()
                    .map(|t| t.name().to_owned())
                    .unwrap_or_default();
                (
                    format!("No matches for '{}' in {file}", self.query.text),
                    true,
                )
            };
            self.notice = Some(msg);
        } else if let Some(tab) = editor.active_tab() {
            self.find_start = Some(tab.document().selection_start());
        }
        found
    }

    /// Replaces the current match in the active tab (no-op on read-only tabs).
    pub fn replace_one(&mut self, editor: &mut Editor) -> bool {
        if self.query.text.is_empty() {
            return false;
        }
        if editor.active_tab().is_none_or(|t| t.is_read_only()) {
            self.notice = Some(("Document is read-only".to_owned(), true));
            return false;
        }
        self.push_to_editor(editor);
        let replaced = editor.replace_next();
        if let Some(tab) = editor.active_tab() {
            self.find_start = Some(tab.document().selection_start());
        }
        self.refresh_count(editor);
        replaced
    }

    /// Replaces every match in the active tab (respecting `in_selection` and read-only guard).
    pub fn replace_all(&mut self, editor: &mut Editor) -> usize {
        if self.query.text.is_empty() {
            return 0;
        }
        if editor.active_tab().is_none_or(|t| t.is_read_only()) {
            self.notice = Some(("Document is read-only".to_owned(), true));
            return 0;
        }
        self.push_to_editor(editor);
        let count = editor.replace_all();
        let file = editor
            .active_tab()
            .map(|t| t.name().to_owned())
            .unwrap_or_default();
        self.notice = Some(if count > 0 {
            let word = if count == 1 { "match" } else { "matches" };
            (
                format!("Replaced {count} {word} for '{}'", self.query.text),
                false,
            )
        } else {
            (
                format!("No matches for '{}' in {file}", self.query.text),
                true,
            )
        });
        self.refresh_count(editor);
        count
    }

    /// Keeps the bar synchronized when the user switches tabs or edits the document.
    pub fn sync_with_editor(&mut self, editor: &mut Editor) {
        if !self.visible {
            return;
        }
        let Some(tab) = editor.active_tab() else {
            self.close(editor);
            return;
        };
        let tab_id = tab.id();
        if self.active_tab != Some(tab_id) {
            self.active_tab = Some(tab_id);
            self.in_selection = false;
            self.selection_scope = None;
            self.push_to_editor(editor);
        }
        self.refresh_count(editor);
    }

    // --- Clipboard helpers for active field ---

    pub fn copy_selected_field_text(&self) -> Option<String> {
        let field = match self.focused_field? {
            FindBarField::Query => &self.query,
            FindBarField::Replace => &self.replace,
        };
        field.selected_text().map(str::to_owned)
    }

    pub fn cut_selected_field_text(&mut self, editor: &mut Editor) -> Option<String> {
        let text = self.copy_selected_field_text()?;
        let field = match self.focused_field? {
            FindBarField::Query => &mut self.query,
            FindBarField::Replace => &mut self.replace,
        };
        if field.delete_selection() {
            self.push_to_editor(editor);
            self.refresh_count(editor);
        }
        Some(text)
    }

    // --- Input handling ---

    /// Handles global and bar-local key presses. Returns `true` when consumed.
    pub fn handle_key(&mut self, editor: &mut Editor, key: Key, mods: Modifiers) -> bool {
        let primary = mods.primary();

        // Global shortcuts (work even when the bar is closed).
        if primary && !mods.shift && !mods.alt && key == Key::F {
            self.open_find(editor);
            return true;
        }
        if primary && !mods.shift && !mods.alt && key == Key::H {
            self.open_replace(editor);
            return true;
        }
        if !primary && !mods.alt && key == Key::F3 {
            self.find_step(editor, !mods.shift);
            return true;
        }

        if !self.visible {
            return false;
        }

        // Toggle shortcuts while the bar is open (matching C# Alt+C / Alt+W / Alt+R).
        if mods.alt && !primary && !mods.shift {
            match key {
                Key::C => {
                    self.toggle_match_case(editor);
                    return true;
                }
                Key::W => {
                    self.toggle_whole_word(editor);
                    return true;
                }
                Key::R => {
                    self.toggle_regex(editor);
                    return true;
                }
                _ => {}
            }
        }

        // Ctrl+Alt+Enter runs Replace All from inside the bar's input fields.
        if primary
            && mods.alt
            && matches!(key, Key::Enter | Key::KeypadEnter)
            && self.replace_visible
            && self.focused_field.is_some()
        {
            self.replace_all(editor);
            return true;
        }

        if key == Key::Escape {
            self.close(editor);
            return true;
        }

        let Some(active_field) = self.focused_field else {
            return false;
        };

        match key {
            Key::Tab => {
                self.advance_tab(!mods.shift);
                true
            }
            Key::Enter | Key::KeypadEnter => {
                if active_field == FindBarField::Replace {
                    self.replace_one(editor);
                } else {
                    self.find_step(editor, !mods.shift);
                }
                true
            }
            Key::A if primary => {
                self.field_mut(active_field).select_all();
                true
            }
            Key::Backspace => {
                if self.field_mut(active_field).backspace() {
                    self.push_to_editor(editor);
                    self.refresh_count(editor);
                }
                true
            }
            Key::Delete => {
                if self.field_mut(active_field).delete() {
                    self.push_to_editor(editor);
                    self.refresh_count(editor);
                }
                true
            }
            Key::Left => {
                self.field_mut(active_field).move_left(mods.shift);
                true
            }
            Key::Right => {
                self.field_mut(active_field).move_right(mods.shift);
                true
            }
            Key::Home => {
                self.field_mut(active_field).move_home(mods.shift);
                true
            }
            Key::End => {
                self.field_mut(active_field).move_end(mods.shift);
                true
            }
            _ => false,
        }
    }

    pub fn handle_text(&mut self, editor: &mut Editor, text: &str) -> bool {
        let Some(field) = self.focused_field else {
            return false;
        };
        if !self.visible {
            return false;
        }
        if self.field_mut(field).insert(text) {
            self.push_to_editor(editor);
            self.refresh_count(editor);
        }
        true
    }

    pub fn handle_paste(&mut self, editor: &mut Editor, text: &str) -> bool {
        self.handle_text(editor, text)
    }

    pub fn handle_mouse_move(&mut self, host_bounds: Rect, pos: Vec2) {
        if !self.visible {
            self.hover = None;
            return;
        }
        let layout = self.layout(host_bounds);
        self.hover = hit_test(&layout, pos);
    }

    /// Handles pointer-down inside `host_bounds`. Returns `true` if the bar consumed the click.
    pub fn handle_pointer_down(
        &mut self,
        editor: &mut Editor,
        host_bounds: Rect,
        pos: Vec2,
    ) -> bool {
        if !self.visible {
            return false;
        }
        let layout = self.layout(host_bounds);
        if !layout.panel.contains(pos) {
            self.focused_field = None;
            return false;
        }
        let Some(hit) = hit_test(&layout, pos) else {
            return true;
        };
        match hit {
            HitTarget::Chevron => {
                self.set_replace_open(editor, !self.replace_visible);
            }
            HitTarget::Query => {
                self.focused_field = Some(FindBarField::Query);
                self.focus_stop = Some(TabStop::Query);
            }
            HitTarget::Replace => {
                self.focused_field = Some(FindBarField::Replace);
                self.focus_stop = Some(TabStop::Replace);
            }
            HitTarget::Case => self.toggle_match_case(editor),
            HitTarget::Word => self.toggle_whole_word(editor),
            HitTarget::Regex => self.toggle_regex(editor),
            HitTarget::InSelection => self.toggle_in_selection(editor),
            HitTarget::Previous => {
                self.find_step(editor, false);
            }
            HitTarget::Next => {
                self.find_step(editor, true);
            }
            HitTarget::Close => self.close(editor),
            HitTarget::ReplaceOne => {
                self.replace_one(editor);
            }
            HitTarget::ReplaceAll => {
                self.replace_all(editor);
            }
        }
        true
    }

    pub fn cursor_at(&self, host_bounds: Rect, pos: Vec2) -> Option<Cursor> {
        if !self.visible {
            return None;
        }
        let layout = self.layout(host_bounds);
        if !layout.panel.contains(pos) {
            return None;
        }
        match hit_test(&layout, pos) {
            Some(HitTarget::Query | HitTarget::Replace) => Some(Cursor::Text),
            Some(_) => Some(Cursor::Pointer),
            None => Some(Cursor::Default),
        }
    }

    pub fn bar_bounds(&self, host_bounds: Rect) -> Option<Rect> {
        self.visible.then(|| self.layout(host_bounds).panel)
    }

    // --- Painting ---

    /// Paints the Find/Replace bar anchored top-right inside `host_bounds`.
    pub fn paint(&self, canvas: &mut Canvas, font: &Font, theme: &Theme, host_bounds: Rect) {
        if !self.visible {
            return;
        }
        let l = self.layout(host_bounds);

        // Card background + outline (mirrors find_bar.hor rounded overlay).
        canvas.rounded_rect(l.panel, 8.0, theme.elevated);
        canvas.stroke_rect(l.panel, 8.0, 1.0, theme.border);

        paint_bar_btn(
            canvas,
            font,
            theme,
            l.chevron,
            if self.replace_visible { "v" } else { ">" },
            self.replace_visible,
            self.hover == Some(HitTarget::Chevron),
        );
        paint_field(
            canvas,
            font,
            theme,
            l.query,
            &self.query,
            "Find",
            self.focused_field == Some(FindBarField::Query),
            self.error.is_some(),
        );
        paint_bar_btn(
            canvas,
            font,
            theme,
            l.btn_case,
            "Aa",
            self.options.match_case,
            self.hover == Some(HitTarget::Case),
        );
        paint_bar_btn(
            canvas,
            font,
            theme,
            l.btn_word,
            "ab",
            self.options.whole_word,
            self.hover == Some(HitTarget::Word),
        );
        paint_bar_btn(
            canvas,
            font,
            theme,
            l.btn_regex,
            ".*",
            self.options.regex,
            self.hover == Some(HitTarget::Regex),
        );
        paint_bar_btn(
            canvas,
            font,
            theme,
            l.btn_in_sel,
            "=",
            self.in_selection,
            self.hover == Some(HitTarget::InSelection),
        );

        let count_text = self.count_label();
        if !count_text.is_empty() {
            let color = if self.error.is_some() || self.match_count == 0 {
                theme.danger
            } else {
                theme.muted
            };
            canvas.clipped(l.count, |c| {
                c.text(
                    font,
                    &count_text,
                    Vec2::new(l.count.x + 4.0, l.count.y + 6.0),
                    SMALL_PX,
                    color,
                );
            });
        }

        paint_bar_btn(
            canvas,
            font,
            theme,
            l.btn_prev,
            "^",
            false,
            self.hover == Some(HitTarget::Previous),
        );
        paint_bar_btn(
            canvas,
            font,
            theme,
            l.btn_next,
            "v",
            false,
            self.hover == Some(HitTarget::Next),
        );
        paint_bar_btn(
            canvas,
            font,
            theme,
            l.btn_close,
            "x",
            false,
            self.hover == Some(HitTarget::Close),
        );

        if let (Some(rep), Some(one), Some(all)) =
            (l.replace_input, l.btn_replace_one, l.btn_replace_all)
        {
            paint_field(
                canvas,
                font,
                theme,
                rep,
                &self.replace,
                "Replace",
                self.focused_field == Some(FindBarField::Replace),
                false,
            );
            paint_bar_btn(
                canvas,
                font,
                theme,
                one,
                "1",
                false,
                self.hover == Some(HitTarget::ReplaceOne),
            );
            paint_bar_btn(
                canvas,
                font,
                theme,
                all,
                "All",
                false,
                self.hover == Some(HitTarget::ReplaceAll),
            );
        }
    }

    // --- Internals ---

    fn field_mut(&mut self, field: FindBarField) -> &mut FieldInput {
        match field {
            FindBarField::Query => &mut self.query,
            FindBarField::Replace => &mut self.replace,
        }
    }

    fn advance_tab(&mut self, forward: bool) {
        let stops: &[TabStop] = if self.replace_visible {
            // VS Code order matching C# OrderFindTabs: find -> replace -> toggles -> nav -> close -> replace buttons.
            &[
                TabStop::Query,
                TabStop::Replace,
                TabStop::Case,
                TabStop::Word,
                TabStop::Regex,
                TabStop::InSelection,
                TabStop::Previous,
                TabStop::Next,
                TabStop::Close,
                TabStop::ReplaceOne,
                TabStop::ReplaceAll,
            ]
        } else {
            &[
                TabStop::Query,
                TabStop::Case,
                TabStop::Word,
                TabStop::Regex,
                TabStop::InSelection,
                TabStop::Previous,
                TabStop::Next,
                TabStop::Close,
            ]
        };
        let cur = self
            .focus_stop
            .and_then(|s| stops.iter().position(|&item| item == s))
            .unwrap_or(0);
        let next = if forward {
            (cur + 1) % stops.len()
        } else if cur == 0 {
            stops.len() - 1
        } else {
            cur - 1
        };
        let stop = stops[next];
        self.focus_stop = Some(stop);
        self.focused_field = match stop {
            TabStop::Query => {
                self.query.select_all();
                Some(FindBarField::Query)
            }
            TabStop::Replace => {
                self.replace.select_all();
                Some(FindBarField::Replace)
            }
            _ => Some(FindBarField::Query),
        };
    }

    fn push_to_editor(&mut self, editor: &mut Editor) {
        editor.set_find_query(
            &self.query.text,
            &self.replace.text,
            self.options,
            self.in_selection,
        );
    }

    fn refresh_count(&mut self, editor: &Editor) {
        self.error = None;
        self.match_count = 0;
        self.current_index = None;
        if self.query.text.is_empty() {
            return;
        }
        let Some(tab) = editor.active_tab() else {
            return;
        };
        let doc = tab.document();
        if let Some(err) = doc.find_error() {
            self.error = Some(err.to_owned());
            return;
        }
        let compiled = if self.options.regex {
            match build_regex(&self.query.text, self.options) {
                Ok(re) => Some(re),
                Err(err) => {
                    self.error = Some(err);
                    return;
                }
            }
        } else {
            None
        };

        let sel_start = doc.selection_start();
        let sel_end = doc.selection_end();
        let mut line_hits = Vec::new();
        let mut total = 0usize;
        let mut current = None;

        let (lo_line, hi_line) = match (self.in_selection, self.selection_scope) {
            (true, Some((lo, hi))) => (lo.line, hi.line.min(doc.lines().len().saturating_sub(1))),
            _ => (0, doc.lines().len().saturating_sub(1)),
        };

        for line_idx in lo_line..=hi_line {
            let Some(line) = doc.lines().get(line_idx) else {
                continue;
            };
            all_matches_into(
                line,
                &self.query.text,
                self.options,
                compiled.as_ref(),
                &mut line_hits,
            );
            for &(col, len) in &line_hits {
                if self.in_selection
                    && let Some((lo, hi)) = self.selection_scope
                    && ((line_idx == lo.line && col < lo.column)
                        || (line_idx == hi.line && col + len > hi.column))
                {
                    continue;
                }
                if doc.has_selection()
                    && sel_start.line == line_idx
                    && sel_start.column == col
                    && sel_end.line == line_idx
                    && sel_end.column == col + len
                {
                    current = Some(total);
                }
                total += 1;
            }
        }

        self.match_count = total;
        self.current_index = current;
    }

    fn layout(&self, host: Rect) -> FindBarLayout {
        let fixed_w = BTN_W * 8.0 + COUNT_W + ROW_GAP * 9.0 + BAR_PAD * 2.0;
        let avail_w = (host.width - FIND_BAR_GAP * 2.0).max(160.0);
        let input_w = (avail_w - fixed_w).clamp(80.0, WIDE_INPUT_W);
        let panel_w = (input_w + fixed_w).min(avail_w);
        let panel_h = if self.replace_visible {
            INPUT_H * 2.0 + BAR_GAP + BAR_PAD * 2.0
        } else {
            INPUT_H + BAR_PAD * 2.0
        };
        let panel = Rect::new(
            (host.right() - FIND_BAR_GAP - panel_w).max(host.x + 4.0),
            host.y + 8.0,
            panel_w,
            panel_h,
        );

        let y0 = panel.y + BAR_PAD;
        let mut x = panel.x + BAR_PAD;
        let chevron = Rect::new(x, y0, BTN_W, INPUT_H);
        x += BTN_W + ROW_GAP;
        let query = Rect::new(x, y0, input_w, INPUT_H);
        x += input_w + ROW_GAP;
        let btn_case = Rect::new(x, y0, BTN_W, INPUT_H);
        x += BTN_W + ROW_GAP;
        let btn_word = Rect::new(x, y0, BTN_W, INPUT_H);
        x += BTN_W + ROW_GAP;
        let btn_regex = Rect::new(x, y0, BTN_W, INPUT_H);
        x += BTN_W + ROW_GAP;
        let btn_in_sel = Rect::new(x, y0, BTN_W, INPUT_H);
        x += BTN_W + ROW_GAP;
        let count = Rect::new(x, y0, COUNT_W, INPUT_H);
        x += COUNT_W + ROW_GAP;
        let btn_prev = Rect::new(x, y0, BTN_W, INPUT_H);
        x += BTN_W + ROW_GAP;
        let btn_next = Rect::new(x, y0, BTN_W, INPUT_H);
        x += BTN_W + ROW_GAP;
        let btn_close = Rect::new(x, y0, BTN_W, INPUT_H);

        let (replace_input, btn_replace_one, btn_replace_all) = if self.replace_visible {
            let y1 = y0 + INPUT_H + BAR_GAP;
            let rx = panel.x + BAR_PAD + BTN_W + ROW_GAP;
            let rep = Rect::new(rx, y1, input_w, INPUT_H);
            let one = Rect::new(rep.right() + ROW_GAP, y1, BTN_W, INPUT_H);
            let all = Rect::new(one.right() + ROW_GAP, y1, BTN_W + 6.0, INPUT_H);
            (Some(rep), Some(one), Some(all))
        } else {
            (None, None, None)
        };

        FindBarLayout {
            panel,
            chevron,
            query,
            btn_case,
            btn_word,
            btn_regex,
            btn_in_sel,
            count,
            btn_prev,
            btn_next,
            btn_close,
            replace_input,
            btn_replace_one,
            btn_replace_all,
        }
    }
}

fn hit_test(l: &FindBarLayout, pos: Vec2) -> Option<HitTarget> {
    if l.chevron.contains(pos) {
        return Some(HitTarget::Chevron);
    }
    if l.query.contains(pos) {
        return Some(HitTarget::Query);
    }
    if l.btn_case.contains(pos) {
        return Some(HitTarget::Case);
    }
    if l.btn_word.contains(pos) {
        return Some(HitTarget::Word);
    }
    if l.btn_regex.contains(pos) {
        return Some(HitTarget::Regex);
    }
    if l.btn_in_sel.contains(pos) {
        return Some(HitTarget::InSelection);
    }
    if l.btn_prev.contains(pos) {
        return Some(HitTarget::Previous);
    }
    if l.btn_next.contains(pos) {
        return Some(HitTarget::Next);
    }
    if l.btn_close.contains(pos) {
        return Some(HitTarget::Close);
    }
    if l.replace_input.is_some_and(|r| r.contains(pos)) {
        return Some(HitTarget::Replace);
    }
    if l.btn_replace_one.is_some_and(|r| r.contains(pos)) {
        return Some(HitTarget::ReplaceOne);
    }
    if l.btn_replace_all.is_some_and(|r| r.contains(pos)) {
        return Some(HitTarget::ReplaceAll);
    }
    None
}

fn paint_field(
    canvas: &mut Canvas,
    font: &Font,
    theme: &Theme,
    rect: Rect,
    field: &FieldInput,
    placeholder: &str,
    focused: bool,
    is_error: bool,
) {
    let border = if is_error {
        theme.danger
    } else if focused {
        theme.accent
    } else {
        theme.border
    };
    canvas.rounded_rect(rect, 4.0, theme.surface);
    canvas.stroke_rect(rect, 4.0, 1.0, border);
    let inner = Rect::new(
        rect.x + 6.0,
        rect.y + 3.0,
        (rect.width - 12.0).max(8.0),
        rect.height - 6.0,
    );
    canvas.clipped(inner, |c| {
        if field.text.is_empty() {
            c.text(
                font,
                placeholder,
                Vec2::new(inner.x, inner.y + 3.0),
                FONT_PX,
                theme.muted,
            );
        } else {
            if focused
                && let Some((lo, hi)) = field.selection()
                && field.text.is_char_boundary(lo)
                && field.text.is_char_boundary(hi)
            {
                let x0 = inner.x + font.measure(&field.text[..lo], FONT_PX).x;
                let w = font.measure(&field.text[lo..hi], FONT_PX).x.max(2.0);
                c.fill_rect(
                    Rect::new(x0, inner.y + 1.0, w, inner.height - 2.0),
                    theme.selection,
                );
            }
            c.text(
                font,
                &field.text,
                Vec2::new(inner.x, inner.y + 3.0),
                FONT_PX,
                theme.text,
            );
        }
        if focused {
            let caret_byte = clamp_char_boundary(&field.text, field.caret);
            let cx = inner.x + font.measure(&field.text[..caret_byte], FONT_PX).x;
            c.fill_rect(
                Rect::new(cx, inner.y + 2.0, 1.5, inner.height - 4.0),
                theme.accent,
            );
        }
    });
}

fn paint_bar_btn(
    canvas: &mut Canvas,
    font: &Font,
    theme: &Theme,
    rect: Rect,
    label: &str,
    active: bool,
    hovered: bool,
) {
    if active {
        canvas.rounded_rect(rect, 4.0, theme.accent.with_alpha(0.26));
        canvas.stroke_rect(rect, 4.0, 1.0, theme.accent.with_alpha(0.75));
    } else if hovered {
        canvas.rounded_rect(rect, 4.0, theme.hover);
    }
    let color = if active {
        theme.accent
    } else if hovered {
        theme.text
    } else {
        theme.muted.with_alpha(0.95)
    };
    let sz = font.measure(label, SMALL_PX);
    canvas.text(
        font,
        label,
        Vec2::new(
            rect.x + (rect.width - sz.x) * 0.5,
            rect.y + (rect.height - sz.y) * 0.5,
        ),
        SMALL_PX,
        color,
    );
}

fn clamp_char_boundary(s: &str, mut byte: usize) -> usize {
    byte = byte.min(s.len());
    while byte > 0 && !s.is_char_boundary(byte) {
        byte -= 1;
    }
    byte
}

fn prev_char_boundary(s: &str, byte: usize) -> usize {
    let cur = clamp_char_boundary(s, byte);
    s[..cur]
        .char_indices()
        .next_back()
        .map_or(0, |(idx, _)| idx)
}

fn next_char_boundary(s: &str, byte: usize) -> usize {
    let cur = clamp_char_boundary(s, byte);
    s[cur..]
        .chars()
        .next()
        .map_or(s.len(), |ch| cur + ch.len_utf8())
}
