//! The view Search of the side panel, after sheet 10 of the look: the two fields, one line that says what there is, and the
//! hits by their files, each in the font and the colors of the code, with what comes in its place.
//!
//! The host hands in the folders and the texts of the open files with [`SearchPanel::tick`] and takes what is to be done from
//! [`SearchPanel::drain_actions`].

use super::{Excludes, FileGroup, OpenResult, OpenText, SEARCH_DEBOUNCE_SECS, SearchResult, SearchState};
use crate::bridge::AppAction;
use horizon_ui::look::parts::{self, Face, Variant};
use horizon_ui::look::{Icon, State, corner, files, height, icon, line, space, text};
use crate::words::counted;
use glam::Vec2;
use horizon_core::{Color, Rect};
use horizon_graphics::{Canvas, Font, TextOptions};
use horizon_input::{Event, InputEvent, Key, Modifiers, MouseButton, Phase, ScrollUnit};
use horizon_syntax::{Highlighter, LineState, SyntaxSpan};
use horizon_ui::recalled::{self, Recall, Recalled};
use horizon_ui::settings::LineEdit;
use horizon_ui::{Action, Cursor, EventCtx, Paint, Theme, Widget};
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::LazyLock;

/// A field and the switches beside it.
const FIELD: f32 = 26.0;
const ROW: f32 = 28.0;
/// From the edges to the fields.
const SIDE: f32 = 12.0;
/// The words before the fields for files.
const LABEL: f32 = 44.0;
/// The room of a line's number, which grows with it.
const NUMBER: f32 = 28.0;
/// The cross that takes a hit or a file off the list.
const CROSS: f32 = 26.0;
/// How soon a second click on a hit has to follow the first, in seconds.
const DOUBLE_CLICK_SECS: f64 = 0.5;
/// So many lines keep their colors. The list is drawn from them without reading a line again.
const MOST_COLORED: usize = 512;

static CODE: LazyLock<Font> = LazyLock::new(Font::mono);
static WORDS: LazyLock<Font> = LazyLock::new(Font::ui);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SearchField {
    Query,
    Replace,
    Include,
    Exclude,
}

/// What can be pressed beside the fields and the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Press {
    Case,
    Word,
    Regex,
    KeepCase,
    OpenFiles,
    Scope,
    OneText,
    ReplaceAll,
    Replace,
    Cancel,
}

impl Press {
    /// The letter that does the same with Alt.
    const fn key(self) -> Option<Key> {
        match self {
            Self::Case => Some(Key::C),
            Self::Word => Some(Key::W),
            Self::Regex => Some(Key::R),
            Self::KeepCase => Some(Key::P),
            Self::OpenFiles => Some(Key::O),
            _ => None,
        }
    }

    const fn says(self) -> &'static str {
        match self {
            Self::Case => "Upper and lower case count (Alt+C)",
            Self::Word => "Whole words only (Alt+W)",
            Self::Regex => "Regular expression (Alt+R)",
            Self::KeepCase => "Keep the capitals of what is replaced (Alt+P)",
            Self::OpenFiles => "Only the files that are open (Alt+O)",
            Self::Scope => "Which files are searched",
            Self::OneText => "Open all hits in one text",
            Self::ReplaceAll => "Asks first",
            Self::Replace | Self::Cancel => "",
        }
    }
}

/// What a row of the list shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TreeRow {
    /// The file with this place among the files.
    File(usize),
    /// A hit: its file, its place in it, and its place among all hits.
    Match { group: usize, item: usize, flat: usize },
}

/// Where everything is. It is made anew for each frame and each press.
struct Places {
    head: Rect,
    fields: Vec<(SearchField, Rect)>,
    buttons: Vec<(Press, Rect)>,
    says: Vec<Range>,
    said: Rect,
    /// The question before everything is replaced, and its lines.
    asks: Option<(Rect, String, Vec<Range>)>,
    tree: Rect,
}

type Range = std::ops::Range<usize>;

/// The lines on the screen with their colors, by the ending of their file and their text.
type Colored = HashMap<(String, String), Rc<[SyntaxSpan]>>;

pub struct SearchPanel {
    state: SearchState,
    /// The four fields. What the state holds counts, a field takes it over when it is something else.
    lines: [LineEdit; 4],
    /// The field with the keyboard. `None` when the list has it.
    focused_field: Option<SearchField>,
    /// The field whose text the pointer is marking.
    marking: Option<SearchField>,
    /// Where the two upper fields are in what they had before.
    recall: [Recall; 2],
    scroll_y: f32,
    scroll_ease: horizon_ui::motion::ScrollEase,
    pointer: Option<Vec2>,
    /// The hit that was clicked last, and when, for a double click.
    last_click: Option<(usize, f64)>,
    /// Enter was pressed, or something else that begins a search in the next tick.
    pending_search: bool,
    pending_confirm_exec: bool,
    colored: RefCell<Colored>,
}

impl Default for SearchPanel {
    fn default() -> Self {
        Self::new()
    }
}

impl SearchPanel {
    pub fn new() -> Self {
        Self {
            state: SearchState::new(),
            lines: Default::default(),
            focused_field: None,
            marking: None,
            recall: Default::default(),
            scroll_y: 0.0,
            scroll_ease: horizon_ui::motion::ScrollEase::new(),
            pointer: None,
            last_click: None,
            pending_search: false,
            pending_confirm_exec: false,
            colored: RefCell::default(),
        }
    }

    pub fn state(&self) -> &SearchState {
        &self.state
    }

    pub fn state_mut(&mut self) -> &mut SearchState {
        &mut self.state
    }

    /// Applies other rules for files that are left out (see [`SearchState::set_excludes`]). The same rules keep the hits.
    pub fn set_excludes(&mut self, excludes: Excludes) {
        if self.state.excludes() == &excludes {
            return;
        }
        self.state.set_excludes(excludes);
        self.scroll_y = 0.0;
    }

    pub fn drain_actions(&mut self) -> Vec<AppAction> {
        self.state.drain_actions()
    }

    /// Goes to the next hit or to the one before, wherever the keyboard is. `bounds` is where the panel is.
    pub fn step(&mut self, forward: bool, bounds: Rect) -> bool {
        let goes = self.state.step(forward);
        let tree = self.places(bounds).tree;
        self.reveal_selected(tree);
        goes
    }

    /// `true` once after "Replace" was pressed under the question. The host then calls `state_mut().confirm_replace_all(...)`
    /// with the texts of the open files.
    pub fn take_confirmed_replace_all(&mut self) -> bool {
        std::mem::take(&mut self.pending_confirm_exec)
    }

    /// Whether [`Self::tick`] or one of the calls that take what the user asked for has anything to
    /// do: a search waiting to start or running, a confirmed Replace All, or actions for the host.
    #[must_use]
    pub fn wants_tick(&self) -> bool {
        self.pending_search
            || self.pending_confirm_exec
            || self.state.debounce_remaining.is_some()
            || self.state.runner.is_running()
            || self.state.has_actions()
    }

    /// Begins a search that was asked for or typed a moment ago, and takes over what the running one has found.
    pub fn tick(&mut self, dt: f32, roots: &[PathBuf], open_buffers: &HashMap<String, OpenText>) -> bool {
        let mut changed = false;
        if std::mem::take(&mut self.pending_search) {
            self.search_now(roots, open_buffers);
            changed = true;
        }
        changed |= self.state.tick(dt, roots, open_buffers);
        changed
    }

    /// Puts the text cursor into the upper field with what is in it selected. The host still has to give the panel the keyboard.
    pub fn focus_query(&mut self) {
        self.focus_field(SearchField::Query);
    }

    /// The same for the field with what comes in place of a hit.
    pub fn focus_replace(&mut self) {
        self.focus_field(SearchField::Replace);
    }

    pub fn search_now(&mut self, roots: &[PathBuf], open_buffers: &HashMap<String, OpenText>) {
        self.scroll_y = 0.0;
        self.state.search_now(roots, open_buffers);
    }

    // --- The fields ---

    fn text_of(&self, field: SearchField) -> &str {
        match field {
            SearchField::Query => &self.state.query,
            SearchField::Replace => &self.state.replace_text,
            SearchField::Include => &self.state.include_glob,
            SearchField::Exclude => &self.state.exclude_glob,
        }
    }

    fn text_of_mut(&mut self, field: SearchField) -> &mut String {
        match field {
            SearchField::Query => &mut self.state.query,
            SearchField::Replace => &mut self.state.replace_text,
            SearchField::Include => &mut self.state.include_glob,
            SearchField::Exclude => &mut self.state.exclude_glob,
        }
    }

    /// The field as it is drawn, with a text the host may have put into the state since.
    fn line(&self, field: SearchField) -> Cow<'_, LineEdit> {
        let edit = &self.lines[field as usize];
        if edit.text() == self.text_of(field) { Cow::Borrowed(edit) } else { Cow::Owned(LineEdit::new(self.text_of(field))) }
    }

    /// Changes a field, or only its caret, and says whether its text is another one now.
    fn edit(&mut self, field: SearchField, change: impl FnOnce(&mut LineEdit)) -> bool {
        let mut edit = self.line(field).into_owned();
        change(&mut edit);
        let changed = edit.text() != self.text_of(field);
        if changed {
            edit.text().clone_into(self.text_of_mut(field));
            self.state.pending_confirm = None;
            if field != SearchField::Replace {
                self.state.debounce_remaining = Some(SEARCH_DEBOUNCE_SECS);
            }
        }
        self.lines[field as usize] = edit;
        changed
    }

    fn focus_field(&mut self, field: SearchField) {
        self.give_keyboard(Some(field));
        self.edit(field, LineEdit::select_all);
    }

    /// To a field, or to the list.
    fn give_keyboard(&mut self, field: Option<SearchField>) {
        self.focused_field = field;
        self.state.is_replacing = field == Some(SearchField::Replace);
    }

    /// Shows what the field with the text cursor had before, or after that. `false` when there is nothing else.
    fn step_back(&mut self, older: bool) -> bool {
        let (field, texts) = match self.focused_field {
            Some(field @ SearchField::Query) => (field, Recalled::Searches),
            Some(field @ SearchField::Replace) => (field, Recalled::Replacements),
            _ => return false,
        };
        let now = self.text_of(field).to_owned();
        let Some(earlier) = self.recall[field as usize].step(texts, &now, older) else {
            return false;
        };
        self.edit(field, |line| line.set_text(earlier));
        true
    }

    /// Notes what is in the fields, so that it can be searched for once more, here or in the find bar of a file.
    fn note(&mut self, replaced: bool) {
        recalled::searched(self.state.query(), self.state.options());
        if replaced {
            Recalled::Replacements.note(self.state.replace_text());
        }
        self.recall = Default::default();
    }

    /// The switches beside the fields, by the letter that Alt turns them with. The find bar has the same ones.
    fn switch(&mut self, key: Key) -> bool {
        match key {
            Key::C => self.state.toggle_match_case(),
            Key::W => self.state.toggle_whole_word(),
            Key::R => self.state.toggle_regex(),
            Key::O => self.state.toggle_only_open(),
            Key::P => {
                self.state.toggle_keep_case();
                return true;
            }
            _ => return false,
        }
        self.pending_search = true;
        true
    }

    fn press(&mut self, ctx: &mut EventCtx, press: Press) {
        if let Some(key) = press.key() {
            self.switch(key);
            return;
        }
        match press {
            Press::Scope => self.state.toggle_scope_expanded(),
            Press::OneText => {
                self.state.request_multibuffer();
                ctx.emit(Action::Pressed);
            }
            Press::ReplaceAll if self.state.can_replace() => {
                self.state.request_replace_all();
                ctx.emit(Action::Pressed);
            }
            Press::Replace => {
                self.pending_confirm_exec = true;
                self.note(true);
                ctx.emit(Action::Pressed);
            }
            Press::Cancel => self.state.cancel_replace_all(),
            _ => {}
        }
    }

    // --- The list ---

    fn max_scroll(&self, view_height: f32) -> f32 {
        (self.row_count() as f32 * ROW - view_height).max(0.0)
    }

    /// Whether no other hit is listed above the selected one.
    fn is_at_first(&self) -> bool {
        let first = (0..self.state.results.len()).find(|index| self.state.is_listed(*index));
        self.state.selected_index.is_none() || self.state.selected_index == first
    }

    /// Takes the selected hit off the list, the next one is selected then.
    fn dismiss_selected(&mut self) -> bool {
        let selected = self.state.selected_index.and_then(|index| self.state.results.get(index));
        let Some((path, line, column)) = selected.map(|hit| (hit.path.clone(), hit.line, hit.column)) else {
            return false;
        };
        self.state.dismiss_result(&path, line, column)
    }

    /// Scrolls the list so that the selected hit is in sight.
    fn reveal_selected(&mut self, tree: Rect) {
        let Some(row) = self.state.selected_index.and_then(|selected| self.row_of(selected)) else {
            return;
        };
        let top = row as f32 * ROW;
        let least = (top + ROW - tree.height).max(0.0);
        self.scroll_y = self.scroll_y.max(least).min(top).clamp(0.0, self.max_scroll(tree.height));
    }

    /// The number of rows: the files, and the hits of those that are open.
    fn row_count(&self) -> usize {
        self.state.groups.iter().map(|group| 1 + group.shown()).sum()
    }

    /// The row of the hit with this place among all hits. `None` where its file is folded up.
    fn row_of(&self, flat: usize) -> Option<usize> {
        let (mut row, mut left) = (0, flat);
        for group in &self.state.groups {
            row += 1;
            if left < group.matches.len() {
                return (!group.collapsed).then_some(row + left);
            }
            left -= group.matches.len();
            row += group.shown();
        }
        None
    }

    /// What the row with this place in the list shows.
    fn row_at(&self, row: usize) -> Option<TreeRow> {
        let (mut left, mut flat) = (row, 0);
        for (at, group) in self.state.groups.iter().enumerate() {
            if left == 0 {
                return Some(TreeRow::File(at));
            }
            left -= 1;
            if left < group.shown() {
                return Some(TreeRow::Match { group: at, item: left, flat: flat + left });
            }
            left -= group.shown();
            flat += group.matches.len();
        }
        None
    }

    /// The row under a point.
    fn row_under(&self, tree: Rect, point: Vec2) -> Option<(usize, TreeRow)> {
        if !tree.contains(point) {
            return None;
        }
        let row = ((point.y - tree.y + self.scroll_y) / ROW).max(0.0) as usize;
        Some((row, self.row_at(row)?))
    }

    fn row_place(&self, tree: Rect, row: usize) -> Rect {
        Rect::new(tree.x, tree.y + row as f32 * ROW - self.scroll_y, tree.width, ROW)
    }

    // --- Where everything is ---

    /// What the line under the fields says, with the time it took.
    fn says(&self) -> String {
        let mut says = self.state.summary_text();
        if let Some(took) = self.state.took.filter(|_| !self.state.is_scanning() && !self.state.results.is_empty()) {
            let took = took.as_secs_f32();
            says += &if took < 1.0 { format!(", {:.0} ms", (took * 1000.0).max(1.0)) } else { format!(", {took:.1} s") };
        }
        says
    }

    /// The button says how many it replaces.
    fn says_replace(&self) -> String {
        match self.state.results.len() {
            0 => "Replace".to_owned(),
            hits => format!("Replace {hits}"),
        }
    }

    fn places(&self, bounds: Rect) -> Places {
        let head = Rect::new(bounds.x, bounds.y, bounds.width, height::HEAD);
        let (mut fields, mut buttons) = (Vec::with_capacity(4), Vec::with_capacity(10));
        let mut line = Rect::new(head.x, head.y, (head.width - space::NEAR).max(0.0), head.height);
        buttons.push((Press::Scope, parts::at_end(&mut line, height::BUTTON)));
        if self.state.can_open_multibuffer() {
            line.width += space::GAP - space::HAIR;
            buttons.push((Press::OneText, parts::at_end(&mut line, height::BUTTON)));
        }

        let (left, right) = (bounds.x + SIDE, bounds.right() - SIDE);
        let mut y = head.bottom() + space::INNER;
        // The buttons of a line stand at its right end, the field has what is left.
        let mut row = |y: f32, from: f32, field: SearchField, beside: &[(Press, f32)]| {
            let mut end = right;
            for (press, wide) in beside.iter().rev() {
                buttons.push((*press, Rect::new(end - wide, y, *wide, FIELD)));
                end -= wide + space::TIGHT;
            }
            fields.push((field, Rect::new(from, y, (end - from).max(40.0), FIELD)));
        };
        row(y, left, SearchField::Query, &[(Press::Case, FIELD), (Press::Word, FIELD), (Press::Regex, FIELD)]);
        y += FIELD + space::NEAR;
        let wide = parts::button_width(&WORDS, Face::text(&self.says_replace()), Variant::Primary);
        let options = self.state.options;
        let keeps_case = options.keep_case || !options.match_case && self.state.replace_text.chars().any(char::is_alphabetic);
        let beside = [(Press::KeepCase, FIELD), (Press::ReplaceAll, wide)];
        row(y, left, SearchField::Replace, if keeps_case { &beside } else { &beside[1..] });
        y += FIELD + space::NEAR;
        if self.state.scope_expanded {
            row(y, left + LABEL, SearchField::Include, &[(Press::OpenFiles, FIELD)]);
            y += FIELD + space::NEAR;
            row(y, left + LABEL, SearchField::Exclude, &[]);
            y += FIELD + space::NEAR;
        }

        let wide = (right - left).max(40.0);
        let (said, small) = (self.says(), WORDS.line_height(text::SIDE).ceil());
        let says = WORDS.wrap(&said, text::SIDE, wide);
        let said = Rect::new(left, y + space::HAIR, wide, says.len() as f32 * small);
        y = said.bottom() + space::GAP;

        let asks = self.state.pending_confirm.as_ref().map(|confirm| {
            let question = confirm.question();
            let lines = WORDS.wrap(&question, text::SIDE, wide - space::GAP * 2.0);
            let high = lines.len() as f32 * small + space::GAP * 3.0 + FIELD;
            let card = Rect::new(left, y, wide, high);
            let mut x = card.x + space::GAP;
            for (press, said) in [(Press::Replace, self.says_replace()), (Press::Cancel, "Cancel".to_owned())] {
                let wide = parts::button_width(&WORDS, Face::text(&said), Variant::Secondary);
                buttons.push((press, Rect::new(x, card.bottom() - space::GAP - FIELD, wide, FIELD)));
                x += wide + space::NEAR;
            }
            y = card.bottom() + space::GAP;
            (card, question, lines)
        });
        let y = y + line::THIN;
        let tree = Rect::new(bounds.x, y, bounds.width, (bounds.bottom() - y).max(0.0));
        Places { head, fields, buttons, says, said, asks, tree }
    }

    /// Where the text of a field stands.
    fn room(field: Rect) -> Rect {
        Rect::new(field.x + space::INNER, field.y, (field.width - space::INNER * 2.0).max(8.0), field.height)
    }

    // --- Painting ---

    fn paint_button(&self, canvas: &mut Canvas, t: &Theme, press: Press, area: Rect) {
        let over = self.pointer.is_some_and(|point| area.contains(point));
        let options = self.state.options;
        let (sign, letters, is_on) = match press {
            Press::Case => (None, "Aa", options.match_case),
            Press::Word => (None, "ab", options.whole_word),
            Press::Regex => (None, ".*", options.regex),
            Press::KeepCase => (None, "AB", options.keep_case),
            Press::OpenFiles => (Some(Icon::FILES), "", self.state.only_open),
            Press::Scope => (Some(Icon::MORE), "", self.state.scope_expanded),
            Press::OneText => (Some(Icon::SPLIT), "", false),
            Press::ReplaceAll => {
                // It is the main thing here once somebody wants something else in place of the hits.
                let weight = if self.state.replace_text.is_empty() { Variant::Secondary } else { Variant::Primary };
                let state = if self.state.can_replace() { State::over(over) } else { State::Off };
                let weight = if state == State::Off { Variant::Secondary } else { weight };
                return parts::button(canvas, &WORDS, t, area, Face::text(&self.says_replace()), weight, state);
            }
            // Files that aren't open are written at once, so neither answer stands out.
            Press::Replace => {
                let says = self.says_replace();
                return parts::button(canvas, &WORDS, t, area, Face::text(&says), Variant::Secondary, State::over(over));
            }
            Press::Cancel => {
                return parts::button(canvas, &WORDS, t, area, Face::text("Cancel"), Variant::Secondary, State::over(over));
            }
        };
        let weight = if is_on { Variant::Chosen } else { Variant::Ghost };
        if let Some(sign) = sign {
            return parts::button(canvas, &WORDS, t, area, Face::icon(sign), weight, State::over(over));
        }
        let ink = match (is_on, over) {
            (true, _) => t.chosen_ink(),
            (false, true) => t.ink(),
            (false, false) => t.quiet(),
        };
        if is_on || over {
            canvas.rounded_rect(area, corner::FIELD, if is_on { t.chosen() } else { t.filled() });
        }
        parts::word_in_middle(canvas, &CODE, area, letters, text::SMALL, ink);
    }

    fn paint_field(&self, canvas: &mut Canvas, t: &Theme, field: SearchField, area: Rect, has_keyboard: bool) {
        let over = self.pointer.is_some_and(|point| area.contains(point));
        parts::field(canvas, t, area, true, State::over(over));
        let (hint, label) = match field {
            SearchField::Query => ("Search", ""),
            SearchField::Replace => ("Replace with", ""),
            SearchField::Include => ("src/**, *.hor", "In"),
            SearchField::Exclude => ("test/**, *.md", "Not in"),
        };
        if !label.is_empty() {
            let place = Rect::new(area.x - LABEL, area.y, LABEL, area.height);
            parts::word(canvas, &WORDS, place, label, text::SIDE, t.quiet());
        }
        let (room, line) = (Self::room(area), self.line(field));
        if has_keyboard {
            parts::ring(canvas, t, area, corner::FIELD);
            parts::typed(canvas, &CODE, t, room, &line, hint, line.scroll);
        } else if line.is_empty() {
            parts::word(canvas, &CODE, room, hint, text::NAME, t.quiet());
        } else {
            parts::word(canvas, &CODE, room, line.text(), text::NAME, t.ink());
        }
        if field == SearchField::Query && self.state.error.is_some() {
            canvas.stroke_rect(area, corner::FIELD, line::THIN, t.wrong());
        }
    }

    /// A file with its folder behind its name, and how many hits it has.
    fn paint_file(&self, canvas: &mut Canvas, t: &Theme, group: &FileGroup, area: Rect, over: bool) {
        parts::row(canvas, t, area, false, if over { 1.0 } else { 0.0 });
        let mut room = Rect::new(area.x + SIDE, area.y, (area.width - SIDE * 2.0).max(0.0), area.height);
        if over {
            Self::paint_cross(canvas, t, area, self.pointer);
            room.width = (area.right() - CROSS - space::NEAR - room.x).max(0.0);
        } else {
            let hits = group.matches.len().to_string();
            room.width = (parts::word_at_end(canvas, &WORDS, room, &hits, text::SIDE, t.quiet()) - space::GAP - room.x).max(0.0);
        }
        parts::fold(canvas, t, Rect::new(room.x, room.y, icon::ARROW, room.height), !group.collapsed);
        let sign = Rect::new(room.x + icon::ARROW + space::NEAR, room.y, icon::USUAL, room.height);
        let (name, folder) = name_and_folder(&group.relative);
        let (kind, _) = files::kind_of(Path::new(name));
        kind.paint(canvas, sign, icon::USUAL, kind.color(t));
        let rest = |x: f32| Rect::new(x, room.y, (room.right() - x).max(0.0), room.height);
        let end = parts::word(canvas, parts::bold(), rest(sign.right() + space::NEAR), name, text::NAME, t.ink());
        parts::word(canvas, &WORDS, rest(end + space::INNER), folder, text::SIDE, t.quiet());
    }

    fn cross(row: Rect) -> Rect {
        Rect::new(row.right() - CROSS - space::TIGHT, row.y + (row.height - CROSS) * 0.5, CROSS, CROSS)
    }

    fn paint_cross(canvas: &mut Canvas, t: &Theme, row: Rect, pointer: Option<Vec2>) {
        let place = Self::cross(row);
        let state = State::over(pointer.is_some_and(|point| place.contains(point)));
        parts::button(canvas, &WORDS, t, place, Face::icon(Icon::CLOSE), Variant::Ghost, state);
    }

    /// The colors of a line, read as if it were the first of its file.
    fn colors_of(&self, hit: &SearchResult) -> Rc<[SyntaxSpan]> {
        let ending = hit.path.extension().and_then(|ending| ending.to_str()).unwrap_or_default();
        let key = (ending.to_owned(), hit.line_text.clone());
        let mut colored = self.colored.borrow_mut();
        if let Some(spans) = colored.get(&key) {
            return Rc::clone(spans);
        }
        if colored.len() >= MOST_COLORED {
            colored.clear();
        }
        let reader = Highlighter::for_extension(ending);
        let spans: Rc<[SyntaxSpan]> = reader.map_or_else(Vec::new, |reader| reader.highlight_line(&key.1, &LineState::default()).spans).into();
        colored.insert(key, Rc::clone(&spans));
        spans
    }

    /// A hit in its line, in the colors of the code. With a replacement it is struck through and the other text stands behind it.
    fn paint_hit(&self, canvas: &mut Canvas, t: &Theme, hit: &SearchResult, area: Rect, wide: f32, (is_selected, over): (bool, bool)) {
        parts::row(canvas, t, area, is_selected, if over { 1.0 } else { 0.0 });
        let number = Rect::new(area.x + SIDE, area.y, wide, area.height);
        parts::word_at_end(canvas, &WORDS, number, &(hit.line + 1).to_string(), text::SIDE, t.quiet());
        let x = number.right() + SIDE;
        let end = if over { Self::cross(area).x } else { area.right() } - space::NEAR;
        let room = Rect::new(x, area.y, (end - x).max(0.0), area.height);
        if over {
            Self::paint_cross(canvas, t, area, self.pointer);
        }

        let font = &*CODE;
        let said = hit.line_text.as_str();
        let layout = font.layout_shared(said, text::SIDE, &TextOptions::default());
        // The places come from the whole line: a part measured alone loses the space at its end.
        let at = |byte: usize| layout.caret(byte).position.x;
        let (start, end) = (hit.match_start, (hit.match_start + hit.length).min(said.len()));
        let is_whole = start <= end && said.is_char_boundary(start) && said.is_char_boundary(end);
        let (start, end) = if is_whole { (start, end) } else { (0, 0) };
        let from = first_shown(said, start, end, room.width, at);
        let y = area.y + (area.height - font.line_height(text::SIDE)) * 0.5;
        let band = |x: f32, wide: f32| Rect::new(x, area.y + space::TIGHT, wide, area.height - space::TIGHT * 2.0);
        let spans = self.colors_of(hit);
        canvas.clipped(room, |canvas| {
            let mut left = room.x - at(from);
            if from > 0 {
                canvas.text(font, "\u{2026}", Vec2::new(room.x, y), text::SIDE, t.quiet());
                left += font.measure("\u{2026}", text::SIDE).x;
            }
            let (hit_x, hit_wide) = (left + at(start), (at(end) - at(start)).max(2.0));
            let with = (end > start).then(|| self.state.replace_preview(hit)).flatten();
            let with_wide = with.as_ref().map_or(0.0, |with| font.measure(with, text::SIDE).x);
            if end > start {
                let tint = if with.is_some() { t.wrong().with_alpha(0.2) } else { t.held().with_alpha(0.24) };
                canvas.rounded_rect(band(hit_x, hit_wide), corner::FIELD, tint);
            }
            code(canvas, font, t, said, &spans, from..end, |byte| Vec2::new(left + at(byte), y));
            code(canvas, font, t, said, &spans, end..said.len(), |byte| Vec2::new(left + with_wide + at(byte), y));
            if let Some(with) = &with {
                let middle = (area.center().y).round();
                canvas.fill_rect(Rect::new(hit_x, middle, hit_wide, line::THIN), t.wrong());
                if with_wide > 0.0 {
                    canvas.rounded_rect(band(hit_x + hit_wide, with_wide), corner::FIELD, t.go().with_alpha(0.2));
                    canvas.text(font, with, Vec2::new(hit_x + hit_wide, y), text::SIDE, t.ink());
                }
            }
            if let Some(over) = &hit.over_lines {
                // A hit that ends with a line has nothing in the next one.
                let more = over.end.0 - hit.line - usize::from(over.end.1 == 0);
                if more > 0 {
                    let x = left + at(said.len()) + with_wide + space::GAP;
                    canvas.text(&WORDS, &format!("+{}", counted(more, "line")), Vec2::new(x, y), text::SIDE, t.quiet());
                }
            }
        });
    }

    fn paint_list(&self, canvas: &mut Canvas, t: &Theme, tree: Rect) {
        let under = self.pointer.and_then(|point| self.row_under(tree, point)).map(|(row, _)| row);
        let first = (self.scroll_y / ROW).max(0.0) as usize;
        let rows = first..first + (tree.height / ROW).ceil() as usize + 1;
        canvas.clipped(tree, |canvas| {
            for row in rows {
                let Some(shown) = self.row_at(row) else {
                    break;
                };
                let (area, over) = (self.row_place(tree, row), under == Some(row));
                let area = Rect::new(area.x + space::TIGHT, area.y, area.width - space::TIGHT * 2.0, area.height);
                match shown {
                    TreeRow::File(at) => self.paint_file(canvas, t, &self.state.groups[at], area, over),
                    TreeRow::Match { group, item, flat } => {
                        let hits = &self.state.groups[group].matches;
                        // One column for all numbers of a file, as wide as its last and largest.
                        let largest = hits.last().map_or(1, |last| last.line + 1).to_string();
                        let wide = WORDS.measure(&largest, text::SIDE).x.ceil().max(NUMBER);
                        let is_selected = self.state.selected_index == Some(flat);
                        self.paint_hit(canvas, t, &hits[item], area, wide, (is_selected, over));
                    }
                }
            }
        });
    }
}

/// A part of a line in the colors of the code, each letter where `place` puts it.
fn code(canvas: &mut Canvas, font: &Font, t: &Theme, said: &str, spans: &[SyntaxSpan], part: Range, place: impl Fn(usize) -> Vec2) {
    let mut draw = |from: usize, to: usize, ink: Color| {
        if from < to
            && let Some(piece) = said.get(from..to)
        {
            canvas.text(font, piece, place(from), text::SIDE, ink);
        }
    };
    let mut done = part.start;
    for span in spans {
        let (from, to) = (span.start.max(done), (span.start + span.length).min(part.end));
        if from < to {
            draw(done, from, t.ink());
            draw(from, to, t.syntax_color(span.kind, t.background));
            done = to;
        }
    }
    draw(done, part.end, t.ink());
}

/// The name of a file and the folder it is in, `""` for one in the project's own folder.
fn name_and_folder(relative: &str) -> (&str, &str) {
    relative.rsplit_once(['/', '\\']).map_or((relative, ""), |(folder, name)| (name, folder))
}

/// The byte a line is shown from so that the hit `start..end` is in a row `room` wide, `at` the
/// place of a byte: the beginning when it fits, else a word a little before the hit.
fn first_shown(said: &str, start: usize, end: usize, room: f32, at: impl Fn(usize) -> f32) -> usize {
    if at(end) <= room {
        return 0;
    }
    let before = at(start) - (room - (at(end) - at(start))).max(0.0) * 0.35;
    let in_view = |&byte: &usize| byte <= start && at(byte) >= before;
    let words = said.char_indices().filter(|(byte, c)| {
        let last = said[..*byte].chars().next_back();
        !c.is_whitespace() && last.is_some_and(|last| !last.is_alphanumeric())
    });
    words.map(|(byte, _)| byte).find(in_view).unwrap_or(start)
}

impl Widget for SearchPanel {
    fn can_autoscroll_at(&self, bounds: Rect, point: Vec2) -> (bool, bool) {
        let tree = self.places(bounds).tree;
        (false, tree.contains(point) && self.max_scroll(tree.height) > 0.0)
    }

    fn autoscroll_at(&mut self, bounds: Rect, anchor: Vec2, delta_px: Vec2) -> bool {
        let tree = self.places(bounds).tree;
        if !tree.contains(anchor) {
            return false;
        }
        self.scroll_ease.stop();
        let previous = self.scroll_y;
        self.scroll_y = (previous + delta_px.y).clamp(0.0, self.max_scroll(tree.height));
        self.scroll_y != previous
    }

    fn focusable(&self) -> bool {
        true
    }

    fn tooltip_at(&self, bounds: Rect, point: Vec2) -> Option<String> {
        let places = self.places(bounds);
        let button = places.buttons.iter().find(|(_, area)| area.contains(point));
        if let Some((press, _)) = button {
            return Some(press.says().to_owned()).filter(|says| !says.is_empty());
        }
        match self.row_under(places.tree, point)?.1 {
            TreeRow::File(at) => Some(self.state.groups[at].relative.clone()),
            TreeRow::Match { .. } => None,
        }
    }

    fn accepts_text(&self) -> bool {
        true
    }

    /// From one field to the next. In the list Tab goes on to what is beside the panel.
    fn wants_tab(&self) -> bool {
        self.focused_field.is_some()
    }

    fn accepts_scroll(&self) -> bool {
        true
    }

    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        Vec2::new(available.x.max(220.0), available.y.max(160.0))
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let places = self.places(ctx.bounds);
        ctx.canvas.fill_rect(ctx.bounds, ctx.theme.panel());
        let end = places.buttons.iter().filter(|(_, area)| area.y < places.head.bottom()).map(|(_, area)| area.x);
        let end = end.fold(places.head.right(), f32::min) - space::INNER;
        parts::head(ctx.canvas, ctx.theme, places.head, "Search", end);
        let (t, has_keyboard) = (ctx.theme, ctx.focused);
        let canvas = &mut *ctx.canvas;
        for (field, area) in &places.fields {
            self.paint_field(canvas, t, *field, *area, has_keyboard && self.focused_field == Some(*field));
        }
        if let Some((card, question, lines)) = &places.asks {
            canvas.rounded_rect(*card, corner::BUTTON, t.card());
            let high = WORDS.line_height(text::SIDE).ceil();
            for (at, range) in lines.iter().enumerate() {
                let corner = Vec2::new(card.x + space::GAP, card.y + space::GAP + at as f32 * high);
                canvas.text(&WORDS, &question[range.clone()], corner, text::SIDE, t.ink());
            }
        }
        for (press, area) in &places.buttons {
            self.paint_button(canvas, t, *press, *area);
        }
        let (says, high) = (self.says(), WORDS.line_height(text::SIDE).ceil());
        let ink = if self.state.error.is_some() { t.wrong() } else { t.quiet() };
        for (at, range) in places.says.iter().enumerate() {
            canvas.text(&WORDS, &says[range.clone()], Vec2::new(places.said.x, places.said.y + at as f32 * high), text::SIDE, ink);
        }
        if !self.state.groups.is_empty() {
            parts::rule(canvas, t, places.tree.x, places.tree.y - line::THIN, places.tree.width);
            self.paint_list(canvas, t, places.tree);
        }
    }

    fn tick(&mut self, ctx: &mut EventCtx, dt: f32) {
        if self.scroll_ease.needs_frame() || self.scroll_ease.goal.is_some() {
            let max_scroll = self.max_scroll(self.places(ctx.bounds).tree.height);
            self.scroll_ease.clamp(max_scroll);
            self.scroll_ease.take_needs_frame();
            let next = self.scroll_ease.step(self.scroll_y, dt, 1.0).clamp(0.0, max_scroll);
            if next != self.scroll_y {
                self.scroll_y = next;
                ctx.redraw();
            }
            if self.scroll_ease.needs_frame() || self.scroll_ease.goal.is_some() {
                ctx.request_smooth();
            }
        }
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        let places = self.places(ctx.bounds);
        match &event.event {
            InputEvent::MouseMotion(point) => self.moved(ctx, &places, *point),
            InputEvent::Scroll(scroll) if places.tree.contains(event.mouse) => {
                let max_scroll = self.max_scroll(places.tree.height);
                if scroll.unit == ScrollUnit::Lines {
                    self.scroll_ease.wheel(self.scroll_y, -scroll.delta.y * 3.0 * ROW, max_scroll);
                    ctx.request_smooth();
                } else {
                    let delta = scroll.pixels(places.tree.size()).y;
                    self.scroll_y = (self.scroll_y - delta).clamp(0.0, max_scroll);
                    self.scroll_ease.stop();
                    ctx.redraw();
                }
                ctx.consume();
            }
            InputEvent::Pointer(pointer) => match pointer.phase {
                Phase::Move => self.moved(ctx, &places, pointer.position),
                Phase::Down if pointer.button == MouseButton::Left && ctx.bounds.contains(pointer.position) => {
                    ctx.focus();
                    ctx.consume();
                    ctx.redraw();
                    self.pressed(ctx, &places, pointer.position, event);
                }
                Phase::Up | Phase::Cancel if self.marking.take().is_some() => ctx.release(),
                _ => {}
            },
            InputEvent::Text(typed) if ctx.focused && !event.modifiers.primary() => {
                let typed: String = typed.chars().filter(|c| !c.is_control()).collect();
                if !typed.is_empty() {
                    self.insert(ctx, &places, &typed);
                }
            }
            InputEvent::Paste(pasted) if ctx.focused => {
                // Several lines don't fit into the field, but a regular expression can say what they are.
                let lines = pasted.trim_end_matches(['\r', '\n']);
                let is_search = self.focused_field == Some(SearchField::Query) && lines.contains(['\r', '\n']);
                let line = self.line(SearchField::Query);
                if is_search && line.selected_text() == line.text() {
                    self.state.options.regex = true;
                }
                let pasted = if is_search && self.state.options.regex {
                    horizon_text::literal_pattern(lines)
                } else {
                    pasted.chars().filter(|c| !matches!(c, '\r' | '\n')).collect()
                };
                if !pasted.is_empty() {
                    self.insert(ctx, &places, &pasted);
                }
            }
            InputEvent::Key { key, down: true, .. } if ctx.focused => {
                if self.key(ctx, &places, *key, event.modifiers) {
                    ctx.consume();
                    ctx.redraw();
                }
            }
            _ => {}
        }
    }

    fn cursor(&self, bounds: Rect, point: Vec2) -> Option<Cursor> {
        let places = self.places(bounds);
        if self.marking.is_some() || places.fields.iter().any(|(_, area)| area.contains(point)) {
            return Some(Cursor::Text);
        }
        let can_press = places.buttons.iter().any(|(_, area)| area.contains(point)) || self.row_under(places.tree, point).is_some();
        bounds.contains(point).then_some(if can_press { Cursor::Pointer } else { Cursor::Default })
    }
}

/// What the widget does with the pointer and the keys.
impl SearchPanel {
    fn moved(&mut self, ctx: &mut EventCtx, places: &Places, point: Vec2) {
        if let Some(field) = self.marking {
            let area = places.fields.iter().find(|(other, _)| *other == field).map(|(_, area)| *area);
            if let Some(room) = area.map(Self::room) {
                self.edit(field, |line| line.move_to(line.place_at(&CODE, text::NAME, point.x - room.x), true));
                self.keep_caret(places);
                ctx.redraw();
            }
            return;
        }
        // Drawn again only when something else is under it.
        let under = |panel: &Self| {
            let point = panel.pointer?;
            let button = places.buttons.iter().position(|(_, area)| area.contains(point));
            let field = places.fields.iter().position(|(_, area)| area.contains(point));
            let row = panel.row_under(places.tree, point).map(|(row, _)| row);
            let cross = row.is_some_and(|row| Self::cross(panel.row_place(places.tree, row)).contains(point));
            Some((button, field, row, cross))
        };
        let before = under(self);
        self.pointer = ctx.bounds.contains(point).then_some(point);
        if under(self) != before {
            ctx.redraw();
        }
    }

    fn pressed(&mut self, ctx: &mut EventCtx, places: &Places, point: Vec2, event: &Event) {
        if let Some((press, _)) = places.buttons.iter().find(|(_, area)| area.contains(point)) {
            return self.press(ctx, *press);
        }
        if let Some((field, area)) = places.fields.iter().find(|(_, area)| area.contains(point)) {
            let selects = event.modifiers.shift && self.focused_field == Some(*field);
            self.give_keyboard(Some(*field));
            self.edit(*field, |line| line.move_to(line.place_at(&CODE, text::NAME, point.x - Self::room(*area).x), selects));
            self.marking = Some(*field);
            ctx.capture();
            return;
        }
        if !places.tree.contains(point) {
            return;
        }
        // The keys are the list's now: arrows move, Enter opens, Delete takes a hit away.
        self.give_keyboard(None);
        let Some((row, shown)) = self.row_under(places.tree, point) else {
            return;
        };
        let takes_away = Self::cross(self.row_place(places.tree, row)).contains(point);
        match shown {
            TreeRow::File(at) => {
                let path = self.state.groups[at].path.clone();
                if takes_away {
                    self.state.dismiss_file(&path);
                } else {
                    self.state.toggle_group_collapsed(&path);
                }
            }
            TreeRow::Match { group, item, .. } if takes_away => {
                let hit = &self.state.groups[group].matches[item];
                let (path, line, column) = (hit.path.clone(), hit.line, hit.column);
                self.state.dismiss_result(&path, line, column);
            }
            TreeRow::Match { flat, .. } => {
                self.state.select_index(flat);
                let before = self.last_click.replace((flat, event.time));
                let is_double = before.is_some_and(|(hit, at)| hit == flat && event.time - at < DOUBLE_CLICK_SECS);
                self.open_selected(ctx, if is_double { OpenResult::Tab } else { OpenResult::Preview });
            }
        }
    }

    fn open_selected(&mut self, ctx: &mut EventCtx, how: OpenResult) {
        if self.state.activate_selected(how).is_some()
            && let Some(index) = self.state.selected_index
        {
            self.note(false);
            ctx.emit(Action::Selected(index));
        }
    }

    /// Keeps the caret of the field with the keyboard in sight.
    fn keep_caret(&mut self, places: &Places) {
        let field = places.fields.iter().find(|(field, _)| self.focused_field == Some(*field));
        if let Some((field, area)) = field {
            let room = Self::room(*area);
            self.edit(*field, |line| line.keep_caret_in(&CODE, text::NAME, room.width));
        }
    }

    fn insert(&mut self, ctx: &mut EventCtx, places: &Places, typed: &str) {
        let Some(field) = self.focused_field else {
            return;
        };
        self.edit(field, |line| {
            line.insert(typed);
        });
        self.keep_caret(places);
        ctx.consume();
        ctx.emit(Action::Changed);
        ctx.redraw();
    }

    /// Whether the key did something here.
    fn key(&mut self, ctx: &mut EventCtx, places: &Places, key: Key, mods: Modifiers) -> bool {
        let primary = mods.primary();
        if mods.alt && !primary && !mods.shift && self.switch(key) {
            return true;
        }
        if let Some(field) = self.focused_field {
            if primary && matches!(key, Key::C | Key::X) {
                let marked = self.line(field).selected_text().to_owned();
                if !marked.is_empty() {
                    ctx.copy_text(marked);
                    if key == Key::X {
                        self.insert(ctx, places, "");
                    }
                }
                return true;
            }
            let (mut taken, mut changed) = (false, false);
            if !matches!(key, Key::Up | Key::Down | Key::Enter | Key::KeypadEnter | Key::Tab | Key::Escape) {
                changed = self.edit(field, |line| taken = line.key(key, mods));
                self.keep_caret(places);
            }
            if changed {
                ctx.emit(Action::Changed);
            }
            if taken {
                return true;
            }
        }
        match key {
            // Without the keyboard in a field Delete takes the hit out of what Replace does.
            Key::Delete if self.focused_field.is_none() && self.dismiss_selected() => self.reveal_selected(places.tree),
            Key::Enter | Key::KeypadEnter if self.focused_field.is_none() => {
                // With Ctrl beside the file in use.
                self.open_selected(ctx, if primary { OpenResult::Beside } else { OpenResult::Tab });
            }
            Key::Enter | Key::KeypadEnter => {
                self.pending_search = true;
                self.note(false);
                ctx.emit(Action::Submitted(self.state.query.clone()));
            }
            Key::Escape if self.state.pending_confirm.is_some() => self.state.cancel_replace_all(),
            Key::Escape if self.state.is_scanning() => self.state.cancel(),
            // In a field they go through what was in it before, and Down leads on to the list.
            Key::Up | Key::Down if self.step_back(key == Key::Up) => {
                self.keep_caret(places);
                ctx.emit(Action::Changed);
            }
            Key::Down => {
                // From a field it leads to the hit that is lit already, the first one after a search.
                let lit = self.state.selected_index.is_some_and(|at| self.state.is_listed(at));
                if !(self.focused_field.is_some() && lit || self.state.select_next().is_some()) {
                    return false;
                }
                self.give_keyboard(None);
                self.reveal_selected(places.tree);
            }
            Key::Up if self.focused_field.is_none() => {
                if self.is_at_first() {
                    self.focus_query();
                } else if self.state.select_prev().is_some() {
                    self.reveal_selected(places.tree);
                }
            }
            Key::Tab => {
                let order: Vec<SearchField> = places.fields.iter().map(|(field, _)| *field).collect();
                let here = self.focused_field.and_then(|field| order.iter().position(|other| *other == field));
                let step = if mods.shift { order.len() - 1 } else { 1 };
                self.focus_field(here.map_or(SearchField::Query, |here| order[(here + step) % order.len()]));
            }
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::super::FindOptions;
    use super::*;
    use horizon_input::{InputState, Pointer};
    use horizon_ui::{Ui, WidgetId};

    const PANEL: Rect = Rect::new(0.0, 0.0, 372.0, 600.0);

    fn hit(file: &str, line: usize) -> SearchResult {
        SearchResult {
            path: PathBuf::from(file),
            relative: file.to_owned(),
            line,
            column: 4,
            length: 3,
            over_lines: None,
            line_text: "let hit = 1;".to_owned(),
            match_start: 4,
            display_text: String::new(),
        }
    }

    struct Shown {
        ui: Ui,
        input: InputState,
        id: WidgetId,
    }

    impl Shown {
        fn new() -> Self {
            let mut ui = Ui::new();
            let id = ui.add(SearchPanel::new());
            let mut shown = Self { ui, input: InputState::default(), id };
            shown.frame();
            shown.ui.set_focus(Some(id));
            shown.panel().focus_query();
            shown
        }

        fn panel(&mut self) -> &mut SearchPanel {
            self.ui.get_mut(self.id).expect("the panel")
        }

        fn frame(&mut self) {
            self.ui.update(&self.input, PANEL, 0.016);
            self.input.end_frame();
            self.ui.draw(&mut Canvas::new(), 1.0);
        }

        fn types(&mut self, typed: &str) {
            self.input.push(InputEvent::Text(typed.to_owned()));
            self.frame();
        }

        fn key(&mut self, key: Key) {
            self.input.push(InputEvent::key(key, true));
            self.input.push(InputEvent::key(key, false));
            self.frame();
        }

        fn click(&mut self, wanted: Press) {
            let places = self.panel().places(PANEL);
            let (_, area) = places.buttons.iter().find(|(press, _)| *press == wanted).expect("a button");
            for phase in [Phase::Down, Phase::Up] {
                self.input.push(InputEvent::Pointer(Pointer::mouse(phase, area.center(), MouseButton::Left)));
                self.frame();
            }
        }

        fn found(&mut self, hits: Vec<SearchResult>) {
            let panel = self.panel();
            panel.state.last_search = Some((panel.state.query.clone(), FindOptions::default()));
            panel.state.show(hits);
        }
    }

    /// The fields are lines of text like any other, and Tab goes through those that are there.
    #[test]
    fn what_is_typed_goes_into_the_field_with_the_keyboard() {
        let mut shown = Shown::new();
        shown.types("hit");
        shown.key(Key::Tab);
        shown.types("hut");
        shown.key(Key::Tab);
        shown.types("hits");
        let state = shown.panel().state();
        assert_eq!((state.query(), state.replace_text()), ("hits", "hut"));
        shown.click(Press::Scope);
        shown.key(Key::Tab);
        shown.key(Key::Tab);
        shown.types("src/**");
        assert_eq!(shown.panel().state.include_glob(), "src/**");
        // What the host puts there is typed on.
        shown.panel().state_mut().set_query("other");
        shown.panel().give_keyboard(Some(SearchField::Query));
        shown.key(Key::End);
        shown.types("s");
        assert_eq!(shown.panel().state.query(), "others");
    }

    /// Nothing is written before the question was answered, and Escape answers with no.
    #[test]
    fn replacing_everything_asks_first() {
        let mut shown = Shown::new();
        shown.types("hit");
        shown.found(vec![hit("a.rs", 1), hit("b.rs", 2)]);
        shown.click(Press::ReplaceAll);
        assert!(shown.panel().state.pending_confirmation().is_some());
        assert!(!shown.panel().take_confirmed_replace_all());
        shown.key(Key::Escape);
        assert!(shown.panel().state.pending_confirmation().is_none());
        shown.click(Press::ReplaceAll);
        shown.click(Press::Replace);
        assert!(shown.panel().take_confirmed_replace_all());
    }

    /// The hits show what they become once there is something to put in their place, or somebody is about to type it.
    #[test]
    fn a_hit_shows_what_comes_in_its_place() {
        let mut shown = Shown::new();
        shown.types("hit");
        shown.found(vec![hit("a.rs", 1)]);
        let becomes = |shown: &mut Shown| shown.panel().state.replace_preview(&hit("a.rs", 1));
        assert_eq!(becomes(&mut shown), None);
        shown.key(Key::Tab);
        assert_eq!(becomes(&mut shown).as_deref(), Some(""));
        shown.types("hut");
        shown.key(Key::Tab);
        assert_eq!(becomes(&mut shown).as_deref(), Some("hut"));
    }

    /// Everything has a place of its own, as narrow as the side panel gets.
    #[test]
    fn nothing_lies_over_anything_else() {
        let mut panel = SearchPanel::new();
        panel.state.set_query("hit");
        panel.state.set_replace_text("hut");
        panel.state.set_scope_expanded(true);
        panel.state.last_search = Some(("hit".to_owned(), FindOptions::default()));
        panel.state.show(vec![hit("a.rs", 1), hit("b.rs", 2)]);
        panel.state.request_replace_all();
        for width in [220.0, 372.0, 700.0] {
            let places = panel.places(Rect::new(10.0, 20.0, width, 700.0));
            let areas: Vec<Rect> = places.fields.iter().map(|(_, area)| *area).chain(places.buttons.iter().map(|(_, area)| *area)).chain([places.said, places.tree]).collect();
            for (at, one) in areas.iter().enumerate() {
                assert!(one.x >= 10.0 && one.right() <= 10.0 + width + 0.5, "{one:?} at {width}");
                for other in &areas[at + 1..] {
                    assert!(!one.intersects(*other), "{one:?} {other:?} at {width}");
                }
            }
        }
    }

    #[test]
    fn a_hit_far_to_the_right_is_in_view() {
        // Ten units a letter.
        let at = |byte: usize| byte as f32 * 10.0;
        let line = "me.body.velocity = (me.body.velocity.x, this.jump);";
        let start = line.find("this").expect("the hit");
        let end = start + "this.jump".len();
        assert_eq!(first_shown(line, start, end, 1000.0, at), 0);
        let from = first_shown(line, start, end, 200.0, at);
        assert!(from > 0 && from <= start);
        assert!(at(end) - at(from) <= 200.0, "{}", &line[from..]);
        // A hit wider than the row begins at its edge.
        assert_eq!(first_shown(line, start, end, 30.0, at), start);
        // Letters of more than one byte are not cut.
        let line = "\u{e4}\u{e4}\u{e4} \u{e4}\u{e4} hit";
        let start = line.find("hit").expect("the hit");
        assert!(line.is_char_boundary(first_shown(line, start, start + 3, 60.0, at)));
    }

    #[test]
    fn a_file_is_shown_by_its_name_with_its_folder_behind_it() {
        assert_eq!(name_and_folder("src/app/main.rs"), ("main.rs", "src/app"));
        assert_eq!(name_and_folder("src\\main.rs"), ("main.rs", "src"));
        assert_eq!(name_and_folder("Cargo.toml"), ("Cargo.toml", ""));
    }

    #[test]
    fn a_row_of_the_list_is_found_with_files_folded_up() {
        let mut panel = SearchPanel::new();
        panel.state.show(vec![hit("a.rs", 1), hit("a.rs", 2), hit("b.rs", 1), hit("b.rs", 4), hit("c.rs", 5)]);
        panel.state.toggle_group_collapsed(Path::new("b.rs"));
        let a = |item, flat| TreeRow::Match { group: 0, item, flat };
        let rows = [TreeRow::File(0), a(0, 0), a(1, 1), TreeRow::File(1), TreeRow::File(2), TreeRow::Match { group: 2, item: 0, flat: 4 }];
        assert_eq!(panel.row_count(), rows.len());
        assert_eq!((0..=rows.len()).map_while(|row| panel.row_at(row)).collect::<Vec<_>>(), rows);
        let places: Vec<_> = (0..6).map(|flat| panel.row_of(flat)).collect();
        assert_eq!(places, [Some(1), Some(2), None, None, Some(5), None]);
    }
}
