//! A file of SQLite, which is built into the program.

use std::path::Path;

use rusqlite::config::DbConfig;
use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
use rusqlite::types::ValueRef;
use rusqlite::{Error, ErrorCode, OpenFlags};

use super::connection::{Field, Page, Table, Trouble, capital, shown};
use super::guards::{Guard, holds};
use crate::words::size_of;

/// After so many steps of SQLite it looks whether somebody stopped it, which is many times in a millisecond.
const STEPS: i32 = 1_000;

pub struct Sqlite {
    inner: rusqlite::Connection,
    allows_changes: bool,
}

impl Sqlite {
    /// Opens a file that is there. Without `allows_changes` SQLite refuses to write to it or to any other file.
    pub fn open(path: &Path, allows_changes: bool) -> Result<Self, Trouble> {
        let access = if allows_changes || !holds(Guard::FileReads) { OpenFlags::SQLITE_OPEN_READ_WRITE } else { OpenFlags::SQLITE_OPEN_READ_ONLY };
        let mut inner = rusqlite::Connection::open_with_flags(path, access | OpenFlags::SQLITE_OPEN_NO_MUTEX).map_err(|wrong| trouble(&wrong))?;
        let sets = |inner: &rusqlite::Connection| {
            // The file may come from anybody: what its views and triggers call has to be harmless, and nobody writes into its schema.
            inner.set_db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE, holds(Guard::FileSchema))?;
            inner.set_db_config(DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA, !holds(Guard::FileTrust))
        };
        sets(&inner).map_err(|wrong| trouble(&wrong))?;
        if !allows_changes && holds(Guard::FileAttach) {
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
            let rows = statement.query_map([], |row| Ok(Table { name: row.get(0)?, is_view: row.get::<_, String>(1)? == "view", ..Table::default() }))?;
            rows.collect::<Result<_, Error>>()
        };
        read().map_err(|wrong| trouble(&wrong))
    }

    /// The columns of all tables and views.
    pub fn fields(&self) -> Result<Vec<Field>, Trouble> {
        const FIELDS: &str = "SELECT t.name, c.name, c.type, c.pk > 0, (SELECT f.\"table\" || coalesce('.' || f.\"to\", '') FROM pragma_foreign_key_list(t.name) f WHERE f.\"from\" = c.name)
            FROM pragma_table_list t JOIN pragma_table_info(t.name) c WHERE t.schema = 'main' AND t.type <> 'shadow' AND t.name NOT LIKE 'sqlite\\_%' ESCAPE '\\' LIMIT 20000";
        let read = || {
            let mut statement = self.inner.prepare(FIELDS)?;
            let rows = statement.query_map([], |row| {
                let leads_to = row.get::<_, Option<String>>(4)?.unwrap_or_default();
                Ok(Field { schema: String::new(), table: row.get(0)?, name: row.get(1)?, kind: row.get::<_, Option<String>>(2)?.unwrap_or_default(), is_key: row.get(3)?, leads_to })
            })?;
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
            return Err(Trouble { says: format!("The statement has the parameter {name}. Write a value in its place to run it here."), at: sql.find(&name), ..Trouble::default() });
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

    /// How many rows were added, changed or removed since it was opened.
    #[must_use]
    pub fn changed(&self) -> u64 {
        self.inner.total_changes()
    }

    /// Whether there is a `BEGIN` without its end.
    #[must_use]
    pub fn is_open(&self) -> bool {
        !self.inner.is_autocommit()
    }

    #[must_use]
    pub const fn allows_changes(&self) -> bool {
        self.allows_changes
    }
}

/// A value as a cell shows it.
fn written(value: ValueRef<'_>) -> String {
    match value {
        ValueRef::Null => "NULL".to_owned(),
        ValueRef::Integer(number) => number.to_string(),
        // With a point also where there is nothing behind it, as SQLite writes it.
        ValueRef::Real(number) => format!("{number:?}"),
        ValueRef::Text(text) => shown(&String::from_utf8_lossy(text)),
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
    let says = if wants_changes { "This connection only reads.".to_owned() } else { capital(&says) };
    Trouble { says, at, wants_changes, refused: None }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_file_brings_along_is_not_trusted() {
        let folder = tempfile::tempdir().expect("a folder");
        let path = folder.path().join("shop.db");
        std::fs::write(&path, "").expect("an empty file");
        let shop = Sqlite::open(&path, true).expect("a database");
        shop.inner.execute_batch("CREATE TABLE items (a)").expect("a table");
        assert!(!shop.inner.db_config(DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA).expect("a setting"));
        // Whoever writes there can have SQLite read a damaged file as if it were whole.
        assert!(shop.inner.execute_batch("PRAGMA writable_schema = ON; DELETE FROM sqlite_schema").is_err());
        assert_eq!(shop.tables().expect("tables").len(), 1);
    }
}
