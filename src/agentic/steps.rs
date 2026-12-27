//! What an agent does with the tools of Hex, as rows of its chat: in words for the person, with what came of it, how long
//! it took and what the tool answered. Whatever stands between two ` is code.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use horizon_agent::answer::short;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

/// How much of an answer the chat keeps.
const MOST_KEPT: usize = 4000;
/// How much the images of all chats take on the disk before the oldest go.
const MOST_IMAGES: u64 = 200 * 1024 * 1024;
/// Stands in the chat between the word of an agent's program that it calls a tool of Hex and the call.
pub const ROW: &str = "Uses a tool of Hex";

/// How something came out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mark {
    Good,
    Bad,
}

/// An image that a tool answered with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shot {
    pub file: PathBuf,
    pub size: [u32; 2],
}

/// One call of a tool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Step {
    /// Which call it is, as long as it runs.
    #[serde(skip)]
    pub number: u64,
    pub tool: String,
    /// What it did, such as ``Renamed `left` to `coins_left` ``, or what it does as long as `runs`.
    pub says: String,
    /// What came of it, where that is worth a colour: `1 failed`.
    pub result: Option<(Mark, String)>,
    /// How long it took, as it stands at the end of the row.
    pub took: String,
    /// What the tool answered.
    pub answer: String,
    /// Images that belong to the answer.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<Shot>,
    /// The answer begins with what was taken out of a file and what was put in, line by line with - and + in front.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub has_change: bool,
    #[serde(skip)]
    pub runs: bool,
}

impl Step {
    /// A call that begins.
    #[must_use]
    pub fn begins(number: u64, tool: &str, arguments: &Map<String, Value>) -> Self {
        Self { number, tool: tool.to_owned(), says: words(tool, arguments, true), result: None, took: String::new(), answer: String::new(), images: Vec::new(), has_change: false, runs: true }
    }

    /// The same call at its end.
    pub fn ends(&mut self, arguments: &Map<String, Value>, answer: &str, failed: bool, took: Duration) {
        self.says = words(&self.tool, arguments, false);
        self.result = result_of(&self.tool, answer, failed);
        self.took = time(took);
        let change = if self.tool == "edit_file" && !failed { change_of(arguments) } else { String::new() };
        self.has_change = !change.is_empty();
        let answer = change + answer;
        self.answer = match answer.char_indices().nth(MOST_KEPT) {
            Some((end, _)) => format!("{}\n…", &answer[..end]),
            None => answer,
        };
        self.runs = false;
    }

    /// The row as one line, for copying and for whoever can't see colours.
    #[must_use]
    pub fn line(&self) -> String {
        let result = self.result.as_ref().map(|(_, result)| format!(", {result}")).unwrap_or_default();
        format!("{}{result}", self.says.replace('`', ""))
    }

    /// The name of the icon in front.
    #[must_use]
    pub fn icon(&self) -> &'static str {
        match self.tool.as_str() {
            "edit_file" | "rename" | "quick_fix" => "edit",
            "run_tests" => "beaker",
            "build" => "tools",
            "problems" => "warning",
            "symbol" | "find_symbols" | "docs" | "show" => "info",
            "search" => "search",
            "history" => "git-commit",
            "scene_read" | "scene_measure" | "scene_edit" | "terrain" | "assets" => "symbol-misc",
            "screenshot" | "film" => "device-camera",
            "play" | "send_input" | "evaluate" => "play",
            "debug" | "crash" => "debug-alt",
            "time_travel" => "history",
            "measure_frame" => "graph",
            _ => "file",
        }
    }
}

/// What an edit takes out and puts in. The lines that both begin or end with are left out.
fn change_of(arguments: &Map<String, Value>) -> String {
    let mut change = String::new();
    for edit in arguments.get("edits").and_then(Value::as_array).into_iter().flatten() {
        let lines = |key: &str| edit.get(key).and_then(Value::as_str).unwrap_or_default().lines().collect::<Vec<_>>();
        let (old, new) = (lines("old"), lines("new"));
        let front = old.iter().zip(&new).take_while(|(old, new)| old == new).count();
        let back = old[front..].iter().rev().zip(new[front..].iter().rev()).take_while(|(old, new)| old == new).count();
        for (sign, lines) in [('-', &old[front..old.len() - back]), ('+', &new[front..new.len() - back])] {
            for line in lines {
                let _ = writeln!(change, "{sign} {line}");
            }
        }
    }
    change
}

/// A number for a call that no other has.
#[must_use]
pub fn next_number() -> u64 {
    static LAST: AtomicU64 = AtomicU64::new(0);
    LAST.fetch_add(1, Ordering::Relaxed) + 1
}

fn time(took: Duration) -> String {
    let seconds = took.as_secs_f64();
    if seconds < 59.95 { format!("{seconds:.1} s") } else { format!("{} min {} s", took.as_secs() / 60, took.as_secs() % 60) }
}

/// What a call does, or did when it isn't running any more.
fn words(tool: &str, arguments: &Map<String, Value>, runs: bool) -> String {
    let word = |key: &str| arguments.get(key).and_then(Value::as_str).filter(|word| !word.trim().is_empty()).map(|word| format!("`{}`", short(word.trim(), 80).replace('`', "'")));
    let number = |key: &str| arguments.get(key).and_then(Value::as_u64);
    let is = |key: &str, what: &str| arguments.get(key).and_then(Value::as_str) == Some(what);
    let verb = |now: &'static str, then: &'static str| if runs { now } else { then };
    let or = |key: &str, other: &str| word(key).unwrap_or_else(|| other.to_owned());
    // The name of a file says enough in a row, the folder is in the answer.
    let file = |key: &str, other: &str| {
        let path = arguments.get(key).and_then(Value::as_str).filter(|path| !path.trim().is_empty());
        path.map_or_else(|| other.to_owned(), |path| format!("`{}`", path.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or(path)))
    };
    let of = |key: &str, front: &str| if word(key).is_some() { format!("{front}{}", file(key, "")) } else { String::new() };
    match tool {
        "problems" => format!("{} for problems in {}", verb("Looks", "Looked"), file("path", "the project")),
        "symbol" => format!("{} up {}", verb("Looks", "Looked"), or("name", "a name")),
        "find_symbols" => format!("{} for names with {}", verb("Looks", "Looked"), or("query", "a part")),
        "outline" => format!("{} the outline of {}", verb("Reads", "Read"), file("path", "the project")),
        "read_file" => {
            let from = number("from").filter(|from| *from > 1).map(|from| format!(" from line {from}")).unwrap_or_default();
            format!("{} {}{from}", verb("Reads", "Read"), file("path", "a file"))
        }
        "search" => format!("{} for {}", verb("Searches", "Searched"), or("pattern", "a text")),
        "edit_file" if arguments.contains_key("content") => format!("{} {}", verb("Writes", "Wrote"), file("path", "a file")),
        "edit_file" => format!("{} {}", verb("Changes", "Changed"), file("path", "a file")),
        "rename" => format!("{} {} to {}", verb("Renames", "Renamed"), word("name").unwrap_or_else(|| file("path", "a file")), or("new_name", "another name")),
        "quick_fix" if arguments.contains_key("apply") => format!("{} {}", verb("Repairs", "Repaired"), file("path", "a file")),
        "quick_fix" => format!("{} for repairs in {}", verb("Looks", "Looked"), file("path", "a file")),
        "run_tests" if arguments.get("list") == Some(&Value::Bool(true)) => format!("{} the tests", verb("Lists", "Listed")),
        "run_tests" => format!("{} {}{}", verb("Runs", "Ran"), word("name").map_or_else(|| "the tests".to_owned(), |name| format!("the test {name}")), of("path", " of ")),
        "build" if is("what", "export") => format!("{} the game", verb("Exports", "Exported")),
        "build" if is("what", "build") => format!("{} {}", verb("Builds", "Built"), file("path", "the project")),
        "build" => format!("{} {}", verb("Checks", "Checked"), file("path", "the project")),
        "debug" => format!("{} the debugger{}", verb("Uses", "Used"), word("do").map(|what| format!(" to {}", what.trim_matches('`').replace('_', " "))).unwrap_or_default()),
        "history" => format!("{} the history{}", verb("Reads", "Read"), of("path", " of ")),
        "docs" => format!("{} up {} in the documentation", verb("Looks", "Looked"), word("name").unwrap_or_else(|| or("search", "something"))),
        "show" => format!("{} you {}{}", verb("Shows", "Showed"), word("entity").unwrap_or_else(|| file("path", "a place")), number("line").map(|line| format!(", line {line}")).unwrap_or_default()),
        "scene_read" => format!("{} {}{}", verb("Reads", "Read"), word("entity").unwrap_or_else(|| "the scene".to_owned()), of("scene", if word("entity").is_some() { " in " } else { " " })),
        "scene_measure" => format!("{} in the scene{}", verb("Measures", "Measured"), of("scene", " ")),
        "scene_edit" => {
            let steps = arguments.get("steps").and_then(Value::as_array).map_or(0, Vec::len);
            let steps = match steps {
                0 => String::new(),
                1 => ", 1 step".to_owned(),
                steps => format!(", {steps} steps"),
            };
            format!("{} the scene{}{steps}", verb("Changes", "Changed"), of("scene", " "))
        }
        "terrain" => format!("{} the terrain{}", verb("Shapes", "Shaped"), of("scene", " of ")),
        "assets" if is("do", "import") => format!("{} {}", verb("Imports", "Imported"), file("path", "a file")),
        "assets" => format!("{} for assets{}", verb("Looks", "Looked"), word("query").map(|query| format!(" with {query}")).unwrap_or_default()),
        "screenshot" => format!("{} a screenshot{}", verb("Takes", "Took"), word("camera").map(|camera| format!(" from {camera}")).unwrap_or_default()),
        "film" => format!("{} the game", verb("Films", "Filmed")),
        "play" => match arguments.get("do").and_then(Value::as_str).unwrap_or("run") {
            "start" => format!("{} the game{}", verb("Starts", "Started"), of("scene", " in ")),
            "stop" => format!("{} the game", verb("Ends", "Ended")),
            "pause" => format!("{} the game", verb("Pauses", "Paused")),
            "values" | "read" => format!("{} values of the game", verb("Reads", "Read")),
            _ => format!("{} the game{}", verb("Plays", "Played"), number("ticks").map(|ticks| format!(", {ticks} ticks")).unwrap_or_default()),
        },
        "send_input" => format!("{} keys and buttons in the game", verb("Presses", "Pressed")),
        "time_travel" => format!("{} back in time", verb("Goes", "Went")),
        "evaluate" => format!("{} {} in the game", verb("Runs", "Ran"), or("code", "HIDL")),
        "log" => format!("{} the log of the game", verb("Reads", "Read")),
        "crash" if is("do", "try_again") => format!("{} the same inputs again", verb("Plays", "Played")),
        "crash" if is("do", "make_test") => format!("{} a test from the crash", verb("Makes", "Made")),
        "crash" => format!("{} the crash and what was before it", verb("Reads", "Read")),
        "measure_frame" => format!("{} the frame{}", verb("Measures", "Measured"), word("camera").map(|camera| format!(" from {camera}")).unwrap_or_default()),
        other => format!("{} `{other}`", verb("Uses", "Used")),
    }
}

static TESTS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\d+) passed, (\d+) failed").expect("it is part of the program"));
static NEW_PROBLEMS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^(\d+ new problems?):").expect("it is part of the program"));

/// What came of a call, where the answer says it.
fn result_of(tool: &str, answer: &str, failed: bool) -> Option<(Mark, String)> {
    if failed {
        let why = answer.lines().find(|line| !line.trim().is_empty()).unwrap_or("it didn't work");
        return Some((Mark::Bad, short(why.trim().trim_end_matches('.'), 120).replace('`', "'")));
    }
    match tool {
        "run_tests" => {
            let (mut passed, mut wrong) = (0u64, 0u64);
            for found in TESTS.captures_iter(answer) {
                passed += found[1].parse().unwrap_or(0);
                wrong += found[2].parse().unwrap_or(0);
            }
            match (passed, wrong) {
                (0, 0) => None,
                (1, 0) => Some((Mark::Good, "it passed".to_owned())),
                (passed, 0) => Some((Mark::Good, format!("all {passed} passed"))),
                (passed, wrong) => Some((Mark::Bad, format!("{wrong} of {} failed", passed + wrong))),
            }
        }
        "crash" if answer.contains(" NOT REPAIRED. ") => Some((Mark::Bad, "it still stops".to_owned())),
        "crash" if answer.contains(" PASSED. ") => Some((Mark::Good, "the game goes on".to_owned())),
        "edit_file" | "rename" | "quick_fix" | "scene_edit" => NEW_PROBLEMS.captures(answer).map(|found| (Mark::Bad, found[1].to_owned())),
        "play" | "send_input" | "evaluate" if answer.contains("A fault stopped it") => Some((Mark::Bad, "a fault stopped it".to_owned())),
        _ => None,
    }
}

/// Keeps an image of an answer in `folder`, and gives its file. The same image is kept once.
#[must_use]
pub fn keep_image(folder: &Path, mime: &str, bytes: &[u8]) -> Option<Shot> {
    let name: String = Sha256::digest(bytes).iter().take(12).map(|byte| format!("{byte:02x}")).collect();
    // The tools answer with PNG only, which says its size in its first bytes.
    let side = |at: usize| Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
    let size = [side(16)?, side(20)?];
    if mime != "image/png" || !bytes.starts_with(b"\x89PNG") {
        return None;
    }
    let file = folder.join(format!("{name}.png"));
    if !file.is_file() {
        std::fs::create_dir_all(folder).ok()?;
        leave_room(folder, MOST_IMAGES.saturating_sub(bytes.len() as u64));
        std::fs::write(&file, bytes).ok()?;
    }
    Some(Shot { file, size })
}

/// Takes away the oldest images until `most` bytes are left.
fn leave_room(folder: &Path, most: u64) {
    let kept = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let mut kept: Vec<_> = kept.filter_map(|one| one.metadata().ok().filter(std::fs::Metadata::is_file).and_then(|about| Some((about.modified().ok()?, about.len(), one.path())))).collect();
    kept.sort_unstable();
    let mut size: u64 = kept.iter().map(|(_, size, _)| size).sum();
    for (_, takes, file) in kept {
        if size <= most {
            return;
        }
        if std::fs::remove_file(file).is_ok() {
            size -= takes;
        }
    }
}

/// A piece of a row, as code or as words.
#[must_use]
pub fn pieces(says: &str) -> Vec<(bool, &str)> {
    says.split('`').enumerate().filter(|(_, piece)| !piece.is_empty()).map(|(at, piece)| (at % 2 == 1, piece)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use horizon_agent::catalog;
    use serde_json::json;

    fn arguments(value: Value) -> Map<String, Value> {
        value.as_object().expect("an object").clone()
    }

    fn done(tool: &str, given: Value, answer: &str, failed: bool) -> Step {
        let given = arguments(given);
        let mut step = Step::begins(1, tool, &given);
        assert!(step.runs);
        step.ends(&given, answer, failed, Duration::from_millis(8740));
        step
    }

    #[test]
    fn a_row_says_what_was_done_and_what_came_of_it() {
        let rename = done("rename", json!({ "path": "a/Gate.hor", "line": 5, "name": "left", "new_name": "coins_left" }), "7 places.\nNo new problems.", false);
        assert_eq!((rename.line().as_str(), rename.took.as_str()), ("Renamed left to coins_left", "8.7 s"));
        assert_eq!(pieces(&rename.says), [(false, "Renamed "), (true, "left"), (false, " to "), (true, "coins_left")]);

        let edits = json!([{ "old": "a {\n    one\n}", "new": "a {\n    two\n    three\n}" }]);
        let edit = done("edit_file", json!({ "path": "scripts\\Gate.hor", "edits": edits }), "Changed.\n1 new problem:\n  Gate.hor:17: Unknown name", false);
        assert_eq!((edit.line().as_str(), edit.result.as_ref().map(|result| result.0)), ("Changed Gate.hor, 1 new problem", Some(Mark::Bad)));
        assert!(edit.has_change && edit.answer.starts_with("-     one\n+     two\n+     three\nChanged."), "{}", edit.answer);

        let tests = done("run_tests", json!({}), "a (HIDL): 2 passed, 1 failed, after 2 s.\nb (Rust): 4 passed, 0 failed, after 1 s.", false);
        assert_eq!(tests.line(), "Ran the tests, 1 of 7 failed");
        assert_eq!(done("run_tests", json!({ "name": "coin" }), "a (HIDL): 1 passed, 0 failed, after 2 s.", false).line(), "Ran the test coin, it passed");
        assert_eq!(done("read_file", json!({ "path": "gone.rs" }), "There is no file gone.rs.\nLook with outline.", true).line(), "Read gone.rs, There is no file gone.rs");
    }

    #[test]
    fn every_tool_has_words_for_now_and_for_later_and_an_icon() {
        for tool in catalog::offered(true) {
            let (now, then) = (words(&tool.name, &Map::new(), true), words(&tool.name, &Map::new(), false));
            assert!(!now.contains(&tool.name) || tool.name == "debug", "{now}");
            assert!(now != then || now.starts_with("Read"), "{} says {now} at both times", tool.name);
            assert!(!Step::begins(1, &tool.name, &Map::new()).icon().is_empty());
        }
    }

    #[test]
    fn an_image_is_kept_once_and_the_oldest_go_when_there_are_too_many() {
        let folder = tempfile::tempdir().expect("a folder");
        let image = |wide: u32| [&b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR"[..], &wide.to_be_bytes(), &9u32.to_be_bytes()].concat();
        let shot = keep_image(folder.path(), "image/png", &image(16)).expect("kept");
        assert_eq!((keep_image(folder.path(), "image/png", &image(16)).as_ref(), shot.size), (Some(&shot), [16, 9]));
        assert!(keep_image(folder.path(), "image/png", b"no").is_none() && keep_image(folder.path(), "text/html", &image(16)).is_none());
        let one = shot.file;
        let old = std::time::SystemTime::now() - Duration::from_secs(60);
        std::fs::File::options().write(true).open(&one).expect("the file").set_modified(old).expect("older");
        let two = keep_image(folder.path(), "image/png", &image(32)).expect("kept").file;
        leave_room(folder.path(), 24);
        assert!(!one.exists() && two.exists());
    }

    #[test]
    fn a_long_answer_is_cut_and_a_long_time_is_said_in_minutes() {
        let step = done("log", json!({}), &"é".repeat(MOST_KEPT + 5), false);
        assert_eq!(step.answer.chars().count(), MOST_KEPT + 2);
        assert_eq!(time(Duration::from_secs(125)), "2 min 5 s");
        let kept = serde_json::to_string(&step).expect("JSON");
        assert_eq!(serde_json::from_str::<Step>(&kept).expect("the same"), Step { number: 0, ..step });
    }
}
