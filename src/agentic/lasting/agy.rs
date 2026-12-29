//! Antigravity as `agy acp`: the Agent Client Protocol, version 1, as `agy` 1.6 speaks it. Its terms allow a program
//! to show the unchanged `agy` in its own window this way.
//!
//! A message while it works is another prompt, which it takes into the work that runs.

use std::collections::HashMap;

use serde_json::{Value, json};

use super::{About, Ask, Out, Pieces, Question, Reply, Tongue, about_files, about_project, quoted, says_signed_out, sent_back, text};
use crate::agentic::driver::{DriverEvent, ToolsAccess, TurnRequest, Used};
use crate::agentic::model::{ChatState, PermissionMode, PlanItem, PlanState};
use crate::agentic::models;
use crate::app::agent_tools::{ADDRESS, TICKET};

/// The name of Hex's tools there. It keeps a folder for each name, and somebody may have a server called `hex`.
const SERVER: &str = "hex_tools";
const NO_SERVICE: &str = "Antigravity can't reach its service. Check the network connection, then send the message again.";
/// The answer of a program where nobody is signed in.
const SIGN_IN_FIRST: i64 = -32000;

enum Sent {
    Hello,
    Session { carried_on: bool },
    Prompt,
    Other,
}

struct Asked {
    id: Value,
    yes: Value,
    no: Value,
    /// One of its agents asks.
    of_helper: bool,
}

/// One of its own agents. It names the call that starts one, and later the agent itself, without saying that they belong together.
struct Helper {
    call: String,
    task: String,
    /// The name in front of its calls, once that is certain.
    name: Option<String>,
}

pub struct Agy {
    folder: String,
    tools: Option<ToolsAccess>,
    known: Option<String>,
    session: Option<String>,
    /// What goes along with the first message of a new session.
    about: Option<String>,
    waiting: Vec<Ask>,
    /// The prompts that have no answer yet.
    prompts: usize,
    sent: HashMap<u64, Sent>,
    requests: u64,
    asked: HashMap<u64, Asked>,
    questions: u64,
    /// What it was set to: model, thinking and mode.
    set: HashMap<&'static str, String>,
    pieces: Pieces,
    /// The tokens of this turn that were told of already. It says the sum each time.
    counted: [u64; 2],
    stops: bool,
    failed: bool,
    /// The person said no, and it has said nothing since.
    refused: bool,
    /// Those that were started in this turn.
    helpers: Vec<Helper>,
}

/// Its own word for a mode. It has one for each except the one that asks nothing, where Hex answers for the person.
fn word(mode: PermissionMode) -> &'static str {
    match mode {
        PermissionMode::Plan => "plan",
        PermissionMode::AcceptEdits => "accept-edits",
        PermissionMode::Auto | PermissionMode::Judged | PermissionMode::Bypass => "default",
    }
}

impl Agy {
    pub fn new(request: &TurnRequest) -> Self {
        Self {
            folder: request.folder.display().to_string(),
            tools: request.tools.clone(),
            known: request.session.clone(),
            session: None,
            about: None,
            waiting: Vec::new(),
            prompts: 0,
            sent: HashMap::new(),
            requests: 0,
            asked: HashMap::new(),
            questions: 0,
            set: HashMap::new(),
            pieces: Pieces::default(),
            counted: [0; 2],
            stops: false,
            failed: false,
            refused: false,
            helpers: Vec::new(),
        }
    }

    /// The agent that makes a call, by the call that has started it. When there are several that could be it, the words of the call
    /// decide which only one of their tasks has in it. Otherwise it stays open, and the next call may tell.
    fn helper_of(&mut self, call: &Value) -> Option<String> {
        let name = text(call, "/toolCallId")?.split_once(':')?.0;
        if let Some(known) = self.helpers.iter().find(|helper| helper.name.as_deref() == Some(name)) {
            return Some(known.call.clone());
        }
        let mut open: Vec<usize> = (0..self.helpers.len()).filter(|at| self.helpers[*at].name.is_none()).collect();
        if open.len() > 1 {
            let said = call.get("rawInput").map(Value::to_string).unwrap_or_default();
            let words = said.split(|letter: char| !letter.is_alphanumeric() && !"._-".contains(letter)).filter(|word| word.chars().count() > 3);
            let telling: Vec<usize> = words.filter_map(|word| {
                let mut has = open.iter().filter(|at| self.helpers[**at].task.contains(word));
                has.next().filter(|_| has.next().is_none()).copied()
            }).collect();
            open = telling;
            open.dedup();
        }
        let [one] = open[..] else { return None };
        self.helpers[one].name = Some(name.to_owned());
        Some(self.helpers[one].call.clone())
    }

    /// It never says that one of them is done, but it isn't done before them.
    fn helpers_end(&mut self, out: &mut Out) {
        let state = if self.stops { ChatState::Stopped } else { ChatState::Done };
        out.events.extend(self.helpers.drain(..).map(|helper| DriverEvent::HelperEnded { id: helper.call, state, answer: None }));
    }

    fn send(&mut self, what: Sent, method: &str, params: &Value, out: &mut Out) {
        self.requests += 1;
        self.sent.insert(self.requests, what);
        out.lines.push(json!({ "jsonrpc": "2.0", "id": self.requests, "method": method, "params": params }));
    }

    fn begin_session(&mut self, out: &mut Out) {
        let servers: Vec<Value> = self.tools.iter().map(|tools| {
            let env = [(ADDRESS, &tools.address), (TICKET, &tools.ticket)].map(|(name, value)| json!({ "name": name, "value": value }));
            json!({ "name": SERVER, "command": tools.program, "args": ["--mcp"], "env": env })
        }).collect();
        let mut params = json!({ "cwd": self.folder, "mcpServers": servers });
        if let Some(known) = self.known.take() {
            params["sessionId"] = json!(known);
            self.session = Some(known);
            self.send(Sent::Session { carried_on: true }, "session/resume", &params, out);
        } else {
            self.about = self.tools.as_ref().map(|_| about_project(&self.folder));
            self.send(Sent::Session { carried_on: false }, "session/new", &params, out);
        }
    }

    fn set(&mut self, option: &'static str, value: &str, out: &mut Out) {
        if value.is_empty() || self.set.get(option).is_some_and(|now| now == value) {
            return;
        }
        self.set.insert(option, value.to_owned());
        let params = json!({ "sessionId": self.session, "configId": option, "value": value });
        self.send(Sent::Other, "session/set_config_option", &params, out);
    }

    fn prompt(&mut self, ask: &Ask, out: &mut Out) {
        self.set("model", &ask.model, out);
        self.set("thought_level", ask.effort.as_deref().unwrap_or_default(), out);
        self.set("mode", word(ask.mode), out);
        self.prompts += 1;
        self.pieces.end();
        let words = [Some(ask.text.clone()), self.about.take()].into_iter().flatten();
        let prompt: Vec<Value> = words.map(|text| json!({ "type": "text", "text": text })).collect();
        let params = json!({ "sessionId": self.session, "prompt": prompt });
        self.send(Sent::Prompt, "session/prompt", &params, out);
    }

    fn hears_answer(&mut self, id: u64, line: &Value, out: &mut Out) {
        let Some(sent) = self.sent.remove(&id) else { return };
        let error = line.get("error").filter(|error| !error.is_null());
        let why = error.map(|error| text(error, "/message").unwrap_or("The agent reported an error"));
        if let (Some(error), Some(why)) = (error, why)
            && (error.get("code").and_then(Value::as_i64) == Some(SIGN_IN_FIRST) || says_signed_out(why))
        {
            out.signed_out = true;
            return;
        }
        match sent {
            Sent::Hello => self.begin_session(out),
            Sent::Session { carried_on: true } if why.is_some() => {
                self.session = None;
                match self.waiting.first_mut() {
                    Some(first) => first.text = first.anew.clone(),
                    None => out.forgot = true,
                }
                self.begin_session(out);
            }
            Sent::Session { carried_on } => {
                if let Some(session) = text(line, "/result/sessionId") {
                    self.session = Some(session.to_owned());
                }
                let Some(session) = self.session.clone() else {
                    self.waiting.clear();
                    out.events.push(DriverEvent::Failed(why.unwrap_or("Antigravity didn't start a conversation").to_owned()));
                    out.events.push(DriverEvent::Finished { code: Some(1) });
                    return;
                };
                let options = line.pointer("/result/configOptions").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
                // It has its models from its service. Without one it would answer each message with words about its own code.
                if !options.is_empty() && !options.iter().any(|option| text(option, "/id") == Some("model")) {
                    out.useless = Some(NO_SERVICE.to_owned());
                    return;
                }
                for option in options {
                    let value = text(option, "/currentValue").unwrap_or_default().to_owned();
                    for known in ["model", "thought_level", "mode"] {
                        if text(option, "/id") == Some(known) {
                            self.set.insert(known, value.clone());
                        }
                    }
                }
                out.events.push(DriverEvent::Session(session));
                if let Some(model) = self.set.get("model").filter(|model| !model.is_empty()) {
                    out.events.push(DriverEvent::Uses(model.clone()));
                }
                let models = line.get("result").map(|result| models::of_agy(result, !carried_on)).unwrap_or_default();
                if !models.is_empty() {
                    out.events.push(DriverEvent::Models(models));
                }
                for ask in std::mem::take(&mut self.waiting) {
                    self.prompt(&ask, out);
                }
            }
            Sent::Prompt => {
                if let Some(why) = why.filter(|_| !self.stops) {
                    self.failed = true;
                    out.events.push(DriverEvent::Failed(why.to_owned()));
                }
                self.prompts = self.prompts.saturating_sub(1);
                if self.prompts == 0 {
                    if std::mem::take(&mut self.refused) && !self.stops {
                        out.events.push(DriverEvent::Notice("Antigravity stops when a request is denied. Send a message with new instructions.".to_owned()));
                    }
                    self.helpers_end(out);
                    let code = if self.stops { None } else { Some(i32::from(self.failed)) };
                    (self.stops, self.failed, self.counted) = (false, false, [0; 2]);
                    self.pieces.end();
                    out.events.push(DriverEvent::Finished { code });
                }
            }
            Sent::Other => {
                if let Some(why) = why {
                    out.events.push(DriverEvent::Notice(why.to_owned()));
                }
            }
        }
    }

    /// A call of a tool begins, or fails.
    fn hears_call(&self, update: &Value, out: &mut Out) {
        if text(update, "/sessionUpdate") == Some("tool_call_update") {
            // The person said no to it, and knows that.
            if text(update, "/status") == Some("failed") && !self.refused {
                let why = text(update, "/content/0/content/text").or_else(|| text(update, "/rawOutput")).unwrap_or("failed");
                out.events.push(DriverEvent::Notice(format!("{}: {}", tool_words(update), why.lines().next().unwrap_or(why))));
            }
            return;
        }
        if text(update, "/rawInput/ServerName") == Some(SERVER) {
            let arguments = update.pointer("/rawInput/Arguments").and_then(Value::as_object).cloned().unwrap_or_default();
            out.events.push(DriverEvent::hex_tool(text(update, "/rawInput/ToolName").unwrap_or_default(), &arguments));
        } else {
            out.events.push(DriverEvent::Tool(tool_words(update)));
        }
        if text(update, "/kind").is_some_and(|kind| ["edit", "delete", "move"].contains(&kind)) {
            for place in update.get("locations").and_then(Value::as_array).into_iter().flatten() {
                let given = |key: &str| text(update, &format!("/rawInput/{key}")).unwrap_or_default().to_owned();
                out.events.push(DriverEvent::Change {
                    path: text(place, "/path").unwrap_or_default().to_owned(),
                    tool: text(update, "/name").or_else(|| text(update, "/kind")).unwrap_or("edit").to_owned(),
                    old: given("Target"),
                    new: given("Replacement"),
                });
            }
        }
    }

    fn hears_update(&mut self, update: &Value, out: &mut Out) {
        match text(update, "/sessionUpdate") {
            Some("agent_message_chunk") => {
                self.refused = false;
                self.pieces.more("", text(update, "/content/text").unwrap_or_default(), out);
            }
            Some("tool_call") if text(update, "/name") == Some("invoke_subagent") => {
                self.refused = false;
                self.pieces.end();
                let words = |key: &str| text(update, &format!("/rawInput/{key}")).unwrap_or_default().to_owned();
                let (id, task) = (text(update, "/toolCallId").unwrap_or_default().to_owned(), words("Prompt"));
                let of = self.helper_of(update);
                self.helpers.push(Helper { call: id.clone(), task: task.clone(), name: None });
                out.events.push(DriverEvent::HelperBegan { id, of, name: words("Role"), task });
            }
            Some("tool_call" | "tool_call_update") if let Some(helper) = self.helper_of(update) => {
                let mut theirs = Out::default();
                self.hears_call(update, &mut theirs);
                out.of(&helper, theirs.events);
            }
            Some(kind @ ("tool_call" | "tool_call_update")) => {
                self.refused &= kind == "tool_call_update";
                self.pieces.end();
                self.hears_call(update, out);
            }
            Some("plan") => {
                let steps = update.get("entries").and_then(Value::as_array).into_iter().flatten();
                let steps = steps.map(|step| PlanItem {
                    text: text(step, "/content").unwrap_or_default().to_owned(),
                    state: match text(step, "/status") {
                        Some("completed") => PlanState::Done,
                        Some("in_progress") => PlanState::Active,
                        _ => PlanState::Pending,
                    },
                });
                out.events.push(DriverEvent::Plan(steps.collect()));
            }
            Some("usage_update") => {
                let number = |place: &str| update.pointer(place).and_then(Value::as_u64).unwrap_or(0);
                let turn = |key: &str| number(&format!("/_meta/antigravity/turnUsage/{key}"));
                let sums = [turn("inputTokens") + turn("outputTokens"), turn("cachedReadTokens")];
                let [tokens, again] = [0, 1].map(|at| sums[at].saturating_sub(self.counted[at]));
                self.counted = sums;
                out.events.push(DriverEvent::Used(Used { tokens, again, context: number("/used"), fits: number("/size") }));
            }
            Some("current_mode_update") => {
                if let Some(mode) = text(update, "/currentModeId") {
                    self.set.insert("mode", mode.to_owned());
                }
            }
            _ => {}
        }
    }

    fn asks(&mut self, id: Value, params: &Value, out: &mut Out) {
        let option = |kind: &str| {
            let options = params.get("options").and_then(Value::as_array).into_iter().flatten();
            let mut fitting = options.filter(|option| text(option, "/kind") == Some(kind));
            fitting.next().and_then(|option| option.get("optionId")).map_or_else(|| json!({ "outcome": "cancelled" }), |option| json!({ "outcome": "selected", "optionId": option }))
        };
        let mut asked = Asked { id, yes: option("allow_once"), no: option("reject_once"), of_helper: false };
        let call = params.get("toolCall").unwrap_or(&Value::Null);
        // Hex asks the person about its own tools itself, by what the chat may do.
        if text(call, "/name") == Some("call_mcp_tool") && text(call, "/rawInput/ServerName") == Some(SERVER) {
            out.lines.push(answer_line(&asked, true));
            return;
        }
        let (says, about) = match text(call, "/kind") {
            Some("execute") if text(call, "/name") != Some("call_mcp_tool") => {
                let command = text(call, "/rawInput/CommandLine").or_else(|| text(call, "/title")).unwrap_or_default();
                (format!("wants to run {}", quoted(command)), About::Command(command.to_owned()))
            }
            Some("edit" | "delete" | "move") => {
                let path = text(call, "/locations/0/path").or_else(|| text(call, "/title")).unwrap_or("a file");
                let short = std::path::Path::new(path).strip_prefix(&self.folder).map_or_else(|_| path.to_owned(), |path| path.display().to_string());
                (format!("wants to change {short}"), about_files(&self.folder, text(call, "/locations/0/path")))
            }
            _ => (format!("wants to use {}", text(call, "/title").unwrap_or("a tool")), About::Once),
        };
        self.questions += 1;
        let helper = self.helper_of(call);
        asked.of_helper = helper.is_some();
        self.asked.insert(self.questions, asked);
        let asks = DriverEvent::Asks(Question { number: self.questions, says, about });
        match helper {
            Some(helper) => out.of(&helper, vec![asks]),
            None => {
                self.pieces.end();
                out.events.push(asks);
            }
        }
    }
}

/// A tool as a row of the chat.
fn tool_words(update: &Value) -> String {
    let title = text(update, "/title").unwrap_or("tool");
    match (text(update, "/name"), text(update, "/kind")) {
        (Some("call_mcp_tool"), _) => text(update, "/rawInput/ToolName").unwrap_or(title).to_owned(),
        (_, Some("execute")) => format!("Run {title}"),
        (_, Some("edit")) => format!("Edit {}", text(update, "/locations/0/path").unwrap_or(title)),
        (_, Some("read")) => format!("Read {}", text(update, "/locations/0/path").unwrap_or(title)),
        _ => title.to_owned(),
    }
}

fn answer_line(asked: &Asked, yes: bool) -> Value {
    json!({ "jsonrpc": "2.0", "id": asked.id, "result": { "outcome": if yes { &asked.yes } else { &asked.no } } })
}

impl Tongue for Agy {
    fn begin(&mut self, out: &mut Out) {
        let params = json!({
            "protocolVersion": 1,
            "clientCapabilities": { "fs": { "readTextFile": false, "writeTextFile": false }, "terminal": false },
            "clientInfo": { "name": "hex", "title": "Hex", "version": env!("CARGO_PKG_VERSION") },
        });
        self.send(Sent::Hello, "initialize", &params, out);
    }

    fn say(&mut self, ask: Ask, out: &mut Out) {
        if self.session.is_none() || self.sent.values().any(|sent| matches!(sent, Sent::Hello | Sent::Session { .. })) {
            self.waiting.push(ask);
        } else {
            self.prompt(&ask, out);
        }
    }

    fn mode(&mut self, mode: PermissionMode, out: &mut Out) {
        if self.session.is_some() && self.prompts > 0 {
            self.set("mode", word(mode), out);
        }
    }

    fn hear(&mut self, line: &Value, out: &mut Out) {
        let nothing = Value::Null;
        let params = line.get("params").unwrap_or(&nothing);
        match (text(line, "/method"), line.get("id")) {
            (Some("session/request_permission"), Some(id)) => self.asks(id.clone(), params, out),
            (Some(_), Some(id)) => {
                out.lines.push(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": "Hex has no answer to this." } }));
            }
            (Some("session/update"), None) if text(params, "/update/sessionUpdate") == Some("available_commands_update") => {
                out.events.push(DriverEvent::Commands(models::commands(params.pointer("/update/availableCommands"))));
            }
            // After a session was carried on it may say again what was said before.
            (Some("session/update"), None) if self.prompts > 0 => self.hears_update(params.get("update").unwrap_or(&nothing), out),
            (Some(_), None) | (None, None) => {}
            (None, Some(id)) => self.hears_answer(id.as_u64().unwrap_or_default(), line, out),
        }
    }

    fn answer(&mut self, question: u64, reply: &Reply, out: &mut Out) {
        if let Some(asked) = self.asked.remove(&question) {
            let is_yes = *reply == Reply::Yes;
            // Only the one whose call it was ends with a no.
            self.refused = !is_yes && !asked.of_helper;
            out.lines.push(answer_line(&asked, is_yes));
            // It ends its work with a no and has no room for a reason, so it goes on with that.
            if let Reply::Because(why) = reply {
                self.prompts += 1;
                let params = json!({ "sessionId": self.session, "prompt": [{ "type": "text", "text": sent_back(why, asked.of_helper) }] });
                self.send(Sent::Prompt, "session/prompt", &params, out);
            }
        }
    }

    fn stop(&mut self, out: &mut Out) {
        self.stops = true;
        for (_, asked) in self.asked.drain() {
            out.lines.push(json!({ "jsonrpc": "2.0", "id": asked.id, "result": { "outcome": { "outcome": "cancelled" } } }));
        }
        if self.prompts == 0 {
            // Nothing was asked yet, so nothing has to end.
            self.waiting.clear();
            self.stops = false;
            out.events.push(DriverEvent::Finished { code: None });
        } else {
            out.lines.push(json!({ "jsonrpc": "2.0", "method": "session/cancel", "params": { "sessionId": self.session } }));
        }
    }
}

#[cfg(test)]
mod tests;
