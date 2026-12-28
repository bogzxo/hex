//! How the start screen looks.

use glam::Vec2;
use horizon_core::{Insets, Rect};
use horizon_graphics::{Canvas, Font};
use horizon_ui::code_preview::paint_shape;
use horizon_ui::lists::{CardFace, Poster, cover};
use horizon_ui::look::parts::{self, Face};
use horizon_ui::look::{Icon, Ink, State, corner, icon, line, space, text};
use horizon_ui::{Paint, Theme};

use super::looking::Excerpt;
use super::places::Places;
use super::{Art, Behind, Card, Line, Spot, StartScreen};
use crate::look::mark;

/// The height of a line of code on the large card, and of a row in the shape of a file on a small one.
const ROW: f32 = 20.0;
const SHAPE: f32 = 4.6;

impl StartScreen {
    fn state(&self, spot: Spot) -> State {
        match (self.held, self.over) {
            (Some(held), Some(over)) if held == spot && over == spot => State::Pressed,
            (None, Some(over)) if over == spot => State::Over,
            _ => State::Rest,
        }
    }

    pub(super) fn draw(&self, ctx: &mut Paint<'_>) {
        let room = ctx.bounds;
        let (font, theme) = (ctx.font, ctx.theme);
        let places = self.places(room);
        let is_at = |spot: Spot| ctx.focused && self.at == spot;
        let ring = ctx.focus_visible();
        ctx.canvas.fill_rect(room, theme.window());
        ctx.canvas.clipped(room, |canvas| {
            parts::evening(canvas, theme, room);
            self.draw_brand(canvas, font, theme, &places);
            for (at, area) in places.things.iter().enumerate() {
                self.draw_line(canvas, font, theme, *area, &self.page.things[at], Spot::Thing(at));
            }
            for rule in &places.rules {
                parts::rule(canvas, theme, rule.x, rule.y, rule.width);
            }
            if let (Some(at), Some(steps)) = (places.steps, &self.page.steps) {
                parts::word(canvas, parts::bold(), at.head, "First steps", text::NAME, theme.ink());
                let count = format!("{} of {}", steps.done, steps.of);
                parts::word_at_end(canvas, font, at.head, &count, text::SIDE, theme.quiet());
                parts::steps(canvas, theme, at.bars, steps.done, steps.of);
                let state = self.state(Spot::Step);
                parts::entry(canvas, font, theme, at.next, (Icon::PLAY, theme.go()), &steps.next, parts::Behind::Nothing, state);
            }
            for (at, area) in places.more.iter().enumerate() {
                self.draw_line(canvas, font, theme, *area, &self.page.more[at], Spot::More(at));
            }
            for (at, area) in places.cards.iter().enumerate() {
                let card = &self.page.cards[at];
                if at == 0 {
                    self.draw_large(canvas, font, theme, *area, card, is_at(Spot::Card(0)));
                } else {
                    let spot = Spot::Card(at);
                    let face = CardFace {
                        name: &card.name,
                        says: &card.says,
                        is_chosen: is_at(spot),
                        is_over: self.state(spot) != State::Rest,
                        is_part: false,
                    };
                    let art = |canvas: &mut Canvas, area: Rect| self.draw_art(canvas, theme, area, &card.art);
                    face.paint_captioned(canvas, font, theme, *area, theme.window(), art);
                }
            }
            self.draw_foot(canvas, font, theme, places.foot);
            if ring && let Some((spot, area)) = self.shown(&places).into_iter().find(|(spot, _)| *spot == self.at) {
                // A card has a line around it already.
                if !matches!(spot, Spot::Card(_)) {
                    let around = area.inset(Insets::symmetric(-space::INNER, 0.0));
                    parts::ring(canvas, theme, around, theme.radius(corner::FIELD));
                }
            }
        });
    }

    fn draw_brand(&self, canvas: &mut Canvas, font: &Font, theme: &Theme, places: &Places) {
        mark::ICON.paint(canvas, places.mark, 1.0);
        let px = (places.name.height * 0.85).round();
        let end = parts::word(canvas, font, places.name, "Hex", px, theme.ink());
        let rest = Rect::from_corners(Vec2::new(end, places.name.y), places.name.max());
        parts::word(canvas, font, rest, "RS", px, theme.accent);
        // The number begins below the stem of the letter, not at its room.
        let below = places.version.translate(Vec2::new(line::MARK, 0.0));
        parts::word(canvas, font, below, &self.page.version, text::NAME, theme.quiet());
    }

    fn draw_line(&self, canvas: &mut Canvas, font: &Font, theme: &Theme, area: Rect, line: &Line, spot: Spot) {
        let behind = match &line.behind {
            Behind::Nothing => parts::Behind::Nothing,
            Behind::Keys(keys) => parts::Behind::Keys(keys),
            Behind::Says(said) => parts::Behind::Says(said),
        };
        parts::entry(canvas, font, theme, area, (line.icon, theme.quiet()), &line.name, behind, self.state(spot));
    }

    fn draw_large(&self, canvas: &mut Canvas, font: &Font, theme: &Theme, area: Rect, card: &Card, is_at: bool) {
        // Enter only does it while the screen has the keyboard.
        let button = Face::text(card.button).with_keys(if is_at { "Enter" } else { "" });
        let poster = Poster { name: &card.name, says: &card.says_large, button, is_chosen: is_at, state: self.state(Spot::Card(0)) };
        let free = poster.above_words(font, area);
        poster.paint(canvas, font, theme, area, theme.window(), |canvas, area| match &card.art {
            Art::Code(excerpt) => {
                canvas.fill_rect(area, theme.background);
                self.draw_code(canvas, theme, free, excerpt);
            }
            art => self.draw_art(canvas, theme, area, art),
        });
    }

    fn draw_art(&self, canvas: &mut Canvas, theme: &Theme, area: Rect, art: &Art) {
        match art {
            Art::Image(image) => cover(canvas, area, image),
            Art::Sign(icon, family) => {
                let px = (area.height * 0.3).clamp(icon::RAIL, icon::MARK).round();
                parts::sign(canvas, area, *icon, px, theme.ink_by(Ink::Kind(*family)));
            }
            Art::Code(excerpt) => {
                canvas.fill_rect(area, theme.background);
                let inside = area.inset(Insets::symmetric(space::STEP, space::EDGE));
                let lines = excerpt.lines.iter().map(|(line, spans)| (line.as_str(), spans.as_slice()));
                paint_shape(canvas, theme, inside, lines, SHAPE);
            }
        }
    }

    /// The whole lines that `area` has room for, as in the editor, with their numbers and the one somebody was at.
    fn draw_code(&self, canvas: &mut Canvas, theme: &Theme, area: Rect, excerpt: &Excerpt) {
        let digits = (excerpt.first + excerpt.lines.len()).to_string();
        let numbers = self.code.measure(&digits, text::SMALL).x.ceil();
        let inside = area.inset(Insets::symmetric(space::APART, space::STEP));
        for (nth, (code, spans)) in excerpt.lines.iter().enumerate() {
            let row = Rect::new(inside.x, inside.y + nth as f32 * ROW, inside.width, ROW);
            if row.bottom() > area.bottom() {
                return;
            }
            let is_here = excerpt.line == Some(excerpt.first + nth);
            if is_here {
                parts::row(canvas, theme, Rect::new(area.x, row.y, area.width, ROW), false, 1.0);
            }
            let number = (excerpt.first + nth + 1).to_string();
            let ink = if is_here { theme.ink() } else { theme.quiet() };
            parts::word_at_end(canvas, &self.code, Rect::new(row.x, row.y, numbers, ROW), &number, text::SMALL, ink);
            let words = Rect::from_corners(Vec2::new(row.x + numbers + space::STEP, row.y), row.max());
            parts::code(canvas, &self.code, theme, words, code, spans, text::SIDE);
        }
    }

    fn draw_foot(&self, canvas: &mut Canvas, font: &Font, theme: &Theme, area: Rect) {
        let Some(all) = self.page.all.as_ref().filter(|_| !self.page.cards.is_empty()) else {
            return;
        };
        let ink = if self.state(Spot::All) == State::Rest { theme.quiet() } else { theme.ink() };
        let mut end = parts::word(canvas, font, area, &all.name, text::SIDE, ink);
        if let Behind::Keys(keys) = &all.behind {
            let wide = parts::keys_width(font, keys);
            end = parts::keys(canvas, font, theme, end + space::GAP + wide, area.center().y, keys).right();
        }
        let rest = Rect::from_corners(Vec2::new(end + space::APART, area.y), area.max());
        let hint = "You can also drop a file or a folder anywhere here";
        if font.measure(hint, text::SIDE).x <= rest.width {
            parts::word_at_end(canvas, font, rest, hint, text::SIDE, theme.quiet());
        }
    }
}
