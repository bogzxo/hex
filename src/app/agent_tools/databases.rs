//! Databases for agents, by `read_file`: the tables of a SQLite file, or the rows of one statement.
//!
//! An agent only reads, after the person has allowed it for the database. No call can change one, as the file is opened for reading.

use std::fmt::Write;
use std::path::Path;
use std::time::{Duration, Instant};

use horizon_agent::{Answer, Cancel};
use serde_json::{Map, Value};

use super::host::Host;
use crate::database::{self, Database, Page, statements};
use crate::words::counted;

const OUTSIDE: &str = "A program that Hex didn't start can't read databases here. Start a chat in Hex for that.";
const ONLY_READS: &str = "This connection only reads, and no tool changes a database. Write the statement into a .sql file, where the person can run it.";
/// How many rows a statement gives at the most, how many characters of a cell, and of all of them.
const ROWS: usize = 100;
const CELL: usize = 300;
const ALL: usize = 40_000;
/// How long a call may take.
const LONGEST: Duration = Duration::from_secs(30);

/// What a call of `read_file` says about a database. Nothing when it is about something else.
pub(super) fn read(host: &Host, chat: Option<u64>, call: u64, arguments: &Map<String, Value>, cancel: &Cancel) -> Option<Answer> {
    let word = |key: &str| arguments.get(key).and_then(Value::as_str).filter(|word| !word.trim().is_empty());
    let sql = word("sql");
    let path = word("path").filter(|path| sql.is_some() || database::is_named_like_one(Path::new(path)));
    let Some(path) = path else { return sql.map(|_| Answer::error("sql needs the path of a SQLite database.")) };
    let file = match host.folders().resolve(path) {
        Ok(file) => file,
        // What isn't there is said as for any file.
        Err(why) => return sql.map(|_| Answer::error(why)),
    };
    if !database::is_database(&file) {
        return sql.map(|_| Answer::error(format!("{path} isn't a SQLite database.")));
    }
    let Some(chat) = chat else { return Some(Answer::error(OUTSIDE)) };
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    if let Err(why) = host.may_read_database(chat, call, &file, &format!("read the database {name}"), cancel) {
        return Some(Answer::error(why));
    }
    Some(said(&file, sql, cancel).into())
}

fn said(file: &Path, sql: Option<&str>, cancel: &Cancel) -> Result<String, String> {
    let mut open = Database::open(file, false).map_err(|wrong| wrong.says)?;
    let (stopped, until) = (cancel.clone(), Instant::now() + LONGEST);
    open.stops_when(move || stopped.is_stopped() || Instant::now() > until).map_err(|wrong| wrong.says)?;
    let slow = |says: String| if cancel.is_stopped() { "Stopped.".to_owned() } else if Instant::now() > until { format!("The database didn't answer in {} s.", LONGEST.as_secs()) } else { says };
    let Some(sql) = sql else { return about(&open).map_err(slow) };
    let all = statements::split(sql);
    let [one] = all.as_slice() else { return Err("sql takes one statement.".to_owned()) };
    let page = open.rows(&sql[one.at.clone()], 0, ROWS).map_err(|wrong| if wrong.wants_changes { ONLY_READS.to_owned() } else { slow(wrong.says) })?;
    Ok(rows(&page))
}

/// The tables with how they were made and how many rows they have.
fn about(open: &Database) -> Result<String, String> {
    let tables = open.tables().map_err(|wrong| wrong.says)?;
    let mut text = format!("A SQLite database, {}. Give sql with one statement to read rows.", counted(tables.iter().filter(|table| !table.is_view).count(), "table"));
    let schemas = tables.iter().map(|table| open.schema_of(&table.name)).collect::<Result<Vec<_>, _>>().map_err(|wrong| wrong.says)?;
    for (table, schema) in tables.iter().zip(schemas) {
        // One that can't be counted, or takes too long, is there without its number.
        let many = open.count(&database::quoted(&table.name)).map(|many| format!(", {}", counted(usize::try_from(many).unwrap_or(usize::MAX), "row"))).unwrap_or_default();
        let _ = write!(text, "\n\n== {}{many}\n{}", table.name, short(&schema, 4_000));
        if text.len() > ALL {
            text.push_str("\n\nThere are more tables. Read them from sqlite_schema with sql.");
            break;
        }
    }
    Ok(text)
}

fn rows(page: &Page) -> String {
    if page.columns.is_empty() {
        return "It ran and has no rows.".to_owned();
    }
    let line = |cells: &[String]| cells.iter().map(|cell| short(cell, CELL).replace('\n', "\\n")).collect::<Vec<_>>().join(" | ");
    let mut text = line(&page.columns);
    let mut shown = 0;
    for row in &page.rows {
        if text.len() > ALL {
            break;
        }
        text.push('\n');
        text += &line(row);
        shown += 1;
    }
    let end = if page.has_more || shown < page.rows.len() { format!("The first {}. There are more, so use LIMIT and OFFSET or an aggregate.", counted(shown, "row")) } else { counted(shown, "row") };
    format!("{text}\n\n{end}")
}

fn short(text: &str, most: usize) -> String {
    match text.char_indices().nth(most) {
        Some((end, _)) => format!("{}\u{2026}", &text[..end]),
        None => text.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::Part;

    #[test]
    fn an_agent_reads_tables_and_rows_and_changes_nothing() {
        let folder = tempfile::tempdir().expect("a folder");
        let file = folder.path().join("shop.db");
        std::fs::write(&file, "").expect("an empty file");
        let sql = "CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT);\nWITH RECURSIVE n(i) AS (VALUES (1) UNION ALL SELECT i + 1 FROM n WHERE i < 150) INSERT INTO items SELECT i, 'item ' || i FROM n;";
        let parts: Vec<Part> = statements::split(sql).into_iter().map(|one| Part { sql: sql[one.at.clone()].to_owned(), begins: one.at.start }).collect();
        assert_eq!(Database::open(&file, true).expect("a database").run(&parts).wrong, None);

        let ask = |sql: Option<&str>| said(&file, sql, &Cancel::default());
        let tables = ask(None).expect("the tables");
        assert!(tables.starts_with("A SQLite database, 1 table.") && tables.contains("== items, 150 rows\nCREATE TABLE items (id"), "{tables}");
        assert_eq!(ask(Some("SELECT * FROM items LIMIT 2")).expect("rows"), "id | name\n1 | item 1\n2 | item 2\n\n2 rows");
        assert!(ask(Some("SELECT * FROM items;")).expect("rows").ends_with("100 | item 100\n\nThe first 100 rows. There are more, so use LIMIT and OFFSET or an aggregate."));
        assert_eq!(ask(Some("DELETE FROM items")), Err(ONLY_READS.to_owned()));
        assert_eq!(ask(Some("SELECT 1; SELECT 2")), Err("sql takes one statement.".to_owned()));
        assert!(ask(Some("SELECT nothing")).expect_err("no such column").contains("nothing"));
        let stopped = Cancel::default();
        stopped.stop();
        let endless = "WITH RECURSIVE n(i) AS (VALUES (1) UNION ALL SELECT i + 1 FROM n) SELECT count(*) FROM n";
        assert_eq!(said(&file, Some(endless), &stopped), Err("Stopped.".to_owned()));
    }
}
