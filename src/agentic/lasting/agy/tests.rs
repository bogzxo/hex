//! The lines are of `agy` 1.6.4, shortened.

use super::*;
use crate::agentic::lasting::tests::{ask, events, folder, here, request, tools};
use crate::agentic::model::ProviderKind;

const SESSION: &str = r#"{"jsonrpc":"2.0","result":{"sessionId":"s-1","configOptions":[{"id":"model","currentValue":"neon"},{"id":"thought_level","currentValue":"high"},{"id":"mode","currentValue":"default"}]},"id":2}"#;

fn hears(agy: &mut Agy, line: &str) -> Out {
    let mut out = Out::default();
    agy.hear(&serde_json::from_str(&here(line)).expect("JSON"), &mut out);
    out
}

fn agy(session: Option<&str>, asked: Ask) -> (Agy, Vec<Value>) {
    let mut agy = Agy::new(&TurnRequest { session: session.map(str::to_owned), tools: Some(tools()), folder: folder(), ..request(ProviderKind::Antigravity) });
    let mut out = Out::default();
    agy.begin(&mut out);
    agy.say(asked, &mut out);
    let mut lines = out.lines;
    lines.extend(hears(&mut agy, r#"{"jsonrpc":"2.0","result":{"protocolVersion":1},"id":1}"#).lines);
    (agy, lines)
}

fn update(update: &Value) -> String {
    json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "sessionId": "s-1", "update": update } }).to_string()
}

fn call(name: &str, kind: &str, title: &str, input: &Value) -> Value {
    json!({ "sessionUpdate": "tool_call", "toolCallId": "c-1", "name": name, "status": "pending", "kind": kind, "title": title, "locations": [{ "path": "C:\\work\\a.txt" }], "rawInput": input })
}

fn permission(call: &Value) -> String {
    json!({ "jsonrpc": "2.0", "id": "7", "method": "session/request_permission", "params": { "sessionId": "s-1", "toolCall": call, "options": [
        { "optionId": "allow", "name": "Allow", "kind": "allow_once" }, { "optionId": "deny", "name": "Deny", "kind": "reject_once" }] } })
    .to_string()
}

#[test]
fn a_session_begins_with_the_tools_and_is_set_before_the_first_words() {
    let (mut agy, lines) = agy(None, Ask { model: "carbon".into(), effort: Some("low".into()), ..ask("hello", PermissionMode::Plan) });
    assert_eq!(text(&lines[1], "/method"), Some("session/new"));
    let server = &lines[1]["params"]["mcpServers"][0];
    assert_eq!((&server["name"], &server["env"][1]), (&json!(SERVER), &json!({ "name": "HEX_TICKET", "value": "secret-word" })));
    let there = hears(&mut agy, SESSION);
    assert_eq!(there.events, [DriverEvent::Session("s-1".into()), DriverEvent::Uses("neon".into())]);
    let set: Vec<_> = there.lines.iter().map(|line| (text(line, "/method").unwrap_or_default(), text(line, "/params/value").unwrap_or_default())).collect();
    let option = "session/set_config_option";
    assert_eq!(set, [(option, "carbon"), (option, "low"), (option, "plan"), ("session/prompt", "")]);
    // What it was told already isn't said again.
    let mut out = Out::default();
    agy.say(Ask { model: "carbon".into(), effort: Some("low".into()), ..ask("and now", PermissionMode::Plan) }, &mut out);
    assert_eq!(out.lines.len(), 1);
    assert_eq!(text(&out.lines[0], "/params/prompt/0/text"), Some("and now"));
}

#[test]
fn a_session_that_is_gone_begins_anew_with_the_words_before() {
    let (mut agy, lines) = agy(Some("s-0"), Ask { anew: "before, hello".into(), ..ask("hello", PermissionMode::Auto) });
    assert_eq!((text(&lines[1], "/method"), text(&lines[1], "/params/sessionId")), (Some("session/resume"), Some("s-0")));
    let there = hears(&mut agy, r#"{"jsonrpc":"2.0","error":{"code":-32603,"message":"Failed to read session s-0; retry, or load it with session/load"},"id":2}"#);
    assert_eq!(text(&there.lines[0], "/method"), Some("session/new"));
    let there = hears(&mut agy, &SESSION.replace("\"id\":2}", "\"id\":3}"));
    assert_eq!(text(&there.lines[0], "/params/prompt/0/text"), Some("before, hello"));
    assert!(text(&there.lines[0], "/params/prompt/1/text").is_some_and(|beside| beside.starts_with("This part comes from Hex")));
    // Started ahead, before anybody said something.
    let mut ahead = Agy::new(&TurnRequest { session: Some("s-0".into()), ..request(ProviderKind::Antigravity) });
    ahead.begin(&mut Out::default());
    hears(&mut ahead, r#"{"jsonrpc":"2.0","result":{"protocolVersion":1},"id":1}"#);
    assert!(hears(&mut ahead, r#"{"jsonrpc":"2.0","error":{"code":-32603,"message":"Failed to read session s-0"},"id":2}"#).forgot);
}

#[test]
fn its_words_tools_and_changes_arrive_and_two_prompts_are_one_turn() {
    let (mut agy, _) = agy(None, ask("change it", PermissionMode::Auto));
    hears(&mut agy, SESSION);
    let says = |text: &str| update(&json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": text } }));
    assert_eq!(events(&mut agy, &says("I ")), [DriverEvent::Text("I ".into())]);
    assert_eq!(events(&mut agy, &says("look.")), [DriverEvent::MoreText("look.".into())]);
    let there = events(&mut agy, &update(&call("edit_file", "edit", "File a.txt", &json!({ "Path": "C:\\work\\a.txt", "Target": "hello", "Replacement": "bye" }))));
    assert!(matches!(&there[..], [DriverEvent::Tool(_), DriverEvent::Change { path, old, new, .. }] if path.ends_with("a.txt") && old == "hello" && new == "bye"));
    assert_eq!(events(&mut agy, &says("Done.")), [DriverEvent::Text("Done.".into())]);
    let tool = call("call_mcp_tool", "execute", "MCP Tool problems", &json!({ "ServerName": SERVER, "ToolName": "problems", "Arguments": {} }));
    assert_eq!(events(&mut agy, &update(&tool)), [DriverEvent::HexTool { tool: "problems".into(), says: "Looking for problems in the project".into() }]);
    let mut out = Out::default();
    agy.say(ask("and that", PermissionMode::Auto), &mut out);
    // It ends the first prompt at once and answers both in the second.
    assert_eq!(events(&mut agy, r#"{"jsonrpc":"2.0","result":{"stopReason":"end_turn"},"id":3}"#), []);
    assert_eq!(events(&mut agy, r#"{"jsonrpc":"2.0","result":{"stopReason":"end_turn"},"id":4}"#), [DriverEvent::Finished { code: Some(0) }]);
    assert_eq!(events(&mut agy, &says("late")), [], "no turn begins by itself");
}

#[test]
fn a_no_ends_its_work_and_the_chat_says_so_in_plain_words() {
    const DENIED: &str = "permission check failed for unsandboxed \"git --version\": user denied permission to run command:";
    let over = |id: u64| json!({ "jsonrpc": "2.0", "result": { "stopReason": "end_turn" }, "id": id }).to_string();
    let (mut agy, _) = agy(None, ask("run it", PermissionMode::Auto));
    hears(&mut agy, SESSION);
    let runs = call("run_command", "execute", "git --version", &json!({ "CommandLine": "git --version" }));
    let failed = json!({ "sessionUpdate": "tool_call_update", "toolCallId": "c", "status": "failed", "title": "git --version", "kind": "execute", "content": [{ "type": "content", "content": { "type": "text", "text": DENIED } }] });
    events(&mut agy, &permission(&runs));
    agy.answer(1, &Reply::No, &mut Out::default());
    assert_eq!(events(&mut agy, &update(&failed)), []);
    let end = events(&mut agy, &over(3));
    assert!(matches!(&end[..], [DriverEvent::Notice(says), DriverEvent::Finished { code: Some(0) }] if says.contains("when a request is denied")), "{end:?}");
    // One that fails by itself is told, and so is nothing at the end of the next work.
    let mut out = Out::default();
    agy.say(ask("again", PermissionMode::Auto), &mut out);
    assert_eq!(events(&mut agy, &update(&failed)).len(), 1);
    assert_eq!(events(&mut agy, &over(4)), [DriverEvent::Finished { code: Some(0) }]);
}

#[test]
fn it_waits_for_the_person_but_not_for_the_tools_of_hex() {
    let (mut agy, _) = agy(None, ask("run it", PermissionMode::Auto));
    hears(&mut agy, SESSION);
    let runs = call("run_command", "execute", "git --version", &json!({ "CommandLine": "git --version" }));
    assert_eq!(events(&mut agy, &permission(&runs)), [DriverEvent::Asks(Question { number: 1, says: "wants to run `git --version`".into(), about: About::Command("git --version".into()) })]);
    let mut out = Out::default();
    agy.answer(1, &Reply::No, &mut out);
    assert_eq!(out.lines[0], json!({ "jsonrpc": "2.0", "id": "7", "result": { "outcome": { "outcome": "selected", "optionId": "deny" } } }));
    let edits = call("write_file", "edit", "File a.txt", &json!({}));
    assert_eq!(events(&mut agy, &permission(&edits)), [DriverEvent::Asks(Question { number: 2, says: "wants to change a.txt".into(), about: About::Files })]);
    let server = |name: &str| permission(&call("call_mcp_tool", "execute", "MCP Tool problems", &json!({ "ServerName": name, "ToolName": "problems" })));
    let there = hears(&mut agy, &server(SERVER));
    assert!(there.events.is_empty() && there.lines[0]["result"]["outcome"]["optionId"] == "allow");
    assert!(matches!(&events(&mut agy, &server("another"))[..], [DriverEvent::Asks(Question { about: About::Once, .. })]));
    // Whoever stops doesn't leave it waiting.
    let mut out = Out::default();
    agy.stop(&mut out);
    let cancelled = out.lines.iter().filter(|line| text(line, "/result/outcome/outcome") == Some("cancelled")).count();
    assert_eq!((cancelled, out.lines.last().and_then(|line| text(line, "/method"))), (2, Some("session/cancel")));
    assert_eq!(events(&mut agy, r#"{"jsonrpc":"2.0","result":{"stopReason":"cancelled"},"id":3}"#), [DriverEvent::Finished { code: None }]);
}

#[test]
fn without_its_service_it_has_no_models_and_says_so() {
    let (mut agy, _) = agy(None, ask("hello", PermissionMode::Auto));
    let there = hears(&mut agy, r#"{"jsonrpc":"2.0","result":{"sessionId":"s-1","configOptions":[{"id":"mode","currentValue":"default"}]},"id":2}"#);
    assert!(there.useless.is_some_and(|why| why.contains("can't reach its service")));
    assert!(!there.signed_out && there.lines.is_empty() && there.events.is_empty());
}

#[test]
fn nobody_signed_in_is_known_before_a_session_begins() {
    let (mut agy, _) = agy(None, ask("hello", PermissionMode::Auto));
    let there = hears(&mut agy, r#"{"jsonrpc":"2.0","error":{"code":-32000,"message":"Authentication required"},"id":2}"#);
    assert!(there.signed_out && there.lines.is_empty() && there.events.is_empty());
}

#[test]
fn it_counts_what_is_new_since_the_last_count_of_the_turn() {
    let (mut agy, _) = agy(None, ask("hello", PermissionMode::Auto));
    hears(&mut agy, SESSION);
    let usage = |input: u64, output: u64, again: u64, used: u64| {
        let turn = json!({ "inputTokens": input, "outputTokens": output, "cachedReadTokens": again });
        update(&json!({ "sessionUpdate": "usage_update", "used": used, "size": 1_048_576, "_meta": { "antigravity": { "turnUsage": turn } } }))
    };
    let used = |tokens, again, context| [DriverEvent::Used(Used { tokens, again, context, fits: 1_048_576 })];
    assert_eq!(hears(&mut agy, &usage(15_000, 300, 0, 15_300)).events, used(15_300, 0, 15_300));
    assert_eq!(hears(&mut agy, &usage(17_000, 400, 13_000, 15_600)).events, used(2_100, 13_000, 15_600));
}

#[test]
fn an_agent_of_its_own_is_known_by_the_words_of_its_task() {
    let of = |call: &str, event| DriverEvent::Of(call.into(), Box::new(event));
    let (mut agy, _) = agy(None, ask("count", PermissionMode::Auto));
    hears(&mut agy, SESSION);
    let starts = |id: &str, file: &str| {
        let input = json!({ "Prompt": format!("Count the lines of `{file}` with one command."), "Role": "Line Counter", "TypeName": "self" });
        update(&json!({ "sessionUpdate": "tool_call", "toolCallId": id, "name": "invoke_subagent", "status": "in_progress", "kind": "other", "title": "Run invoke_subagent", "rawInput": input }))
    };
    let began = |id: &str, file: &str| DriverEvent::HelperBegan { id: id.into(), of: None, name: "Line Counter".into(), task: format!("Count the lines of `{file}` with one command.") };
    assert_eq!(events(&mut agy, &starts("c-1", "notes.txt")), [began("c-1", "notes.txt")]);
    assert_eq!(events(&mut agy, &starts("c-1", "notes.txt").replace("tool_call\"", "tool_call_update\"")), [], "that it is called is all that this says");
    assert_eq!(events(&mut agy, &starts("c-2", "lamps.txt")), [began("c-2", "lamps.txt")]);
    // The second one is the first to do something.
    let mut runs = call("run_command", "execute", "wc lamps.txt", &json!({ "CommandLine": "wc lamps.txt" }));
    runs["toolCallId"] = json!("77fc:call_1");
    assert_eq!(events(&mut agy, &update(&runs)), [of("c-2", DriverEvent::Tool("Run wc lamps.txt".into()))]);
    let question = Question { number: 1, says: "wants to run `wc lamps.txt`".into(), about: About::Command("wc lamps.txt".into()) };
    assert_eq!(events(&mut agy, &permission(&runs)), [of("c-2", DriverEvent::Asks(question))]);
    // Only one is left for the other name, whatever it says.
    let mut other = call("run_command", "execute", "ls", &json!({ "CommandLine": "ls" }));
    other["toolCallId"] = json!("1ee4:call_1");
    assert_eq!(events(&mut agy, &update(&other)), [of("c-1", DriverEvent::Tool("Run ls".into()))]);
    // A no to one of them ends only the work of that one, so the chat has nothing to say about it.
    agy.answer(1, &Reply::No, &mut Out::default());
    let ended = |id: &str| DriverEvent::HelperEnded { id: id.into(), state: ChatState::Done, answer: None };
    assert_eq!(events(&mut agy, r#"{"jsonrpc":"2.0","result":{"stopReason":"end_turn"},"id":3}"#), [ended("c-1"), ended("c-2"), DriverEvent::Finished { code: Some(0) }]);
}

#[test]
fn a_no_with_a_reason_is_followed_by_the_reason() {
    let over = |id: u64| json!({ "jsonrpc": "2.0", "result": { "stopReason": "end_turn" }, "id": id }).to_string();
    let (mut agy, _) = agy(None, ask("run it", PermissionMode::Auto));
    hears(&mut agy, SESSION);
    events(&mut agy, &permission(&call("run_command", "execute", "mkdir /tmp/a", &json!({ "CommandLine": "mkdir /tmp/a" }))));
    let mut out = Out::default();
    agy.answer(1, &Reply::Because("Use another folder.".into()), &mut out);
    assert_eq!(out.lines[0]["result"]["outcome"]["optionId"], "deny");
    let said = text(&out.lines[1], "/params/prompt/0/text").unwrap_or_default();
    assert!(said.contains("The command was not run. Use another folder."), "{said}");
    // It ends its work with the no, and goes on with the second words.
    assert_eq!(events(&mut agy, &over(3)), []);
    assert_eq!(events(&mut agy, &update(&json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "Then there." } }))), [DriverEvent::Text("Then there.".into())]);
    assert_eq!(events(&mut agy, &over(4)), [DriverEvent::Finished { code: Some(0) }]);
}
