//! Where a database is: a file, or a server with its user. A password is never a part of it.

use std::fmt;
use std::net::IpAddr;
use std::path::PathBuf;

use percent_encoding::percent_decode_str;
use serde::{Deserialize, Serialize};

use super::guards::{Guard, holds};

/// The port of PostgreSQL if nobody says another.
pub const PORT: u16 = 5432;
/// The user that PostgreSQL makes first.
const USER: &str = "postgres";

/// A password. Nothing that is written for people shows it.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    /// None for an empty one.
    pub fn new(text: impl Into<String>) -> Option<Self> {
        Some(Self(text.into())).filter(|secret| !secret.0.is_empty())
    }

    pub fn text(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret")
    }
}

/// How what goes to a server and comes from it is kept from others.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Tls {
    /// Encrypted, and the certificate says that it is the server.
    #[default]
    Checked,
    /// Encrypted, but it may be anybody. Only after a click that says so.
    Unchecked,
    /// Anybody on the way can read it. For this computer, and else only after a click that says so.
    Off,
}

/// A server of PostgreSQL with the user and the database there.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Server {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub database: String,
    /// It isn't kept: another choice than the careful one is for once.
    #[serde(skip)]
    pub tls: Tls,
}

impl Server {
    /// With the encryption that is right for the place.
    fn new(host: &str, port: u16, user: &str, database: &str) -> Option<Self> {
        let host = if host.is_empty() { "localhost" } else { host };
        // The path of a socket, or several hosts, aren't one server that a person can be asked about.
        if host.chars().any(|c| c.is_whitespace() || c.is_control() || "/,\\@?#".contains(c)) || port == 0 {
            return None;
        }
        let user = if user.is_empty() { USER } else { user };
        let database = if database.is_empty() { user } else { database };
        if [user, database].iter().any(|name| name.chars().any(char::is_control)) {
            return None;
        }
        let mut server = Self { host: host.to_ascii_lowercase(), port, user: user.to_owned(), database: database.to_owned(), tls: Tls::Off };
        if holds(Guard::Encryption) {
            server.tls = server.usual_tls();
        }
        Some(server)
    }

    /// Reads `postgres://user:password@host:port/database`, as it stands in settings of all kinds.
    pub fn from_url(url: &str) -> Option<(Self, Option<Secret>)> {
        let url = url.trim();
        let (scheme, rest) = url.strip_prefix("jdbc:").unwrap_or(url).split_once("://")?;
        // SQLAlchemy names its driver, as in postgresql+asyncpg.
        let scheme = scheme.split('+').next().unwrap_or_default().to_ascii_lowercase();
        if !matches!(scheme.as_str(), "postgres" | "postgresql") {
            return None;
        }
        let plain = |text: &str| percent_decode_str(text).decode_utf8().ok().map(|text| text.into_owned());
        let (rest, asks) = rest.split_once('?').unwrap_or((rest, ""));
        let asked = |name: &str| asks.split('&').filter_map(|pair| pair.split_once('=')).find(|(key, _)| key.eq_ignore_ascii_case(name)).and_then(|(_, value)| plain(value));
        let (place, database) = rest.split_once('/').unwrap_or((rest, ""));
        let (who, place) = place.rsplit_once('@').unwrap_or(("", place));
        let (user, password) = who.split_once(':').unwrap_or((who, ""));
        let (host, port) = match place.strip_prefix('[') {
            Some(six) => {
                let (host, port) = six.split_once(']')?;
                (host, port.strip_prefix(':').unwrap_or_default())
            }
            None => place.split_once(':').unwrap_or((place, "")),
        };
        let port = if port.is_empty() { PORT } else { port.parse().ok()? };
        let user = Some(plain(user)?).filter(|user| !user.is_empty()).or_else(|| asked("user")).unwrap_or_default();
        let password = Some(plain(password)?).filter(|password| !password.is_empty()).or_else(|| asked("password")).unwrap_or_default();
        let mut server = Self::new(&plain(host)?, port, &user, &plain(database)?)?;
        // It can ask for more than is usual on this computer, never for less.
        if asked("sslmode").is_some_and(|mode| matches!(mode.as_str(), "require" | "verify-ca" | "verify-full")) {
            server.tls = Tls::Checked;
        }
        Some((server, Secret::new(password)))
    }

    /// Reads `Host=...;Username=...`, as .NET writes it. One for another database has no `Host`.
    pub fn from_pairs(text: &str) -> Option<(Self, Option<Secret>)> {
        let pairs: Vec<(String, &str)> = text.split(';').filter_map(|pair| pair.split_once('=')).map(|(key, value)| (key.trim().to_ascii_lowercase().replace(' ', ""), value.trim())).collect();
        let of = |names: &[&str]| pairs.iter().find(|(key, _)| names.contains(&key.as_str())).map(|(_, value)| *value);
        let port = of(&["port"]).map_or(Some(PORT), |port| port.parse().ok())?;
        let server = Self::new(of(&["host"])?, port, of(&["username", "userid", "user", "uid"]).unwrap_or_default(), of(&["database", "db"]).unwrap_or_default())?;
        Some((server, of(&["password", "pwd"]).and_then(Secret::new)))
    }

    pub(super) fn from_parts(host: &str, port: u16, user: &str, database: &str) -> Option<Self> {
        Self::new(host, port, user, database)
    }

    /// Whether what is sent to it stays on this computer.
    #[must_use]
    pub fn is_here(&self) -> bool {
        self.host == "localhost" || self.host.ends_with(".localhost") || self.host.parse::<IpAddr>().is_ok_and(|address| address.is_loopback())
    }

    /// What is taken unless somebody says otherwise.
    #[must_use]
    pub fn usual_tls(&self) -> Tls {
        if self.is_here() { Tls::Off } else { Tls::Checked }
    }

    /// The host, with its port if it isn't the usual one.
    #[must_use]
    pub fn place(&self) -> String {
        let host = if self.host.contains(':') { format!("[{}]", self.host) } else { self.host.clone() };
        if self.port == PORT { host } else { format!("{host}:{}", self.port) }
    }

    /// What it is, without a password. The same for two servers only if user and database are the same too.
    #[must_use]
    pub fn url(&self) -> String {
        use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
        const OTHERS: &AsciiSet = &NON_ALPHANUMERIC.remove(b'_').remove(b'-').remove(b'.');
        let host = if self.host.contains(':') { format!("[{}]", self.host) } else { self.host.clone() };
        let safe = |text: &str| utf8_percent_encode(text, OTHERS).to_string();
        format!("postgres://{}@{host}:{}/{}", safe(&self.user), self.port, safe(&self.database))
    }

    #[must_use]
    pub fn is_same(&self, other: &Self) -> bool {
        self.url() == other.url()
    }
}

impl fmt::Display for Server {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} on {}", self.database, self.place())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    File(PathBuf),
    Server(Server),
}

impl Place {
    /// Its short name, for a button.
    #[must_use]
    pub fn name(&self) -> String {
        match self {
            Self::File(path) => path.file_name().map_or_else(|| path.display().to_string(), |name| name.to_string_lossy().into_owned()),
            Self::Server(server) => server.to_string(),
        }
    }

    /// All of it, for a tooltip.
    #[must_use]
    pub fn whole(&self) -> String {
        match self {
            Self::File(path) => path.display().to_string(),
            Self::Server(server) => server.url(),
        }
    }

    #[must_use]
    pub const fn dialect(&self) -> super::statements::Dialect {
        match self {
            Self::File(_) => super::statements::Dialect::Sqlite,
            Self::Server(_) => super::statements::Dialect::Postgres,
        }
    }

    #[must_use]
    pub fn is_same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::File(one), Self::File(other)) => one == other,
            (Self::Server(one), Self::Server(other)) => one.is_same(other),
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(url: &str) -> Option<(String, Tls, Option<String>)> {
        Server::from_url(url).map(|(server, password)| (server.url(), server.tls, password.map(|password| password.text().to_owned())))
    }

    #[test]
    fn an_address_is_read_as_programs_write_it() {
        let shop = |tls| Some(("postgres://shop@localhost:5432/shop".to_owned(), tls, Some("p@ss".to_owned())));
        assert_eq!(read("postgres://shop:p%40ss@localhost:5432/shop?schema=public"), shop(Tls::Off));
        assert_eq!(read("postgresql+asyncpg://shop:p%40ss@LOCALHOST/shop"), shop(Tls::Off));
        assert_eq!(read("jdbc:postgresql://localhost:5432/shop?user=shop&password=p%40ss&sslmode=require"), shop(Tls::Checked));
        assert_eq!(read("postgres://me@[::1]:5433"), Some(("postgres://me@[::1]:5433/me".to_owned(), Tls::Off, None)));
        for other in ["mysql://a@b/c", "postgres://a,b/c", "postgres://%2Ftmp/c", "postgres://h:99999/c", "postgres", "https://postgres.example.com"] {
            assert_eq!(read(other), None, "{other}");
        }
        let (server, password) = Server::from_pairs("Host=db.example.com; Port=6000;User Id=me;Password=x=y;Database=shop").expect("a server");
        assert_eq!((server.to_string().as_str(), server.user.as_str(), password.expect("a password").text()), ("shop on db.example.com:6000", "me", "x=y"));
        assert_eq!(Server::from_pairs("Server=.;Database=shop;User Id=sa;Password=x"), None, "that is SQL Server");
    }

    /// A project can't have a password go over the net for everybody to read.
    #[test]
    fn a_server_elsewhere_is_encrypted_and_checked_whatever_its_address_says() {
        for mode in ["", "?sslmode=disable", "?sslmode=prefer", "?sslmode=no-verify"] {
            let (server, _) = Server::from_url(&format!("postgres://me@db.example.com/shop{mode}")).expect("a server");
            assert_eq!((server.tls, server.is_here()), (Tls::Checked, false), "{mode}");
        }
        for elsewhere in ["localhost.example.com", "127.0.0.1.example.com", "10.0.0.1"] {
            assert!(!Server::from_url(&format!("postgres://me@{elsewhere}/shop")).expect("a server").0.is_here(), "{elsewhere}");
        }
    }

    #[test]
    fn a_password_is_in_nothing_that_is_written() {
        let (server, password) = Server::from_url("postgres://me:hidden-word@localhost/shop").expect("a server");
        let kept = serde_json::to_string(&server).expect("text");
        for said in [format!("{password:?} {server:?} {server}"), server.url(), Place::Server(server.clone()).whole(), kept] {
            assert!(!said.contains("hidden"), "{said}");
        }
    }
}
