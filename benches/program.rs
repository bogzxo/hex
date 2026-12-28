//! What the real program does in a real window: how long it takes to start, and what it costs
//! when nobody touches it.
//!
//! `cargo bench --bench program -- [--runs 5] [--idle 15] [--exe other-hex-ide.exe] [folder] [file]`
//!
//! Each run is a process of its own with an empty user folder, so nothing of the user's is read
//! or written. The window opens on the desktop for the time of the run and closes by itself.

use std::fs;
use std::path::PathBuf;

#[path = "shared/started.rs"]
mod started;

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
        let one = started::start(&exe, &home, &open, idle);
        if run < 2 {
            let startup = one.lines.iter();
            for (at, line) in startup.filter(|(_, line)| line.contains("[Startup]")) {
                println!("  {:>7.0} ms  {line}", at * 1000.0);
            }
        }
        shown.extend(one.first_frame);
        for (at, line) in one
            .lines
            .iter()
            .filter(|(_, line)| line.contains("The event loop ran"))
        {
            println!("  {:>7.0} ms  {line}", at * 1000.0);
        }
        println!(
            "run {run}: first frame {:.0} ms, idle for {:.0} s: {:.2} % of a core, woken {} times, \
             {:.0} MB private, {:.0} MB in memory",
            one.first_frame.unwrap_or(f64::NAN),
            one.rested,
            one.processor,
            one.woken,
            one.private,
            one.working,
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
