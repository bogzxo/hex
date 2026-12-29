//! How each framework is run and how its output is read back (C# `HexTestExplorer.Dotnet`,
//! `.Python`, `.Results`): the command lines, the streaming line parsers, the `.trx` reader
//! and the stack-trace reader that turns `file:line` into frames a click can open.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use regex::Regex;

use super::model::{StackFrame, TestCase, TestKind, TestOutcome, TestProject, TestResult, without_arguments};
use super::{go, java, javascript, junit, native};
use crate::tools::catalog::ProjectKind;
use crate::tools::{python, stacks};

/// One process to run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedCommand {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    /// The file this command leaves its results in, read once it is done.
    pub report: Option<Report>,
    /// The commands behind it make no sense when it fails, such as the tests of what can't be built.
    pub is_needed: bool,
    /// It writes like `unittest`, which is read in another way than pytest.
    pub is_unittest: bool,
}

/// A file with results, by the form it has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Report {
    Trx(PathBuf),
    /// Of jest, and vitest in the same form.
    Jest(PathBuf),
    Mocha(PathBuf),
    Junit(PathBuf),
    /// A folder with one file for each class. It belongs to the project and stays, and may have old ones.
    JunitFolder(PathBuf),
}

impl Report {
    /// Reads the results that came since `begun`, and deletes a file that was only made for them.
    #[must_use]
    pub fn take(&self, project: &TestProject, begun: std::time::SystemTime) -> Vec<ParsedResult> {
        let root = project.root.as_path();
        let taken = |path: &Path| {
            let text = std::fs::read_to_string(path).unwrap_or_default();
            let _ = std::fs::remove_file(path);
            text
        };
        match self {
            Self::Trx(path) => read_trx(&taken(path), std::slice::from_ref(&project.root)),
            Self::Jest(path) => javascript::read_jest(&taken(path), root),
            Self::Mocha(path) => javascript::read_mocha(&taken(path), root, &project.tests),
            Self::Junit(path) => {
                let cases = junit::read(&taken(path), root).into_iter();
                match project.kind {
                    TestKind::CTest => cases.map(|case| native::ctest_result(case, root)).collect(),
                    _ => cases.map(|case| javascript::junit_result(case, root)).collect(),
                }
            }
            Self::JunitFolder(folder) => {
                let files = std::fs::read_dir(folder).into_iter().flatten().flatten();
                // The clock of a disk may be a little behind.
                let since = begun.checked_sub(Duration::from_secs(2)).unwrap_or(begun);
                let is_new = |file: &std::fs::DirEntry| {
                    file.path().extension().is_some_and(|ending| ending == "xml") && file.metadata().and_then(|about| about.modified()).is_ok_and(|at| at >= since)
                };
                let mut paths: Vec<PathBuf> = files.filter(is_new).map(|file| file.path()).collect();
                paths.sort();
                let texts = paths.iter().filter_map(|path| std::fs::read_to_string(path).ok());
                texts.flat_map(|text| junit::read(&text, root)).map(|case| java::result_of(case, project)).collect()
            }
        }
    }
}

impl PlannedCommand {
    #[must_use]
    pub fn new(program: impl Into<String>, args: Vec<String>, cwd: &Path) -> Self {
        Self { program: program.into(), args, cwd: cwd.to_path_buf(), report: None, is_needed: false, is_unittest: false }
    }

    #[must_use]
    pub fn with_report(self, report: Report) -> Self {
        Self { report: Some(report), ..self }
    }

    #[must_use]
    pub fn needed(self) -> Self {
        Self { is_needed: true, ..self }
    }

    /// The command line as the user would type it, for the Output panel.
    #[must_use]
    pub fn display(&self) -> String {
        let mut line = self.program.clone();
        for arg in &self.args {
            line.push(' ');
            if arg.contains(' ') || arg.contains('|') {
                line.push('"');
                line.push_str(arg);
                line.push('"');
            } else {
                line.push_str(arg);
            }
        }
        line
    }
}

/// The commands that run `names` (all of the project for `None`), or what is missing for it. Tests of HIDL with a seed among the
/// `seeds` get the same values again. Files with results go into `reports`.
pub fn plan(
    project: &TestProject,
    names: Option<&[String]>,
    seeds: &super::hidl::Seeds,
    reports: &Path,
    python: Option<&str>,
) -> Result<Vec<PlannedCommand>, String> {
    Ok(match project.kind {
        TestKind::Rust => {
            let mut args = vec!["test".to_owned(), "--no-fail-fast".to_owned()];
            if let Some(names) = names {
                args.push("--".to_owned());
                args.push("--exact".to_owned());
                args.extend(names.iter().cloned());
            }
            vec![PlannedCommand::new("cargo", args, &project.root)]
        }
        TestKind::Dotnet => {
            let file = format!("{}-{}.trx", sanitize(&project.name), std::process::id());
            let mut args = vec![
                "test".to_owned(),
                project.manifest.to_string_lossy().into_owned(),
                "--nologo".to_owned(),
                "--logger".to_owned(),
                format!("trx;LogFileName={file}"),
                "--results-directory".to_owned(),
                reports.to_string_lossy().into_owned(),
            ];
            if let Some(names) = names {
                args.push("--filter".to_owned());
                args.push(dotnet_filter(names));
            }
            vec![PlannedCommand::new("dotnet", args, &project.root).with_report(Report::Trx(reports.join(file)))]
        }
        TestKind::Python => {
            if let Some(command) = plan_of_stack(project, names, python.unwrap_or_else(|| python::program())) {
                return Ok(vec![command]);
            }
            let mut args = vec![
                "-m".to_owned(),
                "pytest".to_owned(),
                "-v".to_owned(),
                "--tb=short".to_owned(),
                "-p".to_owned(),
                "no:cacheprovider".to_owned(),
                "--color=no".to_owned(),
                "-rs".to_owned(),
            ];
            if let Some(names) = names {
                args.extend(names.iter().cloned());
            }
            vec![PlannedCommand::new(python.unwrap_or_else(|| python::program()), args, &project.root)]
        }
        TestKind::Hidl => super::hidl::commands(project, names, seeds),
        TestKind::JavaScript => javascript::commands(project, names, reports)?,
        TestKind::Go => go::commands(project, names),
        TestKind::Java => java::commands(project, names)?,
        TestKind::CTest => native::ctest_commands(project, names, reports)?,
        TestKind::D => native::dub_commands(project),
    })
}

/// The `unittest` command, used when pytest is not installed. All tests are named by their files, because `discover`
/// passes over folders without an `__init__.py`, which pytest looks into.
#[must_use]
pub fn plan_unittest(
    project: &TestProject,
    names: Option<&[String]>,
    python: &str,
) -> PlannedCommand {
    let is_name = |part: &str| !part.starts_with(|c: char| c.is_ascii_digit()) && part.chars().all(|c| c.is_alphanumeric() || c == '_');
    let modules = |names: &mut dyn Iterator<Item = &str>| {
        let modules: BTreeSet<String> = names.filter_map(|name| name.split("::").next()).map(unittest_id).collect();
        let can_be_named = !modules.is_empty() && modules.iter().all(|module| module.split('.').all(is_name));
        can_be_named.then(|| modules.into_iter().collect::<Vec<_>>())
    };
    // `discover` has to stand in front of everything else, or it is taken for the name of a test.
    let (first, rest) = match names {
        Some(names) => (None, names.iter().map(|name| unittest_id(name)).collect()),
        None => match modules(&mut project.tests.iter().map(|test| &*test.full_name)) {
            Some(modules) => (None, modules),
            None => (Some("discover"), vec!["-p".to_owned(), "test*.py".to_owned()]),
        },
    };
    let begin = ["-m", "unittest"].into_iter().chain(first).chain(["-v"]).map(str::to_owned);
    PlannedCommand { is_unittest: true, ..PlannedCommand::new(python, begin.chain(rest).collect(), &project.root) }
}

/// The framework of the project in `root` if it has a runner for its tests, and where its script is. A project that asks for a
/// plugin of pytest for that keeps pytest.
#[must_use]
pub fn runner_of_stack(root: &Path) -> Option<(&'static stacks::Stack, stacks::Begin)> {
    let marks = stacks::of_project(ProjectKind::Python, &root.join("pyproject.toml"));
    let stack = stacks::find(ProjectKind::Python, root, &marks).main.filter(|stack| !stack.test.is_empty())?;
    let is_replaced = stack.test_unless.iter().any(|package| marks.contains(package));
    (!is_replaced).then(|| Some((stack, stack.begin(root)?)))?
}

/// The command of such a framework, for example `manage.py test`, which makes the database that the tests need. All these runners stand on `unittest` and write like it.
#[must_use]
pub fn plan_of_stack(project: &TestProject, names: Option<&[String]>, python: &str) -> Option<PlannedCommand> {
    let (stack, begin) = runner_of_stack(&project.root)?;
    // Its modules are named from the folder of its script.
    let folder = begin.file.parent()?.to_path_buf();
    let inside = begin.inside();
    let mut words = stack.fill(&stack.test, Some(&begin), python).into_iter();
    let program = words.next()?;
    let script = begin.file.file_name()?.to_string_lossy().into_owned();
    let words = words.map(|word| if !inside.is_empty() && word == format!("{inside}/{script}") { script.clone() } else { word });
    let named = names.into_iter().flatten().map(|name| {
        let name = name.replace('\\', "/");
        unittest_id(name.strip_prefix(inside).map_or(&*name, |name| name.trim_start_matches('/')))
    });
    let args = words.chain(["-v".to_owned(), "2".to_owned()]).chain(named).collect();
    Some(PlannedCommand { is_unittest: true, ..PlannedCommand::new(program, args, &folder) })
}

/// `dir/test_x.py::Class::test_y` as `dir.test_x.Class.test_y`.
fn unittest_id(node: &str) -> String {
    let mut parts = node.split("::");
    let file = parts.next().unwrap_or("");
    let module = file.trim_end_matches(".py").replace(['/', '\\'], ".");
    let mut id = module;
    for part in parts {
        id.push('.');
        id.push_str(part);
    }
    id
}

fn sanitize(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// `FullyQualifiedName~A|FullyQualifiedName~B`, the arguments of a theory's cases matched by prefix.
#[must_use]
pub fn dotnet_filter(names: &[String]) -> String {
    names
        .iter()
        .map(|name| {
            let name = without_arguments(name)
                .replace('(', "%28")
                .replace(')', "%29")
                .replace('&', "%26")
                .replace('|', "%7C")
                .replace('=', "%3D")
                .replace('!', "%21")
                .replace('~', "%7E");
            format!("FullyQualifiedName~{name}")
        })
        .collect::<Vec<_>>()
        .join("|")
}

/// Returns the running Hex executable (`hex-ide.exe hidl ...`), which embeds `hidl-cli`.
#[must_use]
pub fn hidl_program() -> String {
    // The tests run the programs that were built with them, and not those of a Hex that is installed.
    #[cfg(test)]
    if std::env::var_os("HEX_TEST_PROGRAMS").is_some() {
        return crate::app::session_tests::built("hidl").to_string_lossy().into_owned();
    }
    if let Some(path) = crate::tools::hidl::resolve_hidl_binary(None) {
        return path.to_string_lossy().into_owned();
    }
    "hidl".to_owned()
}

/// Whether `program` is an executable file somewhere on PATH.
#[must_use]
pub fn on_path(program: &str) -> bool {
    let Some(paths) = std::env::var_os("PATH") else {
        return false;
    };
    let extensions: Vec<String> = if cfg!(windows) {
        std::env::var("PATHEXT")
            .unwrap_or_else(|_| ".EXE;.CMD;.BAT".to_owned())
            .split(';')
            .map(str::to_owned)
            .collect()
    } else {
        vec![String::new()]
    };
    std::env::split_paths(&paths).any(|dir| {
        extensions.iter().any(|ext| {
            let file = dir.join(format!("{program}{ext}"));
            file.is_file()
        })
    })
}

// ---------------------------------------------------------------------------------------------
// Streaming parsers
// ---------------------------------------------------------------------------------------------

/// What a parser has found out so far.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedResult {
    /// The name as the framework reports it (with arguments for a theory's case).
    pub name: String,
    pub result: TestResult,
}

/// Reads one framework's output line by line.
pub struct OutputParser {
    kind: TestKind,
    root: PathBuf,
    unittest: bool,
    // Rust: the failure block being collected, and every failure's text by test name.
    block: Option<String>,
    failures: Vec<(String, Vec<String>)>,
    // Python: the node ids that failed, matched to their failure text at the end.
    pytest_failed: Vec<String>,
    /// The test of `unittest` that runs now, whose result may come some lines after its name.
    running: Option<String>,
    rust_line: Regex,
    pytest_line: Regex,
    unittest_name: Regex,
    unittest_result: Regex,
    go: Option<go::Reader>,
    /// Everything that `dub test` says, which only makes sense at its end.
    said: Vec<String>,
}

impl OutputParser {
    #[must_use]
    pub fn new(kind: TestKind, root: &Path, unittest: bool) -> Self {
        Self {
            kind,
            root: root.to_path_buf(),
            unittest,
            block: None,
            failures: Vec::new(),
            pytest_failed: Vec::new(),
            running: None,
            rust_line: Regex::new(r"^test (\S+) \.\.\. (ok|FAILED|ignored)(?:, (.*))?$").expect("rust line"),
            pytest_line: Regex::new(r"^(\S+::\S+?)\s+(PASSED|FAILED|SKIPPED|ERROR|XFAIL|XPASS)\b").expect("pytest line"),
            unittest_name: Regex::new(r"^\s*((?:FAIL|ERROR): )?(\w+) \(([\w.]+)\)(.*)$").expect("unittest name"),
            unittest_result: Regex::new(r"(?:^| \.\.\. )(ok|FAIL|ERROR|skipped .*|expected failure|unexpected success)$").expect("unittest result"),
            go: (kind == TestKind::Go).then(|| go::Reader::new(root)),
            said: Vec::new(),
        }
    }

    /// Takes one line, returns the results it completes.
    pub fn feed(&mut self, line: &str) -> Vec<ParsedResult> {
        let line = line.trim_end_matches(['\r', '\n']);
        match self.kind {
            TestKind::Rust => self.feed_rust(line),
            TestKind::Python if self.unittest => self.feed_unittest(line),
            TestKind::Python => self.feed_pytest(line),
            TestKind::Hidl => super::hidl::result_in(line, &self.root).into_iter().collect(),
            TestKind::Go => self.go.as_mut().and_then(|go| go.feed(line, &self.root)).into_iter().collect(),
            TestKind::D => {
                self.said.push(line.to_owned());
                Vec::new()
            }
            TestKind::Dotnet | TestKind::JavaScript | TestKind::Java | TestKind::CTest => Vec::new(),
        }
    }

    /// A line as it is shown to somebody, none if it is only meant for programs.
    #[must_use]
    pub fn shown(&self, line: String) -> Option<String> {
        match self.kind {
            TestKind::Hidl => Some(super::hidl::shown(&line)),
            TestKind::Go => go::shown(&line),
            _ => Some(line),
        }
    }

    /// The output is over: failures' texts are attached to their tests and the last results come. `known` are the tests
    /// of the project.
    pub fn finish(&mut self, exit: Option<i32>, known: &[TestCase]) -> Vec<ParsedResult> {
        self.block = None;
        match self.kind {
            TestKind::D => native::dub_results(&self.said, exit, known),
            TestKind::Rust => {
                let failures = std::mem::take(&mut self.failures);
                failures
                    .into_iter()
                    .map(|(name, lines)| {
                        let text = lines.join("\n");
                        let mut result = TestResult::new(TestOutcome::Failed);
                        result.message = rust_message(&text);
                        result.printed = before(&text, " panicked at ");
                        // What the test printed before is no part of the way to the panic.
                        let way: Vec<&str> = text.lines().skip_while(|line| !line.contains(" panicked at ")).collect();
                        result.frames = extract_frames(&if way.is_empty() { text } else { way.join("\n") }, &self.root);
                        ParsedResult { name, result }
                    })
                    .collect()
            }
            TestKind::Python if !self.unittest => {
                let failures = std::mem::take(&mut self.failures);
                let failed = std::mem::take(&mut self.pytest_failed);
                failed
                    .into_iter()
                    .filter_map(|node| {
                        let last = node.rsplit("::").next().unwrap_or(&node).to_owned();
                        let (_, lines) = failures.iter().find(|(head, _)| {
                            head.ends_with(&last) || head.rsplit('.').next() == Some(last.as_str())
                        })?;
                        let text = lines.join("\n");
                        let mut result = TestResult::new(TestOutcome::Failed);
                        result.message = pytest_message(&text);
                        result.printed = pytest_printed(&text);
                        result.frames = extract_frames(&text, &self.root);
                        Some(ParsedResult { name: node, result })
                    })
                    .collect()
            }
            TestKind::Python => {
                let failures = std::mem::take(&mut self.failures).into_iter();
                let mut told: Vec<ParsedResult> = Vec::new();
                for (name, lines) in failures {
                    // The first sentence of the test's own description stands above the line.
                    let way = lines.iter().skip_while(|line| !line.starts_with("---")).skip(1);
                    let way: Vec<&str> = way.map(String::as_str).take_while(|line| !line.starts_with("---")).collect();
                    let mut result = TestResult::new(TestOutcome::Failed);
                    result.message = python_message(&way);
                    result.frames = extract_frames(&way.join("\n"), &self.root);
                    // A test may fail for several of its values.
                    match told.last_mut().filter(|before| before.name == name) {
                        Some(before) => {
                            before.result.message += &format!("\n{}", result.message);
                            before.result.frames.extend(result.frames);
                        }
                        None => told.push(ParsedResult { name, result }),
                    }
                }
                told
            }
            _ => Vec::new(),
        }
    }

    fn feed_rust(&mut self, line: &str) -> Vec<ParsedResult> {
        if let Some(caps) = self.rust_line.captures(line) {
            let outcome = match &caps[2] {
                "ok" => TestOutcome::Passed,
                "FAILED" => TestOutcome::Failed,
                _ => TestOutcome::Skipped,
            };
            let name = caps[1].to_owned();
            let mut result = TestResult::new(outcome);
            if outcome == TestOutcome::Skipped
                && let Some(reason) = caps.get(3)
            {
                result.message = reason.as_str().to_owned();
            }
            return vec![ParsedResult { name, result }];
        }
        // "---- a::b stdout ----" opens a failure's text, the next one or "failures:" closes it.
        if let Some(rest) = line.strip_prefix("---- ")
            && let Some(name) = rest.strip_suffix(" stdout ----")
        {
            self.failures.push((name.to_owned(), Vec::new()));
            self.block = Some(name.to_owned());
            return Vec::new();
        }
        if line == "failures:" || line.starts_with("test result:") {
            self.block = None;
            return Vec::new();
        }
        if self.block.is_some()
            && let Some((_, lines)) = self.failures.last_mut()
        {
            lines.push(line.to_owned());
        }
        Vec::new()
    }

    fn feed_pytest(&mut self, line: &str) -> Vec<ParsedResult> {
        if let Some(caps) = self.pytest_line.captures(line) {
            let outcome = match &caps[2] {
                "PASSED" | "XPASS" => TestOutcome::Passed,
                "FAILED" | "ERROR" => TestOutcome::Failed,
                _ => TestOutcome::Skipped,
            };
            let name = caps[1].to_owned();
            if outcome == TestOutcome::Failed {
                self.pytest_failed.push(name.clone());
            }
            return vec![ParsedResult {
                name,
                result: TestResult::new(outcome),
            }];
        }
        // "_____ test_name _____" heads a failure section; its lines follow until the next head.
        if line.starts_with("___")
            && line.ends_with("___")
            && !line.trim_matches('_').trim().is_empty()
        {
            let name = line.trim_matches('_').trim();
            self.failures.push((name.to_owned(), Vec::new()));
            self.block = Some(name.to_owned());
            return Vec::new();
        }
        if line.starts_with("====") {
            self.block = None;
            return Vec::new();
        }
        if self.block.is_some()
            && let Some((_, lines)) = self.failures.last_mut()
        {
            lines.push(line.to_owned());
        }
        Vec::new()
    }

    fn feed_unittest(&mut self, line: &str) -> Vec<ParsedResult> {
        if line.starts_with("====") {
            self.block = None;
            return Vec::new();
        }
        let named = self.unittest_name.captures(line).map(|caps| {
            // `module.Class.method`, turned into a node id by the controller (`unittest_to_node`). Before Python 3.11
            // the method isn't in it.
            let (method, inside) = (&caps[2], &caps[3]);
            let is_whole = inside.rsplit('.').next() == Some(method);
            let name = if is_whole { inside.to_owned() } else { format!("{inside}.{method}") };
            (name, caps.get(1).is_some(), caps[4].to_owned())
        });
        let rest = match named {
            // Below the results comes what went wrong in each.
            Some((name, true, _)) => {
                self.running = None;
                self.block = Some(name.clone());
                self.failures.push((name, Vec::new()));
                return Vec::new();
            }
            Some((name, false, rest)) if self.block.is_none() => {
                self.running = Some(name);
                rest
            }
            _ => line.to_owned(),
        };
        if self.block.is_some() {
            if let Some((_, lines)) = self.failures.last_mut() {
                lines.push(line.to_owned());
            }
            return Vec::new();
        }
        let (Some(name), Some(caps)) = (&self.running, self.unittest_result.captures(&rest)) else {
            return Vec::new();
        };
        let outcome = match &caps[1] {
            "ok" | "expected failure" => TestOutcome::Passed,
            "FAIL" | "ERROR" | "unexpected success" => TestOutcome::Failed,
            _ => TestOutcome::Skipped,
        };
        vec![ParsedResult { name: name.clone(), result: TestResult::new(outcome) }]
    }

    /// What a unittest dotted name (`dir.test_x.Class.method`) is as a pytest node id for `known`.
    #[must_use]
    pub fn unittest_to_node(dotted: &str, known: &[String]) -> Option<String> {
        known
            .iter()
            .find(|node| unittest_id(node) == dotted)
            // A framework names its modules from a folder further down.
            .or_else(|| known.iter().find(|node| unittest_id(node).ends_with(&format!(".{dotted}"))))
            .cloned()
    }
}

/// The lines in front of the first one with `word` in it.
fn before(text: &str, word: &str) -> String {
    if !text.contains(word) {
        return String::new();
    }
    text.lines().take_while(|line| !line.contains(word)).collect::<Vec<_>>().join("\n").trim().to_owned()
}

/// What stands below `Captured stdout call` and the like.
fn pytest_printed(text: &str) -> String {
    let mut in_it = false;
    let mut kept = Vec::new();
    for line in text.lines() {
        if line.starts_with("---") && line.ends_with("---") {
            in_it = line.contains("Captured");
        } else if in_it {
            kept.push(line);
        }
    }
    kept.join("\n").trim().to_owned()
}

/// The `E ` lines of a pytest failure, else its text.
fn pytest_message(text: &str) -> String {
    let errors: Vec<&str> = text
        .lines()
        .filter_map(|l| l.strip_prefix("E "))
        .map(str::trim)
        .collect();
    if errors.is_empty() {
        text.trim().to_owned()
    } else {
        errors.join("\n")
    }
}

/// What stands below the last place in the code that a failure went through, or all of it.
fn python_message(lines: &[&str]) -> String {
    let last = lines.iter().rposition(|line| line.starts_with("  File "));
    let below = lines.iter().skip(last.map_or(0, |at| at + 1)).skip_while(|line| last.is_some() && line.starts_with(' '));
    below.copied().collect::<Vec<_>>().join("\n").trim().to_owned()
}

/// `thread 'x' panicked at src/a.rs:1:2:\nmessage` as `message`; the whole text when it has no such shape.
fn rust_message(text: &str) -> String {
    let mut lines = text.lines().map(str::trim_end);
    while let Some(line) = lines.next() {
        if line.contains("panicked at") {
            // Newer Rust puts the message on the lines after, older on the same line after a comma.
            let rest: Vec<&str> = lines
                .take_while(|l| !l.starts_with("note:") && !l.starts_with("stack backtrace"))
                .collect();
            let message = rest.join("\n").trim().to_owned();
            if !message.is_empty() {
                return message;
            }
            return line.to_owned();
        }
    }
    text.trim().to_owned()
}

// ---------------------------------------------------------------------------------------------
// .trx
// ---------------------------------------------------------------------------------------------

/// Reads the `UnitTestResult`s of a `.trx`.
#[must_use]
pub fn read_trx(text: &str, roots: &[PathBuf]) -> Vec<ParsedResult> {
    let attribute = Regex::new(r#"(\w+)="([^"]*)""#).expect("attribute pattern");
    let message = Regex::new(r"(?s)<Message>(.*?)</Message>").expect("message pattern");
    let stack = Regex::new(r"(?s)<StackTrace>(.*?)</StackTrace>").expect("stack pattern");
    let mut results = Vec::new();
    for chunk in text.split("<UnitTestResult ").skip(1) {
        let Some(head_end) = chunk.find('>') else {
            continue;
        };
        let head = &chunk[..head_end];
        let body = match chunk.find("</UnitTestResult>") {
            Some(end) if !head.ends_with('/') => &chunk[head_end..end],
            _ => "",
        };
        let mut name = String::new();
        let mut outcome = String::new();
        let mut duration = None;
        for caps in attribute.captures_iter(head) {
            match &caps[1] {
                "testName" => name = unescape(&caps[2]),
                "outcome" => outcome = caps[2].to_owned(),
                "duration" => duration = parse_trx_duration(&caps[2]),
                _ => {}
            }
        }
        if name.is_empty() {
            continue;
        }
        let outcome = match outcome.as_str() {
            "Passed" => TestOutcome::Passed,
            "Failed" | "Error" | "Timeout" | "Aborted" => TestOutcome::Failed,
            _ => TestOutcome::Skipped,
        };
        let mut result = TestResult::new(outcome);
        result.duration = duration;
        if outcome == TestOutcome::Failed {
            result.message = message
                .captures(body)
                .map(|c| unescape(c[1].trim()))
                .unwrap_or_default();
            let trace = stack
                .captures(body)
                .map(|c| unescape(c[1].trim()))
                .unwrap_or_default();
            let root = roots.first().cloned().unwrap_or_default();
            let mut frames = extract_frames(&trace, &root);
            for other in roots.iter().skip(1) {
                for frame in &mut frames {
                    if let Some(file) = &frame.file
                        && !file.exists()
                    {
                        let candidate = other.join(file.file_name().unwrap_or_default());
                        if candidate.exists() {
                            frame.file = Some(candidate);
                        }
                    }
                }
            }
            result.frames = frames;
        } else if outcome == TestOutcome::Skipped {
            result.message = message
                .captures(body)
                .map(|c| unescape(c[1].trim()))
                .unwrap_or_default();
        }
        results.push(ParsedResult { name, result });
    }
    results
}

fn parse_trx_duration(text: &str) -> Option<Duration> {
    // hh:mm:ss.fffffff
    let mut parts = text.split(':');
    let hours: f64 = parts.next()?.parse().ok()?;
    let minutes: f64 = parts.next()?.parse().ok()?;
    let seconds: f64 = parts.next()?.parse().ok()?;
    Some(Duration::from_secs_f64(
        hours * 3600.0 + minutes * 60.0 + seconds,
    ))
}

fn unescape(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#xD;", "")
        .replace("&#xA;", "\n")
        .replace("&amp;", "&")
}

// ---------------------------------------------------------------------------------------------
// Stack frames
// ---------------------------------------------------------------------------------------------

/// The lines of a stack or failure text as frames; a line that names a file and a line carries
/// them (C# `DotnetTests.FailedAt`), relative paths resolved against `root`.
#[must_use]
pub fn extract_frames(text: &str, root: &Path) -> Vec<StackFrame> {
    let patterns = [
        // C#: "in C:\x\Foo.cs:line 42"
        Regex::new(r"\bin\s+(.+?\.\w{1,5}):line\s+(\d+)").expect("csharp frame"),
        // Rust: "panicked at src/a.rs:12:5" and "--> src/a.rs:12:5"
        Regex::new(r"(?:panicked at|-->)\s+(.+?\.\w{1,5}):(\d+)(?::\d+)?").expect("rust frame"),
        // Python: File "x.py", line 3
        Regex::new(r#"File "(.+?)", line (\d+)"#).expect("python frame"),
        // pytest short: tests/test_x.py:12: AssertionError
        Regex::new(r"^(\S+?\.py):(\d+):").expect("pytest frame"),
        // anything else that reads path.ext:line
        Regex::new(r"((?:[A-Za-z]:)?[\w./\\-]+\.\w{1,5}):(\d+)\b").expect("generic frame"),
    ];
    let mut frames = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        let mut file = None;
        let mut number = 0;
        for pattern in &patterns {
            if let Some(caps) = pattern.captures(line) {
                let candidate = PathBuf::from(caps[1].trim());
                number = caps[2].parse().unwrap_or(0);
                file = Some(if candidate.is_absolute() {
                    candidate
                } else {
                    root.join(candidate)
                });
                break;
            }
        }
        frames.push(StackFrame {
            text: line.to_owned(),
            file,
            line: number,
        });
    }
    frames
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rust_results_and_failures() {
        let mut parser = OutputParser::new(TestKind::Rust, Path::new("/r"), false);
        let lines = [
            "test a::ok_one ... ok",
            "test a::bad ... FAILED",
            "test a::skip ... ignored",
            "",
            "failures:",
            "",
            "---- a::bad stdout ----",
            "it begins",
            "thread 'a::bad' panicked at src/a.rs:12:5:",
            "assertion failed: x",
            "",
            "failures:",
            "    a::bad",
            "",
            "test result: FAILED. 1 passed; 1 failed;",
        ];
        let mut all = Vec::new();
        for line in lines {
            all.extend(parser.feed(line));
        }
        all.extend(parser.finish(Some(101), &[]));
        assert_eq!(all[0].result.outcome, TestOutcome::Passed);
        assert_eq!(all[1].result.outcome, TestOutcome::Failed);
        assert_eq!(all[2].result.outcome, TestOutcome::Skipped);
        let detail = all.last().unwrap();
        assert_eq!(detail.name, "a::bad");
        assert!(detail.result.message.contains("assertion failed"));
        assert_eq!(detail.result.printed, "it begins");
        assert_eq!(detail.result.frames[0].line, 12);
    }

    #[test]
    fn reads_trx() {
        let trx = r#"<TestRun><Results><UnitTestResult executionId="1" testName="N.C.Fails" duration="00:00:00.0120000" outcome="Failed"><Output><ErrorInfo><Message>Boom &lt;x&gt;</Message><StackTrace>   at N.C.Fails() in C:\p\C.cs:line 7</StackTrace></ErrorInfo></Output></UnitTestResult><UnitTestResult executionId="2" testName="N.C.Works" duration="00:00:01.5000000" outcome="Passed" /></Results></TestRun>"#;
        let found = read_trx(trx, &[PathBuf::from("C:\\p")]);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].result.message, "Boom <x>");
        assert_eq!(found[0].result.frames[0].line, 7);
        assert_eq!(found[1].result.outcome, TestOutcome::Passed);
        assert_eq!(found[1].result.duration, Some(Duration::from_millis(1500)));
    }

    #[test]
    fn parses_pytest_lines() {
        let mut parser = OutputParser::new(TestKind::Python, Path::new("/r"), false);
        let found = parser.feed("tests/test_x.py::TestA::test_b PASSED                  [ 50%]");
        assert_eq!(found[0].name, "tests/test_x.py::TestA::test_b");
        assert_eq!(found[0].result.outcome, TestOutcome::Passed);
        assert_eq!(pytest_printed("E  assert 1 == 2\n--------- Captured stdout call ---------\nbefore\n"), "before");
    }

    /// A project of Python with `files`, in a folder of its own.
    fn python_project(root: &Path, files: &[(&str, &str)]) -> TestProject {
        let mut tests = Vec::new();
        for (name, text) in files {
            let file = root.join(name);
            std::fs::create_dir_all(file.parent().expect("a folder")).expect("a folder");
            std::fs::write(&file, text).expect("a file");
            tests.extend(crate::testing::discover::python_tests_in(text, &file, root));
        }
        TestProject { id: String::new(), name: String::new(), kind: TestKind::Python, root: root.into(), manifest: root.into(), tests }
    }

    const SUMS: &str = "import logging, unittest\n\nclass Sums(unittest.TestCase):\n    def test_adds(self):\n        logging.warning('about to add')\n        self.assertEqual(1 + 1, 2)\n\n    def test_words(self):\n        \"\"\"Adds with words.\"\"\"\n        self.assertEqual(1 + 1, 3, 'two and three')\n\n    @unittest.skip('not now')\n    def test_later(self):\n        pass\n";

    #[test]
    fn python_without_pytest_is_asked_in_the_order_it_understands() {
        let folder = tempfile::tempdir().expect("a folder");
        let args = |project: &TestProject, names: Option<&[String]>| plan_unittest(project, names, "python").args.join(" ");
        let project = python_project(folder.path(), &[("tests/test_sums.py", SUMS), ("test_top.py", SUMS)]);
        assert_eq!(args(&project, None), "-m unittest -v test_top tests.test_sums");
        let one = ["tests/test_sums.py::Sums::test_adds".to_owned()];
        assert_eq!(args(&project, Some(&one)), "-m unittest -v tests.test_sums.Sums.test_adds");
        // A folder that Python can't import by its name, and tests that nobody knows yet.
        let project = python_project(folder.path(), &[("my-tests/test_sums.py", SUMS)]);
        assert_eq!(args(&project, None), "-m unittest discover -v -p test*.py");
        assert_eq!(args(&python_project(folder.path(), &[]), None), "-m unittest discover -v -p test*.py");
    }

    #[test]
    fn a_framework_with_a_runner_of_its_own_runs_the_tests() {
        let folder = tempfile::tempdir().expect("a folder");
        let write = |file: &str, text: &str| {
            let path = folder.path().join(file);
            std::fs::create_dir_all(path.parent().expect("a folder")).expect("a folder");
            std::fs::write(path, text).expect("a file");
        };
        write("requirements.txt", "Django==6.1\n");
        write("web/manage.py", "import os\nos.environ.setdefault('DJANGO_SETTINGS_MODULE', 'shop.settings')\n");
        let project = python_project(folder.path(), &[("web/cart/tests.py", SUMS)]);
        let names = [project.tests[0].full_name.clone()];
        assert_eq!(names[0], "web/cart/tests.py::Sums::test_adds");
        let command = plan(&project, Some(&names), &Default::default(), folder.path(), Some("python")).expect("a command").remove(0);
        assert_eq!(command.args, ["manage.py", "test", "-v", "2", "cart.tests.Sums.test_adds"]);
        assert_eq!((command.cwd, command.is_unittest), (folder.path().join("web"), true));
        assert_eq!(OutputParser::unittest_to_node("cart.tests.Sums.test_adds", &names), Some(names[0].clone()));

        write("requirements.txt", "Django==6.1\npytest-django\n");
        let command = plan(&project, None, &Default::default(), folder.path(), Some("python")).expect("a command").remove(0);
        assert_eq!(command.args[..2], ["-m", "pytest"]);
    }

    #[test]
    fn python_without_pytest_says_what_passed_and_why_the_rest_did_not() {
        let Some(python) = python::Pythons::of_machine().path().map(|path| path.to_string_lossy().into_owned()) else {
            return;
        };
        let folder = tempfile::tempdir().expect("a folder");
        let project = python_project(folder.path(), &[("tests/test_sums.py", SUMS)]);
        for asked in [None, Some(project.tests.iter().map(|test| test.full_name.clone()).collect::<Vec<_>>())] {
            let command = plan_unittest(&project, asked.as_deref(), &python);
            let run = std::process::Command::new(&command.program).args(&command.args).current_dir(&command.cwd).env("NO_COLOR", "1").output();
            let said = String::from_utf8_lossy(&run.expect("Python").stderr).into_owned();
            let mut parser = OutputParser::new(TestKind::Python, &command.cwd, true);
            let mut results: Vec<ParsedResult> = said.lines().flat_map(|line| parser.feed(line)).collect();
            assert_eq!(results.len(), 3, "{said}");
            results.extend(parser.finish(Some(1), &project.tests));
            let of = |name: &str| results.iter().rfind(|one| one.name == format!("tests.test_sums.Sums.{name}")).map(|one| &one.result).expect(&said);
            assert_eq!((of("test_adds").outcome, of("test_later").outcome), (TestOutcome::Passed, TestOutcome::Skipped));
            let failed = of("test_words");
            assert_eq!((failed.outcome, &*failed.message), (TestOutcome::Failed, "AssertionError: 2 != 3 : two and three"));
            let place = failed.frames.iter().find_map(|frame| frame.file.as_ref().map(|file| (file.ends_with("tests/test_sums.py"), frame.line)));
            assert_eq!(place, Some((true, 10)), "{:?}", failed.frames);
        }
    }

    #[test]
    fn a_python_before_3_11_names_the_method_only_once() {
        let mut parser = OutputParser::new(TestKind::Python, Path::new("/r"), true);
        let found = parser.feed("test_b (tests.test_x.TestA) ... ok");
        assert_eq!((&*found[0].name, found[0].result.outcome), ("tests.test_x.TestA.test_b", TestOutcome::Passed));
        // One part of a test that failed, with the values it had.
        assert!(parser.feed("test_c (tests.test_x.TestA) ... ").is_empty());
        let found = parser.feed("  test_c (tests.test_x.TestA) (i=1) ... FAIL");
        assert_eq!((&*found[0].name, found[0].result.outcome), ("tests.test_x.TestA.test_c", TestOutcome::Failed));
    }
}
