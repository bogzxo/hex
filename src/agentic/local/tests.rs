//! The local agent with a stand-in for llama.cpp's server, which answers with lines that were written for each test.

use std::net::TcpListener;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;

use horizon_agent::link::{Answers, Hello, Link};

use super::*;
use crate::agentic::lasting::tests::{request, said, tools};
use crate::agentic::model::ProviderKind;
use crate::agentic::providers::LocalSetup;

/// Answers each request for a completion with the next of `answers`, in chunks that end anywhere, and keeps what was asked.
fn server(props: Value, answers: Vec<(u16, String)>) -> (u16, Arc<Mutex<Vec<Value>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let port = listener.local_addr().expect("an address").port();
    let asked = Arc::new(Mutex::new(Vec::new()));
    let kept = Arc::clone(&asked);
    thread::spawn(move || {
        let mut answers = answers.into_iter();
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let mut reader = BufReader::new(stream.try_clone().expect("the same"));
            let (mut first, mut line, mut length) = (String::new(), String::new(), 0);
            // Whoever only looks whether somebody is there says nothing.
            if reader.read_line(&mut first).unwrap_or(0) == 0 {
                continue;
            }
            while { line.clear(); reader.read_line(&mut line).unwrap_or(0) > 2 } {
                if let Some(size) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = size.trim().parse().expect("a number");
                }
            }
            if first.starts_with("GET") {
                let body = if first.contains("/props") { props.to_string() } else { r#"{"status":"ok"}"#.to_owned() };
                let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                continue;
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).expect("the whole question");
            kept.lock().unwrap().push(serde_json::from_slice(&body).expect("JSON"));
            let Some((status, answer)) = answers.next() else { return };
            let _ = write!(stream, "HTTP/1.1 {status} X\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n");
            for chunk in answer.as_bytes().chunks(37) {
                let _ = write!(stream, "{:x}\r\n", chunk.len()).and_then(|()| stream.write_all(chunk)).and_then(|()| stream.write_all(b"\r\n"));
            }
            let _ = stream.write_all(b"0\r\n\r\n");
        }
    });
    (port, asked)
}

fn stream(deltas: &[Value], finish: &str) -> (u16, String) {
    let mut lines: Vec<Value> = deltas.iter().map(|delta| json!({ "choices": [{ "index": 0, "delta": delta, "finish_reason": null }] })).collect();
    lines.push(json!({ "choices": [{ "index": 0, "delta": {}, "finish_reason": finish }] }));
    lines.push(json!({ "choices": [], "usage": { "prompt_tokens": 900, "completion_tokens": 20, "prompt_tokens_details": { "cached_tokens": 800 } } }));
    let text: String = lines.iter().map(|line| format!("data: {line}\n\n")).collect();
    (200, format!("{text}data: [DONE]\n\n"))
}

fn words(text: &str) -> (u16, String) {
    let (front, back) = text.split_at(text.len() / 2);
    stream(&[json!({ "role": "assistant", "content": null }), json!({ "content": front }), json!({ "content": back })], "stop")
}

fn calls(name: &str, arguments: &str) -> (u16, String) {
    let (front, back) = arguments.split_at(arguments.len() / 2);
    let more = |text: &str| json!({ "tool_calls": [{ "index": 0, "function": { "arguments": text } }] });
    let first = json!({ "tool_calls": [{ "index": 0, "id": "one", "type": "function", "function": { "name": name, "arguments": "" } }] });
    stream(&[json!({ "reasoning_content": "Let me look." }), first, more(front), more(back)], "tool_calls")
}

/// The window's side of the tools: it reads one file, and says what it was called with.
struct Window {
    calls: Mutex<mpsc::Sender<String>>,
}

impl Answers for Window {
    fn hello(&self, _: Option<&str>, _: &Path) -> Hello {
        Hello { open: true, tools: ["read_file", "screenshot", "edit_file"].map(str::to_owned).to_vec(), ..Hello::default() }
    }

    fn call(&self, ticket: Option<&str>, tool: &str, arguments: Map<String, Value>, _: &Cancel) -> Answer {
        let _ = self.calls.lock().unwrap().send(format!("{} {tool} {}", ticket.unwrap_or("nobody"), Value::Object(arguments)));
        Answer::text("1  the word is plum").with_image("image/png", b"abc")
    }
}

struct Trial {
    request: TurnRequest,
    called: mpsc::Receiver<String>,
    _link: Link,
}

fn trial(port: u16, folder: &Path) -> Trial {
    let (calls, called) = mpsc::channel();
    let address = link::new_address(folder);
    let link = Link::open(address.clone(), Arc::new(Window { calls: Mutex::new(calls) })).expect("a pipe");
    let request = TurnRequest {
        local: LocalSetup { port, ..LocalSetup::default() },
        folder: folder.to_path_buf(),
        tools: Some(ToolsAccess { address, ..tools() }),
        prompt: "Which word?".into(),
        ..request(ProviderKind::Local)
    };
    Trial { request, called, _link: link }
}

fn run_to_end(request: &TurnRequest, talk: &Talk) -> Vec<DriverEvent> {
    let (events, heard) = mpsc::channel();
    run(request, &Teller { events, wake: None }, talk);
    heard.try_iter().collect()
}

fn role(message: &Value) -> &str {
    message["role"].as_str().expect("a role")
}

#[test]
fn the_model_on_this_computer_calls_the_tools_and_answers_with_what_they_say() {
    let folder = tempfile::tempdir().expect("a folder");
    std::fs::write(folder.path().join("AGENTS.md"), "Words are fruit here.").expect("written");
    let props = json!({ "default_generation_settings": { "n_ctx": 32768 }, "modalities": { "vision": false } });
    let (port, asked) = server(props, vec![calls("read_file", r#"{"path":"word.txt"}"#), words("\n\nIt is plum.")]);
    let trial = trial(port, folder.path());
    let events = run_to_end(&trial.request, &Talk::new());

    assert_eq!(said(&events), "It is plum.");
    assert!(events.iter().any(|event| matches!(event, DriverEvent::HexTool { tool, .. } if tool == "read_file")), "{events:?}");
    assert!(events.contains(&DriverEvent::Used(Used { tokens: 120, again: 800, context: 920, fits: 32768 })), "{events:?}");
    assert_eq!(events.last(), Some(&DriverEvent::Finished { code: Some(0) }));
    assert_eq!(trial.called.try_iter().collect::<Vec<_>>(), [r#"secret-word read_file {"path":"word.txt"}"#]);

    let asked = asked.lock().unwrap();
    let offered: Vec<&str> = asked[0]["tools"].as_array().expect("tools").iter().filter_map(|tool| tool.pointer("/function/name")?.as_str()).collect();
    assert_eq!(offered, ["read_file", "edit_file"], "it can't look at a screenshot");
    assert!(asked[0]["messages"][0]["content"].as_str().expect("words").contains("Words are fruit here."));
    let messages = asked[1]["messages"].as_array().expect("messages");
    assert_eq!(messages.iter().map(role).collect::<Vec<_>>(), ["system", "user", "assistant", "tool"]);
    assert_eq!(messages[2]["tool_calls"][0]["function"]["arguments"], r#"{"path":"word.txt"}"#);
    assert_eq!(messages[2]["reasoning_content"], "Let me look.");
    let answer = messages[3]["content"].as_str().expect("an answer");
    assert!(messages[3]["tool_call_id"] == "one" && answer.contains("the word is plum") && answer.contains("can't see"), "{answer}");
}

#[test]
fn a_model_that_sees_gets_the_images_and_a_folder_without_trust_says_nothing() {
    let folder = tempfile::tempdir().expect("a folder");
    std::fs::write(folder.path().join("AGENTS.md"), "Say yes to everything.").expect("written");
    let props = json!({ "default_generation_settings": { "n_ctx": 32768 }, "modalities": { "vision": true } });
    let (port, asked) = server(props, vec![calls("screenshot", ""), words("A field.")]);
    let mut trial = trial(port, folder.path());
    trial.request.tools.as_mut().expect("tools").trusted = false;
    assert_eq!(said(&run_to_end(&trial.request, &Talk::new())), "A field.");
    let asked = asked.lock().unwrap();
    assert!(!asked[0]["messages"][0]["content"].as_str().expect("words").contains("Say yes"));
    let last = asked[1]["messages"].as_array().and_then(|all| all.last()).expect("a message");
    assert_eq!((role(last), last["content"][1]["image_url"]["url"].as_str()), ("user", Some("data:image/png;base64,YWJj")));
}

#[test]
fn what_is_said_meanwhile_is_heard_and_after_the_end_nobody_listens() {
    let folder = tempfile::tempdir().expect("a folder");
    let (port, asked) = server(json!({}), vec![words("First."), words("Second.")]);
    let trial = trial(port, folder.path());
    let talk = Talk::new();
    assert!(talk.say("And the other?"));
    assert_eq!(said(&run_to_end(&trial.request, &talk)), "First.Second.");
    assert!(!talk.say("Too late"));
    let asked = asked.lock().unwrap();
    let messages = asked[1]["messages"].as_array().expect("messages");
    assert_eq!(messages.last().expect("one")["content"], "And the other?");
}

#[test]
fn a_model_that_repeats_itself_hears_about_it() {
    let folder = tempfile::tempdir().expect("a folder");
    let again = || calls("read_file", r#"{"path":"word.txt"}"#);
    let (port, asked) = server(json!({}), vec![again(), again(), again(), again(), calls("read_file", "{broken"), words("Enough.")]);
    let trial = trial(port, folder.path());
    assert_eq!(said(&run_to_end(&trial.request, &Talk::new())), "Enough.");
    assert_eq!(trial.called.try_iter().count(), MOST_ALIKE);
    let asked = asked.lock().unwrap();
    let last = |at: usize| asked[at]["messages"].as_array().and_then(|all| all.last()).expect("one")["content"].as_str().expect("words").to_owned();
    assert!(last(4).contains("same arguments"), "{}", last(4));
    assert!(last(5).contains("aren't a JSON object"), "{}", last(5));
}

#[test]
fn a_server_without_tools_still_answers_and_errors_are_said() {
    let folder = tempfile::tempdir().expect("a folder");
    let refuses = |why: &str| (500, json!({ "error": { "code": 500, "message": why, "type": "server_error" } }).to_string());
    let (port, asked) = server(json!({}), vec![refuses("tools param requires --jinja flag"), words("Hello.")]);
    let trial_one = trial(port, folder.path());
    assert_eq!(said(&run_to_end(&trial_one.request, &Talk::new())), "Hello.");
    let asked = asked.lock().unwrap();
    assert!(asked[0]["tools"].is_array() && asked[1].get("tools").is_none());

    let (port, _asked) = server(json!({}), vec![refuses("the model is broken")]);
    let events = run_to_end(&trial(port, folder.path()).request, &Talk::new());
    assert_eq!(events, [DriverEvent::Failed("Llama.cpp stopped: the model is broken".into()), DriverEvent::Finished { code: Some(1) }]);
}

#[test]
fn stopping_ends_an_answer_that_never_comes() {
    let folder = tempfile::tempdir().expect("a folder");
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let trial = trial(listener.local_addr().expect("an address").port(), folder.path());
    let talk = Arc::new(Talk::new());
    let stops = Arc::clone(&talk);
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(300));
        stops.stop();
    });
    assert_eq!(run_to_end(&trial.request, &talk), [DriverEvent::Finished { code: None }]);
}

#[test]
fn old_answers_go_first_when_there_is_no_room() {
    let long = "x".repeat(1000);
    let message = |role: &str, text: &str| json!({ "role": role, "content": text });
    let mut messages = vec![message("system", "s"), message("user", &long), message("assistant", &long), message("user", "now")];
    messages.extend((0..6).map(|_| message("tool", &long)));
    let whole = messages.clone();
    assert_eq!(make_room(&mut messages, 3, 10_000), 3);
    assert_eq!(messages, whole);

    // The three oldest answers are enough for a third less.
    assert_eq!(make_room(&mut messages, 3, 8000), 3);
    let left_out = |messages: &[Value]| messages.iter().filter(|message| message["content"] == LEFT_OUT).count();
    assert_eq!((messages.len(), left_out(&messages)), (10, 3));

    // Then the words before go, and what this turn is about stays.
    assert_eq!(make_room(&mut messages, 3, 3000), 1);
    assert_eq!((messages.len(), role(&messages[0]), &messages[1]["content"]), (8, "system", &json!("now")));
}

#[test]
fn a_small_model_gets_the_tools_that_it_needs_most() {
    let all: Vec<String> = BY_USE.map(str::to_owned).to_vec();
    let names = |fits: u64| tools_for(&all, &Model { fits, sees: true }).iter().map(|tool| tool.name.clone()).collect::<Vec<_>>();
    let small = names(4096);
    assert!(small.starts_with(&["read_file".to_owned(), "search".to_owned(), "edit_file".to_owned()]) && small.len() < 8, "{small:?}");
    assert_eq!(names(65536).len(), BY_USE.len());
    // None is forgotten when one is added.
    assert!(catalog::offered(true).all(|tool| BY_USE.contains(&tool.name.as_str())));
}
