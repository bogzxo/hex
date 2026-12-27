//! The card with the value of what the mouse rests on while a program is stopped.

use horizon_ui::look::corner;
use std::cell::Cell;
use std::collections::HashSet;

use glam::Vec2;
use horizon_core::Rect;
use horizon_graphics::Font;
use horizon_input::{Event, InputEvent, Key, MouseButton, Phase};
use horizon_tooling::DebugVariable;
use horizon_ui::theme::Elevation;
use horizon_ui::{Cursor, EventCtx, Paint, Widget};

use super::debug::{DebugManager, is_unset, shown_value, value_offset};
use super::debug_console::InputLine;
use super::debug_ui::{edit_key, paint_input};

const FONT_PX: f32 = 12.5;
const SMALL_PX: f32 = 11.0;
const PAD: f32 = 10.0;
const HEADER_H: f32 = 28.0;
const ROW_H: f32 = 22.0;
const BUTTON: f32 = 24.0;
const INDENT: f32 = 14.0;
const ROWS_SHOWN: usize = 12;
const NARROWEST: f32 = 180.0;
const WIDEST: f32 = 620.0;
/// More of what is in a list than this isn't laid out. The debug panel has all of it.
const MOST_ROWS: usize = 500;

/// What `line` means with the word from `start` to `end`: the word with what it belongs to, as in `self.position.x`. `None`
/// for a call, which would run something, and for what comes out of one.
pub fn looked_expression(line: &str, start: usize, end: usize) -> Option<&str> {
    let word = line.get(start..end)?;
    if word.is_empty() || word.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let after = line[end..].trim_start();
    let is_macro = ["!(", "![", "!{"].iter().any(|open| after.starts_with(open));
    if after.starts_with('(') || is_macro {
        return None;
    }
    let mut from = start;
    loop {
        let before = &line[..from];
        let link = ["?.", "->", "::"].into_iter().find(|link| before.ends_with(link));
        let link = link.or((before.ends_with('.') && !before.ends_with("..")).then_some("."));
        let Some(link) = link else {
            return Some(&line[from..end]);
        };
        let mut owner = &before[..before.len() - link.len()];
        while owner.ends_with(']') {
            owner = &owner[..index_start(owner)?];
        }
        let name = owner.trim_end_matches(|c: char| c.is_alphanumeric() || c == '_').len();
        if name == owner.len() {
            return None;
        }
        from = name;
    }
}

/// Where the last `[...]` of `text` starts, `None` when a call is in it.
fn index_start(text: &str) -> Option<usize> {
    let mut depth = 0;
    for (at, c) in text.char_indices().rev() {
        match c {
            ']' => depth += 1,
            '[' if depth == 1 => return Some(at),
            '[' => depth -= 1,
            '(' => return None,
            _ => {}
        }
    }
    None
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TipRow {
    /// What it is in, to give it another value.
    parent: i32,
    value: DebugVariable,
    depth: usize,
    open: bool,
    changed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TipAction {
    Toggle(i32),
    Watch(String),
    /// Which statement gave it its value.
    Why(String),
    Set { parent: i32, name: String, value: String },
    SetRoot { expression: String, value: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Root,
    Row(usize),
    Why,
    Watch,
}

#[derive(Default)]
pub struct DataTip {
    /// The word it is about.
    word: Rect,
    expression: String,
    root: Option<DebugVariable>,
    rows: Vec<TipRow>,
    /// Only the debugger of HIDL knows what changed a value.
    knows_why: bool,
    editing: Option<(Part, InputLine)>,
    first_row: usize,
    /// A turn of the wheel that wasn't a whole row yet.
    turned: f32,
    hover: Option<Part>,
    /// Where it was drawn.
    card: Cell<Rect>,
    icon_font: Option<Font>,
    actions: Vec<TipAction>,
}

impl DataTip {
    pub fn new(icon_font: Font) -> Self {
        Self { icon_font: Some(icon_font), ..Self::default() }
    }

    /// Shows `root`, or shows it anew when something in it was opened or answered. True when it looks different now.
    pub fn show(&mut self, word: Rect, expression: &str, root: &DebugVariable, debug: &DebugManager) -> bool {
        let mut rows = Vec::new();
        let mut above = HashSet::new();
        rows_of(debug, root.reference, 0, &mut above, &mut rows);
        let same = self.word == word
            && self.expression == expression
            && self.root.as_ref() == Some(root)
            && self.rows == rows
            && self.knows_why == debug.is_hidl();
        if same {
            return false;
        }
        if self.expression != expression {
            (self.first_row, self.turned, self.hover, self.editing) = (0, 0.0, None, None);
        }
        self.follow_edit(&rows);
        self.expression = expression.to_owned();
        self.root = Some(root.clone());
        self.first_row = self.first_row.min(rows.len().saturating_sub(ROWS_SHOWN));
        (self.word, self.rows, self.knows_why) = (word, rows, debug.is_hidl());
        true
    }

    /// What is being written stays with its variable, which is in another row of `rows` when something above it was
    /// opened. It ends when the variable isn't there any more.
    fn follow_edit(&mut self, rows: &[TipRow]) {
        self.editing = self.editing.take().and_then(|(part, input)| {
            let Part::Row(index) = part else {
                return Some((part, input));
            };
            let row = self.rows.get(index)?;
            let is_it = |other: &TipRow| other.parent == row.parent && other.value.name == row.value.name;
            let number = self.rows[..index].iter().filter(|other| is_it(other)).count();
            let (index, _) = rows.iter().enumerate().filter(|(_, other)| is_it(other)).nth(number)?;
            Some((Part::Row(index), input))
        });
    }

    pub fn close(&mut self) {
        self.root = None;
        self.rows.clear();
        self.expression.clear();
        self.editing = None;
        self.card.set(Rect::ZERO);
    }

    pub fn is_open(&self) -> bool {
        self.root.is_some()
    }

    /// Where the card is on the screen, once it was drawn.
    pub fn card(&self) -> Option<Rect> {
        let card = self.card.get();
        (self.is_open() && !card.is_empty()).then_some(card)
    }

    pub fn is_editing(&self) -> bool {
        self.editing.is_some()
    }

    pub fn stop_editing(&mut self) {
        self.editing = None;
    }

    pub fn drain_actions(&mut self) -> Vec<TipAction> {
        std::mem::take(&mut self.actions)
    }

    fn shown_rows(&self) -> impl Iterator<Item = (usize, &TipRow)> {
        self.rows.iter().enumerate().skip(self.first_row).take(ROWS_SHOWN)
    }

    fn buttons(&self) -> impl Iterator<Item = (Part, &'static str, &'static str)> {
        let why = self.knows_why.then_some((Part::Why, "history", "Which Statement Gave It This Value?"));
        std::iter::once((Part::Watch, "eye", "Add to Watch")).chain(why)
    }

    fn button_rect(card: Rect, nth: usize) -> Rect {
        let x = card.right() - 4.0 - BUTTON * (nth + 1) as f32;
        Rect::new(x, card.y + (HEADER_H - BUTTON) * 0.5, BUTTON, BUTTON)
    }

    /// The card under the word, or above it when there is no room below.
    fn place(&self, font: &Font, bounds: Rect) -> Rect {
        let Some(root) = &self.root else {
            return Rect::ZERO;
        };
        let wide = |name: &str, value: &DebugVariable| {
            let line = font.measure(name, FONT_PX).x + font.measure(&value.value, FONT_PX).x;
            line + value.type_name.as_deref().map_or(0.0, |ty| font.measure(ty, SMALL_PX).x + 8.0)
        };
        let equals = font.measure(" = ", FONT_PX).x;
        let header = wide(&self.expression, root) + equals + BUTTON * self.buttons().count() as f32 + 8.0;
        let rows = self.shown_rows();
        let rows = rows.map(|(_, row)| wide(&row.value.name, &row.value) + equals + INDENT * (row.depth + 1) as f32);
        let most = (bounds.width - 16.0).clamp(NARROWEST, WIDEST);
        let width = (rows.fold(header, f32::max) + PAD * 2.0).clamp(NARROWEST, most).ceil();
        let shown = self.rows.len().min(ROWS_SHOWN) as f32;
        let height = HEADER_H + if shown > 0.0 { shown * ROW_H + 8.0 } else { 0.0 };
        let x = self.word.x.min(bounds.right() - 8.0 - width).max(bounds.x + 8.0);
        let below = self.word.bottom() + 4.0;
        let y = if below + height <= bounds.bottom() - 8.0 {
            below
        } else {
            (self.word.y - 4.0 - height).max(bounds.y + 8.0)
        };
        Rect::new(x.round(), y.round(), width, height)
    }

    fn row_rect(card: Rect, nth: usize) -> Rect {
        Rect::new(card.x + 4.0, card.y + HEADER_H + 4.0 + ROW_H * nth as f32, card.width - 8.0, ROW_H)
    }

    fn part_at(&self, point: Vec2) -> Option<Part> {
        let card = self.card().filter(|card| card.contains(point))?;
        if point.y < card.y + HEADER_H {
            let button = self.buttons().enumerate().find(|(nth, _)| Self::button_rect(card, *nth).contains(point));
            return Some(button.map_or(Part::Root, |(_, (part, ..))| part));
        }
        let mut rows = self.shown_rows().enumerate();
        rows.find(|(nth, _)| Self::row_rect(card, *nth).contains(point)).map(|(_, (index, _))| Part::Row(index))
    }

    fn value_of(&self, part: Part) -> Option<&DebugVariable> {
        match part {
            Part::Row(index) => self.rows.get(index).map(|row| &row.value),
            _ => self.root.as_ref(),
        }
    }

    fn icon(&self, ctx: &mut Paint<'_>, name: &str, place: Rect, color: horizon_core::Color) {
        let (Some(font), Some(icon)) = (&self.icon_font, crate::theme::Theme::codicon(name)) else {
            return;
        };
        let icon = icon.to_string();
        let size = Vec2::new(font.measure(&icon, 13.0).x, font.line_height(13.0));
        let at = place.min() + (place.size() - size) * 0.5;
        ctx.canvas.text(font, &icon, at.round(), 13.0, color);
    }

    /// One line of a name, its value and its type, or the field that changes the value.
    fn paint_value(&self, ctx: &mut Paint<'_>, part: Part, name: &str, changed: bool, place: Rect) {
        let Some(value) = self.value_of(part) else {
            return;
        };
        if let Some((_, input)) = self.editing.as_ref().filter(|(editing, _)| *editing == part) {
            let place = Rect::new(place.x - 8.0, place.y, place.width + 8.0, place.height);
            paint_input(ctx.canvas, ctx.font, ctx.theme, place, &format!("{name} ="), input, ctx.focused);
            return;
        }
        let (font, theme) = (ctx.font, ctx.theme);
        let y = (place.y + (place.height - font.line_height(FONT_PX)) * 0.5).round();
        let name = format!("{name} =");
        let value_x = place.x + value_offset(font, FONT_PX, &name);
        let shown = shown_value(&value.value, value.type_name.as_deref());
        let color = match (changed, is_unset(&value.value, value.type_name.as_deref())) {
            (true, _) => theme.accent,
            (false, true) => theme.muted,
            (false, false) => theme.text,
        };
        ctx.canvas.clipped(place, |c| {
            c.text(font, &name, Vec2::new(place.x, y), FONT_PX, theme.muted);
            c.text(font, shown, Vec2::new(value_x, y), FONT_PX, color);
            if let Some(ty) = &value.type_name {
                let x = value_x + font.measure(shown, FONT_PX).x + 8.0;
                c.text(font, ty, Vec2::new(x, y + 1.0), SMALL_PX, theme.muted);
            }
        });
    }

    fn press(&mut self, ctx: &mut EventCtx, part: Part) {
        let Some(value) = self.value_of(part).cloned() else {
            return;
        };
        match part {
            Part::Watch => self.actions.push(TipAction::Watch(self.expression.clone())),
            Part::Why => self.actions.push(TipAction::Why(self.expression.clone())),
            Part::Root | Part::Row(_) if value.reference > 0 => {
                if part != Part::Root {
                    self.actions.push(TipAction::Toggle(value.reference));
                }
            }
            Part::Root | Part::Row(_) if value.read_only => {}
            Part::Root | Part::Row(_) => {
                if self.editing.as_ref().is_none_or(|(editing, _)| *editing != part) {
                    self.editing = Some((part, InputLine::with_text(value.value)));
                }
                ctx.focus();
            }
        }
    }

    fn take_edit(&mut self) {
        let Some((part, input)) = self.editing.take() else {
            return;
        };
        if self.value_of(part).is_none_or(|value| value.value == input.text) {
            return;
        }
        let value = input.text;
        self.actions.push(match part {
            Part::Row(index) => {
                let row = &self.rows[index];
                TipAction::Set { parent: row.parent, name: row.value.name.clone(), value }
            }
            _ => TipAction::SetRoot { expression: self.expression.clone(), value },
        });
    }
}

/// What is in `parent` as far as it is open and was answered. `above` holds what it is in itself, for a value that has
/// itself in it.
fn rows_of(debug: &DebugManager, parent: i32, depth: usize, above: &mut HashSet<i32>, rows: &mut Vec<TipRow>) {
    if parent <= 0 || !above.insert(parent) {
        return;
    }
    for (index, value) in debug.cached_variables(parent).iter().enumerate() {
        if rows.len() >= MOST_ROWS {
            break;
        }
        let open = value.reference > 0 && debug.open_values().contains(&value.reference);
        let changed = debug.changed_values().contains(&(parent, index));
        rows.push(TipRow { parent, value: value.clone(), depth, open, changed });
        if open {
            rows_of(debug, value.reference, depth + 1, above, rows);
        }
    }
    above.remove(&parent);
}

impl Widget for DataTip {
    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        available
    }

    fn visual_outset(&self) -> f32 {
        Elevation::E2.outset()
    }

    /// It lies over all of the editor, but only the card is in the way of the mouse.
    fn contains_hit_point(&self, _bounds: Rect, _font: &Font, point: Vec2) -> bool {
        self.card().is_some_and(|card| card.contains(point))
    }

    fn cursor(&self, _bounds: Rect, point: Vec2) -> Option<Cursor> {
        let part = self.part_at(point)?;
        let value = self.value_of(part)?;
        let editing = self.editing.as_ref().is_some_and(|(editing, _)| *editing == part);
        let plain = matches!(part, Part::Root) && (value.reference > 0 || value.read_only);
        Some(match (editing, plain) {
            (true, _) => Cursor::Text,
            (false, true) => Cursor::Default,
            (false, false) => Cursor::Pointer,
        })
    }

    fn tooltip_at(&self, _bounds: Rect, point: Vec2) -> Option<String> {
        let part = self.part_at(point)?;
        if let Some((.., tooltip)) = self.buttons().find(|(button, ..)| *button == part) {
            return Some(tooltip.to_owned());
        }
        let value = self.value_of(part)?;
        (value.reference <= 0 && !value.read_only).then(|| "Click to Change the Value".to_owned())
    }

    fn accepts_text(&self) -> bool {
        self.is_editing()
    }

    fn accepts_scroll(&self) -> bool {
        self.rows.len() > ROWS_SHOWN
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let card = self.place(ctx.font, ctx.bounds);
        self.card.set(card);
        if card.is_empty() {
            return;
        }
        horizon_ui::look::parts::lifted(ctx.canvas, ctx.theme, card, 8.0, ctx.theme.popup(), Elevation::E2);
        let buttons: Vec<_> = self.buttons().collect();
        for (nth, (part, icon, _)) in buttons.iter().enumerate() {
            let place = Self::button_rect(card, nth);
            let hovered = self.hover == Some(*part);
            if hovered {
                ctx.canvas.rounded_rect(place, ctx.theme.radius(corner::FIELD), ctx.theme.hover);
            }
            self.icon(ctx, icon, place, if hovered { ctx.theme.text } else { ctx.theme.muted });
        }
        let width = card.width - PAD * 2.0 - BUTTON * buttons.len() as f32;
        self.paint_value(ctx, Part::Root, &self.expression, false, Rect::new(card.x + PAD, card.y, width, HEADER_H));
        if self.rows.is_empty() {
            return;
        }
        ctx.canvas.fill_rect(Rect::new(card.x, card.y + HEADER_H, card.width, 1.0), ctx.theme.border);
        for (nth, (index, row)) in self.shown_rows().enumerate() {
            let place = Self::row_rect(card, nth);
            if self.hover == Some(Part::Row(index)) {
                ctx.canvas.rounded_rect(place, ctx.theme.radius(corner::FIELD), ctx.theme.hover);
            }
            let x = place.x + 2.0 + INDENT * row.depth as f32;
            if row.value.reference > 0 {
                let icon = if row.open { "chevron-down" } else { "chevron-right" };
                self.icon(ctx, icon, Rect::new(x, place.y, INDENT, ROW_H), ctx.theme.muted);
            }
            let x = x + INDENT + 2.0;
            let value = Rect::new(x, place.y, (place.right() - 4.0 - x).max(0.0), ROW_H);
            self.paint_value(ctx, Part::Row(index), &row.value.name, row.changed, value);
        }
        if self.rows.len() > ROWS_SHOWN {
            let track = ROWS_SHOWN as f32 * ROW_H;
            let all = self.rows.len() as f32;
            let top = card.y + HEADER_H + 4.0 + track * self.first_row as f32 / all;
            let bar = Rect::new(card.right() - 5.0, top, 3.0, (track * ROWS_SHOWN as f32 / all).max(12.0));
            ctx.canvas.rounded_rect(bar, 1.5, ctx.theme.muted.with_alpha(0.5));
        }
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        if !self.is_open() {
            return;
        }
        match &event.event {
            InputEvent::MouseMotion(point) => {
                let hover = self.part_at(*point);
                if hover != self.hover {
                    self.hover = hover;
                    ctx.redraw();
                }
            }
            InputEvent::Scroll(scroll) if self.rows.len() > ROWS_SHOWN => {
                let page = Vec2::splat(ROWS_SHOWN as f32 * ROW_H);
                let rows = self.turned - scroll.pixels(page).y / ROW_H;
                let last = (self.rows.len() - ROWS_SHOWN) as f32;
                let to = (self.first_row as f32 + rows).clamp(0.0, last);
                self.first_row = to as usize;
                self.turned = to.fract();
                self.hover = self.part_at(event.mouse);
                ctx.consume();
                ctx.redraw();
            }
            InputEvent::Pointer(press) if press.phase == Phase::Down && press.button == MouseButton::Left => {
                if let Some(part) = self.part_at(press.position) {
                    self.press(ctx, part);
                    ctx.consume();
                    ctx.redraw();
                }
            }
            InputEvent::Key { key, down: true, .. } if self.is_editing() => {
                match key {
                    Key::Enter | Key::KeypadEnter => self.take_edit(),
                    Key::Escape => self.editing = None,
                    _ => {
                        let Some((_, input)) = &mut self.editing else {
                            return;
                        };
                        if !edit_key(input, *key) {
                            return;
                        }
                    }
                }
                ctx.consume();
                ctx.redraw();
            }
            InputEvent::Text(text) | InputEvent::Paste(text) => {
                if let Some((_, input)) = &mut self.editing {
                    input.insert(text.lines().next().unwrap_or(""));
                    ctx.consume();
                    ctx.redraw();
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The word is the one that ends at `|`.
    fn looked(line: &str) -> Option<String> {
        let end = line.find('|').unwrap();
        let line = line.replace('|', "");
        let start = line[..end].trim_end_matches(|c: char| c.is_alphanumeric() || c == '_').len();
        looked_expression(&line, start, end).map(str::to_owned)
    }

    #[test]
    fn a_value_is_looked_at_with_what_it_belongs_to() {
        for (line, expression) in [
            ("let speed| = 4;", "speed"),
            ("    self.position.x| += 1.0;", "self.position.x"),
            ("    self.position|.x += 1.0;", "self.position"),
            ("node->next|->value", "node->next"),
            ("ratio * rows[i][j + 1].height|", "rows[i][j + 1].height"),
            ("for i in 0..count| {", "count"),
            ("player?.name|", "player?.name"),
            ("if a| != b", "a"),
        ] {
            assert_eq!(looked(line).as_deref(), Some(expression), "{line}");
        }
    }

    #[test]
    fn a_new_value_goes_to_the_variable_it_was_written_for() {
        let row = |parent: i32, name: &str, reference: i32| TipRow {
            parent,
            value: DebugVariable {
                name: name.to_owned(),
                value: "1".to_owned(),
                type_name: None,
                reference,
                read_only: false,
                evaluate_name: None,
                memory_reference: None,
                indexed_variables: None,
                named_variables: None,
            },
            depth: 0,
            open: false,
            changed: false,
        };
        let closed = || vec![row(1, "a", 2), row(1, "b", 0)];
        let writing = || DataTip {
            rows: closed(),
            editing: Some((Part::Row(1), InputLine::with_text("7".to_owned()))),
            ..DataTip::default()
        };
        let mut tip = writing();
        let opened = vec![row(1, "a", 2), row(2, "b", 0), row(2, "c", 0), row(1, "b", 0)];
        tip.follow_edit(&opened);
        tip.rows = opened;
        tip.take_edit();
        assert_eq!(tip.drain_actions(), [TipAction::Set { parent: 1, name: "b".into(), value: "7".into() }]);

        // After a step the values have other numbers.
        let mut tip = writing();
        tip.follow_edit(&[row(8, "a", 9), row(8, "b", 0)]);
        assert!(!tip.is_editing());
    }

    #[test]
    fn a_look_never_calls_anything() {
        for line in
            ["fire|(target)", "world.spawn| (x)", "first(list).name|", "rows[next()].height|", "println|!(\"\")", "42|"]
        {
            assert_eq!(looked(line), None, "{line}");
        }
    }
}
