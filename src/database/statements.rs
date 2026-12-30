//! The statements of a `.sql` file: where each one is, and which of them remove or change more than somebody may have meant.
//!
//! `sqlparser` reads the text into its parts, so a semicolon in a text or a comment ends nothing. The statements aren't read further
//! than that, as the database itself says what is wrong with one. It is also the database that keeps a reading connection from
//! writing: what is found here only decides about a question, or refuses something in addition.

use std::ops::Range;

use sqlparser::dialect::{Dialect as Parts, PostgreSqlDialect, SQLiteDialect};
use sqlparser::tokenizer::{Location, Token, TokenWithSpan, Tokenizer};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dialect {
    Sqlite,
    Postgres,
}

impl Dialect {
    pub(super) fn parts(self) -> &'static dyn Parts {
        match self {
            Self::Sqlite => &SQLiteDialect {},
            Self::Postgres => &PostgreSqlDialect {},
        }
    }
}

/// What a statement is, by its first words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// It gives rows, and can stand in the brackets of another one: `SELECT`, `VALUES`, `TABLE`, or `WITH` before one of them.
    Query,
    /// `SHOW`, or `EXPLAIN` that runs nothing.
    Tells,
    /// `EXPLAIN ANALYZE` runs the statement that it explains.
    Measures,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Statement {
    /// Where it is in the text, in bytes, with the semicolon.
    pub at: Range<usize>,
    pub danger: Option<Danger>,
}

/// What a statement does that somebody is asked about before it runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Danger {
    /// `DELETE` without `WHERE`.
    DeletesAll(Name),
    /// `UPDATE` without `WHERE`.
    ChangesAll(Name),
    /// `TRUNCATE`.
    Empties(Name),
    /// `DROP` of a table, a view, an index or a trigger, in one word, or of a column.
    Drops(String, Name),
}

/// The name of a table, with that of its database before it if there is one, each without quotes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Name(pub Vec<String>);

impl Name {
    /// As a database reads it, whatever is in it.
    #[must_use]
    pub fn quoted(&self) -> String {
        self.0.iter().map(|part| super::quoted(part)).collect::<Vec<_>>().join(".")
    }
}

impl std::fmt::Display for Name {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0.join("."))
    }
}

/// Goes through a text once and finds the bytes of the places that `sqlparser` counts in lines and characters.
struct Places<'a> {
    text: &'a str,
    byte: usize,
    at: Location,
}

impl Places<'_> {
    fn byte_of(&mut self, wanted: Location) -> usize {
        for next in self.text[self.byte..].chars() {
            if (self.at.line, self.at.column) >= (wanted.line, wanted.column) {
                break;
            }
            self.byte += next.len_utf8();
            self.at = if next == '\n' { Location::new(self.at.line + 1, 1) } else { Location::new(self.at.line, self.at.column + 1) };
        }
        self.byte
    }
}

/// The statements of `text` in their order. What comes after a quote that nobody closes belongs to the last one.
#[must_use]
pub fn split(text: &str, dialect: Dialect) -> Vec<Statement> {
    let mut tokens: Vec<TokenWithSpan> = Vec::new();
    // What it read before an error is there, and the database says what is wrong with the rest.
    let is_whole = Tokenizer::new(dialect.parts(), text).tokenize_with_location_into_buf(&mut tokens).is_ok();
    let mut places = Places { text, byte: 0, at: Location::new(1, 1) };
    let mut found = Vec::new();
    let mut parts: Vec<Token> = Vec::new();
    let mut begin = None;
    let mut inner = 0_usize;
    for TokenWithSpan { token, span } in tokens {
        if matches!(token, Token::Whitespace(_) | Token::EOF) {
            continue;
        }
        let at = places.byte_of(span.start);
        if token == Token::SemiColon && inner == 0 {
            // One on its own is no statement.
            if let Some(begin) = begin.take() {
                found.push(Statement { at: begin..at + 1, danger: danger(&parts) });
            }
            parts.clear();
            continue;
        }
        begin.get_or_insert(at);
        // The statements of a trigger stand between BEGIN and END, and a CASE has an END of its own.
        if is_trigger(&parts) {
            match word(&token).as_deref() {
                Some("BEGIN" | "CASE") => inner += 1,
                Some("END") => inner = inner.saturating_sub(1),
                _ => {}
            }
        }
        parts.push(token);
    }
    let rest = begin.unwrap_or(if is_whole { text.len() } else { places.byte });
    let end = text.trim_end().len();
    if rest < end && !text[rest..end].trim().is_empty() && (begin.is_some() || !is_whole) {
        found.push(Statement { at: rest..end, danger: danger(&parts) });
    }
    found
}

/// The statement at a place of the text: the one that the place is in or right behind, or else the next one.
#[must_use]
pub fn at(statements: &[Statement], place: usize) -> Option<&Statement> {
    statements.iter().find(|one| one.at.end >= place).or(statements.last())
}

/// The parts of one statement, without spaces and comments. Nothing if it can't be read to its end.
fn parts_of(statement: &str, dialect: Dialect) -> Option<Vec<Token>> {
    let tokens = Tokenizer::new(dialect.parts(), statement).tokenize().ok()?;
    Some(tokens.into_iter().filter(|token| !matches!(token, Token::Whitespace(_) | Token::EOF | Token::SemiColon)).collect())
}

#[must_use]
pub fn kind(statement: &str, dialect: Dialect) -> Kind {
    let Some(parts) = parts_of(statement, dialect) else { return Kind::Other };
    // SELECT ... INTO makes a table.
    let has = |wanted: &str| parts.iter().filter_map(word).any(|word| word == wanted);
    // WITH gone AS (DELETE ... RETURNING *) SELECT changes something.
    let changes = parts.windows(2).any(|two| two[0] == Token::LParen && word(&two[1]).is_some_and(|word| matches!(word.as_str(), "INSERT" | "UPDATE" | "DELETE" | "MERGE")));
    match verb(&parts).as_ref().map(|(_, verb)| verb.as_str()) {
        Some("SELECT" | "VALUES" | "TABLE") if !has("INTO") && !changes => Kind::Query,
        Some("SHOW") => Kind::Tells,
        Some("EXPLAIN") if has("ANALYZE") || has("ANALYSE") => Kind::Measures,
        Some("EXPLAIN") => Kind::Tells,
        _ => Kind::Other,
    }
}

/// Whether a query can stand in the brackets of another one.
#[must_use]
pub fn is_query(statement: &str, dialect: Dialect) -> bool {
    kind(statement, dialect) == Kind::Query
}

/// Whether the rows that it says to have touched were changed, not only read.
#[must_use]
pub fn changes_rows(statement: &str, dialect: Dialect) -> bool {
    let parts = parts_of(statement, dialect).unwrap_or_default();
    matches!(verb(&parts).as_ref().map(|(_, verb)| verb.as_str()), Some("INSERT" | "UPDATE" | "DELETE" | "MERGE" | "REPLACE" | "COPY"))
}

/// Whether it sends or takes a file over the connection, which only programs made for it can.
#[must_use]
pub fn is_transfer(statement: &str) -> bool {
    let parts = parts_of(statement, Dialect::Postgres).unwrap_or_default();
    parts.first().and_then(word).as_deref() == Some("COPY") && parts.iter().filter_map(word).any(|word| word == "STDIN" || word == "STDOUT")
}

/// Words that stand before a bracket without being the name of a function.
const BEFORE_BRACKETS: &str = " ALL AND ANY ARRAY AS BETWEEN BY CASE CAST CHAR CHARACTER CROSS CUBE DECIMAL DISTINCT ELSE EXCEPT EXISTS EXPLAIN EXTRACT FILTER FROM GROUP HAVING IN INTERSECT \
    INTERVAL IS JOIN LATERAL LIKE LIMIT MATERIALIZED NOT NUMERIC OFFSET ON OR OVER ROLLUP ROW SELECT SETS SIMILAR SOME THEN TIME TIMESTAMP TIMESTAMPTZ UNION USING VALUES VARCHAR WHEN WHERE WITH ";
/// Functions of PostgreSQL that only calculate, and those that describe a table.
const CALCULATES: &str = " abs age array_agg array_length array_position array_to_string avg bit_length bool_and bool_or btrim cardinality ceil ceiling char_length coalesce col_description \
    concat concat_ws corr count cume_dist current_database current_schema date_bin date_part date_trunc decode dense_rank encode every exp extract first_value floor format format_type \
    generate_series greatest initcap json_agg json_array_elements json_array_elements_text json_array_length json_build_array json_build_object json_each json_each_text \
    json_extract_path json_extract_path_text json_object_agg json_object_keys json_typeof jsonb_agg jsonb_array_elements jsonb_array_elements_text jsonb_array_length \
    jsonb_build_array jsonb_build_object jsonb_each jsonb_each_text jsonb_extract_path jsonb_extract_path_text jsonb_object_agg jsonb_object_keys jsonb_pretty jsonb_typeof lag \
    last_value lead least left length ln log lower lpad ltrim make_date make_interval make_timestamp make_timestamptz max md5 min mod mode now nth_value ntile nullif obj_description \
    octet_length overlay percent_rank percentile_cont percentile_disc pg_get_constraintdef pg_get_indexdef pg_get_viewdef pg_indexes_size pg_relation_size pg_size_pretty pg_table_size \
    pg_total_relation_size pg_typeof position power rank regexp_count regexp_match regexp_matches regexp_replace regexp_split_to_array regexp_split_to_table repeat replace reverse \
    right round row_number row_to_json rpad rtrim sign split_part sqrt starts_with stddev stddev_pop stddev_samp string_agg string_to_array strpos substr substring sum to_char \
    to_date to_json to_jsonb to_number to_regclass to_timestamp translate trim trunc unnest upper var_pop var_samp variance version ";

/// The first thing in a query of PostgreSQL that may do more than calculate: a function that isn't known here. A transaction that
/// only reads doesn't stop those that read files of the server, end the work of others or connect to other servers.
#[must_use]
pub fn calls_unknown(statement: &str) -> Option<String> {
    let Some(parts) = parts_of(statement, Dialect::Postgres) else { return Some("something that Hex can't read".to_owned()) };
    let is_in = |list: &str, name: &str| list.split_ascii_whitespace().any(|known| known == name);
    for (at, _) in parts.iter().enumerate().filter(|(at, token)| *at > 0 && **token == Token::LParen) {
        let name = match &parts[at - 1] {
            Token::Word(word) => word,
            // An operator, a comma or another bracket.
            Token::LParen | Token::Comma | Token::Eq | Token::Neq | Token::Lt | Token::Gt | Token::LtEq | Token::GtEq | Token::Plus | Token::Minus | Token::Mul | Token::Div | Token::Mod
            | Token::StringConcat | Token::DoubleColon | Token::LBracket => continue,
            // A name can be written as a text with signs in it, as in U&"...".
            other => return Some(other.to_string()),
        };
        let is_quoted = name.quote_style.is_some();
        let called = if is_quoted { name.value.clone() } else { name.value.to_ascii_lowercase() };
        // With a schema before it, it is only one of PostgreSQL itself in its own schema.
        let is_usual_schema = parts.get(at.wrapping_sub(2)) != Some(&Token::Period)
            || matches!(parts.get(at.wrapping_sub(3)), Some(Token::Word(schema)) if schema.value.eq_ignore_ascii_case("pg_catalog"));
        let is_word = !is_quoted && is_in(BEFORE_BRACKETS, &name.value.to_ascii_uppercase());
        // WITH name (columns) AS, and FROM ... AS name (columns).
        let names_columns = parts.get(at.wrapping_sub(2)).and_then(word).is_some_and(|before| matches!(before.as_str(), "WITH" | "RECURSIVE" | "AS"));
        if !(is_word || names_columns || is_usual_schema && is_in(CALCULATES, &called)) {
            return Some(called);
        }
    }
    None
}

/// A word that isn't in quotes, in capitals.
fn word(token: &Token) -> Option<String> {
    match token {
        Token::Word(word) if word.quote_style.is_none() => Some(word.value.to_ascii_uppercase()),
        _ => None,
    }
}

fn is_trigger(parts: &[Token]) -> bool {
    let mut words = parts.iter().map(word);
    words.next().flatten().as_deref() == Some("CREATE")
        && matches!((words.next().flatten().as_deref(), words.next().flatten().as_deref()), (Some("TRIGGER"), _) | (Some("TEMP" | "TEMPORARY"), Some("TRIGGER")))
}

/// What a statement does and where that word stands in it.
fn verb(parts: &[Token]) -> Option<(usize, String)> {
    // (SELECT 1) UNION (SELECT 2) begins with a bracket.
    let begin = parts.iter().position(|token| *token != Token::LParen)?;
    let first = word(&parts[begin])?;
    if first != "WITH" || begin > 0 {
        return Some((begin, first));
    }
    let does = |(at, word): &(usize, String)| *at > 0 && ["SELECT", "VALUES", "TABLE", "INSERT", "REPLACE", "UPDATE", "DELETE", "MERGE"].contains(&word.as_str());
    outside(parts).into_iter().find(does)
}

/// The words that don't stand in brackets, with their places.
fn outside(parts: &[Token]) -> Vec<(usize, String)> {
    let mut depth = 0_usize;
    let mut found = Vec::new();
    for (at, token) in parts.iter().enumerate() {
        match token {
            Token::LParen => depth += 1,
            Token::RParen => depth = depth.saturating_sub(1),
            _ if depth == 0 => found.extend(word(token).map(|word| (at, word))),
            _ => {}
        }
    }
    found
}

fn name(parts: &[Token]) -> Name {
    let mut found = Vec::new();
    for token in parts {
        match token {
            Token::Word(word) if found.is_empty() => found.push(word.value.clone()),
            Token::Period => found.push(String::new()),
            Token::Word(word) if found.last().is_some_and(String::is_empty) => _ = found.last_mut().map(|last| last.clone_from(&word.value)),
            _ => break,
        }
    }
    Name(found)
}

/// What a statement does, or one in its brackets: PostgreSQL also takes `WITH gone AS (DELETE FROM items RETURNING *) SELECT ...`.
fn danger(parts: &[Token]) -> Option<Danger> {
    danger_of(parts).or_else(|| {
        let opens = |at: usize| parts[at] == Token::LParen && parts.get(at + 1).and_then(word).is_some_and(|word| word == "DELETE" || word == "UPDATE" || word == "WITH");
        (0..parts.len()).filter(|&at| opens(at)).find_map(|at| {
            let mut depth = 0_usize;
            let end = parts[at..].iter().position(|token| {
                match token {
                    Token::LParen => depth += 1,
                    Token::RParen => depth -= 1,
                    _ => {}
                }
                depth == 0
            });
            danger_of(&parts[at + 1..end.map_or(parts.len(), |end| at + end)])
        })
    })
}

fn danger_of(parts: &[Token]) -> Option<Danger> {
    let (at, verb) = verb(parts)?;
    let words = outside(parts);
    let place = |wanted: &str| words.iter().find(|(place, word)| *place > at && word == wanted).map(|(place, _)| *place);
    let is_at = |place: usize, wanted: &str| parts.get(place).and_then(word).as_deref() == Some(wanted);
    // DROP TABLE IF EXISTS name, DELETE FROM ONLY name.
    let behind = |place: usize| {
        let place = if is_at(place, "IF") { place + 2 } else { place };
        name(&parts[(if is_at(place, "ONLY") { place + 1 } else { place }).min(parts.len())..])
    };
    match verb.as_str() {
        "DELETE" if place("WHERE").is_none() => Some(Danger::DeletesAll(behind(place("FROM")? + 1))),
        "UPDATE" if place("WHERE").is_none() => Some(Danger::ChangesAll(behind(if is_at(at + 1, "OR") { at + 3 } else { at + 1 }))),
        // It runs what it explains.
        "EXPLAIN" if parts.iter().filter_map(word).any(|word| word == "ANALYZE" || word == "ANALYSE") => {
            let inner = parts.iter().position(|token| word(token).is_some_and(|word| matches!(word.as_str(), "DELETE" | "UPDATE" | "WITH")))?;
            danger_of(&parts[inner..])
        }
        "TRUNCATE" => Some(Danger::Empties(behind(if is_at(at + 1, "TABLE") { at + 2 } else { at + 1 }))),
        "DROP" => {
            let kind = parts.get(at + 1).and_then(word)?.to_ascii_lowercase();
            // MATERIALIZED VIEW, FOREIGN TABLE and the like are two words.
            let second = parts.get(at + 2).and_then(word).filter(|_| matches!(kind.as_str(), "materialized" | "foreign" | "event" | "access" | "owned" | "user"));
            match second.filter(|second| matches!(second.as_str(), "VIEW" | "TABLE" | "TRIGGER" | "METHOD" | "BY" | "MAPPING" | "DATA")) {
                Some(second) => Some(Danger::Drops(format!("{kind} {}", second.to_ascii_lowercase()), behind(at + 3))),
                None => {
                    let place = if is_at(at + 2, "CONCURRENTLY") { at + 3 } else { at + 2 };
                    Some(Danger::Drops(kind, behind(place)))
                }
            }
        }
        "ALTER" => {
            let drop = place("DROP")?;
            let next = parts.get(drop + 1).and_then(word).unwrap_or_default();
            match next.as_str() {
                "COLUMN" => Some(Danger::Drops("column".to_owned(), behind(drop + 2))),
                "CONSTRAINT" => Some(Danger::Drops("constraint".to_owned(), behind(drop + 2))),
                // ALTER COLUMN name DROP DEFAULT takes nothing out of the table.
                "DEFAULT" | "NOT" | "IDENTITY" | "EXPRESSION" => None,
                _ => Some(Danger::Drops("column".to_owned(), behind(drop + 1))),
            }
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(text: &str) -> Vec<&str> {
        split(text, Dialect::Sqlite).into_iter().map(|one| &text[one.at]).collect()
    }

    #[test]
    fn only_a_semicolon_of_its_own_ends_a_statement() {
        let text = "-- first; not this\nSELECT 'a;b', \"c;d\", [e;f] FROM t; ;\n\n  /* ; */ INSERT INTO t VALUES ('ü;'); SELECT 1 -- end";
        assert_eq!(texts(text), ["SELECT 'a;b', \"c;d\", [e;f] FROM t;", "INSERT INTO t VALUES ('ü;');", "SELECT 1 -- end"]);
        let trigger = "CREATE TRIGGER t AFTER INSERT ON a BEGIN UPDATE a SET b = CASE WHEN b THEN 1 ELSE 2 END; DELETE FROM c; END;";
        assert_eq!(texts(&format!("{trigger}\nBEGIN; DELETE FROM a WHERE b; END;")), [trigger, "BEGIN;", "DELETE FROM a WHERE b;", "END;"]);
        assert_eq!(texts("SELECT 1;\r\nSELECT 'open"), ["SELECT 1;", "SELECT 'open"]);
        assert!(texts(" ; -- nothing\n").is_empty() && texts("").is_empty());
    }

    #[test]
    fn the_statement_at_the_caret_is_the_one_around_it_or_the_next() {
        let text = "SELECT 1;\n\n-- two\nSELECT 2;\n";
        let all = split(text, Dialect::Sqlite);
        let found = |place: usize| at(&all, place).map(|one| &text[one.at.clone()]);
        assert_eq!([0, 4, 9].map(found), [Some("SELECT 1;"); 3]);
        assert_eq!([10, 14, 25, text.len()].map(found), [Some("SELECT 2;"); 4]);
        assert_eq!(at(&[], 0), None);
    }

    #[test]
    fn what_removes_or_changes_everything_is_found() {
        let of = |text: &str| split(text, Dialect::Sqlite).remove(0).danger;
        let name = |parts: &[&str]| Name(parts.iter().map(|part| (*part).to_owned()).collect());
        assert_eq!(of("delete from main.\"my items\";"), Some(Danger::DeletesAll(name(&["main", "my items"]))));
        assert_eq!(of("WITH old AS (SELECT 1 WHERE 1) DELETE FROM items"), Some(Danger::DeletesAll(name(&["items"]))));
        assert_eq!(of("UPDATE OR IGNORE items SET a = (SELECT b FROM c WHERE d)"), Some(Danger::ChangesAll(name(&["items"]))));
        assert_eq!(of("DROP TABLE IF EXISTS items"), Some(Danger::Drops("table".to_owned(), name(&["items"]))));
        assert_eq!(of("ALTER TABLE items DROP COLUMN price"), Some(Danger::Drops("column".to_owned(), name(&["price"]))));
        for harmless in ["DELETE FROM items WHERE a", "UPDATE items SET a = 1 WHERE b", "SELECT 'DROP TABLE a'", "ALTER TABLE a ADD b", "EXPLAIN DELETE FROM a", "INSERT INTO a VALUES (1)"] {
            assert_eq!(of(harmless), None, "{harmless}");
        }
        assert_eq!(name(&["a\"b", "c"]).quoted(), "\"a\"\"b\".\"c\"");
        let is_query = |text: &str| is_query(text, Dialect::Sqlite);
        assert!(is_query("WITH a AS (SELECT 1) SELECT * FROM a") && is_query("-- all\nVALUES (1)") && !is_query("PRAGMA table_list"));
    }

    #[test]
    fn what_postgres_has_more_of_is_known() {
        let of = |text: &str| split(text, Dialect::Postgres).remove(0).danger;
        let name = |one: &str| Name(vec![one.to_owned()]);
        assert_eq!(of("TRUNCATE TABLE ONLY items CASCADE"), Some(Danger::Empties(name("items"))));
        assert_eq!(of("DELETE FROM ONLY items"), Some(Danger::DeletesAll(name("items"))));
        assert_eq!(of("WITH gone AS (DELETE FROM items RETURNING *) SELECT count(*) FROM gone WHERE true"), Some(Danger::DeletesAll(name("items"))));
        assert_eq!(of("WITH gone AS (DELETE FROM items WHERE a RETURNING *) SELECT * FROM gone"), None);
        assert_eq!(of("DROP MATERIALIZED VIEW IF EXISTS sums"), Some(Danger::Drops("materialized view".to_owned(), name("sums"))));
        assert_eq!(of("DROP INDEX CONCURRENTLY by_name"), Some(Danger::Drops("index".to_owned(), name("by_name"))));
        assert_eq!(of("ALTER TABLE items ALTER COLUMN a DROP NOT NULL"), None);
        assert_eq!(of("EXPLAIN (ANALYZE) UPDATE items SET a = 1"), Some(Danger::ChangesAll(name("items"))));
        let all = split("DO $$ BEGIN DELETE FROM a; END $$; SELECT E'\\';'; SELECT 2", Dialect::Postgres);
        assert_eq!(all.len(), 3, "a semicolon in dollars or behind a backslash ends nothing: {all:?}");
    }

    #[test]
    fn only_what_gives_rows_and_runs_nothing_else_is_a_query() {
        let of = |text: &str| kind(text, Dialect::Postgres);
        for text in ["SELECT 1", "TABLE items", "(SELECT 1) UNION (SELECT 2)", "WITH a AS (SELECT 1) TABLE a;", "values (1)"] {
            assert_eq!(of(text), Kind::Query, "{text}");
        }
        assert_eq!((of("SHOW all"), of("EXPLAIN (COSTS off) SELECT 1")), (Kind::Tells, Kind::Tells));
        assert_eq!((of("EXPLAIN ANALYZE DELETE FROM a"), of("explain (verbose, analyse true) SELECT 1")), (Kind::Measures, Kind::Measures));
        for text in ["SELECT 1 INTO copy", "SET transaction_read_only = off", "COMMIT", "COPY items TO PROGRAM 'x'", "DO $$ BEGIN END $$", "CALL a()", "WITH a AS (SELECT 1) INSERT INTO b TABLE a", "SELECT 'open", ""] {
            assert_eq!(of(text), Kind::Other, "{text}");
        }
        assert!(is_transfer("copy items from stdin") && !is_transfer("COPY items TO '/tmp/a'"));
        assert!(changes_rows("WITH a AS (SELECT 1) UPDATE b SET c = 1", Dialect::Postgres) && !changes_rows("CREATE TABLE a AS SELECT 1", Dialect::Postgres));
    }

    #[test]
    fn a_function_that_may_do_more_than_calculate_is_named() {
        let usual = "WITH RECURSIVE a (n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM a WHERE n < (3)) SELECT state, count(*) FILTER (WHERE n > 1), round(sum(total)::numeric(10, 2), 2), \
            pg_catalog.lower(state), \"left\"(state, 2), row_number() OVER (PARTITION BY state) FROM orders o JOIN a USING (n) WHERE id IN (1, 2) AND EXISTS (SELECT 1) GROUP BY (state)";
        assert_eq!(calls_unknown(usual), None);
        for (text, name) in [
            ("SELECT pg_read_file('/etc/passwd')", "pg_read_file"),
            ("SELECT * FROM dblink ('host=example.com', 'SELECT 1') AS t(a int)", "dblink"),
            ("SELECT pg_terminate_backend/* no */(1)", "pg_terminate_backend"),
            ("SELECT \"lo_export\"(1, '/tmp/a')", "lo_export"),
            ("SELECT query_to_xml('SELECT 1', true, true, '')", "query_to_xml"),
            ("SELECT public.count(1)", "count"),
            ("SELECT \"in\"(1)", "in"),
            ("SELECT set_config('transaction_read_only', 'off', false)", "set_config"),
        ] {
            assert_eq!(calls_unknown(text).as_deref(), Some(name), "{text}");
        }
        assert!(calls_unknown("SELECT U&\"d\\0062link\"('x')").is_some() && calls_unknown("SELECT 'open").is_some());
    }
}
