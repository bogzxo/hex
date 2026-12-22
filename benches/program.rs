//! What the real program does in a real window: how long it takes to start, and what it costs
//! when nobody touches it.
//!
//! `cargo bench --bench program -- [--runs 5] [--idle 15] [--exe other-hex-ide.exe] [folder] [file]`
//!
//! Each run is a process of its own with an empty user folder, so nothing of the user's is read
//! or written. The window opens on the desktop for the time of the run and closes by itself.

use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::path::PathBuf;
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
            n.split(':')
                .try_fold(0.0, |all, part| Some(all * 60.0 + part.parse::<f64>().ok()?))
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

fn main() {
    let (mut runs, mut idle, mut open) = (5usize, 15.0_f64, Vec::<String>::new());
    let mut exe = PathBuf::from(env!("CARGO_BIN_EXE_hex-ide"));
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut number = || {
            args.next()
                .and_then(|n| n.parse::<f64>().ok())
                .expect("a number")
        };
        match arg.as_str() {
            "--runs" => runs = number() as usize,
            "--idle" => idle = number(),
            "--exe" => exe = PathBuf::from(args.next().expect("a program")),
            "--bench" => {}
            path => open.push(path.to_owned()),
        }
    }

    let home = std::env::temp_dir().join(format!("hex-program-{}", std::process::id()));
    let mut shown: Vec<f64> = Vec::new();
    for run in 0..runs {
        // The first run finds an empty folder, later ones what the run before left.
        fs::create_dir_all(home.join("local")).expect("a folder");
        let began = Instant::now();
        let mut child = Command::new(&exe)
            .args(["--window", "--size", "1280x800", "--no-ai"])
            .args(&open)
            .env("HEX_RUST_DATA_DIR", home.join("data"))
            .env("LOCALAPPDATA", home.join("local"))
            // Where macOS and Linux keep the window's place, which has no variable of its own.
            .env(if cfg!(windows) { "HEX_BENCH_HOME" } else { "HOME" }, &home)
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
        if run < 2 {
            for (at, line) in lines.iter().filter(|(_, line)| line.contains("[Startup]")) {
                println!("  {:>7.0} ms  {line}", at * 1000.0);
            }
        }
        // A program from before the window was shown late ends its start with the frame.
        let ended = |step: &str| lines.iter().find(|(_, line)| line.contains(step));
        if let Some((at, _)) = ended("window shown").or_else(|| ended("first submitted frame")) {
            shown.push(at * 1000.0);
        }
        let woken = lines
            .iter()
            .filter(|(at, line)| *at > from && *at < to && line.contains("Render at"))
            .count();
        for (at, line) in lines.iter().filter(|(_, line)| line.contains("No rest")) {
            println!("  {:>7.0} ms  {line}", at * 1000.0);
        }
        println!(
            "run {run}: first frame {:.0} ms, idle for {:.0} s: {:.2} % of a core, woken {woken} times, \
             {:.0} MB private, {:.0} MB in memory",
            shown.last().copied().unwrap_or(f64::NAN),
            to - from,
            (after.processor - before.processor) / (to - from) * 100.0,
            after.private,
            after.working,
        );
    }
    shown.sort_by(f64::total_cmp);
    if !shown.is_empty() {
        println!(
            "first frame after the process began: best {:.0} ms, middle {:.0} ms, worst {:.0} ms",
            shown[0],
            shown[shown.len() / 2],
            shown[shown.len() - 1]
        );
    }
    let _ = fs::remove_dir_all(&home);
}
