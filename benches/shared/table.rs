//! `cargo bench --bench speed -- --table`: how fast Hex is, in one table that can be put beside
//! that of another computer or of the last round.

use std::collections::HashSet;
use std::path::Path;
use std::process::Command;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread::JoinHandle;
use std::time::Duration;

use super::{Report, started};

/// A screen with 120 Hz shows a picture every 8.3 ms.
const FRAME_AIM: f64 = 8.0;
const STARTS: usize = 5;
const REST: f64 = 5.0;
/// Looking costs a little itself.
const EVERY: Duration = Duration::from_secs(5);

/// What makes the numbers worthless when it runs at the same time.
const BUSY: [&str; 5] = [
    "rustc",
    "horizon-player",
    "hidl-bench",
    "clippy-driver",
    "link",
];

enum Kind {
    /// Every frame counts, or the longest of an opening.
    Frame,
    /// Time until something is there, while the frames go on.
    Wait,
}
use Kind::{Frame, Wait};

/// What the table says, and the row of the report it comes from.
const ROWS: &[(&str, &str, Kind)] = &[
    ("Start, process to first frame", "program/start", Wait),
    ("Open 120,000 files, tree there", "folder/big · tree", Wait),
    (
        "Open 120,000 files, all found",
        "folder/big · files found",
        Wait,
    ),
    (
        "Open 120,000 files, longest frame",
        "folder/big · longest frame",
        Frame,
    ),
    (
        "Open 100,000 lines, longest frame",
        "open/long · longest frame",
        Frame,
    ),
    ("Jump to the end of 100,000 lines", "jump/long", Frame),
    ("Type in 100,000 lines", "type/long", Frame),
    ("Type in 10,000 lines", "type/middle", Frame),
    ("Open 100 MB, there", "open/huge · shown", Wait),
    ("Open 100 MB, longest frame", "open/huge · longest frame", Frame),
    ("Type in 100 MB", "type/huge", Frame),
    ("Undo in 100,000 lines", "undo/long", Frame),
    ("Scroll 100,000 lines", "scroll/long", Frame),
    (
        "Open 300 lines, longest frame",
        "open/short · longest frame",
        Frame,
    ),
    ("Type in 300 lines", "type/short", Frame),
    (
        "Type with the suggestions open",
        "type/short with suggestions",
        Frame,
    ),
    ("Scroll 300 lines", "scroll/short", Frame),
    (
        "Suggestions after a dot, 3,200 lines",
        "suggest/hidl · dot to list",
        Wait,
    ),
    (
        "First script of a game of 500, its colours",
        "first/big · colours",
        Wait,
    ),
    (
        "First script of a game of 500, suggestions",
        "first/big · suggestions",
        Wait,
    ),
    (
        "First script of a game of 500, Go to Definition",
        "first/big · definition",
        Wait,
    ),
    (
        "Letter in a game of 3,000 scripts, error put right",
        "letter/game · put right",
        Wait,
    ),
    (
        "Letter in a game of 3,000 scripts, new error (rests 300)",
        "letter/game · a new error",
        Wait,
    ),
    (
        "Letter in a game of 3,000 scripts, longest frame",
        "letter/game · longest frame",
        Frame,
    ),
    (
        "The same with a thread function, error put right",
        "letter/threads · put right",
        Wait,
    ),
    (
        "The same with a thread function, new error (rests 300)",
        "letter/threads · a new error",
        Wait,
    ),
    (
        "The same with a thread function, longest frame",
        "letter/threads · longest frame",
        Frame,
    ),
    (
        "Go to File in 120,000, key to rows",
        "files/big · key to rows",
        Wait,
    ),
    (
        "Go to Symbol in 120,000, first rows",
        "symbols/big · first rows",
        Wait,
    ),
    (
        "Search 108,000 files, all read",
        "search/big · all read",
        Wait,
    ),
    (
        "Search 108,000 files, longest frame",
        "search/big · all read, longest frame",
        Frame,
    ),
    ("Memory at rest, MB", "program/memory", Wait),
    ("Processor at rest, % of a core", "program/processor", Wait),
    ("Frames drawn at rest, a second", "program/woken", Wait),
];

/// Whether something the table shows comes from this row or from what is measured with it.
pub fn wanted() -> Vec<String> {
    let rows = ROWS.iter().map(|(_, row, _)| *row);
    rows.map(|row| row.split(" · ").next().unwrap_or(row).to_owned())
        .collect()
}

/// Starts the real program and takes its times and its memory.
pub fn program(report: &mut Report, exe: &Path, folder: &Path, file: &Path) {
    let home = std::env::temp_dir().join(format!("hex-table-{}", std::process::id()));
    let open = [folder, file].map(|path| path.display().to_string());
    // A system that looks at a new program before its first start does it here.
    let _ = started::start(exe, &home, &open, 0.0);
    for _ in 0..STARTS {
        let one = started::start(exe, &home, &open, REST);
        report.add("program/start", one.first_frame);
        report.add("program/memory", [one.private]);
        report.add("program/processor", [one.processor]);
        report.add("program/woken", [one.woken as f64 / one.rested]);
    }
    let _ = std::fs::remove_dir_all(&home);
}

/// Looks for the programs of [`BUSY`] while the numbers are taken.
pub struct Watch {
    done: mpsc::Sender<()>,
    thread: JoinHandle<Vec<&'static str>>,
}

impl Watch {
    pub fn start() -> Self {
        let (done, wait) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            let mut seen = Vec::new();
            loop {
                for name in busy() {
                    if !seen.contains(&name) {
                        seen.push(name);
                    }
                }
                if wait.recv_timeout(EVERY) != Err(RecvTimeoutError::Timeout) {
                    return seen;
                }
            }
        });
        Self { done, thread }
    }

    /// Those that were seen.
    pub fn end(self) -> Vec<&'static str> {
        let _ = self.done.send(());
        self.thread.join().unwrap_or_default()
    }
}

fn busy() -> Vec<&'static str> {
    let (program, args): (_, &[&str]) = if cfg!(windows) {
        ("tasklist", &["/NH", "/FO", "CSV"])
    } else {
        ("ps", &["-axo", "comm="])
    };
    let said = Command::new(program).args(args).output();
    let said = said.map(|said| String::from_utf8_lossy(&said.stdout).to_lowercase());
    let said = said.unwrap_or_default();
    let running: HashSet<_> = said
        .lines()
        // One in quotes, with more behind it, or a whole path.
        .filter_map(|line| line.trim().trim_start_matches('"').split('"').next())
        .filter_map(|program| Path::new(program).file_name()?.to_str())
        .map(|name| name.trim_end_matches(".exe"))
        .collect();
    BUSY.into_iter()
        .filter(|name| running.contains(name))
        .collect()
}

pub fn print(report: &Report, card: Option<&str>, meanwhile: &[&str]) {
    println!(
        "\nHex {} on {} {}, {} cores, {}, {} build",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH,
        std::thread::available_parallelism().map_or(0, usize::from),
        card.unwrap_or("no graphics card"),
        if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        },
    );
    if !meanwhile.is_empty() {
        println!(
            "NOT TO BE COMPARED: {} ran at the same time",
            meanwhile.join(", ")
        );
    }
    println!(
        "\n| ms, frames aim at {FRAME_AIM:.0} | n | middle | worst 1 % | worst | |\n|---|---|---|---|---|---|"
    );
    for (title, name, kind) in ROWS {
        let Some(mut samples) = report.samples(name).filter(|samples| !samples.is_empty()) else {
            println!("| {title} | 0 | | | | not measured |");
            continue;
        };
        samples.sort_by(f64::total_cmp);
        let at = |q: f64| samples[((samples.len() - 1) as f64 * q).round() as usize];
        let number = |n: f64| format!("{n:.*}", if n < 100.0 { 1 } else { 0 });
        // Of a few there is no hundredth.
        let enough = samples.len() >= 100;
        let worst = at(1.0);
        let slow = if enough { at(0.99) } else { worst };
        println!(
            "| {title} | {} | {} | {} | {} | {} |",
            samples.len(),
            number(at(0.5)),
            if enough { number(slow) } else { String::new() },
            number(worst),
            if matches!(kind, Frame) && slow > FRAME_AIM {
                "too slow"
            } else {
                ""
            },
        );
    }
}
