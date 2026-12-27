//! The rows of what an agent did with the tools of Hex: an icon, the words with code in them, what came of it and how long
//! it took. A row opens to what the tool answered. One with an image is open from the start.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};

use horizon_core::{Color, Rect, Vec2};
use horizon_graphics::{Canvas, Filter, Font, Image};
use horizon_ui::Theme;
use horizon_ui::look::parts::fit;

use crate::agentic::steps::{Mark, Shot, Step, pieces};

/// How high a closed row is.
pub(super) const ROW_H: f32 = 30.0;
const PX: f32 = 13.0;
const CODE_PX: f32 = 12.0;
const LINE_H: f32 = 17.0;
/// Where the words begin, behind the arrow and the icon.
const WORDS_X: f32 = 50.0;
const BODY_X: f32 = 23.0;
const BODY_PAD: f32 = 9.0;
/// How many lines of an answer an open row shows.
const MOST_LINES: usize = 24;
const MOST_SHOT_H: f32 = 420.0;
/// How many images stay loaded.
const MOST_SHOTS: usize = 12;

/// A row as it was laid out for a width.
pub(super) struct StepRow {
    step: Step,
    /// The first lines of the answer.
    lines: Vec<String>,
    /// How many there are after them.
    more: usize,
    shots: Vec<(Shot, Vec2)>,
    is_open: bool,
    pub(super) h: f32,
}

impl StepRow {
    /// `toggled` when the person has clicked it.
    pub(super) fn new(step: &Step, toggled: bool, width: f32) -> Self {
        let is_open = Self::can_open(step) && toggled == step.images.is_empty();
        let (mut lines, mut more, mut shots, mut h) = (Vec::new(), 0, Vec::new(), ROW_H);
        if is_open {
            let all = step.answer.trim_end().lines();
            lines = all.clone().take(MOST_LINES).map(|line| line.replace('\t', "    ")).collect();
            more = all.count().saturating_sub(MOST_LINES);
            // Beside an image its words are said already.
            if !step.images.is_empty() && step.result.is_none() {
                lines.truncate(1);
                more = 0;
            }
            let inner = (width - BODY_X).max(80.0);
            for shot in &step.images {
                let [wide, high] = shot.size.map(|side| side.max(1) as f32);
                let scale = (inner / wide).min(MOST_SHOT_H / high).min(1.0);
                shots.push((shot.clone(), Vec2::new((wide * scale).round(), (high * scale).round())));
            }
            h += shots.iter().map(|(_, size)| size.y + 6.0).sum::<f32>();
            let rows = lines.len() + usize::from(more > 0);
            if rows > 0 {
                h += rows as f32 * LINE_H + 2.0 * BODY_PAD + 6.0;
            }
        }
        Self { step: step.clone(), lines, more, shots, is_open, h }
    }

    fn can_open(step: &Step) -> bool {
        !step.runs && !(step.answer.trim().is_empty() && step.images.is_empty())
    }

    /// The part that opens and closes it, if there is something to open.
    pub(super) fn head(&self, at: Vec2, width: f32) -> Option<Rect> {
        Self::can_open(&self.step).then(|| Rect::new(at.x, at.y, width, ROW_H))
    }
}

/// What a row is painted with.
pub(super) struct StepPaint<'a> {
    pub(super) ui: &'a Font,
    pub(super) mono: &'a Font,
    pub(super) icons: Option<&'a Font>,
    pub(super) theme: &'a Theme,
    pub(super) shots: &'a Shots,
    /// How much the pointer is on it.
    pub(super) glow: f32,
    /// Seconds, for the dot of a call that is running.
    pub(super) time: f32,
}

impl StepPaint<'_> {
    pub(super) fn paint(&self, c: &mut Canvas, row: &StepRow, at: Vec2, width: f32) {
        let (theme, step) = (self.theme, &row.step);
        let middle = |font: &Font, px: f32| (at.y + (ROW_H - font.line_height(px)) * 0.5).round();
        if self.glow > 0.0 {
            c.rounded_rect(Rect::new(at.x, at.y + 1.0, width, ROW_H - 2.0), 6.0, theme.hover.with_alpha(self.glow));
        }
        if step.runs {
            let beat = 0.55 + 0.45 * (self.time * 4.0).sin();
            c.circle(Vec2::new(at.x + 34.0, at.y + ROW_H * 0.5), 3.5, theme.accent.with_alpha(beat));
        } else {
            if StepRow::can_open(step) {
                self.icon(c, if row.is_open { "chevron-down" } else { "chevron-right" }, Vec2::new(at.x + 8.0, at.y + ROW_H * 0.5), 12.0);
            }
            self.icon(c, step.icon(), Vec2::new(at.x + 34.0, at.y + ROW_H * 0.5), 14.0);
        }
        let took_w = self.ui.measure(&step.took, 12.0).x;
        if !step.took.is_empty() {
            c.text(self.ui, &step.took, Vec2::new((at.x + width - took_w).round(), middle(self.ui, 12.0)), 12.0, theme.quiet());
        }

        let right = at.x + width - took_w - 16.0;
        let mut x = at.x + WORDS_X;
        let words = if step.runs { theme.accent } else { theme.text };
        let result = step.result.as_ref().map(|(mark, text)| (mark, format!(", {text}")));
        // What came of it is worth more than the end of a long name.
        let kept = result.as_ref().map_or(0.0, |(_, text)| self.ui.measure(text, PX).x.min((right - x) * 0.6));
        for (is_code, piece) in pieces(&step.says) {
            let (font, px, color) = if is_code { (self.mono, CODE_PX, theme.text) } else { (self.ui, PX, words) };
            let room = right - kept - x;
            if room < 12.0 {
                break;
            }
            let shown = fit(font, piece, px, room);
            c.text(font, &shown, Vec2::new(x.round(), middle(font, px)), px, color);
            x += font.measure(&shown, px).x;
        }
        if let Some((mark, text)) = result {
            let color = if *mark == Mark::Good { theme.success } else { theme.danger };
            c.text(self.ui, &fit(self.ui, &text, PX, (right - x).max(0.0)), Vec2::new(x.round(), middle(self.ui, PX)), PX, color);
        }
        if row.is_open {
            self.body(c, row, Vec2::new(at.x + BODY_X, at.y + ROW_H), width - BODY_X);
        }
    }

    fn body(&self, c: &mut Canvas, row: &StepRow, at: Vec2, width: f32) {
        let theme = self.theme;
        let mut y = at.y;
        for (shot, size) in &row.shots {
            let frame = Rect::new(at.x, y, size.x, size.y);
            match self.shots.get(&shot.file) {
                Some(image) => c.image(&image, frame, Color::WHITE),
                None => c.rounded_rect(frame, 6.0, theme.field()),
            }
            c.stroke_rect(frame, 0.0, 1.0, theme.line());
            y += size.y + 6.0;
        }
        let rows = row.lines.len() + usize::from(row.more > 0);
        if rows == 0 {
            return;
        }
        let card = Rect::new(at.x, y, width, rows as f32 * LINE_H + 2.0 * BODY_PAD);
        c.rounded_rect(card, 6.0, theme.field());
        c.stroke_rect(card, 6.0, 1.0, theme.line());
        let inner = card.width - 2.0 * BODY_PAD - 4.0;
        let line_at = |line: usize| Vec2::new(card.x + BODY_PAD + 2.0, (card.y + BODY_PAD + line as f32 * LINE_H).round());
        for (index, line) in row.lines.iter().enumerate() {
            let color = match line.as_bytes() {
                [b'+', b' ', ..] if row.step.has_change => theme.success,
                [b'-', b' ', ..] if row.step.has_change => theme.danger,
                _ => theme.text.with_alpha(0.85),
            };
            c.text(self.mono, &fit(self.mono, line, CODE_PX - 0.5, inner), line_at(index), CODE_PX - 0.5, color);
        }
        if row.more > 0 {
            let more = if row.more == 1 { "1 more line".to_owned() } else { format!("{} more lines", row.more) };
            c.text(self.ui, &more, line_at(row.lines.len()), 12.0, theme.quiet());
        }
    }

    fn icon(&self, c: &mut Canvas, name: &str, center: Vec2, px: f32) {
        let Some((font, icon)) = self.icons.zip(crate::theme::Theme::codicon(name)) else { return };
        let mut held = [0u8; 4];
        let icon = icon.encode_utf8(&mut held);
        let size = Vec2::new(font.measure(icon, px).x, font.line_height(px));
        c.text(font, icon, Vec2::new((center.x - size.x * 0.5).round(), (center.y - size.y * 0.5).round()), px, self.theme.quiet());
    }
}

enum Slot {
    Comes(Receiver<Option<Image>>),
    There(Option<Image>),
}

/// The images of rows, read from the disk beside the window's thread.
#[derive(Default)]
pub(super) struct Shots(RefCell<HashMap<PathBuf, Slot>>);

impl Shots {
    fn get(&self, file: &Path) -> Option<Image> {
        let mut slots = self.0.borrow_mut();
        if !slots.contains_key(file) {
            if slots.len() >= MOST_SHOTS {
                slots.clear();
            }
            let (send, comes) = mpsc::channel();
            let from = file.to_path_buf();
            std::thread::spawn(move || send.send(Image::load(&from, Filter::Linear).ok()));
            slots.insert(file.to_path_buf(), Slot::Comes(comes));
        }
        let slot = slots.get_mut(file)?;
        if let Slot::Comes(comes) = slot {
            match comes.try_recv() {
                Ok(image) => *slot = Slot::There(image),
                Err(mpsc::TryRecvError::Empty) => return None,
                Err(mpsc::TryRecvError::Disconnected) => *slot = Slot::There(None),
            }
        }
        match slot {
            Slot::There(image) => image.clone(),
            Slot::Comes(_) => None,
        }
    }

    /// Whether one is still being read, so that there has to be another frame.
    pub(super) fn is_loading(&self) -> bool {
        self.0.borrow().values().any(|slot| matches!(slot, Slot::Comes(_)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Map, json};
    use std::time::Duration;

    fn step(tool: &str, answer: &str, images: Vec<Shot>) -> Step {
        let given = Map::new();
        let mut step = Step::begins(1, tool, &given);
        step.ends(&given, answer, false, Duration::ZERO);
        step.images = images;
        step
    }

    #[test]
    fn a_row_opens_on_a_click_and_one_with_an_image_closes() {
        let log = step("log", &"line\n".repeat(30), Vec::new());
        assert_eq!(StepRow::new(&log, false, 700.0).h, ROW_H);
        let open = StepRow::new(&log, true, 700.0);
        assert_eq!((open.lines.len(), open.more), (MOST_LINES, 6));
        assert!(open.h > ROW_H + MOST_LINES as f32 * LINE_H);

        let shot = Shot { file: "a.png".into(), size: [1920, 1080] };
        let seen = step("screenshot", "The scene from Corner, 1920 by 1080 pixels.\nMore.", vec![shot]);
        let open = StepRow::new(&seen, false, 723.0);
        assert_eq!((open.shots[0].1, open.lines.len()), (Vec2::new(700.0, 394.0), 1));
        assert_eq!(StepRow::new(&seen, true, 723.0).h, ROW_H);
    }

    #[test]
    fn a_call_that_runs_or_said_nothing_has_nothing_to_open() {
        let runs = Step::begins(1, "play", json!({}).as_object().expect("an object"));
        let at = Vec2::new(0.0, 0.0);
        assert!(StepRow::new(&runs, true, 700.0).head(at, 700.0).is_none());
        assert!(StepRow::new(&step("play", " \n", Vec::new()), true, 700.0).head(at, 700.0).is_none());
        assert!(StepRow::new(&step("play", "tick 5", Vec::new()), false, 700.0).head(at, 700.0).is_some());
    }
}
