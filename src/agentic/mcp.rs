//! Hex's MCP server for agents (C# `Mcp`): JSON-RPC 2.0 the way MCP speaks it, with the tools an
//! agent needs to look at the workspace Hex has open: `hex_read_file`, `hex_search`, `hex_symbols`,
//! `hex_list_dir` and `hex_open`.
//!
//! Two ways in:
//! * [`run_stdio`]: one JSON message per line on stdin, answers on stdout. This is what
//!   `claude mcp add hex -- hex-ide --mcp` runs, headless, against the folder it was started in.
//! * [`HttpServer`]: the same on `127.0.0.1` for agents Hex started itself. Loopback only, a bearer
//!   token is required (a web page cannot guess it), and a request that carries an `Origin` or a
//!   `Host` other than loopback is refused.
//!
//! Every path an agent gives is resolved inside the workspace folder: `..`, absolute paths outside
//! it and links out of it are refused. Nothing here edits a file.

use std::fs;
use std::io::{self, BufRead, Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use serde_json::{Value, json};

/// The protocol version the server answers `initialize` with.
pub const PROTOCOL_VERSION: &str = "2024-11-05";
const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;
const MAX_READ_LINES: usize = 2000;
const MAX_HITS: usize = 200;
const MAX_REQUEST: usize = 4 * 1024 * 1024;
const SKIPPED_DIRS: &[&str] = &[
    ".git",
    "target",
    "node_modules",
    "bin",
    "obj",
    ".vs",
    ".idea",
    "dist",
    "build",
];

/// The tools and the workspace they work in.
#[derive(Debug, Clone)]
pub struct McpServer {
    root: PathBuf,
    /// Where `hex_open` leaves its requests for the running Hex to take (`open-requests.jsonl`).
    data_dir: Option<PathBuf>,
}

impl McpServer {
    pub fn new(root: impl Into<PathBuf>, data_dir: Option<PathBuf>) -> Self {
        let root = root.into();
        Self {
            root: root.canonicalize().unwrap_or(root),
            data_dir,
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Answers one JSON-RPC message. `None` for a notification, which gets no answer.
    pub fn handle(&self, message: &str) -> Option<String> {
        let request: Value = match serde_json::from_str(message) {
            Ok(v) => v,
            Err(e) => {
                return Some(error_reply(
                    Value::Null,
                    -32700,
                    &format!("parse error: {e}"),
                ));
            }
        };
        let id = request.get("id").cloned();
        let method = request.get("method").and_then(Value::as_str).unwrap_or("");
        let params = request.get("params").cloned().unwrap_or(Value::Null);
        let Some(id) = id else {
            // notifications/initialized, notifications/cancelled: nothing to say
            return None;
        };
        let reply = match method {
            "initialize" => Ok(json!({
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "hex", "version": env!("CARGO_PKG_VERSION") },
                "instructions": "HexRS's view of the open workspace: read, search and outline its files, and open one in the editor."
            })),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({ "tools": tool_list() })),
            "tools/call" => {
                let name = params.get("name").and_then(Value::as_str).unwrap_or("");
                let args = params.get("arguments").cloned().unwrap_or(Value::Null);
                Ok(match self.call(name, &args) {
                    Ok(text) => {
                        json!({ "content": [{ "type": "text", "text": text }], "isError": false })
                    }
                    Err(why) => {
                        json!({ "content": [{ "type": "text", "text": why }], "isError": true })
                    }
                })
            }
            other => Err((-32601, format!("method not found: {other}"))),
        };
        Some(match reply {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }).to_string(),
            Err((code, why)) => error_reply(id, code, &why),
        })
    }

    /// Runs a tool. The error is the text the agent is shown.
    pub fn call(&self, name: &str, args: &Value) -> Result<String, String> {
        match name {
            "hex_read_file" => self.read_file(args),
            "hex_search" => self.search(args),
            "hex_symbols" => self.symbols(args),
            "hex_list_dir" => self.list_dir(args),
            "hex_open" => self.open(args),
            "ask_line_question" => self.ask_line_question(args),
            other => Err(format!("There is no tool called {other}.")),
        }
    }

    /// A path from an agent, inside the workspace or an error.
    pub fn resolve(&self, given: &str) -> Result<PathBuf, String> {
        let given = given.trim();
        if given.is_empty() {
            return Ok(self.root.clone());
        }
        let joined = if Path::new(given).is_absolute() {
            PathBuf::from(given)
        } else {
            self.root.join(given)
        };
        // The given part is looked at, not the joined path: a verbatim root (`\\?\C:\..`) makes
        // `..` an ordinary name to `components()`.
        if Path::new(given)
            .components()
            .any(|c| matches!(c, Component::ParentDir))
        {
            return Err(format!("{given} is outside the workspace."));
        }
        let real = joined
            .canonicalize()
            .map_err(|_| format!("{given} does not exist."))?;
        if real.starts_with(&self.root) {
            Ok(real)
        } else {
            Err(format!("{given} is outside the workspace."))
        }
    }

    fn relative(&self, path: &Path) -> String {
        path.strip_prefix(&self.root)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/")
    }

    fn read_file(&self, args: &Value) -> Result<String, String> {
        let path = self.resolve(str_arg(args, "path")?)?;
        let text = read_text(&path)?;
        let start = int_arg(args, "start_line").unwrap_or(1).max(1);
        let lines: Vec<&str> = text.lines().collect();
        let end = int_arg(args, "end_line")
            .unwrap_or(start + MAX_READ_LINES - 1)
            .min(start + MAX_READ_LINES - 1)
            .min(lines.len());
        if start > lines.len().max(1) {
            return Err(format!(
                "{} has only {} lines.",
                self.relative(&path),
                lines.len()
            ));
        }
        let mut out = String::new();
        for (i, line) in lines.iter().enumerate().take(end).skip(start - 1) {
            out.push_str(&format!("{:>5}  {line}\n", i + 1));
        }
        if end < lines.len() {
            out.push_str(&format!("... {} more lines\n", lines.len() - end));
        }
        Ok(out)
    }

    fn list_dir(&self, args: &Value) -> Result<String, String> {
        let dir = self.resolve(args.get("path").and_then(Value::as_str).unwrap_or(""))?;
        let mut entries: Vec<(bool, String)> = fs::read_dir(&dir)
            .map_err(|e| e.to_string())?
            .filter_map(Result::ok)
            .map(|e| {
                (
                    e.path().is_dir(),
                    e.file_name().to_string_lossy().into_owned(),
                )
            })
            .filter(|(is_dir, name)| !(*is_dir && SKIPPED_DIRS.contains(&name.as_str())))
            .collect();
        entries.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then(a.1.to_lowercase().cmp(&b.1.to_lowercase()))
        });
        Ok(entries
            .iter()
            .map(|(dir, name)| {
                if *dir {
                    format!("{name}/")
                } else {
                    name.clone()
                }
            })
            .collect::<Vec<_>>()
            .join("\n"))
    }

    fn search(&self, args: &Value) -> Result<String, String> {
        let query = str_arg(args, "query")?;
        if query.is_empty() {
            return Err("query is empty.".to_owned());
        }
        let as_regex = args.get("regex").and_then(Value::as_bool).unwrap_or(false);
        let pattern = if as_regex {
            regex::Regex::new(query).map_err(|e| format!("The pattern is not valid: {e}"))?
        } else {
            regex::Regex::new(&regex::escape(query)).map_err(|e| e.to_string())?
        };
        let pattern = if args
            .get("case_sensitive")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            pattern
        } else {
            regex::RegexBuilder::new(pattern.as_str())
                .case_insensitive(true)
                .build()
                .map_err(|e| e.to_string())?
        };
        let within = self.resolve(args.get("path").and_then(Value::as_str).unwrap_or(""))?;
        let extension = args
            .get("extension")
            .and_then(Value::as_str)
            .map(|e| e.trim_start_matches('.').to_lowercase());
        let max = int_arg(args, "max_results")
            .unwrap_or(50)
            .clamp(1, MAX_HITS);
        let mut hits: Vec<String> = Vec::new();
        for file in walk(&within) {
            if let Some(ext) = &extension
                && file
                    .extension()
                    .map(|e| e.to_string_lossy().to_lowercase())
                    .as_deref()
                    != Some(ext.as_str())
            {
                continue;
            }
            let Ok(text) = read_text(&file) else { continue };
            for (i, line) in text.lines().enumerate() {
                if pattern.is_match(line) {
                    let shown: String = line.trim().chars().take(200).collect();
                    hits.push(format!("{}:{}: {shown}", self.relative(&file), i + 1));
                    if hits.len() >= max {
                        hits.push(format!("... stopped at {max} results"));
                        return Ok(hits.join("\n"));
                    }
                }
            }
        }
        if hits.is_empty() {
            Ok("No matches.".to_owned())
        } else {
            Ok(hits.join("\n"))
        }
    }

    fn symbols(&self, args: &Value) -> Result<String, String> {
        let within = self.resolve(args.get("path").and_then(Value::as_str).unwrap_or(""))?;
        let filter = args
            .get("query")
            .and_then(Value::as_str)
            .map(str::to_lowercase);
        let files: Vec<PathBuf> = if within.is_file() {
            vec![within.clone()]
        } else {
            walk(&within).collect()
        };
        let mut out: Vec<String> = Vec::new();
        for file in files {
            let Some(ext) = file.extension().map(|e| e.to_string_lossy().to_lowercase()) else {
                continue;
            };
            let Some(rules) = symbol_rules(&ext) else {
                continue;
            };
            let Ok(text) = read_text(&file) else { continue };
            for (i, line) in text.lines().enumerate() {
                for (kind, re) in &rules {
                    if let Some(caps) = re.captures(line) {
                        let name = &caps[1];
                        if filter
                            .as_ref()
                            .is_none_or(|f| name.to_lowercase().contains(f))
                        {
                            out.push(format!("{}:{}: {kind} {name}", self.relative(&file), i + 1));
                        }
                        break;
                    }
                }
                if out.len() >= 500 {
                    out.push("... stopped at 500 symbols".to_owned());
                    return Ok(out.join("\n"));
                }
            }
        }
        if out.is_empty() {
            Ok("No symbols found.".to_owned())
        } else {
            Ok(out.join("\n"))
        }
    }

    /// Leaves a question for the person, shown beside the line it is about.
    fn ask_line_question(&self, args: &Value) -> Result<String, String> {
        let path = self.resolve(str_arg(args, "path")?)?;
        if !path.is_file() {
            return Err(format!("{} is not a file.", self.relative(&path)));
        }
        let line = int_arg(args, "line").unwrap_or(1).max(1);
        let question: String = str_arg(args, "question")?
            .trim()
            .chars()
            .take(MOST_QUESTION_CHARS)
            .collect();
        if question.is_empty() {
            return Err("Ask something.".to_owned());
        }
        let Some(dir) = &self.data_dir else {
            return Err("No HexRS window is running to ask in.".to_owned());
        };
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let mut file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join(LINE_QUESTIONS))
            .map_err(|e| e.to_string())?;
        let entry = json!({ "path": path.to_string_lossy(), "line": line, "question": question });
        writeln!(file, "{entry}").map_err(|e| e.to_string())?;
        Ok(
            "The question is shown beside the line. The answer comes as the user's next \
            message: stop here and wait for it."
                .to_owned(),
        )
    }

    /// Leaves a request for the running Hex to open a file (at a line).
    fn open(&self, args: &Value) -> Result<String, String> {
        let path = self.resolve(str_arg(args, "path")?)?;
        if !path.is_file() {
            return Err(format!("{} is not a file.", self.relative(&path)));
        }
        let line = int_arg(args, "line").unwrap_or(1).max(1);
        let Some(dir) = &self.data_dir else {
            return Err("No HexRS window is running to open it in.".to_owned());
        };
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let mut file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join(OPEN_REQUESTS))
            .map_err(|e| e.to_string())?;
        let entry = json!({ "path": path.to_string_lossy(), "line": line });
        writeln!(file, "{entry}").map_err(|e| e.to_string())?;
        Ok(format!(
            "Asked HexRS to open {} at line {line}.",
            self.relative(&path)
        ))
    }
}

/// The file `ask_line_question` appends to, in the data folder.
pub const LINE_QUESTIONS: &str = "line-questions.jsonl";
/// The longest question kept, in characters.
const MOST_QUESTION_CHARS: usize = 400;

/// A question an agent put on a line of a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineQuestion {
    pub path: PathBuf,
    /// 1-based.
    pub line: usize,
    pub question: String,
}

/// Takes the questions asked since the last call (the file is emptied).
pub fn take_line_questions(data_dir: &Path) -> Vec<LineQuestion> {
    let file = data_dir.join(LINE_QUESTIONS);
    let Ok(text) = fs::read_to_string(&file) else {
        return Vec::new();
    };
    if text.is_empty() {
        return Vec::new();
    }
    let _ = fs::write(&file, "");
    text.lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter_map(|v| {
            Some(LineQuestion {
                path: PathBuf::from(v.get("path")?.as_str()?),
                line: v.get("line")?.as_u64()? as usize,
                question: v.get("question")?.as_str()?.to_owned(),
            })
        })
        .collect()
}

/// The file `hex_open` appends its requests to, in the data folder.
pub const OPEN_REQUESTS: &str = "open-requests.jsonl";

/// Takes the open requests left since the last call (the file is emptied).
pub fn take_open_requests(data_dir: &Path) -> Vec<(PathBuf, usize)> {
    let file = data_dir.join(OPEN_REQUESTS);
    let Ok(text) = fs::read_to_string(&file) else {
        return Vec::new();
    };
    if text.is_empty() {
        return Vec::new();
    }
    let _ = fs::write(&file, "");
    text.lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter_map(|v| {
            let path = v.get("path")?.as_str()?;
            let line = v.get("line").and_then(Value::as_u64).unwrap_or(1) as usize;
            Some((PathBuf::from(path), line))
        })
        .collect()
}

fn error_reply(id: Value, code: i32, message: &str) -> String {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } }).to_string()
}

fn str_arg<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    args.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("The argument '{key}' is missing."))
}

fn int_arg(args: &Value, key: &str) -> Option<usize> {
    args.get(key).and_then(Value::as_u64).map(|n| n as usize)
}

fn read_text(path: &Path) -> Result<String, String> {
    let meta = fs::metadata(path).map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err(format!("{} is not a file.", path.display()));
    }
    if meta.len() > MAX_FILE_BYTES {
        return Err(format!("{} is larger than 2 MiB.", path.display()));
    }
    let bytes = fs::read(path).map_err(|e| e.to_string())?;
    if bytes.iter().take(8000).any(|b| *b == 0) {
        return Err(format!("{} is not a text file.", path.display()));
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// Every file under `dir` (or `dir` itself), skipping build output and version control.
fn walk(dir: &Path) -> impl Iterator<Item = PathBuf> {
    let mut stack = vec![dir.to_path_buf()];
    let mut found: Vec<PathBuf> = Vec::new();
    while let Some(next) = stack.pop() {
        if next.is_file() {
            found.push(next);
            continue;
        }
        let Ok(entries) = fs::read_dir(&next) else {
            continue;
        };
        let mut names: Vec<PathBuf> = entries.filter_map(Result::ok).map(|e| e.path()).collect();
        names.sort();
        for path in names.into_iter().rev() {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            if path.is_dir() {
                if !SKIPPED_DIRS.contains(&name.as_str()) && !name.starts_with('.') {
                    stack.push(path);
                }
            } else {
                stack.push(path);
            }
        }
        if found.len() > 20_000 {
            break;
        }
    }
    found.into_iter()
}

/// The patterns that find a symbol's name on a line of a language, by extension.
fn symbol_rules(ext: &str) -> Option<Vec<(&'static str, regex::Regex)>> {
    let rules: &[(&str, &str)] = match ext {
        "rs" => &[
            (
                "fn",
                r"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:const\s+|async\s+|unsafe\s+)*fn\s+(\w+)",
            ),
            ("struct", r"^\s*(?:pub(?:\([^)]*\))?\s+)?struct\s+(\w+)"),
            ("enum", r"^\s*(?:pub(?:\([^)]*\))?\s+)?enum\s+(\w+)"),
            ("trait", r"^\s*(?:pub(?:\([^)]*\))?\s+)?trait\s+(\w+)"),
            ("mod", r"^\s*(?:pub(?:\([^)]*\))?\s+)?mod\s+(\w+)"),
        ],
        "cs" => &[
            ("class", r"\b(?:class|record)\s+(\w+)"),
            ("interface", r"\binterface\s+(\w+)"),
            ("enum", r"\benum\s+(\w+)"),
            ("struct", r"\bstruct\s+(\w+)"),
            (
                "method",
                r"^\s*(?:public|private|protected|internal)[\w\s<>\[\],?]*\s(\w+)\s*\(",
            ),
        ],
        "py" => &[
            ("class", r"^\s*class\s+(\w+)"),
            ("def", r"^\s*(?:async\s+)?def\s+(\w+)"),
        ],
        "js" | "ts" | "tsx" | "jsx" => &[
            ("class", r"^\s*(?:export\s+)?(?:default\s+)?class\s+(\w+)"),
            (
                "function",
                r"^\s*(?:export\s+)?(?:default\s+)?(?:async\s+)?function\s*\*?\s*(\w+)",
            ),
            (
                "const",
                r"^\s*(?:export\s+)?const\s+(\w+)\s*=\s*(?:async\s*)?\(",
            ),
        ],
        "go" => &[
            ("func", r"^func\s+(?:\([^)]*\)\s*)?(\w+)"),
            ("type", r"^type\s+(\w+)"),
        ],
        "java" | "kt" => &[
            ("class", r"\b(?:class|interface|enum|object)\s+(\w+)"),
            ("fun", r"\bfun\s+(\w+)"),
        ],
        "c" | "h" | "cpp" | "hpp" | "cc" => &[
            ("class", r"^\s*(?:class|struct)\s+(\w+)"),
            ("function", r"^[\w:<>\*&\s]+\s+\**(\w+)\s*\([^;]*$"),
        ],
        "hor" => &[("component", r"^\s*(\w+)\s*\{")],
        _ => return None,
    };
    Some(
        rules
            .iter()
            .filter_map(|(kind, re)| regex::Regex::new(re).ok().map(|re| (*kind, re)))
            .collect(),
    )
}

/// The tools as `tools/list` says them.
pub fn tool_list() -> Value {
    let path = json!({ "type": "string", "description": "A path inside the workspace, relative to its folder." });
    json!([
        {
            "name": "hex_read_file",
            "description": "Reads a text file of the workspace with line numbers.",
            "inputSchema": { "type": "object", "properties": {
                "path": path, "start_line": { "type": "integer" }, "end_line": { "type": "integer" } },
                "required": ["path"] }
        },
        {
            "name": "hex_search",
            "description": "Searches the text files of the workspace for a string (or a regex).",
            "inputSchema": { "type": "object", "properties": {
                "query": { "type": "string" }, "regex": { "type": "boolean" },
                "case_sensitive": { "type": "boolean" }, "path": path,
                "extension": { "type": "string", "description": "Only files with this extension." },
                "max_results": { "type": "integer" } },
                "required": ["query"] }
        },
        {
            "name": "hex_symbols",
            "description": "Lists the classes, functions and types declared in a file or folder.",
            "inputSchema": { "type": "object", "properties": {
                "path": path, "query": { "type": "string", "description": "Only names containing this." } } }
        },
        {
            "name": "hex_list_dir",
            "description": "Lists the files and folders of a folder of the workspace.",
            "inputSchema": { "type": "object", "properties": { "path": path } }
        },
        {
            "name": "hex_open",
            "description": "Opens a file of the workspace in the HexRS editor, at a line.",
            "inputSchema": { "type": "object", "properties": { "path": path, "line": { "type": "integer" } },
                "required": ["path"] }
        },
        {
            "name": "ask_line_question",
            "description": "Asks the user a short question about one line, shown in the editor's margin with Yes, No and a reply. Use it instead of guessing, then end your turn.",
            "inputSchema": { "type": "object", "properties": {
                "path": path, "line": { "type": "integer" }, "question": { "type": "string" } },
                "required": ["path", "line", "question"] }
        }
    ])
}

/// `{"mcpServers": {"hex": ...}}` for an agent that is started by Hex (`--mcp-config`): the agent
/// runs `exe --mcp` itself, in `folder`.
pub fn stdio_config(exe: &Path) -> String {
    json!({ "mcpServers": { "hex": { "command": exe.to_string_lossy(), "args": ["--mcp"] } } })
        .to_string()
}

/// The line that tells a person how to connect Claude Code (the status bar's MCP hint, C#
/// `noon.mcp_hint`).
pub fn connect_hint(exe: &Path) -> String {
    let name = exe.file_name().map_or_else(
        || "hex-ide".to_owned(),
        |n| n.to_string_lossy().into_owned(),
    );
    format!(
        "the MCP server for agents is up, Claude Code connects with claude mcp add hex -- {name} --mcp"
    )
}

/// Serves MCP on stdin and stdout until stdin closes.
pub fn run_stdio(server: &McpServer) -> io::Result<()> {
    let stdin = io::stdin();
    let mut stdout = io::stdout().lock();
    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        if let Some(reply) = server.handle(&line) {
            writeln!(stdout, "{reply}")?;
            stdout.flush()?;
        }
    }
    Ok(())
}

/// MCP over HTTP on the loopback, for agents Hex started. Stops when dropped.
pub struct HttpServer {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    port: u16,
    token: String,
}

impl std::fmt::Debug for HttpServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HttpServer")
            .field("port", &self.port)
            .finish_non_exhaustive()
    }
}

impl HttpServer {
    /// Binds `127.0.0.1:port` (`0` for any free port) with `token` as the bearer token.
    pub fn start(server: McpServer, port: u16, token: String) -> io::Result<Self> {
        let listener = TcpListener::bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port))?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let stop = Arc::clone(&stop);
            let token = token.clone();
            thread::Builder::new()
                .name("hex-mcp-http".to_owned())
                .spawn(move || {
                    while !stop.load(Ordering::SeqCst) {
                        match listener.accept() {
                            Ok((stream, _)) => {
                                let server = server.clone();
                                let token = token.clone();
                                let _ = thread::Builder::new()
                                    .name("hex-mcp-peer".to_owned())
                                    .spawn(move || serve_connection(stream, &server, &token));
                            }
                            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                                thread::sleep(Duration::from_millis(25))
                            }
                            Err(_) => thread::sleep(Duration::from_millis(100)),
                        }
                    }
                })?
        };
        Ok(Self {
            stop,
            thread: Some(thread),
            port,
            token,
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn token(&self) -> &str {
        &self.token
    }

    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}/mcp", self.port)
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for HttpServer {
    fn drop(&mut self) {
        self.stop();
    }
}

fn serve_connection(mut stream: TcpStream, server: &McpServer, token: &str) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let reply = match read_request(&mut stream) {
        Ok(request) => answer(server, token, &request),
        Err(why) => http_reply(400, &why),
    };
    let _ = stream.write_all(reply.as_bytes());
    let _ = stream.flush();
}

struct HttpRequest {
    method: String,
    headers: Vec<(String, String)>,
    body: String,
}

impl HttpRequest {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

fn read_request(stream: &mut TcpStream) -> Result<HttpRequest, String> {
    let mut raw: Vec<u8> = Vec::new();
    let mut buf = [0u8; 4096];
    let split = loop {
        let n = stream.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            return Err("closed early".to_owned());
        }
        raw.extend_from_slice(&buf[..n]);
        if let Some(at) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            break at;
        }
        if raw.len() > 64 * 1024 {
            return Err("headers too large".to_owned());
        }
    };
    let head = String::from_utf8_lossy(&raw[..split]).into_owned();
    let mut lines = head.lines();
    let method = lines
        .next()
        .and_then(|l| l.split_whitespace().next())
        .unwrap_or("")
        .to_owned();
    let headers: Vec<(String, String)> = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned()))
        .collect();
    let length: usize = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, v)| v.parse().ok())
        .unwrap_or(0);
    if length > MAX_REQUEST {
        return Err("body too large".to_owned());
    }
    let mut body: Vec<u8> = raw[split + 4..].to_vec();
    while body.len() < length {
        let n = stream.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&buf[..n]);
    }
    body.truncate(length);
    Ok(HttpRequest {
        method,
        headers,
        body: String::from_utf8_lossy(&body).into_owned(),
    })
}

fn answer(server: &McpServer, token: &str, request: &HttpRequest) -> String {
    // a browser page can reach the loopback; only a program that was given the token gets in
    if request.header("origin").is_some() {
        return http_reply(403, "a browser origin is not allowed");
    }
    let host_ok = request.header("host").is_some_and(|h| {
        let host = h.rsplit_once(':').map_or(h, |(name, _)| name);
        host == "127.0.0.1" || host.eq_ignore_ascii_case("localhost")
    });
    if !host_ok {
        return http_reply(403, "the host is not the loopback");
    }
    let given = request
        .header("authorization")
        .and_then(|a| a.strip_prefix("Bearer "))
        .unwrap_or("");
    if given.is_empty() || !constant_time_eq(given.as_bytes(), token.as_bytes()) {
        return http_reply(401, "a bearer token is needed");
    }
    if request.method != "POST" {
        return http_reply(405, "POST a JSON-RPC message");
    }
    match server.handle(&request.body) {
        Some(reply) => format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
            reply.len()
        ),
        None => {
            "HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_owned()
        }
    }
}

fn http_reply(status: u16, text: &str) -> String {
    let reason = match status {
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        405 => "Method Not Allowed",
        _ => "Error",
    };
    format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
        text.len()
    )
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// A token for the HTTP server: 128 bits from the clock, the process and the address of a stack
/// variable, hashed twice. Good enough to stop a web page, which cannot read this process.
pub fn make_token() -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    let mut out = String::new();
    for round in 0..2u8 {
        let mut hasher = RandomState::new().build_hasher();
        hasher.write_u8(round);
        hasher.write_u128(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos()),
        );
        hasher.write_u32(std::process::id());
        out.push_str(&format!("{:016x}", hasher.finish()));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workspace() -> (PathBuf, McpServer) {
        let dir = std::env::temp_dir().join(format!(
            "hex-mcp-test-{}-{}",
            std::process::id(),
            make_token()
        ));
        fs::create_dir_all(dir.join("src")).unwrap();
        fs::write(
            dir.join("src/lib.rs"),
            "pub struct Widget;\n\npub fn build_widget() {}\n// needle here\n",
        )
        .unwrap();
        fs::write(dir.join("notes.txt"), "one\ntwo\n").unwrap();
        let server = McpServer::new(&dir, Some(dir.join(".data")));
        (dir, server)
    }

    fn call(server: &McpServer, name: &str, args: Value) -> Value {
        let request = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": { "name": name, "arguments": args } });
        serde_json::from_str(&server.handle(&request.to_string()).unwrap()).unwrap()
    }

    fn text_of(reply: &Value) -> String {
        reply["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    #[test]
    fn it_lists_its_tools_and_answers_initialize() {
        let (dir, server) = workspace();
        let init: Value = serde_json::from_str(
            &server
                .handle(r#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{}}"#)
                .unwrap(),
        )
        .unwrap();
        assert_eq!(init["result"]["serverInfo"]["name"], "hex");
        let list: Value = serde_json::from_str(
            &server
                .handle(r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#)
                .unwrap(),
        )
        .unwrap();
        let names: Vec<&str> = list["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert!(names.contains(&"hex_read_file") && names.contains(&"hex_open"));
        assert!(
            server
                .handle(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#)
                .is_none()
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn read_search_and_symbols_work_inside_the_workspace() {
        let (dir, server) = workspace();
        let read = text_of(&call(
            &server,
            "hex_read_file",
            json!({ "path": "src/lib.rs", "start_line": 3, "end_line": 3 }),
        ));
        assert!(read.contains("    3  pub fn build_widget() {}"), "{read}");
        let found = text_of(&call(&server, "hex_search", json!({ "query": "NEEDLE" })));
        assert!(found.contains("src/lib.rs:4:"), "{found}");
        let symbols = text_of(&call(&server, "hex_symbols", json!({ "path": "src" })));
        assert!(
            symbols.contains("src/lib.rs:1: struct Widget") && symbols.contains("fn build_widget"),
            "{symbols}"
        );
        let listing = text_of(&call(&server, "hex_list_dir", json!({})));
        assert!(
            listing.starts_with("src/") && listing.contains("notes.txt"),
            "{listing}"
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn paths_cannot_leave_the_workspace() {
        let (dir, server) = workspace();
        let reply = call(&server, "hex_read_file", json!({ "path": "../secret.txt" }));
        assert_eq!(reply["result"]["isError"], true);
        assert!(text_of(&reply).contains("outside the workspace"));
        let absolute = call(
            &server,
            "hex_read_file",
            json!({ "path": std::env::temp_dir().to_string_lossy() }),
        );
        assert_eq!(absolute["result"]["isError"], true);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn open_leaves_a_request_for_hex_to_take() {
        let (dir, server) = workspace();
        let reply = call(
            &server,
            "hex_open",
            json!({ "path": "notes.txt", "line": 2 }),
        );
        assert!(text_of(&reply).contains("Asked HexRS to open notes.txt at line 2"));
        let taken = take_open_requests(&dir.join(".data"));
        assert_eq!(taken.len(), 1);
        assert_eq!(taken[0].1, 2);
        assert!(take_open_requests(&dir.join(".data")).is_empty());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn http_needs_the_token_and_refuses_a_browser() {
        let (dir, server) = workspace();
        let mut http = HttpServer::start(server, 0, "sesame".to_owned()).unwrap();
        let post = |headers: &str| -> String {
            let body = r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;
            let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, http.port())).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
            write!(s, "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n{headers}Content-Length: {}\r\n\r\n{body}", http.port(), body.len()).unwrap();
            let mut out = String::new();
            s.read_to_string(&mut out).unwrap();
            out
        };
        assert!(post("").starts_with("HTTP/1.1 401"));
        assert!(post("Authorization: Bearer wrong\r\n").starts_with("HTTP/1.1 401"));
        assert!(
            post("Authorization: Bearer sesame\r\nOrigin: http://evil.example\r\n")
                .starts_with("HTTP/1.1 403")
        );
        let ok = post("Authorization: Bearer sesame\r\n");
        assert!(
            ok.starts_with("HTTP/1.1 200") && ok.contains("\"result\":{}"),
            "{ok}"
        );
        http.stop();
        let _ = fs::remove_dir_all(dir);
    }
}
