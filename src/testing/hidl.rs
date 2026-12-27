//! The tests of HIDL scripts, `test "the door opens" { … }`, whose sentence is their name. `hidl test` says in a line of JSON how each
//! of them went.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;

use super::model::{StackFrame, TestCase, TestOutcome, TestProject, TestResult};
use super::runners::{ParsedResult, PlannedCommand, hidl_program};
use hidl_compiler::tests::SceneTest;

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
    /// For how many values a test with parameters ran.
    cases: Option<u64>,
    /// What makes up the same values again.
    seed: Option<u64>,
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

/// The tests that failed with values that were made up, by their full names, and what made these up.
pub type Seeds = BTreeMap<String, u64>;

/// The name a test has in Hex, which no other one of the project has.
fn full_name(file: &str, test: &str) -> String {
    format!("{}::{test}", file.trim_start_matches("./"))
}

/// The tests of a script. `path` says where it is in the project.
pub fn tests_in(source: &str, file: &Path, path: &str) -> Vec<TestCase> {
    // Most scripts have none, and reading one with the parser takes longer than looking for a word.
    if !source.contains("test") {
        return Vec::new();
    }
    let ast = hidl_syntax::parse(source, Default::default()).ast;
    let mut line = 1;
    let mut from = 0;
    let tests = ast.top().filter_map(|id| {
        let of_scene = ast.scene_test(id);
        let name = ast.test_name(of_scene.unwrap_or(id))?;
        // The annotations stand in front of the word `test`, in a line of their own as a rule.
        let node = &ast.nodes[of_scene.unwrap_or(id)];
        let begins = node.operator.unwrap_or(node.span).start;
        Some((name, begins, of_scene.and_then(|_| SceneTest::of(&ast, id).ok())))
    });
    let mut found = Vec::new();
    for (name, begins, scene) in tests {
        if begins < from {
            (line, from) = (1, 0);
        }
        line += source[from..begins].matches('\n').count();
        from = begins;
        found.push(TestCase {
            full_name: full_name(path, name),
            suite: path.to_owned(),
            name: name.to_owned(),
            scene: scene.map(|scene| format!("scenes.{}", scene.scene)),
            file: Some(file.to_path_buf()),
            line,
        });
    }
    found
}

/// What runs these tests, or all of them. The tests of one script are one command if all of them are asked for, and none of them has
/// a seed among the `seeds`, by which it gets the same values again.
pub fn commands(project: &TestProject, names: Option<&[String]>, seeds: &Seeds) -> Vec<PlannedCommand> {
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
        let seed = |test: &String| seeds.get(&full_name(file, test)).map(u64::to_string);
        if all.get(file).is_some_and(|all| all.iter().all(|test| tests.contains(test))) && tests.iter().all(|test| seed(test).is_none()) {
            out.push(command(&[file]));
        } else {
            out.extend(tests.iter().map(|test| match seed(test) {
                Some(seed) => command(&["--only", test, "--seed", &seed, file]),
                None => command(&["--only", test, file]),
            }));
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
    (result.cases, result.seed) = (ended.cases, ended.seed);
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
        let cases = ended.cases.map_or_else(String::new, |cases| format!(", {cases} cases"));
        let word = match ended.result.as_str() {
            "passed" => return format!("ok {test}{cases}"),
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

    const SOURCE: &str = "func helper(): bool => true;\ntest \"it helps\" { assert helper(); }\n\n@scene(scenes.Level, limit: 90s)\n// The door is left of the hero.\ntest \"the door opens\" {\n    assert true;\n}\n";

    fn project(root: &Path) -> TestProject {
        let mut tests = tests_in(SOURCE, &root.join("scripts/Doors.hor"), "scripts/Doors.hor");
        tests.extend(tests_in("test \"a: b\" { assert true; }", &root.join("A.hor"), "A.hor"));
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
    fn each_sentence_is_a_test_and_knows_its_scene() {
        let project = project(Path::new("game"));
        let found: Vec<_> = project.tests.iter().map(|test| (test.full_name.as_str(), test.scene.as_deref(), test.line)).collect();
        let doors = [("scripts/Doors.hor::it helps", None, 2), ("scripts/Doors.hor::the door opens", Some("scenes.Level"), 6)];
        assert_eq!(found, [doors[0], doors[1], ("A.hor::a: b", None, 1)]);
        assert!(tests_in("func test_door(): bool => true;\n// test \"no\" { }\n", Path::new("A.hor"), "A.hor").is_empty());
    }

    #[test]
    fn a_scene_may_stand_in_the_line_of_the_test() {
        let source = "@scene(scenes.Level) test \"door\" {\n    assert true;\n}\n@scene(scenes.Cave, limit: 9s) test \"cave\" { assert true; }\ntest \"plain\" (at: int in 0 to 9) { assert at < 10; }\nfunc help(): bool => true;\n";
        let tests = tests_in(source, Path::new("A.hor"), "A.hor");
        let found: Vec<_> = tests.iter().map(|test| (test.name.as_str(), test.scene.as_deref(), test.line)).collect();
        let (door, cave) = (("door", Some("scenes.Level"), 1), ("cave", Some("scenes.Cave"), 4));
        assert_eq!(found, [door, cave, ("plain", None, 5)]);
    }

    #[test]
    fn a_run_asks_for_no_more_than_it_has_to() {
        let project = project(Path::new("no such folder"));
        let asked_with = |names: Option<&[&str]>, seeds: &Seeds| {
            let names: Option<Vec<String>> = names.map(|names| names.iter().map(|&name| name.to_owned()).collect());
            let commands = commands(&project, names.as_deref(), seeds);
            commands.iter().map(|command| command.args[3..].join(" ")).collect::<Vec<_>>()
        };
        let asked = |names| asked_with(names, &Seeds::new());
        assert_eq!(asked(None), ["A.hor", "scripts/Doors.hor"]);
        assert_eq!(asked(Some(&["scripts/Doors.hor::the door opens"])), ["--only the door opens scripts/Doors.hor"]);
        let both = ["scripts/Doors.hor::the door opens", "A.hor::a: b", "scripts/Doors.hor::it helps"];
        assert_eq!(asked(Some(&both)), ["A.hor", "scripts/Doors.hor"]);
        let seeds = Seeds::from([("A.hor::a: b".to_owned(), 4711)]);
        assert_eq!(asked_with(Some(&["A.hor::a: b"]), &seeds), ["--only a: b --seed 4711 A.hor"], "it gets the same values again");
    }

    #[test]
    fn a_line_of_json_says_how_a_test_went() {
        let failed = r#"{"at":{"file":"scripts/Door.hor","line":9},"file":"scripts/Doors.hor","kept":null,"line":6,"ms":38,"reason":"coins is 0, not 1","result":"failed","scene":"scenes/Level.scene.hor","cases":200,"seed":4711,"test":"the door opens","ticks":120}"#;
        let read = result_in(failed, Path::new("game")).expect("a result");
        assert_eq!((read.name.as_str(), read.result.outcome, read.result.printed.as_str()), ("scripts/Doors.hor::the door opens", TestOutcome::Failed, ""));
        let prints = result_in(&failed.replace("\"kept\":null", r#""printed":"coins 0\ncoins 0\n""#), Path::new("game")).expect("a result");
        assert_eq!(prints.result.printed, "coins 0\ncoins 0\n");
        assert_eq!((read.result.message.as_str(), read.result.duration), ("coins is 0, not 1", Some(Duration::from_millis(38))));
        assert_eq!((read.result.ticks, read.result.cases, read.result.seed), (Some(120), Some(200), Some(4711)));
        assert_eq!((read.result.frames[0].file.as_deref(), read.result.frames[0].line), (Some(Path::new("game/scripts/Door.hor")), 9));
        assert_eq!(shown(failed), "FAIL scripts/Doors.hor the door opens in scenes/Level.scene.hor: coins is 0, not 1 (scripts/Door.hor:9)");

        let passed = r#"{"at":null,"file":"A.hor","kept":null,"line":1,"ms":null,"reason":null,"result":"passed","cases":64,"seed":null,"scene":null,"test":"a: b","ticks":null}"#;
        let read = result_in(passed, Path::new("game")).expect("a result");
        assert_eq!((read.result.outcome, read.result.message.as_str(), read.result.frames.len()), (TestOutcome::Passed, "", 0));
        assert_eq!(shown(passed), "ok A.hor a: b, 64 cases");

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
