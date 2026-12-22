//! Single-instance hand-over (C# `DawnProgram` / `HexLaunch`): starting Hex while one is running
//! gives the running one the files and the folder asked for, brings its window to the front, and
//! the new process leaves.
//!
//! The running Hex listens on a loopback TCP port and writes `instance.json` (port and a token)
//! into its user data folder. A new Hex reads that file, connects, sends one JSON line with the
//! token and what was asked for, and waits for `ok`. If nothing answers (a stale file after a
//! crash) it starts as the instance itself.
//!
//! Bypassed by `--window`, `--new-window` / `-n`, `--fresh`, `--mcp`, `--exit`, and by
//! `HEX_NO_SINGLE_INSTANCE`; those start a window of their own which is never the one others
//! hand over to.

use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};

use super::HexApp;
use super::args::{FileArg, LaunchOptions};

/// The file in the data folder the running Hex writes its port and token to.
const INSTANCE_FILE: &str = "instance.json";
/// How long a new Hex waits for the running one.
const HANDOVER_TIMEOUT: Duration = Duration::from_millis(1500);
/// How long it waits for the port to answer at all. The system accepts on loopback at once, also
/// for a busy Hex, so anything longer is a file left behind by one that crashed.
const CONNECT_TIMEOUT: Duration = Duration::from_millis(200);
/// The largest request a running Hex reads (a command line, not a document).
const MAX_REQUEST: usize = 256 * 1024;

fn instance_path() -> Option<PathBuf> {
    super::session::rust_hex_data_dir().map(|dir| dir.join(INSTANCE_FILE))
}

/// Whether this launch is one that never hands over nor is handed to: `--window`, `--new-window`,
/// `-n`, `--fresh`, `--mcp`, `--exit`, or `HEX_NO_SINGLE_INSTANCE`.
pub fn bypassed<I, S>(raw_args: I, options: &LaunchOptions) -> bool
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    if options.own_window || options.fresh || options.mcp || options.exit_after {
        return true;
    }
    if std::env::var_os("HEX_NO_SINGLE_INSTANCE").is_some() {
        return true;
    }
    raw_args.into_iter().any(|arg| {
        let arg = arg.as_ref().to_ascii_lowercase();
        arg == "--new-window" || arg == "-n"
    })
}

fn request_for(token: &str, options: &LaunchOptions) -> Value {
    let files: Vec<Value> = options
        .files
        .iter()
        .map(|f| {
            json!({
                "path": f.path.to_string_lossy(),
                "line": f.line,
                "column": f.column,
            })
        })
        .collect();
    json!({
        "token": token,
        "folder": options.folder.as_ref().map(|p| p.to_string_lossy().into_owned()),
        "files": files,
    })
}

/// Hands this launch's folder and files to a running Hex. `true` when one took them and this
/// process should exit; `false` when none answered and this one should start its own window.
pub fn hand_over(options: &LaunchOptions) -> bool {
    let Some(path) = instance_path() else {
        return false;
    };
    let Ok(text) = std::fs::read_to_string(&path) else {
        return false;
    };
    let Ok(info) = serde_json::from_str::<Value>(&text) else {
        return false;
    };
    let (Some(port), Some(token)) = (
        info.get("port")
            .and_then(Value::as_u64)
            .and_then(|p| u16::try_from(p).ok()),
        info.get("token").and_then(Value::as_str),
    ) else {
        return false;
    };
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(HANDOVER_TIMEOUT));
    let _ = stream.set_write_timeout(Some(HANDOVER_TIMEOUT));
    let line = format!("{}\n", request_for(token, options));
    if stream.write_all(line.as_bytes()).is_err() || stream.flush().is_err() {
        return false;
    }
    let mut reply = String::new();
    BufReader::new(stream).read_line(&mut reply).is_ok() && reply.trim() == "ok"
}

/// What a running Hex was asked for by another one.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Handover {
    pub folder: Option<PathBuf>,
    pub files: Vec<FileArg>,
}

/// The listener of the running Hex.
pub struct SingleInstance {
    listener: TcpListener,
    token: String,
    file: PathBuf,
}

impl SingleInstance {
    /// Listens on a free loopback port and writes `instance.json`. `None` when either fails; Hex
    /// then simply runs without taking hand-overs.
    pub fn start() -> Option<Self> {
        let file = instance_path()?;
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).ok()?;
        listener.set_nonblocking(true).ok()?;
        let port = listener.local_addr().ok()?.port();
        let token = make_token();
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir).ok()?;
        }
        let info = json!({ "port": port, "token": token, "pid": std::process::id() });
        std::fs::write(&file, info.to_string()).ok()?;
        Some(Self {
            listener,
            token,
            file,
        })
    }

    /// The hand-overs that arrived since the last call (never blocks).
    pub fn poll(&mut self) -> Vec<Handover> {
        let mut found = Vec::new();
        while let Ok((stream, _)) = self.listener.accept() {
            if let Some(handover) = self.serve(stream) {
                found.push(handover);
            }
        }
        found
    }

    fn serve(&self, mut stream: TcpStream) -> Option<Handover> {
        // Accepted sockets are blocking again whatever the listener is; a slow client must not stall a frame.
        let _ = stream.set_nonblocking(false);
        let _ = stream.set_read_timeout(Some(Duration::from_millis(250)));
        let _ = stream.set_write_timeout(Some(Duration::from_millis(250)));
        let mut line = String::new();
        let read = {
            let mut reader = BufReader::new(std::io::Read::take(&stream, MAX_REQUEST as u64));
            reader.read_line(&mut line)
        };
        if read.is_err() {
            return None;
        }
        let request: Value = serde_json::from_str(line.trim()).ok()?;
        if request.get("token").and_then(Value::as_str) != Some(self.token.as_str()) {
            return None;
        }
        let handover = Handover {
            folder: request
                .get("folder")
                .and_then(Value::as_str)
                .map(PathBuf::from),
            files: request
                .get("files")
                .and_then(Value::as_array)
                .map(|files| {
                    files
                        .iter()
                        .filter_map(|f| {
                            let path = f.get("path").and_then(Value::as_str)?;
                            let number =
                                |key: &str| f.get(key).and_then(Value::as_u64).map(|n| n as usize);
                            Some(FileArg {
                                path: PathBuf::from(path),
                                line: number("line"),
                                column: number("column"),
                            })
                        })
                        .collect()
                })
                .unwrap_or_default(),
        };
        let _ = stream.write_all(b"ok\n");
        Some(handover)
    }
}

impl Drop for SingleInstance {
    fn drop(&mut self) {
        // Only the file this instance wrote: another Hex may have taken over the name since.
        let ours = std::fs::read_to_string(&self.file)
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .and_then(|v| v.get("token").and_then(Value::as_str).map(str::to_owned));
        if ours.as_deref() == Some(self.token.as_str()) {
            let _ = std::fs::remove_file(&self.file);
        }
    }
}

/// A token another process cannot guess without reading the user's own data folder.
fn make_token() -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    let mut out = String::new();
    for salt in 0..4u64 {
        let mut hasher = RandomState::new().build_hasher();
        hasher.write_u64(salt);
        hasher.write_u32(std::process::id());
        if let Ok(now) = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
            hasher.write_u128(now.as_nanos());
        }
        out.push_str(&format!("{:016x}", hasher.finish()));
    }
    out
}

/// Keeps `path` readable as a folder or file the way the command line would have it.
fn existing(path: &Path) -> bool {
    path.exists()
}

impl HexApp {
    /// Starts listening once the first frame is up, and opens what other launches handed over.
    pub(super) fn single_instance_tick(
        &mut self,
        queue: Option<&horizon::desktop::DesktopCommandQueue>,
    ) {
        if !self.single_instance_started {
            self.single_instance_started = true;
            let o = &self.options;
            let skip = o.own_window
                || o.fresh
                || o.mcp
                || o.exit_after
                || o.show_help
                || o.show_version
                || std::env::var_os("HEX_NO_SINGLE_INSTANCE").is_some();
            if !skip {
                self.single_instance = SingleInstance::start();
            }
        }
        let Some(instance) = self.single_instance.as_mut() else {
            return;
        };
        let handovers = instance.poll();
        if handovers.is_empty() {
            return;
        }
        for handover in handovers {
            if let Some(folder) = handover.folder.filter(|f| existing(f)) {
                self.open_folder(folder);
            }
            for file in handover.files {
                self.open_file_at(
                    file.path,
                    file.line.map(|l| l.saturating_sub(1)),
                    file.column.map(|c| c.saturating_sub(1)),
                );
            }
        }
        if let Some(queue) = queue {
            queue.set_minimized(false);
            queue.bring_to_front();
        }
    }
}
