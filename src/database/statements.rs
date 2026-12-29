//! The statements of a `.sql` file: where each one is, and which of them remove or change more than somebody may have meant.
//!
//! `sqlparser` reads the text into its parts, so a semicolon in a text or a comment ends nothing. The statements aren't read further
//! than that, as SQLite itself says what is wrong with one.

use std::ops::Range;

use sqlparser::dialect::SQLiteDialect;
use sqlparser::tokenizer::{Location, Token, TokenWithSpan, Tokenizer};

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
    /// `DROP` of a table, a view, an index or a trigger, in one word, or of a column.
    Drops(String, Name),
}

/// The name of a table, with that of its database before it if there is one, each without quotes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Name(pub Vec<String>);

impl Name {
    /// As SQLite reads it, whatever is in it.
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
pub fn split(text: &str) -> Vec<Statement> {
    let mut tokens: Vec<TokenWithSpan> = Vec::new();
    // What it read before an error is there, and SQLite says what is wrong with the rest.
    let is_whole = Tokenizer::new(&SQLiteDialect {}, text).tokenize_with_location_into_buf(&mut tokens).is_ok();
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

/// Whether a query can stand in the brackets of another one.
#[must_use]
pub fn is_query(statement: &str) -> bool {
    let mut tokens = Vec::new();
    let _ = Tokenizer::new(&SQLiteDialect {}, statement).tokenize_with_location_into_buf(&mut tokens);
    let parts: Vec<Token> = tokens.into_iter().map(|token| token.token).filter(|token| !matches!(token, Token::Whitespace(_) | Token::EOF)).collect();
    matches!(verb(&parts).as_ref().map(|(_, verb)| verb.as_str()), Some("SELECT" | "VALUES"))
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
    let first = parts.first().and_then(word)?;
    if first != "WITH" {
        return Some((0, first));
    }
    let does = |(at, word): &(usize, String)| *at > 0 && ["SELECT", "VALUES", "INSERT", "REPLACE", "UPDATE", "DELETE"].contains(&word.as_str());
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

fn danger(parts: &[Token]) -> Option<Danger> {
    let (at, verb) = verb(parts)?;
    let words = outside(parts);
    let place = |wanted: &str| words.iter().find(|(place, word)| *place > at && word == wanted).map(|(place, _)| *place);
    let is_at = |place: usize, wanted: &str| parts.get(place).and_then(word).as_deref() == Some(wanted);
    // DROP TABLE IF EXISTS name, ALTER TABLE name DROP COLUMN name.
    let behind = |place: usize| name(&parts[(if is_at(place, "IF") { place + 2 } else { place }).min(parts.len())..]);
    match verb.as_str() {
        "DELETE" if place("WHERE").is_none() => Some(Danger::DeletesAll(name(&parts[place("FROM")? + 1..]))),
        "UPDATE" if place("WHERE").is_none() => {
            let table = if is_at(at + 1, "OR") { at + 3 } else { at + 1 };
            Some(Danger::ChangesAll(name(parts.get(table..)?)))
        }
        "DROP" => Some(Danger::Drops(parts.get(at + 1).and_then(word)?.to_ascii_lowercase(), behind(at + 2))),
        "ALTER" => {
            let drop = place("DROP")?;
            let column = if is_at(drop + 1, "COLUMN") { drop + 2 } else { drop + 1 };
            Some(Danger::Drops("column".to_owned(), behind(column)))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(text: &str) -> Vec<&str> {
        split(text).into_iter().map(|one| &text[one.at]).collect()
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
        let all = split(text);
        let found = |place: usize| at(&all, place).map(|one| &text[one.at.clone()]);
        assert_eq!([0, 4, 9].map(found), [Some("SELECT 1;"); 3]);
        assert_eq!([10, 14, 25, text.len()].map(found), [Some("SELECT 2;"); 4]);
        assert_eq!(at(&[], 0), None);
    }

    #[test]
    fn what_removes_or_changes_everything_is_found() {
        let of = |text: &str| split(text).remove(0).danger;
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
        assert!(is_query("WITH a AS (SELECT 1) SELECT * FROM a") && is_query("-- all\nVALUES (1)") && !is_query("PRAGMA table_list"));
    }
}
