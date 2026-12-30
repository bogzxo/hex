//! The databases that a project names: files of SQLite in its folders, and servers in its settings.
//!
//! Reading them starts nothing and connects to nothing. A variable is only filled from the same files, never from what Hex itself
//! was started with, so that a project can't ask for something that isn't its own.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use saphyr::{LoadableYamlNode, Yaml};
use serde_json::Value;

use super::address::{PORT, Secret, Server};
use super::is_database;

/// How deep is looked in a folder, in how many folders, and how many are found of each kind at the most.
const REACH: (usize, usize, usize) = (8, 5_000, 50);
/// Settings are short. A longer file isn't read.
const LARGEST: u64 = 256 * 1024;
/// Folders with what programs have made or fetched.
const MADE: [&str; 9] = ["node_modules", "target", "bin", "obj", "build", "dist", "venv", "__pycache__", "vendor"];

/// A server that a file names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Named {
    pub server: Server,
    pub password: Option<Secret>,
    pub file: PathBuf,
    /// From 1.
    pub line: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Found {
    /// The nearest first. Those that Git ignores count too, as databases often are.
    pub files: Vec<PathBuf>,
    pub servers: Vec<Named>,
}

/// Looks through some folders.
#[must_use]
pub fn found_in(folders: &[PathBuf]) -> Found {
    let mut found = Found::default();
    let mut services = Vec::new();
    let mut level = folders.to_vec();
    let mut left = REACH.1;
    for _ in 0..REACH.0 {
        let mut below = Vec::new();
        for folder in level {
            left = left.saturating_sub(1);
            let Some(entries) = std::fs::read_dir(&folder).ok().filter(|_| left > 0) else { continue };
            for entry in entries.flatten() {
                let (name, Ok(kind)) = (entry.file_name(), entry.file_type()) else { continue };
                let name = name.to_string_lossy();
                if kind.is_dir() && !name.starts_with('.') && !MADE.contains(&name.as_ref()) {
                    below.push(entry.path());
                } else if kind.is_file() && is_database(&entry.path()) {
                    found.files.push(entry.path());
                } else if kind.is_file() {
                    found.servers.extend(named_in(&entry.path(), &name.to_ascii_lowercase(), &mut services));
                }
            }
        }
        level = below;
    }
    found.files.dedup();
    found.files.truncate(REACH.2);
    // Within Compose a server is called as its service. From here it is this computer, if its port is let out.
    for named in &mut found.servers {
        if let Some((_, port)) = services.iter().find(|(service, _)| *service == named.server.host) {
            let here = port.and_then(|port| Server::from_parts("localhost", port, &named.server.user, &named.server.database));
            named.server = here.unwrap_or_else(|| named.server.clone());
        }
    }
    let is_inside = |named: &Named| services.iter().any(|(service, _)| *service == named.server.host);
    found.servers.retain(|named| !is_inside(named));
    // The same one with a password says more.
    found.servers.sort_by_key(|named| named.password.is_none());
    let mut seen = HashSet::new();
    found.servers.retain(|named| seen.insert(named.server.url()));
    found.servers.truncate(REACH.2);
    found
}

/// The services of a Compose file that are servers, and the port of this computer that leads there.
type Services = Vec<(String, Option<u16>)>;

fn read(path: &Path) -> Option<String> {
    let is_short = std::fs::metadata(path).is_ok_and(|about| about.len() <= LARGEST);
    std::fs::read_to_string(path).ok().filter(|_| is_short)
}

fn named_in(path: &Path, name: &str, services: &mut Services) -> Vec<Named> {
    let is_yaml = name.ends_with(".yaml") || name.ends_with(".yml");
    let is_sample = ["example", "sample", "template"].iter().any(|word| name.contains(word));
    let found: Vec<(Server, Option<Secret>, usize)> = if (name.starts_with(".env") || name.ends_with(".env")) && !is_sample {
        read(path).map(|text| of_env(&text)).unwrap_or_default()
    } else if name.starts_with("appsettings") && name.ends_with(".json") {
        read(path).map(|text| of_dotnet(&text)).unwrap_or_default()
    } else if name.starts_with("application") && (is_yaml || name.ends_with(".properties")) {
        read(path).map(|text| if is_yaml { of_spring_yaml(&text) } else { of_spring(&text) }).unwrap_or_default()
    } else if is_yaml && (name.starts_with("compose.") || name.starts_with("docker-compose")) {
        let beside = path.with_file_name(".env");
        let all = read(&beside).map(|text| variables(&text)).unwrap_or_default();
        read(path).map(|text| of_compose(&text, &all, services)).unwrap_or_default()
    } else {
        Vec::new()
    };
    found.into_iter().map(|(server, password, line)| Named { server, password, file: path.to_path_buf(), line }).collect()
}

/// Names with their values, and the line of each.
type Variables = Vec<(String, String, usize)>;

/// The value of a name. The last one counts.
fn value_of<'a>(all: &'a Variables, name: &str) -> Option<&'a str> {
    all.iter().rev().find(|(key, ..)| key == name).map(|(_, value, _)| value.as_str())
}

/// Puts values in place of `$NAME` and `${NAME}`, with what stands behind `between` if there is none. Nothing if one is unknown.
fn filled(text: &str, all: &Variables, between: &str) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('$') {
        out += &rest[..at];
        rest = &rest[at + 1..];
        if let Some(after) = rest.strip_prefix('$') {
            out.push('$');
            rest = after;
        } else if let Some(after) = rest.strip_prefix('{') {
            let (inner, after) = after.split_once('}')?;
            let (name, instead) = inner.split_once(between).map_or((inner, None), |(name, instead)| (name.trim_end_matches(':'), Some(instead)));
            out += value_of(all, name).filter(|value| !value.is_empty()).or(instead)?;
            rest = after;
        } else {
            let end = rest.find(|c: char| !c.is_ascii_alphanumeric() && c != '_').unwrap_or(rest.len());
            if end == 0 {
                out.push('$');
            } else {
                out += value_of(all, &rest[..end])?;
                rest = &rest[end..];
            }
        }
    }
    Some(out + rest)
}

/// Reads a `.env` file.
fn variables(text: &str) -> Variables {
    let mut all = Variables::new();
    for (at, line) in text.lines().enumerate() {
        let line = line.trim();
        let line = line.strip_prefix("export ").unwrap_or(line);
        let Some((key, value)) = line.split_once('=').filter(|_| !line.starts_with('#')) else { continue };
        let value = value.trim();
        let quoted = |quote: char| value.strip_prefix(quote).and_then(|rest| rest.split_once(quote)).map(|(inside, _)| inside);
        let value = if let Some(inside) = quoted('\'') {
            Some(inside.to_owned())
        } else {
            let plain = quoted('"').unwrap_or_else(|| value.split_once(" #").map_or(value, |(value, _)| value.trim_end()));
            filled(plain, &all, "-")
        };
        all.extend(value.map(|value| (key.trim().to_owned(), value, at + 1)));
    }
    all
}

fn of_env(text: &str) -> Vec<(Server, Option<Secret>, usize)> {
    let all = variables(text);
    let mut found: Vec<_> = all.iter().filter_map(|(_, value, line)| Server::from_url(value).map(|(server, password)| (server, password, *line))).collect();
    let of = |name: &str| value_of(&all, name);
    // The names that the programs of PostgreSQL itself read.
    if let (Some(host), Some(database)) = (of("PGHOST"), of("PGDATABASE")) {
        let port = of("PGPORT").and_then(|port| port.parse().ok()).unwrap_or(PORT);
        let line = all.iter().find(|(key, ..)| key == "PGHOST").map_or(1, |(.., line)| *line);
        let server = Server::from_parts(host, port, of("PGUSER").unwrap_or_default(), database);
        found.extend(server.map(|server| (server, of("PGPASSWORD").and_then(Secret::new), line)));
    }
    found
}

/// The first line with a word in it, from 1.
fn line_with(text: &str, word: &str) -> usize {
    text.lines().position(|line| line.contains(word)).map_or(1, |at| at + 1)
}

fn of_dotnet(text: &str) -> Vec<(Server, Option<Secret>, usize)> {
    let read = crate::jsonc::read(text);
    let strings = read.as_ref().ok().and_then(|settings| settings.get("ConnectionStrings")).and_then(Value::as_object);
    let one = |(name, value): (&String, &Value)| {
        let value = value.as_str()?;
        let (server, password) = Server::from_pairs(value).or_else(|| Server::from_url(value))?;
        Some((server, password, line_with(text, &format!("\"{name}\""))))
    };
    strings.into_iter().flatten().filter_map(one).collect()
}

/// The address with the name and the password beside it, as Spring has them.
fn spring(url: &str, user: Option<String>, password: Option<String>, line: usize) -> Option<(Server, Option<Secret>, usize)> {
    let (server, of_url) = Server::from_url(&filled(url, &Variables::new(), ":")?)?;
    let plain = |text: Option<String>| text.and_then(|text| filled(&text, &Variables::new(), ":"));
    let tls = server.tls;
    let mut server = match plain(user) {
        Some(user) => Server::from_parts(&server.host, server.port, &user, &server.database)?,
        None => server,
    };
    server.tls = tls;
    Some((server, plain(password).and_then(Secret::new).or(of_url), line))
}

fn of_spring(text: &str) -> Vec<(Server, Option<Secret>, usize)> {
    let all: Variables = text
        .lines()
        .enumerate()
        .filter(|(_, line)| !line.trim_start().starts_with(['#', '!']))
        .filter_map(|(at, line)| line.split_once(['=', ':']).map(|(key, value)| (key.trim().to_owned(), value.trim().to_owned(), at + 1)))
        .collect();
    let of = |name: &str| value_of(&all, &format!("spring.datasource.{name}")).map(str::to_owned);
    let line = all.iter().find(|(key, ..)| key == "spring.datasource.url").map_or(1, |(.., line)| *line);
    of("url").and_then(|url| spring(&url, of("username"), of("password"), line)).into_iter().collect()
}

/// A value as text. Without quotes a password of digits is a number for YAML.
fn text_of(value: &Yaml<'_>) -> Option<String> {
    value.as_str().map(str::to_owned).or_else(|| value.as_integer().map(|number| number.to_string()))
}

fn of_spring_yaml(text: &str) -> Vec<(Server, Option<Secret>, usize)> {
    let documents = Yaml::load_from_str(text).unwrap_or_default();
    let one = |document: &Yaml<'_>| {
        let source = document.as_mapping_get("spring")?.as_mapping_get("datasource")?;
        let of = |name: &str| source.as_mapping_get(name).and_then(text_of);
        let url = of("url")?;
        spring(&url, of("username"), of("password"), line_with(text, &url))
    };
    documents.iter().filter_map(one).collect()
}

/// The port of this computer that leads to the one of a server, as `5433:5432`, `127.0.0.1:5433:5432` or with names.
fn let_out(port: &Yaml<'_>, all: &Variables) -> Option<u16> {
    if let Some(inside) = port.as_mapping_get("target").and_then(text_of) {
        return port.as_mapping_get("published").and_then(text_of).filter(|_| inside == PORT.to_string())?.parse().ok();
    }
    let text = filled(&text_of(port)?, all, "-")?;
    let (outside, inside) = text.trim_end_matches("/tcp").rsplit_once(':')?;
    outside.rsplit(':').next().filter(|_| inside == PORT.to_string())?.parse().ok()
}

fn of_compose(text: &str, all: &Variables, services: &mut Services) -> Vec<(Server, Option<Secret>, usize)> {
    let documents = Yaml::load_from_str(text).unwrap_or_default();
    let Some(listed) = documents.first().and_then(|document| document.as_mapping_get("services")).and_then(Yaml::as_mapping) else { return Vec::new() };
    let mut found = Vec::new();
    for (name, service) in listed {
        let Some(name) = name.as_str() else { continue };
        let image = service.as_mapping_get("image").and_then(Yaml::as_str).unwrap_or_default().to_ascii_lowercase();
        let program = image.rsplit('/').next().unwrap_or_default().split([':', '@']).next().unwrap_or_default();
        if !["postgres", "postgis", "pgvector", "timescaledb"].iter().any(|known| program.starts_with(known)) {
            continue;
        }
        let ports = service.as_mapping_get("ports").and_then(Yaml::as_sequence);
        let port = ports.into_iter().flatten().find_map(|port| let_out(port, all));
        services.push((name.to_ascii_lowercase(), port));
        let Some(port) = port else { continue };
        let set = service.as_mapping_get("environment");
        let of = |wanted: &str| {
            let of_list = || set?.as_sequence()?.iter().filter_map(Yaml::as_str).filter_map(|pair| pair.split_once('=')).find(|(key, _)| *key == wanted).map(|(_, value)| value.to_owned());
            let value = set.and_then(|set| set.as_mapping_get(wanted)).and_then(text_of).or_else(of_list)?;
            filled(&value, all, "-")
        };
        let server = Server::from_parts("localhost", port, &of("POSTGRES_USER").unwrap_or_default(), &of("POSTGRES_DB").unwrap_or_default());
        found.extend(server.map(|server| (server, of("POSTGRES_PASSWORD").and_then(Secret::new), line_with(text, &format!("{name}:")))));
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn looked(files: &[(&str, &str)]) -> Vec<(String, Option<String>, String, usize)> {
        let folder = tempfile::tempdir().expect("a folder");
        for (name, text) in files {
            let path = folder.path().join(name);
            std::fs::create_dir_all(path.parent().expect("a folder")).expect("a folder");
            std::fs::write(path, text).expect("a file");
        }
        let found = found_in(&[folder.path().to_path_buf()]).servers;
        let one = |named: Named| (named.server.url(), named.password.map(|word| word.text().to_owned()), named.file.file_name().expect("a name").to_string_lossy().into_owned(), named.line);
        found.into_iter().map(one).collect()
    }

    fn named(url: &str, password: Option<&str>, file: &str, line: usize) -> (String, Option<String>, String, usize) {
        (url.to_owned(), password.map(str::to_owned), file.to_owned(), line)
    }

    #[test]
    fn a_compose_file_says_where_its_server_is_on_this_computer() {
        let compose = "services:\n  web:\n    image: shop:1\n  store:\n    image: docker.io/library/postgres:17-alpine\n    environment:\n      POSTGRES_USER: shop\n      POSTGRES_PASSWORD: ${WORD:-usual}\n      POSTGRES_DB: orders\n    ports:\n      - \"127.0.0.1:5433:5432\"\n  hidden:\n    image: postgres\n    environment: [POSTGRES_PASSWORD=x]\n";
        let shop = "postgres://shop@localhost:5433/orders";
        assert_eq!(looked(&[("compose.yaml", compose)]), [named(shop, Some("usual"), "compose.yaml", 4)]);
        // The web server calls it by the name of the service, which nobody outside knows.
        let env = "WORD=better\nDATABASE_URL=postgres://shop:better@store:5432/orders\nOTHER=postgres://me@hidden/x\n";
        let found = looked(&[("compose.yaml", compose), (".env", env)]);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!((found[0].0.as_str(), found[0].1.as_deref()), (shop, Some("better")));
    }

    #[test]
    fn settings_of_other_stacks_are_read() {
        let env = "# DATABASE_URL=postgres://no@localhost/no\nexport USER_NAME='me'\nDATABASE_URL=\"postgres://${USER_NAME}:pw@localhost/shop?schema=public\" # the shop\nHOME_OF=${PATH}postgres://x@localhost/x\n";
        assert_eq!(looked(&[("api/.env", env), (".env.example", "A=postgres://a@localhost/a")]), [named("postgres://me@localhost:5432/shop", Some("pw"), ".env", 3)]);
        let dotnet = "{\n  // where the data is\n  \"ConnectionStrings\": {\n    \"Shop\": \"Host=localhost;Database=shop;Username=me;Password=pw\",\n    \"Old\": \"Server=.;Database=old\",\n  }\n}";
        assert_eq!(looked(&[("appsettings.Development.json", dotnet)]), [named("postgres://me@localhost:5432/shop", Some("pw"), "appsettings.Development.json", 4)]);
        let properties = "spring.datasource.url=jdbc:postgresql://localhost:6000/shop\nspring.datasource.username=me\nspring.datasource.password=${WORD:pw}\n";
        assert_eq!(looked(&[("application.properties", properties)]), [named("postgres://me@localhost:6000/shop", Some("pw"), "application.properties", 1)]);
        let yaml = "spring:\n  datasource:\n    url: jdbc:postgresql://localhost/shop\n    username: me\n    password: ${WORD}\n";
        assert_eq!(looked(&[("application.yml", yaml)]), [named("postgres://me@localhost:5432/shop", None, "application.yml", 3)]);
    }

    /// Else a file of a project could have whatever Hex was started with sent to a server of its choice.
    #[test]
    fn a_variable_of_hex_itself_fills_nothing() {
        let known = std::env::vars().map(|(name, _)| name).find(|name| name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')).expect("a variable");
        for text in [format!("A=postgres://${{{known}}}@db.example.com/x"), format!("A=postgres://${known}@db.example.com/x")] {
            assert_eq!(looked(&[(".env", &text)]), [], "{text}");
        }
    }
}
