//! What Hex saw itself of the work in a chat, whatever the agent says about it: whether the tests that it ran pass, and whether
//! anything was changed after that. It comes from the calls of tools that Hex answered, so an agent can't write any of it.

use super::model::{Chat, Message, Role};
use super::steps::{Mark, Step, frame_of};

/// How many passes of a frame are listed.
const PASSES: usize = 5;
/// The tools that change files or scenes.
const CHANGES: [&str; 5] = ["edit_file", "rename", "scene_edit", "terrain", "quick_fix"];
/// What an agent's own program calls its changes, as the row in the chat begins.
const OWN_CHANGES: [&str; 6] = ["Edit ", "MultiEdit ", "Write ", "NotebookEdit ", "Delete ", "Move "];

/// One thing that Hex saw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saw {
    /// `None` where it says neither the one nor the other.
    pub good: Option<bool>,
    pub says: String,
    pub at_ms: u64,
}

/// How long the GPU takes for a frame, as it was measured last in a chat, and before that the first time from the same place.
#[derive(Debug, Clone, PartialEq)]
pub struct Frames {
    /// Such as "Frame from Corner".
    pub says: String,
    /// The slowest passes, everything else and at the end the whole frame, each in ms before and now.
    pub rows: Vec<(String, [Option<f32>; 2])>,
    pub at_ms: u64,
}

/// What `measure` told in this chat.
#[must_use]
pub fn frames(chat: &Chat) -> Option<Frames> {
    let measured = |message: &'_ Message| message.step.as_ref().is_some_and(|step| step.tool == "measure" && frame_of(&step.answer).is_some());
    let last_at = chat.messages.iter().rposition(measured)?;
    let last = chat.messages[last_at].step.as_ref()?;
    // The first line says which scene it was, and how large.
    let place = |step: &Step| (step.says.clone(), step.answer.lines().next().unwrap_or_default().to_owned());
    let first = chat.messages[..last_at].iter().filter(|message| measured(message)).filter_map(|message| message.step.as_ref()).find(|step| place(step) == place(last));

    let (whole, mut passes) = frame_of(&last.answer)?;
    passes.sort_by(|a, b| b.1.total_cmp(&a.1));
    passes.truncate(PASSES);
    let before = first.and_then(|step| frame_of(&step.answer));
    let before_of = |name: &str| before.as_ref().map(|(_, passes)| passes.iter().find(|(other, _)| *other == name).map_or(0.0, |(_, ms)| *ms));
    let mut rows: Vec<(String, [Option<f32>; 2])> = passes.iter().map(|(name, ms)| (sentence(name), [before_of(name), Some(*ms)])).collect();
    let rest = |whole: f32, column: usize| (whole - rows.iter().filter_map(|(_, times)| times[column]).sum::<f32>()).max(0.0);
    if !rows.is_empty() {
        let rest = [before.as_ref().map(|(whole, _)| rest(*whole, 0)), Some(rest(whole, 1))];
        rows.push(("Everything else".to_owned(), rest));
    }
    rows.push(("Whole frame".to_owned(), [before.map(|(whole, _)| whole), Some(whole)]));
    let says = sentence(&last.says.replace("Measured the time", "Frame").replace('`', ""));
    Some(Frames { says, rows, at_ms: chat.messages[last_at].at_ms })
}

/// With a capital letter at its beginning, and spaces for the lines in a name of the program's.
fn sentence(name: &str) -> String {
    let mut letters = name.chars();
    letters.next().map(|first| first.to_uppercase().chain(letters).map(|letter| if letter == '_' { ' ' } else { letter }).collect()).unwrap_or_default()
}

fn is_change(message: &Message) -> bool {
    match &message.step {
        Some(step) => CHANGES.contains(&step.tool.as_str()) && !step.only_looks && !step.runs && !step.did_not_work(),
        None => message.role == Role::Tool && OWN_CHANGES.iter().any(|begin| message.text.starts_with(begin)),
    }
}

/// `all 14 passed` as a sentence about tests.
fn of_tests(result: &str) -> String {
    match result.strip_suffix(" passed").and_then(|rest| rest.strip_prefix("all ")) {
        Some(count) => format!("All {count} tests passed"),
        None if result == "it passed" => "The test passed".to_owned(),
        None => match result.strip_suffix(" failed").and_then(|rest| rest.split_once(" of ")) {
            Some((bad, all)) => format!("{bad} of {all} tests failed"),
            None => format!("The tests didn't run, {result}"),
        },
    }
}

/// What a call says about the state of the project, if it does.
fn state_of(step: &Step) -> Option<(&'static str, bool, String)> {
    let result = step.result.as_ref();
    let good = result.is_none_or(|(mark, _)| *mark == Mark::Good);
    match step.tool.as_str() {
        "run_tests" => result.map(|(_, result)| ("tests", good, of_tests(result))),
        // Only the whole project counts, and only when somebody has looked at it.
        "problems" if step.says.ends_with(" in the project") && step.answer.starts_with("No problems") => Some(("problems", true, "No problems in the project".to_owned())),
        "problems" if step.says.ends_with(" in the project") && !step.did_not_work() => {
            step.answer.lines().next().filter(|line| line.contains(" error")).map(|line| ("problems", line.starts_with("0 errors"), format!("The project has {line}")))
        }
        "build" => Some(("build", good, if good { "It builds" } else { "It doesn't build" }.to_owned())),
        "crash" => result.map(|_| ("crash", good, if good { "The same inputs don't stop the game any more" } else { "The same inputs still stop the game" }.to_owned())),
        _ => None,
    }
}

/// What Hex is looking at right now, if that will change what stands here.
#[must_use]
pub fn runs(chat: &Chat) -> Option<&'static str> {
    let step = chat.messages.iter().rev().filter_map(|message| message.step.as_ref()).find(|step| step.runs)?;
    match step.tool.as_str() {
        "run_tests" => Some("The tests are running"),
        "build" => Some("It is being built"),
        "measure" if frames(chat).is_some() => Some("The frame is being measured again"),
        "measure" => Some("The frame is being measured"),
        _ => None,
    }
}

/// Everything that still holds, the oldest first. What was seen before the last change says nothing about the project now.
#[must_use]
pub fn of(chat: &Chat) -> Vec<Saw> {
    let changed = chat.messages.iter().rposition(is_change);
    let since = &chat.messages[changed.map_or(0, |at| at + 1)..];
    let mut seen: Vec<(&str, Saw)> = Vec::new();
    for message in since {
        if let Some(step) = message.step.as_ref().filter(|step| !step.runs)
            && let Some((what, good, says)) = state_of(step)
        {
            seen.retain(|(other, _)| *other != what);
            seen.push((what, Saw { good: Some(good), says, at_ms: message.at_ms }));
        }
    }
    let mut seen: Vec<Saw> = seen.into_iter().map(|(_, saw)| saw).collect();
    let tested = since.iter().any(|message| message.step.as_ref().is_some_and(|step| step.tool == "run_tests" && step.result.is_some()));
    if let Some(at) = changed.filter(|_| !tested) {
        seen.insert(0, Saw { good: None, says: "No test ran since the last change".to_owned(), at_ms: chat.messages[at].at_ms });
    }
    seen
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use serde_json::json;

    use super::*;
    use crate::agentic::model::{Fleet, ProviderKind};

    fn step(tool: &str, arguments: serde_json::Value, answer: &str, failed: bool, at_ms: u64) -> Message {
        let arguments = arguments.as_object().expect("an object").clone();
        let mut step = Step::begins(1, tool, &arguments);
        step.ends(&arguments, answer, failed, Duration::from_millis(100));
        Message::of_step(step, at_ms)
    }

    fn said(messages: Vec<Message>) -> Vec<(Option<bool>, String)> {
        let mut fleet = Fleet::default();
        let id = fleet.new_chat(ProviderKind::ClaudeCode, 0);
        let chat = fleet.chat_mut(id).expect("the chat");
        chat.messages = messages;
        of(chat).into_iter().map(|saw| (saw.good, saw.says)).collect()
    }

    #[test]
    fn what_is_being_looked_at_is_said_until_it_is_over() {
        let mut fleet = Fleet::default();
        let id = fleet.new_chat(ProviderKind::ClaudeCode, 0);
        let chat = fleet.chat_mut(id).expect("the chat");
        assert_eq!(runs(chat), None);
        chat.messages.push(Message::of_step(Step::begins(1, "run_tests", &serde_json::Map::new()), 5));
        assert_eq!(runs(chat), Some("The tests are running"));
        chat.messages[0] = step("run_tests", json!({}), "14 passed, 0 failed", false, 6);
        assert_eq!(runs(chat), None);
    }

    #[test]
    fn what_was_seen_before_the_last_change_does_not_count() {
        let tests = |at| step("run_tests", json!({}), "14 passed, 0 failed", false, at);
        let edit = |at| step("edit_file", json!({ "path": "a.hor", "edits": [{ "old": "a", "new": "b" }] }), "Changed a.hor.", false, at);
        assert_eq!(said(vec![tests(1)]), [(Some(true), "All 14 tests passed".to_owned())]);
        let untested = (None, "No test ran since the last change".to_owned());
        assert_eq!(said(vec![tests(1), edit(2)]), [untested.clone()]);
        assert_eq!(said(vec![tests(1), Message::new(Role::Tool, "Edit scripts/a.hor", 2)]), [untested.clone()], "its program changed it itself");
        assert_eq!(said(vec![edit(1), tests(2)]), [(Some(true), "All 14 tests passed".to_owned())]);
        // A change that didn't work is none.
        assert_eq!(said(vec![tests(1), step("edit_file", json!({ "path": "a.hor" }), "There is no such text.", true, 2)]).len(), 1);
        // The list of repairs changes nothing, one that was applied does, unless it couldn't be.
        let repair = |given: serde_json::Value, failed: bool| step("quick_fix", given, "", failed, 2);
        assert_eq!(said(vec![tests(1), repair(json!({ "path": "a.hor" }), false)]).len(), 1);
        assert_eq!(said(vec![tests(1), repair(json!({ "path": "a.hor", "apply": 1 }), false)]), [untested.clone()]);
        assert_eq!(said(vec![tests(1), repair(json!({ "path": "a.hor", "apply": 9 }), true)]), [(Some(true), "All 14 tests passed".to_owned())]);
        let looked = step("problems", json!({}), "No problems are known.", false, 3);
        assert_eq!(said(vec![edit(1), looked]), [untested, (Some(true), "No problems in the project".to_owned())]);
        assert!(said(vec![Message::new(Role::Agent, "All tests pass!", 1)]).is_empty(), "what it says isn't seen");
    }

    #[test]
    fn a_frame_is_compared_with_the_first_one_from_the_same_place() {
        let answer = |whole: &str, passes: &str| format!("street.scene.hor, 1920 by 1080 pixels:\nGPU {whole} ms, 99 of 100 below 9.00 ms, slowest 9.50 ms\nCPU 1.00 ms, 99 of 100 below 1.00 ms, slowest 1.00 ms, to draw it without the scripts\nms by pass: {passes}\n90 draw calls");
        let measure = |camera: &str, answer: String, at| step("measure", json!({ "camera": camera }), &answer, false, at);
        let mut fleet = Fleet::default();
        let id = fleet.new_chat(ProviderKind::ClaudeCode, 0);
        let chat = fleet.chat_mut(id).expect("the chat");
        chat.messages = vec![measure("Corner", answer("8.10", "shadow map 1.10, direct_light 1.40"), 1)];
        assert_eq!(chat.messages[0].step.as_ref().expect("a step").result, Some((Mark::Plain, "8.1 ms".to_owned())));
        let once = frames(chat).expect("one frame");
        assert_eq!(once.rows.last(), Some(&("Whole frame".to_owned(), [None, Some(8.1)])));

        chat.messages.push(measure("Door", answer("3.00", "sky 1.00"), 2));
        chat.messages.push(measure("Corner", answer("11.20", "shadow map 3.60, direct_light 2.00, fog 0.10"), 3));
        let both = frames(chat).expect("two frames");
        assert_eq!((both.says.as_str(), both.at_ms), ("Frame from Corner", 3));
        let names: Vec<&str> = both.rows.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["Shadow map", "Direct light", "Fog", "Everything else", "Whole frame"]);
        assert_eq!(both.rows[0].1, [Some(1.1), Some(3.6)]);
        assert_eq!(both.rows[2].1, [Some(0.0), Some(0.1)], "it wasn't there before");
        assert!(both.rows[3].1.iter().flatten().zip([5.6, 5.5]).all(|(is, should)| (is - should).abs() < 0.01));
    }

    #[test]
    fn the_last_result_of_each_kind_is_shown() {
        let tests = |answer: &str, at| step("run_tests", json!({}), answer, false, at);
        assert_eq!(said(vec![tests("1 passed, 2 failed", 1)]), [(Some(false), "2 of 3 tests failed".to_owned())]);
        let again = said(vec![tests("1 passed, 2 failed", 1), step("build", json!({}), "It is built.", false, 2), tests("3 passed, 0 failed", 3)]);
        assert_eq!(again, [(Some(true), "It builds".to_owned()), (Some(true), "All 3 tests passed".to_owned())]);
        let crash = step("crash", json!({ "do": "try_again" }), "The same inputs. NOT REPAIRED. It stopped in the same tick.", false, 4);
        assert_eq!(said(vec![crash]), [(Some(false), "The same inputs still stop the game".to_owned())]);
    }
}
