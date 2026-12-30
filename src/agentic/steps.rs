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
pub const ROW: &str = "Using a tool of Hex";
/// The tool that starts agents.
pub const AGENTS: &str = "agents";

/// How something came out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mark {
    Good,
    Bad,
    /// It is only told.
    Plain,
    /// Somebody has to answer first.
    Asks,
}

/// An image that a tool answered with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shot {
    pub file: PathBuf,
    pub size: [u32; 2],
}

/// A place in a scene, with the numbers as the agent wrote them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LookFrom {
    /// The file of the scene, as the tool names it.
    pub scene: String,
    /// The path of a camera, or of an entity that was to fill the frame.
    pub entity: Option<String>,
    /// Where the camera was and where it looked, each as a list of numbers.
    pub from: Option<String>,
    pub at: Option<String>,
    /// What was drawn, such as `normals`. Without it everything is lit as in the game.
    pub view: Option<String>,
}

impl LookFrom {
    fn of(arguments: &Map<String, Value>, answer: &str) -> Option<Self> {
        let word = |key: &str| arguments.get(key).and_then(Value::as_str).map(str::trim).filter(|word| !word.is_empty()).map(str::to_owned);
        let list = |key: &str| arguments.get(key).filter(|value| value.is_array()).map(Value::to_string);
        // A running game is somewhere else by now, and so is the view of the person.
        if arguments.get("running").and_then(Value::as_bool) == Some(true) || word("camera").as_deref() == Some("editor") {
            return None;
        }
        let scene = answer.lines().next()?.split(", ").next()?.to_owned();
        let look = Self { scene, entity: word("entity").or(word("camera")), from: list("from"), at: list("look_at"), view: word("view").filter(|view| view != "lit") };
        (look.entity.is_some() || look.from.is_some()).then_some(look)
    }

    /// The numbers of a place.
    #[must_use]
    pub fn numbers(list: Option<&String>) -> Vec<f32> {
        list.and_then(|list| serde_json::from_str(list).ok()).unwrap_or_default()
    }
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
    /// The same as a number of milliseconds.
    #[serde(default)]
    pub took_ms: u64,
    /// What the tool answered.
    pub answer: String,
    /// Images that belong to the answer.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<Shot>,
    /// The answer begins with what was taken out of a file and what was put in, line by line with - and + in front.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub has_change: bool,
    /// It asked which repairs there are and applied none, so no file was changed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub only_looks: bool,
    /// From where a screenshot of a scene was made, if the person can look from there too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look: Option<LookFrom>,
    #[serde(skip)]
    pub runs: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    failed: bool,
}

impl Step {
    /// A call that begins.
    #[must_use]
    pub fn begins(number: u64, tool: &str, arguments: &Map<String, Value>) -> Self {
        let only_looks = tool == "quick_fix" && !arguments.contains_key("apply");
        Self { number, tool: tool.to_owned(), says: words(tool, arguments, true), result: None, took: String::new(), took_ms: 0, answer: String::new(), images: Vec::new(), has_change: false, only_looks, look: None, runs: true, failed: false }
    }

    /// What a program did with a tool of its own, as its row in the chat has it: one word for the tool, then what it was used on.
    #[must_use]
    pub fn of_own(text: &str) -> Self {
        let (first, answer) = text.split_once('\n').unwrap_or((text, ""));
        let (word, on) = first.trim().split_once(' ').unwrap_or((first.trim(), ""));
        let named = |front: &str, alone: &str| if on.is_empty() { alone.to_owned() } else { format!("{front} `{}`", on.trim().replace('`', "'")) };
        // Programs name files in full, and the folder says little that the name doesn't.
        let of_file = |front: &str, alone: &str| match on.rsplit(['/', '\\']).next() {
            Some(name) if !name.is_empty() => format!("{front} `{name}`"),
            _ => alone.to_owned(),
        };
        let (tool, says) = match word {
            "Run" | "Bash" | "Shell" | "PowerShell" => ("command", named("Ran", "Ran a command")),
            "Read" => ("read", of_file("Read", "Read a file")),
            "Edit" | "MultiEdit" | "Write" | "NotebookEdit" => ("edit_file", of_file("Changed", "Changed a file")),
            "Grep" | "Glob" | "Search" => ("search", named("Searched for", "Searched the project")),
            "WebSearch" => ("web", named("Searched the web for", "Searched the web")),
            "WebFetch" => ("web", named("Read", "Read a web page")),
            "TodoWrite" => ("plan", "Updated the plan".to_owned()),
            "Task" | "Agent" if on.is_empty() => ("helper", "Started a subagent".to_owned()),
            _ => ("", first.trim().to_owned()),
        };
        let mut step = Self::begins(0, tool, &Map::new());
        let whole = if matches!(tool, "read" | "edit_file") && on.contains(['/', '\\']) { format!("{on}\n") } else { String::new() };
        (step.says, step.answer, step.runs) = (says, (whole + answer).trim_end().to_owned(), false);
        step
    }

    /// Whether a file or a folder was read, and there is nothing else to say about it.
    #[must_use]
    pub fn is_reading(&self) -> bool {
        matches!(self.tool.as_str(), "read_file" | "read") && !self.runs && !self.failed && self.result.is_none() && self.images.is_empty()
    }

    /// Several files that were read in a row, as one row. It opens to their names.
    #[must_use]
    pub fn together(all: &[Self]) -> Self {
        let name = |step: &Self| step.says.split('`').nth(1).unwrap_or("a file").to_owned();
        let mut names: Vec<String> = Vec::new();
        for step in all {
            let name = name(step);
            if !names.contains(&name) {
                names.push(name);
            }
        }
        let mut step = Self::begins(0, "read_file", &Map::new());
        step.says = match names.as_slice() {
            [one] => format!("Read `{one}` in {} parts", all.len()),
            [first, ..] => format!("Read `{first}` and {} more", names.len() - 1),
            [] => "Read files".to_owned(),
        };
        step.took_ms = all.iter().map(|step| step.took_ms).sum();
        if all.iter().any(|step| !step.took.is_empty()) {
            step.took = time(Duration::from_millis(step.took_ms));
        }
        step.answer = all.iter().map(|step| step.line().trim_start_matches("Read ").to_owned()).collect::<Vec<_>>().join("\n");
        step.runs = false;
        step
    }

    /// The first image that it made of a scene, and from where.
    #[must_use]
    pub fn seen(&self) -> Option<(&Shot, &LookFrom)> {
        self.images.first().zip(self.look.as_ref())
    }

    /// The same call at its end.
    pub fn ends(&mut self, arguments: &Map<String, Value>, answer: &str, failed: bool, took: Duration) {
        self.says = words(&self.tool, arguments, false);
        self.result = result_of(&self.tool, answer, failed);
        (self.took, self.took_ms) = (time(took), took.as_millis() as u64);
        let change = if self.tool == "edit_file" && !failed { change_of(arguments) } else { String::new() };
        self.has_change = !change.is_empty();
        self.look = if self.tool == "screenshot" && !failed { LookFrom::of(arguments, answer) } else { None };
        let answer = change + answer;
        self.answer = match answer.char_indices().nth(MOST_KEPT) {
            Some((end, _)) => format!("{}\n…", &answer[..end]),
            None => answer,
        };
        self.runs = false;
        self.failed = failed;
    }

    /// The row as one line, for copying and for whoever can't see colours.
    #[must_use]
    pub fn line(&self) -> String {
        let result = self.result.as_ref().map(|(_, result)| format!(", {result}")).unwrap_or_default();
        format!("{}{result}", self.says.replace('`', ""))
    }

    /// Whether the tool did nothing, because something was wrong with the call or it couldn't be done.
    #[must_use]
    pub fn did_not_work(&self) -> bool {
        self.failed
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
            "scene_read" | "scene_measure" | "world" | "scene_edit" | "terrain" | "assets" => "symbol-misc",
            "screenshot" | "film" => "device-camera",
            "play" | "send_input" | "evaluate" => "play",
            "debug" | "crash" => "debug-alt",
            "time_travel" => "history",
            "measure" => "graph",
            "command" => "terminal",
            "web" => "globe",
            "plan" => "checklist",
            "helper" | AGENTS => "hubot",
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
        "problems" => format!("{} for problems in {}", verb("Looking", "Looked"), file("path", "the project")),
        "symbol" => format!("{} up {}", verb("Looking", "Looked"), or("name", "a name")),
        "find_symbols" => format!("{} for symbols matching {}", verb("Looking", "Looked"), or("query", "a part")),
        "outline" => format!("{} the outline of {}", verb("Reading", "Read"), file("path", "the project")),
        "read_file" if word("sql").is_some() => format!("{} {}", verb("Querying", "Queried"), file("path", "a database")),
        "read_file" => {
            let from = number("from").filter(|from| *from > 1).map(|from| format!(" from line {from}")).unwrap_or_default();
            let more = arguments.get("paths").and_then(Value::as_array).map_or(0, Vec::len);
            let what = match (word("path").is_some(), more) {
                (false, 0) | (true, _) if more == 0 => file("path", "a file"),
                (one, more) => format!("{} files", more + usize::from(one)),
            };
            format!("{} {what}{from}", verb("Reading", "Read"))
        }
        "search" => format!("{} for {}", verb("Searching", "Searched"), or("pattern", "text")),
        "edit_file" if arguments.get("delete") == Some(&Value::Bool(true)) => format!("{} {}", verb("Deleting", "Deleted"), file("path", "a file")),
        "edit_file" if arguments.contains_key("content") => format!("{} {}", verb("Writing", "Wrote"), file("path", "a file")),
        "edit_file" => format!("{} {}", verb("Changing", "Changed"), file("path", "a file")),
        "rename" => format!("{} {} to {}", verb("Renaming", "Renamed"), word("name").unwrap_or_else(|| file("path", "a file")), or("new_name", "another name")),
        "quick_fix" if arguments.contains_key("apply") => format!("{} {}", verb("Repairing", "Repaired"), file("path", "a file")),
        "quick_fix" => format!("{} for repairs in {}", verb("Looking", "Looked"), file("path", "a file")),
        "run_tests" if arguments.get("list") == Some(&Value::Bool(true)) => format!("{} the tests", verb("Listing", "Listed")),
        "run_tests" => format!("{} {}{}", verb("Running", "Ran"), word("name").map_or_else(|| "the tests".to_owned(), |name| format!("the test {name}")), of("path", " of ")),
        "build" if is("what", "export") => format!("{} the game", verb("Exporting", "Exported")),
        "build" if is("what", "build") => format!("{} {}", verb("Building", "Built"), file("path", "the project")),
        "build" => format!("{} {}", verb("Checking", "Checked"), file("path", "the project")),
        "debug" => format!("{} the debugger{}", verb("Using", "Used"), word("do").map(|what| format!(" to {}", what.trim_matches('`').replace('_', " "))).unwrap_or_default()),
        "history" => format!("{} the history{}", verb("Reading", "Read"), of("path", " of ")),
        "docs" if word("skill").or_else(|| word("skills")).is_some() => format!("{} the skill {}", verb("Reading", "Read"), word("skill").or_else(|| word("skills")).unwrap_or_default()),
        "docs" => {
            let asked = ["skills", "names", "searches"].iter().filter_map(|key| arguments.get(*key)?.as_array()).flatten().filter_map(Value::as_str);
            let asked: Vec<String> = asked.map(|name| format!("`{}`", name.replace('`', ""))).collect();
            let what = match asked.as_slice() {
                [] => "something".to_owned(),
                [one] => one.clone(),
                [one, other] => format!("{one} and {other}"),
                [one, more @ ..] => format!("{one} and {} more", more.len()),
            };
            format!("{} up {what} in the documentation", verb("Looking", "Looked"))
        }
        "show" => format!("{} you {}{}", verb("Showing", "Showed"), word("entity").unwrap_or_else(|| file("path", "a place")), number("line").map(|line| format!(", line {line}")).unwrap_or_default()),
        "scene_read" => format!("{} {}{}", verb("Reading", "Read"), word("entity").unwrap_or_else(|| "the scene".to_owned()), of("scene", if word("entity").is_some() { " in " } else { " " })),
        "scene_measure" => format!("{} in the scene{}", verb("Measuring", "Measured"), of("scene", " ")),
        "world" => {
            let what = match arguments.get("what").and_then(Value::as_str).unwrap_or_default() {
                "area" => "part of the scene",
                "find" => "scene for a free place",
                "selection" => "selection",
                "changed" => "changes of the scene",
                "check" => "scene for errors",
                _ => "whole scene",
            };
            format!("{} the {what}", verb("Checking", "Checked"))
        }
        "scene_edit" => {
            let steps = arguments.get("steps").and_then(Value::as_array).map_or(0, Vec::len);
            let steps = match steps {
                0 => String::new(),
                1 => ", 1 step".to_owned(),
                steps => format!(", {steps} steps"),
            };
            format!("{} the scene{}{steps}", verb("Changing", "Changed"), of("scene", " "))
        }
        "terrain" => format!("{} the terrain{}", verb("Editing", "Edited"), of("scene", " of ")),
        "assets" if is("do", "import") => format!("{} {}", verb("Importing", "Imported"), file("path", "a file")),
        "assets" => format!("{} for assets{}", verb("Looking", "Looked"), word("query").map(|query| format!(" with {query}")).unwrap_or_default()),
        "screenshot" => format!("{} a screenshot{}", verb("Taking", "Took"), word("camera").map(|camera| format!(" from {camera}")).unwrap_or_default()),
        "film" => format!("{} the game", verb("Recording", "Recorded")),
        "play" => match arguments.get("do").and_then(Value::as_str).unwrap_or("run") {
            "start" => format!("{} the game{}", verb("Starting", "Started"), of("scene", " in ")),
            "stop" => format!("{} the game", verb("Stopping", "Stopped")),
            "pause" => format!("{} the game", verb("Pausing", "Paused")),
            "values" | "read" => format!("{} values of the game", verb("Reading", "Read")),
            _ => format!("{} the game{}", verb("Playing", "Played"), number("ticks").map(|ticks| format!(", {ticks} ticks")).unwrap_or_default()),
        },
        "send_input" => format!("{} input to the game", verb("Sending", "Sent")),
        "time_travel" => format!("{} in the timeline", verb("Moving", "Moved")),
        "evaluate" => format!("{} {}", verb("Running", "Ran"), or("code", "HIDL code")),
        "log" => format!("{} the log", verb("Reading", "Read")),
        "crash" if is("do", "try_again") => format!("{} the recorded input", verb("Playing", "Played")),
        "crash" if is("do", "make_test") => format!("{} a test from the crash", verb("Creating", "Created")),
        "crash" => format!("{} the crash report", verb("Reading", "Read")),
        "measure" => format!("{} the frame time{}", verb("Measuring", "Measured"), word("camera").map(|camera| format!(" from {camera}")).unwrap_or_default()),
        AGENTS => {
            let named = || arguments.get("tasks").and_then(Value::as_array).into_iter().flatten().filter_map(|task| task.get("name")?.as_str()).next();
            let many = |key: &str| arguments.get(key).and_then(Value::as_array).map_or(0, Vec::len);
            match arguments.get("do").and_then(Value::as_str).unwrap_or("start") {
                "start" => match (many("tasks"), named()) {
                    (0 | 1, Some(name)) => format!("{} the agent \u{201c}{}\u{201d}", verb("Starting", "Started"), short(name, 60).replace('`', "'")),
                    (0 | 1, None) => format!("{} an agent", verb("Starting", "Started")),
                    (many, _) => format!("{} {many} agents", verb("Starting", "Started")),
                },
                "wait" => format!("{} for its agents", verb("Waiting", "Waited")),
                "send" => format!("{} to an agent", verb("Writing", "Wrote")),
                "stop" => format!("{} {}", verb("Stopping", "Stopped"), if many("agents") == 1 { "an agent" } else { "its agents" }),
                _ => format!("{} the output of its agents", verb("Reading", "Read")),
            }
        }
        other => format!("{} `{other}`", verb("Using", "Used")),
    }
}

static TESTS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\d+) passed, (\d+) failed").expect("it is part of the program"));
static WHOLE_FRAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^GPU (\d+\.\d+) ms").expect("it is part of the program"));
static NEW_PROBLEMS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^(\d+ new problems?):").expect("it is part of the program"));

/// What came of a call, where the answer says it.
fn result_of(tool: &str, answer: &str, failed: bool) -> Option<(Mark, String)> {
    if failed {
        let why = answer.lines().find(|line| !line.trim().is_empty()).unwrap_or("failed");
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
        "crash" if answer.contains(" NOT REPAIRED. ") => Some((Mark::Bad, "still fails".to_owned())),
        "crash" if answer.contains(" PASSED. ") => Some((Mark::Good, "passes".to_owned())),
        "edit_file" | "rename" | "quick_fix" | "scene_edit" => NEW_PROBLEMS.captures(answer).map(|found| (Mark::Bad, found[1].to_owned())),
        "measure" => frame_of(answer).map(|(whole, _)| (Mark::Plain, format!("{whole:.1} ms"))),
        "play" | "send_input" | "evaluate" if answer.contains("A fault stopped it") => Some((Mark::Bad, "script error".to_owned())),
        _ => None,
    }
}

/// How many ms the GPU took for a whole frame, and for each of its passes, from the answer of `measure`.
#[must_use]
pub fn frame_of(answer: &str) -> Option<(f32, Vec<(&str, f32)>)> {
    let whole = WHOLE_FRAME.captures(answer)?[1].parse().ok()?;
    let passes = answer.lines().find_map(|line| line.strip_prefix("ms by pass: ")).unwrap_or_default();
    let one = |pass: &'_ str| pass.rsplit_once(' ').and_then(|(name, ms)| Some((name.len(), ms.parse::<f32>().ok()?)));
    Some((whole, passes.split(", ").filter_map(|pass| one(pass).map(|(end, ms)| (&pass[..end], ms))).collect()))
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
    fn a_screenshot_knows_from_where_it_was_made() {
        let look = |arguments: Value, answer: &str| {
            let arguments = arguments.as_object().expect("an object").clone();
            let mut step = Step::begins(1, "screenshot", &arguments);
            step.ends(&arguments, answer, false, Duration::ZERO);
            step.look
        };
        let from = look(json!({ "from": [1, 2.5, 3], "look_at": [0, 0, 0], "view": "normals" }), "scenes/street.scene.hor, as normals, 960 by 540 pixels.").expect("a place");
        assert_eq!((from.scene.as_str(), from.view.as_deref()), ("scenes/street.scene.hor", Some("normals")));
        assert_eq!(LookFrom::numbers(from.from.as_ref()), [1.0, 2.5, 3.0]);
        let camera = look(json!({ "camera": "Rig/Corner" }), "a.scene.hor, 960 by 540 pixels.").expect("a camera");
        assert_eq!(camera.entity.as_deref(), Some("Rig/Corner"));
        // Nobody knows the place of these any more.
        for arguments in [json!({}), json!({ "camera": "editor" }), json!({ "camera": "Corner", "running": true })] {
            assert_eq!(look(arguments, "a.scene.hor, 960 by 540 pixels."), None);
        }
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
        assert_eq!(done("read_file", json!({ "paths": ["a.rs", "b.rs"] }), "== a.rs, 1 line", false).line(), "Read 2 files");
        assert_eq!(done("read_file", json!({ "path": "data/shop.db", "sql": "SELECT 1" }), "1\n1", false).line(), "Queried shop.db");
        assert_eq!(done("docs", json!({ "names": ["Sprite2D"], "searches": ["wind", "save a game"] }), "== Sprite2D", false).line(), "Looked up Sprite2D and 2 more in the documentation");
        assert_eq!(done("read_file", json!({ "path": "gone.rs" }), "There is no file gone.rs.\nLook with outline.", true).line(), "Read gone.rs, There is no file gone.rs");
    }

    #[test]
    fn every_tool_has_words_for_now_and_for_later_and_an_icon() {
        for tool in catalog::offered(true) {
            let (now, then) = (words(&tool.name, &Map::new(), true), words(&tool.name, &Map::new(), false));
            assert!(!now.contains(&format!("`{}`", tool.name)), "{now}");
            assert!(now != then || now.starts_with("Read"), "{} says {now} at both times", tool.name);
            assert!(!Step::begins(1, &tool.name, &Map::new()).icon().is_empty());
        }
    }

    #[test]
    fn what_a_program_does_with_its_own_tools_reads_the_same() {
        for (text, wanted, icon) in [
            ("Run cargo test", "Ran `cargo test`", "terminal"),
            ("Edit C:\\work\\yard\\Gate.hor", "Changed `Gate.hor`", "edit"),
            ("Read src/a b.rs", "Read `a b.rs`", "file"),
            ("Grep left", "Searched for `left`", "search"),
            ("WebSearch", "Searched the web", "globe"),
            ("TodoWrite", "Updated the plan", "checklist"),
            ("Using a tool of Hex", "Using a tool of Hex", "file"),
        ] {
            let step = Step::of_own(text);
            assert_eq!((step.says.as_str(), step.icon(), step.runs), (wanted, icon, false));
            assert!(horizon_ui::display::codicon_char(icon).is_some(), "{icon}");
        }
        assert_eq!(Step::of_own("Read src/a.rs").answer, "src/a.rs");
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
