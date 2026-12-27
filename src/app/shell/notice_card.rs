//! A card in the corner: what it is about, the folder in full where one is meant, the reason, and what can be done.
//!
//! A question has its answers in a foot of their own, and all of them weigh the same. What only tells something has its one button
//! beside the words. The color of the sign says how serious it is.

use std::sync::LazyLock;

use glam::Vec2;
use horizon_core::Rect;
use horizon_graphics::Font;
use horizon_input::{Event, InputEvent, Key, MouseButton, Phase};
use horizon_ui::{Action, Cursor, EventCtx, Paint, Widget};

use crate::look::parts::{self, Face, Weight};
use crate::look::{Icon, Look, State, Tone, corner, height, icon, line, space, text};

/// [`Action::Custom`] of a press on a choice, with its number behind it, and of the cross.
const PRESSED: &str = "notice.choice:";
const CLOSED: &str = "notice.close";

const WORDS_AT: f32 = space::EDGE + icon::USUAL + space::GAP;
const TOP: f32 = 11.0;
const FOOT: f32 = height::BAR;
/// The longest reason a card shows. All of it is in the list behind the bell.
const LINES: usize = 12;
/// A button beside the words is no wider than this, or it goes into a foot.
const BESIDE: f32 = 150.0;

/// What a press on a card meant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Pressed {
    Choice(usize),
    Closed,
}

impl Pressed {
    pub(super) fn of(action: &Action) -> Option<Self> {
        let Action::Custom(said) = action else {
            return None;
        };
        if said == CLOSED {
            return Some(Self::Closed);
        }
        said.strip_prefix(PRESSED)?.parse().ok().map(Self::Choice)
    }

    pub(super) fn action(self) -> Action {
        Action::Custom(match self {
            Self::Choice(index) => format!("{PRESSED}{index}"),
            Self::Closed => CLOSED.to_owned(),
        })
    }
}

/// The words of a card.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(in crate::app) struct Words {
    pub title: String,
    /// A path in full, in the font of the code. A name alone can be anybody's.
    pub place: String,
    pub reason: String,
}

impl Words {
    /// The first line is what it is about, or the first sentence of one line that has more.
    pub(super) fn of(said: &str) -> Self {
        let said = said.trim();
        let sentence = || {
            let ends = said.match_indices(". ").map(|(at, _)| at);
            let next = |at: usize| said[at + 2..].starts_with(char::is_uppercase);
            ends.take_while(|&at| at <= 110).find(|&at| next(at)).map(|at| (&said[..at], &said[at + 2..]))
        };
        let (title, reason) = said.split_once('\n').or_else(sentence).unwrap_or((said, ""));
        Self { title: title.trim_end().to_owned(), place: String::new(), reason: reason.trim().to_owned() }
    }

    /// All of them, as the history has them.
    pub(in crate::app) fn text(&self) -> String {
        let parts = [&self.title, &self.place, &self.reason];
        parts.into_iter().filter(|part| !part.is_empty()).cloned().collect::<Vec<_>>().join("\n")
    }
}

pub(super) struct NoticeCard {
    pub(super) words: Words,
    sign: Icon,
    tone: Tone,
    choices: Vec<String>,
    asks: bool,
    /// Which choice the keyboard is at.
    at: usize,
    has_cross: bool,
    /// Which of the questions that wait it is.
    pub(super) queue: String,
    /// The keys that bring the keyboard here.
    pub(super) keys: String,
    /// How much of it is there while it comes and goes.
    pub(super) strength: f32,
    over: Option<Pressed>,
    is_over_card: bool,
    down: Option<Pressed>,
}

/// Where everything is on a card of some width.
#[derive(Debug, Default)]
struct Places {
    title: Vec<String>,
    place: Vec<String>,
    reason: Vec<String>,
    choices: Vec<Rect>,
    cross: Rect,
    /// The top of the foot, 0 without one.
    foot: f32,
    height: f32,
}

fn code_font() -> &'static Font {
    static CODE: LazyLock<Font> = LazyLock::new(Font::mono);
    &CODE
}

fn lines(font: &Font, said: &str, px: f32, room: f32) -> Vec<String> {
    let wrapped = |line: &str| font.wrap(line, px, room).into_iter().map(|range| line[range].trim_end().to_owned()).collect::<Vec<_>>();
    said.lines().flat_map(wrapped).collect()
}

impl NoticeCard {
    /// `careful` is the choice that changes nothing. The keyboard begins there.
    pub(super) fn new(words: Words, (sign, tone): (Icon, Tone), choices: Vec<String>, asks: bool, careful: Option<usize>) -> Self {
        Self {
            words,
            sign,
            tone,
            // A question that has a choice for it needs no cross.
            has_cross: careful.is_none(),
            at: careful.unwrap_or(0),
            choices,
            asks,
            queue: String::new(),
            keys: String::new(),
            strength: 0.0,
            over: None,
            is_over_card: false,
            down: None,
        }
    }

    fn face<'a>(&'a self, index: usize, has_keyboard: bool) -> Face<'a> {
        let mut face = Face::text(&self.choices[index]);
        if has_keyboard && index == self.at {
            face.keys = "Enter";
        }
        face
    }

    fn places(&self, font: &Font, width: f32, has_keyboard: bool) -> Places {
        let widths: Vec<f32> =
            (0..self.choices.len()).map(|index| parts::button_width(font, self.face(index, has_keyboard), Weight::Filled)).collect();
        let mut places = Places::default();
        let mut right = width - space::EDGE;
        if self.has_cross {
            places.cross = Rect::new(width - space::INNER - icon::USUAL - space::TIGHT, TOP - 1.0, icon::USUAL + space::TIGHT, icon::USUAL + space::TIGHT);
            right = places.cross.x - space::NEAR;
        }
        let beside = match widths[..] {
            [wide] if !self.asks && wide <= BESIDE => Some(wide),
            _ => None,
        };
        if let Some(wide) = beside {
            // The cross stands where the words end, and the button has the corner.
            let corner = width - space::GAP - wide;
            places.choices.push(Rect::new(corner, space::GAP, wide, height::BUTTON));
            places.cross.x = corner - space::NEAR - places.cross.width;
            places.cross.y = space::GAP + (height::BUTTON - places.cross.height) * 0.5;
            right = if self.has_cross { places.cross.x } else { corner } - space::NEAR;
        }
        let room = (right - WORDS_AT).max(80.0);
        places.title = lines(parts::bold(), &self.words.title, text::NAME, room);
        places.place = lines(code_font(), &self.words.place, text::SIDE, room);
        places.reason = lines(font, &self.words.reason, text::SIDE, room);
        if places.reason.len() > LINES {
            places.reason.truncate(LINES);
            places.reason.push("\u{2026}".to_owned());
        }
        let mut y = TOP + places.title.len() as f32 * font.line_height(text::NAME);
        for (lines, high) in [(&places.place, code_font().line_height(text::SIDE)), (&places.reason, font.line_height(text::SIDE))] {
            if !lines.is_empty() {
                y += space::TIGHT + lines.len() as f32 * high;
            }
        }
        y += TOP;
        if beside.is_some() {
            y = y.max(height::BUTTON + space::GAP * 2.0);
        } else if !widths.is_empty() {
            places.foot = y.ceil();
            let placed = button_places(&widths, space::GAP, width - space::GAP);
            let row = height::BUTTON + space::NEAR;
            let first = places.foot + (FOOT - height::BUTTON) * 0.5;
            places.choices = placed.iter().map(|&(x, line, wide)| Rect::new(x, first + line as f32 * row, wide, height::BUTTON)).collect();
            y = places.foot + FOOT + placed.last().map_or(0, |&(_, line, _)| line) as f32 * row;
        }
        places.height = y.ceil();
        places
    }

    /// How high it is at a width.
    pub(super) fn height(&self, font: &Font, width: f32, has_keyboard: bool) -> f32 {
        self.places(font, width, has_keyboard).height
    }

    /// The place of a choice on the card, or of the cross.
    #[cfg(test)]
    pub(super) fn place_of(&self, font: &Font, width: f32, what: Pressed) -> Rect {
        let places = self.places(font, width, false);
        match what {
            Pressed::Choice(index) => places.choices[index],
            Pressed::Closed => places.cross,
        }
    }

    fn hit(&self, font: &Font, area: Rect, point: Vec2, has_keyboard: bool) -> Option<Pressed> {
        let (places, point) = (self.places(font, area.width, has_keyboard), point - Vec2::new(area.x, area.y));
        if self.has_cross && places.cross.contains(point) {
            return Some(Pressed::Closed);
        }
        places.choices.iter().position(|choice| choice.contains(point)).map(Pressed::Choice)
    }

    fn state(&self, what: Pressed) -> State {
        match (self.over == Some(what), self.down == Some(what)) {
            (true, true) => State::Pressed,
            (over, false) => State::over(over && self.down.is_none()),
            _ => State::Rest,
        }
    }

    fn paint_card(&self, ctx: &mut Paint<'_>) {
        let (area, t, font) = (ctx.bounds, ctx.theme, ctx.font);
        let places = self.places(font, area.width, ctx.focused);
        let at = Vec2::new(area.x, area.y);
        parts::plate(ctx.canvas, t, area);
        let line_h = font.line_height(text::NAME);
        let sign = Rect::new(at.x + space::EDGE, at.y + TOP, icon::USUAL, line_h);
        parts::sign(ctx.canvas, sign, self.sign, icon::USUAL, t.of_tone(self.tone));
        // A title with nothing below it is a sentence, and a whole one in bold is loud.
        let title = if places.reason.is_empty() && places.place.is_empty() { font } else { parts::bold() };
        let mut y = at.y + TOP;
        let code = code_font();
        for (lines, font, px, ink, gap) in [
            (&places.title, title, text::NAME, t.ink(), 0.0),
            (&places.place, code, text::SIDE, t.ink(), space::TIGHT),
            (&places.reason, font, text::SIDE, t.quiet(), space::TIGHT),
        ] {
            if !lines.is_empty() {
                y += gap;
            }
            for said in lines {
                ctx.canvas.text(font, said, Vec2::new(at.x + WORDS_AT, y), px, ink);
                y += font.line_height(px);
            }
        }
        if places.foot > 0.0 {
            self.paint_foot(ctx, &places);
        }
        for (index, choice) in places.choices.iter().enumerate() {
            let choice = choice.translate(at);
            let state = self.state(Pressed::Choice(index));
            parts::button(ctx.canvas, font, t, choice, self.face(index, ctx.focused), Weight::Filled, state);
            if ctx.focused && index == self.at {
                parts::ring(ctx.canvas, t, choice, corner::BUTTON);
            }
        }
        if self.has_cross && (self.is_over_card || self.asks) {
            let ink = if self.over == Some(Pressed::Closed) { t.ink() } else { t.quiet() };
            parts::sign(ctx.canvas, places.cross.translate(at), Icon::Close, icon::USUAL, ink);
        }
    }

    fn paint_foot(&self, ctx: &mut Paint<'_>, places: &Places) {
        let (area, t, font) = (ctx.bounds, ctx.theme, ctx.font);
        let foot = Rect::new(area.x, area.y + places.foot, area.width, FOOT);
        parts::rule(ctx.canvas, t, foot.x + line::THIN, foot.y, foot.width - line::THIN * 2.0);
        // What stands at the right, as far as the choices of the first row leave room for it.
        let first = places.choices.first().map_or(0.0, |choice| choice.y);
        let used = places.choices.iter().filter(|choice| choice.y == first).map(|choice| choice.right()).fold(0.0, f32::max);
        let mut room = Rect::new(foot.x + used + space::GAP, foot.y, foot.width - used - space::GAP - space::EDGE, foot.height);
        let mut left = |ctx: &mut Paint<'_>, said: &str| {
            if !said.is_empty() && font.measure(said, text::SIDE).x <= room.width {
                room.width = parts::word_at_end(ctx.canvas, font, room, said, text::SIDE, t.quiet()) - space::EDGE - room.x;
            }
        };
        left(ctx, &self.queue);
        if self.asks && !ctx.focused && !self.keys.is_empty() {
            left(ctx, &format!("{} to answer", self.keys));
        }
    }
}

impl Widget for NoticeCard {
    fn visual_outset(&self) -> f32 {
        space::APART * 2.0
    }

    fn measure(&self, font: &Font, available: Vec2) -> Vec2 {
        Vec2::new(available.x, self.height(font, available.x, false))
    }

    fn focusable(&self) -> bool {
        !self.choices.is_empty()
    }

    fn cursor(&self, _bounds: Rect, _point: Vec2) -> Option<Cursor> {
        self.over.map(|_| Cursor::Pointer)
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        if self.strength > 0.01 {
            let Paint { font, theme, bounds, viewport, scale, focused, hovered, pressed, enabled, .. } = *ctx;
            ctx.canvas.with_opacity(self.strength, |canvas| {
                self.paint_card(&mut Paint { canvas, font, theme, bounds, viewport, scale, focused, hovered, pressed, enabled });
            });
        }
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        match &event.event {
            InputEvent::Pointer(pointer) => {
                let font = ctx.font.clone();
                let over = self.hit(&font, ctx.bounds, pointer.position, ctx.focused);
                let is_over_card = ctx.bounds.contains(pointer.position);
                if (over, is_over_card) != (self.over, self.is_over_card) {
                    (self.over, self.is_over_card) = (over, is_over_card);
                    ctx.redraw();
                }
                match pointer.phase {
                    Phase::Down if is_over_card => {
                        // The words of a card are nobody's to press, and what is behind it doesn't get the press either.
                        ctx.consume();
                        if pointer.button == MouseButton::Left && over.is_some() {
                            self.down = over;
                            ctx.capture();
                            ctx.redraw();
                        }
                    }
                    Phase::Up if self.down.is_some() && pointer.button == MouseButton::Left => {
                        let down = self.down.take();
                        ctx.release();
                        ctx.redraw();
                        ctx.consume();
                        if let Some(pressed) = down.filter(|_| down == over) {
                            ctx.emit(pressed.action());
                        }
                    }
                    Phase::Cancel if self.down.take().is_some() => {
                        ctx.release();
                        ctx.redraw();
                    }
                    _ => {}
                }
            }
            InputEvent::Key { key, down: true, .. } if ctx.focused && !self.choices.is_empty() => {
                let count = self.choices.len();
                let step = match key {
                    Key::Right | Key::Down => 1,
                    Key::Tab if !event.modifiers.shift => 1,
                    Key::Left | Key::Up | Key::Tab => count - 1,
                    Key::Enter | Key::KeypadEnter | Key::Space => {
                        ctx.emit(Pressed::Choice(self.at).action());
                        0
                    }
                    Key::Escape => {
                        ctx.emit(Pressed::Closed.action());
                        0
                    }
                    _ => return,
                };
                self.at = (self.at + step) % count;
                ctx.consume();
                ctx.redraw();
            }
            _ => {}
        }
    }
}

/// Where the choices of a card go, as x, row and width. One that has no room beside the others starts a row.
fn button_places(widths: &[f32], left: f32, right: f32) -> Vec<(f32, usize, f32)> {
    let (mut x, mut row) = (left, 0);
    let mut places = Vec::with_capacity(widths.len());
    for &width in widths {
        let width = width.min(right - left);
        if x > left && x + width > right {
            (x, row) = (left, row + 1);
        }
        places.push((x, row, width));
        x += width + space::NEAR;
    }
    places
}

#[cfg(test)]
mod tests {
    use horizon_graphics::Canvas;
    use horizon_input::{InputState, Pointer};
    use horizon_ui::Ui;

    use super::*;

    const WIDE: f32 = 440.0;

    fn card(said: &str, choices: &[&str], asks: bool, careful: Option<usize>) -> NoticeCard {
        let choices = choices.iter().map(|choice| (*choice).to_owned()).collect();
        let mut card = NoticeCard::new(Words::of(said), (Icon::Warning, Tone::Held), choices, asks, careful);
        card.strength = 1.0;
        card
    }

    #[test]
    fn the_first_sentence_is_the_title() {
        let words = |said| {
            let words = Words::of(said);
            (words.title, words.reason)
        };
        let pair = |title: &str, reason: &str| (title.to_owned(), reason.to_owned());
        assert_eq!(words("Unsaved text is back\napp.ts, 14 lines"), pair("Unsaved text is back", "app.ts, 14 lines"));
        assert_eq!(words("The debugger is missing. Without it F5 only runs."), pair("The debugger is missing", "Without it F5 only runs."));
        assert_eq!(words("Saved settings.hor v1. now"), pair("Saved settings.hor v1. now", ""));
        assert_eq!(words("Only one sentence."), pair("Only one sentence.", ""));
    }

    #[test]
    fn a_choice_that_has_no_room_starts_a_row() {
        let apart = space::NEAR;
        assert_eq!(button_places(&[100.0, 80.0], 40.0, 300.0), [(40.0, 0, 100.0), (140.0 + apart, 0, 80.0)]);
        assert_eq!(
            button_places(&[180.0, 160.0, 50.0], 40.0, 300.0),
            [(40.0, 0, 180.0), (40.0, 1, 160.0), (200.0 + apart, 1, 50.0)]
        );
        assert_eq!(button_places(&[900.0], 40.0, 300.0), [(40.0, 0, 260.0)]);
        assert!(button_places(&[], 40.0, 300.0).is_empty());
    }

    #[test]
    fn a_question_has_a_foot_and_what_tells_something_has_its_button_beside_the_words() {
        let font = Font::ui();
        let tells = card("Unsaved text is back\napp.ts, 14 lines", &["Compare"], false, None).places(&font, WIDE, false);
        assert_eq!(tells.foot, 0.0);
        assert!(tells.choices[0].right() < WIDE && tells.cross.right() <= tells.choices[0].x, "{tells:?}");
        let asks = card("It can run code\nTrust it only if", &["Trust and Start", "Not Now"], true, Some(1));
        let places = asks.places(&font, WIDE, false);
        assert!(places.foot > 0.0 && places.choices.iter().all(|choice| choice.y > places.foot && choice.bottom() < places.height));
        assert_eq!((places.choices[0].height, places.choices[0].y), (places.choices[1].height, places.choices[1].y));
        // Many words make it higher and never wider.
        let long = card(&"word ".repeat(200), &[], false, None).places(&font, WIDE, false);
        assert!(long.title.iter().all(|line| parts::bold().measure(line, text::NAME).x <= WIDE));
        assert!(long.height > 100.0);
    }

    /// The keyboard begins at the choice that changes nothing, and the arrows go to the other.
    #[test]
    fn enter_presses_the_careful_choice() {
        let window = Rect::new(0.0, 0.0, 600.0, 300.0);
        let mut ui = Ui::new();
        let id = ui.add(card("It can run code\nTrust it only if", &["Trust and Start", "Not Now"], true, Some(1)));
        ui.style_mut(id).unwrap().size = Vec2::new(WIDE, 140.0);
        ui.set_focus(Some(id));
        let mut input = InputState::default();
        let mut send = |ui: &mut Ui, event: InputEvent| {
            input.push(event);
            ui.update(&input, window, 0.1);
            input.end_frame();
            ui.draw(&mut Canvas::new(), 1.0);
            ui.drain_actions().filter_map(|(_, action)| Pressed::of(&action)).collect::<Vec<_>>()
        };
        assert_eq!(send(&mut ui, InputEvent::key(Key::Enter, true)), [Pressed::Choice(1)]);
        assert_eq!(send(&mut ui, InputEvent::key(Key::Left, true)), []);
        assert_eq!(send(&mut ui, InputEvent::key(Key::Enter, true)), [Pressed::Choice(0)]);
        assert_eq!(send(&mut ui, InputEvent::key(Key::Escape, true)), [Pressed::Closed]);

        // A press that is pulled off the button is none.
        let at = {
            let card = ui.get::<NoticeCard>(id).unwrap();
            let area = ui.bounds(id).unwrap();
            card.places(&ui.font, area.width, true).choices[0].translate(Vec2::new(area.x, area.y)).center()
        };
        let mouse = |phase, at| InputEvent::Pointer(Pointer::mouse(phase, at, MouseButton::Left));
        assert_eq!(send(&mut ui, mouse(Phase::Down, at)), []);
        assert_eq!(send(&mut ui, mouse(Phase::Up, at)), [Pressed::Choice(0)]);
        send(&mut ui, mouse(Phase::Down, at));
        assert_eq!(send(&mut ui, mouse(Phase::Up, Vec2::new(590.0, 290.0))), []);
    }
}
