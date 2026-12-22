//! "Proof of Lightness" (`N30`): a card, opened from the Hex mark in the title bar, with this
//! machine's own numbers: how long the window took to open, the memory Hex holds, the last frame's
//! time, and what each helper process (language servers, debuggers) holds next to it.
//!
//! Memory is read once a second off the UI thread and only while the card is open; closed, the
//! whole thing is two stored numbers.

use std::sync::mpsc::{self, Receiver, TryRecvError};

use glam::{Vec2, vec2};
use horizon_core::Rect;
use horizon_graphics::Font;
use horizon_input::{Event, InputEvent, Key, MouseButton, Phase};
use horizon_ui::{Action, Elevation, EventCtx, Paint, Widget, paint_elevation};

/// The card's width.
pub const CARD_W: f32 = 340.0;
/// [`Action::Custom`] the card emits for `Esc` or a click outside it.
pub const ACTION_CLOSE: &str = "lightness.close";

const SAMPLE_SECS: f32 = 1.0;
const ROW_H: f32 = 22.0;

/// A helper process the host started, with the name to show for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Helper {
    pub pid: u32,
    pub name: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Sample {
    hex_bytes: Option<u64>,
    helpers: Vec<(String, u64)>,
}

/// The numbers. [`Default`] does no work.
#[derive(Default)]
pub struct Lightness {
    window_ms: Option<f32>,
    frame_ms: f32,
    open: bool,
    since: f32,
    reading: Option<Receiver<Sample>>,
    sample: Sample,
}

impl Lightness {
    /// The first frame is on screen `ms` milliseconds after the process started. Later calls are
    /// ignored.
    pub fn window_opened(&mut self, ms: f32) {
        self.window_ms.get_or_insert(ms);
    }

    /// How long the last frame took to build. Stored, nothing more.
    pub fn frame(&mut self, ms: f32) {
        self.frame_ms = ms;
    }

    #[must_use]
    pub const fn is_open(&self) -> bool {
        self.open
    }

    pub fn open(&mut self) {
        self.open = true;
        // Read at the first tick.
        self.since = SAMPLE_SECS;
    }

    pub fn close(&mut self) {
        self.open = false;
        self.reading = None;
        self.sample = Sample::default();
    }

    /// Call every frame. `helpers` is asked for only when a sample is due. `true` when the
    /// numbers changed; while open, the host should keep asking for frames.
    pub fn tick(&mut self, dt: f32, helpers: impl FnOnce() -> Vec<Helper>) -> bool {
        if !self.open {
            return false;
        }
        let mut changed = false;
        if let Some(reading) = &self.reading {
            match reading.try_recv() {
                Ok(sample) => {
                    changed = sample != self.sample;
                    self.sample = sample;
                    self.reading = None;
                }
                Err(TryRecvError::Disconnected) => self.reading = None,
                Err(TryRecvError::Empty) => {}
            }
        }
        self.since += dt;
        if self.since >= SAMPLE_SECS && self.reading.is_none() {
            self.since = 0.0;
            let helpers = helpers();
            let (tx, rx) = mpsc::channel();
            let started = std::thread::Builder::new()
                .name("hex-lightness".to_owned())
                .spawn(move || {
                    let _ = tx.send(sample(&helpers));
                });
            if started.is_ok() {
                self.reading = Some(rx);
            }
        }
        changed
    }

    /// The card's lines: label and value.
    #[must_use]
    pub fn rows(&self) -> Vec<(String, String)> {
        let mut rows = vec![
            (
                "Window opened in".to_owned(),
                self.window_ms
                    .map_or_else(|| "not measured".to_owned(), |ms| format!("{ms:.0} ms")),
            ),
            (
                "Memory held by Hex".to_owned(),
                self.sample
                    .hex_bytes
                    .map_or_else(|| "reading\u{2026}".to_owned(), mebibytes),
            ),
            ("Last frame".to_owned(), format!("{:.1} ms", self.frame_ms)),
        ];
        rows.extend(
            self.sample
                .helpers
                .iter()
                .map(|(name, bytes)| (format!("Helper: {name}"), mebibytes(*bytes))),
        );
        rows
    }
}

fn mebibytes(bytes: u64) -> String {
    format!("{:.0} MiB", bytes as f64 / (1024.0 * 1024.0))
}

/// Resident memory of this process and of `helpers`.
fn sample(helpers: &[Helper]) -> Sample {
    let own = std::process::id();
    let mut wanted = vec![own];
    wanted.extend(helpers.iter().map(|h| h.pid));
    let resident = resident_bytes(&wanted);
    let of = |pid: u32| resident.iter().find(|(p, _)| *p == pid).map(|(_, b)| *b);
    Sample {
        hex_bytes: of(own),
        helpers: helpers
            .iter()
            .filter_map(|h| of(h.pid).map(|bytes| (h.name.clone(), bytes)))
            .collect(),
    }
}

#[cfg(windows)]
fn resident_bytes(pids: &[u32]) -> Vec<(u32, u64)> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let Ok(output) = std::process::Command::new("tasklist")
        .args(["/FO", "CSV", "/NH"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    else {
        return Vec::new();
    };
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(tasklist_row)
        .filter(|(pid, _)| pids.contains(pid))
        .collect()
}

#[cfg(not(windows))]
fn resident_bytes(pids: &[u32]) -> Vec<(u32, u64)> {
    let list = pids
        .iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(",");
    let Ok(output) = std::process::Command::new("ps")
        .args(["-o", "pid=,rss=", "-p", &list])
        .output()
    else {
        return Vec::new();
    };
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            let pid = words.next()?.parse().ok()?;
            let kib: u64 = words.next()?.parse().ok()?;
            Some((pid, kib * 1024))
        })
        .collect()
}

/// `"name","pid","session","number","12,345 K"`: the process id and its working set.
#[cfg_attr(not(windows), allow(dead_code))]
fn tasklist_row(line: &str) -> Option<(u32, u64)> {
    let fields: Vec<&str> = line
        .trim()
        .trim_start_matches('"')
        .trim_end_matches('"')
        .split("\",\"")
        .collect();
    let pid = fields.get(1)?.parse().ok()?;
    // The thousands separator depends on the machine's language: keep the digits.
    let kib: u64 = fields
        .get(4)?
        .chars()
        .filter(char::is_ascii_digit)
        .collect::<String>()
        .parse()
        .ok()?;
    Some((pid, kib * 1024))
}

/// The card. Give it [`Lightness::rows`] when the numbers change.
#[derive(Default)]
pub struct LightnessCard {
    rows: Vec<(String, String)>,
}

impl LightnessCard {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_rows(&mut self, rows: Vec<(String, String)>) {
        self.rows = rows;
    }

    #[must_use]
    pub fn desired_height(&self) -> f32 {
        48.0 + self.rows.len() as f32 * ROW_H
    }
}

impl Widget for LightnessCard {
    fn visual_outset(&self) -> f32 {
        Elevation::E3.outset()
    }

    fn focusable(&self) -> bool {
        true
    }

    fn measure(&self, _font: &Font, _available: Vec2) -> Vec2 {
        vec2(CARD_W, self.desired_height())
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let (font, theme, b) = (ctx.font, ctx.theme, ctx.bounds);
        paint_elevation(ctx.canvas, b, 12.0, theme.elevated, Elevation::E3, theme);
        ctx.canvas.text(
            &font.semibold(),
            "Proof of Lightness",
            vec2(b.x + 16.0, b.y + 12.0),
            14.0,
            theme.text,
        );
        let mut y = b.y + 40.0;
        for (label, value) in &self.rows {
            ctx.canvas
                .text(font, label, vec2(b.x + 16.0, y), 12.5, theme.muted);
            let width = font.measure(value, 12.5).x;
            ctx.canvas.text(
                font,
                value,
                vec2(b.x + b.width - 16.0 - width, y),
                12.5,
                theme.text,
            );
            y += ROW_H;
        }
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        let close = match &event.event {
            InputEvent::Key { key, down, .. } => *down && *key == Key::Escape,
            InputEvent::Pointer(p) if p.phase == Phase::Down && p.button == MouseButton::Left => {
                !ctx.bounds.contains(p.position)
            }
            _ => false,
        };
        if close {
            ctx.emit(Action::Custom(ACTION_CLOSE.to_owned()));
            ctx.consume();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_tasklist_rows_in_any_locale() {
        let row = r#""hex.exe","4242","Console","1","48,120 K""#;
        assert_eq!(tasklist_row(row), Some((4242, 48_120 * 1024)));
        let row = r#""hex.exe","7","Console","1","1.024 K""#;
        assert_eq!(tasklist_row(row), Some((7, 1024 * 1024)));
        assert_eq!(tasklist_row("INFO: nothing"), None);
    }

    #[test]
    fn does_nothing_while_closed() {
        let mut lightness = Lightness::default();
        assert!(!lightness.tick(5.0, || panic!("not asked while closed")));
        lightness.window_opened(120.0);
        lightness.window_opened(999.0);
        assert_eq!(lightness.rows()[0].1, "120 ms");
    }
}
