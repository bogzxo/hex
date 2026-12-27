//! Running one turn of a chat without ever blocking the window (C# `HexAgentProcess` and the local
//! agent): a program (`claude`, `codex`, `agy`) is started in the workspace folder with the prompt
//! on its stdin, its lines are read on threads and become [`DriverEvent`]s on a channel the host
//! drains once a frame; the local provider talks HTTP to a llama.cpp server on this machine.
//! Stopping a turn kills the program and what it started.

use std::collections::HashSet;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::model::{PermissionMode, PlanItem, PlanState, ProviderKind};
use super::providers::{self, LocalCheck, LocalSetup};

/// What a turn says as it goes.
#[derive(Debug, Clone, PartialEq)]
pub enum DriverEvent {
    /// Words from the agent, a whole paragraph or answer.
    Text(String),
    /// More of the words that came last, from a program that says them piece by piece.
    MoreText(String),
    /// What the agent is using: `Edit src/main.rs`, `Run cargo test`.
    Tool(String),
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
    /// Hex's own line: the server is starting, and so on.
    Notice(String),
    /// The turn could not run, or the program said it failed.
    Failed(String),
    /// The turn is over. Always the last event.
    Finished {
        code: Option<i32>,
    },
}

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
    /// A file that says which MCP servers the agent has (`--mcp-config`).
    pub mcp_config: Option<PathBuf>,
    /// What was said before in this chat, for providers that have no session of their own.
    pub history: Vec<(String, String)>,
    pub local: LocalSetup,
    /// How hard the agent thinks: `low`, `medium`, `high`, empty for the program's own choice.
    pub effort: String,
}

/// A turn that is running.
pub struct Turn {
    events: Receiver<DriverEvent>,
    cancel: Arc<AtomicBool>,
    child: Arc<Mutex<Option<Child>>>,
    done: bool,
}

impl Turn {
    /// What came since the last call. After [`DriverEvent::Finished`] the turn is [`Turn::is_done`].
    pub fn poll(&mut self) -> Vec<DriverEvent> {
        let mut out = Vec::new();
        while let Ok(event) = self.events.try_recv() {
            if matches!(event, DriverEvent::Finished { .. }) {
                self.done = true;
            }
            out.push(event);
        }
        out
    }

    pub fn is_done(&self) -> bool {
        self.done
    }

    /// Stops the turn: the program is killed (and what it started with it on Windows).
    pub fn stop(&self) {
        self.cancel.store(true, Ordering::SeqCst);
        if let Ok(mut child) = self.child.lock()
            && let Some(child) = child.as_mut()
        {
            kill_tree(child);
        }
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        self.stop();
    }
}

impl std::fmt::Debug for Turn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Turn")
            .field("done", &self.done)
            .finish_non_exhaustive()
    }
}

/// Starts a turn on its own thread.
pub fn start_turn(request: TurnRequest) -> Turn {
    let (tx, rx) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let child = Arc::new(Mutex::new(None));
    let turn = Turn {
        events: rx,
        cancel: Arc::clone(&cancel),
        child: Arc::clone(&child),
        done: false,
    };
    let _ = thread::Builder::new()
        .name("agent-turn".to_owned())
        .spawn(move || {
            let code = match request.provider {
                ProviderKind::Local => run_local(&request, &tx, &cancel),
                _ => run_program(&request, &tx, &cancel, &child),
            };
            let _ = tx.send(DriverEvent::Finished { code });
        });
    turn
}

fn kill_tree(child: &mut Child) {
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

/// The arguments a provider's program is run with for one turn. The prompt goes on stdin, see [`program_input`].
pub fn program_arguments(request: &TurnRequest) -> Vec<String> {
    let mut args: Vec<String> = Vec::new();
    match request.provider {
        ProviderKind::ClaudeCode => {
            args.extend(["-p", "--output-format", "stream-json", "--verbose"].map(str::to_owned));
            args.push("--permission-mode".to_owned());
            args.push(request.mode.claude_word().to_owned());
            if !request.model.is_empty() {
                args.push("--model".to_owned());
                args.push(request.model.clone());
            }
            if let Some(effort) = effort_word(&request.effort) {
                args.extend(["--effort", effort].map(str::to_owned));
            }
            if let Some(session) = &request.session {
                args.push("--resume".to_owned());
                args.push(session.clone());
            }
            if let Some(config) = &request.mcp_config {
                args.push("--mcp-config".to_owned());
                args.push(config.display().to_string());
            }
        }
        ProviderKind::Codex => {
            args.extend(["exec", "--json", "--skip-git-repo-check"].map(str::to_owned));
            match request.mode {
                PermissionMode::Plan => args.extend(["--sandbox", "read-only"].map(str::to_owned)),
                PermissionMode::AcceptEdits | PermissionMode::Auto => {
                    args.extend(["--sandbox", "workspace-write"].map(str::to_owned));
                }
                PermissionMode::Bypass => {
                    args.push("--dangerously-bypass-approvals-and-sandbox".to_owned())
                }
            }
            if !request.model.is_empty() {
                args.push("--model".to_owned());
                args.push(request.model.clone());
            }
            if let Some(effort) = effort_word(&request.effort) {
                args.push("-c".to_owned());
                args.push(format!("model_reasoning_effort=\"{effort}\""));
            }
            // The rights stand before `resume`, which refuses them behind it.
            if let Some(session) = &request.session {
                args.extend(["resume".to_owned(), session.clone()]);
            }
            args.push("-".to_owned());
        }
        ProviderKind::Antigravity => {
            args.extend(["--input-format", "stream-json", "--output-format", "stream-json"].map(str::to_owned));
            match request.mode {
                // It refuses whatever it would have to ask for, as Claude Code does.
                PermissionMode::Auto => {}
                PermissionMode::AcceptEdits => args.extend(["--mode", "accept-edits"].map(str::to_owned)),
                PermissionMode::Plan => args.extend(["--mode", "plan"].map(str::to_owned)),
                PermissionMode::Bypass => args.push("--dangerously-skip-permissions".to_owned()),
            }
            if !request.model.is_empty() {
                args.push("--model".to_owned());
                args.push(request.model.clone());
            }
            if let Some(effort) = effort_word(&request.effort) {
                args.extend(["--effort", effort].map(str::to_owned));
            }
            if let Some(session) = &request.session {
                args.push("--conversation".to_owned());
                args.push(session.clone());
            }
        }
        ProviderKind::Local => {}
    }
    args
}

/// What a provider's program reads on its stdin: the prompt, for Antigravity as one line of JSON.
fn program_input(provider: ProviderKind, prompt: &str) -> String {
    match provider {
        ProviderKind::Antigravity => format!("{}\n", json!({ "event": "user", "message": { "content": prompt } })),
        _ => prompt.to_owned(),
    }
}

/// `low`, `medium` or `high` as the composer's pill says it, `None` for Auto or anything else.
pub fn effort_word(effort: &str) -> Option<&'static str> {
    match effort.trim().to_ascii_lowercase().as_str() {
        "low" => Some("low"),
        "medium" => Some("medium"),
        "high" => Some("high"),
        _ => None,
    }
}

/// Runs the turn, a second time with the words said before when the program doesn't know the session any more.
fn run_program(
    request: &TurnRequest,
    tx: &Sender<DriverEvent>,
    cancel: &Arc<AtomicBool>,
    slot: &Arc<Mutex<Option<Child>>>,
) -> Option<i32> {
    let (code, session_gone) = run_once(request, tx, cancel, slot);
    if !session_gone || cancel.load(Ordering::SeqCst) {
        return code;
    }
    let anew = TurnRequest { session: None, prompt: request.anew.clone(), ..request.clone() };
    run_once(&anew, tx, cancel, slot).0
}

/// Whether a program says that it has no such session.
fn says_session_is_gone(text: &str) -> bool {
    text.contains("No conversation found with session ID")
        || text.contains("no rollout found for thread id")
        || (text.contains("conversation \\\"") || text.contains("conversation \"")) && text.contains("not found")
}

/// Runs the program once. Says its exit code, and whether it did nothing because it doesn't know the session.
fn run_once(
    request: &TurnRequest,
    tx: &Sender<DriverEvent>,
    cancel: &Arc<AtomicBool>,
    slot: &Arc<Mutex<Option<Child>>>,
) -> (Option<i32>, bool) {
    let name = request.provider.programs()[0];
    let Some(program) = request.program.clone() else {
        let _ = tx.send(DriverEvent::Failed(format!(
            "{name} isn't installed or isn't on PATH. {}",
            request.provider.install_hint()
        )));
        return (None, false);
    };
    let mut command = providers::command_for(&program);
    command
        .args(program_arguments(request))
        .current_dir(&request.folder)
        .env("MSBUILDDISABLENODEREUSE", "1");
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = match command.spawn() {
        Ok(c) => c,
        Err(e) => {
            let why = if e.kind() == std::io::ErrorKind::NotFound {
                format!(
                    "{name} isn't installed or isn't on PATH. {}",
                    request.provider.install_hint()
                )
            } else {
                format!("{name} couldn't be started, {e}")
            };
            let _ = tx.send(DriverEvent::Failed(why));
            return (None, false);
        }
    };
    if let Some(mut stdin) = child.stdin.take() {
        // a program that went at once says why on its own output
        let _ = stdin.write_all(program_input(request.provider, &request.prompt).as_bytes());
        drop(stdin);
    }
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    if let Ok(mut held) = slot.lock() {
        *held = Some(child);
    }

    let provider = request.provider;
    let reader = stdout.map(|out| {
        let tx = tx.clone();
        let resumed = request.session.is_some();
        thread::spawn(move || {
            let mut reader = LineReader::new(provider);
            // What a resumed program says went wrong is held back until it is known whether only the session is gone.
            let mut held = Vec::new();
            let mut gone = false;
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                gone |= resumed && says_session_is_gone(&line);
                for event in reader.read(&line) {
                    if resumed && matches!(event, DriverEvent::Failed(_)) {
                        held.push(event);
                    } else {
                        let _ = tx.send(event);
                    }
                }
            }
            (held, gone)
        })
    });
    let errors = stderr.map(|err| {
        thread::spawn(move || {
            let mut text = String::new();
            let _ = BufReader::new(err).take(8192).read_to_string(&mut text);
            text
        })
    });

    // wait for it to end, or to be stopped
    let code = loop {
        if cancel.load(Ordering::SeqCst) {
            if let Ok(mut held) = slot.lock()
                && let Some(child) = held.as_mut()
            {
                kill_tree(child);
                let _ = child.wait();
            }
            break None;
        }
        let status = slot
            .lock()
            .ok()
            .and_then(|mut held| held.as_mut().and_then(|c| c.try_wait().ok().flatten()));
        if let Some(status) = status {
            break status.code();
        }
        thread::sleep(Duration::from_millis(30));
    };
    let (held, gone) = reader.and_then(|reader| reader.join().ok()).unwrap_or_default();
    let stderr_text = errors.and_then(|e| e.join().ok()).unwrap_or_default();
    if request.session.is_some() && code != Some(0) && (gone || says_session_is_gone(&stderr_text)) {
        return (code, true);
    }
    for event in held {
        let _ = tx.send(event);
    }
    if !cancel.load(Ordering::SeqCst)
        && let Some(code) = code
        && code != 0
    {
        let lines: Vec<&str> = stderr_text.lines().collect();
        let tail = lines[lines.len().saturating_sub(4)..].join("\n");
        let mut why = format!("{name} stopped with exit code {code}");
        if !tail.trim().is_empty() {
            why.push_str(&format!(": {}", tail.trim()));
        }
        let _ = tx.send(DriverEvent::Failed(why));
    }
    (code, false)
}

/// Reads the lines of a program one after the other.
struct LineReader {
    provider: ProviderKind,
    /// The step of Antigravity whose words are being said.
    speaking: Option<i64>,
    /// The changes that Codex announced, so that their end isn't taken for another one.
    announced: HashSet<String>,
}

impl LineReader {
    fn new(provider: ProviderKind) -> Self {
        Self { provider, speaking: None, announced: HashSet::new() }
    }

    fn read(&mut self, line: &str) -> Vec<DriverEvent> {
        match serde_json::from_str::<Value>(line.trim()) {
            Ok(value) if self.provider == ProviderKind::Antigravity => self.read_antigravity(&value),
            Ok(value) if self.provider == ProviderKind::Codex && self.is_known_change(&value) => Vec::new(),
            _ => parse_line(self.provider, line),
        }
    }

    /// Whether Codex says for the second time that it changes files.
    fn is_known_change(&mut self, value: &Value) -> bool {
        value.pointer("/item/type").and_then(Value::as_str) == Some("file_change")
            && value.pointer("/item/id").and_then(Value::as_str).is_some_and(|id| !self.announced.insert(id.to_owned()))
    }

    /// The `stream-json` of `agy` (1.6.4): the conversation, words in pieces, tools as they begin and end, the end.
    fn read_antigravity(&mut self, value: &Value) -> Vec<DriverEvent> {
        let mut out = Vec::new();
        if let Some(id) = str_of(value, "conversation_id") {
            out.push(DriverEvent::Session(id.to_owned()));
        }
        if let Some(step) = value.get("step_update") {
            let number = step.get("step_index").and_then(Value::as_i64);
            if let Some(text) = str_of(step, "text_delta").filter(|text| !text.is_empty()) {
                if number.is_some() && self.speaking == number {
                    out.push(DriverEvent::MoreText(text.to_owned()));
                } else if !text.trim().is_empty() {
                    self.speaking = number;
                    out.push(DriverEvent::Text(text.trim_start().to_owned()));
                }
            }
            if str_of(step, "step_type") == Some("tool") {
                match str_of(step, "state") {
                    Some("ACTIVE") => out.extend(antigravity_tool(step)),
                    Some("ERROR") => {
                        let why = step.pointer("/tool_info/error/message").and_then(Value::as_str).unwrap_or("it failed");
                        let name = str_of(step, "tool_name").unwrap_or("tool");
                        out.push(DriverEvent::Notice(format!("{name}: {}", why.lines().next().unwrap_or(why))));
                    }
                    _ => {}
                }
            }
        }
        if let Some(result) = value.get("result")
            && let Some(why) = str_of(result, "error")
        {
            out.push(DriverEvent::Failed(why.to_owned()));
        }
        out
    }
}

/// A tool that Antigravity begins to use. It says the file it is about to change, not what it changes in it.
fn antigravity_tool(step: &Value) -> Vec<DriverEvent> {
    let name = str_of(step, "tool_name").unwrap_or("tool");
    let given = step.pointer("/tool_info/parameters").unwrap_or(&Value::Null);
    let path = ["Path", "TargetFile", "AbsolutePath", "path"].iter().find_map(|key| str_of(given, key)).unwrap_or("");
    let what = str_of(given, "CommandLine").and_then(|command| command.lines().next()).unwrap_or(path);
    let mut out = vec![DriverEvent::Tool(match name {
        "run_command" => format!("Run {what}"),
        _ => format!("{name} {what}").trim().to_owned(),
    })];
    let writes = ["edit_file", "sed_file", "write_to_file", "replace_file_content", "multi_replace_file_content", "delete_file"];
    if writes.contains(&name) && !path.is_empty() {
        out.push(DriverEvent::Change { path: path.to_owned(), tool: name.to_owned(), old: String::new(), new: String::new() });
    }
    out
}

/// What one line of an agent program's JSON output says. A line that is not JSON is text.
pub fn parse_line(provider: ProviderKind, line: &str) -> Vec<DriverEvent> {
    let line = line.trim();
    if line.is_empty() {
        return Vec::new();
    }
    let Ok(value) = serde_json::from_str::<Value>(line) else {
        return vec![DriverEvent::Text(line.to_owned())];
    };
    match provider {
        ProviderKind::Codex => parse_codex(&value),
        _ => parse_claude(&value),
    }
}

fn str_of<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

/// Claude Code's `stream-json`.
fn parse_claude(value: &Value) -> Vec<DriverEvent> {
    let mut out = Vec::new();
    match str_of(value, "type") {
        Some("system") => {
            if let Some(id) = str_of(value, "session_id") {
                out.push(DriverEvent::Session(id.to_owned()));
            }
        }
        Some("assistant") => {
            let content = value.pointer("/message/content").and_then(Value::as_array);
            for block in content.into_iter().flatten() {
                match str_of(block, "type") {
                    Some("text") => {
                        if let Some(text) = str_of(block, "text").filter(|t| !t.trim().is_empty()) {
                            out.push(DriverEvent::Text(text.to_owned()));
                        }
                    }
                    Some("tool_use") => out.extend(tool_use(
                        str_of(block, "name").unwrap_or("tool"),
                        block.get("input").unwrap_or(&Value::Null),
                    )),
                    _ => {}
                }
            }
        }
        Some("result") => {
            if let Some(cost) = value
                .get("total_cost_usd")
                .or_else(|| value.get("cost_usd"))
                .and_then(Value::as_f64)
            {
                out.push(DriverEvent::Cost(cost));
            }
            if value.get("is_error").and_then(Value::as_bool) == Some(true) {
                out.push(DriverEvent::Failed(
                    str_of(value, "result")
                        .unwrap_or("The agent reported an error")
                        .to_owned(),
                ));
            }
        }
        _ => {}
    }
    out
}

/// What a tool use of Claude Code says: a row, and for the editing tools a change.
fn tool_use(name: &str, input: &Value) -> Vec<DriverEvent> {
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
        "Bash" => out.push(DriverEvent::Tool(format!(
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

/// Codex's `exec --json` events.
fn parse_codex(value: &Value) -> Vec<DriverEvent> {
    let mut out = Vec::new();
    let kind = str_of(value, "type").unwrap_or("");
    if kind == "thread.started"
        && let Some(id) = str_of(value, "thread_id")
    {
        out.push(DriverEvent::Session(id.to_owned()));
    }
    if let Some(item) = value.get("item").or_else(|| value.get("msg")) {
        let item_type = str_of(item, "type").unwrap_or("");
        match (kind, item_type) {
            (_, "agent_message") => {
                if let Some(text) = str_of(item, "text").or_else(|| str_of(item, "message")) {
                    out.push(DriverEvent::Text(text.to_owned()));
                }
            }
            ("item.started", "command_execution") => {
                out.push(DriverEvent::Tool(format!(
                    "Run {}",
                    str_of(item, "command").unwrap_or("")
                )));
            }
            // It says so as it begins, while the files still hold what was in them, and once more at the end.
            ("item.started" | "item.completed", "file_change") => {
                for change in item
                    .get("changes")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    let path = str_of(change, "path").unwrap_or("").to_owned();
                    out.push(DriverEvent::Tool(format!("Edit {path}")));
                    out.push(DriverEvent::Change {
                        path,
                        tool: str_of(change, "kind").unwrap_or("edit").to_owned(),
                        old: String::new(),
                        new: String::new(),
                    });
                }
            }
            ("item.started", "mcp_tool_call") => {
                out.push(DriverEvent::Tool(str_of(item, "tool").unwrap_or("tool").to_owned()));
            }
            ("item.completed" | "item.updated", "todo_list") => {
                let items = item
                    .get("items")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .map(|t| PlanItem {
                        text: str_of(t, "text").unwrap_or("").to_owned(),
                        state: if t.get("completed").and_then(Value::as_bool) == Some(true) {
                            PlanState::Done
                        } else {
                            PlanState::Pending
                        },
                    })
                    .collect();
                out.push(DriverEvent::Plan(items));
            }
            _ => {}
        }
    }
    if kind == "error" || kind == "turn.failed" {
        let why = str_of(value, "message")
            .or_else(|| value.pointer("/error/message").and_then(Value::as_str))
            .unwrap_or("The agent reported an error");
        out.push(DriverEvent::Failed(why.to_owned()));
    }
    out
}

// ---------------------------------------------------------------------------------------------
// The local provider: llama.cpp's server

/// The llama-server Hex started, kept between turns and ended when Hex quits.
static LOCAL_SERVER: Mutex<Option<Child>> = Mutex::new(None);

/// Ends the llama-server this Hex started. Call when Hex quits.
pub fn shutdown_local() {
    if let Ok(mut held) = LOCAL_SERVER.lock()
        && let Some(mut child) = held.take()
    {
        kill_tree(&mut child);
        let _ = child.wait();
    }
}

/// Makes sure a llama.cpp server answers on the port, starting the one Hex was set up with when it
/// can. `notice` hears what is going on while the model loads. The error is the words C# says when
/// the server stops (`Llama.cpp stopped: ...`).
pub fn ensure_local(
    local: &LocalSetup,
    notice: &dyn Fn(String),
    cancel: &AtomicBool,
) -> Result<u16, String> {
    let port = if local.port == 0 {
        providers::LLAMA_PORT
    } else {
        local.port
    };
    match providers::check_local(local) {
        LocalCheck::Running => Ok(port),
        LocalCheck::Broken(why) => Err(why),
        LocalCheck::Startable { server, model } => {
            notice("Starting llama-server...".to_owned());
            let mut command = providers::command_for(&server);
            command
                .args(local.server_arguments(&model, port))
                .current_dir(server.parent().unwrap_or(Path::new(".")))
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            match command.spawn() {
                Ok(child) => {
                    if let Ok(mut held) = LOCAL_SERVER.lock() {
                        *held = Some(child);
                    }
                }
                Err(e) => {
                    return Err(format!(
                        "Llama.cpp stopped: llama-server couldn't be started: {e}"
                    ));
                }
            }
            // wait for the model to load, up to ninety seconds
            let started = Instant::now();
            loop {
                if cancel.load(Ordering::SeqCst) {
                    return Err("stopped".to_owned());
                }
                if health_ok(port) {
                    return Ok(port);
                }
                // the server died on its own: the model is bad, or the port was taken
                if let Ok(mut held) = LOCAL_SERVER.lock()
                    && let Some(child) = held.as_mut()
                    && let Ok(Some(status)) = child.try_wait()
                {
                    *held = None;
                    return Err(format!(
                        "Llama.cpp stopped: llama-server ended ({status}) while loading {}.",
                        model.display()
                    ));
                }
                if started.elapsed() > Duration::from_secs(90) {
                    return Err(
                        "Llama.cpp stopped: the server did not come up in 90 seconds.".to_owned(),
                    );
                }
                thread::sleep(Duration::from_millis(500));
            }
        }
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
        .ok_or_else(|| format!("Llama.cpp stopped: it answered with {}", short(&response)))
}

fn run_local(request: &TurnRequest, tx: &Sender<DriverEvent>, cancel: &AtomicBool) -> Option<i32> {
    let notice = |text: String| {
        let _ = tx.send(DriverEvent::Notice(text));
    };
    let port = match ensure_local(&request.local, &notice, cancel) {
        Ok(port) => port,
        Err(why) if why == "stopped" => return None,
        Err(why) => {
            let _ = tx.send(DriverEvent::Failed(why));
            return Some(1);
        }
    };
    let mut messages: Vec<Value> = vec![json!({
        "role": "system",
        "content": "You are an agent inside Hex, helping with the code of the open workspace. Answer plainly."
    })];
    for (role, text) in &request.history {
        messages.push(json!({ "role": role, "content": text }));
    }
    messages.push(json!({ "role": "user", "content": request.prompt }));
    let mut body = json!({ "messages": messages, "stream": false, "temperature": 0.2 });
    if let Some(effort) = effort_word(&request.effort) {
        body["reasoning_effort"] = json!(effort);
    }
    let body = body.to_string();
    match http_post_json(port, "/v1/chat/completions", &body, cancel) {
        Ok(response) => {
            if let Some(text) = chat_completion_text(&response) {
                let _ = tx.send(DriverEvent::Text(text));
                Some(0)
            } else {
                let _ = tx.send(DriverEvent::Failed(format!(
                    "Llama.cpp stopped: it answered with {}",
                    short(&response)
                )));
                Some(1)
            }
        }
        Err(why) => {
            if !cancel.load(Ordering::SeqCst) {
                let _ = tx.send(DriverEvent::Failed(format!("Llama.cpp stopped: {why}")));
            }
            Some(1)
        }
    }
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

fn http_get(port: u16, path: &str) -> Option<(u16, String)> {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_millis(300)).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    stream
        .write_all(
            format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
                .as_bytes(),
        )
        .ok()?;
    read_response(&mut stream, &AtomicBool::new(false)).ok()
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
            "an https address can't be used, Hex talks plain http to a server on your network. Use the server's http address."
                .to_owned(),
        );
    }
    let (authority, path) = match rest.find('/') {
        Some(at) => (&rest[..at], rest[at..].trim_end_matches('/')),
        None => (rest, ""),
    };
    if authority.is_empty() {
        return Err("the server address is empty".to_owned());
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) => (
            host,
            port.parse::<u16>()
                .map_err(|_| format!("`{port}` isn't a port number"))?,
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
        .map_err(|e| format!("{host} isn't a known address, {e}"))?
        .next()
        .ok_or_else(|| format!("{host} isn't a known address"))?;
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(2))
        .map_err(|e| format!("it can't be reached on {host}:{port}, {e}"))?;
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
    let (status, text) = read_response(&mut stream, cancel)?;
    if status / 100 == 2 {
        Ok(text)
    } else if status == 401 || status == 403 {
        Err(format!("the server refused the key ({status})"))
    } else {
        Err(format!("the server answered {status}: {}", short(&text)))
    }
}

/// Reads an HTTP/1.1 response to its end (it was asked `Connection: close`), de-chunking a chunked
/// body. Gives up when `cancel` is set.
fn read_response(stream: &mut TcpStream, cancel: &AtomicBool) -> Result<(u16, String), String> {
    let mut raw: Vec<u8> = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        if cancel.load(Ordering::SeqCst) {
            return Err("stopped".to_owned());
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
            return Err("the answer is too large".to_owned());
        }
    }
    parse_response(&raw)
}

pub fn parse_response(raw: &[u8]) -> Result<(u16, String), String> {
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| "no HTTP answer".to_owned())?;
    let head = String::from_utf8_lossy(&raw[..split]);
    let mut lines = head.lines();
    let status: u16 = lines
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| "no HTTP status".to_owned())?;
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
            .ok_or_else(|| "bad chunk".to_owned())?;
        let size_text = String::from_utf8_lossy(&body[..eol]).into_owned();
        let size = usize::from_str_radix(size_text.split(';').next().unwrap_or("").trim(), 16)
            .map_err(|_| "bad chunk size".to_owned())?;
        body = &body[eol + 2..];
        if size == 0 {
            return Ok(out);
        }
        if body.len() < size {
            return Err("a chunk was cut short".to_owned());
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
            mcp_config: None,
            history: Vec::new(),
            local: LocalSetup::default(),
            effort: String::new(),
        }
    }

    fn drain(turn: &mut Turn) -> Vec<DriverEvent> {
        let until = Instant::now() + Duration::from_secs(3);
        let mut seen = Vec::new();
        while !turn.is_done() && Instant::now() < until {
            seen.extend(turn.poll());
            thread::sleep(Duration::from_millis(10));
        }
        seen
    }

    #[test]
    fn claude_arguments_carry_the_mode_and_the_session() {
        let args = program_arguments(&request(ProviderKind::ClaudeCode));
        assert!(
            args.windows(2)
                .any(|w| w == ["--permission-mode", "acceptEdits"])
        );
        assert!(args.windows(2).any(|w| w == ["--resume", "abc"]));
        assert!(
            !args.iter().any(|a| a == "hello"),
            "the prompt goes on stdin"
        );
        let input = program_input(ProviderKind::Antigravity, "say \"hi\"\nnow");
        assert_eq!(input.lines().count(), 1);
        let line: Value = serde_json::from_str(&input).expect("JSON");
        assert_eq!(line.pointer("/message/content").and_then(Value::as_str), Some("say \"hi\"\nnow"));
    }

    #[test]
    fn codex_carries_on_with_its_session_in_the_mode_of_the_chat() {
        let args = program_arguments(&TurnRequest { mode: PermissionMode::Plan, ..request(ProviderKind::Codex) });
        let at = args.iter().position(|word| word == "resume").expect("it goes on");
        assert_eq!(args[at..], ["resume", "abc", "-"]);
        // Behind `resume` they are refused.
        assert!(args[..at].windows(2).any(|w| w == ["--sandbox", "read-only"]) && args[..at].contains(&"--json".to_owned()));
        let first = program_arguments(&TurnRequest { session: None, ..request(ProviderKind::Codex) });
        assert!(!first.contains(&"resume".to_owned()) && first.last().is_some_and(|word| word == "-"));
    }

    /// A program that knows no session, and writes down what it was asked without one.
    fn forgetful_program(folder: &Path) -> PathBuf {
        let (name, script) = if cfg!(windows) {
            ("codex.cmd", "@echo off\r\necho %* | findstr /C:\"resume\" >nul && (echo Error: no rollout found for thread id abc 1>&2 & exit /b 1)\r\nfindstr \"^\" > asked.txt\r\necho {\"type\":\"item.completed\",\"item\":{\"type\":\"agent_message\",\"text\":\"Here.\"}}\r\n")
        } else {
            ("codex", "#!/bin/sh\ncase \"$*\" in *resume*) echo 'Error: no rollout found for thread id abc' >&2; exit 1;; esac\ncat > asked.txt\necho '{\"type\":\"item.completed\",\"item\":{\"type\":\"agent_message\",\"text\":\"Here.\"}}'\n")
        };
        let program = folder.join(name);
        std::fs::write(&program, script).expect("written");
        #[cfg(unix)]
        std::fs::set_permissions(&program, std::os::unix::fs::PermissionsExt::from_mode(0o755)).expect("it can be run");
        program
    }

    #[test]
    fn a_session_that_is_gone_begins_anew_with_the_words_before() {
        let folder = std::env::temp_dir().join(format!("hex-gone-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder");
        let program = Some(forgetful_program(&folder));
        let mut turn = start_turn(TurnRequest { program, folder: folder.clone(), ..request(ProviderKind::Codex) });
        let mut seen = Vec::new();
        let until = Instant::now() + Duration::from_secs(20);
        while !turn.is_done() && Instant::now() < until {
            seen.extend(turn.poll());
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(seen, [DriverEvent::Text("Here.".into()), DriverEvent::Finished { code: Some(0) }]);
        let asked = std::fs::read_to_string(folder.join("asked.txt")).expect("it was asked");
        assert_eq!(asked.trim(), "before, hello");
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn every_program_says_in_its_own_words_that_a_session_is_gone() {
        for said in [
            "No conversation found with session ID: 0",
            r#"{"event":"result","result":{"status":"ERROR","error":"conversation \"0\" not found"}}"#,
            "error: conversation \"0\" not found",
            "Error: thread/resume: thread/resume failed: no rollout found for thread id 0 (code -32600)",
        ] {
            assert!(says_session_is_gone(said), "{said}");
        }
        assert!(!says_session_is_gone("error: the file wasn't found"));
    }

    #[test]
    fn a_changed_file_of_codex_is_said_once_and_before_it_changes() {
        let mut reader = LineReader::new(ProviderKind::Codex);
        let line = |kind: &str| format!(r#"{{"type":"item.{kind}","item":{{"id":"item_10","type":"file_change","changes":[{{"path":"a.txt","kind":"update"}}]}}}}"#);
        assert!(matches!(&reader.read(&line("started"))[..], [DriverEvent::Tool(_), DriverEvent::Change { path, .. }] if path == "a.txt"));
        assert_eq!(reader.read(&line("completed")), []);
        // One that wasn't announced counts at its end.
        assert_eq!(LineReader::new(ProviderKind::Codex).read(&line("completed")).len(), 2);
    }

    /// The lines are of `agy` 1.6.4.
    #[test]
    fn antigravity_says_its_words_in_pieces_and_what_it_was_refused() {
        let mut reader = LineReader::new(ProviderKind::Antigravity);
        let mut read = |line: &str| reader.read(line);
        assert_eq!(read(r#"{"event":"init","conversation_id":"c-1","init":{"cwd":"E:\\a"}}"#), [DriverEvent::Session("c-1".into())]);
        assert_eq!(read(r#"{"event":"step_update","step_update":{"step_index":0,"state":"DONE","step_type":"user_input"}}"#), []);
        let piece = |step: u32, text: &str| format!(r#"{{"event":"step_update","step_update":{{"step_index":{step},"state":"ACTIVE","step_type":"agent_response","text_delta":"{text}"}}}}"#);
        assert_eq!(read(&piece(1, "It is")), [DriverEvent::Text("It is".into())]);
        assert_eq!(read(&piece(1, " 5.")), [DriverEvent::MoreText(" 5.".into())]);
        assert_eq!(read(&piece(3, "Done.")), [DriverEvent::Text("Done.".into())]);
        let edit = r#"{"event":"step_update","step_update":{"step_index":4,"state":"ACTIVE","step_type":"tool","tool_name":"edit_file","tool_info":{"name":"edit_file","parameters":{"Path":"E:\\a\\a.txt"}}}}"#;
        assert!(matches!(&read(edit)[..], [DriverEvent::Tool(_), DriverEvent::Change { path, .. }] if path == r"E:\a\a.txt"));
        assert_eq!(read(&edit.replace("ACTIVE", "DONE")), []);
        let refused = r#"{"event":"step_update","step_update":{"step_index":6,"state":"ERROR","step_type":"tool","tool_name":"run_command","tool_info":{"parameters":{"CommandLine":"echo hi"},"error":{"message":"user denied permission to run command:\necho hi"}}}}"#;
        assert_eq!(read(refused), [DriverEvent::Notice("run_command: user denied permission to run command:".into())]);
        let failed = r#"{"event":"result","result":{"conversation_id":"c-1","status":"ERROR","response":"","error":"no network"}}"#;
        assert_eq!(read(failed), [DriverEvent::Failed("no network".into())]);
    }

    #[test]
    fn claude_lines_become_text_tools_changes_and_cost() {
        let text = r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Looking."},{"type":"tool_use","name":"Edit","input":{"file_path":"a.rs","old_string":"x","new_string":"y"}}]}}"#;
        let events = parse_line(ProviderKind::ClaudeCode, text);
        assert_eq!(events[0], DriverEvent::Text("Looking.".into()));
        assert_eq!(events[1], DriverEvent::Tool("Edit a.rs".into()));
        assert!(
            matches!(&events[2], DriverEvent::Change { path, old, new, .. } if path == "a.rs" && old == "x" && new == "y")
        );
        let result = r#"{"type":"result","total_cost_usd":0.0123,"is_error":false}"#;
        assert_eq!(
            parse_line(ProviderKind::ClaudeCode, result),
            vec![DriverEvent::Cost(0.0123)]
        );
        let todo = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"TodoWrite","input":{"todos":[{"content":"a","status":"completed"},{"content":"b","status":"in_progress"}]}}]}}"#;
        let events = parse_line(ProviderKind::ClaudeCode, todo);
        assert!(
            matches!(&events[1], DriverEvent::Plan(items) if items.len() == 2 && items[1].state == PlanState::Active)
        );
    }

    #[test]
    fn codex_lines_and_plain_text() {
        let line = r#"{"type":"item.completed","item":{"type":"agent_message","text":"Done."}}"#;
        assert_eq!(
            parse_line(ProviderKind::Codex, line),
            vec![DriverEvent::Text("Done.".into())]
        );
        assert_eq!(
            parse_line(ProviderKind::Codex, "plain words"),
            vec![DriverEvent::Text("plain words".into())]
        );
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
        let mut turn = start_turn(request(ProviderKind::Codex));
        let seen = drain(&mut turn);
        assert!(seen.iter().any(
            |e| matches!(e, DriverEvent::Failed(why) if why.contains("codex isn't installed"))
        ));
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
        });
        let seen = drain(&mut turn);
        assert!(seen.iter().any(|e| matches!(e, DriverEvent::Failed(why)
            if why.starts_with("Llama.cpp stopped: The model isn't at Z:/gone/m.gguf."))));
    }

    /// Without the mode a plan would change files all the same.
    #[test]
    fn antigravity_hears_of_the_mode_the_effort_and_the_conversation() {
        let args = |mode| {
            program_arguments(&TurnRequest { mode, effort: "high".into(), ..request(ProviderKind::Antigravity) })
        };
        let has = |args: &[String], wanted: [&str; 2]| args.windows(2).any(|two| two == wanted);
        let plan = args(PermissionMode::Plan);
        assert!(has(&plan, ["--mode", "plan"]) && has(&plan, ["--effort", "high"]), "{plan:?}");
        assert!(has(&plan, ["--conversation", "abc"]), "{plan:?}");
        assert!(has(&args(PermissionMode::AcceptEdits), ["--mode", "accept-edits"]));
        assert!(args(PermissionMode::Bypass).contains(&"--dangerously-skip-permissions".to_owned()));
        for careful in [PermissionMode::Auto, PermissionMode::Plan, PermissionMode::AcceptEdits] {
            assert!(!args(careful).iter().any(|word| word.contains("dangerously")));
        }
    }

    #[test]
    fn the_effort_pill_reaches_the_agents() {
        assert_eq!(effort_word("High"), Some("high"));
        assert_eq!(effort_word(""), None);
        let claude = program_arguments(&TurnRequest { effort: "low".into(), ..request(ProviderKind::ClaudeCode) });
        assert!(claude.windows(2).any(|w| w == ["--effort", "low"]));
        let args = program_arguments(&TurnRequest {
            effort: "medium".into(),
            ..request(ProviderKind::Codex)
        });
        assert!(
            args.windows(2)
                .any(|w| w == ["-c", "model_reasoning_effort=\"medium\""])
        );
        let auto = program_arguments(&request(ProviderKind::Codex));
        assert!(!auto.iter().any(|a| a.contains("reasoning")));
    }
}
