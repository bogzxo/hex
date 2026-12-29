//! The addresses that a server on this machine writes down when it starts, such as `http://localhost:5173/`.
//!
//! They are read from the output line by line. A server that only names its port has a pattern for that in the table of stacks.

use std::sync::LazyLock;

use regex::Regex;

use super::output::strip_ansi;
use super::stacks;

/// The most that are kept of one program, as one that writes down requests may name many.
const MOST: usize = 6;
/// The longest part of a line that is looked at. A bundle in one line has no address of a server.
const LONGEST: usize = 2000;

/// A host that is this machine, a port and what follows. `0.0.0.0` and `[::]` stand for each address of the machine.
static ADDRESS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)\b(https?)://(localhost|[\w-]+\.localhost|127(?:\.\d{1,3}){3}|0\.0\.0\.0|\[::1?\])(?::(\d{1,5}))?([/?#][^\s"'<>`^\\]*)?"#).expect("a pattern")
});

/// Whether `url` leads to a program on this machine and nowhere else.
#[must_use]
pub fn is_local(url: &str) -> bool {
    // What the pattern leaves over could belong to another host, as in `http://localhost@example.com`.
    ADDRESS.find(url).is_some_and(|found| found.start() == 0 && found.end() == url.len())
}

/// `localhost:5173` for `http://localhost:5173/`.
#[must_use]
pub fn short(url: &str) -> &str {
    let host = url.split_once("://").map_or(url, |(_, rest)| rest);
    host.trim_end_matches('/')
}

/// The addresses of one program.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Addresses {
    found: Vec<String>,
    /// The start of a line whose end hasn't come yet.
    begun: String,
}

impl Addresses {
    #[must_use]
    pub fn all(&self) -> &[String] {
        &self.found
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Text in pieces, as a debugger hands it on.
    pub fn read(&mut self, text: &str) {
        self.begun.push_str(text);
        while let Some(end) = self.begun.find('\n') {
            let rest = self.begun.split_off(end + 1);
            let line = std::mem::replace(&mut self.begun, rest);
            self.read_line(strip_ansi(&line).trim_end());
        }
        if self.begun.len() > LONGEST {
            self.begun.clear();
        }
    }

    /// A whole line without its colors.
    pub fn read_line(&mut self, line: &str) {
        if self.found.len() >= MOST || line.len() > LONGEST {
            return;
        }
        let is_whole = |found: &regex::Captures<'_>| found.get(0).is_some_and(|all| ends_there(&line[all.end()..]));
        let written = ADDRESS.captures_iter(line).filter(is_whole).map(|found| {
            let part = |at: usize| found.get(at).map_or("", |part| part.as_str());
            let host = if matches!(part(2), "0.0.0.0" | "[::]") { "localhost" } else { part(2) };
            let port = if part(3).is_empty() { String::new() } else { format!(":{}", part(3)) };
            let path = part(4).trim_end_matches(['.', ',', ';', ':', ')', ']', '!']);
            format!("{}://{host}{port}{path}", part(1).to_ascii_lowercase())
        });
        let mut new: Vec<String> = written.collect();
        if new.is_empty() {
            let ports = stacks::table().stacks.iter().filter_map(|stack| stack.port.as_ref()?.find(line));
            new.extend(ports.filter(|port| port.parse::<u16>().is_ok_and(|port| port > 0)).map(|port| format!("http://localhost:{port}")).next());
        }
        for url in new {
            // The same server often names itself several times, for each of its network interfaces.
            if !self.found.iter().any(|known| server(known) == server(&url)) {
                self.found.push(url);
            }
        }
    }
}

/// Whether an address ends before `rest`, so that `http://localhost.example.com` isn't taken for one of this machine.
fn ends_there(rest: &str) -> bool {
    let mut letters = rest.chars();
    match letters.next() {
        None => true,
        Some('.' | ':' | '!' | '?') => letters.next().is_none_or(char::is_whitespace),
        Some(next) => next.is_whitespace() || matches!(next, ',' | ';' | ')' | ']' | '}' | '>' | '"' | '\'' | '`'),
    }
}

/// What tells one server of the machine from another: how it is spoken to and its port.
fn server(url: &str) -> (&str, &str) {
    let (scheme, rest) = url.split_once("://").unwrap_or_default();
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let port = host.rsplit_once(':').map_or("", |(_, port)| port);
    (scheme, if port.ends_with(']') { "" } else { port })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(lines: &[&str]) -> Vec<String> {
        let mut addresses = Addresses::default();
        lines.iter().for_each(|line| addresses.read_line(line));
        addresses.all().to_vec()
    }

    #[test]
    fn each_server_says_where_it_is_in_its_own_way() {
        for (says, at) in [
            ("  \u{279c}  Local:   http://localhost:5173/", "http://localhost:5173/"),
            ("   - Local:        http://localhost:3000", "http://localhost:3000"),
            ("INFO:     Uvicorn running on http://127.0.0.1:8000 (Press CTRL+C to quit)", "http://127.0.0.1:8000"),
            ("Starting development server at http://127.0.0.1:8000/", "http://127.0.0.1:8000/"),
            (" * Running on http://127.0.0.1:5000", "http://127.0.0.1:5000"),
            ("      Now listening on: https://localhost:7043", "https://localhost:7043"),
            ("Serving HTTP on 0.0.0.0 port 8000 (http://0.0.0.0:8000/) ...", "http://localhost:8000/"),
            ("Listening for requests on http://[::1]:8080/", "http://[::1]:8080/"),
            ("[GIN-debug] Listening and serving HTTP on :8080", "http://localhost:8080"),
            ("Tomcat started on port 8080 (http) with context path '/'", "http://localhost:8080"),
            ("See http://localhost:8888/lab?token=abc.", "http://localhost:8888/lab?token=abc"),
        ] {
            assert_eq!(of(&[says]), [at], "{says}");
        }
    }

    #[test]
    fn only_servers_on_this_machine_count_and_each_once() {
        assert!(of(&["Docs: https://vite.dev/guide", "  Network: http://192.168.1.20:5173/", "port 8080 is taken", "to http://localhost.example.com/", "at http://localhost@example.com", "http://localhost:$PORT"]).is_empty());
        let twice = ["on http://[::1]:8080/", "on http://127.0.0.1:8080/", "on https://localhost:8443/", "GET http://localhost:8080/a"];
        assert_eq!(of(&twice), ["http://[::1]:8080/", "https://localhost:8443/"]);
    }

    #[test]
    fn a_line_may_come_in_pieces() {
        let mut addresses = Addresses::default();
        addresses.read("listening on \u{1b}[36mhttp://local");
        addresses.read("host:\u{1b}[1m80");
        assert!(addresses.all().is_empty());
        addresses.read("80\u{1b}[22m/\u{1b}[39m\r\nready\n");
        assert_eq!(addresses.all(), ["http://localhost:8080/"]);
        addresses.clear();
        assert!(addresses.all().is_empty());
    }

    #[test]
    fn a_link_that_only_looks_local_is_not() {
        for local in ["http://localhost:5173/", "https://127.0.0.1", "http://app.localhost:3000/a?b=c#d", "http://[::1]:8080/"] {
            assert!(is_local(local), "{local}");
        }
        for other in ["http://localhost@example.com/", "http://localhost:80@example.com/", "http://localhost.example.com/", "http://127.0.0.1.example.com", "https://example.com/?to=http://localhost/", "http://localhost\\@example.com", "ftp://localhost/"] {
            assert!(!is_local(other), "{other}");
        }
        assert_eq!(short("http://localhost:5173/"), "localhost:5173");
    }
}
