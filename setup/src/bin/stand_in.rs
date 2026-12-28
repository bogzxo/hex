//! Stands for every program of a release in the tests. What is written behind its own bytes says which one and which version it is.

use std::io::{Read, Write};
use std::path::PathBuf;
use std::time::Duration;

fn main() {
    let own = std::env::current_exe().unwrap();
    let mut bytes = Vec::new();
    std::fs::File::open(&own).unwrap().read_to_end(&mut bytes).unwrap();
    let mark = b"|stand-in|";
    let at = bytes.windows(mark.len()).rposition(|part| part == mark).map_or(bytes.len(), |at| at + mark.len());
    let name = String::from_utf8_lossy(&bytes[at..]).trim_matches('|').to_owned();
    let arguments: Vec<_> = std::env::args().skip(1).collect();
    println!("{name} {}", arguments.join(" "));
    // For a test that hasn't started it itself.
    if let Some(home) = std::env::var_os(hexrs_setup::testing::HOME) {
        let mut started = std::fs::File::options().append(true).create(true).open(PathBuf::from(home).join("started.txt")).unwrap();
        started.write_all(format!("{name} {}\n", arguments.join(" ")).as_bytes()).unwrap();
    }
    if let Some(earlier) = std::env::var_os(hexrs_setup::earlier::FOLDER) {
        println!("earlier {}", PathBuf::from(earlier).display());
    }
    if let Some(folder) = std::env::var_os("HEX_RUST_DATA_DIR") {
        println!("settings {}", PathBuf::from(folder).display());
    }
    std::io::stdout().flush().unwrap();
    for argument in &arguments {
        match argument.split_once('=') {
            // Runs until this file is gone.
            Some(("--stay", path)) => {
                while std::path::Path::new(path).exists() {
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
            Some(("--exit", code)) => std::process::exit(code.parse().unwrap()),
            // Has run for long enough.
            None if argument == "--runs-well" => {
                let home = hexrs_setup::state::Home::new(hexrs_setup::start::root_of(&own).unwrap()).unwrap();
                let trust = hexrs_setup::list::Trust::of_the_test(&std::env::var(hexrs_setup::testing::KEY).unwrap());
                hexrs_setup::start::runs_well(&home, &trust).unwrap();
            }
            _ => {}
        }
    }
}
