//! Codex as `codex app-server`, the way its maker offers for deep integrations: requests, answers and news as lines
//! of JSON, as version 0.180 speaks them.
//!
//! A message while it works goes into the turn that runs. What it wants to do comes as a request from its side.

use std::collections::HashMap;

use serde_json::{Map, Value, json};

use super::{About, Ask, Out, Pieces, Question, Reply, Tongue, about_files, about_project, asks_again, files, quoted, says_signed_out, sent_back, text};
use crate::agentic::driver::{DriverEvent, ToolsAccess, TurnRequest, Used};
use crate::agentic::model::{ChatState, PermissionMode, PlanItem, PlanState};
use crate::agentic::models;
use crate::app::agent_tools::{ADDRESS, TICKET};

/// The request for the list of models. It is no part of the conversation, so it isn't counted.
const MODELS: &str = "models";
/// And of the one for what the person has set in Codex.
const SETTINGS: &str = "settings";

/// What Hex waits for an answer to.
enum Sent {
    Hello,
    Account,
    /// The conversation, carried on or not.
    Thread { carried_on: bool },
    Turn,
    /// Said into the turn that runs.
    Steer(Ask),
    Other,
}

/// What the person is asked about.
enum Asked {
    Decision,
    Rights(Value),
    /// The number of the question.
    Input(String, Vec<String>),
    Server,
}

/// One of its own agents, which has a conversation of its own.
#[derive(Default)]
struct Helper {
    /// Where it stands, `/root/tests` or `/root/tests/one` for one that this one has started.
    path: String,
    /// The turn that runs there.
    turn: Option<String>,
    runs: bool,
    /// What it said last.
    says: Option<String>,
}

pub struct Codex {
    folder: String,
    tools: Option<ToolsAccess>,
    session: Option<String>,
    thread: Option<String>,
    /// What goes along with the first message of a new conversation.
    about: Option<String>,
    /// The turn that runs. Empty while its number isn't known.
    turn: Option<String>,
    /// What waits until there is a conversation, or until the number of the turn is known.
    waiting: Vec<Ask>,
    sent: HashMap<u64, Sent>,
    requests: u64,
    /// The last one is whether one of its agents asks.
    asked: HashMap<u64, (Value, Asked, bool)>,
    questions: u64,
    /// The files of each change that was announced.
    changes: HashMap<String, Vec<String>>,
    pieces: Pieces,
    /// The mode that the person knows the running turn to have.
    mode: PermissionMode,
    stops: bool,
    /// Its own agents by the names of their conversations.
    helpers: HashMap<String, Helper>,
    /// Its turn is over in this way, but some of its agents still work.
    waits: Option<Option<i32>>,
    /// It is only to say its models, so no conversation begins.
    only_models: bool,
    /// Its list of models and the person's settings, which come one after the other.
    offered: Option<Value>,
    settings: Option<Value>,
}

/// What a mode lets it do by itself, when it asks, and whom. Left out, Codex may ask a second model and not the person.
fn rights(mode: PermissionMode) -> (&'static str, Value, &'static str) {
    match mode {
        PermissionMode::Plan => ("never", json!({ "type": "readOnly" }), "user"),
        PermissionMode::Auto => ("on-request", json!({ "type": "readOnly" }), "user"),
        PermissionMode::AcceptEdits => ("on-request", json!({ "type": "workspaceWrite" }), "user"),
        PermissionMode::Judged => ("on-request", json!({ "type": "workspaceWrite" }), "auto_review"),
        PermissionMode::Bypass => ("never", json!({ "type": "dangerFullAccess" }), "user"),
    }
}

impl Codex {
    pub fn new(request: &TurnRequest) -> Self {
        Self {
            folder: request.folder.display().to_string(),
            tools: request.tools.clone(),
            session: request.session.clone(),
            thread: None,
            about: None,
            turn: None,
            waiting: Vec::new(),
            sent: HashMap::new(),
            requests: 0,
            asked: HashMap::new(),
            questions: 0,
            changes: HashMap::new(),
            pieces: Pieces::default(),
            mode: request.mode,
            stops: false,
            helpers: HashMap::new(),
            waits: None,
            only_models: false,
            offered: None,
            settings: None,
        }
    }

    pub fn for_models(request: &TurnRequest) -> Self {
        Self { only_models: true, ..Self::new(request) }
    }

    fn send(&mut self, what: Sent, method: &str, params: &Value, out: &mut Out) {
        self.requests += 1;
        self.sent.insert(self.requests, what);
        out.lines.push(json!({ "id": self.requests, "method": method, "params": params }));
    }

    fn begin_thread(&mut self, out: &mut Out) {
        let mut params = json!({ "cwd": self.folder });
        if let Some(tools) = &self.tools {
            params["config"] = json!({ "mcp_servers.hex": {
                // Somebody may have switched off an older one of this name.
                "enabled": true,
                "command": tools.program,
                "args": ["--mcp"],
                "env_vars": [ADDRESS, TICKET],
                // Hex asks the person itself, by what the chat may do, and they may take their time.
                "default_tools_approval_mode": "approve",
                "tool_timeout_sec": 3600,
            } });
        }
        if let Some(session) = self.session.take() {
            params["threadId"] = json!(session);
            params["excludeTurns"] = json!(true);
            self.send(Sent::Thread { carried_on: true }, "thread/resume", &params, out);
        } else {
            // Codex shows its model only the first two hundred characters of what a server of tools says.
            self.about = self.tools.as_ref().map(|_| about_project(&self.folder));
            self.send(Sent::Thread { carried_on: false }, "thread/start", &params, out);
        }
    }

    fn begin_turn(&mut self, ask: Ask, out: &mut Out) {
        self.mode = ask.mode;
        let (approval, sandbox, reviewer) = rights(ask.mode);
        let words = [Some(ask.text), self.about.take()].into_iter().flatten();
        let mut params = json!({
            "threadId": self.thread,
            "input": words.map(|text| json!({ "type": "text", "text": text })).collect::<Vec<_>>(),
            "approvalPolicy": approval,
            "approvalsReviewer": reviewer,
            "sandboxPolicy": sandbox,
        });
        if !ask.model.is_empty() {
            params["model"] = json!(ask.model);
        }
        if let Some(effort) = ask.effort {
            params["effort"] = json!(effort);
        }
        self.turn = Some(String::new());
        self.send(Sent::Turn, "turn/start", &params, out);
    }

    /// Says what waited.
    fn go_on(&mut self, out: &mut Out) {
        for ask in std::mem::take(&mut self.waiting) {
            self.say(ask, out);
        }
    }

    /// Says the models as soon as it is also known which one the person has set.
    fn offers(&mut self, out: &mut Out) {
        if self.settings.is_none() {
            return;
        }
        let Some(offered) = self.offered.take() else { return };
        let models = models::of_codex(&offered, self.settings.as_ref().unwrap_or(&Value::Null));
        if !models.is_empty() {
            out.events.push(DriverEvent::Models(models));
        }
    }

    fn turn_is(&mut self, id: Option<&str>, out: &mut Out) {
        if let (Some(id), Some(turn)) = (id, &mut self.turn)
            && turn.is_empty()
        {
            id.clone_into(turn);
            if self.stops {
                self.interrupt(out);
            } else {
                self.go_on(out);
            }
        }
    }

    fn interrupt(&mut self, out: &mut Out) {
        self.waiting.clear();
        if let Some(turn) = self.turn.clone().filter(|turn| !turn.is_empty()) {
            let params = json!({ "threadId": self.thread, "turnId": turn });
            self.send(Sent::Other, "turn/interrupt", &params, out);
        }
        // Its agents would go on without it.
        let at_work: Vec<String> = self.helpers.iter().filter(|(_, helper)| helper.runs).map(|(thread, _)| thread.clone()).collect();
        for thread in at_work {
            self.stop_helper(&thread, out);
        }
    }

    fn finished(&mut self, code: Option<i32>, out: &mut Out) {
        self.turn = None;
        self.pieces.end();
        self.changes.clear();
        if !self.waiting.is_empty() {
            self.stops = false;
            let next = self.waiting.remove(0);
            self.begin_turn(next, out);
        } else if self.helpers.values().any(|helper| helper.runs) {
            self.waits = Some(code);
        } else {
            (self.stops, self.waits) = (false, None);
            out.events.push(DriverEvent::Finished { code });
        }
    }

    /// Something about one of its agents. It tells where that one stands only when it begins, and never what it is to do.
    fn hears_of_helper(&mut self, item: &Value, out: &mut Out) {
        let (Some(thread), Some(path)) = (text(item, "/agentThreadId"), text(item, "/agentPath")) else { return };
        if text(item, "/kind") == Some("started") && !self.helpers.contains_key(thread) {
            let (above, name) = path.rsplit_once('/').unwrap_or(("", path));
            let of = self.helpers.iter().find(|(_, helper)| helper.path == above).map(|(thread, _)| thread.clone());
            let mut name = name.replace(['_', '-'], " ");
            if let Some(first) = name.get_mut(..1) {
                first.make_ascii_uppercase();
            }
            self.pieces.end();
            self.helpers.insert(thread.to_owned(), Helper { path: path.to_owned(), runs: true, ..Helper::default() });
            out.events.push(DriverEvent::HelperBegan { id: thread.to_owned(), of, name, task: String::new() });
        }
    }

    /// What happens in the conversation of one of its agents.
    fn hears_in_helper(&mut self, thread: &str, method: &str, params: &Value, out: &mut Out) {
        let item = params.get("item").unwrap_or(&Value::Null);
        match method {
            "turn/started" => {
                let Some(helper) = self.helpers.get_mut(thread) else { return };
                helper.turn = text(params, "/turn/id").map(str::to_owned);
                if !std::mem::replace(&mut helper.runs, true) {
                    // It was done, and has got another message.
                    out.events.push(DriverEvent::HelperBegan { id: thread.to_owned(), of: None, name: String::new(), task: String::new() });
                }
                if self.stops {
                    self.stop_helper(thread, out);
                }
            }
            "item/completed" if text(item, "/type") == Some("agentMessage") => {
                let says = text(item, "/text").unwrap_or_default().trim().to_owned();
                if !says.is_empty() {
                    if let Some(helper) = self.helpers.get_mut(thread) {
                        helper.says = Some(says.clone());
                    }
                    out.of(thread, vec![DriverEvent::Text(says)]);
                }
            }
            "item/started" => {
                let mut theirs = Out::default();
                self.hears_item(true, item, &mut theirs);
                let (told, own): (Vec<_>, Vec<_>) = theirs.events.into_iter().partition(|event| matches!(event, DriverEvent::HelperBegan { .. }));
                out.events.extend(told);
                out.of(thread, own);
            }
            "turn/completed" => {
                let state = match text(params, "/turn/status") {
                    Some("failed") => ChatState::Failed,
                    Some("interrupted") => ChatState::Stopped,
                    _ => ChatState::Done,
                };
                let Some(helper) = self.helpers.get_mut(thread) else { return };
                (helper.runs, helper.turn) = (false, None);
                let answer = match state {
                    ChatState::Failed => text(params, "/turn/error/message").map(str::to_owned),
                    ChatState::Stopped => None,
                    _ => helper.says.take(),
                };
                out.events.push(DriverEvent::HelperEnded { id: thread.to_owned(), state, answer });
                if self.turn.is_none()
                    && let Some(code) = self.waits.take()
                {
                    self.finished(if self.stops { None } else { code }, out);
                }
            }
            _ => {}
        }
    }

    fn failed(&mut self, why: &str, out: &mut Out) {
        if says_signed_out(why) {
            out.signed_out = true;
            return;
        }
        self.waiting.clear();
        if !self.stops {
            out.events.push(DriverEvent::Failed(why.to_owned()));
        }
        self.finished(Some(1), out);
    }

    fn hears_answer(&mut self, id: u64, line: &Value, out: &mut Out) {
        let Some(sent) = self.sent.remove(&id) else { return };
        let error = text(line, "/error/message");
        match sent {
            Sent::Hello => {
                out.lines.push(json!({ "method": "initialized" }));
                self.send(Sent::Account, "account/read", &json!({ "refreshToken": false }), out);
            }
            Sent::Account => {
                let nobody = line.pointer("/result/account").is_none_or(Value::is_null);
                if error.is_none() && nobody && line.pointer("/result/requiresOpenaiAuth").and_then(Value::as_bool) == Some(true) {
                    out.signed_out = true;
                } else {
                    out.lines.push(json!({ "id": SETTINGS, "method": "config/read", "params": { "cwd": self.folder, "includeLayers": false } }));
                    out.lines.push(json!({ "id": MODELS, "method": "model/list", "params": {} }));
                    if !self.only_models {
                        self.begin_thread(out);
                    }
                }
            }
            Sent::Thread { carried_on } => match (text(line, "/result/thread/id"), error) {
                (Some(thread), _) => {
                    self.thread = Some(thread.to_owned());
                    out.events.push(DriverEvent::Session(thread.to_owned()));
                    if let Some(model) = text(line, "/result/model") {
                        out.events.push(DriverEvent::Uses(model.to_owned()));
                    }
                    self.go_on(out);
                }
                (None, Some(why)) if carried_on && (why.contains("no rollout found") || why.contains("not found")) => {
                    match self.waiting.first_mut() {
                        Some(first) => first.text = first.anew.clone(),
                        None => out.forgot = true,
                    }
                    self.begin_thread(out);
                }
                (None, why) => self.failed(why.unwrap_or("Codex didn't start a conversation"), out),
            },
            Sent::Turn => match error {
                Some(why) => self.failed(why, out),
                None => self.turn_is(text(line, "/result/turn/id"), out),
            },
            // The turn was over before the words came.
            Sent::Steer(ask) if error.is_some() => {
                if self.turn.is_some() {
                    self.waiting.push(ask);
                } else {
                    self.begin_turn(ask, out);
                }
            }
            Sent::Steer(_) | Sent::Other => {}
        }
    }

    fn hears_item(&mut self, begins: bool, item: &Value, out: &mut Out) {
        let id = text(item, "/id").unwrap_or_default();
        match (text(item, "/type"), begins) {
            (Some("subAgentActivity"), true) => self.hears_of_helper(item, out),
            (Some("agentMessage"), false) => self.pieces.whole(id, text(item, "/text").unwrap_or_default(), out),
            (Some("commandExecution"), true) => out.events.push(DriverEvent::Tool(format!("Run {}", command_of(item)))),
            // It says so as it begins, while the files still hold what was in them.
            (Some("fileChange"), true) => {
                let mut paths = Vec::new();
                for change in item.get("changes").and_then(Value::as_array).into_iter().flatten() {
                    let path = text(change, "/path").unwrap_or_default().to_owned();
                    out.events.push(DriverEvent::Tool(format!("Edit {path}")));
                    out.events.push(DriverEvent::Change {
                        path: path.clone(),
                        tool: text(change, "/kind/type").unwrap_or("edit").to_owned(),
                        old: String::new(),
                        new: String::new(),
                    });
                    paths.push(path);
                }
                self.changes.insert(id.to_owned(), paths);
            }
            (Some("mcpToolCall"), true) if text(item, "/server") == Some("hex") => {
                let arguments = item.get("arguments").and_then(Value::as_object).cloned().unwrap_or_default();
                out.events.push(DriverEvent::hex_tool(text(item, "/tool").unwrap_or_default(), &arguments));
            }
            (Some("mcpToolCall"), true) => out.events.push(DriverEvent::Tool(text(item, "/tool").unwrap_or("tool").to_owned())),
            (Some("webSearch"), true) => out.events.push(DriverEvent::Tool(format!("WebSearch {}", text(item, "/query").unwrap_or_default()).trim().to_owned())),
            (Some("contextCompaction"), true) => {
                out.events.push(DriverEvent::Notice("Context limit approaching, compacting the conversation...".to_owned()));
            }
            _ => {}
        }
    }

    fn hears_news(&mut self, method: &str, params: &Value, out: &mut Out) {
        // Its helpers have conversations of their own.
        let helper = text(params, "/threadId").filter(|thread| self.thread.as_deref() != Some(*thread));
        if let Some(thread) = helper.filter(|thread| self.helpers.contains_key(*thread)) {
            self.hears_in_helper(thread, method, params, out);
        }
        let (of, helper) = (helper, helper.is_some());
        match method {
            "turn/started" if !helper => self.turn_is(text(params, "/turn/id"), out),
            "item/agentMessage/delta" if !helper => {
                self.pieces.more(text(params, "/itemId").unwrap_or_default(), text(params, "/delta").unwrap_or_default(), out);
            }
            "item/started" | "item/completed" if !helper => {
                self.hears_item(method == "item/started", params.get("item").unwrap_or(&Value::Null), out);
            }
            "turn/plan/updated" if !helper => {
                let steps = params.get("plan").and_then(Value::as_array).into_iter().flatten();
                let steps = steps.map(|step| PlanItem {
                    text: text(step, "/step").unwrap_or_default().to_owned(),
                    state: match text(step, "/status") {
                        Some("completed") => PlanState::Done,
                        Some("inProgress") => PlanState::Active,
                        _ => PlanState::Pending,
                    },
                });
                out.events.push(DriverEvent::Plan(steps.collect()));
            }
            "error" if !helper && params.get("willRetry").and_then(Value::as_bool) == Some(true) => {
                out.events.push(asks_again(text(params, "/error/message").unwrap_or("Codex can't reach its service"), None));
            }
            "turn/completed" if !helper && self.turn.is_some() => match text(params, "/turn/status") {
                Some("failed") if text(params, "/turn/error/codexErrorInfo") == Some("unauthorized") => out.signed_out = true,
                Some("failed") => self.failed(text(params, "/turn/error/message").unwrap_or("The agent reported an error"), out),
                Some("interrupted") => self.finished(None, out),
                _ => self.finished(Some(0), out),
            },
            // One that is carried on says first what it took before.
            "thread/tokenUsage/updated" if self.turn.is_some() || self.waits.is_some() => {
                let number = |key: &str| params.pointer(&format!("/tokenUsage/last/{key}")).and_then(Value::as_u64).unwrap_or(0);
                let all = number("inputTokens") + number("outputTokens");
                let fits = params.pointer("/tokenUsage/modelContextWindow").and_then(Value::as_u64).unwrap_or(0);
                let again = number("cachedInputTokens");
                let used = Used { tokens: all.saturating_sub(again), again, context: all, fits };
                if let Some(thread) = of.filter(|thread| self.helpers.contains_key(*thread)) {
                    out.of(thread, vec![DriverEvent::Used(used)]);
                }
                // The chat pays for them too, but they aren't in its conversation.
                out.events.push(DriverEvent::Used(if helper { Used { context: 0, fits: 0, ..used } } else { used }));
            }
            "serverRequest/resolved" => {
                let request = params.get("requestId");
                let gone: Vec<u64> = self.asked.iter().filter(|(_, (id, ..))| Some(id) == request).map(|(number, _)| *number).collect();
                for number in gone {
                    self.asked.remove(&number);
                    out.events.push(DriverEvent::Withdrawn(number));
                }
            }
            _ => {}
        }
    }

    fn asks(&mut self, id: Value, method: &str, params: &Value, out: &mut Out) {
        let because = text(params, "/reason").map(|reason| format!(". Reason: {reason}")).unwrap_or_default();
        let (says, about, asked) = match method {
            "item/commandExecution/requestApproval" => {
                if let Some(host) = text(params, "/networkApprovalContext/host") {
                    (format!("wants to connect to {host}{because}"), About::Once, Asked::Decision)
                } else {
                    let command = command_of(params);
                    (format!("wants to run {}{because}", quoted(&command)), About::Command(command), Asked::Decision)
                }
            }
            "item/fileChange/requestApproval" => {
                let paths = text(params, "/itemId").and_then(|item| self.changes.get(item)).cloned().unwrap_or_default();
                let folder = std::path::Path::new(&self.folder);
                let short: Vec<String> = paths.iter().map(|path| std::path::Path::new(path).strip_prefix(folder).map_or_else(|_| path.clone(), |path| path.display().to_string())).collect();
                (format!("wants to change {}{because}", files(&short)), about_files(&self.folder, paths.iter().map(String::as_str)), Asked::Decision)
            }
            "item/permissions/requestApproval" => {
                let rights = params.get("permissions").cloned().unwrap_or_else(|| json!({}));
                (format!("requests additional permissions for this turn: {rights}{because}"), About::Once, Asked::Rights(rights))
            }
            "item/tool/requestUserInput" => {
                let questions = params.get("questions").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
                let labels: Vec<String> = questions.first().and_then(|one| one.get("options")).and_then(Value::as_array).into_iter().flatten().filter_map(|option| text(option, "/label")).map(str::to_owned).collect();
                if let [one] = questions
                    && !labels.is_empty()
                {
                    let says = format!("asks: {}", text(one, "/question").unwrap_or_default());
                    (says, About::Choice(labels.clone()), Asked::Input(text(one, "/id").unwrap_or_default().to_owned(), labels))
                } else {
                    let words: Vec<&str> = questions.iter().filter_map(|one| text(one, "/question")).collect();
                    out.events.push(DriverEvent::Text(words.join("\n")));
                    out.lines.push(json!({ "id": id, "result": { "answers": {} } }));
                    return;
                }
            }
            // A server of the person's own wants to know something. Hex has no form for that, only a yes.
            "mcpServer/elicitation/request" if params.pointer("/requestedSchema/properties").and_then(Value::as_object).is_none_or(Map::is_empty) => {
                let words = text(params, "/message").unwrap_or("something");
                (format!("forwards a question from its MCP server {}: {words}", text(params, "/serverName").unwrap_or_default()), About::Once, Asked::Server)
            }
            "mcpServer/elicitation/request" => {
                out.lines.push(json!({ "id": id, "result": { "action": "decline" } }));
                return;
            }
            // Among them a sign-in, which Hex doesn't have.
            _ => {
                out.lines.push(json!({ "id": id, "error": { "code": -32601, "message": "Hex has no answer to this." } }));
                return;
            }
        };
        self.questions += 1;
        let helper = text(params, "/threadId").filter(|thread| self.helpers.contains_key(*thread));
        self.asked.insert(self.questions, (id, asked, helper.is_some()));
        let asks = DriverEvent::Asks(Question { number: self.questions, says, about });
        match helper {
            Some(thread) => out.of(thread, vec![asks]),
            None => {
                self.pieces.end();
                out.events.push(asks);
            }
        }
    }
}

/// The command without the shell that runs it.
fn command_of(item: &Value) -> String {
    let parts: Vec<&str> = item.get("commandActions").and_then(Value::as_array).into_iter().flatten().filter_map(|action| text(action, "/command")).collect();
    if parts.is_empty() { text(item, "/command").unwrap_or_default().to_owned() } else { parts.join(" && ") }
}

impl Tongue for Codex {
    fn begin(&mut self, out: &mut Out) {
        let hex = json!({ "clientInfo": { "name": "hex", "title": "Hex", "version": env!("CARGO_PKG_VERSION") } });
        self.send(Sent::Hello, "initialize", &hex, out);
    }

    fn say(&mut self, ask: Ask, out: &mut Out) {
        match &self.turn {
            _ if self.thread.is_none() => self.waiting.push(ask),
            None => self.begin_turn(ask, out),
            Some(turn) if turn.is_empty() => self.waiting.push(ask),
            Some(turn) => {
                let params = json!({ "threadId": self.thread, "expectedTurnId": turn, "input": [{ "type": "text", "text": ask.text }] });
                self.send(Sent::Steer(ask), "turn/steer", &params, out);
            }
        }
    }

    fn hear(&mut self, line: &Value, out: &mut Out) {
        let nothing = Value::Null;
        let params = line.get("params").unwrap_or(&nothing);
        match (text(line, "/method"), line.get("id")) {
            (Some(method), Some(id)) => self.asks(id.clone(), method, params, out),
            (Some(method), None) => self.hears_news(method, params, out),
            (None, Some(id)) if id == MODELS => {
                self.offered = line.get("result").cloned();
                self.offers(out);
            }
            // An older Codex doesn't know the question.
            (None, Some(id)) if id == SETTINGS => {
                // Nothing else that is set there is kept.
                let set = |key: &str| line.pointer(&format!("/result/config/{key}")).cloned();
                self.settings = Some(json!({ "config": { "model": set("model"), "model_reasoning_effort": set("model_reasoning_effort") } }));
                self.offers(out);
            }
            (None, Some(id)) => self.hears_answer(id.as_u64().unwrap_or_default(), line, out),
            (None, None) => {}
        }
    }

    fn answer(&mut self, question: u64, reply: &Reply, out: &mut Out) {
        let Some((id, asked, of_helper)) = self.asked.remove(&question) else { return };
        let yes = *reply == Reply::Yes;
        let result = match asked {
            Asked::Decision => json!({ "decision": if yes { "accept" } else { "decline" } }),
            Asked::Rights(rights) => json!({ "permissions": if yes { rights } else { json!({}) }, "scope": "turn" }),
            Asked::Input(name, labels) => {
                let said: Vec<&String> = if let Reply::This(at) = reply { labels.get(*at).into_iter().collect() } else { Vec::new() };
                json!({ "answers": { name: { "answers": said } } })
            }
            Asked::Server => json!({ "action": if yes { "accept" } else { "decline" }, "content": {} }),
        };
        out.lines.push(json!({ "id": id, "result": result }));
        // Its answers have no room for a reason, and it hears that right behind the no.
        if let (Reply::Because(why), Some(turn)) = (reply, self.turn.clone().filter(|turn| !turn.is_empty())) {
            let params = json!({ "threadId": self.thread, "expectedTurnId": turn, "input": [{ "type": "text", "text": sent_back(why, of_helper) }] });
            self.send(Sent::Other, "turn/steer", &params, out);
        }
    }

    /// A turn keeps the rights with which it began. What it asks Hex is answered by the new mode at once.
    fn mode(&mut self, mode: PermissionMode, out: &mut Out) {
        if self.turn.is_some() && self.mode != mode {
            self.mode = mode;
            out.events.push(DriverEvent::Notice("The new mode takes effect with your next message to Codex. Stop the agent to apply it now.".to_owned()));
        }
    }

    fn stop_helper(&mut self, id: &str, out: &mut Out) -> bool {
        let Some(turn) = self.helpers.get(id).filter(|helper| helper.runs).and_then(|helper| helper.turn.clone()) else { return false };
        self.send(Sent::Other, "turn/interrupt", &json!({ "threadId": id, "turnId": turn }), out);
        true
    }

    fn stop(&mut self, out: &mut Out) {
        self.stops = true;
        self.asked.clear();
        if self.waits.is_some() {
            self.interrupt(out);
        } else if self.turn.is_none() {
            // Nothing was asked yet, so nothing has to end.
            self.waiting.clear();
            self.stops = false;
            out.events.push(DriverEvent::Finished { code: None });
        } else {
            self.interrupt(out);
        }
    }
}

#[cfg(test)]
mod tests;
