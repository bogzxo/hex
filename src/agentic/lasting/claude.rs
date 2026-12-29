//! Claude Code with lines of JSON in and out (`claude -p --input-format stream-json`), as version 2.1 speaks them.
//!
//! What the person says is a `user` line, also while it works. It repeats each of them when it takes it, so Hex knows
//! what it hasn't heard yet. What it wants to do comes as a `control_request` and waits for its answer.

use std::collections::HashMap;
use std::time::Duration;

use serde_json::{Value, json};

use super::{About, Ask, Out, Pieces, Question, Reply, Tongue, about_files, asks_again, quoted, text};
use crate::agentic::driver::{self, DriverEvent, TurnRequest, Used};
use crate::agentic::model::{ChatState, PermissionMode};
use crate::agentic::models;

/// The names under which a request is answered.
struct Asked {
    request: String,
    tool: String,
    input: Value,
}

/// When one of its agents is done it begins to speak again, which takes it about a second. So long Hex waits for that.
const TO_GO_ON: Duration = Duration::from_secs(30);

/// One of its own agents, by the name that it gave them.
#[derive(Default)]
struct Helper {
    /// The call that has started it.
    call: String,
    runs: bool,
    /// How many tokens it reads and writes with its last request, and how many of them its maker had already when it began.
    context: u64,
    shared: Option<u64>,
    counted: u64,
}

pub struct Claude {
    folder: String,
    session: Option<String>,
    mode: PermissionMode,
    model: String,
    /// The one that answers, as it said last.
    uses: String,
    /// Messages that it hasn't taken yet.
    unheard: usize,
    pieces: Pieces,
    asked: HashMap<u64, Asked>,
    questions: u64,
    requests: u64,
    /// What the session has cost up to now, as each turn says the sum.
    cost: f64,
    /// The tokens that were told of already. The sum at the end of a turn also has those of its helpers.
    counted: [u64; 2],
    /// The model that spoke last, how long the conversation is and how much fits.
    speaks: String,
    context: u64,
    fits: u64,
    stops: bool,
    helpers: HashMap<String, Helper>,
    /// Which of its agents made a call that starts another one.
    starts: HashMap<String, String>,
    /// It has said all it had to say, but some of its agents still work. It goes on when they are done.
    waits: bool,
    /// It was said that little is left of what the person's sign-in allows.
    said_little_is_left: bool,
    /// What it said about a request that failed, until the end of the turn says it or something else.
    wrong: Vec<String>,
}

/// The mode it is started in or put into. It never gets the one that asks nothing: Hex answers for the person then, so
/// that its own warning about that mode isn't passed over.
fn word(mode: PermissionMode) -> &'static str {
    match mode {
        PermissionMode::Plan => "plan",
        PermissionMode::AcceptEdits => "acceptEdits",
        PermissionMode::Judged => "auto",
        PermissionMode::Auto | PermissionMode::Bypass => "default",
    }
}

pub fn arguments(request: &TurnRequest) -> Vec<String> {
    let mut args: Vec<String> = ["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose"].map(str::to_owned).into();
    args.extend(["--include-partial-messages", "--replay-user-messages", "--permission-prompt-tool", "stdio"].map(str::to_owned));
    args.extend(["--permission-mode".to_owned(), word(request.mode).to_owned()]);
    if !request.model.is_empty() {
        args.extend(["--model".to_owned(), request.model.clone()]);
    }
    if let Some(effort) = driver::effort_word(&request.effort) {
        args.extend(["--effort".to_owned(), effort]);
    }
    if let Some(session) = &request.session {
        args.extend(["--resume".to_owned(), session.clone()]);
    }
    if let Some(tools) = &request.tools {
        args.extend(["--mcp-config".to_owned(), tools.config.display().to_string()]);
        // Hex asks the person about its own tools itself, by what the chat may do.
        args.extend(["--allowedTools", "mcp__hex"].map(str::to_owned));
    }
    args
}

impl Claude {
    pub fn new(request: &TurnRequest) -> Self {
        Self {
            folder: request.folder.display().to_string(),
            session: None,
            mode: request.mode,
            model: request.model.clone(),
            unheard: 0,
            uses: String::new(),
            pieces: Pieces::default(),
            asked: HashMap::new(),
            questions: 0,
            requests: 0,
            cost: 0.0,
            counted: [0; 2],
            speaks: String::new(),
            context: 0,
            fits: 0,
            stops: false,
            helpers: HashMap::new(),
            starts: HashMap::new(),
            waits: false,
            said_little_is_left: false,
            wrong: Vec::new(),
        }
    }

    fn control(&mut self, request: Value, out: &mut Out) {
        self.requests += 1;
        out.lines.push(json!({ "type": "control_request", "request_id": format!("hex_{}", self.requests), "request": request }));
    }

    fn asks(&mut self, line: &Value, out: &mut Out) {
        let Some(request) = text(line, "/request_id") else { return };
        if text(line, "/request/subtype") != Some("can_use_tool") {
            out.lines.push(json!({ "type": "control_response", "response": { "subtype": "error", "request_id": request, "error": "Hex has no answer to this." } }));
            return;
        }
        let tool = text(line, "/request/tool_name").unwrap_or("a tool").to_owned();
        let input = line.pointer("/request/input").cloned().unwrap_or(Value::Null);
        let asked = Asked { request: request.to_owned(), tool, input };
        let Some((says, about)) = question_of(line, &asked, &self.folder, out) else {
            let why = "The person reads these questions in the chat and answers in their next message. End your turn now.";
            out.lines.push(answer_line(&asked, &json!({ "behavior": "deny", "message": why })));
            return;
        };
        self.questions += 1;
        self.asked.insert(self.questions, asked);
        let asks = DriverEvent::Asks(Question { number: self.questions, says, about });
        match text(line, "/request/agent_id").filter(|id| self.helpers.contains_key(*id)) {
            Some(helper) => out.of(helper, vec![asks]),
            None => {
                self.pieces.end();
                out.events.push(asks);
            }
        }
    }

    fn hears_event(&mut self, line: &Value, out: &mut Out) {
        match text(line, "/event/type") {
            Some("message_start") => {
                self.pieces.end();
                self.speaks = text(line, "/event/message/model").unwrap_or_default().to_owned();
            }
            Some("content_block_start") => self.pieces.end(),
            Some("message_delta") => {
                if let Some(usage) = line.pointer("/event/usage") {
                    let number = |key: &str| usage.get(key).and_then(Value::as_u64).unwrap_or(0);
                    let tokens = number("input_tokens") + number("cache_creation_input_tokens") + number("output_tokens");
                    let again = number("cache_read_input_tokens");
                    self.context = tokens + again;
                    self.used([tokens, again], out);
                }
            }
            Some("content_block_delta") if text(line, "/event/delta/type") == Some("text_delta") => {
                self.pieces.more("", text(line, "/event/delta/text").unwrap_or_default(), out);
            }
            _ => {}
        }
    }

    /// Tokens that are new, and those that were read again.
    fn used(&mut self, [tokens, again]: [u64; 2], out: &mut Out) {
        self.counted = [self.counted[0] + tokens, self.counted[1] + again];
        out.events.push(DriverEvent::Used(Used { tokens, again, context: self.context, fits: self.fits }));
    }

    /// Which of its agents a line is about.
    fn helper_of(&self, line: &Value) -> Option<String> {
        let call = text(line, "/parent_tool_use_id")?;
        let by_call = || self.helpers.iter().find(|(_, helper)| helper.call == call).map(|(id, _)| id.clone());
        text(line, "/agent_id").filter(|id| self.helpers.contains_key(*id)).map(str::to_owned).or_else(by_call)
    }

    fn hears_message(&mut self, line: &Value, out: &mut Out) {
        let helper = self.helper_of(line);
        // What an agent says that Hex hasn't heard of isn't meant for the person, but what it does is shown.
        let is_known = helper.is_some() || text(line, "/parent_tool_use_id").is_none();
        let mut does = Vec::new();
        for block in line.pointer("/message/content").and_then(Value::as_array).into_iter().flatten() {
            let (name, input) = (text(block, "/name").unwrap_or("tool"), block.get("input").unwrap_or(&Value::Null));
            match text(block, "/type") {
                Some("text") if helper.is_some() => does.extend(text(block, "/text").filter(|text| !text.trim().is_empty()).map(|text| DriverEvent::Text(text.to_owned()))),
                Some("text") if is_known => self.pieces.whole("", text(block, "/text").unwrap_or_default(), out),
                // It says itself when the agent is there.
                Some("tool_use") if is_known && matches!(name, "Agent" | "Task") => {
                    if let (Some(call), Some(helper)) = (text(block, "/id"), &helper) {
                        self.starts.insert(call.to_owned(), helper.clone());
                    }
                }
                Some("tool_use") => does.extend(driver::tool_use(name, input)),
                _ => {}
            }
        }
        let Some(id) = helper else {
            out.events.extend(does);
            return;
        };
        out.of(&id, does);
        let again = line.pointer("/message/usage/cache_read_input_tokens").and_then(Value::as_u64);
        if let Some(helper) = self.helpers.get_mut(&id) {
            helper.shared = helper.shared.or(again);
        }
        self.helper_used(&id, 0, out);
    }

    /// One of its agents has this many tokens in its last request, or as many as were said before.
    fn helper_used(&mut self, id: &str, context: u64, out: &mut Out) {
        let Some(helper) = self.helpers.get_mut(id) else { return };
        helper.context = helper.context.max(context);
        let tokens = helper.context.saturating_sub(helper.shared.unwrap_or(helper.context)).saturating_sub(helper.counted);
        if tokens > 0 {
            helper.counted += tokens;
            out.of(id, vec![DriverEvent::Used(Used { tokens, again: 0, context: helper.context, fits: 0 })]);
        }
    }

    /// What it says about what it does beside the conversation. Commands in the background are among it too.
    fn hears_of_task(&mut self, line: &Value, out: &mut Out) {
        let Some(id) = text(line, "/task_id") else { return };
        if text(line, "/subtype") == Some("task_started") {
            if text(line, "/task_type") != Some("local_agent") {
                return;
            }
            let call = text(line, "/tool_use_id").unwrap_or_default().to_owned();
            let words = |path: &str| text(line, path).unwrap_or_default().to_owned();
            // One that was done may be woken with another message.
            let is_new = self.helpers.insert(id.to_owned(), Helper { call: call.clone(), runs: true, ..Helper::default() }).is_none();
            self.pieces.end();
            out.events.push(DriverEvent::HelperBegan { id: id.to_owned(), of: self.starts.remove(&call), name: words("/description"), task: if is_new { words("/prompt") } else { String::new() } });
            return;
        }
        if !self.helpers.contains_key(id) {
            return;
        }
        self.helper_used(id, line.pointer("/usage/total_tokens").and_then(Value::as_u64).unwrap_or(0), out);
        let state = match text(line, "/status") {
            Some("completed") => ChatState::Done,
            Some("stopped" | "killed") => ChatState::Stopped,
            Some("failed") => ChatState::Failed,
            _ => return,
        };
        // What it says of one that was stopped is only its name.
        let answer = text(line, "/summary").filter(|_| state != ChatState::Stopped).map(str::to_owned);
        if let Some(helper) = self.helpers.get_mut(id).filter(|helper| helper.runs) {
            helper.runs = false;
            out.events.push(DriverEvent::HelperEnded { id: id.to_owned(), state, answer });
        }
        if self.waits && !self.has_helpers() {
            if self.stops {
                (self.waits, self.stops) = (false, false);
                out.events.push(DriverEvent::Finished { code: None });
            } else {
                out.rests = Some(TO_GO_ON);
            }
        }
    }

    /// Whether some of its agents still work.
    fn has_helpers(&self) -> bool {
        self.helpers.values().any(|helper| helper.runs)
    }

    fn hears_result(&mut self, line: &Value, out: &mut Out) {
        if let Some(sum) = line.get("total_cost_usd").and_then(Value::as_f64) {
            if sum > self.cost {
                out.events.push(DriverEvent::Cost(sum - self.cost));
            }
            self.cost = sum;
        }
        if let Some(models) = line.get("modelUsage").and_then(Value::as_object) {
            let number = |model: &Value, key: &str| model.get(key).and_then(Value::as_u64).unwrap_or(0);
            let sum = |keys: &[&str]| -> u64 { models.values().flat_map(|model| keys.iter().map(|key| number(model, key))).sum() };
            let all = [sum(&["inputTokens", "cacheCreationInputTokens", "outputTokens"]), sum(&["cacheReadInputTokens"])];
            let speaks = models.iter().find(|(name, _)| !self.speaks.is_empty() && name.starts_with(&self.speaks)).map(|(_, model)| model);
            self.fits = speaks.map_or(self.fits, |model| number(model, "contextWindow"));
            self.used([0, 1].map(|at| all[at].saturating_sub(self.counted[at])), out);
        }
        let failed = line.get("is_error").and_then(Value::as_bool) == Some(true) && !self.stops;
        let why = text(line, "/result").or_else(|| text(line, "/errors/0")).unwrap_or("The agent reported an error");
        self.pieces.end();
        let wrong = std::mem::take(&mut self.wrong);
        if !self.stops {
            out.events.extend(wrong.into_iter().filter(|wrong| !failed || !why.contains(wrong.trim())).map(DriverEvent::Text));
        }
        if failed {
            out.events.push(DriverEvent::Failed(why.to_owned()));
        }
        if self.unheard > 0 {
            // It takes the next message by itself. When everything is to stop that one ends as well.
            if self.stops {
                self.control(json!({ "subtype": "interrupt" }), out);
            }
            return;
        }
        self.waits = !self.stops && self.has_helpers();
        if self.waits {
            return;
        }
        self.stops = false;
        out.events.push(DriverEvent::Finished { code: Some(i32::from(failed)) });
    }
}

/// A time in seconds as the person's clock shows it.
fn at_time(seconds: u64) -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |since| since.as_millis() as u64);
    crate::agentic::rows::clock(seconds.saturating_mul(1000), now)
}

/// How a question reads, and what it is about. `None` for questions that can only be answered in words: they are put into the chat.
fn question_of(line: &Value, asked: &Asked, folder: &str, out: &mut Out) -> Option<(String, About)> {
    let input = &asked.input;
    Some(match asked.tool.as_str() {
        "Bash" | "PowerShell" => {
            let command = text(input, "/command").unwrap_or_default();
            // Whoever judges the command has to know which shell reads it.
            let shell = if asked.tool == "PowerShell" { "powershell -Command " } else { "" };
            (format!("wants to run {}", quoted(command)), About::Command(format!("{shell}{command}")))
        }
        "Edit" | "MultiEdit" | "Write" | "NotebookEdit" => {
            let file = text(line, "/request/description").or_else(|| text(input, "/file_path")).unwrap_or("a file");
            let path = text(input, "/file_path").or_else(|| text(input, "/notebook_path"));
            (format!("wants to change {file}"), about_files(folder, path))
        }
        "ExitPlanMode" => {
            if let Some(plan) = text(input, "/plan") {
                out.events.push(DriverEvent::Text(plan.to_owned()));
            }
            ("has completed its plan and wants to start. Changes still require your approval".to_owned(), About::Begin)
        }
        "AskUserQuestion" => {
            let questions = input.get("questions").and_then(Value::as_array)?;
            let labels = |question: &Value| -> Vec<String> {
                let options = question.get("options").and_then(Value::as_array).into_iter().flatten();
                options.filter_map(|option| text(option, "/label")).map(str::to_owned).collect()
            };
            if let [one] = questions.as_slice()
                && one.get("multiSelect").and_then(Value::as_bool) != Some(true)
            {
                return Some((format!("asks: {}", text(one, "/question").unwrap_or_default()), About::Choice(labels(one))));
            }
            let words: Vec<String> = questions.iter().map(|one| format!("{}\n{}", text(one, "/question").unwrap_or_default(), labels(one).iter().map(|label| format!("- {label}\n")).collect::<String>())).collect();
            out.events.push(DriverEvent::Text(words.join("\n")));
            return None;
        }
        "WebFetch" => (format!("wants to read {}", text(input, "/url").unwrap_or("a page")), About::Once),
        other => {
            let more = text(line, "/request/description").map(|more| format!(", {more}")).unwrap_or_default();
            (format!("wants to use {other}{more}"), About::Once)
        }
    })
}

fn answer_line(asked: &Asked, answer: &Value) -> Value {
    json!({ "type": "control_response", "response": { "subtype": "success", "request_id": asked.request, "response": answer } })
}

impl Tongue for Claude {
    fn begin(&mut self, out: &mut Out) {
        self.control(json!({ "subtype": "initialize" }), out);
    }

    fn say(&mut self, ask: Ask, out: &mut Out) {
        self.mode(ask.mode, out);
        if self.model != ask.model {
            let model = if ask.model.is_empty() { "default" } else { &ask.model };
            self.control(json!({ "subtype": "set_model", "model": model }), out);
            self.model = ask.model;
        }
        self.unheard += 1;
        out.lines.push(json!({ "type": "user", "message": { "role": "user", "content": ask.text } }));
    }

    fn mode(&mut self, mode: PermissionMode, out: &mut Out) {
        if word(self.mode) != word(mode) {
            self.control(json!({ "subtype": "set_permission_mode", "mode": word(mode) }), out);
        }
        self.mode = mode;
    }

    fn hear(&mut self, line: &Value, out: &mut Out) {
        let helper = text(line, "/parent_tool_use_id").is_some();
        match text(line, "/type") {
            Some("system") if text(line, "/subtype").is_some_and(|about| about.starts_with("task_")) => self.hears_of_task(line, out),
            Some("system") => {
                if let Some(session) = text(line, "/session_id").filter(|session| self.session.as_deref() != Some(session)) {
                    self.session = Some(session.to_owned());
                    out.events.push(DriverEvent::Session(session.to_owned()));
                }
                // Each turn says it again.
                if let Some(model) = text(line, "/model").filter(|model| text(line, "/subtype") == Some("init") && self.uses != **model) {
                    model.clone_into(&mut self.uses);
                    out.events.push(DriverEvent::Uses(model.to_owned()));
                }
                if text(line, "/subtype") == Some("api_retry") {
                    let number = |key: &str| line.get(key).and_then(Value::as_u64);
                    let why = match (text(line, "/error"), number("error_status")) {
                        (Some("rate_limit"), _) => "Claude Code: rate limit of the service exceeded",
                        (Some("overloaded"), _) => "Claude Code: the service is overloaded",
                        (Some("server_error"), _) => "Claude Code: the service returned an error",
                        (_, None) => "Claude Code can't reach its service",
                        _ => "Claude Code: no response from the service",
                    };
                    let until = line.pointer("/usage_limit/resets_at").and_then(Value::as_u64).map(at_time);
                    let why = until.map_or_else(|| why.to_owned(), |until| format!("Usage limit of this account reached. Resets at {until}"));
                    out.events.push(asks_again(&why, number("attempt").zip(number("max_retries"))));
                }
                if text(line, "/status") == Some("compacting") {
                    out.events.push(DriverEvent::Notice("Context limit approaching, compacting the conversation...".to_owned()));
                }
            }
            Some("user") if line.get("isReplay").and_then(Value::as_bool) == Some(true) => {
                self.unheard = self.unheard.saturating_sub(1);
                self.pieces.end();
            }
            Some("stream_event") if !helper => self.hears_event(line, out),
            Some("assistant") if text(line, "/error").is_some_and(|error| error.starts_with("authentication")) => out.signed_out = true,
            // Its answer says the same words again when a request has failed.
            Some("assistant") if !helper && self.pieces.of.is_none() && text(line, "/error").is_some() => {
                let blocks = line.pointer("/message/content").and_then(Value::as_array).into_iter().flatten();
                self.wrong.extend(blocks.filter_map(|block| text(block, "/text")).map(str::to_owned));
            }
            Some("assistant") => self.hears_message(line, out),
            Some("control_request") => self.asks(line, out),
            Some("control_response") => {
                let models = line.pointer("/response/response").map(models::of_claude).unwrap_or_default();
                if !models.is_empty() {
                    out.events.push(DriverEvent::Models(models));
                }
                let commands = models::commands(line.pointer("/response/response/commands"));
                if !commands.is_empty() {
                    out.events.push(DriverEvent::Commands(commands));
                }
            }
            Some("control_cancel_request") => {
                let request = text(line, "/request_id").unwrap_or_default();
                let gone: Vec<u64> = self.asked.iter().filter(|(_, asked)| asked.request == request).map(|(number, _)| *number).collect();
                for number in gone {
                    self.asked.remove(&number);
                    out.events.push(DriverEvent::Withdrawn(number));
                }
            }
            Some("rate_limit_event") if text(line, "/rate_limit_info/status") == Some("allowed_warning") && !self.said_little_is_left => {
                self.said_little_is_left = true;
                let until = line.pointer("/rate_limit_info/resetsAt").and_then(Value::as_u64).map(at_time);
                let until = until.map(|until| format!(" Resets at {until}.")).unwrap_or_default();
                out.events.push(DriverEvent::Notice(format!("Usage limit of this account almost reached.{until}")));
            }
            Some("result") => self.hears_result(line, out),
            _ => {}
        }
    }

    fn answer(&mut self, question: u64, reply: &Reply, out: &mut Out) {
        let Some(asked) = self.asked.remove(&question) else { return };
        let mut input = asked.input.clone();
        let answer = match reply {
            Reply::No => json!({ "behavior": "deny", "message": "The person said no. Don't try it another way, ask them what they want instead." }),
            Reply::Because(why) => json!({ "behavior": "deny", "message": why }),
            Reply::Yes => json!({ "behavior": "allow", "updatedInput": input }),
            Reply::This(at) => {
                let said = text(&input, "/questions/0/question").unwrap_or_default().to_owned();
                let chosen = text(&input, &format!("/questions/0/options/{at}/label")).unwrap_or_default().to_owned();
                if let Some(input) = input.as_object_mut() {
                    input.insert("answers".to_owned(), json!({ said: chosen }));
                }
                json!({ "behavior": "allow", "updatedInput": input })
            }
        };
        if asked.tool == "ExitPlanMode" && *reply == Reply::Yes {
            // It leaves its planning by itself.
            self.mode = PermissionMode::Auto;
        }
        out.lines.push(answer_line(&asked, &answer));
    }

    fn stop(&mut self, out: &mut Out) {
        self.stops = true;
        self.asked.clear();
        self.control(json!({ "subtype": "interrupt" }), out);
    }

    fn stop_helper(&mut self, id: &str, out: &mut Out) -> bool {
        let is_there = self.helpers.get(id).is_some_and(|helper| helper.runs);
        if is_there {
            self.control(json!({ "subtype": "stop_task", "task_id": id }), out);
        }
        is_there
    }
}

#[cfg(test)]
mod tests;
