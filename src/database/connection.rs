//! A database that is open, and the thread that asks it.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use rusqlite::config::DbConfig;
use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
use rusqlite::types::ValueRef;
use rusqlite::{Error, ErrorCode, OpenFlags};

use crate::answers;
use crate::words::size_of;

/// How many rows are read at once.
pub const PAGE: usize = 500;
/// How many characters of a text a cell has at the most.
const LONGEST: usize = 10_000;
/// After so many steps of SQLite it looks whether somebody stopped it, which is many times in a millisecond.
const STEPS: i32 = 1_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Table {
    pub name: String,
    pub is_view: bool,
}

/// Rows of a query as text, `NULL` for a value that isn't there.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Page {
    pub columns: Vec<String>,
    /// Whether each column has only numbers in these rows.
    pub numeric: Vec<bool>,
    pub rows: Vec<Vec<String>>,
    pub has_more: bool,
}

/// Why something didn't work, in the words of SQLite.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Trouble {
    pub says: String,
    /// The byte of the statement that it is about, if SQLite knows.
    pub at: Option<usize>,
    /// It would have worked if the connection allowed changes.
    pub wants_changes: bool,
}

/// A statement of a file that is to run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub sql: String,
    /// Where it begins in the file, in bytes.
    pub begins: usize,
}

/// What statements did that ran one after another.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Ran {
    /// The rows of the last statement that had any, and the statement.
    pub rows: Option<(String, Page)>,
    /// How many of them ran to their end.
    pub done: usize,
    /// How many rows were added, changed or removed.
    pub changed: u64,
    /// What was wrong with the one after those, with the byte of the file.
    pub wrong: Option<Trouble>,
    /// A `BEGIN` without its `COMMIT` or `ROLLBACK`.
    pub is_open: bool,
    pub took: Duration,
}

/// Which question is worked on, and up to which nobody wants an answer any more.
#[derive(Debug, Default)]
struct Turn {
    now: AtomicU64,
    stopped: AtomicU64,
}

impl Turn {
    fn is_stopped(&self) -> bool {
        self.now.load(Ordering::Acquire) <= self.stopped.load(Ordering::Acquire)
    }
}

pub struct Database {
    inner: rusqlite::Connection,
    allows_changes: bool,
}

impl Database {
    /// Opens a file that is there. Without `allows_changes` SQLite refuses to write to it or to any other file.
    pub fn open(path: &Path, allows_changes: bool) -> Result<Self, Trouble> {
        let access = if allows_changes { OpenFlags::SQLITE_OPEN_READ_WRITE } else { OpenFlags::SQLITE_OPEN_READ_ONLY };
        let mut inner = rusqlite::Connection::open_with_flags(path, access | OpenFlags::SQLITE_OPEN_NO_MUTEX).map_err(|wrong| trouble(&wrong))?;
        let sets = |inner: &rusqlite::Connection| {
            // The file may come from anybody: what its views and triggers call has to be harmless, and nobody writes into its schema.
            inner.set_db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true)?;
            inner.set_db_config(DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA, false)
        };
        sets(&inner).map_err(|wrong| trouble(&wrong))?;
        if !allows_changes {
            // VACUUM INTO and ATTACH write other files, also where this one is only read.
            let only_reads = |context: AuthContext<'_>| if matches!(context.action, AuthAction::Attach { .. }) { Authorization::Deny } else { Authorization::Allow };
            inner.authorizer(Some(only_reads)).map_err(|wrong| trouble(&wrong))?;
        }
        Ok(Self { inner, allows_changes })
    }

    /// Lets go of what runs as soon as `is_stopped` says so.
    pub fn stops_when(&mut self, is_stopped: impl FnMut() -> bool + Send + 'static) -> Result<(), Trouble> {
        self.inner.progress_handler(STEPS, Some(is_stopped)).map_err(|wrong| trouble(&wrong))
    }

    /// The tables and views by their names, without those that SQLite keeps for itself.
    pub fn tables(&self) -> Result<Vec<Table>, Trouble> {
        const TABLES: &str = "SELECT name, type FROM pragma_table_list WHERE schema = 'main' AND type <> 'shadow' AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\' ORDER BY type = 'view', name COLLATE NOCASE";
        let read = || {
            let mut statement = self.inner.prepare(TABLES)?;
            let rows = statement.query_map([], |row| Ok(Table { name: row.get(0)?, is_view: row.get::<_, String>(1)? == "view" }))?;
            rows.collect::<Result<_, Error>>()
        };
        read().map_err(|wrong| trouble(&wrong))
    }

    /// How a table was made, as it stands in the schema.
    pub fn schema_of(&self, table: &str) -> Result<String, Trouble> {
        let sql = "SELECT sql FROM sqlite_schema WHERE name = ?1 AND type IN ('table', 'view')";
        self.inner.query_row(sql, [table], |row| row.get::<_, Option<String>>(0)).map(Option::unwrap_or_default).map_err(|wrong| trouble(&wrong))
    }

    /// How many rows a table has, by its name in quotes.
    pub fn count(&self, table: &str) -> Result<u64, Trouble> {
        self.inner.query_row(&format!("SELECT count(*) FROM {table}"), [], |row| row.get::<_, i64>(0)).map(i64::unsigned_abs).map_err(|wrong| trouble(&wrong))
    }

    /// At the most `most` rows of a query, without the first `from`.
    pub fn rows(&self, sql: &str, from: usize, most: usize) -> Result<Page, Trouble> {
        let mut statement = self.inner.prepare(sql).map_err(|wrong| trouble(&wrong))?;
        if statement.parameter_count() > 0 {
            let name = statement.parameter_name(1).unwrap_or("?").to_owned();
            return Err(Trouble { says: format!("The statement has the parameter {name}. Write a value in its place to run it here."), at: sql.find(&name), wants_changes: false });
        }
        let columns: Vec<String> = statement.column_names().into_iter().map(str::to_owned).collect();
        let only_reads = statement.readonly();
        let mut kinds = vec![(false, true); columns.len()];
        let mut page = Page { columns, ..Page::default() };
        let mut rows = statement.raw_query();
        let mut at = 0;
        while let Some(row) = rows.next().map_err(|wrong| trouble(&wrong))? {
            at += 1;
            if at <= from {
                continue;
            }
            if page.rows.len() == most {
                page.has_more = true;
                if only_reads {
                    break;
                }
                // One that changes something, with RETURNING, has to come to its end.
                continue;
            }
            let mut cells = Vec::with_capacity(kinds.len());
            for (column, (is_known, is_numeric)) in kinds.iter_mut().enumerate() {
                let value = row.get_ref(column).map_err(|wrong| trouble(&wrong))?;
                if value != ValueRef::Null {
                    *is_known = true;
                    *is_numeric &= matches!(value, ValueRef::Integer(_) | ValueRef::Real(_));
                }
                cells.push(written(value));
            }
            page.rows.push(cells);
        }
        page.numeric = kinds.into_iter().map(|(is_known, is_numeric)| is_known && is_numeric).collect();
        Ok(page)
    }

    /// Runs statements one after another, up to the first that fails.
    pub fn run(&self, parts: &[Part]) -> Ran {
        let begun = Instant::now();
        let before = self.inner.total_changes();
        let mut ran = Ran::default();
        for part in parts {
            match self.rows(&part.sql, 0, PAGE) {
                Ok(page) if page.columns.is_empty() => {}
                Ok(page) => ran.rows = Some((part.sql.clone(), page)),
                Err(mut wrong) => {
                    wrong.at = Some(part.begins + wrong.at.unwrap_or(0));
                    ran.wrong = Some(wrong);
                    break;
                }
            }
            ran.done += 1;
        }
        ran.changed = self.inner.total_changes() - before;
        ran.is_open = !self.inner.is_autocommit();
        ran.took = begun.elapsed();
        ran
    }

    #[must_use]
    pub const fn allows_changes(&self) -> bool {
        self.allows_changes
    }
}

/// A value as a cell shows it. A text that says NULL stands in quotes, as it isn't what a missing value is.
fn written(value: ValueRef<'_>) -> String {
    match value {
        ValueRef::Null => "NULL".to_owned(),
        ValueRef::Integer(number) => number.to_string(),
        // With a point also where there is nothing behind it, as SQLite writes it.
        ValueRef::Real(number) => format!("{number:?}"),
        ValueRef::Text(b"NULL") => "'NULL'".to_owned(),
        ValueRef::Text(text) => {
            let text = String::from_utf8_lossy(text);
            match text.char_indices().nth(LONGEST) {
                Some((end, _)) => format!("{}\u{2026}", &text[..end]),
                None => text.into_owned(),
            }
        }
        ValueRef::Blob(bytes) => format!("BLOB, {}", size_of(bytes.len() as u64)),
    }
}

fn trouble(wrong: &Error) -> Trouble {
    let of = |code: ErrorCode| matches!(code, ErrorCode::ReadOnly | ErrorCode::AuthorizationForStatementDenied);
    let (says, at, wants_changes) = match wrong {
        Error::SqlInputError { error, msg, offset, .. } => (msg.clone(), usize::try_from(*offset).ok(), of(error.code)),
        Error::SqliteFailure(error, says) => (says.clone().unwrap_or_else(|| error.to_string()), None, of(error.code)),
        other => (other.to_string(), None, false),
    };
    let says = if wants_changes { "This connection only reads.".to_owned() } else { says };
    let mut letters = says.chars();
    let says = letters.next().map_or_else(String::new, |first| first.to_uppercase().chain(letters).collect());
    Trouble { says, at, wants_changes }
}

type Job = Box<dyn FnOnce(Result<&mut Database, Trouble>) + Send>;

/// A database with a thread of its own. The thread ends with this, and stops what it is doing.
#[derive(Debug)]
pub struct Connection {
    path: PathBuf,
    allows_changes: bool,
    jobs: Sender<(u64, bool, Job)>,
    turn: Arc<Turn>,
    asked: u64,
}

impl Connection {
    #[must_use]
    pub fn new(path: PathBuf) -> Self {
        let (jobs, received) = mpsc::channel::<(u64, bool, Job)>();
        let turn = Arc::new(Turn::default());
        let (theirs, file) = (Arc::clone(&turn), path.clone());
        std::thread::spawn(move || {
            let mut open: Option<Database> = None;
            for (number, allows_changes, job) in received {
                theirs.now.store(number, Ordering::Release);
                if theirs.is_stopped() {
                    continue;
                }
                if open.as_ref().is_some_and(|open| open.allows_changes() != allows_changes) {
                    open = None;
                }
                if open.is_none() {
                    let turn = Arc::clone(&theirs);
                    let opened = Database::open(&file, allows_changes).and_then(|mut database| database.stops_when(move || turn.is_stopped()).map(|()| database));
                    match opened {
                        Ok(database) => open = Some(database),
                        Err(wrong) => {
                            job(Err(wrong));
                            continue;
                        }
                    }
                }
                if let Some(open) = &mut open {
                    job(Ok(open));
                }
            }
        });
        Self { path, allows_changes: false, jobs, turn, asked: 0 }
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    #[must_use]
    pub const fn allows_changes(&self) -> bool {
        self.allows_changes
    }

    /// Whether what is asked from now on may change the file. The file is opened anew for it, so a transaction that is open ends
    /// without its changes.
    pub fn allow_changes(&mut self, allowed: bool) {
        self.allows_changes = allowed;
    }

    /// Asks after everything that was asked before. The window is woken for the answer. If it is stopped there is none.
    pub fn ask<T: Send + 'static>(&mut self, work: impl FnOnce(&mut Database) -> Result<T, Trouble> + Send + 'static) -> Receiver<Result<T, Trouble>> {
        let (tell, answer) = answers::channel();
        self.asked += 1;
        let turn = Arc::clone(&self.turn);
        let job: Job = Box::new(move |database| {
            let said = database.and_then(work);
            if !turn.is_stopped() {
                let _ = tell.send(said);
            }
        });
        // Without its thread there is no answer, and the end of the channel says so.
        let _ = self.jobs.send((self.asked, self.allows_changes, job));
        answer
    }

    /// Stops what was asked so far.
    pub fn stop(&self) {
        self.turn.stopped.store(self.asked, Ordering::Release);
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::quoted;

    fn part(sql: &str) -> Vec<Part> {
        super::super::statements::split(sql).into_iter().map(|one| Part { sql: sql[one.at.clone()].to_owned(), begins: one.at.start }).collect()
    }

    /// A shop with 1200 items, and the folder that it is in.
    fn shop() -> (tempfile::TempDir, PathBuf) {
        let folder = tempfile::tempdir().expect("a folder");
        let path = folder.path().join("shop.db");
        std::fs::write(&path, "").expect("an empty file");
        let made = Database::open(&path, true).expect("a database").run(&part(
            "CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT, price REAL, photo BLOB);
             WITH RECURSIVE n(i) AS (VALUES (1) UNION ALL SELECT i + 1 FROM n WHERE i < 1200) INSERT INTO items SELECT i, 'item ' || i, i / 2.0, NULL FROM n;
             UPDATE items SET name = 'NULL', photo = x'0102' WHERE id = 2;
             CREATE VIEW cheap AS SELECT * FROM items WHERE price < 10;
             CREATE VIRTUAL TABLE words USING fts5(word);",
        ));
        assert_eq!((made.wrong, made.done), (None, 5));
        (folder, path)
    }

    #[test]
    fn a_file_says_what_is_in_it() {
        let (folder, path) = shop();
        assert!(super::super::is_database(&path));
        let other = folder.path().join("thumbs.db");
        std::fs::write(&other, "something else").expect("a file");
        assert!(!super::super::is_database(&other) && !super::super::is_database(&folder.path().join("gone.db")));

        let shop = Database::open(&path, false).expect("a database");
        let tables: Vec<(String, bool)> = shop.tables().expect("tables").into_iter().map(|table| (table.name, table.is_view)).collect();
        assert_eq!(tables, [("items".to_owned(), false), ("words".to_owned(), false), ("cheap".to_owned(), true)]);
        assert_eq!(shop.count(&quoted("items")).expect("a number"), 1200);
        assert!(shop.schema_of("items").expect("a schema").starts_with("CREATE TABLE items"));

        let first = shop.rows("SELECT * FROM items", 0, PAGE).expect("rows");
        assert_eq!((first.columns.join(" "), first.rows.len(), first.has_more), ("id name price photo".to_owned(), 500, true));
        assert_eq!(first.numeric, [true, false, true, false]);
        assert_eq!(first.rows[0], ["1", "item 1", "0.5", "NULL"]);
        assert_eq!(first.rows[1], ["2", "'NULL'", "1.0", "BLOB, 2 B"]);
        let last = shop.rows("SELECT * FROM items", 1000, PAGE).expect("rows");
        assert_eq!((last.rows.len(), last.has_more, last.rows[0][0].as_str()), (200, false, "1001"));
    }

    #[test]
    fn nothing_is_written_until_changes_are_allowed() {
        let (folder, path) = shop();
        let before = std::fs::read(&path).expect("the file");
        let (other, copy) = (folder.path().join("other.db"), folder.path().join("copy.db"));
        std::fs::write(&other, "").expect("an empty file");
        let shop = Database::open(&path, false).expect("a database");
        let writes = [
            "DELETE FROM items;".to_owned(),
            "PRAGMA query_only = OFF; DROP TABLE items;".to_owned(),
            format!("ATTACH '{}' AS other;", other.display()),
            format!("VACUUM INTO '{}';", copy.display()),
        ];
        for sql in &writes {
            let wrong = shop.run(&part(sql)).wrong.unwrap_or_else(|| panic!("{sql} ran"));
            assert!(wrong.wants_changes, "{sql}: {wrong:?}");
        }
        drop(shop);
        assert_eq!(std::fs::read(&path).expect("the file"), before);
        assert!(!copy.exists() && std::fs::read(&other).expect("the file").is_empty());
        let shop = Database::open(&path, true).expect("a database");
        let ran = shop.run(&part("DELETE FROM items WHERE id > 1000; UPDATE items SET price = 1 WHERE id = 1 RETURNING id; BEGIN;"));
        assert_eq!((ran.changed, ran.done, ran.is_open, ran.rows.map(|(_, page)| page.rows)), (201, 3, true, Some(vec![vec!["1".to_owned()]])));
    }

    #[test]
    fn an_error_says_where_it_is_in_the_file() {
        let (_folder, path) = shop();
        let shop = Database::open(&path, false).expect("a database");
        let sql = "SELECT 1;\nSELECT price FORM items;\nSELECT 2;";
        let ran = shop.run(&part(sql));
        let wrong = ran.wrong.expect("an error");
        assert_eq!((ran.done, wrong.at), (1, sql.find("items")), "{wrong:?}");
        assert!(wrong.says.starts_with("Near \"items\""), "{wrong:?}");
        let wrong = shop.run(&part("SELECT * FROM items WHERE id = :id")).wrong.expect("an error");
        assert!(wrong.says.contains(":id") && wrong.at == Some(31), "{wrong:?}");
    }

    #[test]
    fn what_takes_long_can_be_stopped() {
        let (_folder, path) = shop();
        let mut shop = Connection::new(path);
        let endless = shop.ask(|shop| shop.rows("WITH RECURSIVE n(i) AS (VALUES (1) UNION ALL SELECT i + 1 FROM n) SELECT count(*) FROM n", 0, 1));
        let waits = shop.ask(|shop| shop.tables());
        std::thread::sleep(Duration::from_millis(50));
        shop.stop();
        let begun = Instant::now();
        let after = shop.ask(|shop| shop.count("items")).recv().expect("an answer");
        assert_eq!(after, Ok(1200));
        assert!(begun.elapsed() < Duration::from_secs(5) && endless.recv().is_err() && waits.recv().is_err());
        assert!(shop.ask(|shop| Ok(shop.run(&part("DELETE FROM items")))).recv().expect("an answer").expect("a database").wrong.is_some());
        shop.allow_changes(true);
        assert_eq!(shop.ask(|shop| Ok(shop.run(&part("DELETE FROM items")))).recv().expect("an answer").expect("a database").changed, 1200);
    }
}
