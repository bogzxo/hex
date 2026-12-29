//! Running one turn of a chat without ever blocking the window: a program (`claude`, `codex`, `agy`) that stays with
//! its chat, see [`super::lasting`], or HTTP to a llama.cpp server on this machine. What it says becomes
//! [`DriverEvent`]s on a channel that the host drains once a frame.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};

use super::lasting::{Lasting, Question, Reply, Shared};
use super::local::{self, Talk, Teller};
use super::model::{ChatState, PermissionMode, PlanItem, PlanState, ProviderKind};
use super::models::{Command, Model};
use super::providers::{self, LocalCheck, LocalSetup};
use super::steps::Step;
use super::undo::Reading;

/// So long a message waits at most until the project before it has been read.
pub(super) const TO_READ: Duration = Duration::from_secs(10);

/// What a turn says as it goes.
#[derive(Debug, Clone, PartialEq)]
pub enum DriverEvent {
    /// What the person said is on its way to the program, which may have been started for it.
    Heard,
    /// Words from the agent, a whole paragraph or answer.
    Text(String),
    /// More of the words that came last, from a program that says them piece by piece.
    MoreText(String),
    /// What the agent is using: `Edit src/main.rs`, `Run cargo test`.
    Tool(String),
    /// It calls a tool of Hex, which tells about that itself. `says` is what the row of such a call says as it begins.
    HexTool {
        tool: String,
        says: String,
    },
    /// The agent changed a file.
    Change {
        path: String,
        tool: String,
        old: String,
        new: String,
    },
    /// The agent's plan, whole, each time it says it.
    Plan(Vec<PlanItem>),
    /// The agent program's id of the conversation, to carry on with.
    Session(String),
    Cost(f64),
    /// What one request to the model took.
    Used(Used),
    /// Hex's own line: the server is starting, and so on.
    Notice(String),
    /// The maker's service didn't answer, and the program asks it again. The next one of these takes the place of the last.
    Retry(String),
    /// The turn could not run, or the program said it failed.
    Failed(String),
    /// What the person can choose from there.
    Models(Vec<Model>),
    /// The model that answers, as the program calls it, whether the person has chosen one or not.
    Uses(String),
    /// The commands that a message to it can begin with.
    Commands(Vec<Command>),
    /// Nobody is signed in there, so nothing was asked.
    SignedOut,
    /// The program waits for the person.
    Asks(Question),
    /// The question of this number needs no answer any more.
    Withdrawn(u64),
    /// The program has started an agent of its own for a part of the work, which it calls `id` from now on. `of` is the agent that
    /// did it, if it wasn't the one that the person talks with. Empty words are those that the program doesn't say.
    HelperBegan {
        id: String,
        of: Option<String>,
        name: String,
        task: String,
    },
    /// What happens in the agent of this name.
    Of(String, Box<DriverEvent>),
    /// That agent is over, and this is its answer, where the program says it. A turn doesn't end before those that it has started.
    HelperEnded {
        id: String,
        state: ChatState,
        answer: Option<String>,
    },
    /// The turn is over. Always the last event.
    Finished {
        code: Option<i32>,
    },
}

/// How the programs call the tools of Hex.
const OF_HEX: &str = "mcp__hex__";

impl DriverEvent {
    #[must_use]
    pub fn hex_tool(tool: &str, arguments: &Map<String, Value>) -> Self {
        Self::HexTool { tool: tool.to_owned(), says: Step::begins(0, tool, arguments).says }
    }
}

/// What a request to a model took, in tokens.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Used {
    /// Read for the first time, and written. What was read again from the maker's cache isn't in it.
    pub tokens: u64,
    /// Read again from the maker's cache.
    pub again: u64,
    /// How many tokens the conversation has now, and how many fit. 0 where the program doesn't say it.
    pub context: u64,
    pub fits: u64,
}

/// How a program that Hex starts reaches the tools of Hex.
#[derive(Clone)]
pub struct ToolsAccess {
    /// Hex itself, which offers them when it is started with `--mcp`.
    pub program: PathBuf,
    /// A file that names it for Claude Code. Nothing in it is secret.
    pub config: PathBuf,
    /// Where the window listens.
    pub address: String,
    /// Says there which chat calls. It goes on in the environment, where no other user can read it.
    pub ticket: String,
    /// The person trusts the folder, so what it says to agents counts.
    pub trusted: bool,
}

impl std::fmt::Debug for ToolsAccess {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ToolsAccess").field("program", &self.program).finish_non_exhaustive()
    }
}

/// Lets the window have a frame soon, because something was said.
pub type Wake = Arc<dyn Fn() + Send + Sync>;

/// Everything a turn needs.
#[derive(Debug, Clone)]
pub struct TurnRequest {
    pub provider: ProviderKind,
    /// The program of the provider (unused for the local one).
    pub program: Option<PathBuf>,
    pub prompt: String,
    /// What is asked instead when the program doesn't know `session` any more, the prompt with the words before it.
    pub anew: String,
    pub folder: PathBuf,
    /// Empty for the program's own choice.
    pub model: String,
    pub mode: PermissionMode,
    pub session: Option<String>,
    /// The way to Hex's own tools, for a program that Hex starts.
    pub tools: Option<ToolsAccess>,
    /// What was said before in this chat, for providers that have no session of their own.
    pub history: Vec<(String, String)>,
    pub local: LocalSetup,
    /// How hard the agent thinks: `low`, `medium`, `high`, empty for the program's own choice.
    pub effort: String,
    /// The project before this turn. Nobody hears the prompt until it has been read, or a command could change a file before
    /// Hex knows what was in it.
    pub before: Option<Reading>,
    /// The folder for the temporary files of the chat.
    pub temp: Option<PathBuf>,
}

/// Who answers in a turn.
enum With {
    /// The model on this computer.
    Local(Arc<Talk>),
    Program(Arc<Shared>),
}

/// A turn that is running.
pub struct Turn {
    events: Receiver<DriverEvent>,
    with: With,
    done: bool,
}

impl Turn {
    /// What came since the last call. After [`DriverEvent::Finished`] the turn is [`Turn::is_done`].
    pub fn poll(&mut self) -> Vec<DriverEvent> {
        if let With::Program(program) = &self.with {
            program.look();
        }
        let mut out = Vec::new();
        while !self.done {
            match self.events.try_recv() {
                Ok(event) => {
                    self.done = matches!(event, DriverEvent::Finished { .. });
                    out.push(event);
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.done = true;
                    out.push(DriverEvent::Finished { code: None });
                }
            }
        }
        out
    }

    pub fn is_done(&self) -> bool {
        self.done
    }

    /// Stops the turn. A program that stays with its chat only stops its work, and is ended when it doesn't.
    pub fn stop(&self) {
        match &self.with {
            With::Local(talk) => talk.stop(),
            With::Program(program) => program.stop(),
        }
    }

    /// Says something while the agent works. `false` when it can't hear that.
    pub fn say(&self, request: &TurnRequest) -> bool {
        match &self.with {
            With::Local(talk) => talk.say(&request.prompt),
            With::Program(program) => program.say(request),
        }
    }

    /// The person's answer to [`DriverEvent::Asks`].
    pub fn answer(&self, question: u64, reply: &Reply) {
        if let With::Program(program) = &self.with {
            program.answer(question, reply);
        }
    }

    /// Stops one of the agents that the program has started itself, or says something to it. `false` when it can't do that.
    pub fn to_helper(&self, id: &str, says: Option<&str>) -> bool {
        matches!(&self.with, With::Program(program) if program.to_helper(id, says))
    }

    /// What the agent may do changed while it works.
    pub fn mode(&self, mode: PermissionMode) {
        if let With::Program(program) = &self.with {
            program.mode(mode);
        }
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        if !self.done {
            self.stop();
        }
    }
}

impl std::fmt::Debug for Turn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Turn")
            .field("done", &self.done)
            .finish_non_exhaustive()
    }
}

/// Starts a turn. `program` is the one that stays with the chat. It goes on when it fits, or makes room for another.
pub fn start_turn(request: TurnRequest, program: &mut Option<Lasting>, wake: Option<Wake>) -> Turn {
    if request.provider != ProviderKind::Local {
        let (events, shared) = program.as_mut().and_then(|there| there.next(&request)).unwrap_or_else(|| {
            let (lasting, events, shared) = Lasting::start(&request, wake);
            // The one before ends as this takes its place.
            *program = Some(lasting);
            (events, shared)
        });
        return Turn { events, with: With::Program(shared), done: false };
    }
    let (tx, rx) = mpsc::channel();
    let talk = Arc::new(Talk::new());
    let turn = Turn { events: rx, with: With::Local(Arc::clone(&talk)), done: false };
    let _ = thread::Builder::new()
        .name("agent-turn".to_owned())
        .spawn(move || {
            if let Some(before) = &request.before {
                before.wait(TO_READ);
            }
            local::run(&request, &Teller { events: tx, wake }, &talk);
        });
    turn
}

/// The turn that a program began by itself, if it did.
pub fn began_by_itself(program: &Lasting) -> Option<Turn> {
    let (events, shared) = program.began_by_itself()?;
    Some(Turn { events, with: With::Program(shared), done: false })
}

pub(super) fn kill_tree(child: &mut Child) {
    // A turn is stopped, dropped, and noticed as stopped by its own thread: the first one kills.
    if matches!(child.try_wait(), Ok(Some(_))) {
        return;
    }
    #[cfg(windows)]
    {
        let pid = child.id().to_string();
        let _ = horizon_tooling::process::hidden("taskkill")
            .args(["/PID", &pid, "/T", "/F"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let _ = child.kill();
}

/// How much an agent is to think, as one plain word. `None` leaves it to the program.
pub fn effort_word(effort: &str) -> Option<String> {
    let word = effort.trim().to_ascii_lowercase();
    let is_word = (1..=16).contains(&word.len()) && word.bytes().all(|byte| byte.is_ascii_lowercase());
    is_word.then_some(word)
}

fn str_of<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

/// What a tool use of Claude Code says: a row, and for the editing tools a change.
pub(super) fn tool_use(name: &str, input: &Value) -> Vec<DriverEvent> {
    let mut out = Vec::new();
    let path = str_of(input, "file_path")
        .or_else(|| str_of(input, "path"))
        .unwrap_or("");
    match name {
        "Edit" | "MultiEdit" | "Write" | "NotebookEdit" => {
            out.push(DriverEvent::Tool(
                format!("{name} {path}").trim().to_owned(),
            ));
            if name == "MultiEdit" {
                for edit in input
                    .get("edits")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    out.push(DriverEvent::Change {
                        path: path.to_owned(),
                        tool: name.to_owned(),
                        old: str_of(edit, "old_string").unwrap_or("").to_owned(),
                        new: str_of(edit, "new_string").unwrap_or("").to_owned(),
                    });
                }
            } else {
                out.push(DriverEvent::Change {
                    path: path.to_owned(),
                    tool: name.to_owned(),
                    old: str_of(input, "old_string").unwrap_or("").to_owned(),
                    new: str_of(input, "new_string")
                        .or_else(|| str_of(input, "content"))
                        .unwrap_or("")
                        .to_owned(),
                });
            }
        }
        "TodoWrite" => {
            let items: Vec<PlanItem> = input
                .get("todos")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(|todo| PlanItem {
                    text: str_of(todo, "content").unwrap_or("").to_owned(),
                    state: match str_of(todo, "status") {
                        Some("completed") => PlanState::Done,
                        Some("in_progress") => PlanState::Active,
                        _ => PlanState::Pending,
                    },
                })
                .collect();
            out.push(DriverEvent::Tool("TodoWrite".to_owned()));
            out.push(DriverEvent::Plan(items));
        }
        hex if hex.starts_with(OF_HEX) => out.push(DriverEvent::hex_tool(&hex[OF_HEX.len()..], input.as_object().unwrap_or(&Map::new()))),
        // Claude Code looks up how its own tools are called, which says nothing about the work.
        "ToolSearch" => {}
        "Bash" | "PowerShell" => out.push(DriverEvent::Tool(format!(
            "Run {}",
            str_of(input, "command")
                .unwrap_or("")
                .lines()
                .next()
                .unwrap_or("")
        ))),
        "Read" | "Glob" | "Grep" => {
            let what = if path.is_empty() {
                str_of(input, "pattern").unwrap_or("")
            } else {
                path
            };
            out.push(DriverEvent::Tool(
                format!("{name} {what}").trim().to_owned(),
            ));
        }
        other => out.push(DriverEvent::Tool(other.to_owned())),
    }
    out
}

// ---------------------------------------------------------------------------------------------
// The local provider: llama.cpp's server

/// The llama-server Hex started and its port, kept between turns and ended when Hex quits.
static LOCAL_SERVER: Mutex<Option<(Child, u16)>> = Mutex::new(None);
/// How long a model may take to load.
const LOADS: Duration = Duration::from_secs(90);

/// Ends the llama-server this Hex started, if there is one.
pub fn shutdown_local() {
    // Taken out first, so that nobody waits for its end who only asks whether there is one.
    let held = LOCAL_SERVER.lock().ok().and_then(|mut held| held.take());
    if let Some((mut child, _)) = held {
        kill_tree(&mut child);
        let _ = child.wait();
    }
}

/// Whether this Hex has started a llama-server that still runs.
pub fn has_local() -> bool {
    LOCAL_SERVER.lock().is_ok_and(|mut held| held.as_mut().is_some_and(|(child, _)| matches!(child.try_wait(), Ok(None))))
}

/// Starts the server for `model`, unless the one of an earlier call is still loading on the same port.
fn start_local(local: &LocalSetup, server: &Path, model: &Path, port: u16, cancel: &AtomicBool) -> Result<(), String> {
    let mut held = LOCAL_SERVER.lock().map_err(|_| "Llama.cpp stopped: lost connection to the llama-server process.".to_owned())?;
    // Asked while nobody else can end or start one, so a server never begins after it was stopped.
    if cancel.load(Ordering::SeqCst) {
        return Err("stopped".to_owned());
    }
    if let Some((mut child, its_port)) = held.take()
        && matches!(child.try_wait(), Ok(None))
    {
        if its_port == port {
            *held = Some((child, its_port));
            return Ok(());
        }
        kill_tree(&mut child);
        let _ = child.wait();
    }
    let child = providers::command_for(server)
        .args(local.server_arguments(model, port))
        .current_dir(server.parent().unwrap_or(Path::new(".")))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Llama.cpp stopped: can't start llama-server: {e}"))?;
    *held = Some((child, port));
    Ok(())
}

/// Makes sure a llama.cpp server answers on the port, starting the one Hex was set up with when it can. `notice` hears what
/// is going on while the model loads. It blocks as long as that takes, so call it off the window's thread.
pub fn ensure_local(local: &LocalSetup, notice: &dyn Fn(String), cancel: &AtomicBool) -> Result<u16, String> {
    let port = if local.port == 0 { providers::LLAMA_PORT } else { local.port };
    let started = Instant::now();
    let (server, model) = match providers::check_local(local) {
        LocalCheck::Broken(why) => return Err(why),
        LocalCheck::Running => {
            // It listens before its model is loaded, and says so.
            while http_get(port, "/health").is_some_and(|(status, _)| status == 503) && started.elapsed() < LOADS {
                if cancel.load(Ordering::SeqCst) {
                    return Err("stopped".to_owned());
                }
                thread::sleep(Duration::from_millis(500));
            }
            return Ok(port);
        }
        LocalCheck::Startable { server, model } => (server, model),
    };
    notice("Starting llama-server...".to_owned());
    start_local(local, &server, &model, port, cancel)?;
    loop {
        if cancel.load(Ordering::SeqCst) {
            return Err("stopped".to_owned());
        }
        if health_ok(port) {
            return Ok(port);
        }
        if let Ok(mut held) = LOCAL_SERVER.lock() {
            let Some((child, _)) = held.as_mut() else {
                return Err("Llama.cpp stopped: llama-server was stopped while loading the model.".to_owned());
            };
            // The model is bad, or the port was taken.
            if let Ok(Some(status)) = child.try_wait() {
                *held = None;
                return Err(format!("Llama.cpp stopped: llama-server exited ({status}) while loading {}.", model.display()));
            }
        }
        if started.elapsed() > LOADS {
            return Err(format!("Llama.cpp stopped: the server didn't start within {} seconds.", LOADS.as_secs()));
        }
        thread::sleep(Duration::from_millis(500));
    }
}

/// One chat completion from the local llama.cpp server. Blocks: call it off the window's thread.
pub fn local_complete(
    local: &LocalSetup,
    system: &str,
    user: &str,
    temperature: f32,
    max_tokens: u32,
    effort: &str,
    notice: &dyn Fn(String),
    cancel: &AtomicBool,
) -> Result<String, String> {
    let port = ensure_local(local, notice, cancel)?;
    let mut body = json!({
        "messages": [
            { "role": "system", "content": system },
            { "role": "user", "content": user },
        ],
        "stream": false,
        "temperature": temperature,
        "max_tokens": max_tokens,
    });
    if let Some(effort) = effort_word(effort) {
        body["reasoning_effort"] = json!(effort);
    }
    let response = http_post_json(port, "/v1/chat/completions", &body.to_string(), cancel)
        .map_err(|why| format!("Llama.cpp stopped: {why}"))?;
    chat_completion_text(&response)
        .ok_or_else(|| format!("Llama.cpp stopped: unexpected response: {}", short(&response)))
}

fn short(text: &str) -> String {
    let mut s: String = text.chars().take(160).collect();
    if text.chars().count() > 160 {
        s.push('…');
    }
    s
}

/// The answer of an OpenAI-style chat completion.
pub fn chat_completion_text(body: &str) -> Option<String> {
    let value: Value = serde_json::from_str(body).ok()?;
    let text = value
        .pointer("/choices/0/message/content")?
        .as_str()?
        .trim()
        .to_owned();
    (!text.is_empty()).then_some(text)
}

fn health_ok(port: u16) -> bool {
    http_get(port, "/health").is_some_and(|(status, _)| status == 200)
}

/// Asks something that a server answers at once. `None` when it doesn't.
pub(super) fn http_get(port: u16, path: &str) -> Option<(u16, String)> {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_millis(300)).ok()?;
    stream.set_read_timeout(Some(Duration::from_millis(200))).ok()?;
    stream
        .write_all(
            format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
                .as_bytes(),
        )
        .ok()?;
    read_response(&mut stream, &AtomicBool::new(false), Some(Duration::from_secs(2))).ok()
}

/// POSTs JSON and reads the answer. Polls the stop flag while it waits.
fn http_post_json(
    port: u16,
    path: &str,
    body: &str,
    cancel: &AtomicBool,
) -> Result<String, String> {
    post_json_to("127.0.0.1", port, path, body, None, cancel)
}

/// Splits `http://host:port/base` into the host, the port and the path a request goes under. An
/// `https` address is refused: Hex has no TLS of its own to talk it with.
pub fn split_url(url: &str) -> Result<(String, u16, String), String> {
    let url = url.trim();
    let (secure, rest) = if let Some(rest) = url.strip_prefix("http://") {
        (false, rest)
    } else if let Some(rest) = url.strip_prefix("https://") {
        (true, rest)
    } else {
        (false, url)
    };
    if secure {
        return Err(
            "HTTPS isn't supported. Use the HTTP address of a server on your network."
                .to_owned(),
        );
    }
    let (authority, path) = match rest.find('/') {
        Some(at) => (&rest[..at], rest[at..].trim_end_matches('/')),
        None => (rest, ""),
    };
    if authority.is_empty() {
        return Err("empty server address".to_owned());
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) => (
            host,
            port.parse::<u16>()
                .map_err(|_| format!("invalid port: `{port}`"))?,
        ),
        None => (authority, 80),
    };
    Ok((host.to_owned(), port, path.to_owned()))
}

/// POSTs JSON to `base_url` + `path` and reads the answer, with a bearer token when one is given.
/// Blocks: call it off the window's thread. Polls `cancel` while it waits.
pub fn post_json_url(
    base_url: &str,
    path: &str,
    body: &str,
    bearer: Option<&str>,
    cancel: &AtomicBool,
) -> Result<String, String> {
    let (host, port, prefix) = split_url(base_url)?;
    post_json_to(
        &host,
        port,
        &format!("{prefix}{path}"),
        body,
        bearer,
        cancel,
    )
}

fn post_json_to(
    host: &str,
    port: u16,
    path: &str,
    body: &str,
    bearer: Option<&str>,
    cancel: &AtomicBool,
) -> Result<String, String> {
    use std::net::ToSocketAddrs;
    let addr = (host, port)
        .to_socket_addrs()
        .map_err(|e| format!("unknown host {host}: {e}"))?
        .next()
        .ok_or_else(|| format!("unknown host {host}"))?;
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(2))
        .map_err(|e| format!("can't connect to {host}:{port}: {e}"))?;
    stream
        .set_read_timeout(Some(Duration::from_millis(500)))
        .map_err(|e| e.to_string())?;
    let auth = bearer
        .filter(|b| !b.is_empty())
        .map(|b| format!("Authorization: Bearer {b}\r\n"))
        .unwrap_or_default();
    let head = format!(
        "POST {path} HTTP/1.1\r\nHost: {host}:{port}\r\nContent-Type: application/json\r\n{auth}Content-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream
        .write_all(head.as_bytes())
        .map_err(|e| e.to_string())?;
    stream
        .write_all(body.as_bytes())
        .map_err(|e| e.to_string())?;
    let (status, text) = read_response(&mut stream, cancel, None)?;
    if status / 100 == 2 {
        Ok(text)
    } else if status == 401 || status == 403 {
        Err(format!("the server rejected the key ({status})"))
    } else {
        Err(format!("server error {status}: {}", short(&text)))
    }
}

/// Reads an HTTP/1.1 response to its end (it was asked `Connection: close`), de-chunking a chunked
/// body. Gives up when `cancel` is set, or when it takes longer than `most`.
fn read_response(stream: &mut TcpStream, cancel: &AtomicBool, most: Option<Duration>) -> Result<(u16, String), String> {
    let began = Instant::now();
    let mut raw: Vec<u8> = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        if cancel.load(Ordering::SeqCst) {
            return Err("stopped".to_owned());
        }
        if most.is_some_and(|most| began.elapsed() > most) {
            return Err("no response".to_owned());
        }
        match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => raw.extend_from_slice(&buf[..n]),
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                // llama.cpp is thinking; the read timeout is how the stop flag gets looked at
            }
            Err(e) => return Err(e.to_string()),
        }
        if raw.len() > 64 * 1024 * 1024 {
            return Err("the response is too large".to_owned());
        }
    }
    parse_response(&raw)
}

pub fn parse_response(raw: &[u8]) -> Result<(u16, String), String> {
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| "invalid HTTP response".to_owned())?;
    let head = String::from_utf8_lossy(&raw[..split]);
    let mut lines = head.lines();
    let status: u16 = lines
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| "no HTTP status in the response".to_owned())?;
    let chunked = lines.any(|l| {
        let l = l.to_ascii_lowercase();
        l.starts_with("transfer-encoding:") && l.contains("chunked")
    });
    let body = &raw[split + 4..];
    let bytes = if chunked {
        dechunk(body)?
    } else {
        body.to_vec()
    };
    Ok((status, String::from_utf8_lossy(&bytes).into_owned()))
}

fn dechunk(mut body: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    loop {
        let eol = body
            .windows(2)
            .position(|w| w == b"\r\n")
            .ok_or_else(|| "invalid chunk".to_owned())?;
        let size_text = String::from_utf8_lossy(&body[..eol]).into_owned();
        let size = usize::from_str_radix(size_text.split(';').next().unwrap_or("").trim(), 16)
            .map_err(|_| "invalid chunk size".to_owned())?;
        body = &body[eol + 2..];
        if size == 0 {
            return Ok(out);
        }
        if body.len() < size {
            return Err("truncated chunk".to_owned());
        }
        out.extend_from_slice(&body[..size]);
        body = body.get(size + 2..).unwrap_or(&[]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(provider: ProviderKind) -> TurnRequest {
        TurnRequest {
            provider,
            program: None,
            prompt: "hello".into(),
            anew: "before, hello".into(),
            folder: PathBuf::from("."),
            model: String::new(),
            mode: PermissionMode::AcceptEdits,
            session: Some("abc".into()),
            tools: None,
            history: Vec::new(),
            local: LocalSetup::default(),
            effort: String::new(),
            before: None,
            temp: None,
        }
    }

    fn drain(turn: &mut Turn) -> Vec<DriverEvent> {
        let until = Instant::now() + Duration::from_secs(60);
        let mut seen = Vec::new();
        while !turn.is_done() && Instant::now() < until {
            seen.extend(turn.poll());
            thread::sleep(Duration::from_millis(10));
        }
        seen
    }

    #[test]
    fn http_answers_plain_and_chunked() {
        let plain = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nhi";
        assert_eq!(parse_response(plain).unwrap(), (200, "hi".to_owned()));
        let chunked = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n2\r\nde\r\n0\r\n\r\n";
        assert_eq!(parse_response(chunked).unwrap().1, "abcde");
        let body = r#"{"choices":[{"message":{"role":"assistant","content":" Yes. "}}]}"#;
        assert_eq!(chat_completion_text(body).as_deref(), Some("Yes."));
    }

    #[test]
    fn a_missing_program_is_said_not_panicked_on() {
        let mut program = None;
        let mut turn = start_turn(request(ProviderKind::Codex), &mut program, None);
        let seen = drain(&mut turn);
        assert!(
            seen.iter().any(|e| matches!(e, DriverEvent::Failed(why) if why.contains("Codex isn't installed") && why.contains("https://"))),
            "{seen:?}"
        );
    }

    #[test]
    fn a_local_turn_without_its_model_says_what_is_missing() {
        let mut turn = start_turn(TurnRequest {
            local: LocalSetup {
                model: "Z:/gone/m.gguf".into(),
                server: None,
                port: 1,
                ..LocalSetup::default()
            },
            ..request(ProviderKind::Local)
        }, &mut None, None);
        let seen = drain(&mut turn);
        assert!(seen.iter().any(|e| matches!(e, DriverEvent::Failed(why)
            if why.starts_with("Llama.cpp stopped: model not found at Z:/gone/m.gguf."))));
    }

    #[test]
    fn the_effort_pill_reaches_the_agents() {
        assert_eq!(effort_word("High").as_deref(), Some("high"));
        assert_eq!(effort_word("--model x"), None, "it goes among the words a program is started with");
        assert_eq!(effort_word(""), None);
    }
}
