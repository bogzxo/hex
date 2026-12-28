//! The card on which an agent asks the person for something. It stands at the end of the chat, and the work waits for it.
//! No answer on it stands out, and Enter gives the one that allows nothing.

use horizon_graphics::{Canvas, Font};
use horizon_ui::look::{Icon, corner, height, icon, line, parts, space, text};

use super::{AgenticEvent, AgenticView, Hit, Rect, Theme, wrap};

/// One question.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewAsk {
    pub number: u64,
    /// The question itself, such as "May it run this command?".
    pub asks: String,
    /// What it is about, in the font of code.
    pub code: String,
    /// Where that happens, or more about it.
    pub about: String,
    /// The answers with what the tooltip says about them, the last one allows nothing.
    pub answers: Vec<(String, String)>,
    /// Whether the last answer is a no, which is what Enter gives.
    pub has_no: bool,
}

/// The most lines of a command that are shown. The tooltip has all of it.
const LINES: usize = 6;

/// A question as it was laid out for a width.
pub(super) struct AskCard {
    asks: Vec<String>,
    code: Vec<String>,
    about: Vec<String>,
    pub high: f32,
}

impl AskCard {
    pub(super) fn new(ask: &ViewAsk, font: &Font, mono: &Font, wide: f32) -> Self {
        let room = (wide - space::EDGE * 2.0 - icon::USUAL - space::GAP).max(height::FOOT);
        let lines = |font: &Font, said: &str, px: f32| if said.is_empty() { Vec::new() } else { wrap(font, said, px, room) };
        let mut code = lines(mono, &ask.code, text::SIDE);
        if code.len() > LINES {
            code.truncate(LINES);
            code.push("\u{2026}".to_owned());
        }
        let (asks, about) = (lines(parts::bold(), &ask.asks, text::NAME), lines(font, &ask.about, text::SIDE));
        let high = space::EDGE + (asks.len() + code.len() + about.len()) as f32 * height::CHIP + space::GAP + height::FOOT;
        Self { asks, code, about, high }
    }

    /// Where the answers are. The last one stands apart at the right.
    fn answers(ask: &ViewAsk, font: &Font, foot: Rect) -> Vec<Rect> {
        let mut left = foot.x + space::GAP;
        let top = foot.y + (foot.height - height::BUTTON) * 0.5;
        let count = ask.answers.len();
        ask.answers
            .iter()
            .enumerate()
            .map(|(at, (said, _))| {
                let is_no = ask.has_no && at + 1 == count;
                let face = parts::Face { keys: if is_no { "Enter" } else { "" }, ..parts::Face::text(said) };
                let wide = parts::button_width(font, face, parts::Variant::Secondary);
                let x = if is_no { (foot.right() - space::GAP - wide).max(left) } else { left };
                left = x + wide + space::INNER;
                Rect::new(x, top, wide, height::BUTTON)
            })
            .collect()
    }
}

impl AgenticView {
    pub(super) fn paint_ask(&self, canvas: &mut Canvas, (font, mono): (&Font, &Font), t: &Theme, area: Rect, at: usize, hits: &mut Vec<(Rect, Hit)>) {
        let ask = &self.snap.asks[at];
        let card = AskCard::new(ask, font, mono, area.width);
        parts::plate(canvas, t, area);
        let room = Rect::new(area.x + space::EDGE, area.y + space::EDGE, area.width - space::EDGE * 2.0, height::CHIP);
        parts::sign(canvas, Rect { width: icon::USUAL, ..room }, Icon::WARNING, icon::USUAL, t.warning());
        let x = room.x + icon::USUAL + space::GAP;
        let mut row = Rect::new(x, room.y, (room.right() - x).max(0.0), room.height);
        for (lines, font, px, ink) in [
            (&card.asks, parts::bold(), text::NAME, t.ink()),
            (&card.code, mono, text::SIDE, t.ink()),
            (&card.about, font, text::SIDE, t.quiet()),
        ] {
            for said in lines {
                parts::word(canvas, font, row, said, px, ink);
                row.y += row.height;
            }
        }
        let foot = Rect::new(area.x, area.bottom() - height::FOOT, area.width, height::FOOT);
        parts::rule(canvas, t, foot.x + line::THIN, foot.y, foot.width - line::MARK);
        let count = ask.answers.len();
        for (which, (place, (said, _))) in AskCard::answers(ask, font, foot).into_iter().zip(&ask.answers).enumerate() {
            let hit = Hit::Answer { ask: at, which };
            let is_no = ask.has_no && which + 1 == count;
            let face = parts::Face { keys: if is_no { "Enter" } else { "" }, ..parts::Face::text(said) };
            parts::button(canvas, font, t, place, face, parts::Variant::Secondary, self.state(hit));
            // Only the first question hears the keyboard.
            if at == 0 && self.chosen_answer() == Some(which) && self.composer.text.is_empty() {
                parts::ring(canvas, t, place, t.radius(corner::BUTTON));
            }
            hits.push((place, hit));
        }
    }

    /// The answer that Enter gives to the first question.
    pub(super) fn chosen_answer(&self) -> Option<usize> {
        let ask = self.snap.asks.first()?;
        match self.answer {
            Some((number, which)) if number == ask.number && which < ask.answers.len() => Some(which),
            _ => ask.has_no.then(|| ask.answers.len() - 1),
        }
    }

    /// Goes to the next answer of the first question, or back.
    pub(super) fn step_answer(&mut self, back: bool) -> bool {
        let Some(ask) = self.snap.asks.first().filter(|ask| !ask.answers.is_empty()) else { return false };
        let (number, count) = (ask.number, ask.answers.len());
        let next = match self.chosen_answer() {
            Some(which) => (which + if back { count - 1 } else { 1 }) % count,
            None => 0,
        };
        self.answer = Some((number, next));
        true
    }

    pub(super) fn give_answer(&mut self, ask: usize, which: usize) {
        if let Some(ask) = self.snap.asks.get(ask) {
            self.events.push(AgenticEvent::Answer { question: ask.number, answer: which });
        }
    }
}
