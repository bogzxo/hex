//! Databases: what is in a SQLite file, and what the statements of a `.sql` file say.
//!
//! A database is only read until somebody allows changes, and SQLite keeps to that itself: the file is opened for reading, so
//! nothing here guesses from the text of a statement what it will do. Each connection has a thread of its own, and whatever runs in
//! it can be stopped.

mod connection;
pub mod statements;

use std::io::Read;
use std::path::{Path, PathBuf};

pub use connection::{Connection, Database, PAGE, Page, Part, Ran, Table, Trouble};

/// The first bytes of each file of SQLite.
const SIGN: &[u8; 16] = b"SQLite format 3\0";
/// How such files are usually called.
pub const ENDINGS: [&str; 4] = ["db", "sqlite", "sqlite3", "db3"];

/// Whether the name of a file says that it is a database.
#[must_use]
pub fn is_named_like_one(path: &Path) -> bool {
    path.extension().is_some_and(|ending| ENDINGS.iter().any(|known| ending.eq_ignore_ascii_case(known)))
}

/// Whether a file is a database of SQLite. An empty file is one too, if it is named like one, as SQLite begins with that.
#[must_use]
pub fn is_database(path: &Path) -> bool {
    if !is_named_like_one(path) {
        return false;
    }
    let Ok(mut file) = std::fs::File::open(path) else { return false };
    let mut read = Vec::new();
    file.by_ref().take(SIGN.len() as u64).read_to_end(&mut read).is_ok() && (read.is_empty() || read == SIGN)
}

/// How deep a database is looked for in a folder, in how many folders, and how many are found at the most.
const REACH: (usize, usize, usize) = (8, 5_000, 50);
/// Folders with what programs have made or fetched.
const MADE: [&str; 9] = ["node_modules", "target", "bin", "obj", "build", "dist", "venv", "__pycache__", "vendor"];

/// The databases in some folders, the nearest first. Those that Git ignores count too, as databases often are.
#[must_use]
pub fn found_in(folders: &[PathBuf]) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut level = folders.to_vec();
    let mut left = REACH.1;
    for _ in 0..REACH.0 {
        let mut below = Vec::new();
        for folder in level {
            left = left.saturating_sub(1);
            let Some(entries) = std::fs::read_dir(&folder).ok().filter(|_| left > 0) else { continue };
            for entry in entries.flatten() {
                let (name, Ok(kind)) = (entry.file_name(), entry.file_type()) else { continue };
                let name = name.to_string_lossy();
                if kind.is_dir() && !name.starts_with('.') && !MADE.contains(&name.as_ref()) {
                    below.push(entry.path());
                } else if kind.is_file() && is_database(&entry.path()) {
                    found.push(entry.path());
                }
            }
        }
        level = below;
    }
    found.dedup();
    found.truncate(REACH.2);
    found
}

/// A name as a statement takes it, whatever is in it.
#[must_use]
pub fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}
