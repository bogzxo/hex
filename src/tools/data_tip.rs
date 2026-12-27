//! The card with the value of what the mouse rests on while a program is stopped.

use std::cell::Cell;
use std::collections::HashSet;

use glam::Vec2;
use horizon_core::Rect;
use horizon_graphics::Font;
use horizon_input::{Event, InputEvent, Key, MouseButton, Phase};
use horizon_tooling::DebugVariable;
use horizon_ui::controls::TextBox;
use horizon_ui::look::parts::{self, Face, Variant};
use horizon_ui::look::{Icon, State, corner, height, icon, line, space, text};
use horizon_ui::theme::Elevation;
use horizon_ui::{Action, Cursor, EventCtx, Paint, Widget};

use super::debug::{DebugManager, is_unset, shown_value, value_offset};

const FONT_PX: f32 = text::SIDE;
const SMALL_PX: f32 = text::SMALL;
const PAD: f32 = space::GAP;
const HEADER_H: f32 = height::BUTTON;
const ROW_H: f32 = height::CHIP;
const BUTTON: f32 = height::CHIP;
const INDENT: f32 = space::EDGE;
const ROWS_SHOWN: usize = 12;
const NARROWEST: f32 = 180.0;
const WIDEST: f32 = 620.0;
/// The longest value that can be typed.
const LONGEST: usize = 4096;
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

/// What somebody types over a value.
fn field(value: &str) -> TextBox {
    let mut field = TextBox::new(value).bare();
    field.set_max_length(LONGEST);
    field.set_text_scale(FONT_PX / text::NAME);
    field.select(0, usize::MAX);
    field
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
    editing: Option<(Part, TextBox)>,
    /// The pointer went down in the field and marks its text.
    marks: bool,
    first_row: usize,
    /// A turn of the wheel that wasn't a whole row yet.
    turned: f32,
    hover: Option<Part>,
    /// Where it was drawn.
    card: Cell<Rect>,
    actions: Vec<TipAction>,
}

impl DataTip {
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
        let why = self.knows_why.then_some((Part::Why, "history", "Which statement gave it this value?"));
        std::iter::once((Part::Watch, "eye", "Watch it")).chain(why)
    }

    fn button_rect(card: Rect, nth: usize) -> Rect {
        let x = card.right() - space::TIGHT - BUTTON * (nth + 1) as f32;
        Rect::new(x, card.y + (HEADER_H - BUTTON) * 0.5, BUTTON, BUTTON)
    }

    /// The card under the word, or above it when there is no room below.
    fn place(&self, font: &Font, bounds: Rect) -> Rect {
        let Some(root) = &self.root else {
            return Rect::ZERO;
        };
        let wide = |name: &str, value: &DebugVariable| {
            let line = font.measure(name, FONT_PX).x + font.measure(&value.value, FONT_PX).x;
            line + value.type_name.as_deref().map_or(0.0, |ty| font.measure(ty, SMALL_PX).x + space::INNER)
        };
        let equals = font.measure(" = ", FONT_PX).x;
        let buttons = BUTTON * self.buttons().count() as f32;
        let header = wide(&self.expression, root) + equals + buttons + space::INNER;
        let rows = self.shown_rows();
        let rows = rows.map(|(_, row)| wide(&row.value.name, &row.value) + equals + INDENT * (row.depth + 1) as f32);
        let most = (bounds.width - space::INNER * 2.0).clamp(NARROWEST, WIDEST);
        let width = (rows.fold(header, f32::max) + PAD * 2.0).clamp(NARROWEST, most).ceil();
        let shown = self.rows.len().min(ROWS_SHOWN) as f32;
        let height = HEADER_H + if shown > 0.0 { shown * ROW_H + space::TIGHT * 2.0 } else { 0.0 };
        let edge = space::INNER;
        let x = self.word.x.min(bounds.right() - edge - width).max(bounds.x + edge);
        let below = self.word.bottom() + space::TIGHT;
        let y = if below + height <= bounds.bottom() - edge {
            below
        } else {
            (self.word.y - space::TIGHT - height).max(bounds.y + edge)
        };
        Rect::new(x.round(), y.round(), width, height)
    }

    fn row_rect(card: Rect, nth: usize) -> Rect {
        let inside = card.width - space::TIGHT * 2.0;
        Rect::new(card.x + space::TIGHT, card.y + HEADER_H + space::TIGHT + ROW_H * nth as f32, inside, ROW_H)
    }

    /// Where the expression is written with its value.
    fn root_place(&self, card: Rect) -> Rect {
        let buttons = BUTTON * self.buttons().count() as f32;
        Rect::new(card.x + PAD, card.y, (card.width - PAD * 2.0 - buttons).max(0.0), HEADER_H)
    }

    /// Where a row in `place` is written, behind its arrow.
    fn row_place(place: Rect, depth: usize) -> Rect {
        let x = place.x + space::HAIR + INDENT * depth as f32 + INDENT + space::HAIR;
        Rect::new(x, place.y, (place.right() - space::TIGHT - x).max(0.0), ROW_H)
    }

    /// Where a new value is typed.
    fn field_place(&self, font: &Font) -> Option<Rect> {
        let ((part, _), card) = (self.editing.as_ref()?, self.card()?);
        let (name, place) = match *part {
            Part::Row(index) => {
                let nth = index.checked_sub(self.first_row).filter(|nth| *nth < ROWS_SHOWN)?;
                let row = self.rows.get(index)?;
                (&row.value.name, Self::row_place(Self::row_rect(card, nth), row.depth))
            }
            _ => (&self.expression, self.root_place(card)),
        };
        // The field has some room of its own before its text.
        let x = place.x + value_offset(font, FONT_PX, &format!("{name} =")) - space::INNER;
        Some(Rect::new(x, place.y, (place.right() - x).max(0.0), place.height))
    }

    /// Hands something to the field. True when the field took it.
    fn to_field(&mut self, ctx: &mut EventCtx, event: &Event) -> bool {
        let Some(place) = self.field_place(&ctx.font) else {
            return false;
        };
        let Some((_, field)) = &mut self.editing else {
            return false;
        };
        let mut child = ctx.nested(place);
        field.event(&mut child, event);
        let is_done = child.take_actions().iter().any(|action| matches!(action, Action::Submitted(_)));
        let is_taken = ctx.absorb(child);
        if is_done {
            self.take_edit();
        }
        ctx.redraw();
        is_taken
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

    /// One line of a name, its value and its type, or the field that changes the value.
    fn paint_value(&self, ctx: &mut Paint<'_>, part: Part, name: &str, changed: bool, place: Rect) {
        let Some(value) = self.value_of(part) else {
            return;
        };
        let (font, t) = (ctx.font, ctx.theme);
        let name = format!("{name} =");
        let editing = self.editing.as_ref().filter(|(editing, _)| *editing == part);
        if let (Some((_, field)), Some(at)) = (editing, self.field_place(font)) {
            parts::word(ctx.canvas, font, place, &name, FONT_PX, t.quiet());
            field.paint(&mut Paint { canvas: &mut *ctx.canvas, bounds: at, ..*ctx });
            return;
        }
        let mut room = place;
        parts::word(ctx.canvas, font, room, &name, FONT_PX, t.quiet());
        let shown = shown_value(&value.value, value.type_name.as_deref());
        let ink = match (changed, is_unset(&value.value, value.type_name.as_deref())) {
            (true, _) => t.held(),
            (false, true) => t.quiet(),
            (false, false) => t.ink(),
        };
        let by = value_offset(font, FONT_PX, &name).min(room.width);
        (room.x, room.width) = (room.x + by, room.width - by);
        let end = parts::word(ctx.canvas, font, room, shown, FONT_PX, ink) + space::INNER;
        if let Some(kind) = value.type_name.as_deref().filter(|_| end < room.right()) {
            let room = Rect::new(end, room.y, room.right() - end, room.height);
            parts::word(ctx.canvas, font, room, kind, SMALL_PX, t.quiet());
        }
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
                    self.editing = Some((part, field(&value.value)));
                }
                ctx.focus();
            }
        }
    }

    fn take_edit(&mut self) {
        let Some((part, field)) = self.editing.take() else {
            return;
        };
        let value = field.text().to_owned();
        if self.value_of(part).is_none_or(|before| before.value == value) {
            return;
        }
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
        (value.reference <= 0 && !value.read_only).then(|| "Press to set the value".to_owned())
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
        let t = ctx.theme;
        parts::lifted(ctx.canvas, t, card, t.radius(corner::FLOAT), t.popup(), Elevation::E2);
        for (nth, (part, name, _)) in self.buttons().enumerate() {
            let Some(icon) = Icon::named(name) else { continue };
            let state = State::over(self.hover == Some(part));
            parts::button(ctx.canvas, ctx.font, t, Self::button_rect(card, nth), Face::icon(icon), Variant::Ghost, state);
        }
        self.paint_value(ctx, Part::Root, &self.expression, false, self.root_place(card));
        if self.rows.is_empty() {
            return;
        }
        parts::rule(ctx.canvas, t, card.x, card.y + HEADER_H, card.width);
        for (nth, (index, row)) in self.shown_rows().enumerate() {
            let place = Self::row_rect(card, nth);
            let is_over = self.hover == Some(Part::Row(index));
            parts::row(ctx.canvas, t, place, false, if is_over { 1.0 } else { 0.0 });
            let value = Self::row_place(place, row.depth);
            if row.value.reference > 0 {
                let arrow = Rect::new(value.x - INDENT, place.y, icon::ARROW, ROW_H);
                parts::fold(ctx.canvas, t, arrow, row.open);
            }
            self.paint_value(ctx, Part::Row(index), &row.value.name, row.changed, value);
        }
        if self.rows.len() > ROWS_SHOWN {
            let track = ROWS_SHOWN as f32 * ROW_H;
            let all = self.rows.len() as f32;
            let top = card.y + HEADER_H + space::TIGHT + track * self.first_row as f32 / all;
            let high = (track * ROWS_SHOWN as f32 / all).max(space::STEP);
            let thumb = Rect::new(card.right() - space::TIGHT - line::THIN, top, space::TIGHT, high);
            parts::scroll(ctx.canvas, t, thumb, State::Rest);
        }
    }

    fn tick(&mut self, ctx: &mut EventCtx, dt: f32) {
        if let Some(place) = self.field_place(&ctx.font)
            && let Some((_, field)) = &mut self.editing
        {
            ctx.forward(place, |child| field.tick(child, dt));
        }
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        if !self.is_open() {
            return;
        }
        match &event.event {
            InputEvent::MouseMotion(point) => {
                if self.marks {
                    self.to_field(ctx, event);
                    ctx.consume();
                    return;
                }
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
            InputEvent::Pointer(up) if self.marks && matches!(up.phase, Phase::Up | Phase::Cancel) => {
                self.to_field(ctx, event);
                self.marks = false;
                ctx.release();
                ctx.consume();
            }
            InputEvent::Pointer(press) if press.phase == Phase::Down && press.button == MouseButton::Left => {
                if self.field_place(&ctx.font).is_some_and(|field| field.contains(press.position)) {
                    self.marks = true;
                    self.to_field(ctx, event);
                    ctx.focus();
                    ctx.capture();
                    ctx.consume();
                } else if let Some(part) = self.part_at(press.position) {
                    self.press(ctx, part);
                    ctx.consume();
                    ctx.redraw();
                }
            }
            InputEvent::Key { key: Key::Escape, down: true, .. } if self.is_editing() => {
                self.editing = None;
                ctx.consume();
                ctx.redraw();
            }
            _ if ctx.focused && self.is_editing() => {
                if self.to_field(ctx, event) {
                    ctx.consume();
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
            editing: Some((Part::Row(1), field("7"))),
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
