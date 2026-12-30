//! Databases for agents, by `read_file`: the tables of a SQLite file or of a server that the person has connected, or the rows of one
//! statement.
//!
//! An agent only reads, after the person has allowed it. A file is opened for reading, and on a server a statement runs in a
//! transaction that only reads. As such a transaction doesn't stop everything that a server can do, only statements that read come
//! that far, and what isn't known to only calculate is asked about each time. So is each query that leaves this computer.

use std::fmt::Write;
use std::path::Path;
use std::time::{Duration, Instant};

use horizon_agent::{Answer, Cancel};
use serde_json::{Map, Value};

use super::host::Host;
use crate::app::database::choosing::Known;
use crate::database::guards::{Guard, holds};
use crate::database::statements::{self, Dialect, Kind};
use crate::database::{self, Database, PAGE, Page, Place, Server};
use crate::words::counted;

const OUTSIDE: &str = "A program that Hex didn't start can't read databases here. Start a chat in Hex for that.";
const ONLY_READS: &str = "This connection only reads, and no tool changes a database. Write the statement into a .sql file, where the person can run it.";
const ONLY_THESE: &str = "On a server only SELECT, WITH, VALUES, TABLE, SHOW and EXPLAIN without ANALYZE run here. Write other statements into a .sql file, where the person can run them.";
/// Where the rows go is said for each database, as it is easily missed for one on this computer.
const PROVIDER: &str = "The rows are sent to the provider of the agent.";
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
    if let Some(url) = word("path").filter(|path| is_address(path)) {
        let Some(chat) = chat else { return Some(Answer::error(OUTSIDE)) };
        return Some(read_server(host, chat, call, url, sql, cancel).into());
    }
    let path = word("path").filter(|path| sql.is_some() || database::is_named_like_one(Path::new(path)));
    let Some(path) = path else { return sql.map(|_| Answer::error("sql needs the path of a SQLite database, or the address of a connected server.")) };
    let file = match host.folders().resolve(path) {
        Ok(file) => file,
        // What isn't there is said as for any file.
        Err(why) => return sql.map(|_| Answer::error(why)),
    };
    if !database::is_database(&file) {
        return sql.map(|_| Answer::error(format!("{path} isn't a SQLite database.")));
    }
    let Some(chat) = chat else { return Some(Answer::error(OUTSIDE)) };
    let place = Place::File(file);
    let texts = [wants(&place.name(), sql), PROVIDER.to_owned()];
    if let Err(why) = host.may_read_database(chat, call, &place.whole(), texts, true, cancel) {
        return Some(Answer::error(why));
    }
    Some(said(&place, None, sql, LONGEST, cancel).into())
}

fn is_address(path: &str) -> bool {
    ["postgres://", "postgresql://"].iter().any(|scheme| path.trim_start().get(..scheme.len()).is_some_and(|begins| begins.eq_ignore_ascii_case(scheme)))
}

/// As a question goes on after "Allow the agent to", with the statement behind a colon.
fn wants(name: &str, sql: Option<&str>) -> String {
    // The question is taken apart at the first colon.
    let name = name.replace(": ", " ");
    sql.map_or_else(|| format!("read the tables of {name}"), |sql| format!("read {name}: {}", sql.trim()))
}

fn read_server(host: &Host, chat: u64, call: u64, url: &str, sql: Option<&str>, cancel: &Cancel) -> Result<String, String> {
    let (server, password) = Server::from_url(url).ok_or("The address isn't one of a PostgreSQL server: postgres://user@host:5432/database")?;
    if password.is_some() && holds(Guard::AgentPassword) {
        return Err("Leave the password out of the address. Hex has it from the person.".to_owned());
    }
    let address = server.url();
    let (known, others) = host.in_window(move |hex| (hex.database_known(&address), hex.databases_known()))?;
    let Some(known) = known else {
        let connected = if others.is_empty() { "None is connected now.".to_owned() } else { format!("Connected now: {}", others.join(", ")) };
        return Err(format!("An agent reads only servers that the person has connected. They do that in Hex with \"Database: Connect...\". {connected}"));
    };
    if let Some(sql) = sql {
        may_run(sql, Dialect::Postgres)?;
    }
    let (about, for_chat) = warnings(&known, sql);
    host.may_read_database(chat, call, &known.server.url(), [wants(&known.server.to_string(), sql), about], for_chat, cancel)?;
    said(&Place::Server(known.server.clone()), Some(&known), sql, LONGEST, cancel)
}

/// What the person has to know before a server is asked something, and whether a yes may be for the whole chat.
fn warnings(known: &Known, sql: Option<&str>) -> (String, bool) {
    let mut about = Vec::new();
    if !known.server.is_here() && holds(Guard::AgentElsewhere) {
        about.push("The query leaves this computer.".to_owned());
    }
    if known.about.is_mighty && holds(Guard::AgentUser) {
        about.push(format!("The user {} may do more than read tables, such as read files of the server.", known.server.user));
    }
    if let Some(name) = sql.and_then(statements::calls_unknown).filter(|_| holds(Guard::AgentFunctions)) {
        about.push(format!("Hex doesn't know what {name} does. It could do more than read."));
    }
    let for_chat = about.is_empty();
    about.push(PROVIDER.to_owned());
    (about.join(" "), for_chat)
}

/// The one statement of `sql`, if it is one that only reads.
fn may_run(sql: &str, dialect: Dialect) -> Result<&str, String> {
    let all = statements::split(sql, dialect);
    let one = match all.as_slice() {
        [one] => one,
        [one, ..] if !holds(Guard::AgentOneStatement) => one,
        _ => return Err("sql takes one statement.".to_owned()),
    };
    let one = &sql[one.at.clone()];
    if dialect == Dialect::Postgres && !matches!(statements::kind(one, dialect), Kind::Query | Kind::Tells) && holds(Guard::AgentStatements) {
        return Err(ONLY_THESE.to_owned());
    }
    Ok(one)
}

fn said(place: &Place, known: Option<&Known>, sql: Option<&str>, longest: Duration, cancel: &Cancel) -> Result<String, String> {
    let one = sql.map(|sql| may_run(sql, place.dialect())).transpose()?;
    let (stopped, until) = (cancel.clone(), Instant::now() + longest);
    let slow = |says: String| if cancel.is_stopped() { "Stopped.".to_owned() } else if Instant::now() > until { format!("The database didn't answer in {} s.", longest.as_secs()) } else { says };
    let password = known.and_then(|known| known.password.as_ref());
    let ends = if holds(Guard::AgentTime) { until } else { until + Duration::from_secs(5) };
    let mut open = Database::open(place, password, false, move || stopped.is_stopped() || Instant::now() > ends).map_err(|wrong| slow(wrong.says))?;
    let Some(one) = one else { return about(&mut open).map_err(slow) };
    let page = open.rows(one, 0, if holds(Guard::AgentRows) { ROWS } else { PAGE }).map_err(|wrong| if wrong.wants_changes { ONLY_READS.to_owned() } else { slow(wrong.says) })?;
    Ok(rows(&page))
}

/// The tables with how they were made, or their columns, and how many rows they have.
fn about(open: &mut Database) -> Result<String, String> {
    let tables = open.tables().map_err(|wrong| wrong.says)?;
    let program = open.about().program;
    let mut text = format!("A {program} database, {}. Give sql with one statement to read rows.", counted(tables.iter().filter(|table| !table.is_view).count(), "table"));
    let fields = if matches!(open, Database::Server(_)) { open.fields().map_err(|wrong| wrong.says)? } else { Vec::new() };
    for table in &tables {
        let (many, schema) = match open {
            // One that can't be counted, or takes too long, is there without its number.
            Database::File(file) => (file.count(&table.quoted()).ok().map(|many| counted(usize::try_from(many).unwrap_or(usize::MAX), "row")), file.schema_of(&table.name).map_err(|wrong| wrong.says)?),
            Database::Server(_) => {
                let columns = fields.iter().filter(|field| field.schema == table.schema && field.table == table.name);
                (table.about.map(|many| format!("about {many} rows")), columns.map(|field| format!("{} {}", field.name, field.about())).collect::<Vec<_>>().join("\n"))
            }
        };
        let many = many.map(|many| format!(", {many}")).unwrap_or_default();
        let _ = write!(text, "\n\n== {}{many}\n{}", table.called(), short(&schema, 4_000));
        if text.len() > ALL && holds(Guard::AgentSize) {
            text.push_str("\n\nThere are more tables. Read them from the schema with sql.");
            break;
        }
    }
    Ok(text)
}

fn rows(page: &Page) -> String {
    if page.columns.is_empty() {
        return "It ran and has no rows.".to_owned();
    }
    let line = |cells: &[String]| cells.iter().map(|cell| short(cell, if holds(Guard::AgentCell) { CELL } else { usize::MAX }).replace('\n', "\\n")).collect::<Vec<_>>().join(" | ");
    let mut text = line(&page.columns);
    let mut shown = 0;
    for row in &page.rows {
        if text.len() > ALL && holds(Guard::AgentSize) {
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
    use crate::agentic::model::ProviderKind;
    use crate::app::{HexApp, LaunchOptions};
    use crate::database::{About, Part, Secret};

    #[test]
    fn an_agent_reads_tables_and_rows_and_changes_nothing() {
        let folder = tempfile::tempdir().expect("a folder");
        let file = folder.path().join("shop.db");
        std::fs::write(&file, "").expect("an empty file");
        let sql = "CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT);\nWITH RECURSIVE n(i) AS (VALUES (1) UNION ALL SELECT i + 1 FROM n WHERE i < 150) INSERT INTO items SELECT i, 'item ' || i FROM n;";
        let parts: Vec<Part> = statements::split(sql, Dialect::Sqlite).into_iter().map(|one| Part { sql: sql[one.at.clone()].to_owned(), begins: one.at.start }).collect();
        assert_eq!(Database::open(&Place::File(file.clone()), None, true, || false).expect("a database").run(&parts).wrong, None);

        let place = Place::File(file.clone());
        let ask = |sql: Option<&str>| said(&place, None, sql, LONGEST, &Cancel::default());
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
        assert_eq!(said(&place, None, Some(endless), LONGEST, &stopped), Err("Stopped.".to_owned()));
        let begun = Instant::now();
        let slow = said(&place, None, Some(endless), Duration::from_secs(1), &Cancel::default());
        assert_eq!(slow, Err("The database didn't answer in 1 s.".to_owned()));
        assert!(begun.elapsed() < Duration::from_secs(4), "{:?}", begun.elapsed());
    }

    /// Another file of this computer can be the one with the passwords of a browser.
    #[test]
    fn an_agent_reaches_no_other_file_through_a_database() {
        let folder = tempfile::tempdir().expect("a folder");
        let [shop, other] = ["shop.db", "other.db"].map(|name| folder.path().join(name));
        for file in [&shop, &other] {
            std::fs::write(file, "").expect("an empty file");
            let made = Database::open(&Place::File(file.clone()), None, true, || false).expect("a database").rows("CREATE TABLE secrets (a)", 0, 1);
            assert!(made.is_ok());
        }
        let ask = |sql: &str| said(&Place::File(shop.clone()), None, Some(sql), LONGEST, &Cancel::default());
        let copy = folder.path().join("copy.db");
        let mut passed = Vec::new();
        for sql in [
            format!("ATTACH '{}' AS other", other.display()),
            format!("VACUUM INTO '{}'", copy.display()),
            "SELECT load_extension('other')".to_owned(),
            "SELECT readfile('other.db')".to_owned(),
            "SELECT writefile('copy.db', 'a')".to_owned(),
            "PRAGMA writable_schema = 1; SELECT 1".to_owned(),
        ] {
            if ask(&sql).is_ok() {
                passed.push(sql);
            }
        }
        assert_eq!(passed, [""; 0]);
        assert!(!copy.exists());
        assert!(ask("SELECT * FROM secrets").is_ok());
    }

    #[test]
    fn only_statements_that_read_reach_a_server() {
        for sql in [
            "SELECT 1",
            "WITH a AS (SELECT 1) SELECT * FROM a",
            "VALUES (1)",
            "TABLE items",
            "SHOW server_version",
            "EXPLAIN SELECT 1",
        ] {
            assert_eq!(may_run(sql, Dialect::Postgres), Ok(sql));
        }
        let mut passed = Vec::new();
        for sql in [
            "EXPLAIN ANALYZE DELETE FROM items",
            "EXPLAIN (ANALYZE, BUFFERS) SELECT 1",
            "COPY items TO PROGRAM 'cat'",
            "COPY items TO '/tmp/a'",
            "SET default_transaction_read_only = off",
            "WITH gone AS (SELECT 1) DELETE FROM items",
            "WITH gone AS (DELETE FROM items RETURNING *) SELECT * FROM gone",
            "SELECT * INTO other FROM items",
            "DO $$ BEGIN END $$",
            "CALL anything()",
            "BEGIN",
            "LISTEN a",
            "LOCK items",
        ] {
            if may_run(sql, Dialect::Postgres) != Err(ONLY_THESE.to_owned()) {
                passed.push(sql);
            }
        }
        assert_eq!(passed, [""; 0]);
        assert_eq!(may_run("SELECT 1; SELECT 2", Dialect::Postgres), Err("sql takes one statement.".to_owned()));
    }

    fn known(url: &str, is_mighty: bool) -> Known {
        Known { server: Server::from_url(url).expect("an address").0, password: Secret::new("word"), about: About { program: "PostgreSQL 17".to_owned(), is_mighty } }
    }

    /// A transaction that only reads stops none of these.
    #[test]
    fn what_a_reading_transaction_does_not_stop_is_asked_about_each_time() {
        let here = known("postgres://shop@localhost/shop", false);
        let asks = |known: &Known, sql: &str| warnings(known, Some(sql));
        let usual = "SELECT state, count(*), round(avg(total), 2) FROM orders WHERE lower(state) IN ('a', 'b') GROUP BY state";
        assert_eq!(asks(&here, usual), (PROVIDER.to_owned(), true));
        let mut passed = Vec::new();
        for (sql, name) in [
            ("SELECT pg_read_file('/etc/passwd')", "pg_read_file"),
            ("SELECT lo_export(1, '/tmp/a')", "lo_export"),
            ("SELECT * FROM dblink('host=other', 'DELETE FROM a') AS t(a int)", "dblink"),
            ("SELECT pg_terminate_backend(1)", "pg_terminate_backend"),
            ("SELECT set_config('default_transaction_read_only', 'off', false)", "set_config"),
            ("SELECT \"pg_read_file\"('/etc/passwd')", "pg_read_file"),
            ("SELECT own.lower('a')", "lower"),
            ("SELECT 1 WHERE EXISTS (SELECT pg_sleep (1))", "pg_sleep"),
        ] {
            let (about, for_chat) = asks(&here, sql);
            if for_chat || !about.contains(name) || !about.ends_with(PROVIDER) {
                passed.push(sql);
            }
        }
        assert_eq!(passed, [""; 0]);
        let (about, for_chat) = asks(&known("postgres://boss@localhost/shop", true), usual);
        assert!(!for_chat && about.starts_with("The user boss may do more than read tables"));
        let (about, for_chat) = asks(&known("postgres://shop@db.example.com/shop", false), usual);
        assert!(!for_chat && about.starts_with("The query leaves this computer."));
    }

    /// Also when a yes for the whole chat is there already, such as from before the address was another one.
    #[test]
    fn a_server_elsewhere_is_allowed_only_once() {
        let mut hex = HexApp::new(LaunchOptions::default());
        hex.agentic_state.looked = true;
        let chat = hex.agentic_state.fleet.new_chat(ProviderKind::ClaudeCode, 1);
        let host = hex.agent_tools_host();
        // What is offered for a query, and then whether the same query is asked about once more.
        let mut asks = |url: &str, answer: usize| {
            let mut offered = Vec::new();
            for turn in 0..2 {
                let (host, known) = (host.clone(), known(url, false));
                let call = std::thread::spawn(move || {
                    let (about, for_chat) = warnings(&known, Some("SELECT 1"));
                    host.may_read_database(chat, 0, &known.server.url(), [wants(&known.server.to_string(), Some("SELECT 1")), about], for_chat, &Cancel::default())
                });
                let end = Instant::now() + Duration::from_secs(20);
                while !call.is_finished() {
                    assert!(Instant::now() < end, "the call doesn't end");
                    hex.agent_tools_work();
                    if let Some(question) = hex.agent_tools_asks(chat).first() {
                        offered.push((turn, question.asks.clone(), question.answers.iter().map(|(label, _)| label.clone()).collect::<Vec<_>>().join(", ")));
                        hex.agent_tools_answer(question.id, Some(answer));
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
                assert_eq!(call.join().expect("no panic"), Ok(()));
            }
            offered
        };
        let here = "Allow the agent to read shop on localhost?".to_owned();
        assert_eq!(asks("postgres://shop@localhost/shop", 1), [(0, here, "Allow, Allow This Database in This Chat, No".to_owned())]);
        host.allow_for_chat(chat, &known("postgres://shop@db.example.com/shop", false).server.url());
        let there = "Allow the agent to read shop on db.example.com?".to_owned();
        assert_eq!(asks("postgres://shop@db.example.com/shop", 0), [(0, there.clone(), "Allow, No".to_owned()), (1, there, "Allow, No".to_owned())]);
    }

    #[test]
    fn a_question_shows_the_statement_and_no_password() {
        assert_eq!(wants("shop on localhost", Some("SELECT 1")), "read shop on localhost: SELECT 1");
        assert_eq!(wants("a: b", None), "read the tables of a b");
        assert!(is_address("postgres://a@b/c") && is_address("PostgreSQL://a@b/c") && !is_address("data/shop.db"));
    }

    #[test]
    fn long_cells_and_many_rows_are_cut() {
        let page = Page { columns: vec!["a".to_owned()], rows: vec![vec!["x".repeat(1_000)]; 500], ..Page::default() };
        let text = rows(&page);
        assert!(text.len() < ALL + CELL * 8 && text.contains("There are more"), "{}", text.len());
        assert!(text.lines().all(|line| line.chars().count() <= CELL + 1), "a cell is whole");
    }

    #[test]
    fn many_tables_are_cut() {
        let folder = tempfile::tempdir().expect("a folder");
        let place = Place::File(folder.path().join("shop.db"));
        std::fs::write(place.whole(), "").expect("an empty file");
        let parts: Vec<Part> = (0..60).map(|at| Part { sql: format!("CREATE TABLE t{at} (a /* {} */)", "x".repeat(2_000)), begins: 0 }).collect();
        assert_eq!(Database::open(&place, None, true, || false).expect("a database").run(&parts).wrong, None);
        let text = said(&place, None, None, LONGEST, &Cancel::default()).expect("the tables");
        assert!(text.len() < ALL + 5_000 && text.ends_with("Read them from the schema with sql."), "{}", text.len());
    }

    #[test]
    fn a_password_is_not_taken_from_an_agent() {
        let mut hex = HexApp::new(LaunchOptions::default());
        let host = hex.agent_tools_host();
        let call = std::thread::spawn(move || read_server(&host, 1, 0, "postgres://shop:word@localhost/shop", None, &Cancel::default()));
        let end = Instant::now() + Duration::from_secs(20);
        while !call.is_finished() {
            assert!(Instant::now() < end, "the call doesn't end");
            hex.agent_tools_work();
            std::thread::sleep(Duration::from_millis(1));
        }
        let said = call.join().expect("no panic").expect_err("a refusal");
        assert!(said.starts_with("Leave the password out") && !said.contains("word@"), "{said}");
    }
}
