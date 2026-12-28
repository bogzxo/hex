//! The lines are of Claude Code 2.1, shortened.

use super::*;
use crate::agentic::lasting::tests::{ask, events, folder, request, said};
use crate::agentic::model::ProviderKind;

const INIT: &str = r#"{"type":"system","subtype":"init","session_id":"s-1","permissionMode":"default"}"#;
const WRITES: &str = r#"{"type":"control_request","request_id":"q-1","request":{"subtype":"can_use_tool","tool_name":"Write","input":{"file_path":"C:\\work\\a.txt","content":"hello"},"description":"a.txt","permission_suggestions":[{"type":"setMode","mode":"acceptEdits","destination":"session"}],"tool_use_id":"t-1"}}"#;
const RESULT: &str = r#"{"type":"result","subtype":"success","is_error":false,"result":"Done.","total_cost_usd":0.25}"#;

fn claude(mode: PermissionMode) -> Claude {
    Claude::new(&TurnRequest { mode, folder: folder(), ..request(ProviderKind::ClaudeCode) })
}

fn replay(text: &str) -> String {
    json!({ "type": "user", "message": { "role": "user", "content": text }, "session_id": "s-1", "isReplay": true }).to_string()
}

fn piece(text: &str) -> String {
    json!({ "type": "stream_event", "event": { "type": "content_block_delta", "index": 0, "delta": { "type": "text_delta", "text": text } }, "parent_tool_use_id": null }).to_string()
}

#[test]
fn its_words_come_in_pieces_and_only_once() {
    let mut claude = claude(PermissionMode::Auto);
    let mut out = Out::default();
    claude.begin(&mut out);
    claude.say(ask("say something", PermissionMode::Auto), &mut out);
    assert_eq!(text(&out.lines[0], "/request/subtype"), Some("initialize"));
    assert_eq!(text(&out.lines[1], "/message/content"), Some("say something"));
    assert_eq!(events(&mut claude, INIT), [DriverEvent::Session("s-1".into())]);
    assert_eq!(events(&mut claude, INIT), [], "each turn says it again");
    events(&mut claude, &replay("say something"));
    assert_eq!(events(&mut claude, &piece("It ")), [DriverEvent::Text("It ".into())]);
    assert_eq!(events(&mut claude, &piece("is 5.")), [DriverEvent::MoreText("is 5.".into())]);
    assert_eq!(events(&mut claude, r#"{"type":"assistant","message":{"content":[{"type":"text","text":"It is 5."}]},"parent_tool_use_id":null}"#), []);
    let edit = r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Now."},{"type":"tool_use","name":"Edit","input":{"file_path":"a.rs","old_string":"x","new_string":"y"}}]}}"#;
    let there = events(&mut claude, edit);
    assert_eq!(there[..2], [DriverEvent::Text("Now.".into()), DriverEvent::Tool("Edit a.rs".into())]);
    assert!(matches!(&there[2], DriverEvent::Change { path, old, new, .. } if (path.as_str(), old.as_str(), new.as_str()) == ("a.rs", "x", "y")));
    // The sum of the session grows with every turn, the chat adds up what each cost.
    assert_eq!(events(&mut claude, RESULT), [DriverEvent::Cost(0.25), DriverEvent::Finished { code: Some(0) }]);
    claude.say(ask("again", PermissionMode::Auto), &mut out);
    events(&mut claude, &replay("again"));
    assert_eq!(events(&mut claude, &RESULT.replace("0.25", "0.75"))[0], DriverEvent::Cost(0.5));
}

#[test]
fn what_is_said_while_it_works_is_answered_before_the_turn_is_over() {
    let mut claude = claude(PermissionMode::Auto);
    let mut out = Out::default();
    claude.say(ask("count", PermissionMode::Auto), &mut out);
    events(&mut claude, &replay("count"));
    claude.say(ask("stop counting", PermissionMode::Auto), &mut out);
    // It answers the first one, and then takes the second one.
    assert_eq!(events(&mut claude, RESULT), [DriverEvent::Cost(0.25)]);
    events(&mut claude, &replay("stop counting"));
    assert_eq!(events(&mut claude, RESULT), [DriverEvent::Finished { code: Some(0) }]);
}

#[test]
fn it_waits_for_the_person_and_never_changes_their_settings() {
    let mut claude = claude(PermissionMode::Auto);
    let question = |number, says: &str, about| DriverEvent::Asks(Question { number, says: says.into(), about });
    assert_eq!(events(&mut claude, WRITES), [question(1, "wants to change a.txt", About::Files)]);
    let mut out = Out::default();
    claude.answer(1, &Reply::Yes, &mut out);
    let answer = &out.lines[0]["response"];
    assert_eq!((text(answer, "/request_id"), text(answer, "/response/behavior")), (Some("q-1"), Some("allow")));
    assert_eq!(text(answer, "/response/updatedInput/content"), Some("hello"));
    assert_eq!(answer["response"].get("updatedPermissions"), None, "what it would keep in its settings isn't taken");
    claude.answer(1, &Reply::No, &mut out);
    assert_eq!(out.lines.len(), 1, "it is answered once");

    // Outside of the folder, or where settings are, it is asked each time.
    for elsewhere in [r"C:\\other\\a.txt", r"C:\\work\\.git\\hooks\\pre-commit", r"C:\\work\\..\\a.txt"] {
        let there = events(&mut claude, &WRITES.replace(r"C:\\work\\a.txt", elsewhere));
        assert!(matches!(&there[..], [DriverEvent::Asks(Question { about: About::Once, .. })]), "{elsewhere}");
    }
    let runs = r#"{"type":"control_request","request_id":"q-2","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"git push\necho done"},"description":"Push"}}"#;
    let there = events(&mut claude, runs);
    assert!(matches!(&there[..], [DriverEvent::Asks(Question { says, about: About::Command(command), .. })] if says == "wants to run `git push…`" && command == "git push\necho done"));
    // It took the question back.
    assert_eq!(events(&mut claude, r#"{"type":"control_cancel_request","request_id":"q-2"}"#), [DriverEvent::Withdrawn(5)]);
    // Something new that Hex doesn't know gets an answer, so that it doesn't wait for ever.
    let mut out = Out::default();
    claude.hear(&serde_json::from_str(r#"{"type":"control_request","request_id":"q-3","request":{"subtype":"something_new"}}"#).expect("JSON"), &mut out);
    assert_eq!(text(&out.lines[0], "/response/subtype"), Some("error"));
}

#[test]
fn its_own_questions_have_its_own_answers() {
    let asks = r#"{"type":"control_request","request_id":"q-1","request":{"subtype":"can_use_tool","tool_name":"AskUserQuestion","input":{"questions":[{"question":"Do you like red or blue?","header":"Color","options":[{"label":"Red","description":"r"},{"label":"Blue","description":"b"}],"multiSelect":false}]}}}"#;
    let mut claude = claude(PermissionMode::Auto);
    let there = events(&mut claude, asks);
    assert_eq!(there, [DriverEvent::Asks(Question { number: 1, says: "asks: Do you like red or blue?".into(), about: About::Choice(vec!["Red".into(), "Blue".into()]) })]);
    let mut out = Out::default();
    claude.answer(1, &Reply::This(1), &mut out);
    assert_eq!(out.lines[0]["response"]["response"]["updatedInput"]["answers"], json!({ "Do you like red or blue?": "Blue" }));
    // With several answers it is a question for the chat.
    let mut out = Out::default();
    claude.hear(&serde_json::from_str(&asks.replace("\"multiSelect\":false", "\"multiSelect\":true")).expect("JSON"), &mut out);
    assert_eq!(said(&out.events), "Do you like red or blue?\n- Red\n- Blue\n");
    assert_eq!(text(&out.lines[0], "/response/response/behavior"), Some("deny"));
}

#[test]
fn it_hears_of_the_mode_and_begins_with_a_plan_only_after_a_yes() {
    let mut claude = claude(PermissionMode::Plan);
    let mut out = Out::default();
    claude.say(ask("plan it", PermissionMode::Plan), &mut out);
    assert_eq!(out.lines.len(), 1, "it was started in this mode");
    let plan = r#"{"type":"control_request","request_id":"q-1","request":{"subtype":"can_use_tool","tool_name":"ExitPlanMode","input":{"plan":"First this."}}}"#;
    let there = events(&mut claude, plan);
    assert_eq!(there[0], DriverEvent::Text("First this.".into()));
    assert!(matches!(&there[1], DriverEvent::Asks(Question { about: About::Begin, .. })));
    claude.answer(1, &Reply::Yes, &mut out);
    out.lines.clear();
    claude.mode(PermissionMode::Auto, &mut out);
    assert!(out.lines.is_empty(), "it went there by itself");
    claude.mode(PermissionMode::AcceptEdits, &mut out);
    assert_eq!(text(&out.lines[0], "/request/mode"), Some("acceptEdits"));
    // Hex says yes for the person when everything is allowed, the program never gets its mode without questions.
    for mode in [PermissionMode::Auto, PermissionMode::AcceptEdits, PermissionMode::Plan, PermissionMode::Bypass] {
        let words = arguments(&TurnRequest { mode, ..request(ProviderKind::ClaudeCode) }).join(" ");
        assert!(!words.contains("bypass") && !words.contains("dangerously"), "{words}");
    }
}

#[test]
fn an_interruption_is_no_error() {
    let mut claude = claude(PermissionMode::Auto);
    let mut out = Out::default();
    claude.say(ask("count", PermissionMode::Auto), &mut out);
    events(&mut claude, &replay("count"));
    claude.say(ask("and more", PermissionMode::Auto), &mut out);
    out.lines.clear();
    claude.stop(&mut out);
    assert_eq!(text(&out.lines[0], "/request/subtype"), Some("interrupt"));
    let ended = r#"{"type":"result","subtype":"error_during_execution","is_error":true,"total_cost_usd":0}"#;
    // What was still to come is stopped as well.
    let mut out = Out::default();
    claude.hear(&serde_json::from_str(ended).expect("JSON"), &mut out);
    assert!(out.events.is_empty() && text(&out.lines[0], "/request/subtype") == Some("interrupt"));
    events(&mut claude, &replay("and more"));
    assert_eq!(events(&mut claude, ended), [DriverEvent::Finished { code: Some(0) }]);
    // Without an interruption it is one.
    claude.say(ask("count", PermissionMode::Auto), &mut out);
    events(&mut claude, &replay("count"));
    assert!(matches!(&events(&mut claude, ended)[..], [DriverEvent::Failed(_), DriverEvent::Finished { code: Some(1) }]));
}

#[test]
fn nobody_signed_in_is_known_by_the_program_and_not_by_its_words() {
    let line = |error: &str| format!(r#"{{"type":"assistant","message":{{"content":[{{"type":"text","text":"Not logged in · Please run /login"}}]}}{error}}}"#);
    let hears = |line: String| {
        let mut out = Out::default();
        claude(PermissionMode::Auto).hear(&serde_json::from_str(&line).expect("JSON"), &mut out);
        out.signed_out
    };
    assert!(hears(line(r#","error":"authentication_failed""#)));
    assert!(!hears(line("")), "the agent may talk about it");
}

#[test]
fn it_counts_what_is_new_and_at_the_end_what_its_helpers_took() {
    let mut claude = claude(PermissionMode::Auto);
    let event = |event: &Value| json!({ "type": "stream_event", "event": event, "parent_tool_use_id": null }).to_string();
    events(&mut claude, &event(&json!({ "type": "message_start", "message": { "model": "claude-opus-5-6" } })));
    let usage = json!({ "input_tokens": 2, "cache_creation_input_tokens": 300, "cache_read_input_tokens": 26_000, "output_tokens": 98 });
    assert_eq!(events(&mut claude, &event(&json!({ "type": "message_delta", "usage": usage }))), [DriverEvent::Used(Used { tokens: 400, again: 26_000, context: 26_400, fits: 0 })]);
    let model = |tokens: u64, fits: u64| json!({ "inputTokens": 2, "cacheCreationInputTokens": 0, "cacheReadInputTokens": 13_500, "outputTokens": tokens - 2, "contextWindow": fits });
    let result = |own: u64| json!({ "type": "result", "is_error": false, "modelUsage": { "claude-haiku-5-5": model(50, 200_000), "claude-opus-5-6[1m]": model(own, 1_000_000) } }).to_string();
    assert_eq!(events(&mut claude, &result(400))[0], DriverEvent::Used(Used { tokens: 50, again: 1_000, context: 26_400, fits: 1_000_000 }));
    // It says the sum of all turns.
    assert_eq!(events(&mut claude, &result(400))[0], DriverEvent::Used(Used { tokens: 0, again: 0, context: 26_400, fits: 1_000_000 }));
}

#[test]
fn a_service_that_does_not_answer_is_said_with_the_number_of_the_try() {
    let mut claude = claude(PermissionMode::Auto);
    let retry = |more: &str| format!(r#"{{"type":"system","subtype":"api_retry","attempt":2,"max_retries":10,"retry_delay_ms":1000,{more}}}"#);
    let says = |claude: &mut Claude, line: &str| match &events(claude, line)[..] {
        [DriverEvent::Retry(says)] => says.clone(),
        other => panic!("{other:?}"),
    };
    assert_eq!(says(&mut claude, &retry(r#""error_status":null,"error":"unknown""#)), "Claude Code can't reach its service (2 of 10). It tries again.");
    assert_eq!(says(&mut claude, &retry(r#""error_status":529,"error":"overloaded""#)), "The service of Claude Code is overloaded (2 of 10). It tries again.");
    let limit = says(&mut claude, &retry(r#""error_status":429,"error":"rate_limit","usage_limit":{"resets_at":1798459200}"#));
    assert!(limit.starts_with("The limit of this sign-in is used up until ") && limit.ends_with(super::super::AGAIN), "{limit}");
    let warns = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed_warning","resetsAt":1798459200}}"#;
    assert!(matches!(&events(&mut claude, warns)[..], [DriverEvent::Notice(says)] if says.contains("It begins again at ")));
    assert!(events(&mut claude, warns).is_empty() && events(&mut claude, &warns.replace("_warning", "")).is_empty(), "it is said once");
}
