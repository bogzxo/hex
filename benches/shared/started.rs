//! The real program in a window of its own: how long it takes to start, and what it costs when
//! nobody touches it. For `program.rs`, and for the table of `speed.rs`.

use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Settling after the start is not idling: files are indexed, tools are looked for.
const SETTLE: f64 = 6.0;

struct Cost {
    processor: f64,
    private: f64,
    working: f64,
}

/// Processor seconds used so far, and the memory in MB.
fn cost(child: &Child) -> Cost {
    let id = child.id();
    #[cfg(windows)]
    let (program, args) = (
        "powershell",
        vec![
            "-NoProfile".to_owned(),
            "-Command".to_owned(),
            format!(
                "$p = Get-Process -Id {id}; \
                 [Console]::Write(\"$($p.TotalProcessorTime.Ticks) $($p.PrivateMemorySize64) $($p.WorkingSet64)\")"
            ),
        ],
    );
    #[cfg(not(windows))]
    let (program, args) = (
        "ps",
        ["-o", "cputime=,rss=,rss=", "-p", &id.to_string()]
            .map(str::to_owned)
            .to_vec(),
    );
    let said = Command::new(program)
        .args(args)
        .output()
        .expect("the process list");
    let said = String::from_utf8_lossy(&said.stdout).into_owned();
    let numbers: Vec<f64> = said
        .split_whitespace()
        // `ps` writes minutes and seconds, with hours before them after an hour.
        .filter_map(|n| {
            n.split(':').try_fold(0.0, |all, part| {
                Some(all * 60.0 + part.parse::<f64>().ok()?)
            })
        })
        .collect();
    let at = |i: usize| numbers.get(i).copied().unwrap_or(f64::NAN);
    let (ticks, bytes) = if cfg!(windows) {
        (1e7, 1_048_576.0)
    } else {
        (1.0, 1024.0)
    };
    Cost {
        processor: at(0) / ticks,
        private: at(1) / bytes,
        working: at(2) / bytes,
    }
}

/// Passes on each line with the seconds since the start.
fn follow(
    output: impl Read + Send + 'static,
    began: Instant,
    tx: mpsc::Sender<(f64, String)>,
) -> JoinHandle<()> {
    std::thread::spawn(move || {
        for line in BufReader::new(output).lines().map_while(Result::ok) {
            let _ = tx.send((began.elapsed().as_secs_f64(), line));
        }
    })
}

/// One start of the program and its time at rest.
#[allow(dead_code)]
pub struct Started {
    /// From starting the process until the window shows a frame, in ms.
    pub first_frame: Option<f64>,
    /// How long it rested, in seconds.
    pub rested: f64,
    /// Of a core, in percent, while it rested.
    pub processor: f64,
    /// Frames drawn while it rested.
    pub woken: usize,
    /// Memory at the end, in MB.
    pub private: f64,
    pub working: f64,
    /// What it wrote, with the seconds since the start.
    pub lines: Vec<(f64, String)>,
}

/// Starts `exe` with `open` as it is started from a command line, lets it rest and ends it. Nothing
/// of the user's is read or written: `home` is its whole world.
pub fn start(exe: &Path, home: &Path, open: &[String], idle: f64) -> Started {
    fs::create_dir_all(home.join("local")).expect("a folder");
    let began = Instant::now();
    let mut child = Command::new(exe)
        .args(["--window", "--size", "1280x800", "--no-ai"])
        .args(open)
        .env("HEX_RUST_DATA_DIR", home.join("data"))
        .env("LOCALAPPDATA", home.join("local"))
        // Where macOS and Linux keep the window's place, which has no variable of its own.
        .env(
            if cfg!(windows) {
                "HEX_BENCH_HOME"
            } else {
                "HOME"
            },
            home,
        )
        .env("HORIZON_LOG_STARTUP", "1")
        // Somebody may be working at this computer.
        .env("HORIZON_WINDOW", "background")
        // Every frame drawn after a rest says so.
        .env("HORIZON_LOG_LOOPS", "0.1")
        .stderr(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("the program");
    let (tx, rx) = mpsc::channel();
    // The log is on one of them and the loop statistics on the other.
    let readers = [
        follow(child.stdout.take().expect("its output"), began, tx.clone()),
        follow(child.stderr.take().expect("its errors"), began, tx),
    ];

    std::thread::sleep(Duration::from_secs_f64(SETTLE));
    let before = cost(&child);
    let from = began.elapsed().as_secs_f64();
    std::thread::sleep(Duration::from_secs_f64(idle));
    let to = began.elapsed().as_secs_f64();
    let after = cost(&child);
    // A sleeping program doesn't count its idle time, so a time to quit would come late.
    child.kill().expect("its end");
    child.wait().expect("its end");
    for reader in readers {
        let _ = reader.join();
    }

    let lines: Vec<(f64, String)> = rx.into_iter().collect();
    // A program from before the window was shown late ends its start with the frame.
    let ended = |step: &str| lines.iter().find(|(_, line)| line.contains(step));
    let first = ended("window shown").or_else(|| ended("first submitted frame"));
    Started {
        first_frame: first.map(|(at, _)| at * 1000.0),
        rested: to - from,
        processor: (after.processor - before.processor) / (to - from) * 100.0,
        woken: lines
            .iter()
            .filter(|(at, line)| *at > from && *at < to && line.contains("Render at"))
            .count(),
        private: after.private,
        working: after.working,
        lines,
    }
}
