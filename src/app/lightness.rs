//! What Hex itself needs of this computer, for the card "Performance Overview": how long the window took to open, the memory it
//! holds, how long its frames take, and what each program that it started holds, such as language servers and debuggers.
//!
//! Memory is read once a second off the UI thread and only while the card is open. While it is closed, the whole thing is two
//! numbers.

use std::collections::VecDeque;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use horizon_ui::details::{Block, Page, PageRow};

use crate::tools::programs;

const SAMPLE_SECS: f32 = 1.0;
/// So many of the last frames are looked at.
pub const FRAMES: usize = 70;
/// A frame that takes longer is seen, on a display with 60 of them in a second.
pub const FRAME_MS: f32 = 1000.0 / 60.0;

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
    /// The last ones, while the card is open.
    recent: VecDeque<f32>,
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

    /// How long the last frame took to build.
    pub fn frame(&mut self, ms: f32) {
        self.frame_ms = ms;
        if self.open {
            self.recent.truncate(FRAMES - 1);
            self.recent.push_front(ms);
        }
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
        self.recent = VecDeque::new();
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

    /// What the card says below its graph.
    #[must_use]
    pub fn page(&self) -> Page {
        let row = |name: &str, says: String| Block::Row(PageRow::value(name, says));
        let mut page = Page::new("performance", "", "");
        page.blocks = vec![
            row("Last frame", milliseconds(self.frame_ms)),
            row("Slowest just now", milliseconds(self.recent.iter().copied().fold(self.frame_ms, f32::max))),
            row("Memory", self.sample.hex_bytes.map_or_else(|| "reading\u{2026}".to_owned(), megabytes)),
            row("Window opened in", self.window_ms.map_or_else(|| "not measured".to_owned(), |ms| format!("{ms:.0} ms"))),
        ];
        if !self.sample.helpers.is_empty() {
            page.blocks.push(Block::section("Memory of what Hex started"));
            page.blocks.extend(self.sample.helpers.iter().map(|(name, bytes)| row(name, megabytes(*bytes))));
        }
        page
    }
}

/// `0.2 ms`, `18 ms`.
fn milliseconds(ms: f32) -> String {
    if ms < 10.0 { format!("{ms:.1} ms") } else { format!("{ms:.0} ms") }
}

fn megabytes(bytes: u64) -> String {
    format!("{:.0} MB", bytes as f64 / (1024.0 * 1024.0))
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
    let mut command = horizon_tooling::process::hidden("tasklist");
    command.args(["/FO", "CSV", "/NH"]);
    // It ends with Hex. On a busy computer it takes seconds.
    let Some(said) = programs::ask(command, programs::VERSION_LIMIT) else {
        return Vec::new();
    };
    said.out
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
    let mut command = horizon_tooling::process::hidden("ps");
    command.args(["-o", "pid=,rss=", "-p", &list]);
    let Some(said) = programs::ask(command, programs::VERSION_LIMIT) else {
        return Vec::new();
    };
    said.out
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
        assert!(format!("{:?}", lightness.page()).contains("120 ms"));
    }

    #[test]
    fn the_slowest_frame_is_one_of_the_last_ones() {
        let mut lightness = Lightness::default();
        lightness.open();
        for ms in [0.2, 18.0, 5.5, 0.3] {
            lightness.frame(ms);
        }
        let said = format!("{:?}", lightness.page());
        assert!(said.contains("0.3 ms") && said.contains("18 ms"), "{said}");
        for _ in 0..FRAMES - 2 {
            lightness.frame(0.4);
        }
        let said = format!("{:?}", lightness.page());
        assert!(said.contains("5.5 ms") && !said.contains("18 ms"), "it was long ago: {said}");
        lightness.close();
        lightness.frame(0.4);
        assert_eq!(lightness.recent.capacity(), 0, "nothing is kept while nobody looks");
    }
}
