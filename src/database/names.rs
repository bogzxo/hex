//! The names that go on a statement while somebody types it: the columns of the tables that it is about, and the tables.

use std::collections::HashSet;

use sqlparser::tokenizer::{Token, Tokenizer};

use super::connection::Field;
use super::quoted;
use super::statements::Dialect;

/// A name that is offered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    pub name: String,
    /// What it is, in a few words.
    pub about: String,
    pub is_table: bool,
    /// How it is written, if not as it is called.
    pub written: Option<String>,
}

/// A table that a statement names, with the other name that it has there.
struct Source {
    schema: Option<String>,
    table: String,
    alias: Option<String>,
}

/// Words that follow the name of a table without being another name for it.
const AFTER: &[&str] = &[
    "WHERE", "JOIN", "LEFT", "RIGHT", "FULL", "INNER", "OUTER", "CROSS", "NATURAL", "ON", "USING", "SET", "GROUP", "ORDER", "HAVING", "LIMIT", "OFFSET", "UNION", "EXCEPT", "INTERSECT", "VALUES", "SELECT", "RETURNING", "WINDOW",
    "FOR", "DEFAULT",
];

/// The tables behind FROM, JOIN, UPDATE and INTO.
fn sources(statement: &str, dialect: Dialect) -> Vec<Source> {
    let Ok(all) = Tokenizer::new(dialect.parts(), statement).tokenize() else { return Vec::new() };
    let tokens: Vec<Token> = all.into_iter().filter(|token| !matches!(token, Token::Whitespace(_))).collect();
    let key = |at: usize| match tokens.get(at) {
        Some(Token::Word(word)) if word.quote_style.is_none() => word.value.to_ascii_uppercase(),
        _ => String::new(),
    };
    let word = |at: usize| match tokens.get(at) {
        Some(Token::Word(word)) => Some(word.value.clone()),
        _ => None,
    };
    let mut found = Vec::new();
    for begin in (0..tokens.len()).filter(|at| matches!(key(*at).as_str(), "FROM" | "JOIN" | "UPDATE" | "INTO")) {
        let mut at = begin + 1;
        loop {
            at += usize::from(key(at) == "ONLY");
            let Some(mut table) = word(at).filter(|_| !AFTER.contains(&key(at).as_str())) else { break };
            let mut schema = None;
            at += 1;
            if tokens.get(at) == Some(&Token::Period)
                && let Some(next) = word(at + 1)
            {
                schema = Some(std::mem::replace(&mut table, next));
                at += 2;
            }
            at += usize::from(key(at) == "AS");
            let alias = word(at).filter(|_| !AFTER.contains(&key(at).as_str()));
            at += usize::from(alias.is_some());
            found.push(Source { schema, table, alias });
            if tokens.get(at) != Some(&Token::Comma) || key(begin) != "FROM" {
                break;
            }
            at += 1;
        }
    }
    found
}

/// How a name is written: PostgreSQL makes small letters of whatever isn't in quotes.
fn written(name: &str, dialect: Dialect) -> Option<String> {
    let is_plain = name.chars().enumerate().all(|(at, c)| c == '_' || c.is_ascii_lowercase() || at > 0 && c.is_ascii_digit() || dialect == Dialect::Sqlite && c.is_ascii_uppercase());
    // A word that both take for something else.
    let is_word = ["order", "user", "group", "table", "select", "from", "where", "column", "default", "check", "end", "case", "limit", "to"].contains(&name.to_ascii_lowercase().as_str());
    (!is_plain || is_word).then(|| quoted(name))
}

/// What can stand at `at`, where a word begins, in the order in which it is offered. Behind `name.` those are the columns of that
/// table, or the tables of that schema.
#[must_use]
pub fn offers(statement: &str, at: usize, fields: &[Field], dialect: Dialect) -> Vec<Offer> {
    let is = |one: &str, other: &str| one.eq_ignore_ascii_case(other);
    let before = statement.get(..at).unwrap_or_default();
    // With the word itself a FROM right before it would have a table that isn't typed yet.
    let sources = sources(statement, dialect);
    let column = |field: &Field| Offer { name: field.name.clone(), about: field.about(), is_table: false, written: written(&field.name, dialect) };
    let of = |source: &Source, field: &Field| is(&source.table, &field.table) && source.schema.as_ref().is_none_or(|schema| is(schema, &field.schema));
    let tables = |schema: Option<&str>| {
        let mut seen = HashSet::new();
        let those = fields.iter().filter(|field| schema.is_none_or(|schema| is(schema, &field.schema)));
        let mut all = Vec::new();
        for field in those.filter(|field| seen.insert((&field.schema, &field.table))) {
            all.push(Offer { name: field.table.clone(), about: if field.schema.is_empty() { "table".to_owned() } else { field.schema.clone() }, is_table: true, written: written(&field.table, dialect) });
        }
        all
    };
    if let Some(before) = before.strip_suffix('.') {
        let begins = before.rfind(|c: char| !(c.is_alphanumeric() || c == '_' || c == '"')).map_or(0, |at| at + before[at..].chars().next().map_or(1, char::len_utf8));
        let name = before[begins..].trim_matches('"');
        if name.is_empty() {
            return Vec::new();
        }
        let mut those: Vec<&Source> = sources.iter().filter(|source| source.alias.as_ref().is_some_and(|alias| is(alias, name))).collect();
        if those.is_empty() {
            those = sources.iter().filter(|source| is(&source.table, name)).collect();
        }
        let columns: Vec<Offer> = fields.iter().filter(|field| those.iter().any(|source| of(source, field)) || those.is_empty() && is(&field.table, name)).map(column).collect();
        return if columns.is_empty() { tables(Some(name)) } else { columns };
    }
    let mut seen = HashSet::new();
    let mut all: Vec<Offer> = fields.iter().filter(|field| sources.iter().any(|source| of(source, field))).map(column).filter(|offer| seen.insert(offer.name.clone())).collect();
    all.extend(tables(None));
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields() -> Vec<Field> {
        let field = |schema: &str, table: &str, name: &str| Field { schema: schema.to_owned(), table: table.to_owned(), name: name.to_owned(), kind: "text".to_owned(), ..Field::default() };
        vec![field("public", "orders", "id"), field("public", "orders", "Total"), field("public", "customers", "id"), field("public", "customers", "city"), field("audit", "log", "at")]
    }

    /// What is offered where `|` stands.
    fn at(text: &str) -> Vec<String> {
        let place = text.find('|').expect("a place");
        offers(&text.replace('|', ""), place, &fields(), Dialect::Postgres).into_iter().map(|offer| offer.written.unwrap_or(offer.name)).collect()
    }

    #[test]
    fn a_name_before_a_point_says_whose_columns_are_offered() {
        assert_eq!(at("SELECT o.| FROM orders o"), ["id", "\"Total\""]);
        assert_eq!(at("SELECT * FROM orders AS o JOIN customers c ON c.|"), ["id", "city"]);
        assert_eq!(at("SELECT customers.| FROM orders, customers"), ["id", "city"]);
        assert_eq!(at("SELECT * FROM audit.|"), ["log"]);
        assert_eq!(at("SELECT x.| FROM audit.log x"), ["at"]);
        assert!(at("SELECT nothing.| FROM orders").is_empty());
    }

    #[test]
    fn without_one_the_columns_of_the_statement_come_before_the_tables() {
        assert_eq!(at("SELECT | FROM customers"), ["id", "city", "orders", "customers", "log"]);
        assert_eq!(at("SELECT * FROM |"), ["orders", "customers", "log"]);
        assert_eq!(at("UPDATE orders SET |"), ["id", "\"Total\"", "orders", "customers", "log"]);
        assert_eq!(at("SELECT | FROM orders, customers")[..3], ["id", "\"Total\"", "city"]);
    }
}
