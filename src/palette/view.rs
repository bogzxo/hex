//! Interactive Horizon UI widget rendering Hex's command palette overlay.
//!
//! It is also the one Spotlight card of Quick Open, Go to Line and Go to Symbol: in the hosted
//! form ([`CommandPaletteView::new_hosted`]) the host ranks the rows and hands them over, and the
//! card, the keys and the footer are the same as the command palette's.
//!
//! Renders the top-anchored elevated card with `>` prompt input, live fuzzy match
//! highlighting, quiet category prefixes, shared Codicon icons, right-aligned shortcut
//! keycaps (including multi-stroke chords), a Recent section divider, scroll wheel support,
//! full keyboard editing/navigation, and contextual footer hints.

use std::collections::HashSet;
use std::path::Path;

use glam::{Affine2, Vec2, vec2};
use horizon_core::{Color, Rect};
use horizon_graphics::{Canvas, Font, TextOptions, TextWrap};
use horizon_input::{Event, InputEvent, Key, Modifiers, MouseButton, Phase};
use horizon_ui::commands::{CaretReach, Choice, RecentList};
use horizon_ui::display::{codicon_char, icon_clock, paint_icon_glyph, shortcut_shown};
use horizon_ui::motion::ExpandCollapseMotion;
use horizon_ui::theme::TextRole;
use horizon_ui::{
    Action, Cursor, Elevation, EventCtx, Paint, Theme, Widget, paint_elevation, paint_keycap,
};

use super::filter::{
    DEFAULT_MAX_RECENTS, FilteredList, FilteredRow, chosen_match_spans, filter_and_rank,
    label_match_spans,
};
use super::model::PaletteCommand;
use super::spotlight::{SpotlightCalcResult, evaluate_spotlight};

/// Outer inset of the search row; the card has no title row, the search row is the top of it.
const CARD_PAD: f32 = 12.0;
/// Padding above the search row, its height (`48px`), and the room under it for the hairline divider.
const HEADER_H: f32 = 6.0;
const INPUT_H: f32 = 48.0;
const INPUT_GAP: f32 = 9.0;
const ROW_H: f32 = 36.0;
/// The footer line: what the row is on the left, the keys on the right.
const FOOTER_H: f32 = 30.0;
/// Rows are pills inset 6px from the card edge.
const ROW_INSET: f32 = 6.0;
const ICON_SIZE: f32 = 16.0;
const ICON_SLOT_W: f32 = 26.0;
const DIVIDER_PAD: f32 = 4.0;
const DEFAULT_MAX_VISIBLE: usize = 10;
const MIN_WIDTH: f32 = 320.0;

/// Focusable command palette widget emitting `Action::Submitted(command_id)`,
/// `Action::Changed`, `Action::Custom("close")` (Escape), and `Action::Custom("dismiss")`
/// (click outside bounds) to match `horizon_ui::menus::CommandPalette`'s host contract.
pub struct CommandPaletteView {
    open: bool,
    changed: bool,
    title: String,
    placeholder: String,
    hint: String,
    query: String,
    cursor_byte: usize,
    select_all: bool,
    commands: Vec<PaletteCommand>,
    disabled_ids: HashSet<String>,
    recents: RecentList,
    show_disabled: bool,
    inline_calc: bool,
    spotlight: Option<SpotlightCalcResult>,
    filtered: FilteredList,
    selected: Option<usize>,
    hovered: Option<usize>,
    scroll_row: usize,
    /// Accumulated fractional wheel delta (px) so freewheel / trackpad notches never stall.
    wheel_accum: f32,
    max_visible: usize,
    row_h: f32,
    /// Horizon.UI's spring: 0 closed .. 1 open; the card enters and leaves with it.
    motion: ExpandCollapseMotion,
    faded_sent: bool,
    /// The host ranks the rows (Quick Open, Go to Line, symbols); nothing is filtered here.
    hosted: bool,
    /// The last row chosen was clicked, not entered with the keyboard.
    pointer_submit: bool,
    /// Ctrl, on a Mac Command, was held for it: a file is to come up beside the one in use.
    goes_beside: bool,
}

impl CommandPaletteView {
    /// Create an open command palette view over `commands`.
    #[must_use]
    pub fn new(title: impl Into<String>, commands: Vec<PaletteCommand>) -> Self {
        let mut view = Self {
            open: true,
            changed: true,
            title: title.into(),
            placeholder: "Type a command...".to_owned(),
            hint: String::new(),
            query: String::new(),
            cursor_byte: 0,
            select_all: false,
            commands,
            disabled_ids: HashSet::new(),
            recents: RecentList::new(DEFAULT_MAX_RECENTS),
            show_disabled: true,
            inline_calc: false,
            spotlight: None,
            filtered: FilteredList::default(),
            selected: None,
            hovered: None,
            scroll_row: 0,
            wheel_accum: 0.0,
            max_visible: DEFAULT_MAX_VISIBLE,
            row_h: ROW_H,
            motion: ExpandCollapseMotion::new(false),
            faded_sent: false,
            hosted: false,
            pointer_submit: false,
            goes_beside: false,
        };
        view.refilter(true);
        view.motion.set_expanded(true);
        view
    }

    /// The Spotlight card for rows the host ranks itself. [`Action::Changed`] says the query
    /// changed; the host answers with [`Self::set_rows`].
    #[must_use]
    pub fn new_hosted(placeholder: impl Into<String>) -> Self {
        let mut view = Self::new("Spotlight", Vec::new());
        view.hosted = true;
        view.filtered = FilteredList::default();
        view.selected = None;
        view.placeholder = placeholder.into();
        view
    }

    /// Replaces the rows of a hosted card, already chosen and in order, and lights the first.
    pub fn set_rows(&mut self, rows: Vec<Choice>, hint: impl Into<String>) {
        self.filtered = FilteredList {
            rows: rows
                .into_iter()
                .map(|choice| FilteredRow {
                    command_index: usize::MAX,
                    choice,
                    is_recent: false,
                    enabled: true,
                    rank: 0,
                })
                .collect(),
            recent_count: 0,
        };
        self.hint = hint.into();
        self.selected = self.first_enabled_index();
        self.hovered = None;
        self.scroll_row = 0;
        self.wheel_accum = 0.0;
        self.changed = true;
    }

    /// The id of the row that is lit.
    #[must_use]
    pub fn selected_id(&self) -> Option<&str> {
        let row = self.selected?.checked_sub(self.spotlight_offset())?;
        self.filtered.rows.get(row).map(|r| r.choice.id.as_str())
    }

    /// Whether the row chosen last was clicked.
    #[must_use]
    pub const fn submitted_by_pointer(&self) -> bool {
        self.pointer_submit
    }

    /// Moves with `how` and tells the host when another row is lit.
    fn move_and_tell(&mut self, ctx: &mut EventCtx, how: impl FnOnce(&mut Self)) {
        let before = self.selected;
        how(self);
        if self.selected != before {
            ctx.emit(Action::Custom("selected".to_owned()));
        }
        ctx.consume();
        ctx.redraw();
    }

    pub fn set_commands(&mut self, commands: Vec<PaletteCommand>) {
        self.commands = commands;
        self.refilter(false);
    }

    pub fn set_title(&mut self, title: impl Into<String>) {
        self.title = title.into();
        self.changed = true;
    }

    pub fn set_placeholder(&mut self, text: impl Into<String>) {
        self.placeholder = text.into();
        self.changed = true;
    }

    pub fn set_hint(&mut self, text: impl Into<String>) {
        self.hint = text.into();
        self.changed = true;
    }

    #[must_use]
    pub fn hint(&self) -> &str {
        &self.hint
    }

    pub fn set_query(&mut self, query: impl Into<String>) {
        self.query = query.into();
        self.cursor_byte = self.query.len();
        self.select_all = false;
        self.refilter(true);
    }

    #[must_use]
    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn set_recent_items(&mut self, items: impl IntoIterator<Item = String>) {
        self.recents.set_items(items);
        self.refilter(false);
    }

    #[must_use]
    pub fn recent_items(&self) -> &[String] {
        self.recents.items()
    }

    pub fn set_disabled_ids(&mut self, ids: HashSet<String>) {
        self.disabled_ids = ids;
        self.refilter(false);
    }

    pub fn set_show_disabled(&mut self, show: bool) {
        if self.show_disabled != show {
            self.show_disabled = show;
            self.refilter(false);
        }
    }

    /// Enable or disable the Spotlight inline calculator, color parser, and unit converter row.
    pub fn set_inline_calc(&mut self, enabled: bool) {
        if self.inline_calc != enabled {
            self.inline_calc = enabled;
            self.refilter(false);
        }
    }

    #[must_use]
    pub const fn inline_calc(&self) -> bool {
        self.inline_calc
    }

    #[must_use]
    pub fn spotlight_result(&self) -> Option<&SpotlightCalcResult> {
        self.spotlight.as_ref()
    }

    pub fn set_max_visible(&mut self, max_visible: usize) {
        self.max_visible = max_visible.max(1);
        self.clamp_scroll();
        self.changed = true;
    }

    #[must_use]
    pub const fn is_open(&self) -> bool {
        self.open
    }

    pub fn close(&mut self) {
        self.open = false;
        self.wheel_accum = 0.0;
        self.motion.set_expanded(false);
        self.changed = true;
        self.selected = None;
        self.hovered = None;
    }

    #[must_use]
    pub fn filtered_count(&self) -> usize {
        self.spotlight_offset() + self.filtered.rows.len()
    }

    const fn spotlight_offset(&self) -> usize {
        if self.spotlight.is_some() { 1 } else { 0 }
    }

    fn is_row_enabled(&self, index: usize) -> bool {
        let offset = self.spotlight_offset();
        if index < offset {
            return true;
        }
        self.filtered
            .rows
            .get(index - offset)
            .is_some_and(|r| r.enabled)
    }

    #[must_use]
    pub fn selected_command(&self) -> Option<&PaletteCommand> {
        let sel = self.selected?;
        let offset = self.spotlight_offset();
        if sel < offset {
            return None;
        }
        let row = self.filtered.rows.get(sel - offset)?;
        if !row.enabled {
            return None;
        }
        self.commands.get(row.command_index)
    }

    #[must_use]
    pub fn selected_index(&self) -> Option<usize> {
        self.selected
    }

    /// Move selection to the nearest enabled row by `delta` steps.
    pub fn move_selection(&mut self, delta: isize) {
        let len = self.filtered_count();
        if len == 0 {
            self.selected = None;
            return;
        }
        let Some(current) = self.selected else {
            self.selected = self.first_enabled_index();
            self.clamp_scroll();
            return;
        };
        let target = current.saturating_add_signed(delta).min(len - 1);
        let mut best = None;
        if delta > 0 {
            for i in (current + 1)..len {
                if self.is_row_enabled(i) {
                    best = Some(i);
                    if i >= target {
                        break;
                    }
                }
            }
        } else if delta < 0 {
            for i in 0..current {
                if self.is_row_enabled(i) && (i <= target || best.is_none()) {
                    best = Some(i);
                }
            }
        }
        if let Some(next) = best {
            self.selected = Some(next);
            self.ensure_selected_visible();
            self.changed = true;
        }
    }

    /// Jump selection to the first or last enabled row.
    pub fn select_edge(&mut self, end: bool) {
        let next = if end {
            (0..self.filtered_count())
                .rev()
                .find(|&i| self.is_row_enabled(i))
        } else {
            self.first_enabled_index()
        };
        if next != self.selected {
            self.selected = next;
            self.ensure_selected_visible();
            self.changed = true;
        }
    }

    fn first_enabled_index(&self) -> Option<usize> {
        if self.spotlight.is_some() {
            return Some(0);
        }
        self.filtered.rows.iter().position(|r| r.enabled)
    }

    fn refilter(&mut self, reset_selection: bool) {
        if self.hosted {
            // The rows stay until the host has ranked the new ones, so nothing flickers.
            self.changed = true;
            return;
        }
        let prev_id = if reset_selection {
            None
        } else if let Some(sel) = self.selected {
            let offset = self.spotlight_offset();
            if sel >= offset {
                self.filtered
                    .rows
                    .get(sel - offset)
                    .map(|r| r.choice.id.clone())
            } else {
                None
            }
        } else {
            None
        };
        self.spotlight = if self.inline_calc {
            evaluate_spotlight(&self.query)
        } else {
            None
        };
        self.filtered = filter_and_rank(
            &self.commands,
            &self.disabled_ids,
            &self.query,
            &self.recents,
            self.show_disabled,
        );
        let offset = self.spotlight_offset();
        self.selected = prev_id
            .and_then(|id| {
                self.filtered
                    .rows
                    .iter()
                    .position(|r| r.enabled && r.choice.id == id)
                    .map(|i| i + offset)
            })
            .or_else(|| self.first_enabled_index());
        self.hovered = self
            .hovered
            .filter(|&i| i < offset + self.filtered.rows.len());
        if reset_selection {
            self.scroll_row = 0;
            self.wheel_accum = 0.0;
        }
        self.ensure_selected_visible();
        self.changed = true;
    }

    fn visible_row_count(&self) -> usize {
        self.filtered_count().clamp(1, self.max_visible)
    }

    fn max_scroll(&self) -> usize {
        self.filtered_count().saturating_sub(self.max_visible)
    }

    fn clamp_scroll(&mut self) {
        self.scroll_row = self.scroll_row.min(self.max_scroll());
    }

    fn ensure_selected_visible(&mut self) {
        if let Some(sel) = self.selected {
            if sel < self.scroll_row {
                self.scroll_row = sel;
            } else if sel >= self.scroll_row + self.max_visible {
                self.scroll_row = sel + 1 - self.max_visible;
            }
        }
        self.clamp_scroll();
    }

    fn input_rect(&self, bounds: Rect) -> Rect {
        Rect::new(
            bounds.x + CARD_PAD,
            bounds.y + HEADER_H,
            (bounds.width - CARD_PAD * 2.0).max(0.0),
            INPUT_H,
        )
    }

    fn list_rect(&self, bounds: Rect) -> Rect {
        let top = bounds.y + HEADER_H + INPUT_H + INPUT_GAP;
        let max_h = (bounds.bottom() - top - FOOTER_H).max(0.0);
        let desired_h = self.visible_row_count() as f32 * self.row_h;
        Rect::new(bounds.x, top, bounds.width.max(0.0), desired_h.min(max_h))
    }

    fn row_at_point(&self, list: Rect, point: Vec2) -> Option<usize> {
        if !list.contains(point) {
            return None;
        }
        let local = ((point.y - list.y) / self.row_h).floor() as isize;
        if local < 0 {
            return None;
        }
        let index = self.scroll_row + local as usize;
        (index < self.filtered_count()).then_some(index)
    }

    /// Whether what was chosen is to come up beside the file in use.
    #[must_use]
    pub fn goes_beside(&self) -> bool {
        self.goes_beside
    }

    fn submit_selected(&mut self, ctx: &mut EventCtx, held: Modifiers) {
        ctx.consume();
        self.goes_beside = held.primary();
        let Some(sel) = self.selected else {
            return;
        };
        let offset = self.spotlight_offset();
        if sel < offset {
            if let Some(res) = &self.spotlight {
                let id = res.choice_id();
                ctx.copy_text(res.copy_text.clone());
                ctx.emit(Action::Submitted(id));
                self.close();
                ctx.redraw();
            }
            return;
        }
        let Some(row) = self.filtered.rows.get(sel - offset) else {
            return;
        };
        if !row.enabled {
            return;
        }
        let id = row.choice.id.clone();
        self.recents.remember(&id);
        ctx.emit(Action::Submitted(id));
        self.close();
        ctx.redraw();
    }

    fn insert_text(&mut self, text: &str) {
        if self.select_all {
            self.query.clear();
            self.cursor_byte = 0;
            self.select_all = false;
        }
        let at = clamp_char_boundary(&self.query, self.cursor_byte);
        self.query.insert_str(at, text);
        self.cursor_byte = at + text.len();
        self.refilter(true);
    }

    fn delete_backward(&mut self, reach: CaretReach) -> bool {
        if self.select_all {
            self.query.clear();
            self.cursor_byte = 0;
            self.select_all = false;
            self.refilter(true);
            return true;
        }
        let cursor = clamp_char_boundary(&self.query, self.cursor_byte);
        if cursor == 0 {
            return false;
        }
        let start = self.reached(reach, cursor, false);
        self.query.drain(start..cursor);
        self.cursor_byte = start;
        self.refilter(true);
        true
    }

    /// Where a key that moves or deletes to the left (or right) gets from `at`.
    fn reached(&self, reach: CaretReach, at: usize, right: bool) -> usize {
        match (reach, right) {
            (CaretReach::One, false) => prev_char_boundary(&self.query, at),
            (CaretReach::One, true) => next_char_boundary(&self.query, at),
            (CaretReach::Word, false) => prev_word_boundary(&self.query, at),
            (CaretReach::Word, true) => next_word_boundary(&self.query, at),
            (_, false) => 0,
            (_, true) => self.query.len(),
        }
    }

    fn delete_forward(&mut self, reach: CaretReach) -> bool {
        if self.select_all {
            self.query.clear();
            self.cursor_byte = 0;
            self.select_all = false;
            self.refilter(true);
            return true;
        }
        let cursor = clamp_char_boundary(&self.query, self.cursor_byte);
        if cursor >= self.query.len() {
            return false;
        }
        let end = self.reached(reach, cursor, true);
        self.query.drain(cursor..end);
        self.cursor_byte = cursor;
        self.refilter(true);
        true
    }

    fn footer_text(&self) -> String {
        if !self.hint.is_empty() {
            return self.hint.clone();
        }
        if let Some(sel) = self.selected {
            let offset = self.spotlight_offset();
            if sel < offset
                && let Some(res) = &self.spotlight
            {
                if res.secondary.is_empty() {
                    return "Spotlight".to_owned();
                }
                return res.secondary.clone();
            }
            if let Some(row) = self.filtered.rows.get(sel - offset)
                && let Some(cmd) = self.commands.get(row.command_index)
            {
                if !row.enabled {
                    let req = cmd.when.requirement_label();
                    if !req.is_empty() {
                        return format!("Unavailable  ·  {req}");
                    }
                    return "Unavailable in current context".to_owned();
                }
                return cmd.source.label().to_owned();
            }
        }
        String::new()
    }
}

impl Widget for CommandPaletteView {
    fn visual_outset(&self) -> f32 {
        Elevation::E3.outset()
    }

    fn prepare_measure(&mut self, _font: &Font) -> bool {
        std::mem::take(&mut self.changed)
    }

    fn subtree_interactive(&self) -> bool {
        self.open
    }

    fn focusable(&self) -> bool {
        self.open
    }

    /// Without it no accent of a dead key and no input method's word gets here.
    fn accepts_text(&self) -> bool {
        self.open
    }

    fn accepts_scroll(&self) -> bool {
        self.open
    }

    fn tick(&mut self, ctx: &mut EventCtx, dt: f32) {
        let moving = self.motion.step(dt);
        if moving {
            ctx.redraw();
        }
        if !self.open && !moving && !self.faded_sent {
            // Left: the host takes the widget away now.
            self.faded_sent = true;
            ctx.emit(Action::Custom("faded".to_owned()));
        }
    }

    fn cursor(&self, bounds: Rect, point: Vec2) -> Option<Cursor> {
        if !self.open {
            return None;
        }
        if self.input_rect(bounds).contains(point) {
            return Some(Cursor::Text);
        }
        if let Some(idx) = self.row_at_point(self.list_rect(bounds), point) {
            return if self.is_row_enabled(idx) {
                Some(Cursor::Pointer)
            } else {
                Some(Cursor::NotAllowed)
            };
        }
        None
    }

    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        let w = available.x.max(MIN_WIDTH).min(640.0);
        Vec2::new(w, self.desired_height().min(available.y.max(140.0)))
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let progress = self.motion.progress();
        if !self.open && progress <= 0.004 {
            return;
        }
        let (font, theme, scale, focused, b) =
            (ctx.font, ctx.theme, ctx.scale, ctx.focused, ctx.bounds);
        // Enters and leaves with Horizon.UI's spring: fades with it and drifts 6px (down into place
        // on the way in, up and out on the way out).
        let lift = Affine2::from_translation(vec2(0.0, -6.0 * (1.0 - progress)));
        ctx.canvas.with_opacity(progress, |c| {
            c.transformed(lift, |c| self.paint_card(c, font, theme, scale, focused, b));
        });
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        if !self.open {
            return;
        }
        let primary = event.modifiers.primary();
        match &event.event {
            InputEvent::Text(text) => {
                if !primary && is_printable_text(text) {
                    self.insert_text(text);
                    ctx.emit(Action::Changed);
                    ctx.consume();
                    ctx.redraw();
                }
            }
            InputEvent::Paste(text) => {
                let clean: String = text.chars().filter(|c| !c.is_control()).collect();
                if !clean.is_empty() {
                    self.insert_text(&clean);
                    ctx.emit(Action::Changed);
                    ctx.consume();
                    ctx.redraw();
                }
            }
            InputEvent::Key { key, down, .. } if *down => match key {
                Key::Backspace => {
                    if self.delete_backward(CaretReach::of(*key, event.modifiers)) {
                        ctx.emit(Action::Changed);
                        ctx.redraw();
                    }
                    ctx.consume();
                }
                Key::Delete => {
                    if self.delete_forward(CaretReach::of(*key, event.modifiers)) {
                        ctx.emit(Action::Changed);
                        ctx.redraw();
                    }
                    ctx.consume();
                }
                Key::A if primary => {
                    if !self.query.is_empty() {
                        self.select_all = true;
                        ctx.redraw();
                    }
                    ctx.consume();
                }
                Key::Left => {
                    self.select_all = false;
                    let cur = clamp_char_boundary(&self.query, self.cursor_byte);
                    self.cursor_byte =
                        self.reached(CaretReach::of(*key, event.modifiers), cur, false);
                    ctx.consume();
                    ctx.redraw();
                }
                Key::Right => {
                    self.select_all = false;
                    let cur = clamp_char_boundary(&self.query, self.cursor_byte);
                    self.cursor_byte =
                        self.reached(CaretReach::of(*key, event.modifiers), cur, true);
                    ctx.consume();
                    ctx.redraw();
                }
                Key::Home => {
                    if primary || self.query.is_empty() {
                        self.move_and_tell(ctx, |view| view.select_edge(false));
                    } else {
                        self.select_all = false;
                        self.cursor_byte = 0;
                        ctx.consume();
                        ctx.redraw();
                    }
                }
                Key::End => {
                    if primary || self.query.is_empty() {
                        self.move_and_tell(ctx, |view| view.select_edge(true));
                    } else {
                        self.select_all = false;
                        self.cursor_byte = self.query.len();
                        ctx.consume();
                        ctx.redraw();
                    }
                }
                Key::Down => self.move_and_tell(ctx, |view| view.move_selection(1)),
                Key::Up => self.move_and_tell(ctx, |view| view.move_selection(-1)),
                Key::PageDown => {
                    let page = self.max_visible.saturating_sub(1) as isize;
                    self.move_and_tell(ctx, |view| view.move_selection(page));
                }
                Key::PageUp => {
                    let page = self.max_visible.saturating_sub(1) as isize;
                    self.move_and_tell(ctx, |view| view.move_selection(-page));
                }
                Key::Enter | Key::KeypadEnter => {
                    self.pointer_submit = false;
                    self.submit_selected(ctx, event.modifiers);
                }
                Key::Escape => {
                    self.close();
                    ctx.emit(Action::Custom("close".to_owned()));
                    ctx.consume();
                    ctx.redraw();
                }
                _ => {}
            },
            InputEvent::Pointer(p) if p.phase == Phase::Move => {
                let next_hover = self.row_at_point(self.list_rect(ctx.bounds), p.position);
                if next_hover != self.hovered {
                    self.hovered = next_hover;
                    ctx.redraw();
                }
            }
            InputEvent::Pointer(p) if p.phase == Phase::Down && p.button == MouseButton::Left => {
                let list = self.list_rect(ctx.bounds);
                if let Some(idx) = self.row_at_point(list, p.position) {
                    if self.is_row_enabled(idx) {
                        self.selected = Some(idx);
                        self.pointer_submit = true;
                        self.submit_selected(ctx, event.modifiers);
                    } else {
                        ctx.consume();
                    }
                    return;
                }
                if self.input_rect(ctx.bounds).contains(p.position) {
                    ctx.focus();
                    ctx.consume();
                    ctx.redraw();
                } else if !ctx.bounds.contains(p.position) {
                    self.close();
                    ctx.emit(Action::Custom("dismiss".to_owned()));
                    ctx.consume();
                    ctx.redraw();
                } else {
                    ctx.consume();
                }
            }
            InputEvent::Scroll(scroll) => {
                if ctx.bounds.contains(event.mouse) {
                    let pixels = scroll
                        .pixels(vec2(0.0, self.max_visible as f32 * self.row_h))
                        .y;
                    let step = self.row_h.max(1.0);
                    let max_scroll = self.max_scroll();
                    self.wheel_accum -= pixels;
                    let delta_rows = (self.wheel_accum / step).trunc() as isize;
                    if delta_rows != 0 {
                        self.wheel_accum -= delta_rows as f32 * step;
                        let next = self
                            .scroll_row
                            .saturating_add_signed(delta_rows)
                            .min(max_scroll);
                        if next != self.scroll_row {
                            self.scroll_row = next;
                            ctx.redraw();
                        } else {
                            self.wheel_accum = 0.0;
                        }
                    } else if (self.scroll_row == 0 && self.wheel_accum < 0.0)
                        || (self.scroll_row == max_scroll && self.wheel_accum > 0.0)
                    {
                        self.wheel_accum = 0.0;
                    }
                    ctx.consume();
                }
            }
            _ => {}
        }
    }
}

fn file_icon_for_name(name: &str) -> &'static str {
    let ext = std::path::Path::new(name.trim())
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    match ext.as_deref() {
        Some(
            "rs" | "cs" | "ts" | "tsx" | "js" | "jsx" | "py" | "go" | "c" | "cpp" | "h" | "hpp"
            | "hor" | "java" | "kt",
        ) => "file-code",
        Some("md" | "mdx" | "txt" | "rst") => "book",
        Some("json" | "toml" | "yaml" | "yml" | "ini" | "cfg") => "settings-gear",
        Some("png" | "jpg" | "jpeg" | "webp" | "gif" | "svg" | "bmp" | "ico") => "file-media",
        Some("csv" | "tsv" | "xlsx" | "db" | "sqlite") => "table",
        Some("ipynb") => "notebook",
        Some("zip" | "tar" | "gz" | "7z" | "rar") => "file-zip",
        Some("pdf") => "file-pdf",
        _ => "file",
    }
}

fn is_printable_text(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| !c.is_control())
}

fn clamp_char_boundary(text: &str, idx: usize) -> usize {
    let mut i = idx.min(text.len());
    while i > 0 && !text.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn prev_char_boundary(text: &str, idx: usize) -> usize {
    let idx = clamp_char_boundary(text, idx);
    text[..idx]
        .char_indices()
        .next_back()
        .map_or(0, |(pos, _)| pos)
}

fn next_char_boundary(text: &str, idx: usize) -> usize {
    let idx = clamp_char_boundary(text, idx);
    text[idx..]
        .chars()
        .next()
        .map_or(text.len(), |ch| idx + ch.len_utf8())
}

fn prev_word_boundary(text: &str, idx: usize) -> usize {
    let mut pos = clamp_char_boundary(text, idx);
    while pos > 0 {
        let prev = prev_char_boundary(text, pos);
        let ch = text[prev..pos].chars().next().unwrap_or(' ');
        if !ch.is_whitespace() {
            break;
        }
        pos = prev;
    }
    while pos > 0 {
        let prev = prev_char_boundary(text, pos);
        let ch = text[prev..pos].chars().next().unwrap_or(' ');
        if ch.is_whitespace() || ch == '.' || ch == ':' || ch == '/' || ch == '\\' {
            break;
        }
        pos = prev;
    }
    pos
}

fn next_word_boundary(text: &str, idx: usize) -> usize {
    let mut pos = clamp_char_boundary(text, idx);
    while pos < text.len() {
        let next = next_char_boundary(text, pos);
        let ch = text[pos..next].chars().next().unwrap_or(' ');
        if ch.is_whitespace() {
            break;
        }
        pos = next;
    }
    while pos < text.len() {
        let next = next_char_boundary(text, pos);
        let ch = text[pos..next].chars().next().unwrap_or(' ');
        if !ch.is_whitespace() {
            break;
        }
        pos = next;
    }
    pos
}

fn draw_highlighted_text(
    canvas: &mut Canvas,
    font: &Font,
    text: &str,
    at: Vec2,
    px: f32,
    normal: Color,
    accent: Color,
    spans: &[(usize, usize)],
) -> f32 {
    if spans.is_empty() {
        canvas.text(font, text, at, px, normal);
        return at.x + font.measure(text, px).x;
    }
    // Shape the full label once and position each slice via `TextLayout::caret(byte_index)` so
    // trailing spaces before highlighted matches (e.g. "Show " + "HIDL") are never stripped by
    // `Font::measure` (`line.content` trims trailing whitespace).
    let opts = TextOptions {
        wrap: TextWrap::None,
        ..TextOptions::default()
    };
    let layout = font.layout_shared(text, px, &opts);
    let mut idx = 0usize;
    while idx < text.len() {
        let in_span = spans.iter().any(|&(s, l)| idx >= s && idx < s + l);
        let mut end = next_char_boundary(text, idx);
        while end < text.len() {
            let next_in = spans.iter().any(|&(s, l)| end >= s && end < s + l);
            if next_in != in_span {
                break;
            }
            end = next_char_boundary(text, end);
        }
        let part = &text[idx..end];
        let color = if in_span { accent } else { normal };
        let x = at.x + layout.caret(idx).position.x;
        canvas.text(font, part, vec2(x, at.y), px, color);
        idx = end;
    }
    at.x + layout.caret(text.len()).position.x
}

/// Split a shortcut string (including multi-stroke chords like `"Ctrl+K Ctrl+S"`) into
/// individual keycap groups. Preserves trailing/standalone `'+'` (e.g. `"Ctrl+="`, `"Ctrl++"`).
#[allow(dead_code)]
fn split_shortcut_groups(shortcut: &str) -> Vec<Vec<String>> {
    let mut groups = Vec::new();
    for part in shortcut.split_whitespace() {
        let mut keys = Vec::new();
        let mut token = String::new();
        let mut chars = part.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch == '+' {
                if token.is_empty() {
                    keys.push("+".to_owned());
                } else {
                    keys.push(std::mem::take(&mut token));
                    if chars.peek().is_none() {
                        keys.push("+".to_owned());
                    }
                }
            } else {
                token.push(ch);
            }
        }
        if !token.is_empty() {
            keys.push(token);
        }
        if !keys.is_empty() {
            groups.push(keys);
        }
    }
    groups
}

#[allow(dead_code)]
#[allow(clippy::too_many_arguments)]
fn paint_keycaps(
    canvas: &mut Canvas,
    font: &Font,
    shortcut: &str,
    right_edge: f32,
    row_y: f32,
    row_h: f32,
    px: f32,
    fill: Color,
    border: Color,
    text_color: Color,
) -> f32 {
    let groups = split_shortcut_groups(shortcut);
    if groups.is_empty() {
        return 0.0;
    }
    let cap_h = (font.line_height(px) + 5.0).min(row_h - 6.0).max(16.0);
    let cap_y = row_y + (row_h - cap_h) * 0.5;
    let text_y = cap_y + (cap_h - font.line_height(px)) * 0.5;
    let mut cursor = right_edge;
    let pad_x = 5.0;
    let key_gap = 3.0;
    let chord_gap = 8.0;

    for (gi, group) in groups.iter().rev().enumerate() {
        if gi > 0 {
            cursor -= chord_gap;
        }
        for (ki, key_label) in group.iter().rev().enumerate() {
            if ki > 0 {
                cursor -= key_gap;
            }
            let kw = font.measure(key_label, px).x;
            let cap_w = (kw + pad_x * 2.0).max(18.0);
            let rect = Rect::new(cursor - cap_w, cap_y, cap_w, cap_h);
            canvas.rounded_rect(rect, 3.0, fill);
            canvas.stroke_rect(rect, 3.0, 1.0, border);
            let tx = rect.x + (rect.width - kw) * 0.5;
            canvas.text(font, key_label, vec2(tx, text_y), px, text_color);
            cursor -= cap_w;
        }
    }
    right_edge - cursor
}
impl CommandPaletteView {
    /// The card's height for what is listed now: search row, divider, rows and bottom padding.
    #[must_use]
    pub fn desired_height(&self) -> f32 {
        HEADER_H + INPUT_H + INPUT_GAP + self.visible_row_count() as f32 * self.row_h + FOOTER_H
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_card(
        &self,
        c: &mut Canvas,
        font: &Font,
        t: &Theme,
        scale: f32,
        focused: bool,
        b: Rect,
    ) {
        let body_px = t.text_size_for(font, 14.0, TextRole::Body);
        let row_px = t.text_size_for(font, 13.0, TextRole::Body);
        let caption_px = t.text_size_for(font, 12.0, TextRole::Caption);
        let label_font = font.semibold();
        let selection = t.selection;

        // Card: Horizon.UI `Elevation::E3` depth recipe (`radius 14.0`, `theme.elevated`).
        paint_elevation(c, b, 14.0, t.elevated, Elevation::E3, t);

        // Search row: magnifier, then the query, and a hairline under it.
        let input = self.input_rect(b);
        let icon_rect = Rect::new(
            input.x + 4.0,
            input.y + (input.height - 16.0) * 0.5,
            16.0,
            16.0,
        );
        if let Some(ch) = codicon_char("search") {
            paint_icon_glyph(c, ch, icon_rect, t.muted, scale, icon_clock());
        }
        let text_y = input.y + (input.height - font.line_height(body_px)) * 0.5;
        let text_x = icon_rect.right() + 10.0;
        let clip_text = Rect::new(
            text_x,
            input.y,
            (input.right() - text_x).max(0.0),
            input.height,
        );
        c.clipped(clip_text, |c| {
            if self.query.is_empty() {
                c.text(
                    font,
                    &self.placeholder,
                    vec2(text_x, text_y),
                    body_px,
                    t.muted,
                );
            } else {
                if self.select_all {
                    let qw = font.measure(&self.query, body_px).x;
                    c.rounded_rect(
                        Rect::new(text_x - 1.0, input.y + 8.0, qw + 2.0, input.height - 16.0),
                        2.0,
                        t.selection,
                    );
                }
                c.text(font, &self.query, vec2(text_x, text_y), body_px, t.text);
            }
            if focused && !self.select_all {
                let cursor = clamp_char_boundary(&self.query, self.cursor_byte);
                let caret_x = text_x + font.measure(&self.query[..cursor], body_px).x;
                c.fill_rect(
                    Rect::new(caret_x, input.y + 10.0, 1.5, input.height - 20.0),
                    t.accent,
                );
            }
        });
        let divider_y = (input.bottom() + INPUT_GAP * 0.5).floor();
        c.fill_rect(
            Rect::new(b.x, divider_y, b.width, 1.0),
            Color::rgba(1.0, 1.0, 1.0, 0.07),
        );

        // Rows (with the Spotlight answer pinned at index 0 when there is one).
        let list = self.list_rect(b);
        c.clipped(list, |c| {
            let total_rows = self.filtered_count();
            if total_rows == 0 {
                let empty_msg = if self.hosted {
                    "Nothing to list"
                } else {
                    "No matching commands"
                };
                let ew = font.measure(empty_msg, row_px).x;
                let ey = list.y + (list.height - font.line_height(row_px)) * 0.5;
                c.text(
                    font,
                    empty_msg,
                    vec2(list.x + (list.width - ew) * 0.5, ey),
                    row_px,
                    t.muted,
                );
                return;
            }

            let trimmed = self.query.trim();
            // The mode's own first character is not part of what is searched for.
            let needle = if self.hosted {
                trimmed.trim_start_matches([':', '@', '#']).trim_start()
            } else {
                trimmed
            };
            let row_line_h = font.line_height(row_px);
            let offset = self.spotlight_offset();
            let show_divider = trimmed.is_empty()
                && self.filtered.recent_count > 0
                && self.filtered.recent_count < self.filtered.rows.len();

            for display_idx in self.scroll_row..(self.scroll_row + self.max_visible).min(total_rows)
            {
                let vis = display_idx - self.scroll_row;
                let rr = Rect::new(
                    list.x,
                    list.y + vis as f32 * self.row_h,
                    list.width,
                    self.row_h,
                );
                let pill = Rect::new(
                    rr.x + ROW_INSET,
                    rr.y + 1.0,
                    rr.width - ROW_INSET * 2.0,
                    rr.height - 2.0,
                );
                let is_selected = self.selected == Some(display_idx);
                let is_hovered = self.hovered == Some(display_idx);
                let right_edge = rr.right() - 14.0;
                let icon_x = rr.x + ROW_INSET + 10.0;

                if display_idx < offset
                    && let Some(res) = &self.spotlight
                {
                    if is_selected {
                        c.rounded_rect(pill, 6.0, selection);
                    } else if is_hovered {
                        c.rounded_rect(pill, 6.0, t.hover);
                    }
                    let icon_rect = Rect::new(
                        icon_x,
                        rr.y + (rr.height - ICON_SIZE) * 0.5,
                        ICON_SIZE,
                        ICON_SIZE,
                    );
                    if let Some(swatch) = res.swatch_color {
                        c.rounded_rect(icon_rect, 3.0, swatch);
                        c.stroke_rect(icon_rect, 3.0, 1.0, t.border);
                    } else if let Some(ch) = codicon_char(res.icon) {
                        let icon_color = if is_selected { t.accent } else { t.muted };
                        paint_icon_glyph(c, ch, icon_rect, icon_color, scale, icon_clock());
                    }
                    let text_left = icon_x + ICON_SLOT_W;
                    let hint = "Enter to copy";
                    let hw = font.measure(hint, caption_px).x;
                    let hy = rr.y + (rr.height - font.line_height(caption_px)) * 0.5;
                    c.text(font, hint, vec2(right_edge - hw, hy), caption_px, t.muted);
                    let text_y = rr.y + (rr.height - row_line_h) * 0.5;
                    let label_clip = Rect::new(
                        text_left,
                        rr.y,
                        (right_edge - hw - 12.0 - text_left).max(0.0),
                        rr.height,
                    );
                    c.clipped(label_clip, |c| {
                        let prefix = "Spotlight:";
                        let pw = font.measure(prefix, row_px).x + 8.0;
                        c.text(font, prefix, vec2(text_left, text_y), row_px, t.muted);
                        let answer = format!("= {}", res.answer);
                        c.text(
                            &label_font,
                            &answer,
                            vec2(text_left + pw, text_y),
                            row_px,
                            t.text,
                        );
                    });
                    if !self.filtered.rows.is_empty() {
                        c.fill_rect(
                            Rect::new(
                                rr.x + DIVIDER_PAD + ROW_INSET,
                                rr.bottom() - 1.0,
                                rr.width - 2.0 * (DIVIDER_PAD + ROW_INSET),
                                1.0,
                            ),
                            Color::rgba(1.0, 1.0, 1.0, 0.06),
                        );
                    }
                    continue;
                }

                let cmd_idx = display_idx - offset;
                let row = &self.filtered.rows[cmd_idx];

                if is_selected {
                    c.rounded_rect(pill, 6.0, selection);
                } else if is_hovered && row.enabled {
                    c.rounded_rect(pill, 6.0, t.hover);
                }

                // Hairline separating the Recent commands from the rest.
                if show_divider && cmd_idx == self.filtered.recent_count {
                    c.fill_rect(
                        Rect::new(
                            rr.x + DIVIDER_PAD + ROW_INSET,
                            rr.y,
                            rr.width - 2.0 * (DIVIDER_PAD + ROW_INSET),
                            1.0,
                        ),
                        Color::rgba(1.0, 1.0, 1.0, 0.06),
                    );
                }

                let choice = &row.choice;
                let fg = if row.enabled { t.text } else { t.muted };
                // High-contrast highlight on active selection pill across both dark & light themes.
                let match_color = if is_selected {
                    if t.is_dark() { Color::WHITE } else { t.accent }
                } else {
                    t.accent
                };
                let icon_color = if !row.enabled {
                    t.muted.with_alpha(0.6)
                } else if is_selected {
                    match_color
                } else {
                    t.muted
                };

                // Leading shared Codicon glyph (with extension-aware file icons for Quick Open).
                let resolved_icon = if choice.icon == "file" {
                    file_icon_for_name(&choice.text)
                } else {
                    choice.icon.as_str()
                };
                // Hosted rows keep their labels in one column, icon or not.
                let mut text_left = if self.hosted {
                    icon_x + ICON_SLOT_W
                } else {
                    icon_x
                };
                // A file looks as it does in the Explorer, its logo or the tint of its kind.
                let file = Path::new(&choice.text);
                let is_file = choice.icon == "file" || crate::workspace::hor_kind_icon(file).is_some_and(|icon| icon == choice.icon);
                let look = is_file.then(|| crate::workspace::file_look(file)).filter(|_| row.enabled);
                if let Some((Some(logo), tint)) = look {
                    let side = ICON_SIZE;
                    let rect = Rect::new(icon_x, (rr.y + (rr.height - side) * 0.5).round(), side, side);
                    crate::workspace::ExplorerPanel::draw_devicon_glyph(c, logo, rect, tint.unwrap_or(icon_color), scale);
                    text_left = icon_x + ICON_SLOT_W;
                } else if let Some(ch) = codicon_char(resolved_icon) {
                    let icon_color = look.and_then(|(_, tint)| tint).unwrap_or(icon_color);
                    let icon_rect = Rect::new(
                        icon_x,
                        rr.y + (rr.height - ICON_SIZE) * 0.5,
                        ICON_SIZE,
                        ICON_SIZE,
                    );
                    paint_icon_glyph(c, ch, icon_rect, icon_color, scale, icon_clock());
                    text_left = icon_x + ICON_SLOT_W;
                }

                // Right-aligned shortcut keycap (or muted detail / recent tag).
                // A hosted row's detail (a folder, a line's text) can be long: it follows the label.
                let reserved_right = if self.hosted {
                    0.0
                } else if !choice.keys.is_empty() {
                    let keys = shortcut_shown(&choice.keys, cfg!(target_os = "macos"));
                    let kw = font.measure(&keys, caption_px).x + 12.0;
                    let kx = right_edge - kw;
                    let ky = rr.y + (rr.height - 20.0) * 0.5;
                    let drawn = paint_keycap(c, font, &keys, vec2(kx, ky), t);
                    drawn.width + 12.0
                } else if !choice.detail.is_empty() {
                    let tw = font.measure(&choice.detail, caption_px).x;
                    let ty = rr.y + (rr.height - font.line_height(caption_px)) * 0.5;
                    c.text(
                        font,
                        &choice.detail,
                        vec2(right_edge - tw, ty),
                        caption_px,
                        t.muted,
                    );
                    tw + 12.0
                } else if row.is_recent && trimmed.is_empty() {
                    let label = "recent";
                    let tw = font.measure(label, caption_px).x;
                    let ty = rr.y + (rr.height - font.line_height(caption_px)) * 0.5;
                    c.text(
                        font,
                        label,
                        vec2(right_edge - tw, ty),
                        caption_px,
                        t.muted.with_alpha(0.7),
                    );
                    tw + 12.0
                } else {
                    0.0
                };

                // Quiet category, a clear gap after its colon, then the fuzzy-highlighted label.
                let text_y = rr.y + (rr.height - row_line_h) * 0.5;
                let label_clip = Rect::new(
                    text_left,
                    rr.y,
                    (right_edge - reserved_right - text_left).max(0.0),
                    rr.height,
                );
                c.clipped(label_clip, |c| {
                    let mut x = text_left;
                    if !choice.quiet.is_empty() {
                        let prefix = format!("{}:", choice.quiet);
                        c.text(font, &prefix, vec2(x, text_y), row_px, t.muted);
                        x += font.measure(&prefix, row_px).x + 8.0;
                    }
                    let spans = if self.hosted {
                        chosen_match_spans(&choice.text, &self.query)
                    } else {
                        label_match_spans(&choice.text, needle)
                    };
                    // White beside the nearly white label marks nothing, so the chosen row takes a
                    // lighter accent on its darker ground.
                    let letters = if is_selected && t.is_dark() {
                        let lighter = |part: f32| part + (1.0 - part) * 0.4;
                        let a = t.accent;
                        Color::rgba(lighter(a.r), lighter(a.g), lighter(a.b), a.a)
                    } else {
                        match_color
                    };
                    let end = draw_highlighted_text(
                        c,
                        &label_font,
                        &choice.text,
                        vec2(x, text_y),
                        row_px,
                        fg,
                        letters,
                        &spans,
                    );
                    if self.hosted && !choice.detail.is_empty() {
                        let ty = rr.y + (rr.height - font.line_height(caption_px)) * 0.5;
                        c.text(
                            font,
                            &choice.detail,
                            vec2(end + 10.0, ty),
                            caption_px,
                            t.muted,
                        );
                    }
                });
            }
        });

        self.paint_footer(c, font, t, caption_px, b);
    }

    /// The footer of every Spotlight mode: what the row is, then the keys as keycaps.
    fn paint_footer(&self, c: &mut Canvas, font: &Font, t: &Theme, px: f32, b: Rect) {
        let top = b.bottom() - FOOTER_H;
        c.fill_rect(
            Rect::new(b.x, top, b.width, 1.0),
            Color::rgba(1.0, 1.0, 1.0, 0.07),
        );
        let text_y = top + (FOOTER_H - font.line_height(px)) * 0.5;
        let enter = if self.hosted {
            "open"
        } else if self.selected == Some(0) && self.spotlight.is_some() {
            "copy"
        } else {
            "run"
        };
        // Laid out from the right edge.
        let mut right = b.right() - 14.0;
        for (key, word) in [
            ("Esc", "close"),
            ("Enter", enter),
            ("\u{2191}\u{2193}", "move"),
        ] {
            right -= font.measure(word, px).x;
            c.text(font, word, vec2(right, text_y), px, t.muted);
            right -= font.measure(key, px).x + 18.0;
            paint_keycap(c, font, key, vec2(right, top + (FOOTER_H - 20.0) * 0.5), t);
            right -= 12.0;
        }
        let left = b.x + 16.0;
        let text = self.footer_text();
        // Whole parts of it: half a word says nothing.
        let mut text = text.as_str();
        while font.measure(text, px).x > right - left
            && let Some((most, _)) = text.rsplit_once("   ")
        {
            text = most.trim_end_matches([' ', '\u{b7}']);
        }
        let clip = Rect::new(left, top, (right - left).max(0.0), FOOTER_H);
        c.clipped(clip, |c| {
            c.text(font, text, vec2(left, text_y), px, t.muted);
        });
    }
}
