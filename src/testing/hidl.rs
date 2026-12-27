//! The tests of HIDL scripts, each `test_*` function one of its own. `hidl test` says in a line of JSON how each of them went.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;

use super::model::{StackFrame, TestCase, TestOutcome, TestProject, TestResult};
use super::runners::{ParsedResult, PlannedCommand, hidl_program};
use crate::tools::debug::{function_header, hidl_test_functions};

/// How one test went.
#[derive(Deserialize)]
struct Ended {
    test: String,
    file: String,
    scene: Option<String>,
    result: String,
    ms: Option<u64>,
    ticks: Option<u64>,
    reason: Option<String>,
    at: Option<Place>,
    /// The last of what it printed.
    printed: Option<String>,
}

#[derive(Deserialize)]
struct Place {
    file: String,
    line: usize,
}

/// The last line of a run.
#[derive(Deserialize)]
struct Counted {
    passed: usize,
    failed: usize,
    skipped: usize,
}

/// The name a test has in Hex, which no other one of the project has.
fn full_name(file: &str, test: &str) -> String {
    format!("{}::{test}", file.trim_start_matches("./"))
}

/// The tests of a script. `path` says where it is in the project.
pub fn tests_in(source: &str, file: &Path, path: &str) -> Vec<TestCase> {
    let lines: Vec<&str> = source.lines().map(str::trim).collect();
    let functions = hidl_test_functions(source).into_iter();
    let test = |(at, name): (u32, &str)| {
        let at = at as usize;
        // The attributes stand in front of the function or above it, with comments between them.
        // A line that has a function of its own behind its attributes says nothing about the next one.
        let is_attribute = |line: &str| line.starts_with('@') && function_header(line).is_none();
        let above = lines[..at].iter().rev().take_while(|line| is_attribute(line) || line.starts_with("//"));
        let mut attributes = std::iter::once(&lines[at]).chain(above);
        let scene = attributes.find_map(|line| line.split_once("@scene(")?.1.split([',', ')']).next());
        TestCase {
            full_name: full_name(path, name),
            suite: path.to_owned(),
            name: name.to_owned(),
            scene: scene.map(|scene| scene.trim().to_owned()),
            file: Some(file.to_path_buf()),
            line: at + 1,
        }
    };
    functions.map(test).collect()
}

/// What runs these tests, or all of them. The tests of one script are one command if all of them are asked for.
pub fn commands(project: &TestProject, names: Option<&[String]>) -> Vec<PlannedCommand> {
    let command = |of: &[&str]| {
        let args = ["test", "--message-format", "json"].iter().chain(of).map(|&word| word.to_owned()).collect();
        PlannedCommand::new(hidl_program(), args, &project.root)
    };
    let by_file = |names: &mut dyn Iterator<Item = &'_ String>| {
        let mut files: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (file, test) in names.filter_map(|name| name.split_once("::")) {
            files.entry(file.to_owned()).or_default().push(test.to_owned());
        }
        files
    };
    let all = by_file(&mut project.tests.iter().map(|test| &test.full_name));
    let wanted = match names {
        None if project.root.join("project.hor").is_file() => return vec![command(&["."])],
        None => all.clone(),
        Some(names) => by_file(&mut names.iter()),
    };
    let mut out = Vec::new();
    for (file, tests) in &wanted {
        if all.get(file).is_some_and(|all| all.iter().all(|test| tests.contains(test))) {
            out.push(command(&[file]));
        } else {
            out.extend(tests.iter().map(|test| command(&["--only", test, file])));
        }
    }
    out
}

/// The test that a line of the output tells of.
pub fn result_in(line: &str, root: &Path) -> Option<ParsedResult> {
    let ended: Ended = read(line)?;
    let mut result = TestResult::new(match ended.result.as_str() {
        "passed" => TestOutcome::Passed,
        "failed" => TestOutcome::Failed,
        _ => TestOutcome::Skipped,
    });
    result.duration = ended.ms.map(Duration::from_millis);
    result.ticks = ended.ticks;
    result.message = ended.reason.unwrap_or_default();
    result.printed = ended.printed.unwrap_or_default();
    result.frames.extend(ended.at.map(|at| StackFrame {
        text: format!("{}:{}", at.file, at.line),
        file: Some(root.join(PathBuf::from(at.file))),
        line: at.line,
    }));
    Some(ParsedResult { name: full_name(&ended.file, &ended.test), result })
}

/// A line of the output as somebody reads it.
pub fn shown(line: &str) -> String {
    if let Some(ended) = read::<Ended>(line) {
        let scene = ended.scene.map_or_else(String::new, |scene| format!(" in {scene}"));
        let test = format!("{} {}{scene}", ended.file, ended.test);
        let place = ended.at.map_or_else(String::new, |at| format!(" ({}:{})", at.file, at.line));
        let word = match ended.result.as_str() {
            "passed" => return format!("ok {test}"),
            "failed" => "FAIL",
            _ => "SKIPPED",
        };
        return format!("{word} {test}: {}{place}", ended.reason.unwrap_or_default());
    }
    if let Some(Counted { passed, failed, skipped }) = read(line) {
        return format!("{passed} passed, {failed} failed, {skipped} skipped");
    }
    // A mistake in a script, which keeps every test from running.
    match crate::tools::problems::parse_hidl_json(line).pop() {
        Some(mistake) => {
            format!("{}:{}:{}: {} {}", mistake.file, mistake.line + 1, mistake.column + 1, mistake.code, mistake.message)
        }
        None => line.to_owned(),
    }
}

fn read<'a, T: Deserialize<'a>>(line: &'a str) -> Option<T> {
    line.starts_with('{').then(|| serde_json::from_str(line).ok()).flatten()
}

#[cfg(test)]
mod tests {
    use super::super::model::TestKind;
    use super::*;

    const SOURCE: &str = "func helper(): bool => true;\nfunc test_plain(): bool => helper();\n\n@scene(scenes.Level, limit: 90s)\n// The door is left of the hero.\nasync func test_door(): bool {\n    return true;\n}\n";

    fn project(root: &Path) -> TestProject {
        let mut tests = tests_in(SOURCE, &root.join("scripts/Doors.hor"), "scripts/Doors.hor");
        tests.extend(tests_in("func test_a(): bool => true;", &root.join("A.hor"), "A.hor"));
        TestProject {
            id: String::new(),
            name: String::new(),
            kind: TestKind::Hidl,
            root: root.to_path_buf(),
            manifest: root.to_path_buf(),
            tests,
        }
    }

    #[test]
    fn each_function_is_a_test_and_knows_its_scene() {
        let project = project(Path::new("game"));
        let found: Vec<_> = project.tests.iter().map(|test| (test.full_name.as_str(), test.scene.as_deref(), test.line)).collect();
        let doors = [("scripts/Doors.hor::test_plain", None, 2), ("scripts/Doors.hor::test_door", Some("scenes.Level"), 6)];
        assert_eq!(found, [doors[0], doors[1], ("A.hor::test_a", None, 1)]);
    }

    #[test]
    fn a_scene_may_stand_in_the_line_of_the_function() {
        let source = "@scene(scenes.Level) async func test_door(): bool {\n    return true;\n}\n@scene(scenes.Cave, limit: 9s) func test_cave(): bool => true;\nfunc test_plain(): bool => true;\n@slow func help(): bool => true;\n";
        let tests = tests_in(source, Path::new("A.hor"), "A.hor");
        let found: Vec<_> = tests.iter().map(|test| (test.name.as_str(), test.scene.as_deref(), test.line)).collect();
        let (door, cave) = (("test_door", Some("scenes.Level"), 1), ("test_cave", Some("scenes.Cave"), 4));
        assert_eq!(found, [door, cave, ("test_plain", None, 5)]);
    }

    #[test]
    fn a_run_asks_for_no_more_than_it_has_to() {
        let project = project(Path::new("no such folder"));
        let asked = |names: Option<&[&str]>| {
            let names: Option<Vec<String>> = names.map(|names| names.iter().map(|&name| name.to_owned()).collect());
            let commands = commands(&project, names.as_deref());
            commands.iter().map(|command| command.args[3..].join(" ")).collect::<Vec<_>>()
        };
        assert_eq!(asked(None), ["A.hor", "scripts/Doors.hor"]);
        assert_eq!(asked(Some(&["scripts/Doors.hor::test_door"])), ["--only test_door scripts/Doors.hor"]);
        let both = ["scripts/Doors.hor::test_door", "A.hor::test_a", "scripts/Doors.hor::test_plain"];
        assert_eq!(asked(Some(&both)), ["A.hor", "scripts/Doors.hor"]);
    }

    #[test]
    fn a_line_of_json_says_how_a_test_went() {
        let failed = r#"{"at":{"file":"scripts/Door.hor","line":9},"file":"scripts/Doors.hor","kept":null,"line":6,"ms":38,"reason":"coins is 0, not 1","result":"failed","scene":"scenes/Level.scene.hor","test":"test_door","ticks":120}"#;
        let read = result_in(failed, Path::new("game")).expect("a result");
        assert_eq!((read.name.as_str(), read.result.outcome, read.result.printed.as_str()), ("scripts/Doors.hor::test_door", TestOutcome::Failed, ""));
        let prints = result_in(&failed.replace("\"kept\":null", r#""printed":"coins 0\ncoins 0\n""#), Path::new("game")).expect("a result");
        assert_eq!(prints.result.printed, "coins 0\ncoins 0\n");
        assert_eq!((read.result.message.as_str(), read.result.duration), ("coins is 0, not 1", Some(Duration::from_millis(38))));
        assert_eq!(read.result.ticks, Some(120));
        assert_eq!((read.result.frames[0].file.as_deref(), read.result.frames[0].line), (Some(Path::new("game/scripts/Door.hor")), 9));
        assert_eq!(shown(failed), "FAIL scripts/Doors.hor test_door in scenes/Level.scene.hor: coins is 0, not 1 (scripts/Door.hor:9)");

        let passed = r#"{"at":null,"file":"A.hor","kept":null,"line":1,"ms":null,"reason":null,"result":"passed","scene":null,"test":"test_a","ticks":null}"#;
        let read = result_in(passed, Path::new("game")).expect("a result");
        assert_eq!((read.result.outcome, read.result.message.as_str(), read.result.frames.len()), (TestOutcome::Passed, "", 0));
        assert_eq!(shown(passed), "ok A.hor test_a");

        for (line, text) in [
            (r#"{"failed":1,"passed":11,"skipped":0}"#, "11 passed, 1 failed, 0 skipped"),
            (r#"{"code":"T003","severity":"error","file":"A.hor","line":2,"col":5,"message":"a text is no int"}"#, "A.hor:2:5: T003 a text is no int"),
            ("what a test prints", "what a test prints"),
        ] {
            assert!(result_in(line, Path::new("game")).is_none(), "{line}");
            assert_eq!(shown(line), text);
        }
    }
}
