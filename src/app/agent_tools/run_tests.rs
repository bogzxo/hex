//! `run_tests`: the tests of every language that the Test Explorer knows, run by it, so that the person sees them there.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

use horizon_agent::answer::{Lines, short};
use horizon_agent::place::real;
use horizon_agent::{Cancel, Folders, Project as _, code};
use serde::Deserialize;
use serde_json::{Value, json};

use super::desk::Desk;
use crate::bridge::Severity;
use crate::testing::{CaseResult, Order, RunDone, RunRequest, TestCase, TestOutcome, TestProject, format_duration};
use crate::tools::problems::read_build_problems;

/// How long looking for tests may take.
const TO_FIND: Duration = Duration::from_secs(120);
/// Windows takes 32,767 letters in one command. With more names than fit, the whole project runs.
const MOST_NAMES: usize = 20_000;
const MOST_FAILED: usize = 20;
/// From here on the slowest test is named.
const SLOW: Duration = Duration::from_secs(5);
const MOST_LISTED: usize = 200;
/// The most characters of the chapter that shows how a test is written.
const MOST_ABOUT_TESTS: usize = 4_000;

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Asked {
    path: Option<String>,
    name: Option<String>,
    only_failed: bool,
    list: bool,
}

/// The name of a project without its language, which some have behind it for the Test Explorer.
fn plain_name(project: &TestProject) -> &str {
    let name = project.name.strip_suffix(')').and_then(|name| name.strip_suffix(project.kind.label())).and_then(|name| name.strip_suffix(" ("));
    name.unwrap_or(&project.name)
}

/// The tests of one project that are asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Chosen {
    project: TestProject,
    /// All of its tests are.
    whole: bool,
}

impl Chosen {
    fn request(&self) -> RunRequest {
        let tests = &self.project.tests;
        let letters: usize = tests.iter().map(|test| test.full_name.len() + 3).sum();
        let names = (!self.whole && letters <= MOST_NAMES).then(|| tests.iter().map(|test| test.full_name.clone()).collect());
        let what = match tests.as_slice() {
            [one] if !self.whole => one.name.clone(),
            _ if names.is_none() => format!("All tests in {}", plain_name(&self.project)),
            _ => format!("{} tests of {}", tests.len(), plain_name(&self.project)),
        };
        RunRequest { project: self.project.id.clone(), names, what, debug: false }
    }
}

/// The tests in a file or folder with a part of a name, among those that failed when `failed` says which these are.
fn choose(projects: Vec<TestProject>, path: Option<&Path>, name: Option<&str>, failed: Option<&[RunRequest]>) -> Vec<Chosen> {
    // A name is known with the folder that the tests run in, a path of the disk may be written in more than one way.
    let mut places: HashMap<PathBuf, bool> = HashMap::new();
    let mut is_below = |file: &Path, path: &Path| match places.get(file) {
        Some(known) => *known,
        None => {
            let below = real(file).is_some_and(|file| file.starts_with(path));
            places.insert(file.to_path_buf(), below);
            below
        }
    };
    let name = name.map(str::to_lowercase);
    let mut all = Vec::new();
    for mut project in projects {
        let has_all = path.is_none_or(|path| is_below(&project.root, path));
        let failed: Option<HashSet<&str>> = failed.map(|failed| {
            let of = failed.iter().filter(|request| request.project == project.id);
            of.flat_map(|request| request.names.iter().flatten()).map(String::as_str).collect()
        });
        let before = project.tests.len();
        project.tests.retain(|test| {
            let is_there = has_all || path.is_some_and(|path| test.file.as_deref().is_some_and(|file| is_below(file, path)));
            is_there
                && name.as_deref().is_none_or(|name| test.full_name.to_lowercase().contains(name))
                && failed.as_ref().is_none_or(|failed| failed.contains(test.full_name.as_str()))
        });
        if !project.tests.is_empty() {
            let whole = has_all && project.tests.len() == before && failed.is_none();
            all.push(Chosen { project, whole });
        }
    }
    all
}

fn place_of(test: &TestCase, folders: &Folders) -> String {
    match &test.file {
        Some(file) if test.line > 0 => format!(" ({}:{})", folders.show(file), test.line),
        Some(file) => format!(" ({})", folders.show(file)),
        None => String::new(),
    }
}

/// What is said where no test is. Whoever asks wants to write one, so an answer for HIDL has the chapter of the guide that shows how,
/// in a game the one whose test plays.
fn none_yet(project: &Path) -> String {
    let mut words = "There are no tests in this project yet that Hex knows how to run.".to_owned();
    if !project.join("project.hor").is_file() {
        return words;
    }
    let (chapter, more) = if crate::engine::asked::scenes(project).is_empty() { ("Tests", "Tests with parameters") } else { ("A test that plays", "Tests in a scene") };
    if let Ok(found) = super::docs::docs(json!({ "name": chapter })) {
        words.push_str(&format!("\n\n{}\n\ndocs has more of it in \"{chapter}\" and \"{more}\".", beginning(&found)));
    }
    words
}

/// The first paragraphs of a chapter, with every piece of code whole.
fn beginning(chapter: &str) -> &str {
    let mut end = 0;
    for (at, _) in chapter.match_indices("\n\n").chain([(chapter.len(), "")]) {
        if at > MOST_ABOUT_TESTS && end > 0 {
            break;
        }
        if chapter[..at].matches("```").count() % 2 == 0 {
            end = at;
        }
    }
    chapter[..end].trim_end()
}

fn listed(chosen: &[Chosen], folders: &Folders) -> String {
    let mut lines = Lines::new(MOST_LISTED);
    for one in chosen {
        lines.note(&format!("{} ({}): {}", plain_name(&one.project), one.project.kind.label(), one.project.tests.len()));
        for test in &one.project.tests {
            lines.push(&format!("  {}{}", test.full_name, place_of(test, folders)));
        }
    }
    lines.finish("Give path or a part of a name.")
}

/// Some lines of a text, set in, the first or the last ones.
fn part_of(text: &str, most: usize, last: bool, lines: &mut Lines) {
    let all: Vec<&str> = text.lines().filter(|line| !line.trim().is_empty()).collect();
    let left = all.len().saturating_sub(most);
    let part = if last { &all[left..] } else { &all[..all.len() - left] };
    if left > 0 && last {
        lines.note(&format!("    ({left} lines before)"));
    }
    for line in part {
        lines.note(&format!("    {}", short(line, 400)));
    }
    if left > 0 && !last {
        lines.note(&format!("    ({left} more lines)"));
    }
}

/// How a run went: the numbers, and the failed tests with all that is known of them.
fn told(project: &TestProject, done: &RunDone, folders: &Folders) -> String {
    let count = |outcome| done.results.iter().filter(|(_, case)| case.result.outcome == outcome).count();
    let (passed, failed, skipped) = (count(TestOutcome::Passed), count(TestOutcome::Failed), count(TestOutcome::Skipped));
    let mut lines = Lines::new(MOST_FAILED);
    let name = if done.what.is_empty() { plain_name(project) } else { &done.what };
    let skipped = if skipped > 0 { format!(", {skipped} skipped") } else { String::new() };
    lines.note(&format!("{name} ({}): {passed} passed, {failed} failed{skipped}, after {}.", project.kind.label(), format_duration(done.took)));
    for (test, case) in done.results.iter().filter(|(_, case)| case.result.outcome == TestOutcome::Failed) {
        let took = case.result.duration.map(|took| format!(", after {}", format_duration(took))).unwrap_or_default();
        if !lines.push(&format!("FAILED {}{}{took}", case.name, place_of(test, folders))) {
            continue;
        }
        part_of(&case.result.message, 30, false, &mut lines);
        let own = case.result.frames.iter().filter(|frame| frame.file.as_deref().is_some_and(|file| folders.contain(file)));
        for frame in own.take(6) {
            let file = frame.file.as_deref().map(|file| folders.show(file)).unwrap_or_default();
            lines.note(&format!("    at {file}:{}", frame.line));
        }
        if !case.result.printed.trim().is_empty() {
            lines.note("  It printed:");
            part_of(&case.result.printed, 40, true, &mut lines);
        }
    }
    let has_seed = |(_, case): &(TestCase, CaseResult)| case.result.outcome == TestOutcome::Failed && case.result.seed.is_some();
    if done.results.iter().any(has_seed) {
        lines.note("It ran for values that are made up. only_failed runs it with the same ones again.");
    }
    // Whoever waits for a test wants to know which one it was.
    let timed = done.results.iter().filter_map(|(_, case)| Some((case.result.duration?, &case.name)));
    if let Some((took, slowest)) = timed.max().filter(|(took, _)| *took > SLOW && done.results.len() > 1) {
        lines.note(&format!("{slowest} took the longest, {}.", format_duration(took)));
    }
    if let Some(why) = &done.why {
        lines.note(why);
    } else if failed == 0 && (done.exit != Some(0) || done.results.is_empty()) {
        lines.note(match done.results.is_empty() {
            true if done.exit == Some(0) => "No test ran.",
            true => "Nothing ran, the build or the command failed.",
            false => "All that ran went well, but the command failed.",
        });
        let text = done.output.join("\n");
        let problems = read_build_problems(&text, done.exit.unwrap_or(-1), Some(&project.manifest), Some(&project.root));
        let mut errors: Vec<String> = problems
            .iter()
            .filter(|it| it.severity == Severity::Error)
            .map(|it| format!("  {}:{}: {}", folders.show(&it.path), it.line + 1, short(&it.message.replace('\n', " "), 400)))
            .collect();
        errors.dedup();
        for error in &errors {
            lines.push(error);
        }
        lines.note("The end of the output:");
        part_of(&text, 40, true, &mut lines);
    }
    lines.finish("Repair these first, then run with only_failed.")
}

impl Desk {
    pub(super) fn run_tests(&self, asked: Value, cancel: &Cancel) -> Result<String, String> {
        let asked: Asked = code::arguments(asked)?;
        let folders = self.folders();
        let path = asked.path.as_deref().map(|path| folders.resolve(path)).transpose()?;
        let name = asked.name.as_deref().map(str::trim).filter(|name| !name.is_empty());
        let (projects, failed) = self.tests_on_disk(cancel)?;
        let there_are = projects.iter().any(|project| !project.tests.is_empty());
        let chosen = choose(projects, path.as_deref(), name, asked.only_failed.then_some(failed.as_slice()));
        if chosen.is_empty() {
            return Err(match (there_are, asked.only_failed) {
                (false, _) => return Ok(none_yet(folders.main())),
                (true, true) => return Ok("No test of these failed when it ran last.".to_owned()),
                (true, false) => "No test is there with that path or name. A file has only the tests that stand in it, so give a folder, or use list.".to_owned(),
            });
        }
        if asked.list {
            return Ok(listed(&chosen, &folders));
        }
        let mut runs = Vec::new();
        for one in chosen {
            let (send, done) = mpsc::channel();
            let order = Order { stop: cancel.flag(), done: send };
            let request = one.request();
            self.host.in_window(move |hex| hex.testing_controller().run_for(request, order))?;
            runs.push((one.project, done));
        }
        let mut all = Vec::new();
        for (project, done) in runs {
            let done = loop {
                match done.recv_timeout(Duration::from_millis(200)) {
                    Ok(done) => break done,
                    // A window that nobody looks at has no frames, and the run is followed in them.
                    Err(RecvTimeoutError::Timeout) => self.host.wake(),
                    Err(RecvTimeoutError::Disconnected) => return Err("The tests were stopped.".to_owned()),
                }
            };
            all.push(told(&project, &done, &folders));
        }
        Ok(self.with_unsaved(all))
    }

    /// The tests as they are on the disk now, and which failed last time.
    pub(super) fn tests_on_disk(&self, cancel: &Cancel) -> Result<(Vec<TestProject>, Vec<RunRequest>), String> {
        self.host.in_window(|hex| hex.testing_look_again())?;
        let end = Instant::now() + TO_FIND;
        loop {
            let found = self.host.in_window(|hex| {
                let tests = hex.testing_controller();
                tests.is_settled().then(|| (tests.projects().to_vec(), tests.failed()))
            })?;
            if let Some(found) = found {
                return Ok(found);
            }
            if cancel.is_stopped() {
                return Err("Stopped".to_owned());
            }
            if Instant::now() > end {
                return Err("Looking for the tests takes too long. Is something very large in the folder?".to_owned());
            }
            std::thread::sleep(Duration::from_millis(60));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{StackFrame, TestKind, TestResult};

    fn project(root: &Path, id: &str, tests: &[(&str, &str)]) -> TestProject {
        let folder = root.join(id);
        let test = |(file, name): &(&str, &str)| {
            let path = folder.join(file);
            std::fs::create_dir_all(path.parent().expect("a parent")).expect("a folder");
            std::fs::write(&path, "").expect("written");
            TestCase { full_name: (*name).to_owned(), suite: String::new(), name: (*name).to_owned(), scene: None, file: Some(path), line: 3 }
        };
        let tests = tests.iter().map(test).collect();
        TestProject { id: id.to_owned(), name: id.to_owned(), kind: TestKind::Rust, manifest: folder.join("Cargo.toml"), root: folder, tests }
    }

    #[test]
    fn tests_are_chosen_by_place_by_name_and_by_how_they_went() {
        let root = tempfile::tempdir().expect("a folder");
        let root = real(root.path()).expect("it is there");
        let all = vec![project(&root, "shop", &[("src/cart.rs", "cart::adds"), ("src/till.rs", "till::adds")]), project(&root, "game", &[("a.rs", "doors")])];
        let names = |chosen: &[Chosen]| -> Vec<String> {
            chosen.iter().flat_map(|one| one.project.tests.iter().map(|test| test.full_name.clone())).collect()
        };
        let whole = choose(all.clone(), None, None, None);
        assert!(whole.iter().all(|one| one.whole && one.request().names.is_none()));
        assert_eq!(whole.len(), 2);
        assert_eq!(names(&choose(all.clone(), Some(&root.join("shop/src/till.rs")), None, None)), ["till::adds"]);
        let shop = choose(all.clone(), Some(&root.join("shop")), None, None);
        assert!(shop.len() == 1 && shop[0].whole);
        let named = choose(all.clone(), None, Some("ADDS"), None);
        // Both tests of the project have it, so it runs as a whole.
        assert!(named.len() == 1 && named[0].whole);
        let failed = [RunRequest { project: "shop".to_owned(), names: Some(vec!["cart::adds".to_owned()]), what: String::new(), debug: false }];
        let again = choose(all, None, None, Some(&failed));
        assert_eq!(names(&again), ["cart::adds"]);
        assert_eq!(again[0].request().names, Some(vec!["cart::adds".to_owned()]));
    }

    #[test]
    fn who_finds_no_tests_reads_how_one_is_written() {
        let here = tempfile::tempdir().expect("a folder");
        assert_eq!(none_yet(here.path()).lines().count(), 1);
        std::fs::write(here.path().join("project.hor"), "project {}").expect("written");
        let words = none_yet(here.path());
        assert!(words.contains("assert ") && !words.contains("input.press(") && words.len() < 5_000, "{} characters: {words}", words.len());
        assert_eq!(words.matches("```").count() % 2, 0, "{words}");
        std::fs::write(here.path().join("main.scene.hor"), "scene 2d").expect("written");
        let words = none_yet(here.path());
        assert!(words.contains("@scene(") && words.contains("input.press(") && words.len() < 4_000, "{} characters: {words}", words.len());
    }

    #[test]
    fn an_answer_has_the_failed_ones_with_what_is_known() {
        let root = tempfile::tempdir().expect("a folder");
        let root = real(root.path()).expect("it is there");
        let shop = project(&root, "shop", &[("src/cart.rs", "cart::adds"), ("src/till.rs", "till::adds")]);
        let folders = Folders::new([root.clone()]);
        let case = |at: usize, outcome| {
            let test = shop.tests[at].clone();
            let mut result = TestResult::new(outcome);
            if outcome == TestOutcome::Failed {
                result.message = "left: 3\nright: 2".to_owned();
                result.printed = "the cart has 3".to_owned();
                result.duration = Some(Duration::from_secs(9));
                result.frames = vec![StackFrame { text: String::new(), file: test.file.clone(), line: 12 }];
            }
            (test.clone(), CaseResult { name: test.full_name, result })
        };
        let mut done = RunDone { results: vec![case(0, TestOutcome::Failed), case(1, TestOutcome::Passed)], exit: Some(101), took: Duration::from_millis(1500), ..RunDone::default() };
        let said = told(&shop, &done, &folders);
        assert!(said.starts_with("shop (Rust): 1 passed, 1 failed, after 1.5 s."), "{said}");
        for part in ["FAILED cart::adds (shop/src/cart.rs:3), after 9.0 s", "cart::adds took the longest, 9.0 s.", "left: 3", "at shop/src/cart.rs:12", "the cart has 3"] {
            assert!(said.contains(part), "{part} in {said}");
        }
        assert!(!said.contains("till::adds") && !said.contains("only_failed"), "{said}");
        done.results[0].1.result.seed = Some(4711);
        assert!(told(&shop, &done, &folders).contains("only_failed runs it with the same ones again"));

        done.results.clear();
        done.output = vec!["error[E0308]: mismatched types".to_owned(), "  --> src/cart.rs:7:5".to_owned()];
        let said = told(&shop, &done, &folders);
        assert!(said.contains("Nothing ran") && said.contains("mismatched types"), "{said}");
    }
}
