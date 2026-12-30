//! Databases: what is in a SQLite file or on a server of PostgreSQL, and what the statements of a `.sql` file say.
//!
//! A database is only read until somebody allows changes, and the database keeps to that itself: a file is opened for reading, and on
//! a server each statement runs in a transaction that only reads. Each connection has a thread of its own, and whatever runs in it can
//! be stopped. A server is only called after somebody chose it.

pub mod address;
mod connection;
mod found;
pub mod guards;
pub mod names;
pub mod passwords;
mod postgres;
mod sqlite;
pub mod statements;

use std::io::Read;
use std::path::Path;

pub use address::{Place, Secret, Server, Tls};
pub use connection::{About, Connection, Database, Field, PAGE, Page, Part, Ran, Refused, Table, Trouble};
pub use found::{Found, Named, found_in};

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

/// A name as a statement takes it, whatever is in it.
#[must_use]
pub fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}
