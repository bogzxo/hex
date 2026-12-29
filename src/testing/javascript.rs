//! Tests of JavaScript and TypeScript: vitest, jest, mocha and the one that Node brings along. Each runs with the program
//! that the project has installed, and leaves its results in a file.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

use horizon_tooling::LaunchOptions;
use horizon_tooling::dap_session::NODE;
use regex::Regex;
use serde_json::Value;

use super::model::{StackFrame, TestCase, TestKind, TestOutcome, TestProject, TestResult};
use super::runners::{ParsedResult, PlannedCommand, Report, extract_frames};
use crate::tools::stacks::TestsWith;
use crate::tools::{node, stacks};

const ENDINGS: [&str; 8] = ["ts", "tsx", "js", "jsx", "mjs", "cjs", "mts", "cts"];
/// Between the group and the test, as vitest writes it.
const IN: &str = " > ";

/// What runs the tests of a package.
#[derive(Debug, Clone, Copy)]
enum Runner {
    /// The one that a stack has for it.
    Stack(&'static TestsWith),
    Vitest,
    Jest,
    Mocha,
    Node,
}

const INSTALLED: [(Runner, &str); 3] = [(Runner::Vitest, "vitest"), (Runner::Jest, "jest"), (Runner::Mocha, "mocha")];

/// Whether a file of this name holds tests, by what the four agree on.
#[must_use]
pub fn may_have_tests(path: &Path) -> bool {
    let name = path.file_name().map(|name| name.to_string_lossy().to_lowercase()).unwrap_or_default();
    let Some((stem, ending)) = name.rsplit_once('.') else { return false };
    let folder = path.parent().and_then(Path::file_name).map(|name| name.to_string_lossy().to_lowercase()).unwrap_or_default();
    ENDINGS.contains(&ending)
        && !stem.ends_with(".d")
        && ([".test", ".spec", "-test", "_test"].iter().any(|word| stem.ends_with(word)) || ["__tests__", "test"].contains(&folder.as_str()))
}

/// A package with tests, one for each `package.json` that has some below it.
#[must_use]
pub fn projects(workspace: &Path, files: &[PathBuf], read: impl Fn(&Path) -> Option<String>) -> Vec<TestProject> {
    let mut by_folder: BTreeMap<PathBuf, Vec<TestCase>> = BTreeMap::new();
    for file in files {
        let mut above = file.ancestors().skip(1).take_while(|folder| folder.starts_with(workspace));
        let root = above.find(|folder| folder.join("package.json").is_file()).unwrap_or(workspace);
        let Some(source) = read(file) else { continue };
        by_folder.entry(root.to_path_buf()).or_default().extend(tests_in(&source, file, root));
    }
    let project = |(root, tests): (PathBuf, Vec<TestCase>)| {
        let named = node::package(&root).and_then(|about| Some(about.get("name")?.as_str()?.to_owned()));
        let folder = root.file_name().map_or_else(|| "tests".to_owned(), |name| name.to_string_lossy().into_owned());
        TestProject {
            id: format!("{}#javascript", root.to_string_lossy().replace('\\', "/")),
            name: named.unwrap_or(folder),
            kind: TestKind::JavaScript,
            manifest: root.join("package.json"),
            root,
            tests,
        }
    };
    by_folder.into_iter().map(project).collect()
}

/// `describe("cart", …` and `it.each([…])("doubles %i", …`, with how far it is moved to the right.
static CALL: LazyLock<Regex> = LazyLock::new(|| {
    let title = r#"(?:'(?P<a>(?:[^'\\\n]|\\.)*)'|"(?P<b>(?:[^"\\\n]|\\.)*)"|`(?P<c>(?:[^`\\]|\\.)*)`)"#;
    let form = format!(
        r"(?m)^(?P<indent>[ \t]*)(?:await\s+)?(?P<what>describe|suite|context|it|test|specify)(?P<how>(?:\.\w+)*?)(?:\.(?:each|for)\s*(?:\([^;]*?\)|`[^`]*`))?\s*\(\s*{title}\s*,"
    );
    Regex::new(&form).expect("a pattern of a test")
});

/// The tests of a file. What is in a group stands further to the right than the group, as every formatter writes it.
#[must_use]
pub fn tests_in(source: &str, file: &Path, root: &Path) -> Vec<TestCase> {
    let shown = file.strip_prefix(root).unwrap_or(file).to_string_lossy().replace('\\', "/");
    let mut groups: Vec<(usize, String)> = Vec::new();
    let mut found = Vec::new();
    for call in CALL.captures_iter(source) {
        let title = ["a", "b", "c"].iter().find_map(|name| call.name(name)).map(|title| title.as_str().replace("\\'", "'").replace("\\\"", "\"")).unwrap_or_default();
        let indent = call["indent"].len();
        groups.retain(|(other, _)| *other < indent);
        if matches!(&call["what"], "describe" | "suite" | "context") {
            groups.push((indent, title));
            continue;
        }
        let name = groups.iter().map(|(_, title)| title.as_str()).chain([title.as_str()]).collect::<Vec<_>>().join(IN);
        let at = call.name("what").map_or(0, |what| what.start());
        found.push(TestCase {
            full_name: format!("{shown}::{name}"),
            suite: shown.clone(),
            name,
            scene: None,
            file: Some(file.to_path_buf()),
            line: source[..at].matches('\n').count() + 1,
        });
    }
    found
}

/// What a title with places for values stands for, `doubles %i` for `doubles 2`.
fn as_pattern(title: &str) -> String {
    static VALUE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"%[sdifjoOp#$%]|\$\{[^}]*\}|\$[A-Za-z_][\w.]*").expect("a pattern of a value"));
    let mut out = String::new();
    let mut from = 0;
    for value in VALUE.find_iter(title) {
        out.push_str(&regex::escape(&title[from..value.start()]));
        out.push_str(".*");
        from = value.end();
    }
    out.push_str(&regex::escape(&title[from..]));
    out
}

/// The test of the source that a reported one is a case of.
#[must_use]
pub fn case_of<'a>(reported: &str, tests: &'a [TestCase]) -> Option<&'a TestCase> {
    let (file, name) = reported.split_once("::")?;
    tests.iter().filter(|test| test.suite == file && test.name.contains(['%', '$'])).find(|test| {
        Regex::new(&format!("^{}$", as_pattern(&test.name))).is_ok_and(|pattern| pattern.is_match(name))
    })
}

/// A pattern that finds these tests and no others. vitest joined the groups with a space before its version 5 and with
/// `>` since then, and the others use a space.
fn only(names: &BTreeSet<&str>) -> String {
    let one = |name: &&str| name.split(IN).map(as_pattern).collect::<Vec<_>>().join(" (?:> )?");
    format!("^(?:{})$", names.iter().map(one).collect::<Vec<_>>().join("|"))
}

/// The command for these tests, or for all.
pub fn commands(project: &TestProject, names: Option<&[String]>, reports: &Path) -> Result<Vec<PlannedCommand>, String> {
    let root = project.root.as_path();
    let runner = runner_of(root, project)?;
    let report = reports.join(format!("javascript-{}-{}.out", std::process::id(), unique()));
    let out = report.to_string_lossy().into_owned();
    let mut files = BTreeSet::new();
    let mut wanted = BTreeSet::new();
    for (file, name) in names.unwrap_or_default().iter().filter_map(|name| name.split_once("::")) {
        files.insert(file.to_owned());
        wanted.insert(name);
    }
    let pattern = (!wanted.is_empty()).then(|| only(&wanted));
    let installed = |package: &str| node::program(root, package).map(|path| path.to_string_lossy().into_owned()).unwrap_or_default();
    let words = |all: &[&str]| all.iter().map(|&word| word.to_owned()).collect::<Vec<_>>();
    let (args, report) = match runner {
        Runner::Stack(with) => {
            let mut args = vec![installed(&with.package)];
            args.extend(with.arguments.iter().chain(&with.report).map(|word| word.replace("{report}", &out)));
            args.extend(pattern.map(|pattern| with.only.replace("{pattern}", &pattern)));
            (args, Report::Jest(report))
        }
        Runner::Vitest => {
            let mut args = vec![installed("vitest")];
            args.extend(words(&["run", "--reporter=default", "--reporter=json", &format!("--outputFile.json={out}")]));
            args.extend(pattern.map(|pattern| ["-t".to_owned(), pattern]).into_iter().flatten());
            args.extend(files);
            (args, Report::Jest(report))
        }
        Runner::Jest => {
            let mut args = vec![installed("jest")];
            args.extend(words(&["--ci", "--json", &format!("--outputFile={out}"), "--testLocationInResults"]));
            args.extend(pattern.map(|pattern| ["-t".to_owned(), pattern]).into_iter().flatten());
            if !files.is_empty() {
                args.push("--runTestsByPath".to_owned());
                args.extend(files);
            }
            (args, Report::Jest(report))
        }
        Runner::Mocha => {
            let mut args = vec![installed("mocha")];
            args.extend(words(&["--reporter", "json", "--reporter-option", &format!("output={out}")]));
            args.extend(pattern.map(|pattern| ["--grep".to_owned(), pattern]).into_iter().flatten());
            args.extend(files);
            (args, Report::Mocha(report))
        }
        Runner::Node => {
            let mut args = words(&["--test", "--test-reporter=spec", "--test-reporter-destination=stdout", "--test-reporter=junit", &format!("--test-reporter-destination={out}")]);
            args.extend(pattern.map(|pattern| format!("--test-name-pattern={pattern}")));
            args.extend(files);
            (args, Report::Junit(report))
        }
    };
    Ok(vec![PlannedCommand::new("node", args, root).with_report(report)])
}

/// What a debugger runs for one test. The runner stays in one process where it can, and waits for a test that stands still.
pub fn debugged(project: &TestProject, test: &TestCase) -> Result<LaunchOptions, String> {
    let root = project.root.as_path();
    let runner = runner_of(root, project)?;
    let (file, name) = test.full_name.split_once("::").ok_or("The file of the test is unknown.")?;
    let pattern = only(&BTreeSet::from([name]));
    let words = |all: &[&str]| all.iter().map(|&word| word.to_owned()).collect::<Vec<_>>();
    let program = |package: &str| node::program(root, package).ok_or_else(|| format!("{package} is not installed."));
    let folder = root.to_string_lossy();
    let mut options = match runner {
        Runner::Stack(with) => {
            let mut options = LaunchOptions::new(program(&with.package)?.to_string_lossy(), folder);
            options.arguments = with.arguments.iter().cloned().chain([with.only.replace("{pattern}", &pattern)]).collect();
            options
        }
        Runner::Vitest => {
            let mut options = LaunchOptions::new(program("vitest")?.to_string_lossy(), folder);
            options.arguments = words(&["run", "--no-file-parallelism", "--test-timeout=0", "--hook-timeout=0", "-t", &pattern, file]);
            options
        }
        Runner::Jest => {
            let mut options = LaunchOptions::new(program("jest")?.to_string_lossy(), folder);
            options.arguments = words(&["--runInBand", "--testTimeout=86400000", "-t", &pattern, "--runTestsByPath", file]);
            options
        }
        Runner::Mocha => {
            let mut options = LaunchOptions::new(program("mocha")?.to_string_lossy(), folder);
            options.arguments = words(&["--timeout", "0", "--no-parallel", "--grep", &pattern, file]);
            options
        }
        // Node runs the tests of a file that is started like any other, in the same process.
        Runner::Node => {
            let mut options = LaunchOptions::new(root.join(file).to_string_lossy(), folder);
            options.more.push(("runtimeArgs".to_owned(), vec![format!("--test-name-pattern={pattern}")].into()));
            options
        }
    };
    options.kind = NODE.to_owned();
    Ok(options)
}

fn unique() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

fn runner_of(root: &Path, project: &TestProject) -> Result<Runner, String> {
    if let Some(with) = stacks::tests_with(root).filter(|with| node::program(root, &with.package).is_some()) {
        return Ok(Runner::Stack(with));
    }
    if let Some((runner, _)) = INSTALLED.iter().find(|(_, package)| node::program(root, package).is_some()) {
        return Ok(*runner);
    }
    let about = node::package(root).unwrap_or_default();
    let names = |package: &str| ["devDependencies", "dependencies"].iter().any(|kind| about.get(kind).and_then(|all| all.get(package)).is_some());
    if let Some((_, package)) = INSTALLED.iter().find(|(_, package)| names(package)) {
        return Err(format!("{package} is not installed in {}. Run `{} install` there first.", project.name, node::manager(root)));
    }
    Ok(Runner::Node)
}

fn shown_file(file: &str, root: &Path) -> String {
    let file = Path::new(file);
    // Drives and folders are written with other capitals now and then.
    let (path, root) = (file.to_string_lossy().replace('\\', "/"), root.to_string_lossy().replace('\\', "/"));
    let root = root.trim_end_matches('/');
    match path.get(..root.len()) {
        Some(front) if front.eq_ignore_ascii_case(root) => path[root.len()..].trim_start_matches('/').to_owned(),
        _ => path,
    }
}

/// The stack of a failure without what belongs to Node and the runner.
#[must_use]
pub fn frames(text: &str, root: &Path) -> Vec<StackFrame> {
    let own = |line: &&str| line.trim_start().starts_with("at ") && !["node_modules", "node:", "(<anonymous>)"].iter().any(|word| line.contains(word));
    let kept: Vec<&str> = text.lines().filter(own).collect();
    extract_frames(&kept.join("\n"), root)
}

fn without_stack(message: &str) -> String {
    message.lines().take_while(|line| !line.trim_start().starts_with("at ")).collect::<Vec<_>>().join("\n").trim().to_owned()
}

/// What jest writes with `--json`, and vitest in the same form. Tests that weren't asked for are left out: both say that
/// they skipped them.
#[must_use]
pub fn read_jest(text: &str, root: &Path) -> Vec<ParsedResult> {
    let Ok(all) = serde_json::from_str::<Value>(text) else { return Vec::new() };
    let mut results = Vec::new();
    for file in all["testResults"].as_array().into_iter().flatten() {
        let name = shown_file(file["name"].as_str().unwrap_or_default(), root);
        let tests = file["assertionResults"].as_array().map(Vec::as_slice).unwrap_or_default();
        // A file that can't be loaded has no tests, only a message.
        let message = file["message"].as_str().unwrap_or_default().trim();
        if tests.is_empty() && !message.is_empty() {
            let mut result = TestResult::new(TestOutcome::Failed);
            result.message = without_stack(message);
            result.frames = frames(message, root);
            results.push(ParsedResult { name: format!("{name}::(entire file)"), result });
        }
        for test in tests {
            let groups = test["ancestorTitles"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|title| !title.is_empty());
            let title = groups.chain(test["title"].as_str()).collect::<Vec<_>>().join(IN);
            let mut result = TestResult::new(match test["status"].as_str().unwrap_or_default() {
                "passed" => TestOutcome::Passed,
                "failed" => TestOutcome::Failed,
                _ => TestOutcome::Skipped,
            });
            result.duration = test["duration"].as_f64().filter(|ms| *ms >= 0.0).map(|ms| Duration::from_secs_f64(ms / 1_000.0));
            let failures: Vec<&str> = test["failureMessages"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            if !failures.is_empty() {
                let failures = failures.join("\n");
                result.message = without_stack(&failures);
                result.frames = frames(&failures, root);
            }
            results.push(ParsedResult { name: format!("{name}::{title}"), result });
        }
    }
    results
}

/// What mocha writes with `--reporter json`. It joins the groups with a space, so the name is looked up in the source.
#[must_use]
pub fn read_mocha(text: &str, root: &Path, known: &[TestCase]) -> Vec<ParsedResult> {
    let Ok(all) = serde_json::from_str::<Value>(text) else { return Vec::new() };
    let titles = |list: &str| all[list].as_array().into_iter().flatten().filter_map(|test| test["fullTitle"].as_str()).collect::<BTreeSet<_>>();
    let (skipped, failed) = (titles("pending"), titles("failures"));
    let mut results = Vec::new();
    for test in all["tests"].as_array().into_iter().flatten() {
        let (Some(title), Some(whole)) = (test["title"].as_str(), test["fullTitle"].as_str()) else { continue };
        let file = shown_file(test["file"].as_str().unwrap_or_default(), root);
        let is_it = |it: &&TestCase| it.suite == file && it.name.replace(IN, " ") == whole;
        let name = known.iter().find(is_it).map_or_else(
            || match whole.strip_suffix(title).map(str::trim).filter(|group| !group.is_empty()) {
                Some(group) => format!("{file}::{group}{IN}{title}"),
                None => format!("{file}::{title}"),
            },
            |it| it.full_name.clone(),
        );
        let outcome = if failed.contains(whole) {
            TestOutcome::Failed
        } else if skipped.contains(whole) {
            TestOutcome::Skipped
        } else {
            TestOutcome::Passed
        };
        let mut result = TestResult::new(outcome);
        result.duration = test["duration"].as_f64().map(|ms| Duration::from_secs_f64(ms / 1_000.0));
        if outcome == TestOutcome::Failed {
            result.message = test["err"]["message"].as_str().unwrap_or_default().trim().to_owned();
            result.frames = frames(test["err"]["stack"].as_str().unwrap_or_default(), root);
        }
        results.push(ParsedResult { name, result });
    }
    results
}

/// A result in the report of Node's own runner.
#[must_use]
pub fn junit_result(case: super::junit::Case, root: &Path) -> ParsedResult {
    let title = case.suites.iter().chain([&case.name]).map(String::as_str).collect::<Vec<_>>().join(IN);
    let name = match &case.file {
        Some(file) => format!("{}::{title}", shown_file(&file.to_string_lossy(), root)),
        None => title,
    };
    let mut result = case.result;
    let own = |frame: &StackFrame| frame.text.starts_with("at ") && frame.file.is_some() && !["node_modules", "node:"].iter().any(|word| frame.text.contains(word));
    result.frames.retain(own);
    ParsedResult { name, result }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCE: &str = "import { describe, it, test } from \"vitest\";\n\ndescribe(\"cart\", () => {\n  it(\"adds\", () => {});\n  describe('empty', () => {\n    it.skip('has nothing', () => {});\n  });\n  it.each([\n    [1, \"(2)\"],\n    [2, \"4\"],\n  ])(\"doubles %i\", (a, b) => {});\n});\ntest(\"alone / apart\", async () => {});\nconst it2 = submit(\"no test\", 1);\n";

    fn project(root: &Path) -> TestProject {
        let tests = tests_in(SOURCE, &root.join("src/cart.test.ts"), root);
        TestProject { id: String::new(), name: "shop".to_owned(), kind: TestKind::JavaScript, root: root.to_path_buf(), manifest: root.join("package.json"), tests }
    }

    #[test]
    fn the_tests_of_a_file_are_found_with_their_groups() {
        let found: Vec<(String, usize)> = project(Path::new("shop")).tests.into_iter().map(|test| (test.full_name, test.line)).collect();
        let one = |name: &str, line| (format!("src/cart.test.ts::{name}"), line);
        assert_eq!(found, [one("cart > adds", 4), one("cart > empty > has nothing", 6), one("cart > doubles %i", 8), one("alone / apart", 13)]);
        for (path, holds) in [("src/a.test.ts", true), ("a.spec.jsx", true), ("src/__tests__/a.js", true), ("test/a.mjs", true), ("src/a.ts", false), ("a.test.d.ts", false), ("test/data.json", false)] {
            assert_eq!(may_have_tests(Path::new(path)), holds, "{path}");
        }
    }

    #[test]
    fn a_pattern_finds_the_wanted_tests_only() {
        let pattern = Regex::new(&only(&BTreeSet::from(["cart > doubles %i", "alone / apart"]))).expect("a pattern");
        for (name, wanted) in [("cart > doubles 2", true), ("cart doubles 2", true), ("cart adds", false), ("alone / apart", true), ("not alone / apart", false)] {
            assert_eq!(pattern.is_match(name), wanted, "{name}");
        }
        let project = project(Path::new("shop"));
        assert_eq!(case_of("src/cart.test.ts::cart > doubles 2", &project.tests).map(|test| test.line), Some(8));
        assert!(case_of("src/cart.test.ts::cart > triples 2", &project.tests).is_none());
    }

    #[test]
    fn the_runner_is_the_one_that_is_installed() {
        let root = tempfile::tempdir().expect("a folder");
        let write = |file: &str, text: &str| {
            let path = root.path().join(file);
            std::fs::create_dir_all(path.parent().expect("a parent")).expect("a folder");
            std::fs::write(path, text).expect("written");
        };
        let project = project(root.path());
        let name = ["src/cart.test.ts::cart > adds".to_owned()];
        let args = |names: Option<&[String]>| commands(&project, names, Path::new("reports")).map(|all| all[0].args.join(" "));
        write("package.json", "{}");
        assert!(args(Some(&name)).expect("Node's own").contains("--test-name-pattern=^(?:cart (?:> )?adds)$ src/cart.test.ts"));
        write("package.json", r#"{ "devDependencies": { "vitest": "5" } }"#);
        assert!(args(None).expect_err("it isn't there").contains("Run `npm install` there first."));
        write("node_modules/vitest/package.json", r#"{ "bin": "./vitest.mjs" }"#);
        write("node_modules/vitest/vitest.mjs", "");
        let all = args(None).expect("a command");
        assert!(all.contains("vitest.mjs run --reporter=default --reporter=json") && !all.contains(" -t "), "{all}");
        write("package.json", r#"{ "dependencies": { "@angular/core": "22" }, "devDependencies": { "vitest": "5" } }"#);
        write("node_modules/@angular/cli/package.json", r#"{ "bin": { "ng": "./bin/ng.js" } }"#);
        write("node_modules/@angular/cli/bin/ng.js", "");
        let one = args(Some(&name)).expect("a command");
        assert!(one.contains("ng.js test --watch=false --reporters=default --reporters=json --output-file=") && one.ends_with("--filter=^(?:cart (?:> )?adds)$"), "{one}");
    }

    #[test]
    fn the_reports_of_jest_and_mocha_are_read() {
        let root = Path::new("E:/shop");
        let jest = r#"{"testResults":[{"name":"e:\\shop\\src\\cart.test.ts","assertionResults":[
            {"ancestorTitles":["cart"],"title":"adds","status":"failed","duration":9,"failureMessages":["Error: expect(received).toBe(expected)\n\nExpected: 3\nReceived: 2\n    at Object.<anonymous> (E:\\shop\\src\\cart.test.ts:3:65)\n    at run (E:\\shop\\node_modules\\jest\\a.js:1:2)"]},
            {"ancestorTitles":["cart"],"title":"doubles 2","status":"passed","duration":2,"failureMessages":[]}]},
            {"name":"E:/shop/src/broken.test.ts","assertionResults":[],"message":"SyntaxError: Unexpected token"}]}"#;
        let read = read_jest(jest, root);
        assert_eq!(read[0].name, "src/cart.test.ts::cart > adds");
        assert_eq!(read[0].result.message, "Error: expect(received).toBe(expected)\n\nExpected: 3\nReceived: 2");
        assert_eq!((read[0].result.frames.len(), read[0].result.frames[0].line), (1, 3));
        assert_eq!((read[1].result.outcome, read[1].result.duration), (TestOutcome::Passed, Some(Duration::from_millis(2))));
        assert_eq!((read[2].name.as_str(), read[2].result.outcome), ("src/broken.test.ts::(entire file)", TestOutcome::Failed));

        let mocha = r#"{"tests":[{"title":"adds","fullTitle":"cart adds","file":"E:\\shop\\src\\cart.test.ts","duration":1,"err":{"message":"2 == 3","stack":"AssertionError: 2 == 3\n    at Context.<anonymous> (src\\cart.test.ts:4:58)"}},
            {"title":"new","fullTitle":"cart new","file":"E:\\shop\\src\\cart.test.ts","err":{}}],
            "pending":[{"fullTitle":"cart new"}],"failures":[{"fullTitle":"cart adds"}]}"#;
        let read = read_mocha(mocha, root, &project(root).tests);
        assert_eq!((read[0].name.as_str(), read[0].result.message.as_str(), read[0].result.frames[0].line), ("src/cart.test.ts::cart > adds", "2 == 3", 4));
        assert_eq!((read[1].name.as_str(), read[1].result.outcome), ("src/cart.test.ts::cart > new", TestOutcome::Skipped));

        let own = "<testsuites><testsuite name=\"cart\"><testcase name=\"adds\" file=\"E:\\shop\\src\\cart.test.ts\"><failure message=\"2 !== 3\">Error: no\n\
            at Object.run (file:///E:/shop/src/cart.test.ts:5:58)\nat Test.run (node:internal/test:1:2)</failure></testcase></testsuite></testsuites>";
        let read = junit_result(crate::testing::junit::read(own, root).remove(0), root);
        assert_eq!((read.name.as_str(), read.result.frames.len(), read.result.frames[0].line), ("src/cart.test.ts::cart > adds", 1, 5));
    }
}
