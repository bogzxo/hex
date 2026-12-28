//! The agent for the model on this computer. A program of a maker brings its own, llama.cpp's server only answers with
//! the next words. So this goes around: it asks the model, runs the tools of Hex that it calls, and asks again with what
//! they answered, until the model has nothing left to call. It reaches the tools by the same pipe as the programs do, so
//! what the chat may do holds here too.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use horizon_agent::answer::{Part, short};
use horizon_agent::catalog::{self, Tool};
use horizon_agent::link::{self, Cancel};
use horizon_agent::Answer;
use serde_json::{Map, Value, json};

use super::driver::{DriverEvent, ToolsAccess, TurnRequest, Used, Wake, effort_word, ensure_local, http_get};
use super::model::PermissionMode;

/// How often the model is asked in one turn. A small one may never find an end.
const MOST_ROUNDS: usize = 60;
/// How often the same call may come one after the other before the model hears about it instead.
const MOST_ALIKE: usize = 3;
/// About how many characters a token has in code. Less than in prose, so that what is counted by it fits.
const PER_TOKEN: usize = 3;
/// How much fits when the server doesn't say it.
const USUAL_FIT: u64 = 8192;
/// The most characters that the project's own words for agents may have.
const MOST_RULES: usize = 6000;
/// Stands where an old answer was taken out.
const LEFT_OUT: &str = "(This answer was taken out to save room. Call the tool again if you need it.)";
const STOPPED: &str = "stopped";

/// The tools, the most useful first. A model with little room gets those that fit.
const BY_USE: [&str; 30] = [
    "read_file",
    "search",
    "edit_file",
    "problems",
    "outline",
    "symbol",
    "run_tests",
    "scene_read",
    "scene_edit",
    "play",
    "crash",
    "find_symbols",
    "docs",
    "send_input",
    "log",
    "build",
    "evaluate",
    "screenshot",
    "scene_measure",
    "time_travel",
    "rename",
    "quick_fix",
    "terrain",
    "assets",
    "history",
    "debug",
    "agents",
    "show",
    "measure",
    "film",
];

/// What the window says to a turn while it runs.
#[derive(Default)]
pub(super) struct Talk {
    stop: Cancel,
    /// What the person said meanwhile. `None` once nobody listens any more.
    said: Mutex<Option<Vec<String>>>,
}

impl Talk {
    pub(super) fn new() -> Self {
        Self { stop: Cancel::default(), said: Mutex::new(Some(Vec::new())) }
    }

    pub(super) fn stop(&self) {
        self.stop.stop();
    }

    /// `false` when the turn is over.
    pub(super) fn say(&self, text: &str) -> bool {
        let mut said = self.said.lock().unwrap_or_else(PoisonError::into_inner);
        said.as_mut().map(|said| said.push(text.to_owned())).is_some()
    }

    fn heard(&self) -> Vec<String> {
        self.said.lock().unwrap_or_else(PoisonError::into_inner).as_mut().map(std::mem::take).unwrap_or_default()
    }

    /// What was said, or nothing, and then nobody listens any more.
    fn heard_or_over(&self) -> Vec<String> {
        let mut said = self.said.lock().unwrap_or_else(PoisonError::into_inner);
        let heard = said.take().unwrap_or_default();
        if !heard.is_empty() {
            *said = Some(Vec::new());
        }
        heard
    }
}

/// Tells the window what happens, and wakes it for that.
pub(super) struct Teller {
    pub(super) events: Sender<DriverEvent>,
    pub(super) wake: Option<Wake>,
}

impl Teller {
    pub(super) fn tell(&self, event: DriverEvent) {
        let _ = self.events.send(event);
        if let Some(wake) = &self.wake {
            wake();
        }
    }
}

/// Runs a turn to its end.
pub(super) fn run(request: &TurnRequest, tell: &Teller, talk: &Talk) {
    let code = match turn(request, tell, talk) {
        Ok(()) => Some(0),
        Err(_) if talk.stop.is_stopped() => None,
        Err(why) => {
            tell.tell(DriverEvent::Failed(why));
            Some(1)
        }
    };
    drop(talk.said.lock().unwrap_or_else(PoisonError::into_inner).take());
    tell.tell(DriverEvent::Finished { code });
}

/// One call of a tool, as the model says it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Call {
    id: String,
    name: String,
    /// JSON as text, which may be broken.
    arguments: String,
}

/// An answer of the model as it comes in, piece by piece.
#[derive(Debug, Default)]
struct Heard {
    text: String,
    /// What it thought before. Some models want to see that again while they work with tools.
    thought: String,
    calls: Vec<Call>,
    finish: String,
    used: Option<Used>,
}

impl Heard {
    /// Takes one piece and gives the words in it for the person.
    fn take(&mut self, piece: &Value) -> Option<String> {
        self.count(piece);
        let choice = piece.pointer("/choices/0")?;
        if let Some(finish) = choice.get("finish_reason").and_then(Value::as_str) {
            finish.clone_into(&mut self.finish);
        }
        let delta = choice.get("delta").or_else(|| choice.get("message"))?;
        if let Some(thought) = delta.get("reasoning_content").and_then(Value::as_str) {
            self.thought.push_str(thought);
        }
        for call in delta.get("tool_calls").and_then(Value::as_array).into_iter().flatten() {
            let at = call.get("index").and_then(Value::as_u64).map_or(self.calls.len(), |at| usize::try_from(at).unwrap_or(0).min(self.calls.len()));
            if at == self.calls.len() {
                self.calls.push(Call::default());
            }
            let word = |place: &str| call.pointer(place).and_then(Value::as_str).unwrap_or_default();
            let mine = &mut self.calls[at];
            if mine.id.is_empty() {
                word("/id").clone_into(&mut mine.id);
            }
            mine.name.push_str(word("/function/name"));
            match call.pointer("/function/arguments") {
                Some(Value::String(more)) => mine.arguments.push_str(more),
                Some(whole @ Value::Object(_)) => mine.arguments = whole.to_string(),
                _ => {}
            }
        }
        let words = delta.get("content").and_then(Value::as_str).filter(|words| !words.is_empty())?;
        self.text.push_str(words);
        Some(words.to_owned())
    }

    fn count(&mut self, piece: &Value) {
        let number = |place: &str| piece.pointer(place).and_then(Value::as_u64);
        if let Some(read) = number("/usage/prompt_tokens") {
            let written = number("/usage/completion_tokens").unwrap_or(0);
            let again = number("/usage/prompt_tokens_details/cached_tokens").or_else(|| number("/timings/cache_n")).unwrap_or(0);
            self.used = Some(Used { tokens: read.saturating_sub(again) + written, again, context: read + written, fits: 0 });
        }
    }
}

/// What the server says about its model.
struct Model {
    /// How many tokens fit.
    fits: u64,
    /// It takes images.
    sees: bool,
}

fn model_of(port: u16, request: &TurnRequest) -> Model {
    let props: Value = http_get(port, "/props").filter(|(status, _)| *status == 200).and_then(|(_, body)| serde_json::from_str(&body).ok()).unwrap_or_default();
    let fits = ["/default_generation_settings/n_ctx", "/n_ctx"].iter().find_map(|place| props.pointer(place).and_then(Value::as_u64)).filter(|fits| *fits > 0);
    let sees = props.pointer("/modalities/vision").and_then(Value::as_bool).unwrap_or(false);
    Model { fits: fits.unwrap_or(if request.local.context > 0 { u64::from(request.local.context) } else { USUAL_FIT }), sees }
}

/// The tools that the window has and that fit. Their words may take a fifth of the room.
fn tools_for(there: &[String], model: &Model) -> Vec<&'static Tool> {
    let mut room = letters(model.fits) / 5;
    let mut tools = Vec::new();
    for name in BY_USE {
        let Some(tool) = catalog::find(name).filter(|_| there.iter().any(|one| one == name)) else { continue };
        // Nobody could look at what these two answer.
        if !model.sees && matches!(name, "screenshot" | "film") {
            continue;
        }
        let size = offer(tool).to_string().len();
        if size > room {
            continue;
        }
        room -= size;
        tools.push(tool);
    }
    tools
}

fn offer(tool: &Tool) -> Value {
    json!({ "type": "function", "function": { "name": tool.name, "description": tool.description, "parameters": tool.input } })
}

/// About how many characters fit into so many tokens.
fn letters(tokens: u64) -> usize {
    usize::try_from(tokens).unwrap_or(usize::MAX / PER_TOKEN).saturating_mul(PER_TOKEN)
}

/// What the model reads before everything else.
fn first_words(request: &TurnRequest, tools: &[&Tool], room: usize) -> String {
    let project = request.folder.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    let mut words = format!("You are an agent inside Hex, an editor for code and games, and you help with the project {project}. Answer plainly and briefly, in the language of the person.");
    if tools.is_empty() {
        words.push_str(" You can't see the project from here. Say so when an answer needs it, and don't guess what is in it.");
        return words;
    }
    words.push(' ');
    words.push_str(catalog::instructions());
    words.push_str(" Look before you answer, and read what you want to change. Change files with the tools and don't print them. When you have changed something, look whether it holds, then say in two or three sentences what you did.");
    if request.mode == PermissionMode::Plan {
        words.push_str(" You only plan now: look at what you need, change nothing, and say step by step what you would do.");
    }
    let skills = crate::skills::shipped().in_short();
    if !skills.is_empty() && tools.iter().any(|tool| tool.name == "docs") {
        words.push_str(&format!("\n\n{skills}"));
    }
    let rules = request.tools.as_ref().filter(|access| access.trusted).and_then(|_| rules_of(&request.folder));
    if let Some((name, rules)) = rules {
        let most = MOST_RULES.min(room / 8);
        words.push_str(&format!("\n\nThe project says in {name} how to work on it:\n{}", start_of(&rules, most)));
    }
    words
}

/// What a project says to agents, in the file that others read too.
fn rules_of(folder: &Path) -> Option<(&'static str, String)> {
    ["AGENTS.md", "CLAUDE.md"].into_iter().find_map(|name| Some((name, std::fs::read_to_string(folder.join(name)).ok()?)))
}

fn start_of(text: &str, most: usize) -> String {
    match text.char_indices().nth(most) {
        Some((end, _)) => format!("{}\n(The rest is left out.)", &text[..end]),
        None => text.to_owned(),
    }
}

/// How much room a message takes, in characters.
fn size_of(message: &Value) -> usize {
    let text = |value: &Value| match value {
        Value::String(text) => text.len(),
        // An image takes about a thousand tokens however long its text is.
        Value::Array(parts) => parts.iter().map(|part| part.get("text").and_then(Value::as_str).map_or(1000 * PER_TOKEN, str::len)).sum(),
        _ => 0,
    };
    let calls = message.get("tool_calls").map_or(0, |calls| calls.to_string().len());
    message.get("content").map_or(0, text) + message.get("reasoning_content").map_or(0, text) + calls
}

/// Takes out old answers of tools and then the oldest words until `room` characters are enough. The first message, the
/// newest answers and what was said in this turn, from `begin` on, stay. Gives where the turn begins now.
fn make_room(messages: &mut Vec<Value>, begin: usize, room: usize) -> usize {
    let mut size: usize = messages.iter().map(size_of).sum();
    if size <= room {
        return begin;
    }
    // Much at once, because the server reads everything again that comes after a change.
    let room = room * 2 / 3;
    let answers: Vec<usize> = (0..messages.len()).filter(|at| messages[*at]["role"] == "tool" || messages[*at]["content"].is_array()).collect();
    for at in answers.iter().take(answers.len().saturating_sub(2)) {
        if size <= room {
            return begin;
        }
        let before = size_of(&messages[*at]);
        if before > LEFT_OUT.len() {
            messages[*at]["content"] = json!(LEFT_OUT);
            size = size - before + LEFT_OUT.len();
        }
    }
    let mut gone = 0;
    while size > room && gone + 1 < begin {
        size -= size_of(&messages[1 + gone]);
        gone += 1;
    }
    // An answer never comes first, some models refuse that.
    while gone + 1 < begin && messages[1 + gone]["role"] == "assistant" {
        gone += 1;
    }
    messages.drain(1..1 + gone);
    begin - gone
}

fn turn(request: &TurnRequest, tell: &Teller, talk: &Talk) -> Result<(), String> {
    let stop = talk.stop.flag();
    let port = ensure_local(&request.local, &|text| tell.tell(DriverEvent::Notice(text)), &stop)?;
    let model = model_of(port, request);
    let access = request.tools.as_ref();
    let there = access.and_then(|access| link::hello(&access.address, &access.ticket, &request.folder).ok()).map(|hello| hello.tools).unwrap_or_default();
    let mut tools = tools_for(&there, &model);
    let room = letters(model.fits);
    let mut messages = vec![json!({ "role": "system", "content": first_words(request, &tools, room) })];
    messages.extend(request.history.iter().map(|(role, text)| json!({ "role": role, "content": text })));
    let mut begin = messages.len();
    messages.push(json!({ "role": "user", "content": request.prompt }));

    let mut alike: (Call, usize) = Default::default();
    let mut tried_again = false;
    let mut rounds = 0;
    while rounds < MOST_ROUNDS {
        let offered: usize = tools.iter().map(|tool| offer(tool).to_string().len()).sum();
        // A quarter stays for the answer.
        begin = make_room(&mut messages, begin, (room * 3 / 4).saturating_sub(offered));
        let heard = match ask(port, request, &messages, &tools, tell, &stop) {
            Ok(heard) => heard,
            Err(why) if talk.stop.is_stopped() => return Err(why),
            // A server that was started without what tools need still answers.
            Err(why) if !tools.is_empty() && why.contains("jinja") => {
                tell.tell(DriverEvent::Notice("The server was started without --jinja, so the model works without the tools of Hex.".to_owned()));
                tools.clear();
                messages[0] = json!({ "role": "system", "content": first_words(request, &tools, room) });
                continue;
            }
            // The count of characters was too kind.
            Err(why) if !tried_again && why.contains("context") => {
                tried_again = true;
                begin = make_room(&mut messages, begin, room / 3);
                continue;
            }
            Err(why) => return Err(format!("Llama.cpp stopped: {why}")),
        };
        rounds += 1;
        if let Some(used) = heard.used {
            tell.tell(DriverEvent::Used(Used { fits: model.fits, ..used }));
        }
        if heard.finish == "length" {
            tell.tell(DriverEvent::Notice("The answer ends here because the model has no more room. A new chat, or a larger context in Local AI, gives it some.".to_owned()));
        }
        let mut calls = heard.calls;
        for (at, call) in calls.iter_mut().enumerate().filter(|(_, call)| call.id.is_empty()) {
            call.id = format!("call_{rounds}_{at}");
        }
        messages.push(said_by_model(&heard.text, &heard.thought, &calls));
        let Some(access) = access.filter(|_| !calls.is_empty()) else {
            if heard.text.trim().is_empty() && heard.finish != "length" {
                return Err("Llama.cpp stopped: the model answered nothing.".to_owned());
            }
            let more = talk.heard_or_over();
            if more.is_empty() {
                return Ok(());
            }
            messages.extend(more.into_iter().map(|text| json!({ "role": "user", "content": text })));
            continue;
        };
        let mut images = Vec::new();
        for call in &calls {
            if talk.stop.is_stopped() {
                return Err(STOPPED.to_owned());
            }
            let is_alike = (&alike.0.name, &alike.0.arguments) == (&call.name, &call.arguments);
            alike = (call.clone(), if is_alike { alike.1 + 1 } else { 1 });
            let answer = if alike.1 > MOST_ALIKE {
                Answer::error(format!("You have called {} with the same arguments {MOST_ALIKE} times. Its answer won't change. Try something else, or say what is missing.", call.name))
            } else {
                run_tool(access, request, call, tell, &talk.stop)
            };
            // One answer takes at most an eighth of the room.
            let mut text = start_of(&answer.said(), room / 8);
            for part in &answer.parts {
                match part {
                    Part::Image { mime, data } if model.sees => images.push(json!({ "type": "image_url", "image_url": { "url": format!("data:{mime};base64,{data}") } })),
                    Part::Image { .. } => text.push_str("\n(There is an image too, which you can't see.)"),
                    Part::Text(_) => {}
                }
            }
            messages.push(json!({ "role": "tool", "tool_call_id": call.id, "name": call.name, "content": text }));
        }
        if !images.is_empty() {
            images.insert(0, json!({ "type": "text", "text": "The images that belong to the answers above." }));
            messages.push(json!({ "role": "user", "content": images }));
        }
        messages.extend(talk.heard().into_iter().map(|text| json!({ "role": "user", "content": text })));
    }
    tell.tell(DriverEvent::Notice(format!("The model has called tools {MOST_ROUNDS} times without an end, so Hex has stopped it. Say what it should do next.")));
    Ok(())
}

fn said_by_model(text: &str, thought: &str, calls: &[Call]) -> Value {
    let mut said = json!({ "role": "assistant", "content": text });
    if !calls.is_empty() {
        let call = |call: &Call| json!({ "id": call.id, "type": "function", "function": { "name": call.name, "arguments": call.arguments } });
        said["tool_calls"] = calls.iter().map(call).collect();
        if !thought.is_empty() {
            said["reasoning_content"] = json!(thought);
        }
    }
    said
}

fn run_tool(access: &ToolsAccess, request: &TurnRequest, call: &Call, tell: &Teller, stop: &Cancel) -> Answer {
    let given = if call.arguments.trim().is_empty() { "{}" } else { &call.arguments };
    let arguments: Map<String, Value> = match serde_json::from_str(given) {
        Ok(arguments) => arguments,
        Err(why) => return Answer::error(format!("The arguments aren't a JSON object, {why}. Nothing was done.")),
    };
    tell.tell(DriverEvent::hex_tool(&call.name, &arguments));
    link::call(&access.address, &access.ticket, &request.folder, &call.name, arguments, stop).unwrap_or_else(|why| Answer::error(format!("Hex doesn't answer, {why}.")))
}

/// Asks the model once. Its words go to the chat as they come.
fn ask(port: u16, request: &TurnRequest, messages: &[Value], tools: &[&Tool], tell: &Teller, stop: &AtomicBool) -> Result<Heard, String> {
    let mut body = json!({ "messages": messages, "stream": true, "stream_options": { "include_usage": true }, "temperature": 0.2 });
    if !tools.is_empty() {
        body["tools"] = tools.iter().map(|tool| offer(tool)).collect();
        body["parallel_tool_calls"] = json!(true);
    }
    if !request.model.is_empty() {
        body["model"] = json!(request.model);
    }
    if let Some(effort) = effort_word(&request.effort) {
        body["reasoning_effort"] = json!(effort);
    }
    let mut heard = Heard::default();
    let mut has_begun = false;
    pieces(port, &body.to_string(), stop, &mut |piece| {
        if let Some(error) = piece.get("error") {
            return Err(error_words(error));
        }
        if let Some(words) = heard.take(piece) {
            // Models like to begin with an empty line.
            let words = if has_begun { words } else { words.trim_start().to_owned() };
            if !words.is_empty() {
                tell.tell(if has_begun { DriverEvent::MoreText(words) } else { DriverEvent::Text(words) });
                has_begun = true;
            }
        }
        Ok(())
    })?;
    Ok(heard)
}

fn error_words(error: &Value) -> String {
    error.get("message").and_then(Value::as_str).map_or_else(|| short(&error.to_string(), 200), |why| short(why, 300))
}

/// Reads for as long as it takes, and looks now and then whether it should stop.
struct Patient<'a> {
    stream: TcpStream,
    stop: &'a AtomicBool,
}

impl Read for Patient<'_> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        loop {
            if self.stop.load(Ordering::SeqCst) {
                return Err(io::Error::other(STOPPED));
            }
            match self.stream.read(into) {
                Err(why) if matches!(why.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {}
                read => return read,
            }
        }
    }
}

/// Asks for a completion and gives each piece of the answer to `each` when it comes.
fn pieces(port: u16, body: &str, stop: &AtomicBool, each: &mut dyn FnMut(&Value) -> Result<(), String>) -> Result<(), String> {
    let said = |why: io::Error| why.to_string();
    let address = SocketAddr::from(([127, 0, 0, 1], port));
    let mut stream = TcpStream::connect_timeout(&address, Duration::from_secs(2)).map_err(|why| format!("it can't be reached on port {port}, {why}"))?;
    stream.set_read_timeout(Some(Duration::from_millis(200))).map_err(said)?;
    let head = format!("POST /v1/chat/completions HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
    stream.write_all(head.as_bytes()).and_then(|()| stream.write_all(body.as_bytes())).map_err(said)?;

    let mut answer = BufReader::new(Patient { stream, stop });
    let mut line = String::new();
    answer.read_line(&mut line).map_err(said)?;
    let status: u16 = line.split_whitespace().nth(1).and_then(|status| status.parse().ok()).ok_or("it closed the connection without an answer")?;
    let mut in_chunks = false;
    loop {
        line.clear();
        if answer.read_line(&mut line).map_err(said)? == 0 || line.trim().is_empty() {
            break;
        }
        let header = line.to_ascii_lowercase();
        in_chunks |= header.starts_with("transfer-encoding:") && header.contains("chunked");
    }
    let mut answer: Box<dyn BufRead + '_> = if in_chunks { Box::new(BufReader::new(chunked_transfer::Decoder::new(answer))) } else { Box::new(answer) };
    if status / 100 != 2 {
        let mut whole = String::new();
        // What came until it broke off says enough.
        let _ = answer.take(64 * 1024).read_to_string(&mut whole);
        let error = serde_json::from_str::<Value>(&whole).ok().and_then(|whole| whole.get("error").map(error_words));
        return Err(error.unwrap_or_else(|| format!("the server answered {status}, {}", short(&whole, 200))));
    }
    loop {
        line.clear();
        if answer.read_line(&mut line).map_err(said)? == 0 {
            return Ok(());
        }
        // A line of a stream of events, or the whole answer of a server that doesn't stream.
        let data = line.strip_prefix("data:").or_else(|| line.strip_prefix("error:")).unwrap_or(&line).trim();
        if data == "[DONE]" {
            return Ok(());
        }
        if let Ok(piece) = serde_json::from_str::<Value>(data) {
            each(&if line.starts_with("error:") && piece.get("error").is_none() { json!({ "error": piece }) } else { piece })?;
        }
    }
}

#[cfg(test)]
mod tests;
