//! A web server for one folder, which only programs of this machine reach: for a page without a server of its own, and for a game
//! that was published for the browser. It answers requests for parts of a file, as a game loads large meshes and textures that way.
//!
//! A page that somebody works on is loaded again when a file in its folder changes. Each page gets a few lines of script for that,
//! which ask for the next change. Such a request waits without a thread until there is one.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use percent_encoding::percent_decode_str;
use tiny_http::{Header, Method, Request, Response, Server, StatusCode};

/// As many as a browser asks at once.
const THREADS: usize = 6;

/// What the script in a page asks for. No file has such a name, as those with a dot in front aren't served.
const CHANGES: &str = "/.hex/changes?since=";

/// An editor writes a file in several steps, and a page that is loaded in between is broken.
const QUIET: Duration = Duration::from_millis(80);

pub struct Served {
    server: Arc<Server>,
    pub address: String,
    changes: Option<Changes>,
}

impl std::fmt::Debug for Served {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Served").field("address", &self.address).finish_non_exhaustive()
    }
}

/// The changes in the folder of a page, and who waits for the next one.
#[derive(Clone)]
struct Changes {
    waiting: Arc<Mutex<Waiting>>,
    /// It ends with the server.
    _watcher: Arc<RecommendedWatcher>,
}

#[derive(Default)]
struct Waiting {
    count: u64,
    requests: Vec<Request>,
}

impl Changes {
    fn of(folder: &Path) -> notify::Result<Self> {
        let (send, came) = channel();
        let root = folder.to_owned();
        let hears = move |event: notify::Result<Event>| {
            let Ok(event) = event else { return };
            let is_seen = |path: &PathBuf| path.strip_prefix(&root).is_ok_and(|path| !path.components().any(|part| is_hidden(part) || part.as_os_str() == "node_modules"));
            if !matches!(event.kind, EventKind::Access(_)) && event.paths.iter().any(is_seen) {
                let _ = send.send(());
            }
        };
        let mut watcher = notify::recommended_watcher(hears)?;
        watcher.watch(folder, RecursiveMode::Recursive)?;
        let changes = Self { waiting: Arc::default(), _watcher: Arc::new(watcher) };
        let waiting = Arc::clone(&changes.waiting);
        std::thread::spawn(move || {
            while came.recv().is_ok() {
                while came.recv_timeout(QUIET).is_ok() {}
                let mut waiting = locked(&waiting);
                waiting.count += 1;
                let count = waiting.count;
                for request in waiting.requests.drain(..) {
                    _ = say_count(request, count);
                }
            }
        });
        Ok(changes)
    }

    /// Answers with the number of the last change, once it is another one than the page knows.
    fn answer(&self, request: Request, known: &str) -> std::io::Result<()> {
        let mut waiting = locked(&self.waiting);
        if known.parse() == Ok(waiting.count) {
            waiting.requests.push(request);
            return Ok(());
        }
        let count = waiting.count;
        drop(waiting);
        say_count(request, count)
    }

    /// The page in `text` with the script that waits for the next change.
    fn put_into(&self, mut text: Vec<u8>) -> Vec<u8> {
        let count = locked(&self.waiting).count;
        let script = format!(
            "<script>(() => {{ const wait = async () => {{ try {{ const said = await fetch(\"{CHANGES}{count}\"); if (said.ok) return location.reload(); }} catch {{}} setTimeout(wait, 1000); }}; wait(); }})();</script>"
        );
        // Behind the last line, so that each line of the page keeps its number for the debugger.
        text.extend_from_slice(script.as_bytes());
        text
    }
}

fn locked(waiting: &Mutex<Waiting>) -> MutexGuard<'_, Waiting> {
    waiting.lock().unwrap_or_else(PoisonError::into_inner)
}

fn say_count(request: Request, count: u64) -> std::io::Result<()> {
    request.respond(Response::from_string(count.to_string()).with_header(header("Cache-Control", "no-store")))
}

fn is_hidden(part: Component<'_>) -> bool {
    part.as_os_str().as_encoded_bytes().starts_with(b".")
}

impl Served {
    /// Serves `folder`. With `is_live` its pages are loaded again when something in it changes.
    pub fn new(folder: &Path, is_live: bool) -> Result<Self, String> {
        let changes = if is_live { Some(Changes::of(folder).map_err(|error| error.to_string())?) } else { None };
        let server = Arc::new(Server::http("127.0.0.1:0").map_err(|error| error.to_string())?);
        let port = server.server_addr().to_ip().ok_or("The web server has no port")?.port();
        for _ in 0..THREADS {
            let (server, folder, changes) = (server.clone(), folder.to_owned(), changes.clone());
            std::thread::spawn(move || {
                while let Ok(request) = server.recv() {
                    // A browser that has gone away needs no answer.
                    _ = answer(request, &folder, changes.as_ref());
                }
            });
        }
        Ok(Self { server, address: format!("http://127.0.0.1:{port}/"), changes })
    }
}

impl Drop for Served {
    fn drop(&mut self) {
        if let Some(changes) = &self.changes {
            locked(&changes.waiting).requests.clear();
        }
        for _ in 0..THREADS {
            self.server.unblock();
        }
    }
}

/// The file an address names, if it lies in the folder. Hidden files, such as `.env`, are never served.
fn file_of(folder: &Path, url: &str) -> Option<PathBuf> {
    let name = percent_decode_str(url.split(['?', '#']).next()?).decode_utf8().ok()?;
    let name = Path::new(name.trim_start_matches('/'));
    if !name.components().all(|part| matches!(part, Component::Normal(_)) && !is_hidden(part)) {
        return None;
    }
    let file = folder.join(name);
    Some(if file.is_dir() { file.join("index.html") } else { file })
}

fn kind_of(file: &Path) -> String {
    let kind = mime_guess::from_path(file).first_or_octet_stream();
    if kind.type_() == "text" { format!("{kind}; charset=utf-8") } else { kind.to_string() }
}

/// Whether the browser asked for this machine. A page of somebody else could give its own name this address and read the answer.
fn is_for_us(request: &Request) -> bool {
    let host = request.headers().iter().find(|header| header.field.equiv("Host")).map(|header| header.value.as_str());
    host.and_then(|host| host.rsplit_once(':')).is_some_and(|(name, _)| ["127.0.0.1", "localhost"].contains(&name))
}

fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name, value).expect("a header of plain letters")
}

fn answer(request: Request, folder: &Path, changes: Option<&Changes>) -> std::io::Result<()> {
    let empty = |code: u16| Response::empty(StatusCode(code));
    if !matches!(request.method(), Method::Get | Method::Head) {
        return request.respond(empty(405));
    }
    if !is_for_us(&request) {
        return request.respond(empty(403));
    }
    if let Some((changes, known)) = changes.and_then(|changes| Some((changes, request.url().strip_prefix(CHANGES)?.to_owned()))) {
        return changes.answer(request, &known);
    }
    let Some(path) = file_of(folder, request.url()).filter(|path| path.is_file()) else {
        return request.respond(empty(404));
    };
    // A folder without the slash behind it would look for its files one level too high.
    if request.url().split('?').next().is_some_and(|url| !url.ends_with('/') && path.ends_with("index.html") && !url.ends_with("index.html")) {
        let to = format!("{}/", request.url().split('?').next().unwrap_or_default());
        return request.respond(empty(302).with_header(header("Location", &to)));
    }
    let is_page = path.extension().is_some_and(|ending| ending.eq_ignore_ascii_case("html") || ending.eq_ignore_ascii_case("htm"));
    if let Some(changes) = changes.filter(|_| is_page) {
        let page = Response::from_data(changes.put_into(std::fs::read(&path)?));
        return request.respond(page.with_header(header("Content-Type", &kind_of(&path))).with_header(header("Cache-Control", "no-store")));
    }
    let mut file = File::open(&path)?;
    let size = file.metadata()?.len();
    let mut headers = vec![
        header("Content-Type", &kind_of(&path)),
        header("Accept-Ranges", "bytes"),
        // The next one that is served has other files under the same names.
        header("Cache-Control", "no-store"),
    ];
    let asked = request.headers().iter().find(|header| header.field.equiv("Range"));
    let parts = asked.map(|asked| http_range_header::parse_range_header(asked.value.as_str()).and_then(|range| range.validate(size)));
    let (code, start, length) = match parts {
        None => (200, 0, size),
        Some(Ok(parts)) if parts.len() == 1 => {
            let (start, end) = (*parts[0].start(), *parts[0].end());
            headers.push(header("Content-Range", &format!("bytes {start}-{end}/{size}")));
            (206, start, end - start + 1)
        }
        // Several parts at once may be answered with the whole file.
        Some(Ok(_)) => (200, 0, size),
        Some(Err(_)) => return request.respond(empty(416).with_header(header("Content-Range", &format!("bytes */{size}")))),
    };
    file.seek(SeekFrom::Start(start))?;
    request.respond(Response::new(StatusCode(code), headers, file.take(length), Some(length as usize), None))
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::net::TcpStream;

    use super::*;

    #[test]
    fn a_page_gets_parts_of_files_and_nothing_outside_its_folder() {
        let folder = std::env::temp_dir().join(format!("hex-serve-test-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("game/cooked")).unwrap();
        for (path, text) in [("secret.txt", "secret"), ("game/index.html", "page"), ("game/cooked/a.hmesh", "0123456789")] {
            std::fs::write(folder.join(path), text).unwrap();
        }
        let served = Served::new(&folder.join("game"), false).unwrap();
        let host = served.address.trim_start_matches("http://").trim_end_matches('/').to_owned();
        let ask = |what: &str, more: &str| {
            let mut stream = TcpStream::connect(&host).unwrap();
            write!(stream, "{what} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n{more}\r\n").unwrap();
            let mut said = String::new();
            stream.read_to_string(&mut said).unwrap();
            let (head, body) = said.split_once("\r\n\r\n").unwrap();
            (head.to_lowercase(), body.to_owned())
        };
        let (head, body) = ask("GET /?a=b", "");
        assert!(head.contains(" 200 ") && head.contains("text/html"), "{head}");
        assert_eq!(body, "page");
        let (head, body) = ask("GET /cooked/a.hmesh", "Range: bytes=2-4\r\n");
        assert!(head.contains(" 206 ") && head.contains("content-range: bytes 2-4/10"), "{head}");
        assert_eq!(body, "234");
        assert_eq!(ask("GET /cooked/a.hmesh", "Range: bytes=7-\r\n").1, "789");
        assert!(ask("GET /cooked/a.hmesh", "Range: bytes=20-30\r\n").0.contains(" 416 "));
        for outside in ["/../secret.txt", "/cooked/../../secret.txt", "/..\\secret.txt", "/%2e%2e/secret.txt", "//secret.txt", "/C:/Windows/win.ini", "/none"] {
            let (head, body) = ask(&format!("GET {outside}"), "");
            assert!(head.contains(" 404 "), "{outside}\n{head}");
            assert!(!body.contains("secret"), "{outside}");
        }
        assert!(ask("POST /", "Content-Length: 0\r\n").0.contains(" 405 "));
        drop(served);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_page_is_loaded_again_when_a_file_changes() {
        let folder = tempfile::tempdir().unwrap();
        let write = |name: &str, text: &str| {
            let path = folder.path().join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        write("index.html", "<h1>Shop</h1>\n");
        write("style.css", "h1 { color: red; }");
        write("about us/index.html", "about");
        write(".env", "secret");
        let served = Served::new(folder.path(), true).unwrap();
        let host = served.address.trim_start_matches("http://").trim_end_matches('/').to_owned();
        let ask_as = |host_said: &str, path: &str| {
            let mut stream = TcpStream::connect(&host).unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
            write!(stream, "GET {path} HTTP/1.1\r\nHost: {host_said}\r\nConnection: close\r\n\r\n").unwrap();
            let mut said = String::new();
            stream.read_to_string(&mut said).unwrap();
            said
        };
        let ask = |path: &str| ask_as(&host, path);
        let page = ask("/");
        assert!(page.contains("<h1>Shop</h1>\n<script>") && page.contains("text/html"), "{page}");
        let css = ask("/style.css");
        assert!(css.contains("text/css") && css.ends_with("red; }"), "{css}");
        assert!(ask("/about%20us/").contains("about<script>"));
        assert!(ask("/about%20us").contains("Location: /about%20us/"));
        assert!(ask("/.env").contains(" 404 ") && !ask("/.env").contains("secret"));
        assert!(ask_as("shop.example:80", "/").contains(" 403 "), "another name for this machine");

        let known = page.split_once("since=").and_then(|(_, rest)| rest.split_once('"')).unwrap().0.to_owned();
        std::thread::scope(|scope| {
            let waits = scope.spawn(|| ask(&format!("{CHANGES}{known}")));
            std::thread::sleep(Duration::from_millis(100));
            write("style.css", "h1 { color: blue; }");
            let said = waits.join().unwrap();
            assert!(said.contains(" 200 ") && !said.ends_with(&format!("\r\n{known}")), "{said}");
        });
    }
}
