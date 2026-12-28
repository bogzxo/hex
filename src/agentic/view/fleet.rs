//! The list of chats at the left: parts that fold, two lines for each chat, and a field to search in.

use horizon_ui::look::{Icon, State, control, height, icon, line, parts, space, text};

use super::{AgenticView, Color, Field, Focus, Frame, Hit, Paint, Rect, Theme, Vec2, ViewChat};
use crate::agentic::rows::{Dot, Part};

/// The two lines of a chat.
const CHAT: f32 = 48.0;
/// The name of a part.
const HEAD: f32 = 36.0;
/// How far in the text of a chat begins, behind its dot.
const TEXT: f32 = 30.0;

/// What stands in the list, by its number in the snapshot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Entry {
    Part(Part),
    Chat(usize),
}

/// The dot of a chat. Only a ring is left of the one that has changed nothing, with the `ground` of the row in it.
pub(super) fn dot(canvas: &mut horizon_graphics::Canvas, t: &Theme, at: Vec2, dot: Dot, ground: Color) {
    let ink = match dot {
        Dot::Needs => t.warning(),
        Dot::Works => t.info(),
        Dot::Changed => t.success,
        Dot::Failed => t.danger,
        Dot::Said => t.quiet(),
    };
    canvas.circle(at, control::POINT, ink);
    if dot == Dot::Said {
        canvas.circle(at, control::POINT - line::THIN, ground);
    }
}

impl AgenticView {
    /// The entries from the top of the list, each with where it begins and how high it is, and how high all are.
    pub(super) fn fleet_entries(&self) -> (Vec<(f32, f32, Entry)>, f32) {
        let mut entries = Vec::with_capacity(self.snap.chats.len() + Part::ALL.len());
        let mut end = 0.0;
        for part in Part::ALL {
            let mut chats = self.snap.chats.iter().enumerate().filter(|(_, chat)| chat.part == part).map(|(at, _)| at).peekable();
            if chats.peek().is_none() {
                continue;
            }
            if end > 0.0 {
                end += space::INNER;
            }
            entries.push((end, HEAD, Entry::Part(part)));
            end += HEAD;
            // Whoever searches wants to see all that was found.
            if self.closed_parts.contains(&part) && !self.snap.filter_active {
                continue;
            }
            for at in chats {
                entries.push((end, CHAT, Entry::Chat(at)));
                end += CHAT;
            }
        }
        (entries, end + space::INNER)
    }

    /// Where the list is, below the head and the field.
    pub(super) fn fleet_list(&self, bounds: Rect) -> Rect {
        let top = height::HEAD + if self.searches() { height::BUTTON + space::INNER } else { 0.0 };
        Rect::new(bounds.x, bounds.y + top, self.fleet_width(bounds), (bounds.height - top).max(0.0))
    }

    pub(super) fn fleet_max_scroll(&self, list: Rect) -> f32 {
        (self.fleet_entries().1 - list.height).max(0.0)
    }

    /// Whether the field to search in is open.
    pub(super) fn searches(&self) -> bool {
        self.focus == Some(Focus::Filter) || !self.filter.text.is_empty()
    }

    /// The buttons in the head, from the right.
    fn fleet_buttons(fleet: Rect) -> [(Rect, Hit, Icon); 2] {
        let side = height::BUTTON;
        let button = |at: f32| Rect::new(fleet.right() - space::INNER - side * at, fleet.y + (height::HEAD - side) * 0.5, side, side);
        [(button(1.0), Hit::NewChat, Icon::ADD), (button(2.0), Hit::Search, Icon::SEARCH)]
    }

    fn fleet_field(fleet: Rect) -> Rect {
        Rect::new(fleet.x + space::EDGE, fleet.y + height::HEAD, (fleet.width - space::EDGE * 2.0).max(0.0), height::BUTTON)
    }

    /// The close sign of a chat, which is there while the pointer is on it.
    fn close_of(row: Rect) -> Rect {
        Rect::new(row.right() - space::EDGE - height::CHIP + space::TIGHT, row.y + space::NEAR, height::CHIP, height::CHIP)
    }

    pub(super) fn fleet_hits(&self, bounds: Rect, fleet: Rect, hits: &mut Vec<(Rect, Hit)>) {
        if fleet.width < super::FLEET[0] * 0.5 {
            return;
        }
        hits.extend(Self::fleet_buttons(fleet).map(|(place, hit, _)| (place, hit)));
        if self.searches() {
            let field = Self::fleet_field(fleet);
            hits.push((field, Hit::Filter));
            hits.push((Rect::new(field.right() - field.height, field.y, field.height, field.height), Hit::ClearFilter));
        }
        let list = self.fleet_list(bounds);
        for (top, high, entry) in self.fleet_entries().0 {
            let row = Rect::new(fleet.x, list.y + top - self.fleet_scroll.get(), fleet.width, high);
            let hit = match entry {
                Entry::Part(part) => Hit::Part(part),
                Entry::Chat(at) => Hit::Chat(self.snap.chats[at].id),
            };
            hits.extend(row.intersection(list).map(|seen| (seen, hit)));
            if let Hit::Chat(id) = hit {
                hits.extend(Self::close_of(row).intersection(list).map(|seen| (seen, Hit::CloseChat(id))));
            }
        }
    }

    pub(super) fn paint_fleet(&self, ctx: &mut Paint<'_>, frame: &Frame) {
        let (t, fleet) = (*ctx.theme, frame.fleet);
        if fleet.width <= 0.0 {
            return;
        }
        ctx.canvas.fill_rect(fleet, t.panel());
        if fleet.width < super::FLEET[0] * 0.5 {
            return;
        }
        let buttons = Self::fleet_buttons(fleet);
        parts::head(ctx.canvas, &t, Rect::new(fleet.x, fleet.y, fleet.width, height::HEAD), "Chats", buttons[1].0.x);
        for (place, hit, sign) in buttons {
            parts::button(ctx.canvas, ctx.font, &t, place, parts::Face::icon(sign), parts::Variant::Ghost, self.state(hit));
        }
        if self.searches() {
            self.paint_filter(ctx, Self::fleet_field(fleet));
        }
        let list = self.fleet_list(ctx.bounds);
        let (entries, _) = self.fleet_entries();
        if entries.is_empty() {
            let says = if self.snap.filter_active { "No chat has that in it" } else { "No chat yet" };
            let room = Rect::new(list.x + space::EDGE, list.y, (list.width - space::EDGE * 2.0).max(0.0), HEAD);
            parts::word(ctx.canvas, ctx.font, room, says, text::NAME, t.quiet());
            return;
        }
        let font = ctx.font.clone();
        ctx.canvas.clipped(list, |canvas| {
            for (top, high, entry) in entries {
                let row = Rect::new(fleet.x, list.y + top - self.fleet_scroll.get(), fleet.width, high);
                if row.bottom() < list.y || row.y > list.bottom() {
                    continue;
                }
                match entry {
                    Entry::Part(part) => {
                        if top > 0.0 {
                            parts::rule(canvas, &t, row.x, row.y, row.width);
                        }
                        let count = self.snap.chats.iter().filter(|chat| chat.part == part).count();
                        let is_open = self.snap.filter_active || !self.closed_parts.contains(&part);
                        let room = Rect::new(row.x + space::EDGE, row.y, row.width - space::EDGE * 2.0, row.height);
                        parts::fold(canvas, &t, Rect::new(room.x, room.y, icon::ARROW, room.height), is_open);
                        let x = room.x + icon::ARROW + space::NEAR;
                        let count_at = parts::word_at_end(canvas, &font, room, &count.to_string(), text::SIDE, t.quiet());
                        let ink = if part == Part::NeedsYou { t.warning() } else { t.ink() };
                        parts::word(canvas, &font, Rect::new(x, room.y, (count_at - x - space::GAP).max(0.0), room.height), part.name(), text::NAME, ink);
                    }
                    Entry::Chat(at) => self.paint_chat(canvas, &font, &t, row, &self.snap.chats[at]),
                }
            }
        });
        self.paint_thumb(ctx, list, self.fleet_scroll.get(), self.fleet_max_scroll(list));
    }

    fn paint_chat(&self, canvas: &mut horizon_graphics::Canvas, font: &horizon_graphics::Font, t: &Theme, row: Rect, chat: &ViewChat) {
        let is_over = matches!(self.hover, Some(Hit::Chat(id) | Hit::CloseChat(id)) if id == chat.id);
        let ground = if chat.selected {
            t.chosen()
        } else if is_over {
            t.card()
        } else {
            t.panel()
        };
        canvas.fill_rect(row, ground);
        let half = row.height * 0.5 - space::TIGHT;
        let first = Rect::new(row.x + TEXT, row.y + space::TIGHT, (row.width - TEXT - space::EDGE).max(0.0), half);
        let second = Rect::new(first.x, first.bottom(), first.width, half);
        dot(canvas, t, Vec2::new(row.x + space::EDGE + control::POINT, first.center().y), chat.dot, ground);
        let end = if is_over {
            let place = Self::close_of(row);
            parts::button(canvas, font, t, place, parts::Face::icon(Icon::CLOSE), parts::Variant::Ghost, self.state(Hit::CloseChat(chat.id)));
            place.x
        } else {
            parts::word_at_end(canvas, font, first, &chat.when, text::SIDE, t.quiet())
        };
        // What hasn't been read yet is bold.
        let name_font = if chat.unread > 0 { parts::bold() } else { font };
        let title = if chat.title.is_empty() { "New chat" } else { &chat.title };
        parts::word(canvas, name_font, Rect { width: (end - first.x - space::INNER).max(0.0), ..first }, title, text::NAME, t.ink());
        parts::word(canvas, font, second, &chat.note, text::SIDE, t.quiet());
    }

    fn paint_filter(&self, ctx: &mut Paint<'_>, area: Rect) {
        let t = *ctx.theme;
        let types = ctx.focused && self.focus == Some(Focus::Filter) && self.rename.is_none();
        parts::search(ctx.canvas, ctx.font, &t, area, ("", if self.filter.text.is_empty() { "Search in all chats" } else { "" }, true), self.pointer);
        if types {
            parts::ring(ctx.canvas, &t, area.expand(-line::MARK), t.radius(horizon_ui::look::corner::FIELD));
        }
        let from = area.x + space::NEAR + icon::USUAL + space::NEAR;
        let room = Rect::new(from, area.y, (area.right() - area.height - from).max(0.0), area.height);
        self.paint_line_of(ctx, &self.filter, room, types);
    }

    /// The text of a field of one line with its selection and its caret, which stays in sight.
    pub(super) fn paint_line_of(&self, ctx: &mut Paint<'_>, field: &Field, room: Rect, types: bool) {
        let (t, font) = (*ctx.theme, ctx.font.clone());
        let at = |byte: usize| font.offset_of(&field.text, byte, text::NAME);
        let shift = if types { (at(field.caret) - room.width + line::MARK).max(0.0) } else { 0.0 };
        let high = font.line_height(text::NAME);
        let top = room.center().y - high * 0.5;
        ctx.canvas.clipped(room, |canvas| {
            let chosen = field.selection();
            if types && !chosen.is_empty() {
                let (from, to) = (at(chosen.start), at(chosen.end));
                canvas.fill_rect(Rect::new(room.x - shift + from, top, to - from, high), t.selection);
            }
            canvas.text(&font, &field.text, Vec2::new(room.x - shift, top), text::NAME, t.ink());
            if types {
                canvas.fill_rect(Rect::new(room.x - shift + at(field.caret), top, line::CARET, high), t.accent);
            }
        });
    }

    /// The thumb of a part that is higher than its room.
    pub(super) fn paint_thumb(&self, ctx: &mut Paint<'_>, room: Rect, scroll: f32, most: f32) {
        if most <= 0.0 || room.is_empty() {
            return;
        }
        let high = (room.height * room.height / (room.height + most)).max(height::CHIP);
        let y = room.y + scroll / most * (room.height - high);
        let thumb = Rect::new(room.right() - space::NEAR, y, space::TIGHT, high);
        parts::scroll(ctx.canvas, ctx.theme, thumb, State::Rest);
    }
}
