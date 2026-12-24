//! Plays a game that was published for the browser on this computer: a web server for one folder, which only programs of this
//! computer reach. It answers requests for parts of a file, because the page fetches large meshes and textures that way.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};

use tiny_http::{Header, Method, Request, Response, Server, StatusCode};

/// As many as a browser asks at once.
const THREADS: usize = 6;

/// The game that is served. It goes on after its dialog is closed, because the page may still need more of it.
static SERVED: Mutex<Option<Served>> = Mutex::new(None);

pub(super) struct Served {
    server: Arc<Server>,
    pub address: String,
}

impl Served {
    pub fn new(folder: &Path) -> Result<Self, String> {
        let server = Arc::new(Server::http("127.0.0.1:0").map_err(|error| error.to_string())?);
        let port = server.server_addr().to_ip().ok_or("The web server has no port")?.port();
        for _ in 0..THREADS {
            let (server, folder) = (server.clone(), folder.to_owned());
            std::thread::spawn(move || {
                while let Ok(request) = server.recv() {
                    // A browser that has gone away needs no answer.
                    _ = answer(request, &folder);
                }
            });
        }
        Ok(Self { server, address: format!("http://127.0.0.1:{port}/") })
    }
}

impl Drop for Served {
    fn drop(&mut self) {
        for _ in 0..THREADS {
            self.server.unblock();
        }
    }
}

/// Serves `folder` in place of the game before and returns its address.
pub(super) fn serve(folder: &Path) -> Result<String, String> {
    let served = Served::new(folder)?;
    let address = served.address.clone();
    *SERVED.lock().unwrap_or_else(|broken| broken.into_inner()) = Some(served);
    Ok(address)
}

/// The file an address names, if it lies in the folder.
fn file_of(folder: &Path, url: &str) -> Option<PathBuf> {
    let name = url.split(['?', '#']).next()?.trim_start_matches('/');
    let name = Path::new(if name.is_empty() { "index.html" } else { name });
    name.components().all(|part| matches!(part, Component::Normal(_))).then(|| folder.join(name))
}

fn kind_of(file: &Path) -> &'static str {
    match file.extension().and_then(|end| end.to_str()) {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript",
        Some("wasm") => "application/wasm",
        Some("json") => "application/json",
        _ => "application/octet-stream",
    }
}

fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name, value).expect("a header of plain letters")
}

fn answer(request: Request, folder: &Path) -> std::io::Result<()> {
    let empty = |code: u16| Response::empty(StatusCode(code));
    if !matches!(request.method(), Method::Get | Method::Head) {
        return request.respond(empty(405));
    }
    let Some(path) = file_of(folder, request.url()).filter(|path| path.is_file()) else {
        return request.respond(empty(404));
    };
    let mut file = File::open(&path)?;
    let size = file.metadata()?.len();
    let mut headers = vec![
        header("Content-Type", kind_of(&path)),
        header("Accept-Ranges", "bytes"),
        // The game published next has other files under the same names.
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
        let served = Served::new(&folder.join("game")).unwrap();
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
        for outside in ["/../secret.txt", "/cooked/../../secret.txt", "/..\\secret.txt", "//secret.txt", "/C:/Windows/win.ini", "/none"] {
            let (head, body) = ask(&format!("GET {outside}"), "");
            assert!(head.contains(" 404 "), "{outside}\n{head}");
            assert!(!body.contains("secret"), "{outside}");
        }
        assert!(ask("POST /", "Content-Length: 0\r\n").0.contains(" 405 "));
        drop(served);
        std::fs::remove_dir_all(folder).unwrap();
    }
}
