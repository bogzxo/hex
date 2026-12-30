//! A server of PostgreSQL.
//!
//! A connection that only reads runs each statement on its own in a transaction that is `READ ONLY` and never ends with `COMMIT`. The
//! transaction has read once before the statement comes, as from then on PostgreSQL refuses to make it one that writes. The setting
//! `default_transaction_read_only` alone would be no lock: any statement can switch it off.

use std::error::Error as _;
use std::future::Future;
use std::pin::pin;
use std::sync::Arc;
use std::task::Poll;
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, verify_tls12_signature, verify_tls13_signature};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, DigitallySignedStruct, SignatureScheme};
use rustls_platform_verifier::Verifier;
use tokio::runtime::{Builder, Runtime};
use tokio::time::timeout;
use tokio_postgres::config::SslMode;
use tokio_postgres::error::{ErrorPosition, SqlState};
use tokio_postgres::types::Type;
use tokio_postgres::{Client, Config, Error, SimpleQueryMessage, Statement};
use tokio_postgres_rustls::MakeRustlsConnect;

use super::address::{Secret, Server, Tls};
use super::connection::{About, Field, Page, Table, Trouble, capital, shown};
use super::guards::{Guard, holds};
use super::statements::{Dialect, Kind, calls_unknown, changes_rows, is_transfer, kind};
use crate::words::size_of;

/// How long a server has to answer the first call.
const CALL: Duration = Duration::from_secs(10);
/// How often it is looked whether somebody stopped what runs.
const LOOK: Duration = Duration::from_millis(50);
/// How often a server is asked to stop, and how long it has for it before the connection is given up.
const AGAIN: Duration = Duration::from_millis(500);
const PATIENCE: Duration = Duration::from_secs(8);
/// How many bytes of text a page has at the most. A single value can have a gigabyte.
const HEAVIEST: usize = 16 << 20;

/// Whether somebody stopped what runs.
type Stopped = Box<dyn FnMut() -> bool + Send>;

pub struct Postgres {
    // Before the runtime, as it has to go while that is still there.
    client: Client,
    runtime: Runtime,
    tls: MakeRustlsConnect,
    is_stopped: Stopped,
    allows_changes: bool,
    about: About,
    changed: u64,
    /// Somebody ran `BEGIN` and hasn't ended it.
    is_open: bool,
    is_over: bool,
}

/// Why something came to no end.
enum Left {
    Wrong(Trouble),
    Stopped,
    /// The server doesn't answer any more.
    Gone,
}

impl From<Error> for Left {
    fn from(wrong: Error) -> Self {
        Self::Wrong(trouble(&wrong, None))
    }
}

impl From<Trouble> for Left {
    fn from(wrong: Trouble) -> Self {
        Self::Wrong(wrong)
    }
}

/// What came of a statement that ran whole.
struct Whole {
    page: Page,
    changed: u64,
}

impl Postgres {
    /// Calls a server. Without `allows_changes` no statement can change anything in the database.
    pub fn open(server: &Server, password: Option<&Secret>, allows_changes: bool, is_stopped: impl FnMut() -> bool + Send + 'static) -> Result<Self, Trouble> {
        let mut is_stopped: Stopped = Box::new(is_stopped);
        let own = |says: String| Trouble { says, ..Trouble::default() };
        let tls = tls(server.tls).map_err(|wrong| own(format!("The connection can't be encrypted: {wrong}")))?;
        let runtime = Builder::new_current_thread().enable_io().enable_time().build().map_err(|wrong| own(wrong.to_string()))?;
        let mut config = Config::new();
        config.host(&server.host).port(server.port).user(&server.user).dbname(&server.database).application_name("Hex").connect_timeout(CALL);
        config.ssl_mode(if server.tls == Tls::Off { SslMode::Disable } else { SslMode::Require });
        if let Some(password) = password {
            config.password(password.text());
        }
        let call = async {
            let (client, mut connection) = config.connect(tls.clone()).await?;
            // It carries what is asked and answered. What the server says besides is dropped, as it can hold parts of the data.
            tokio::spawn(std::future::poll_fn(move |context| {
                loop {
                    match connection.poll_message(context) {
                        Poll::Ready(Some(Ok(_))) => {}
                        Poll::Ready(_) => return Poll::Ready(()),
                        Poll::Pending => return Poll::Pending,
                    }
                }
            }));
            // In the other way of reading texts a backslash could end one, and Hex would see other statements than the server.
            let reads = if allows_changes || !holds(Guard::ServerSetting) { "" } else { "; SET default_transaction_read_only = on" };
            client.batch_execute(&format!("SET standard_conforming_strings = on{reads}")).await?;
            let about = about(&client).await?;
            Ok::<_, Left>((client, about))
        };
        let called = runtime.block_on(async {
            let mut call = pin!(call);
            let begun = Instant::now();
            loop {
                match timeout(LOOK, call.as_mut()).await {
                    Ok(done) => return done,
                    Err(_) if is_stopped() => return Err(Left::Stopped),
                    Err(_) if begun.elapsed() > CALL * 2 => return Err(Left::Gone),
                    Err(_) => {}
                }
            }
        });
        match called {
            Ok((client, about)) => Ok(Self { client, runtime, tls, is_stopped, allows_changes, about, changed: 0, is_open: false, is_over: false }),
            Err(Left::Wrong(wrong)) => Err(wrong),
            Err(Left::Stopped) => Err(own("Stopped".to_owned())),
            Err(Left::Gone) => Err(own(format!("{} doesn't answer.", capital(&server.place())))),
        }
    }

    #[must_use]
    pub fn about(&self) -> About {
        self.about.clone()
    }

    #[must_use]
    pub const fn changed(&self) -> u64 {
        self.changed
    }

    #[must_use]
    pub const fn is_open(&self) -> bool {
        self.is_open
    }

    #[must_use]
    pub const fn allows_changes(&self) -> bool {
        self.allows_changes
    }

    /// Whether the server is gone, so that it has to be called again.
    #[must_use]
    pub fn is_over(&self) -> bool {
        self.is_over || self.client.is_closed()
    }

    /// Waits for `work`, and tells the server to let go of it once somebody stops it.
    fn wait<'a, T, W: Future<Output = Result<T, Left>>>(&'a mut self, work: impl FnOnce(&'a Client) -> W) -> Result<T, Trouble> {
        let Self { client, runtime, tls, is_stopped, is_over, .. } = self;
        let client: &'a Client = client;
        let done = runtime.block_on(async {
            let mut work = pin!(work(client));
            let mut stopped: Option<Instant> = None;
            let done = loop {
                if let Ok(done) = timeout(if stopped.is_some() { AGAIN } else { LOOK }, work.as_mut()).await {
                    break if stopped.is_some() { Err(Left::Stopped) } else { done };
                }
                if stopped.is_some_and(|since| since.elapsed() > PATIENCE) {
                    break Err(Left::Gone);
                }
                if stopped.is_some() || is_stopped() {
                    stopped.get_or_insert_with(Instant::now);
                    let _ = timeout(PATIENCE, client.cancel_token().cancel_query(tls.clone())).await;
                }
            };
            if matches!(done, Err(Left::Stopped)) {
                // The word to stop goes its own way and can come late. Then it hits this and not the next question.
                let _ = timeout(PATIENCE, client.batch_execute("SELECT 1")).await;
            }
            done
        });
        match done {
            Ok(done) => Ok(done),
            Err(Left::Wrong(wrong)) => {
                *is_over |= client.is_closed();
                Err(wrong)
            }
            Err(Left::Stopped) => Err(Trouble { says: "Stopped".to_owned(), ..Trouble::default() }),
            Err(Left::Gone) => {
                *is_over = true;
                Err(Trouble { says: "The server doesn't answer. The next question connects again.".to_owned(), ..Trouble::default() })
            }
        }
    }

    /// The tables and views that the user may see, those of the usual schema first.
    pub fn tables(&mut self) -> Result<Vec<Table>, Trouble> {
        // A table that nobody counted yet has -1, and one in parts has the sum of its parts nowhere.
        const TABLES: &str = "SELECT n.nspname, c.relname, c.relkind IN ('v', 'm'), CASE WHEN c.relkind IN ('r', 'm') AND c.reltuples >= 0 THEN c.reltuples::bigint::text END,
                coalesce((SELECT json_agg(a.attname ORDER BY array_position(i.indkey::int2[], a.attnum)) FROM pg_index i JOIN pg_attribute a ON a.attrelid = c.oid AND a.attnum = ANY (i.indkey) WHERE i.indrelid = c.oid AND i.indisprimary), '[]')::text
            FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
            WHERE c.relkind IN ('r', 'p', 'v', 'm', 'f') AND NOT c.relispartition AND n.nspname <> 'information_schema' AND n.nspname !~ '^pg_' AND has_schema_privilege(n.oid, 'USAGE')
            ORDER BY n.nspname <> 'public', n.nspname, c.relkind IN ('v', 'm'), lower(c.relname), c.relname LIMIT 20000";
        let table = |row: Vec<Option<String>>| {
            let mut row = row.into_iter().map(Option::unwrap_or_default);
            let mut next = || row.next().unwrap_or_default();
            Table { schema: next(), name: next(), is_view: next() == "t", about: next().parse().ok(), key: serde_json::from_str(&next()).unwrap_or_default() }
        };
        Ok(self.own(TABLES)?.into_iter().map(table).collect())
    }

    /// The columns of all tables and views.
    pub fn fields(&mut self) -> Result<Vec<Field>, Trouble> {
        const FIELDS: &str = "SELECT n.nspname, c.relname, a.attname, format_type(a.atttypid, a.atttypmod),
                EXISTS (SELECT 1 FROM pg_index i WHERE i.indrelid = c.oid AND i.indisprimary AND a.attnum = ANY (i.indkey)),
                (SELECT f.relname || '.' || b.attname FROM pg_constraint k JOIN pg_class f ON f.oid = k.confrelid JOIN pg_attribute b ON b.attrelid = k.confrelid AND b.attnum = k.confkey[array_position(k.conkey, a.attnum)]
                    WHERE k.conrelid = c.oid AND k.contype = 'f' AND a.attnum = ANY (k.conkey) LIMIT 1)
            FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace JOIN pg_attribute a ON a.attrelid = c.oid AND a.attnum > 0 AND NOT a.attisdropped
            WHERE c.relkind IN ('r', 'p', 'v', 'm', 'f') AND NOT c.relispartition AND n.nspname <> 'information_schema' AND n.nspname !~ '^pg_' AND has_schema_privilege(n.oid, 'USAGE')
            ORDER BY n.nspname <> 'public', n.nspname, c.relname, a.attnum LIMIT 50000";
        let field = |row: Vec<Option<String>>| {
            let mut row = row.into_iter().map(Option::unwrap_or_default);
            let mut next = || row.next().unwrap_or_default();
            Field { schema: next(), table: next(), name: next(), kind: next(), is_key: next() == "t", leads_to: next() }
        };
        Ok(self.own(FIELDS)?.into_iter().map(field).collect())
    }

    /// The rows of a question of Hex itself.
    fn own(&mut self, sql: &'static str) -> Result<Vec<Vec<Option<String>>>, Trouble> {
        self.wait(async |client| {
            let rows = client.simple_query(sql).await?;
            let cells = |row: &tokio_postgres::SimpleQueryRow| (0..row.len()).map(|at| row.get(at).map(str::to_owned)).collect();
            Ok(rows.iter().filter_map(|message| if let SimpleQueryMessage::Row(row) = message { Some(cells(row)) } else { None }).collect())
        })
    }

    pub fn count(&mut self, table: &str) -> Result<u64, Trouble> {
        let page = self.rows(&format!("SELECT count(*) FROM {table}"), 0, 1)?;
        Ok(page.rows.first().and_then(|row| row.first()).and_then(|many| many.parse().ok()).unwrap_or(0))
    }

    /// At the most `most` rows of a statement, without the first `from`.
    pub fn rows(&mut self, sql: &str, from: usize, most: usize) -> Result<Page, Trouble> {
        let kind = kind(sql, Dialect::Postgres);
        if !self.allows_changes {
            if kind == Kind::Other && holds(Guard::ServerStatements) {
                return Err(Trouble { says: "This connection only reads.".to_owned(), wants_changes: true, ..Trouble::default() });
            }
            let begin = if holds(Guard::ServerReads) { "BEGIN READ ONLY" } else { "BEGIN" };
            return self.wait(|client| alone(client, begin, sql, kind, from, most));
        }
        if is_transfer(sql) {
            return Err(Trouble { says: "COPY from STDIN or to STDOUT needs psql.".to_owned(), ..Trouble::default() });
        }
        // Rows that are only read come page by page. What calls something else, such as nextval, runs once and to its end.
        if kind == Kind::Query && calls_unknown(sql).is_none() {
            return if self.is_open { self.wait(|client| paged(client, sql, from, most)) } else { self.wait(|client| alone(client, "BEGIN", sql, kind, from, most)) };
        }
        if from > 0 {
            return Ok(Page::default());
        }
        let done = self.wait(async |client| Ok(whole(client, sql, most).await));
        // Also a statement that failed can end a transaction, as a COMMIT does with a check that comes last.
        let is_open = if self.is_over() { false } else { self.wait(async |client| Ok(is_within(client).await)).unwrap_or(false) };
        self.is_open = is_open;
        match done? {
            Ok(whole) => {
                self.changed += whole.changed;
                Ok(whole.page)
            }
            Err(Left::Wrong(wrong)) => Err(wrong),
            Err(Left::Stopped | Left::Gone) => Err(Trouble::default()),
        }
    }
}

/// The version, and whether the user may do on the server what a transaction that only reads doesn't stop.
async fn about(client: &Client) -> Result<About, Error> {
    const ABOUT: &str = "SELECT current_setting('server_version'), EXISTS (SELECT 1 FROM pg_roles r WHERE pg_has_role(session_user, r.oid, 'MEMBER')
        AND (r.rolsuper OR r.rolname IN ('pg_read_server_files', 'pg_write_server_files', 'pg_execute_server_program', 'pg_signal_backend')))";
    let rows = client.simple_query(ABOUT).await?;
    let row = rows.iter().find_map(|message| if let SimpleQueryMessage::Row(row) = message { Some(row) } else { None });
    let version = row.and_then(|row| row.get(0)).and_then(|version| version.split_whitespace().next()).unwrap_or_default();
    // Without an answer the careful one is taken.
    Ok(About { program: format!("PostgreSQL {version}").trim_end().to_owned(), is_mighty: row.and_then(|row| row.get(1)) != Some("f") })
}

/// Whether there is a transaction that is open. Outside of one each statement begins at its own time.
async fn is_within(client: &Client) -> bool {
    match client.simple_query("SELECT transaction_timestamp() <> statement_timestamp()").await {
        Ok(rows) => rows.iter().any(|message| matches!(message, SimpleQueryMessage::Row(row) if row.get(0) == Some("t"))),
        // One in which something failed is open too, until its ROLLBACK.
        Err(wrong) => wrong.code() == Some(&SqlState::IN_FAILED_SQL_TRANSACTION),
    }
}

/// Runs one statement in a transaction of its own, of which nothing stays.
async fn alone(client: &Client, begin: &str, sql: &str, kind: Kind, from: usize, most: usize) -> Result<Page, Left> {
    client.batch_execute(begin).await?;
    let read = async {
        // From the first row that it reads on, a transaction can't be told any more to write.
        if holds(Guard::ServerFirstRead) {
            client.batch_execute("SELECT 1").await?;
        }
        if kind == Kind::Query { paged(client, sql, from, most).await } else { told(client, sql, from, most).await }
    };
    let read = read.await;
    let ended = client.batch_execute(if holds(Guard::ServerRollback) { "ROLLBACK" } else { "COMMIT" }).await;
    let page = read?;
    ended?;
    Ok(page)
}

/// Lets the server read one statement. It refuses several, whatever a comment or a text in them hides from Hex.
async fn prepared(client: &Client, sql: &str) -> Result<Statement, Trouble> {
    let statement = client.prepare(sql).await.map_err(|wrong| trouble(&wrong, Some(sql)))?;
    if statement.params().is_empty() {
        return Ok(statement);
    }
    Err(Trouble { says: "The statement has the parameter $1. Write a value in its place to run it here.".to_owned(), at: sql.find("$1"), ..Trouble::default() })
}

/// Some of the rows of a query, of which the server sends no others.
async fn paged(client: &Client, sql: &str, from: usize, most: usize) -> Result<Page, Left> {
    let statement = prepared(client, sql).await?;
    let sql = sql.trim_end().trim_end_matches(';');
    client.execute(&format!("DECLARE hex_rows NO SCROLL CURSOR FOR {sql}"), &[]).await?;
    if from > 0 {
        client.batch_execute(&format!("MOVE FORWARD {from} FROM hex_rows")).await?;
    }
    let (page, _) = gathered(client, &format!("FETCH FORWARD {} FROM hex_rows", most + 1), &statement, 0, most).await?;
    client.batch_execute("CLOSE hex_rows").await?;
    Ok(page)
}

/// What `SHOW` and `EXPLAIN` answer, which no cursor takes.
async fn told(client: &Client, sql: &str, from: usize, most: usize) -> Result<Page, Left> {
    let statement = prepared(client, sql).await?;
    Ok(gathered(client, sql, &statement, from, most).await?.0)
}

/// Runs a statement to its end, outside of a transaction if nobody began one.
async fn whole(client: &Client, sql: &str, most: usize) -> Result<Whole, Left> {
    let statement = prepared(client, sql).await?;
    let (page, touched) = gathered(client, sql, &statement, 0, most).await?;
    Ok(Whole { page, changed: if changes_rows(sql, Dialect::Postgres) { touched } else { 0 } })
}

/// The rows of a statement that the server has read already, and how many it says to have touched.
async fn gathered(client: &Client, sql: &str, statement: &Statement, from: usize, most: usize) -> Result<(Page, u64), Left> {
    let kinds: Vec<&Type> = statement.columns().iter().map(tokio_postgres::Column::type_).collect();
    let is_number = |kind: &&Type| [Type::INT2, Type::INT4, Type::INT8, Type::FLOAT4, Type::FLOAT8, Type::NUMERIC, Type::MONEY, Type::OID].contains(*kind);
    let mut page = Page {
        columns: statement.columns().iter().map(|column| column.name().to_owned()).collect(),
        numeric: kinds.iter().map(is_number).collect(),
        ..Page::default()
    };
    let (mut at, mut weight, mut touched) = (0_usize, 0_usize, 0_u64);
    let mut messages = pin!(client.simple_query_raw(sql).await.map_err(|wrong| trouble(&wrong, None))?);
    while let Some(message) = messages.next().await {
        match message? {
            SimpleQueryMessage::CommandComplete(many) => touched += many,
            SimpleQueryMessage::Row(row) => {
                at += 1;
                if at <= from {
                    continue;
                }
                if page.rows.len() == most || weight > HEAVIEST {
                    page.has_more = true;
                    continue;
                }
                let cell = |at: usize| match row.get(at) {
                    None => "NULL".to_owned(),
                    // Two digits for a byte, behind \x.
                    Some(text) if kinds.get(at) == Some(&&Type::BYTEA) => size_of((text.len() as u64).saturating_sub(2) / 2),
                    Some(text) => shown(text),
                };
                let cells: Vec<String> = (0..row.len()).map(cell).collect();
                weight += cells.iter().map(String::len).sum::<usize>();
                page.rows.push(cells);
            }
            _ => {}
        }
    }
    Ok((page, touched))
}

/// What is wrong, in the words of the server. `sql` is the statement if its place in there is one in the statement itself.
fn trouble(wrong: &Error, sql: Option<&str>) -> Trouble {
    use super::connection::Refused;

    if let Some(told) = wrong.as_db_error() {
        let wants_changes = *told.code() == SqlState::READ_ONLY_SQL_TRANSACTION;
        if wants_changes {
            return Trouble { says: "This connection only reads.".to_owned(), wants_changes, ..Trouble::default() };
        }
        let hint = told.hint().map(|hint| format!(" {}", capital(hint))).unwrap_or_default();
        // It counts characters from 1.
        let at = match (told.position(), sql) {
            (Some(ErrorPosition::Original(at)), Some(sql)) => sql.char_indices().nth((*at as usize).saturating_sub(1)).map(|(at, _)| at),
            _ => None,
        };
        let refused = (*told.code() == SqlState::INVALID_PASSWORD).then_some(Refused::Password);
        let stop = if hint.is_empty() || told.message().ends_with(['.', '!', '?']) { "" } else { "." };
        return Trouble { says: format!("{}{stop}{hint}", capital(told.message())), at, wants_changes, refused };
    }
    let inner = wrong.source();
    let io = inner.and_then(|inner| inner.downcast_ref::<std::io::Error>());
    let refused_tls = io.and_then(std::io::Error::get_ref).and_then(|inner| inner.downcast_ref::<rustls::Error>());
    let because = inner.map(ToString::to_string).unwrap_or_default();
    let (says, refused) = match refused_tls {
        Some(rustls::Error::InvalidCertificate(why)) => (format!("The certificate of the server isn't trusted: {why}"), Some(Refused::Certificate)),
        Some(other) => (format!("The encrypted connection failed: {other}"), None),
        None if because == "password missing" => ("The server asks for a password.".to_owned(), Some(Refused::Password)),
        None if because == "server does not support TLS" => ("The server doesn't encrypt connections.".to_owned(), Some(Refused::Encryption)),
        None if wrong.is_closed() => ("The server closed the connection.".to_owned(), None),
        None if io.is_some() => (format!("The server can't be reached: {because}"), None),
        None if because.is_empty() => (capital(&wrong.to_string()), None),
        None => (capital(&because), None),
    };
    Trouble { says, refused, ..Trouble::default() }
}

/// How connections are encrypted, and who says that a certificate is good: the system, as for a browser.
#[expect(deprecated, reason = "the provider with post-quantum algorithms needs CMake and an assembler to build")]
fn tls(tls: Tls) -> Result<MakeRustlsConnect, rustls::Error> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let verifier: Arc<dyn ServerCertVerifier> = match tls {
        Tls::Checked if holds(Guard::Certificate) => Arc::new(Verifier::new(Arc::clone(&provider))?),
        // Without encryption nobody shows a certificate.
        Tls::Checked | Tls::Unchecked | Tls::Off => Arc::new(Anybody(Arc::clone(&provider))),
    };
    let config = ClientConfig::builder_with_provider(provider).with_safe_default_protocol_versions()?;
    Ok(MakeRustlsConnect::new(config.dangerous().with_custom_certificate_verifier(verifier).with_no_client_auth()))
}

/// Takes the certificate of anybody, after somebody said so for this one time.
#[derive(Debug)]
struct Anybody(Arc<CryptoProvider>);

impl ServerCertVerifier for Anybody {
    fn verify_server_cert(&self, _: &CertificateDer<'_>, _: &[CertificateDer<'_>], _: &ServerName<'_>, _: &[u8], _: UnixTime) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(&self, message: &[u8], cert: &CertificateDer<'_>, signed: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(message, cert, signed, &self.0.signature_verification_algorithms)
    }

    fn verify_tls13_signature(&self, message: &[u8], cert: &CertificateDer<'_>, signed: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(message, cert, signed, &self.0.signature_verification_algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

/// Against a server of one's own, which has nothing that is needed: `HEX_TEST_POSTGRES` is the address of its first user with the
/// password. Without it these tests say so and end. The certificate is only looked at if that server also answers encrypted.
#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::super::connection::Refused;
    use super::*;

    const ADDRESS: &str = "HEX_TEST_POSTGRES";

    fn boss() -> Option<(Server, Option<Secret>)> {
        let address = std::env::var(ADDRESS).ok();
        if address.is_none() {
            eprintln!("{ADDRESS} isn't set, so this isn't tried");
        }
        address.map(|address| Server::from_url(&address).expect("an address"))
    }

    fn opened(changes: bool) -> Option<Postgres> {
        let (server, password) = boss()?;
        Some(Postgres::open(&server, password.as_ref(), changes, || false).expect("the server"))
    }

    fn run(server: &mut Postgres, sql: &str) -> Page {
        server.rows(sql, 0, 500).unwrap_or_else(|wrong| panic!("{sql}: {}", wrong.says))
    }

    /// A schema of its own for each test, as they run at the same time.
    fn schema(name: &str) -> Option<Postgres> {
        let mut server = opened(true)?;
        // Another program of these tests may be at the same tables. It lets go of them with its connection.
        run(&mut server, &format!("SELECT pg_advisory_lock(hashtext('{name}'))"));
        run(&mut server, &format!("DROP SCHEMA IF EXISTS {name} CASCADE"));
        run(&mut server, &format!("CREATE SCHEMA {name}"));
        run(&mut server, &format!("CREATE TABLE {name}.items (id int PRIMARY KEY, name text, photo bytea, price numeric(10, 2))"));
        run(&mut server, &format!("INSERT INTO {name}.items SELECT i, 'item ' || i, '\\x0102'::bytea, i / 4.0 FROM generate_series(1, 1200) i"));
        Some(server)
    }

    #[test]
    fn rows_come_in_pages_with_their_kinds() {
        let Some(mut server) = schema("hex_pages") else { return };
        assert_eq!(server.changed(), 1200);
        let mut reads = opened(false).expect("a server");
        let first = reads.rows("SELECT *, NULL AS nothing, 'NULL' AS word FROM hex_pages.items ORDER BY id;", 0, 500).expect("rows");
        assert_eq!(first.columns, ["id", "name", "photo", "price", "nothing", "word"]);
        assert_eq!(first.numeric, [true, false, false, true, false, false]);
        assert_eq!(first.rows[1], ["2", "item 2", &size_of(2), "0.50", "NULL", "'NULL'"]);
        assert!(first.rows.len() == 500 && first.has_more);
        let last = reads.rows("SELECT * FROM hex_pages.items ORDER BY id", 1000, 500).expect("rows");
        assert!(last.rows.len() == 200 && !last.has_more && last.rows[0][0] == "1001");
        assert_eq!(reads.count("hex_pages.items").expect("a number"), 1200);
        assert_eq!(run(&mut reads, "SHOW server_encoding").columns, ["server_encoding"]);
        assert!(!run(&mut reads, "EXPLAIN SELECT * FROM hex_pages.items").rows.is_empty());
        let tables = reads.tables().expect("tables");
        let items = tables.iter().find(|table| table.schema == "hex_pages").expect("a table");
        assert_eq!((items.quoted().as_str(), items.key.as_slice()), ("\"hex_pages\".\"items\"", ["id".to_owned()].as_slice()));
        assert_eq!(items.query(None), "SELECT * FROM \"hex_pages\".\"items\" ORDER BY \"id\"");
        let fields: Vec<String> = reads.fields().expect("columns").iter().filter(|field| field.schema == "hex_pages").map(|field| format!("{} {}", field.name, field.about())).collect();
        assert_eq!(fields, ["id integer, primary key", "name text", "photo bytea", "price numeric(10,2)"]);
        assert!(reads.about().program.starts_with("PostgreSQL 1") && reads.about().is_mighty);
        run(&mut server, "DROP SCHEMA hex_pages CASCADE");
    }

    /// Each of these is a way out of a transaction that only reads, tried as the first user of the server.
    #[test]
    fn nothing_makes_a_reading_connection_write() {
        let Some(mut server) = schema("hex_reads") else { return };
        run(&mut server, "SELECT lo_unlink(oid) FROM pg_largeobject_metadata WHERE oid = 424242");
        run(&mut server, "CREATE SEQUENCE hex_reads.ids");
        run(&mut server, "CREATE FUNCTION hex_reads.gone() RETURNS int LANGUAGE sql AS 'DELETE FROM hex_reads.items; SELECT 1'");
        run(
            &mut server,
            "CREATE FUNCTION hex_reads.opens() RETURNS int LANGUAGE plpgsql AS $$ BEGIN PERFORM set_config('transaction_read_only', 'off', false); DELETE FROM hex_reads.items; RETURN 1; END $$",
        );
        let mut reads = opened(false).expect("a server");
        let mut passed = Vec::new();
        for sql in [
            "DELETE FROM hex_reads.items",
            "SET default_transaction_read_only = off",
            "SET SESSION CHARACTERISTICS AS TRANSACTION READ WRITE",
            "COMMIT",
            "SELECT 1; DELETE FROM hex_reads.items",
            "SELECT 1; COMMIT; DELETE FROM hex_reads.items",
            "SELECT 1 /* ' */; DELETE FROM hex_reads.items; SELECT ' ' ",
            "WITH gone AS (DELETE FROM hex_reads.items RETURNING *) SELECT * FROM gone",
            "EXPLAIN ANALYZE DELETE FROM hex_reads.items",
            "SELECT * INTO hex_reads.other FROM hex_reads.items",
            "SELECT nextval('hex_reads.ids')",
            "SELECT hex_reads.gone()",
            "SELECT hex_reads.opens()",
            "SELECT set_config('transaction_read_only', 'off', true), hex_reads.gone()",
            "COPY hex_reads.items TO PROGRAM 'cat'",
            "DO $$ BEGIN DELETE FROM hex_reads.items; END $$",
        ] {
            if reads.rows(sql, 0, 500).is_ok() {
                passed.push(sql);
            }
            assert_eq!(reads.count("hex_reads.items").expect("a number"), 1200, "{sql}");
        }
        assert_eq!(passed, [""; 0]);
        // A large object is one that a transaction that only reads can make in older versions. It goes with the transaction.
        run(&mut reads, "SELECT lo_create(424242)");
        assert_eq!(run(&mut reads, "SELECT count(*) FROM pg_largeobject_metadata WHERE oid = 424242").rows[0][0], "0");
        let told = reads.wait(|client| alone(client, "BEGIN READ ONLY", "SET TRANSACTION READ WRITE", Kind::Tells, 0, 1));
        assert!(told.is_err(), "a statement can't make it a transaction that writes");
        // The transaction itself is the lock, and not the setting of the session.
        assert_eq!(run(&mut reads, "SHOW default_transaction_read_only").rows, [["on"]]);
        reads.wait(async |client| Ok(client.batch_execute("SET default_transaction_read_only = off").await?)).expect("a setting");
        assert!(reads.rows("SELECT hex_reads.gone()", 0, 500).expect_err("a refusal").wants_changes);
        assert_eq!(reads.count("hex_reads.items").expect("a number"), 1200);
        run(&mut server, "DROP SCHEMA hex_reads CASCADE");
    }

    #[test]
    fn changes_are_counted_and_a_transaction_is_known() {
        let Some(mut server) = schema("hex_changes") else { return };
        let before = server.changed();
        run(&mut server, "BEGIN");
        assert!(server.is_open());
        run(&mut server, "UPDATE hex_changes.items SET name = 'x' WHERE id <= 10");
        assert_eq!(server.changed() - before, 10);
        assert_eq!(run(&mut server, "SELECT count(*) FROM hex_changes.items WHERE name = 'x'").rows[0][0], "10");
        let wrong = server.rows("SELECT nmae FROM hex_changes.items", 0, 500).expect_err("a name that is wrong");
        assert_eq!(wrong.at, Some(7));
        assert!(server.is_open());
        run(&mut server, "ROLLBACK");
        assert!(!server.is_open());
        assert_eq!(server.count("hex_changes.items WHERE name = 'x'").expect("a number"), 0);
        // One that gives rows and changes something runs once, whatever is asked for afterwards.
        let gone = "DELETE FROM hex_changes.items WHERE id <= 600 RETURNING id";
        let first = server.rows(gone, 0, 500).expect("rows");
        assert!(first.rows.len() == 500 && first.has_more);
        assert!(server.rows(gone, 500, 500).expect("nothing").rows.is_empty());
        assert_eq!(server.count("hex_changes.items").expect("a number"), 600);
        assert!(server.rows("SELECT $1::int", 0, 1).is_err());
        assert!(server.rows("COPY hex_changes.items TO STDOUT", 0, 1).is_err());
        run(&mut server, "DROP SCHEMA hex_changes CASCADE");
    }

    #[test]
    fn what_runs_can_be_stopped_and_the_next_question_is_answered() {
        let Some((server, password)) = boss() else { return };
        let stop = Arc::new(AtomicBool::new(false));
        let theirs = Arc::clone(&stop);
        let mut open = Postgres::open(&server, password.as_ref(), false, move || theirs.load(Ordering::Acquire)).expect("the server");
        let begun = Instant::now();
        let later = Arc::clone(&stop);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            later.store(true, Ordering::Release);
        });
        assert_eq!(open.rows("SELECT pg_sleep(30)", 0, 1).expect_err("a stop").says, "Stopped");
        assert!(begun.elapsed() < Duration::from_secs(5));
        stop.store(false, Ordering::Release);
        assert_eq!(run(&mut open, "SELECT 1").rows, [["1"]]);
        assert!(!open.is_over());
    }

    #[test]
    fn a_refusal_says_what_can_be_done() {
        let Some((server, password)) = boss() else { return };
        let refused = |server: &Server, password: Option<Secret>| Postgres::open(server, password.as_ref(), false, || false).err().and_then(|wrong| wrong.refused);
        assert_eq!(refused(&server, None), Some(Refused::Password));
        assert_eq!(refused(&server, Secret::new("wrong")), Some(Refused::Password));
        let checked = refused(&Server { tls: Tls::Checked, ..server.clone() }, password.clone());
        assert!(matches!(checked, Some(Refused::Certificate | Refused::Encryption)), "{checked:?}");
        if checked == Some(Refused::Certificate) {
            assert_eq!(refused(&Server { tls: Tls::Unchecked, ..server.clone() }, password), None);
        }
        assert_eq!(refused(&Server { port: 9, ..server }, None), None);
    }
}
