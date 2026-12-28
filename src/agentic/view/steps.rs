//! The rows of what an agent did with the tools of Hex: an icon, the words with code in them, what came of it and how long
//! it took. A row opens to what the tool answered. One with an image is open from the start.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};

use horizon_core::{Color, Rect, Vec2};
use horizon_graphics::{Canvas, Filter, Font, Image};
use horizon_ui::Theme;
use horizon_ui::look::{State, control, corner, height, icon, parts, space, text};
use horizon_ui::theme::Elevation;

use super::behind;
use crate::agentic::steps::{Mark, Shot, Step, pieces};

/// How high a closed row is.
pub(super) const ROW: f32 = height::BUTTON;
const LINE: f32 = height::BADGE;
/// How wide the arrow is, and the icon behind it. What a row opens to begins below the icon.
const SIGN: f32 = height::CHIP;
/// How many lines of an answer an open row shows.
const MOST_LINES: usize = 24;
const LOOK: &str = "Look From Here";
/// How high an image is at most.
const MOST_SHOT: f32 = 420.0;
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
        let (mut lines, mut more, mut shots, mut h) = (Vec::new(), 0, Vec::new(), ROW);
        if is_open {
            let all = step.answer.trim_end().lines();
            lines = all.clone().take(MOST_LINES).map(|line| line.replace('\t', "    ")).collect();
            more = all.count().saturating_sub(MOST_LINES);
            // Beside an image its words are said already.
            if !step.images.is_empty() && step.result.is_none() {
                lines.truncate(1);
                more = 0;
            }
            let inner = (width - SIGN).max(height::FOOT);
            for shot in &step.images {
                let [wide, high] = shot.size.map(|side| side.max(1) as f32);
                let scale = (inner / wide).min(MOST_SHOT / high).min(1.0);
                shots.push((shot.clone(), Vec2::new((wide * scale).round(), (high * scale).round())));
            }
            h += shots.iter().map(|(_, size)| size.y + space::NEAR).sum::<f32>();
            let rows = lines.len() + usize::from(more > 0);
            if rows > 0 {
                h += Self::words_high(rows) + space::NEAR;
            }
        }
        Self { step: step.clone(), lines, more, shots, is_open, h }
    }

    fn words_high(rows: usize) -> f32 {
        rows as f32 * LINE + space::INNER * 2.0
    }

    fn can_open(step: &Step) -> bool {
        !step.runs && !(step.answer.trim().is_empty() && step.images.is_empty())
    }

    /// The button on the first image of an open row, with which the person looks at the scene from there.
    pub(super) fn look_button(&self, ui: &Font, at: Vec2) -> Option<Rect> {
        let (_, size) = self.shots.first().filter(|_| self.step.look.is_some())?;
        let wide = parts::button_width(ui, parts::Face::text(LOOK), parts::Variant::Secondary);
        let place = Rect::new(at.x + SIGN + size.x - space::GAP - wide, at.y + ROW + size.y - space::GAP - height::BUTTON, wide, height::BUTTON);
        (size.x > wide + space::GAP * 2.0 && size.y > height::HEAD).then_some(place)
    }

    /// What the image shows, on the plate in its corner.
    fn about(&self, size: [u32; 2]) -> Vec<String> {
        let look = self.step.look.as_ref();
        let from = look.and_then(|look| look.entity.as_deref()).map(|entity| entity.rsplit('/').next().unwrap_or(entity).to_owned());
        let view = look.map(|look| look.view.as_deref().unwrap_or("lit"));
        from.into_iter().chain([format!("{} \u{d7} {}", size[0], size[1])]).chain(view.map(crate::agentic::models::effort_name)).collect()
    }

    /// The part that opens and closes it, if there is something to open.
    pub(super) fn head(&self, at: Vec2, width: f32) -> Option<Rect> {
        Self::can_open(&self.step).then(|| Rect::new(at.x, at.y, width, ROW))
    }
}

/// What a row is painted with.
pub(super) struct StepPaint<'a> {
    pub(super) ui: &'a Font,
    pub(super) mono: &'a Font,
    pub(super) theme: &'a Theme,
    pub(super) shots: &'a Shots,
    /// How much the pointer is on it.
    pub(super) glow: f32,
    /// The same for the button on its image.
    pub(super) look: State,
    /// Seconds, for the dot of a call that is running.
    pub(super) time: f32,
}

impl StepPaint<'_> {
    pub(super) fn paint(&self, c: &mut Canvas, row: &StepRow, at: Vec2, width: f32) {
        let (t, step) = (self.theme, &row.step);
        let area = Rect::new(at.x, at.y, width, ROW);
        if self.glow > 0.0 {
            parts::row(c, t, area, false, self.glow);
        }
        let sign = Rect::new(at.x + SIGN, at.y, SIGN, ROW);
        let asks = step.result.as_ref().is_some_and(|(mark, _)| *mark == Mark::Asks);
        let live = if asks { t.warning() } else { t.info() };
        if step.runs {
            let beat = 0.55 + 0.45 * (self.time * 4.0).sin();
            c.circle(sign.center(), control::DOT * 1.75, live.lerp(t.quiet(), 1.0 - beat));
        } else {
            if StepRow::can_open(step) {
                parts::fold(c, t, Rect::new(at.x, at.y, SIGN, ROW), row.is_open);
            }
            parts::codicon(c, sign, step.icon(), icon::USUAL, t.quiet());
        }
        let mut room = Rect::new(sign.right() + space::NEAR, at.y, width - SIGN * 2.0 - space::NEAR * 2.0, ROW);
        if !step.took.is_empty() {
            let from = parts::word_at_end(c, self.ui, room, &step.took, text::SMALL, t.quiet());
            room.width = (from - space::EDGE - room.x).max(0.0);
        }
        // What went wrong is a sentence of its own.
        let result = step.result.as_ref().map(|(mark, said)| if *mark == Mark::Bad { (mark, space::GAP, said.clone()) } else { (mark, 0.0, format!(", {said}")) });
        // What came of it is worth more than the end of a long name.
        let kept = result.as_ref().map_or(0.0, |(_, gap, said)| (gap + self.ui.measure(said, text::SIDE).x).min(room.width * 0.6));
        let words = if step.runs { live } else { t.ink() };
        let mut x = room.x;
        // Code stands on the same line as the words beside it, although its letters are of another size.
        let line = |font: &Font, px: f32| font.ascent(px) - font.line_height(px) * 0.5;
        let lower = (line(self.ui, text::SIDE) - line(self.mono, text::SMALL)).round();
        for (is_code, piece) in pieces(&step.says) {
            let place = Rect::new(x, at.y + if is_code { lower } else { 0.0 }, room.right() - kept - x, ROW);
            if place.width < space::GAP {
                break;
            }
            let (font, px, ink) = if is_code { (self.mono, text::SMALL, t.ink()) } else { (self.ui, text::SIDE, words) };
            x = parts::word(c, font, place, piece, px, ink) + behind(font, piece, px);
        }
        if let Some((mark, gap, said)) = result {
            x += gap;
            let ink = match mark {
                Mark::Good => t.success,
                Mark::Bad => t.danger,
                Mark::Plain | Mark::Asks => words,
            };
            parts::word(c, self.ui, Rect::new(x, at.y, (room.right() - x).max(0.0), ROW), &said, text::SIDE, ink);
        }
        if row.is_open {
            self.body(c, row, Vec2::new(at.x + SIGN, at.y + ROW), width - SIGN);
        }
    }

    /// What lies on an image: from where it is, and the way there.
    fn plates(&self, c: &mut Canvas, row: &StepRow, frame: Rect, size: [u32; 2]) {
        let t = self.theme;
        let button = row.look_button(self.ui, Vec2::new(frame.x - SIGN, frame.y - ROW));
        let about = row.about(size);
        let wide = about.iter().map(|word| self.ui.measure(word, text::SIDE).x + space::EDGE).sum::<f32>() + space::INNER;
        let plate = Rect::new(frame.x + space::GAP, frame.bottom() - space::GAP - height::BUTTON, wide, height::BUTTON);
        // A small image is worth more than what stands on it.
        if frame.height < height::HEAD * 2.0 || plate.right() > button.map_or(frame.right(), |button| button.x) - space::GAP {
            return;
        }
        parts::plate(c, t, plate);
        let mut x = plate.x + space::GAP;
        for word in &about {
            x = parts::word(c, self.ui, Rect::new(x, plate.y, plate.right() - x, plate.height), word, text::SIDE, t.ink()) + space::EDGE;
        }
        if let Some(button) = button {
            parts::plate(c, t, button);
            parts::button(c, self.ui, t, button, parts::Face::text(LOOK), parts::Variant::Secondary, self.look);
        }
    }

    fn body(&self, c: &mut Canvas, row: &StepRow, at: Vec2, width: f32) {
        let t = self.theme;
        let radius = t.radius(corner::BUTTON);
        let mut y = at.y;
        for (index, (shot, size)) in row.shots.iter().enumerate() {
            let frame = Rect::new(at.x, y, size.x, size.y);
            match self.shots.get(&shot.file) {
                Some(image) => c.image(&image, frame, Color::WHITE),
                None => parts::lifted(c, t, frame, radius, t.field(), Elevation::Flat),
            }
            if index == 0 {
                self.plates(c, row, frame, shot.size);
            }
            y += size.y + space::NEAR;
        }
        let rows = row.lines.len() + usize::from(row.more > 0);
        if rows == 0 {
            return;
        }
        parts::lifted(c, t, Rect::new(at.x, y, width, StepRow::words_high(rows)), radius, t.field(), Elevation::Flat);
        let line_at = |line: usize| Rect::new(at.x, y + space::INNER + line as f32 * LINE, width, LINE);
        let words = |line: Rect| Rect::new(line.x + space::GAP, line.y, line.width - space::GAP * 2.0, line.height);
        for (index, line) in row.lines.iter().enumerate() {
            let place = line_at(index);
            match line.as_bytes() {
                [b'+', b' ', ..] if row.step.has_change => c.fill_rect(place, t.diff_add()),
                [b'-', b' ', ..] if row.step.has_change => c.fill_rect(place, t.diff_remove()),
                _ => {}
            }
            parts::word(c, self.mono, words(place), line, text::SMALL, t.ink());
        }
        if row.more > 0 {
            let more = if row.more == 1 { "1 more line".to_owned() } else { format!("{} more lines", row.more) };
            parts::word(c, self.ui, words(line_at(row.lines.len())), &more, text::SMALL, t.quiet());
        }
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
    pub(super) fn get(&self, file: &Path) -> Option<Image> {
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
        assert_eq!(StepRow::new(&log, false, 700.0).h, ROW);
        let open = StepRow::new(&log, true, 700.0);
        assert_eq!((open.lines.len(), open.more), (MOST_LINES, 6));
        assert!(open.h > ROW + MOST_LINES as f32 * LINE);

        let shot = Shot { file: "a.png".into(), size: [1920, 1080] };
        let seen = step("screenshot", "The scene from Corner, 1920 by 1080 pixels.\nMore.", vec![shot]);
        let open = StepRow::new(&seen, false, 700.0 + SIGN);
        assert_eq!((open.shots[0].1, open.lines.len()), (Vec2::new(700.0, 394.0), 1));
        assert_eq!(StepRow::new(&seen, true, 700.0 + SIGN).h, ROW);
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
