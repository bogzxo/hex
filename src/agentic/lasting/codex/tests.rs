//! The lines are of Codex 0.180, shortened.

use super::*;
use crate::agentic::lasting::tests::{ask, events, folder, here, request, said, tools};
use crate::agentic::model::ProviderKind;
use crate::agentic::models::Mark;

fn hears(codex: &mut Codex, line: &str) -> Out {
    let mut out = Out::default();
    codex.hear(&serde_json::from_str(&here(line)).expect("JSON"), &mut out);
    out
}

/// One whose conversation has begun, and what it was sent on the way.
fn codex(session: Option<&str>, asked: Ask) -> (Codex, Vec<Value>) {
    let mut codex = Codex::new(&TurnRequest { session: session.map(str::to_owned), tools: Some(tools()), folder: folder(), ..request(ProviderKind::Codex) });
    let mut out = Out::default();
    codex.begin(&mut out);
    codex.say(asked, &mut out);
    let mut lines = out.lines;
    for answer in [
        r#"{"id":1,"result":{"userAgent":"hex/0.180.0"}}"#,
        r#"{"id":2,"result":{"account":{"type":"chatgpt"},"requiresOpenaiAuth":true}}"#,
        r#"{"id":3,"result":{"thread":{"id":"t-1"},"model":"m"}}"#,
        r#"{"id":4,"result":{"turn":{"id":"u-1","status":"inProgress"}}}"#,
    ] {
        lines.extend(hears(&mut codex, answer).lines);
    }
    (codex, lines)
}

fn news(method: &str, params: &Value) -> String {
    let mut params = params.clone();
    params["threadId"] = json!("t-1");
    json!({ "method": method, "params": params }).to_string()
}

const OVER: &str = r#"{"method":"turn/completed","params":{"threadId":"t-1","turn":{"id":"u-1","status":"completed","error":null}}}"#;

#[test]
fn a_conversation_begins_with_the_tools_and_each_turn_with_its_rights() {
    let (_, lines) = codex(None, Ask { model: "m".into(), effort: Some("low".into()), ..ask("hello", PermissionMode::Plan) });
    let methods: Vec<_> = lines.iter().filter_map(|line| text(line, "/method")).collect();
    assert_eq!(methods, ["initialize", "initialized", "account/read", "config/read", "model/list", "thread/start", "turn/start"]);
    let hex = &lines[5]["params"]["config"]["mcp_servers.hex"];
    assert_eq!((&hex["args"], &hex["enabled"], &hex["env_vars"]), (&json!(["--mcp"]), &json!(true), &json!(["HEX_TOOLS", "HEX_TICKET"])));
    assert!(!lines.iter().any(|line| line.to_string().contains("secret-word")), "the ticket goes only into the environment");
    let turn = &lines[6]["params"];
    assert_eq!((&turn["sandboxPolicy"], &turn["approvalPolicy"], &turn["approvalsReviewer"]), (&json!({ "type": "readOnly" }), &json!("never"), &json!("user")));
    assert_eq!((&turn["model"], &turn["effort"], &turn["input"][0]["text"]), (&json!("m"), &json!("low"), &json!("hello")));
    let beside = turn["input"][1]["text"].as_str().expect("what Hex says to it");
    assert!(beside.starts_with("This part comes from Hex, not from the person.") && beside.contains("project"), "{beside}");
    let kinds = [PermissionMode::Auto, PermissionMode::AcceptEdits, PermissionMode::Judged, PermissionMode::Bypass].map(|mode| {
        let (approval, sandbox, reviewer) = rights(mode);
        format!("{approval} {} {reviewer}", text(&sandbox, "/type").unwrap_or_default())
    });
    assert_eq!(kinds, ["on-request readOnly user", "on-request workspaceWrite user", "on-request workspaceWrite auto_review", "never dangerFullAccess user"]);
    // The turn that runs keeps them, which the person has to know.
    let (mut codex, _) = self::codex(None, ask("hello", PermissionMode::Bypass));
    let mut out = Out::default();
    codex.mode(PermissionMode::Bypass, &mut out);
    assert!(out.events.is_empty());
    codex.mode(PermissionMode::Plan, &mut out);
    codex.mode(PermissionMode::Plan, &mut out);
    assert!(matches!(&out.events[..], [DriverEvent::Notice(_)]), "it is said once");
}

#[test]
fn a_conversation_that_is_gone_begins_anew_with_the_words_before() {
    let (_, lines) = codex(Some("t-0"), Ask { anew: "before, hello".into(), ..ask("hello", PermissionMode::Auto) });
    assert_eq!((text(&lines[5], "/method"), text(&lines[5], "/params/threadId")), (Some("thread/resume"), Some("t-0")));
    assert_eq!(text(&lines[6], "/params/input/0/text"), Some("hello"));
    let mut codex = Codex::new(&TurnRequest { session: Some("t-0".into()), ..request(ProviderKind::Codex) });
    let mut out = Out::default();
    codex.begin(&mut out);
    codex.say(Ask { anew: "before, hello".into(), ..ask("hello", PermissionMode::Auto) }, &mut out);
    hears(&mut codex, r#"{"id":1,"result":{}}"#);
    hears(&mut codex, r#"{"id":2,"result":{"account":null,"requiresOpenaiAuth":false}}"#);
    let there = hears(&mut codex, r#"{"error":{"code":-32600,"message":"no rollout found for thread id t-0"},"id":3}"#);
    assert_eq!(text(&there.lines[0], "/method"), Some("thread/start"));
    let there = hears(&mut codex, r#"{"id":4,"result":{"thread":{"id":"t-2"},"model":"a"}}"#);
    assert_eq!(there.events, [DriverEvent::Session("t-2".into()), DriverEvent::Uses("a".into())]);
    assert_eq!(text(&there.lines[0], "/params/input/0/text"), Some("before, hello"));
    // Started ahead, before anybody said something.
    let mut ahead = Codex::new(&TurnRequest { session: Some("t-0".into()), ..request(ProviderKind::Codex) });
    ahead.begin(&mut Out::default());
    hears(&mut ahead, r#"{"id":1,"result":{}}"#);
    hears(&mut ahead, r#"{"id":2,"result":{"account":null,"requiresOpenaiAuth":false}}"#);
    assert!(hears(&mut ahead, r#"{"error":{"code":-32600,"message":"no rollout found for thread id t-0"},"id":3}"#).forgot);
}

#[test]
fn it_says_its_words_in_pieces_and_a_changed_file_once() {
    let (mut codex, _) = codex(None, ask("hello", PermissionMode::Auto));
    let delta = |text: &str| news("item/agentMessage/delta", &json!({ "itemId": "m-1", "delta": text }));
    assert_eq!(events(&mut codex, &delta("I'll ")), [DriverEvent::Text("I'll ".into())]);
    assert_eq!(events(&mut codex, &delta("look.")), [DriverEvent::MoreText("look.".into())]);
    assert_eq!(events(&mut codex, &news("item/completed", &json!({ "item": { "type": "agentMessage", "id": "m-1", "text": "I'll look." } }))), []);
    let change = json!({ "item": { "type": "fileChange", "id": "c-1", "changes": [{ "path": "C:\\work\\a.txt", "kind": { "type": "add" }, "diff": "hello\n" }] } });
    let there = events(&mut codex, &news("item/started", &change));
    assert!(matches!(&there[..], [DriverEvent::Tool(_), DriverEvent::Change { path, tool, .. }] if path.ends_with("a.txt") && tool == "add"));
    assert_eq!(events(&mut codex, &news("item/completed", &change)), []);
    let runs = json!({ "item": { "type": "commandExecution", "id": "e-1", "command": "\"powershell.exe\" -Command 'git --version'", "commandActions": [{ "type": "unknown", "command": "git --version" }] } });
    assert_eq!(events(&mut codex, &news("item/started", &runs)), [DriverEvent::Tool("Run git --version".into())]);
    // A helper has a conversation of its own.
    assert_eq!(events(&mut codex, &delta("Help").replace("t-1", "t-9")), []);
    assert_eq!(events(&mut codex, &OVER.replace("t-1", "t-9")), []);
    assert_eq!(events(&mut codex, OVER), [DriverEvent::Finished { code: Some(0) }]);
}

#[test]
fn what_is_said_while_it_works_goes_into_the_turn_or_into_the_next() {
    let (mut codex, _) = codex(None, ask("count", PermissionMode::Auto));
    let mut out = Out::default();
    codex.say(ask("stop counting", PermissionMode::Auto), &mut out);
    assert_eq!((text(&out.lines[0], "/method"), text(&out.lines[0], "/params/expectedTurnId")), (Some("turn/steer"), Some("u-1")));
    assert!(hears(&mut codex, r#"{"id":5,"result":{"turnId":"u-1"}}"#).lines.is_empty());
    // The next one comes too late, so it has a turn of its own, before Hex hears that all is over.
    codex.say(ask("one more", PermissionMode::Auto), &mut out);
    hears(&mut codex, r#"{"error":{"code":-32600,"message":"no active turn to steer"},"id":6}"#);
    let there = hears(&mut codex, OVER);
    assert!(there.events.is_empty());
    assert_eq!((text(&there.lines[0], "/method"), text(&there.lines[0], "/params/input/0/text")), (Some("turn/start"), Some("one more")));
}

#[test]
fn it_waits_for_the_person() {
    let (mut codex, _) = codex(None, ask("change it", PermissionMode::Auto));
    events(&mut codex, &news("item/started", &json!({ "item": { "type": "fileChange", "id": "c-1", "changes": [{ "path": "C:\\work\\a.txt", "kind": { "type": "add" } }] } })));
    let asks = r#"{"method":"item/fileChange/requestApproval","id":0,"params":{"threadId":"t-1","turnId":"u-1","itemId":"c-1","reason":null}}"#;
    assert_eq!(events(&mut codex, asks), [DriverEvent::Asks(Question { number: 1, says: "wants to change a.txt".into(), about: About::Files })]);
    let mut out = Out::default();
    codex.answer(1, &Reply::Yes, &mut out);
    assert_eq!(out.lines[0], json!({ "id": 0, "result": { "decision": "accept" } }));
    let runs = r#"{"method":"item/commandExecution/requestApproval","id":1,"params":{"threadId":"t-1","itemId":"e-1","command":"pwsh -c 'git push'","commandActions":[{"type":"unknown","command":"git push"}],"reason":"It needs the network"}}"#;
    let there = events(&mut codex, runs);
    assert!(matches!(&there[..], [DriverEvent::Asks(Question { says, about: About::Command(command), .. })] if says == "wants to run `git push`. Reason: It needs the network" && command == "git push"));
    assert_eq!(events(&mut codex, &news("serverRequest/resolved", &json!({ "requestId": 1 }))), [DriverEvent::Withdrawn(2)]);
    // A sign-in that it would like to have from Hex isn't there.
    let there = hears(&mut codex, r#"{"method":"account/chatgptAuthTokens/refresh","id":2,"params":{"reason":"unauthorized"}}"#);
    assert!(there.events.is_empty() && there.lines[0].get("error").is_some());
    let there = hears(&mut codex, r#"{"method":"item/tool/requestUserInput","id":3,"params":{"threadId":"t-1","turnId":"u-1","itemId":"i","isBlocking":true,"questions":[{"id":"a","header":"h","question":"Which one?"}]}}"#);
    assert_eq!(said(&there.events), "Which one?");
    assert_eq!(there.lines[0]["result"], json!({ "answers": {} }));
}

#[test]
fn nobody_signed_in_is_known_before_a_conversation_begins() {
    let mut codex = Codex::new(&request(ProviderKind::Codex));
    let mut out = Out::default();
    codex.begin(&mut out);
    codex.say(ask("hello", PermissionMode::Auto), &mut out);
    hears(&mut codex, r#"{"id":1,"result":{}}"#);
    let there = hears(&mut codex, r#"{"id":2,"result":{"account":null,"requiresOpenaiAuth":true}}"#);
    assert!(there.signed_out && there.lines.is_empty());
    // It may also turn out later.
    let (mut codex, _) = self::codex(None, ask("hello", PermissionMode::Auto));
    assert!(hears(&mut codex, r#"{"method":"turn/completed","params":{"threadId":"t-1","turn":{"id":"u-1","status":"failed","error":{"message":"unexpected status 401 Unauthorized"}}}}"#).signed_out);
}

#[test]
fn asked_for_its_models_only_it_begins_no_conversation() {
    let mut codex = Codex::for_models(&request(ProviderKind::Codex));
    codex.begin(&mut Out::default());
    hears(&mut codex, r#"{"id":1,"result":{}}"#);
    let there = hears(&mut codex, r#"{"id":2,"result":{"account":{"type":"chatgpt"},"requiresOpenaiAuth":true}}"#);
    assert_eq!(there.lines.iter().map(|line| text(line, "/method")).collect::<Vec<_>>(), [Some("config/read"), Some("model/list")]);
    let models = r#"{"id":"models","result":{"data":[{"model":"a","displayName":"A","isDefault":true}]}}"#;
    assert!(events(&mut codex, models).is_empty(), "it isn't known yet which one is set");
    let settings = r#"{"id":"settings","result":{"config":{"model":"mine","mcp_servers":{"a":{"env":{"KEY":"secret-word"}}}}}}"#;
    let said = events(&mut codex, settings);
    assert!(!format!("{said:?} {:?}", codex.settings).contains("secret-word"), "nothing else of the settings is kept");
    let [DriverEvent::Models(models)] = &said[..] else { panic!("{said:?}") };
    assert_eq!(models.iter().map(|model| (model.value.as_str(), model.mark)).collect::<Vec<_>>(), [("mine", Mark::Own), ("a", Mark::No)]);
    // An older one has no such question.
    let mut codex = Codex::for_models(&request(ProviderKind::Codex));
    assert!(events(&mut codex, r#"{"id":"settings","error":{"message":"unknown method"}}"#).is_empty());
    let list = r#"{"id":"models","result":{"data":[{"model":"a","displayName":"A","isDefault":true}]}}"#;
    assert!(matches!(&events(&mut codex, list)[..], [DriverEvent::Models(models)] if models[0].mark == Mark::Recommended));
}

#[test]
fn stopping_waits_for_the_number_of_the_turn() {
    let mut codex = Codex::new(&request(ProviderKind::Codex));
    let mut out = Out::default();
    codex.begin(&mut out);
    codex.say(ask("count", PermissionMode::Auto), &mut out);
    hears(&mut codex, r#"{"id":1,"result":{}}"#);
    hears(&mut codex, r#"{"id":2,"result":{"account":null,"requiresOpenaiAuth":false}}"#);
    hears(&mut codex, r#"{"id":3,"result":{"thread":{"id":"t-1"}}}"#);
    let mut out = Out::default();
    codex.stop(&mut out);
    assert!(out.lines.is_empty() && out.events.is_empty());
    let there = hears(&mut codex, r#"{"id":4,"result":{"turn":{"id":"u-1"}}}"#);
    assert_eq!(text(&there.lines[0], "/method"), Some("turn/interrupt"));
    let there = events(&mut codex, &OVER.replace("completed\",\"error", "interrupted\",\"error"));
    assert_eq!(there, [DriverEvent::Finished { code: None }]);
}

#[test]
fn it_counts_what_is_new_also_of_its_helpers() {
    let (mut codex, _) = codex(None, ask("hello", PermissionMode::Auto));
    let usage = json!({ "tokenUsage": { "last": { "inputTokens": 21_000, "cachedInputTokens": 20_000, "outputTokens": 70 }, "modelContextWindow": 258_400 } });
    let used = news("thread/tokenUsage/updated", &usage);
    assert_eq!(hears(&mut codex, &used).events, [DriverEvent::Used(Used { tokens: 1_070, again: 20_000, context: 21_070, fits: 258_400 })]);
    assert_eq!(hears(&mut codex, &used.replace("t-1", "t-2")).events, [DriverEvent::Used(Used { tokens: 1_070, again: 20_000, context: 0, fits: 0 })]);
    hears(&mut codex, OVER);
    assert_eq!(hears(&mut codex, &used).events, [], "one that is carried on repeats the last count");
}

#[test]
fn a_try_of_many_is_said_and_the_last_one_is_the_end_of_the_turn() {
    let (mut codex, _) = codex(None, ask("hello", PermissionMode::Auto));
    let error = |again: bool| news("error", &json!({ "error": { "message": "Reconnecting... 2/5" }, "willRetry": again, "turnId": "u-1" }));
    assert_eq!(events(&mut codex, &error(true)), [DriverEvent::Retry("Reconnecting... 2/5. Retrying.".into())]);
    assert!(events(&mut codex, &error(false)).is_empty(), "the turn says it itself");
}

/// A line of the conversation of one of its agents.
fn theirs(thread: &str, method: &str, params: &Value) -> String {
    news(method, params).replace("\"t-1\"", &format!("\"{thread}\""))
}

fn starts(thread: &str, path: &str) -> String {
    news("item/started", &json!({ "item": { "type": "subAgentActivity", "id": "c-1", "kind": "started", "agentThreadId": thread, "agentPath": path } }))
}

fn began(id: &str, of: Option<&str>, name: &str) -> DriverEvent {
    DriverEvent::HelperBegan { id: id.into(), of: of.map(str::to_owned), name: name.into(), task: String::new() }
}

fn over(thread: &str, turn: &str, status: &str) -> String {
    theirs(thread, "turn/completed", &json!({ "turn": { "id": turn, "status": status, "error": null } }))
}

#[test]
fn an_agent_of_its_own_is_followed_from_its_name_to_its_answer() {
    let of = |event| DriverEvent::Of("h-1".into(), Box::new(event));
    let (mut codex, _) = codex(None, ask("count", PermissionMode::Auto));
    assert_eq!(events(&mut codex, &starts("h-1", "/root/line_count")), [began("h-1", None, "Line count")]);
    assert_eq!(events(&mut codex, &starts("h-1", "/root/line_count").replace("item/started", "item/completed")), [], "it says each thing twice");
    assert_eq!(events(&mut codex, &theirs("h-1", "turn/started", &json!({ "turn": { "id": "u-2" } }))), []);
    let runs = json!({ "item": { "type": "commandExecution", "id": "e-1", "command": "pwsh -c 'wc a.txt'", "commandActions": [{ "type": "unknown", "command": "wc a.txt" }] } });
    assert_eq!(events(&mut codex, &theirs("h-1", "item/started", &runs)), [of(DriverEvent::Tool("Run wc a.txt".into()))]);
    let asks = r#"{"method":"item/commandExecution/requestApproval","id":7,"params":{"threadId":"h-1","itemId":"e-1","command":"wc a.txt"}}"#;
    let question = Question { number: 1, says: "wants to run `wc a.txt`".into(), about: About::Command("wc a.txt".into()) };
    assert_eq!(events(&mut codex, asks), [of(DriverEvent::Asks(question))]);
    let says = |text: &str| json!({ "item": { "type": "agentMessage", "id": "m-1", "text": text } });
    assert_eq!(events(&mut codex, &theirs("h-1", "item/completed", &says("3"))), [of(DriverEvent::Text("3".into()))]);
    // One of its agents begins one, and the path says so.
    let below = theirs("h-1", "item/started", &json!({ "item": { "type": "subAgentActivity", "id": "c-2", "kind": "started", "agentThreadId": "h-2", "agentPath": "/root/line_count/words" } }));
    assert_eq!(events(&mut codex, &below), [began("h-2", Some("h-1"), "Words")]);
    let done = |id: &str, answer: Option<&str>| DriverEvent::HelperEnded { id: id.into(), state: ChatState::Done, answer: answer.map(str::to_owned) };
    assert_eq!(events(&mut codex, &over("h-1", "u-2", "completed")), [done("h-1", Some("3"))]);
    // The turn is over, and one still works.
    assert_eq!(events(&mut codex, OVER), []);
    assert_eq!(events(&mut codex, &over("h-2", "u-3", "completed")), [done("h-2", None), DriverEvent::Finished { code: Some(0) }]);
}

#[test]
fn whoever_stops_the_chat_stops_its_agents_too() {
    let (mut codex, _) = codex(None, ask("count", PermissionMode::Auto));
    for (thread, path, turn) in [("h-1", "/root/first", "u-2"), ("h-2", "/root/second", "u-3")] {
        events(&mut codex, &starts(thread, path));
        events(&mut codex, &theirs(thread, "turn/started", &json!({ "turn": { "id": turn } })));
    }
    let mut out = Out::default();
    assert!(codex.stop_helper("h-1", &mut out) && !codex.stop_helper("h-3", &mut out));
    assert_eq!((text(&out.lines[0], "/method"), &out.lines[0]["params"]), (Some("turn/interrupt"), &json!({ "threadId": "h-1", "turnId": "u-2" })));
    let stopped = |id: &str| DriverEvent::HelperEnded { id: id.into(), state: ChatState::Stopped, answer: None };
    assert_eq!(events(&mut codex, &over("h-1", "u-2", "interrupted")), [stopped("h-1")]);
    let mut out = Out::default();
    codex.stop(&mut out);
    let whom: Vec<_> = out.lines.iter().map(|line| text(line, "/params/threadId")).collect();
    assert_eq!(whom, [Some("t-1"), Some("h-2")]);
    assert_eq!(events(&mut codex, &OVER.replace("completed\",\"error", "interrupted\",\"error")), []);
    assert_eq!(events(&mut codex, &over("h-2", "u-3", "interrupted")), [stopped("h-2"), DriverEvent::Finished { code: None }]);
}

#[test]
fn the_reason_of_a_no_goes_into_the_turn_behind_it() {
    let (mut codex, _) = codex(None, ask("run it", PermissionMode::Auto));
    let asks = r#"{"method":"item/commandExecution/requestApproval","id":7,"params":{"threadId":"t-1","itemId":"e-1","command":"ls"}}"#;
    events(&mut codex, asks);
    let mut out = Out::default();
    codex.answer(1, &Reply::Because("Use another folder.".into()), &mut out);
    assert_eq!(out.lines[0], json!({ "id": 7, "result": { "decision": "decline" } }));
    assert_eq!(text(&out.lines[1], "/method"), Some("turn/steer"));
    let said = text(&out.lines[1], "/params/input/0/text").unwrap_or_default();
    assert!(said.contains("not from the person. The command was not run. Use another folder."), "{said}");
}
