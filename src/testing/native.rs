//! Tests of C and C++, which CTest runs, and those of D, which stand in `unittest` blocks and run with `dub test`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use super::model::{StackFrame, TestCase, TestKind, TestOutcome, TestProject, TestResult};
use super::runners::{ParsedResult, PlannedCommand, Report, extract_frames};
use crate::tools::catalog::locate_on_path;
use crate::tools::cmake::Preparation;

// ---------------------------------------------------------------------------------------------
// C and C++
// ---------------------------------------------------------------------------------------------

/// Where CMake has built this before.
#[must_use]
pub fn cmake_folder(folder: &Path) -> Option<PathBuf> {
    let below = |name: &str| std::fs::read_dir(folder.join(name)).into_iter().flatten().flatten().map(|entry| entry.path()).collect::<Vec<_>>();
    let mut candidates = crate::tools::cmake::folders(folder);
    candidates.push(folder.join("build"));
    candidates.extend(below("build"));
    candidates.extend(below("out/build"));
    candidates.extend(below("").into_iter().filter(|path| path.file_name().is_some_and(|name| name.to_string_lossy().starts_with("cmake-build"))));
    candidates.into_iter().find(|path| path.join("CMakeCache.txt").is_file())
}

/// The project with its tests: those that a `CMakeLists.txt` names itself, and those that GoogleTest, Catch2 and doctest
/// find in the sources.
#[must_use]
pub fn cmake_project(lists: &[PathBuf], sources: &[PathBuf], read: impl Fn(&Path) -> Option<String>) -> Option<TestProject> {
    static NAMED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?im)^\s*add_test\s*\(\s*NAME\s+"?([^\s")$]+)"#).expect("a pattern of a test"));
    let root = lists.iter().min_by_key(|list| list.components().count())?.parent()?;
    let mut tests = Vec::new();
    let mut finds_them = false;
    for list in lists.iter().filter(|list| list.starts_with(root)) {
        let Some(text) = read(list) else { continue };
        finds_them |= ["gtest_discover_tests", "gtest_add_tests", "catch_discover_tests", "doctest_discover_tests"].iter().any(|word| text.contains(word));
        tests.extend(NAMED.captures_iter(&text).map(|named| {
            let at = named.get(1).map_or(0, |name| name.start());
            case(&named[1], "", list, text[..at].matches('\n').count() + 1)
        }));
    }
    if finds_them {
        tests.extend(sources.iter().filter(|source| source.starts_with(root)).filter_map(|source| Some(cpp_tests_in(&read(source)?, source))).flatten());
    }
    Some(TestProject {
        id: format!("{}#ctest", root.to_string_lossy().replace('\\', "/")),
        name: root.file_name().map_or_else(|| "CMake".to_owned(), |name| name.to_string_lossy().into_owned()),
        kind: TestKind::CTest,
        root: root.to_path_buf(),
        manifest: root.join("CMakeLists.txt"),
        tests,
    })
}

fn case(name: &str, suite: &str, file: &Path, line: usize) -> TestCase {
    let short = name.strip_prefix(suite).map_or(name, |rest| rest.trim_start_matches('.'));
    TestCase { full_name: name.to_owned(), suite: suite.to_owned(), name: short.to_owned(), scene: None, file: Some(file.to_path_buf()), line }
}

/// `TEST(Cart, Adds)` is `Cart.Adds`, `TEST_CASE("a cart adds")` has its name already.
#[must_use]
pub fn cpp_tests_in(source: &str, file: &Path) -> Vec<TestCase> {
    static MACRO: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"^\s*(?:(?:TEST|TEST_F|TEST_P|TYPED_TEST)\s*\(\s*(\w+)\s*,\s*(\w+)\s*\)|(TEST_CASE|SCENARIO)\s*\(\s*"((?:[^"\\]|\\.)*)")"#).expect("a pattern of a test")
    });
    let of_line = |(at, line): (usize, &str)| {
        let found = MACRO.captures(line)?;
        Some(match (found.get(1), found.get(2)) {
            (Some(suite), Some(name)) => case(&format!("{}.{}", suite.as_str(), name.as_str()), suite.as_str(), file, at + 1),
            _ if &found[3] == "SCENARIO" => case(&format!("Scenario: {}", &found[4]), "", file, at + 1),
            _ => case(&found[4], "", file, at + 1),
        })
    };
    source.lines().enumerate().filter_map(of_line).collect()
}

/// Builds and runs these tests, or all. Without a folder of an earlier build it makes `build`.
pub fn ctest_commands(project: &TestProject, names: Option<&[String]>, reports: &Path) -> Result<Vec<PlannedCommand>, String> {
    if locate_on_path("ctest").is_none() {
        return Err("CMake is required to run these tests.".to_owned());
    }
    let root = project.root.as_path();
    let made = cmake_folder(root);
    let first = Preparation::of(root, false);
    let into = made.as_ref().unwrap_or(&first.into).to_string_lossy().into_owned();
    let words = |all: &[&str]| all.iter().map(|&word| word.to_owned()).collect::<Vec<_>>();
    let mut commands = Vec::new();
    if made.is_none() {
        commands.push(PlannedCommand::new("cmake", first.arguments(&into), root).needed());
    }
    commands.push(PlannedCommand::new("cmake", words(&["--build", &into, "--config", "Debug"]), root).needed());
    let report = reports.join(format!("ctest-{}.xml", std::process::id()));
    let mut args = words(&["--test-dir", &into, "-C", "Debug", "--output-on-failure", "--output-junit", &report.to_string_lossy()]);
    if let Some(names) = names {
        args.extend(["-R".to_owned(), format!("^({})$", names.iter().map(|name| for_cmake(name)).collect::<Vec<_>>().join("|"))]);
    }
    commands.push(PlannedCommand::new("ctest", args, root).with_report(Report::Junit(report)));
    Ok(commands)
}

/// A name in the expressions of CMake, which know fewer letters with a meaning.
fn for_cmake(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for letter in name.chars() {
        if r".*+?^$()[]|\".contains(letter) {
            out.push('\\');
        }
        out.push(letter);
    }
    out
}

/// What CTest writes: the reason stands in what the test has printed.
#[must_use]
pub fn ctest_result(case: super::junit::Case, root: &Path) -> ParsedResult {
    let mut result = case.result;
    if result.outcome == TestOutcome::Failed && !result.printed.is_empty() {
        let printed = std::mem::take(&mut result.printed);
        // GoogleTest says a lot around it.
        let is_frame = |line: &&str| ["[====", "[----", "[ RUN", "[  PASSED", "Running main()", "Note: Google Test filter"].iter().any(|word| line.starts_with(word));
        result.message = printed.lines().filter(|line| !is_frame(line)).collect::<Vec<_>>().join("\n").trim().to_owned();
        result.frames = extract_frames(&result.message, root).into_iter().filter(|frame| frame.file.as_ref().is_some_and(|file| file.is_file())).collect();
    }
    ParsedResult { name: case.name, result }
}

// ---------------------------------------------------------------------------------------------
// D
// ---------------------------------------------------------------------------------------------

/// The packages with tests. A file belongs to the nearest `dub.json` or `dub.sdl` above it.
#[must_use]
pub fn dub_projects(workspace: &Path, files: &[PathBuf], read: impl Fn(&Path) -> Option<String>) -> Vec<TestProject> {
    let manifest = |folder: &Path| ["dub.json", "dub.sdl"].map(|name| folder.join(name)).into_iter().find(|file| file.is_file());
    let mut by_package: BTreeMap<PathBuf, Vec<TestCase>> = BTreeMap::new();
    for file in files {
        let mut above = file.ancestors().skip(1).take_while(|folder| folder.starts_with(workspace));
        let Some(root) = above.find(|folder| manifest(folder).is_some()) else { continue };
        let Some(source) = read(file) else { continue };
        by_package.entry(root.to_path_buf()).or_default().extend(d_tests_in(&source, file, root));
    }
    let project = |(root, tests): (PathBuf, Vec<TestCase>)| TestProject {
        id: format!("{}#dub", root.to_string_lossy().replace('\\', "/")),
        name: root.file_name().map_or_else(|| "D".to_owned(), |name| name.to_string_lossy().into_owned()),
        kind: TestKind::D,
        manifest: manifest(&root).unwrap_or_else(|| root.clone()),
        root,
        tests,
    };
    by_package.into_iter().map(project).collect()
}

/// The `unittest` blocks of a file. One has a name if `@("name")` stands before it, and else it is called by its number.
#[must_use]
pub fn d_tests_in(source: &str, file: &Path, root: &Path) -> Vec<TestCase> {
    static BLOCK: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"^\s*(?:@\("([^"]+)"\)\s*)?(?:(?:@?\w+|@\w+\([^)]*\))\s+)*unittest\s*(?:\{.*)?$"#).expect("a pattern of a test")
    });
    static NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"^\s*@\("([^"]+)"\)\s*$"#).expect("a pattern of a name"));
    let shown = file.strip_prefix(root).unwrap_or(file).to_string_lossy().replace('\\', "/");
    let mut name_above = None;
    let mut found: Vec<TestCase> = Vec::new();
    for (at, line) in source.lines().enumerate() {
        if let Some(block) = BLOCK.captures(line) {
            let name = block.get(1).map(|name| name.as_str().to_owned()).or_else(|| name_above.take());
            let name = name.unwrap_or_else(|| format!("unittest {}", found.len() + 1));
            found.push(TestCase { full_name: format!("{shown}::{name}"), suite: shown.clone(), name, scene: None, file: Some(file.to_path_buf()), line: at + 1 });
        } else {
            name_above = NAME.captures(line).map(|name| name[1].to_owned());
        }
    }
    found
}

/// `dub test` runs all blocks of a package. There is no way to ask for one.
#[must_use]
pub fn dub_commands(project: &TestProject) -> Vec<PlannedCommand> {
    vec![PlannedCommand::new("dub", vec!["test".to_owned()], &project.root)]
}

/// What the output says of the blocks, once it is over. A module stops at its first block that fails.
#[must_use]
pub fn dub_results(output: &[String], exit: Option<i32>, known: &[TestCase]) -> Vec<ParsedResult> {
    // `core.exception.AssertError@source/app.d(10): 3 is not 4`, or without the kind of the error.
    static FAILED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:[\w.]+@)?(\S.*?\.di?)\((\d+)\):\s*(?:\[unittest\]\s*)?(.*)$").expect("a pattern of a failure"));
    static MAIN_FILE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"Excluding main source file (.+?) from test").expect("a pattern of the main file"));
    let result = |test: &TestCase, outcome| ParsedResult { name: test.full_name.clone(), result: TestResult::new(outcome) };
    // dub builds the tests without the file that has `main`, and says so. Its blocks never run, also with exit code 0.
    let left_out = output.iter().find_map(|line| MAIN_FILE.captures(line)).map(|found| found[1].replace('\\', "/"));
    let is_left_out = |test: &&TestCase| left_out.as_ref().is_some_and(|file| *file == test.suite || file.ends_with(&format!("/{}", test.suite)));
    let (never_ran, known): (Vec<&TestCase>, Vec<&TestCase>) = known.iter().partition(is_left_out);
    let mut results: Vec<ParsedResult> = never_ran.into_iter().map(|test| result(test, TestOutcome::Skipped)).collect();
    for skipped in &mut results {
        skipped.result.message = "dub test leaves out the main source file. Move this test to another module.".to_owned();
    }
    if exit == Some(0) {
        results.extend(known.iter().copied().map(|test| result(test, TestOutcome::Passed)));
        return results;
    }
    let mut stopped: Vec<(&str, usize)> = Vec::new();
    for line in output {
        let Some(failed) = FAILED.captures(line.trim_end()) else { continue };
        let (file, at) = (failed[1].replace('\\', "/"), failed[2].parse::<usize>().unwrap_or(0));
        let in_file = known.iter().copied().filter(|test| file == test.suite || file.ends_with(&format!("/{}", test.suite)));
        let Some(test) = in_file.filter(|test| test.line <= at).last() else { continue };
        // The compiler says its errors in the same form, but then no test ran at all.
        if failed[3].starts_with("Error:") || stopped.iter().any(|(suite, _)| *suite == test.suite) {
            continue;
        }
        let mut it = result(test, TestOutcome::Failed);
        it.result.message = failed[3].trim().to_owned();
        it.result.frames = vec![StackFrame { text: format!("{}:{at}", test.suite), file: test.file.clone(), line: at }];
        stopped.push((&test.suite, test.line));
        results.push(it);
    }
    if !stopped.is_empty() {
        let ran = |test: &&TestCase| stopped.iter().all(|(suite, line)| *suite != test.suite || test.line < *line);
        results.extend(known.iter().copied().filter(ran).map(|test| result(test, TestOutcome::Passed)));
    }
    results
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::junit;

    #[test]
    fn the_tests_of_cmake_are_found_in_its_files_and_the_sources() {
        let lists = [PathBuf::from("shop/CMakeLists.txt"), PathBuf::from("shop/tests/CMakeLists.txt")];
        let sources = [PathBuf::from("shop/tests/cart_test.cc")];
        let read = |path: &Path| {
            Some(match path.to_string_lossy().replace('\\', "/").as_str() {
                "shop/CMakeLists.txt" => "enable_testing()\nadd_test(NAME smoke COMMAND shop --version)\n",
                "shop/tests/CMakeLists.txt" => "gtest_discover_tests(cart_test)\nadd_test(NAME ${name} COMMAND x)\n",
                _ => "TEST(Cart, Adds) {\n}\nTEST_F(CartTest, IsEmpty)\nTEST_CASE(\"a cart (new) adds\", \"[cart]\") {}\n",
            }.to_owned())
        };
        let project = cmake_project(&lists, &sources, read).expect("a project");
        let found: Vec<(&str, &str, usize)> = project.tests.iter().map(|test| (test.full_name.as_str(), test.name.as_str(), test.line)).collect();
        assert_eq!(found, [("smoke", "smoke", 2), ("Cart.Adds", "Adds", 1), ("CartTest.IsEmpty", "IsEmpty", 3), ("a cart (new) adds", "a cart (new) adds", 4)]);
        assert_eq!(for_cmake("a cart (new).x"), r"a cart \(new\)\.x");
    }

    #[test]
    fn a_failure_of_ctest_is_what_the_test_has_printed() {
        let text = "<testsuite><testcase name=\"Cart.Adds\" classname=\"Cart.Adds\" time=\"0.01\" status=\"fail\"><failure message=\"Failed\"/><system-out>[ RUN      ] Cart.Adds\n\
            cart_test.cc:12: Failure\nExpected equality of these values:\n  3\n  4\n[  FAILED  ] Cart.Adds (0 ms)</system-out></testcase></testsuite>";
        let result = ctest_result(junit::read(text, Path::new("shop")).remove(0), Path::new("shop"));
        assert_eq!(result.name, "Cart.Adds");
        assert!(result.result.message.starts_with("cart_test.cc:12: Failure\nExpected equality"), "{}", result.result.message);
    }

    #[test]
    fn a_block_of_d_fails_by_its_line() {
        let source = "module app;\n\nunittest {\n    assert(1 == 1);\n}\n\n@(\"a cart adds\")\n@safe unittest\n{\n    assert(add(1, 2) == 4);\n}\n\npure nothrow unittest { }\nvoid runsUnittest() {}\n";
        let tests = d_tests_in(source, Path::new("shop/source/app.d"), Path::new("shop"));
        let found: Vec<(&str, usize)> = tests.iter().map(|test| (test.full_name.as_str(), test.line)).collect();
        assert_eq!(found, [("source/app.d::unittest 1", 3), ("source/app.d::a cart adds", 8), ("source/app.d::unittest 3", 13)]);
        let lines = ["core.exception.AssertError@source\\app.d(10): unittest failure".to_owned(), "1/1 modules FAILED unittests".to_owned()];
        let all = dub_results(&lines, Some(1), &tests);
        let of = |name: &str| all.iter().find(|it| it.name.ends_with(name)).map(|it| it.result.outcome);
        assert_eq!((of("a cart adds"), of("unittest 1"), of("unittest 3")), (Some(TestOutcome::Failed), Some(TestOutcome::Passed), None));
        assert_eq!(dub_results(&[], Some(0), &tests).len(), 3);
        let left_out = ["Excluding main source file source/app.d from test.".to_owned()];
        assert!(dub_results(&left_out, Some(0), &tests).iter().all(|test| test.result.outcome == TestOutcome::Skipped));
        // It wasn't even built.
        assert!(dub_results(&["source/app.d(10): Error: undefined identifier `add`".to_owned()], Some(2), &tests).is_empty());
    }
}
