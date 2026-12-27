//! What is drawn in many places, once: a word on its line, an icon, a button, a field, a tab, the head of a part.
//!
//! Each takes the area it has and asks [`Look`] for its colors. None of them knows where it is, or what a click on it does.

use std::sync::LazyLock;

use glam::Vec2;
use horizon_core::{Color, Rect};
use horizon_graphics::{Canvas, Font};
use horizon_ui::Theme;
use horizon_ui::settings::LineEdit;
use horizon_ui::theme::towards;

use super::{FAINT, Icon, Look, OFF, State, control, corner, height, icon, ink_on, line, space, text};
use crate::theme::fit;

/// The font of a title.
pub fn bold() -> &'static Font {
    static BOLD: LazyLock<Font> = LazyLock::new(|| Font::ui().semibold());
    &BOLD
}

/// Where a line of text begins that stands in the middle of an area.
fn top(font: &Font, area: Rect, px: f32) -> f32 {
    area.center().y - font.line_height(px) * 0.5
}

/// A text at the left of `area`, cut where it doesn't fit. Answers with where it ends.
pub fn word(canvas: &mut Canvas, font: &Font, area: Rect, said: &str, px: f32, ink: Color) -> f32 {
    let said = fit(font, said, px, area.width);
    canvas.text(font, &said, Vec2::new(area.x, top(font, area, px)), px, ink);
    area.x + font.measure(&said, px).x
}

/// The same at the right. Answers with where it begins.
pub fn word_at_end(canvas: &mut Canvas, font: &Font, area: Rect, said: &str, px: f32, ink: Color) -> f32 {
    let said = fit(font, said, px, area.width);
    let x = area.right() - font.measure(&said, px).x;
    canvas.text(font, &said, Vec2::new(x, top(font, area, px)), px, ink);
    x
}

/// The same in the middle.
pub fn word_in_middle(canvas: &mut Canvas, font: &Font, area: Rect, said: &str, px: f32, ink: Color) {
    let said = fit(font, said, px, area.width);
    let x = area.center().x - font.measure(&said, px).x * 0.5;
    canvas.text(font, &said, Vec2::new(x, top(font, area, px)), px, ink);
}

/// A number at the right with its unit behind it in quiet ink. Without room for both the number stands alone.
pub fn number(canvas: &mut Canvas, font: &Font, t: &Theme, area: Rect, value: &str, unit: &str, ink: Color) {
    let value = &shortened(font, value, area.width);
    let mut room = area;
    let apart = if matches!(unit, "" | "\u{b0}") { 0.0 } else { space::HAIR * 1.5 };
    let wide = font.measure(unit, text::NAME).x + apart;
    if !unit.is_empty() && font.measure(value, text::NAME).x + wide <= area.width {
        word_at_end(canvas, font, area, unit, text::NAME, t.quiet());
        room.width -= wide;
    }
    word_at_end(canvas, font, room, value, text::NAME, ink);
}

/// A number with as many digits behind its point as there is room for, and with a minus as wide as a plus.
fn shortened(font: &Font, value: &str, room: f32) -> String {
    let said = |value: &str| value.strip_prefix('-').map_or_else(|| value.to_owned(), |rest| format!("\u{2212}{rest}"));
    let digits = value.split_once('.').map_or(0, |(_, behind)| behind.len());
    let whole = said(value);
    if digits == 0 || font.measure(&whole, text::NAME).x <= room {
        return whole;
    }
    let Ok(number) = value.parse::<f64>() else { return whole };
    let shorter = (0..digits).rev().map(|digits| said(&format!("{number:.digits$}")));
    let mut last = whole;
    for one in shorter {
        last = one;
        if font.measure(&last, text::NAME).x <= room {
            break;
        }
    }
    last
}

/// An icon in the middle of an area, at a size of [`icon`].
pub fn sign(canvas: &mut Canvas, area: Rect, icon: Icon, px: f32, ink: Color) {
    let (font, character) = icon.glyph();
    glyph(canvas, area, font, character, px, ink);
}

/// The same with a Codicon by its name, for what a language server or a theme calls it.
pub fn codicon(canvas: &mut Canvas, area: Rect, name: &str, px: f32, ink: Color) {
    if let Some(character) = horizon_ui::display::codicon_char(name) {
        glyph(canvas, area, &Font::icons(), character, px, ink);
    }
}

/// The same with a character of any font of icons.
pub(super) fn glyph(canvas: &mut Canvas, area: Rect, font: &Font, character: char, px: f32, ink: Color) {
    let mut bytes = [0; 4];
    let glyph: &str = character.encode_utf8(&mut bytes);
    let size = Vec2::new(font.measure(glyph, px).x, font.line_height(px));
    // On whole pixels, or a thin line is spread over two of them.
    let at = canvas.pixel_scale().max(1.0);
    let corner = ((area.center() - size * 0.5) * at).round() / at;
    canvas.text(font, glyph, corner, px, ink);
}

/// How much a button says of itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Weight {
    /// The one thing to do in this place.
    Main,
    /// It makes something run.
    Go,
    /// Filled, and beside others that are.
    Filled,
    /// A text until the pointer is there.
    Plain,
    /// The same, and what it is about holds now.
    Lit,
    /// The same, for what only those need who look for it.
    Faint,
    /// Switched on, or the chosen one of several.
    Chosen,
}

/// Whether a button is one piece with the one beside it, as Play is with the arrow for other ways to play.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Joins {
    #[default]
    Nothing,
    Left,
    Right,
}

/// What a button shows. Without a text the icon stands in its middle.
#[derive(Clone, Copy, Debug, Default)]
pub struct Face<'a> {
    pub icon: Option<Icon>,
    pub text: &'a str,
    /// The keys that do the same.
    pub keys: &'a str,
    /// It opens a list.
    pub opens: bool,
    pub joins: Joins,
}

impl<'a> Face<'a> {
    #[must_use]
    pub const fn text(text: &'a str) -> Self {
        Self { icon: None, text, keys: "", opens: false, joins: Joins::Nothing }
    }

    #[must_use]
    pub const fn icon(icon: Icon) -> Self {
        Self { icon: Some(icon), text: "", keys: "", opens: false, joins: Joins::Nothing }
    }

    #[must_use]
    pub const fn with_icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    #[must_use]
    pub const fn with_keys(mut self, keys: &'a str) -> Self {
        self.keys = keys;
        self
    }

    #[must_use]
    pub const fn that_opens(mut self) -> Self {
        self.opens = true;
        self
    }

    #[must_use]
    pub const fn joined(mut self, joins: Joins) -> Self {
        self.joins = joins;
        self
    }

    fn keys_width(self, font: &Font) -> f32 {
        if self.keys.is_empty() { 0.0 } else { font.measure(self.keys, text::SMALL).x + space::NEAR * 2.0 }
    }

    fn width(self, font: &Font) -> f32 {
        if self.text.is_empty() && !self.opens {
            return height::BUTTON;
        }
        let parts = [
            if self.icon.is_some() { icon::USUAL } else { 0.0 },
            font.measure(self.text, text::NAME).x,
            self.keys_width(font),
            if self.opens { icon::ARROW } else { 0.0 },
        ];
        let count = parts.iter().filter(|wide| **wide > 0.0).count().max(1) as f32;
        (parts.iter().sum::<f32>() + (count - 1.0) * space::NEAR + self.side() * 2.0).ceil()
    }

    /// The room at its left and right. An arrow alone needs less.
    fn side(self) -> f32 {
        if self.text.is_empty() && self.icon.is_none() { space::NEAR } else { space::GAP }
    }
}

/// The place for a button at the right end of a line, which is that much shorter after it.
pub fn at_end(line: &mut Rect, wide: f32) -> Rect {
    let place = Rect::new(line.right() - wide, line.center().y - height::BUTTON * 0.5, wide, height::BUTTON);
    line.width = (place.x - space::GAP - line.x).max(0.0);
    place
}

/// How wide a button is that has `face` on it and says it as `weight` does.
#[must_use]
pub fn button_width(font: &Font, face: Face<'_>, weight: Weight) -> f32 {
    face.width(weight.font(font))
}

impl Weight {
    /// The main button of a place is bold.
    fn font(self, usual: &Font) -> &Font {
        if matches!(self, Self::Main | Self::Go) { bold() } else { usual }
    }
}

/// The fill of a button and the ink on it.
fn colors(t: &Theme, weight: Weight, state: State) -> (Option<Color>, Color) {
    let moved = |fill: Color| match state {
        State::Over => towards(fill, t.ink().with_alpha(1.0), 0.1),
        State::Pressed => towards(fill, Color::BLACK, 0.16),
        State::Rest | State::Off => fill,
    };
    let on = |fill: Color| (Some(moved(fill)), ink_on(fill));
    match weight {
        Weight::Main => on(t.accent.with_alpha(1.0)),
        Weight::Go => on(t.go()),
        Weight::Filled => (Some(moved(t.filled())), t.ink()),
        Weight::Chosen => (Some(t.chosen()), t.chosen_ink()),
        Weight::Plain | Weight::Lit | Weight::Faint => match state {
            State::Over => (Some(t.filled()), t.ink()),
            State::Pressed => (Some(t.card()), t.ink()),
            State::Rest | State::Off => match weight {
                Weight::Lit => (None, t.ink()),
                Weight::Faint => (None, t.quiet().with_alpha(FAINT)),
                _ => (None, t.quiet()),
            },
        },
    }
}

pub fn button(canvas: &mut Canvas, font: &Font, t: &Theme, area: Rect, face: Face<'_>, weight: Weight, state: State) {
    let (fill, ink) = colors(t, weight, state);
    let strength = if state == State::Off { OFF } else { 1.0 };
    let faded = |color: Color| color.with_alpha(color.a * strength);
    if let Some(fill) = fill.map(faded) {
        let [left, right] = match face.joins {
            Joins::Nothing => [0.0, 0.0],
            Joins::Left => [corner::BUTTON, 0.0],
            Joins::Right => [0.0, corner::BUTTON],
        };
        if left + right == 0.0 {
            canvas.rounded_rect(area, corner::BUTTON, fill);
        } else {
            // It goes on beyond the edge the two share, so that there is no round corner.
            let whole = Rect::new(area.x - left, area.y, area.width + left + right, area.height);
            canvas.clipped(area, |canvas| canvas.rounded_rect(whole, corner::BUTTON, fill));
        }
    }
    let ink = faded(ink);
    if face.text.is_empty() && !face.opens {
        if let Some(icon) = face.icon {
            sign(canvas, area, icon, icon::USUAL, ink);
        }
        return;
    }
    let font = weight.font(font);
    let wide = face.width(font) - face.side() * 2.0;
    let mut x = area.x + ((area.width - wide) * 0.5).max(space::TIGHT);
    let end = area.right() - space::TIGHT;
    if let Some(icon) = face.icon {
        sign(canvas, Rect::new(x, area.y, icon::USUAL, area.height), icon, icon::USUAL, ink);
        x += icon::USUAL + space::NEAR;
    }
    let behind = face.keys_width(font) + if face.opens { icon::ARROW + space::NEAR } else { 0.0 };
    let room = Rect::new(x, area.y, (end - x - behind).max(0.0), area.height);
    x = word(canvas, font, room, face.text, text::NAME, ink) + if face.text.is_empty() { 0.0 } else { space::NEAR };
    if !face.keys.is_empty() {
        let keys = Rect::new(x, area.center().y - height::BADGE * 0.5, face.keys_width(font), height::BADGE);
        canvas.rounded_rect(keys, corner::FIELD, faded(ink.with_alpha(0.14)));
        word_in_middle(canvas, font, keys, face.keys, text::SMALL, ink);
        x = keys.right() + space::NEAR;
    }
    if face.opens {
        sign(canvas, Rect::new(x, area.y, icon::ARROW, area.height), Icon::Down, icon::ARROW, faded(ink));
    }
}

/// Where something is typed or chosen. One that shows what holds without anybody having set it is only a thin line.
pub fn field(canvas: &mut Canvas, t: &Theme, area: Rect, is_set: bool, state: State) {
    if !is_set && state == State::Rest {
        canvas.stroke_rect(area, corner::FIELD, line::THIN, t.faint_line());
        return;
    }
    let fill = if state == State::Over { towards(t.field(), t.ink().with_alpha(1.0), 0.04) } else { t.field() };
    canvas.rounded_rect(area, corner::FIELD, fill);
    if state == State::Pressed {
        canvas.stroke_rect(area, corner::FIELD, line::THIN, t.accent);
    }
}

/// What is being typed, with its caret and what is marked of it, or `hint` while nothing is there. `scroll` is how far the text
/// was moved to the left when it was drawn last. Answers with how far it is now, so that the caret is in sight.
pub fn typed(canvas: &mut Canvas, font: &Font, t: &Theme, room: Rect, line: &LineEdit, hint: &str, scroll: f32) -> f32 {
    let mut typed = line.clone();
    // Nothing is left empty at the right that text could stand in.
    typed.scroll = scroll.min(typed.measure(font, text::NAME).x + line::MARK - room.width).max(0.0);
    typed.keep_caret_in(font, text::NAME, room.width);
    let x = room.x - typed.scroll;
    let high = font.line_height(text::NAME);
    let y = top(font, room, text::NAME);
    if typed.is_empty() {
        word(canvas, font, Rect::new(room.x + line::MARK, room.y, (room.width - line::MARK).max(0.0), room.height), hint, text::NAME, t.quiet());
    }
    canvas.clipped(Rect::new(room.x - line::THIN, room.y, room.width + line::MARK, room.height), |canvas| {
        if let Some((from, to)) = typed.selection_span(font, text::NAME) {
            canvas.rounded_rect(Rect::new(x + from, y, to - from, high), line::MARK, t.selection);
        }
        canvas.text(font, typed.text(), Vec2::new(x, y), text::NAME, t.ink());
        canvas.fill_rect(Rect::new(x + typed.caret_x(font, text::NAME), y, line::CARET, high), t.accent);
    });
    typed.scroll
}

/// A field to search in, with what is searched for or `hint`. Answers where it can be pressed to type, and where to end the
/// search once there is one or it `ends` in any case.
pub fn search(
    canvas: &mut Canvas,
    font: &Font,
    t: &Theme,
    area: Rect,
    (said, hint, ends): (&str, &str, bool),
    pointer: Option<Vec2>,
) -> (Rect, Option<Rect>) {
    let over = |place: Rect| pointer.is_some_and(|point| place.contains(point));
    field(canvas, t, area, true, State::over(over(area)));
    let find = Rect::new(area.x + space::NEAR, area.y, icon::USUAL, area.height);
    sign(canvas, find, Icon::Search, icon::USUAL, t.quiet());
    let close = (ends || !said.is_empty()).then(|| Rect::new(area.right() - area.height, area.y, area.height, area.height));
    let end = close.map_or(area.right() - space::NEAR, |close| close.x);
    let room = Rect::new(find.right() + space::NEAR, area.y, (end - find.right() - space::NEAR).max(0.0), area.height);
    let (words, ink) = if said.is_empty() { (hint, t.quiet()) } else { (said, t.ink()) };
    word(canvas, font, room, words, text::NAME, ink);
    if let Some(close) = close {
        sign(canvas, close, Icon::Close, icon::USUAL, if over(close) { t.ink() } else { t.quiet() });
    }
    (Rect::new(area.x, area.y, close.map_or(area.width, |close| close.x - area.x), area.height), close)
}

/// The ring around what has the keyboard.
pub fn ring(canvas: &mut Canvas, t: &Theme, area: Rect, radius: f32) {
    canvas.stroke_rect(area.expand(line::MARK), radius + line::MARK, line::MARK, t.ring());
}

/// A switch at the right of its row. `None` is one of several that differ.
pub fn switch(canvas: &mut Canvas, t: &Theme, area: Rect, on: Option<bool>, state: State) -> Rect {
    let [wide, high] = control::SWITCH;
    let track = Rect::new(area.right() - wide, area.center().y - high * 0.5, wide, high);
    let fill = if on == Some(true) { t.accent.with_alpha(1.0) } else { t.filled() };
    let fill = if state == State::Over { towards(fill, t.ink().with_alpha(1.0), 0.1) } else { fill };
    canvas.rounded_rect(track, high * 0.5, fill.with_alpha(if state == State::Off { OFF } else { 1.0 }));
    let room = high * 0.5;
    let x = match on {
        Some(true) => track.right() - room,
        Some(false) => track.x + room,
        None => track.center().x,
    };
    let knob = if on == Some(true) { Color::WHITE } else { t.knob() };
    canvas.circle(Vec2::new(x, track.center().y), room - control::SWITCH_ROOM, knob);
    track
}

/// A slider over the width of `area`. `share` is where its knob is, `None` for several that differ.
pub fn slider(canvas: &mut Canvas, t: &Theme, area: Rect, share: Option<f32>, state: State) {
    let y = area.center().y;
    let track = Rect::new(area.x, y - control::TRACK * 0.5, area.width, control::TRACK);
    canvas.rounded_rect(track, control::TRACK * 0.5, t.field());
    let Some(share) = share else { return };
    let x = area.x + control::KNOB + (area.width - control::KNOB * 2.0) * share.clamp(0.0, 1.0);
    canvas.rounded_rect(Rect::new(track.x, track.y, x - track.x, track.height), control::TRACK * 0.5, t.accent);
    let grown = if matches!(state, State::Over | State::Pressed) { line::THIN } else { 0.0 };
    canvas.circle(Vec2::new(x, y + line::THIN), control::KNOB + grown, t.shade());
    canvas.circle(Vec2::new(x, y), control::KNOB + grown, t.knob());
}

/// Which share of the slider a point is at, the way [`slider`] draws it.
#[must_use]
pub fn share_at(area: Rect, x: f32) -> f32 {
    ((x - area.x - control::KNOB) / (area.width - control::KNOB * 2.0).max(1.0)).clamp(0.0, 1.0)
}

/// A tab: its name, and a line below the chosen one. In a group that isn't in use that line is gray.
pub fn tab(canvas: &mut Canvas, font: &Font, t: &Theme, area: Rect, name: &str, is_chosen: bool, is_in_use: bool, state: State) {
    let ink = if is_chosen || state == State::Over { t.ink() } else { t.quiet() };
    word_in_middle(canvas, if is_chosen { bold() } else { font }, area, name, text::NAME, ink);
    if is_chosen {
        let ink = if is_in_use { t.accent.with_alpha(1.0) } else { t.quiet() };
        canvas.fill_rect(Rect::new(area.x, area.bottom() - line::MARK, area.width, line::MARK), ink);
    }
}

/// Names beside each other of which one is chosen.
pub fn segments(canvas: &mut Canvas, font: &Font, t: &Theme, area: Rect, names: &[&str], chosen: Option<usize>, pointer: Option<Vec2>) {
    canvas.rounded_rect(area, corner::BUTTON, t.field());
    let wide = area.width / names.len().max(1) as f32;
    let one = |at: usize| Rect::new(area.x + at as f32 * wide, area.y, wide, area.height);
    if let Some(at) = chosen {
        canvas.rounded_rect(one(at).expand(-line::MARK), corner::FIELD, t.filled());
    }
    for (index, name) in names.iter().enumerate() {
        let place = one(index);
        let is_chosen = chosen == Some(index);
        let ink = if is_chosen || pointer.is_some_and(|point| place.contains(point)) { t.ink() } else { t.quiet() };
        // As large as there is room for all of them.
        let px = if names.iter().all(|name| font.measure(name, text::NAME).x + space::NEAR <= wide) { text::NAME } else { text::SIDE };
        word_in_middle(canvas, font, place, name, px, ink);
    }
}

/// How wide a tab is. A chosen one is bold and has the same room, so that nothing moves when another is chosen.
#[must_use]
pub fn tab_width(name: &str) -> f32 {
    bold().measure(name, text::NAME).x.ceil()
}

/// The ground of something that floats over a scene or over a panel.
pub fn plate(canvas: &mut Canvas, t: &Theme, area: Rect) {
    canvas.shadow(area, corner::FLOAT, space::APART, t.shade());
    canvas.rounded_rect(area, corner::FLOAT, t.plate());
    canvas.stroke_rect(area, corner::FLOAT, line::THIN, t.ink().with_alpha(0.09));
}

/// The arrow of a part that folds.
pub fn fold(canvas: &mut Canvas, t: &Theme, area: Rect, is_open: bool) {
    sign(canvas, area, if is_open { Icon::Down } else { Icon::Right }, icon::ARROW, t.quiet());
}

/// The line with the name of a part: the arrow, the name in bold, and at the right what holds while it is folded.
pub fn part(canvas: &mut Canvas, font: &Font, t: &Theme, area: Rect, name: &str, says: &str, is_open: bool) {
    fold(canvas, t, Rect::new(area.x, area.y, icon::ARROW, area.height), is_open);
    let x = area.x + icon::ARROW + space::NEAR + line::THIN;
    let end = word(canvas, bold(), Rect::new(x, area.y, area.right() - x, area.height), name, text::NAME, t.ink());
    let from = end + space::GAP;
    word_at_end(canvas, font, Rect::new(from, area.y, (area.right() - from).max(0.0), area.height), says, text::SIDE, t.quiet());
}

/// The line between two parts or two panels.
pub fn rule(canvas: &mut Canvas, t: &Theme, x: f32, y: f32, width: f32) {
    canvas.fill_rect(Rect::new(x, y, width, line::THIN), t.line());
}

/// The fill of a row that is chosen or under the pointer. `glow` is how far it has come up, from 0 to 1.
pub fn row(canvas: &mut Canvas, t: &Theme, area: Rect, is_chosen: bool, glow: f32) {
    if is_chosen {
        canvas.rounded_rect(area, corner::FIELD, t.chosen());
    } else if glow > 0.0 {
        canvas.rounded_rect(area, corner::FIELD, t.ink().with_alpha(0.045 * glow));
    }
}

/// A small text on a ground of its own, such as the number of maps on the thumbnail of a model. Answers with its area.
pub fn badge(canvas: &mut Canvas, font: &Font, t: &Theme, right: f32, y: f32, said: &str) -> Rect {
    let wide = font.measure(said, text::SMALL).x + space::NEAR * 2.0;
    let area = Rect::new(right - wide, y, wide, height::BADGE);
    canvas.rounded_rect(area, corner::FIELD, t.window().with_alpha(0.8));
    word_in_middle(canvas, font, area, said, text::SMALL, t.ink());
    area
}

/// A stretch of time in a lane, in the color of what takes it, with its name as far as there is room.
pub fn stretch(canvas: &mut Canvas, font: &Font, t: &Theme, area: Rect, ink: Color, said: &str) {
    canvas.rounded_rect(area, corner::FIELD, ink.with_alpha(0.24));
    canvas.stroke_rect(area, corner::FIELD, line::THIN, ink.with_alpha(0.6));
    let words = Rect::new(area.x + space::NEAR, area.y, (area.width - space::NEAR * 2.0).max(0.0), area.height);
    word(canvas, font, words, said, text::SMALL, t.ink());
}

/// Takes the corners off something that was drawn as a rectangle, with the color of what it lies on.
pub fn round_off(canvas: &mut Canvas, area: Rect, radius: f32, ground: Color) {
    // So wide that it reaches into the corner from the round line on.
    let wide = (radius * 0.5).ceil();
    canvas.stroke_rect(area.expand(wide), radius + wide, wide, ground);
}

/// Dots that say somebody has set this and it isn't what holds by itself.
pub fn dot(canvas: &mut Canvas, t: &Theme, at: Vec2) {
    canvas.circle(at, control::DOT, t.accent);
}
