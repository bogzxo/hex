//! A database that is open, and the thread that asks it.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

pub use horizon_ui::lists::ResultPage as Page;

use super::address::{Place, Secret};
use super::postgres::Postgres;
use super::quoted;
use super::sqlite::Sqlite;
use crate::answers;

/// How many rows are read at once.
pub const PAGE: usize = 500;
/// How many characters of a text a cell has at the most.
const LONGEST: usize = 10_000;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Table {
    /// Empty in a file.
    pub schema: String,
    pub name: String,
    pub is_view: bool,
    /// How many rows it has by the last count of the server, which can be old.
    pub about: Option<u64>,
    /// The columns of its primary key, on a server. Without an order its rows would come in another one with each page.
    pub key: Vec<String>,
}

impl Table {
    #[must_use]
    pub fn is_same(&self, other: &Self) -> bool {
        self.schema == other.schema && self.name == other.name
    }

    /// Its name as a statement takes it.
    #[must_use]
    pub fn quoted(&self) -> String {
        if self.schema.is_empty() { quoted(&self.name) } else { format!("{}.{}", quoted(&self.schema), quoted(&self.name)) }
    }

    /// Its name for people. The schema that everything is in unless somebody says otherwise isn't said.
    #[must_use]
    pub fn called(&self) -> String {
        if self.schema.is_empty() || self.schema == "public" { self.name.clone() } else { format!("{}.{}", self.schema, self.name) }
    }

    /// The query for its rows, in the order of a column if somebody chose one.
    #[must_use]
    pub fn query(&self, order: Option<&str>) -> String {
        let key = || (!self.key.is_empty()).then(|| format!(" ORDER BY {}", self.key.iter().map(|name| quoted(name)).collect::<Vec<_>>().join(", ")));
        format!("SELECT * FROM {}{}", self.quoted(), order.map(str::to_owned).or_else(key).unwrap_or_default())
    }
}

/// A column of a table.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Field {
    pub schema: String,
    pub table: String,
    pub name: String,
    /// Its type, as the database calls it.
    pub kind: String,
    pub is_key: bool,
    /// The table and the column that it leads to, or nothing.
    pub leads_to: String,
}

impl Field {
    /// What it is, in a few words.
    #[must_use]
    pub fn about(&self) -> String {
        let key = if self.is_key { "primary key" } else { "" };
        [self.kind.as_str(), key, self.leads_to.as_str()].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(", ")
    }
}

/// Why a server didn't let Hex in, for what can be done about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// The password is missing or wrong.
    Password,
    /// Nobody vouches for its certificate.
    Certificate,
    /// It can't encrypt.
    Encryption,
}

/// Why something didn't work, in the words of the database.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Trouble {
    pub says: String,
    /// The byte of the statement that it is about, if the database knows.
    pub at: Option<usize>,
    /// It would have worked if the connection allowed changes.
    pub wants_changes: bool,
    pub refused: Option<Refused>,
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

/// What a server is, once it has answered.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct About {
    /// The program with its version.
    pub program: String,
    /// The user may do things on the server that a transaction that only reads doesn't stop, such as reading its files.
    pub is_mighty: bool,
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

pub enum Database {
    File(Sqlite),
    Server(Box<Postgres>),
}

/// The same question to either of them.
macro_rules! asks {
    ($self:ident, $open:ident => $what:expr) => {
        match $self {
            Self::File($open) => $what,
            Self::Server($open) => $what,
        }
    };
}

impl Database {
    /// Opens a database that is there. Without `allows_changes` the database itself refuses to write. What runs is let go of as soon
    /// as `is_stopped` says so.
    pub fn open(place: &Place, password: Option<&Secret>, allows_changes: bool, is_stopped: impl FnMut() -> bool + Send + 'static) -> Result<Self, Trouble> {
        match place {
            Place::File(path) => {
                let mut file = Sqlite::open(path, allows_changes)?;
                file.stops_when(is_stopped)?;
                Ok(Self::File(file))
            }
            Place::Server(server) => Postgres::open(server, password, allows_changes, is_stopped).map(|server| Self::Server(Box::new(server))),
        }
    }

    #[must_use]
    pub fn about(&self) -> About {
        match self {
            Self::File(_) => About { program: "SQLite".to_owned(), is_mighty: false },
            Self::Server(server) => server.about(),
        }
    }

    /// The tables and views in the order in which they are shown, without those that the database keeps for itself.
    pub fn tables(&mut self) -> Result<Vec<Table>, Trouble> {
        asks!(self, open => open.tables())
    }

    pub fn fields(&mut self) -> Result<Vec<Field>, Trouble> {
        asks!(self, open => open.fields())
    }

    /// How many rows a table has, by its name in quotes.
    pub fn count(&mut self, table: &str) -> Result<u64, Trouble> {
        asks!(self, open => open.count(table))
    }

    /// At the most `most` rows of a query, without the first `from`.
    pub fn rows(&mut self, sql: &str, from: usize, most: usize) -> Result<Page, Trouble> {
        asks!(self, open => open.rows(sql, from, most))
    }

    fn changed(&self) -> u64 {
        asks!(self, open => open.changed())
    }

    fn is_open(&self) -> bool {
        asks!(self, open => open.is_open())
    }

    #[must_use]
    pub fn allows_changes(&self) -> bool {
        asks!(self, open => open.allows_changes())
    }

    /// Whether nothing more can be asked, as a server is gone.
    fn is_over(&self) -> bool {
        matches!(self, Self::Server(server) if server.is_over())
    }

    /// Runs statements one after another, up to the first that fails.
    pub fn run(&mut self, parts: &[Part]) -> Ran {
        let begun = Instant::now();
        let before = self.changed();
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
        ran.changed = self.changed() - before;
        ran.is_open = self.is_open();
        ran.took = begun.elapsed();
        ran
    }
}

/// A text as a cell shows it. One that says NULL stands in quotes, as it isn't what a missing value is.
pub(super) fn shown(text: &str) -> String {
    if text == "NULL" {
        return "'NULL'".to_owned();
    }
    match text.char_indices().nth(LONGEST) {
        Some((end, _)) => format!("{}\u{2026}", &text[..end]),
        None => text.to_owned(),
    }
}

/// With a capital letter, as a sentence begins.
pub(super) fn capital(says: &str) -> String {
    let mut letters = says.chars();
    letters.next().map_or_else(String::new, |first| first.to_uppercase().chain(letters).collect())
}

type Job = Box<dyn FnOnce(Result<&mut Database, Trouble>) + Send>;

/// How a question is asked.
#[derive(Debug, Clone, Copy)]
struct Way {
    number: u64,
    allows_changes: bool,
}

/// A database with a thread of its own. The thread ends with this, and stops what it is doing. A server is only called with the first
/// question.
#[derive(Debug)]
pub struct Connection {
    place: Place,
    password: Option<Secret>,
    allows_changes: bool,
    jobs: Sender<(Way, Job)>,
    turn: Arc<Turn>,
    asked: u64,
}

impl Connection {
    #[must_use]
    pub fn new(place: Place, password: Option<Secret>) -> Self {
        let (jobs, received) = mpsc::channel::<(Way, Job)>();
        let turn = Arc::new(Turn::default());
        let (theirs, there, word) = (Arc::clone(&turn), place.clone(), password.clone());
        std::thread::spawn(move || {
            let mut open: Option<Database> = None;
            for (way, job) in received {
                theirs.now.store(way.number, Ordering::Release);
                if theirs.is_stopped() {
                    continue;
                }
                open = open.filter(|open| open.allows_changes() == way.allows_changes && !open.is_over());
                if open.is_none() {
                    let turn = Arc::clone(&theirs);
                    match Database::open(&there, word.as_ref(), way.allows_changes, move || turn.is_stopped()) {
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
        Self { place, password, allows_changes: false, jobs, turn, asked: 0 }
    }

    #[must_use]
    pub const fn place(&self) -> &Place {
        &self.place
    }

    /// For another connection to the same place.
    #[must_use]
    pub const fn password(&self) -> Option<&Secret> {
        self.password.as_ref()
    }

    #[must_use]
    pub const fn allows_changes(&self) -> bool {
        self.allows_changes
    }

    /// Whether what is asked from now on may change the database. It is opened anew for it, so a transaction that is open ends without
    /// its changes.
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
        let _ = self.jobs.send((Way { number: self.asked, allows_changes: self.allows_changes }, job));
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
    use std::path::{Path, PathBuf};

    use super::*;
    use crate::database::quoted;

    fn part(sql: &str) -> Vec<Part> {
        super::super::statements::split(sql, super::super::statements::Dialect::Sqlite).into_iter().map(|one| Part { sql: sql[one.at.clone()].to_owned(), begins: one.at.start }).collect()
    }

    fn opened(path: &Path, allows_changes: bool) -> Database {
        Database::open(&Place::File(path.to_path_buf()), None, allows_changes, || false).expect("a database")
    }

    /// A shop with 1200 items, and the folder that it is in.
    fn shop() -> (tempfile::TempDir, PathBuf) {
        let folder = tempfile::tempdir().expect("a folder");
        let path = folder.path().join("shop.db");
        std::fs::write(&path, "").expect("an empty file");
        let made = opened(&path, true).run(&part(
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

        let mut shop = opened(&path, false);
        let tables: Vec<(String, bool)> = shop.tables().expect("tables").into_iter().map(|table| (table.name, table.is_view)).collect();
        assert_eq!(tables, [("items".to_owned(), false), ("words".to_owned(), false), ("cheap".to_owned(), true)]);
        assert_eq!(shop.count(&quoted("items")).expect("a number"), 1200);
        let Database::File(file) = &shop else { panic!("a file") };
        assert!(file.schema_of("items").expect("a schema").starts_with("CREATE TABLE items"));
        let fields: Vec<String> = shop.fields().expect("columns").iter().filter(|field| field.table == "items").map(|field| format!("{} {}", field.name, field.about())).collect();
        assert_eq!(fields, ["id INTEGER, primary key", "name TEXT", "price REAL", "photo BLOB"]);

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
        let mut shop = opened(&path, false);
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
        // Without a way to load one, no library of somebody else runs in here.
        assert!(shop.rows("SELECT load_extension('other')", 0, 1).is_err());
        drop(shop);
        assert_eq!(std::fs::read(&path).expect("the file"), before);
        assert!(!copy.exists() && std::fs::read(&other).expect("the file").is_empty());
        let mut shop = opened(&path, true);
        let ran = shop.run(&part("DELETE FROM items WHERE id > 1000; UPDATE items SET price = 1 WHERE id = 1 RETURNING id; BEGIN;"));
        assert_eq!((ran.changed, ran.done, ran.is_open, ran.rows.map(|(_, page)| page.rows)), (201, 3, true, Some(vec![vec!["1".to_owned()]])));
    }

    #[test]
    fn an_error_says_where_it_is_in_the_file() {
        let (_folder, path) = shop();
        let mut shop = opened(&path, false);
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
        let mut shop = Connection::new(Place::File(path), None);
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
