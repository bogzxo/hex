//! Tests of Java, which JUnit or TestNG runs by way of Maven or Gradle. Both leave their results in files of a folder.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use super::model::{StackFrame, TestCase, TestKind, TestProject};
use super::runners::{ParsedResult, PlannedCommand, Report};
use crate::tools::catalog::locate_on_path;

const GRADLE: [&str; 2] = ["build.gradle", "build.gradle.kts"];

/// Whether a file holds tests, by where it lies and what it is called.
#[must_use]
pub fn may_have_tests(path: &Path) -> bool {
    let is_java = path.extension().is_some_and(|ending| ending == "java");
    let shown = path.to_string_lossy().replace('\\', "/");
    let stem = path.file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default();
    is_java && (shown.contains("/src/test/") || shown.starts_with("src/test/") || ["Test", "Tests", "IT"].iter().any(|word| stem.ends_with(word)) || stem.starts_with("Test"))
}

/// The modules with tests. A file belongs to the nearest `pom.xml` or `build.gradle` above it.
#[must_use]
pub fn projects(workspace: &Path, files: &[PathBuf], read: impl Fn(&Path) -> Option<String>) -> Vec<TestProject> {
    let mut by_module: BTreeMap<PathBuf, Vec<TestCase>> = BTreeMap::new();
    let manifest = |folder: &Path| ["pom.xml"].iter().chain(&GRADLE).map(|name| folder.join(name)).find(|file| file.is_file());
    for file in files {
        let mut above = file.ancestors().skip(1).take_while(|folder| folder.starts_with(workspace));
        let Some(root) = above.find(|folder| manifest(folder).is_some()) else { continue };
        let Some(source) = read(file) else { continue };
        by_module.entry(root.to_path_buf()).or_default().extend(tests_in(&source, file));
    }
    let project = |(root, tests): (PathBuf, Vec<TestCase>)| TestProject {
        id: format!("{}#java", root.to_string_lossy().replace('\\', "/")),
        name: root.file_name().map_or_else(|| "Java".to_owned(), |name| name.to_string_lossy().into_owned()),
        kind: TestKind::Java,
        manifest: manifest(&root).unwrap_or_else(|| root.clone()),
        root,
        tests,
    };
    by_module.into_iter().map(project).collect()
}

/// The tests of a file, `com.shop.CartTest.adds`. A class in another one is `CartTest$Empty`, as in the reports.
#[must_use]
pub fn tests_in(source: &str, file: &Path) -> Vec<TestCase> {
    static PACKAGE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^\s*package\s+([\w.]+)\s*;").expect("a pattern of a package"));
    static CLASS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\s*)(?:@\w+(?:\([^)]*\))?\s+)*(?:(?:public|protected|private|static|final|abstract)\s+)*(?:class|record|interface)\s+(\w+)").expect("a pattern of a class"));
    static MARK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*@(?:Test|ParameterizedTest|RepeatedTest|TestFactory|TestTemplate)\b").expect("a pattern of a mark"));
    static METHOD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*(?:@\w+(?:\([^)]*\))?\s+)*(?:(?:public|protected|private|static|final|synchronized)\s+)*[\w.<>\[\], ?]+\s+(\w+)\s*\(").expect("a pattern of a method"));
    let package = PACKAGE.captures(source).map(|found| format!("{}.", &found[1])).unwrap_or_default();
    let mut classes: Vec<(usize, String)> = Vec::new();
    let mut marked = false;
    let mut found = Vec::new();
    for (at, line) in source.lines().enumerate() {
        if let Some(class) = CLASS.captures(line) {
            let indent = class[1].len();
            classes.retain(|(other, _)| *other < indent);
            classes.push((indent, class[2].to_owned()));
            marked = false;
            continue;
        }
        marked |= MARK.is_match(line);
        // The mark may stand in the line of the method, and other marks between the two.
        let Some(method) = METHOD.captures(line).filter(|_| marked) else { continue };
        let class = classes.iter().map(|(_, name)| name.as_str()).collect::<Vec<_>>().join("$");
        let (suite, name) = (format!("{package}{class}"), method[1].to_owned());
        found.push(TestCase { full_name: format!("{suite}.{name}"), suite, name, scene: None, file: Some(file.to_path_buf()), line: at + 1 });
        marked = false;
    }
    found
}

/// A project may bring the very version of its tool along, as a script in the folder of the module or further up.
#[must_use]
pub fn tool(folder: &Path, script: &str, otherwise: &str) -> String {
    let name = if cfg!(windows) { format!("{script}.{}", if script == "mvnw" { "cmd" } else { "bat" }) } else { script.to_owned() };
    let found = folder.ancestors().map(|folder| folder.join(&name)).find(|path| path.is_file());
    found.map_or_else(|| otherwise.to_owned(), |path| path.to_string_lossy().into_owned())
}

/// The command for these tests, or for all.
pub fn commands(project: &TestProject, names: Option<&[String]>) -> Result<Vec<PlannedCommand>, String> {
    let root = project.root.as_path();
    let mut by_class: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (class, method) in names.unwrap_or_default().iter().filter_map(|name| name.rsplit_once('.')) {
        by_class.entry(class).or_default().push(method);
    }
    let is_gradle = GRADLE.iter().any(|name| project.manifest.ends_with(name));
    let (program, args, folder) = if is_gradle {
        // Without `cleanTest` it doesn't run what it ran before.
        let mut args: Vec<String> = ["cleanTest", "test", "--continue", "--console=plain"].map(str::to_owned).to_vec();
        for (class, methods) in &by_class {
            args.extend(methods.iter().flat_map(|method| ["--tests".to_owned(), format!("{class}.{method}")]));
        }
        (tool(root, "gradlew", "gradle"), args, "build/test-results/test")
    } else {
        let mut args = vec!["-B".to_owned(), "test".to_owned()];
        // A module that needs others is built from the outermost folder, with those it needs.
        let top = root.ancestors().skip(1).take_while(|folder| folder.join("pom.xml").is_file()).last();
        if let Some(top) = top
            && let Ok(module) = root.strip_prefix(top)
        {
            args.extend(["-f".to_owned(), top.join("pom.xml").to_string_lossy().into_owned(), "-pl".to_owned(), module.to_string_lossy().replace('\\', "/"), "-am".to_owned()]);
        }
        if !by_class.is_empty() {
            let wanted = by_class.iter().map(|(class, methods)| format!("{class}#{}", methods.join("+"))).collect::<Vec<_>>().join(",");
            // The modules that are built along with it don't have these tests.
            args.extend([format!("-Dtest={wanted}"), "-Dsurefire.failIfNoSpecifiedTests=false".to_owned(), "-DfailIfNoTests=false".to_owned()]);
        }
        (tool(root, "mvnw", "mvn"), args, "target/surefire-reports")
    };
    if locate_on_path(&program).is_none() {
        return Err(format!("{program} is required to run the tests of {}.", project.name));
    }
    Ok(vec![PlannedCommand::new(program, args, root).with_report(Report::JunitFolder(root.join(folder)))])
}

/// Lets the program that runs the tests wait until a debugger comes to `port`. Gradle only does that at a port of its own choice, unless
/// a script in the file `script` tells it.
pub fn waiting(mut command: PlannedCommand, port: u16, script: &Path) -> std::io::Result<PlannedCommand> {
    if command.args.iter().any(|arg| arg == "cleanTest") {
        let says = format!("allprojects {{\n    tasks.withType(Test).configureEach {{\n        debugOptions {{\n            enabled = true\n            server = true\n            suspend = true\n            port = {port}\n        }}\n    }}\n}}\n");
        std::fs::write(script, says)?;
        // What the test program says when it begins to wait is only shown with this.
        command.args.extend(["--init-script".to_owned(), script.to_string_lossy().into_owned(), "--info".to_owned()]);
    } else {
        command.args.push(format!("-Dmaven.surefire.debug=-agentlib:jdwp=transport=dt_socket,server=y,suspend=y,address=127.0.0.1:{port}"));
    }
    Ok(command)
}

/// Whether a Java program waits for its debugger at `port`, by a line that it wrote. Maven holds that line back until its end, so
/// without one the port is looked at. It isn't connected to, as the program would take that for the debugger.
#[must_use]
pub fn is_waiting(line: Option<&str>, port: u16) -> bool {
    let Some(line) = line else {
        return std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port)).is_err_and(|why| why.kind() == std::io::ErrorKind::AddrInUse);
    };
    line.split_once("Listening for transport dt_socket at address: ").is_some_and(|(_, address)| address.trim().rsplit(':').next() == Some(&port.to_string()))
}

/// A result under the name that the test has here.
#[must_use]
pub fn result_of(case: super::junit::Case, project: &TestProject) -> ParsedResult {
    let mut result = case.result;
    for frame in &mut result.frames {
        place(frame, project);
    }
    // Only what is code of the project, a stack has dozens of others.
    result.frames.retain(|frame| frame.file.is_some());
    // `adds()` in Gradle, `adds(int)[1]` for one with values.
    let name = case.name;
    ParsedResult { name: format!("{}.{name}", case.class), result }
}

/// The name without the values that the test ran with.
#[must_use]
pub fn without_values(name: &str) -> &str {
    let end = name.find(['(', '[', '{']).filter(|end| *end > 0).unwrap_or(name.len());
    name[..end].trim_end()
}

/// Finds the file of `at com.shop.Cart.add(Cart.java:12)`, which has only its name.
fn place(frame: &mut StackFrame, project: &TestProject) {
    let line = frame.text.trim();
    let class = line.strip_prefix("at ").and_then(|rest| rest.split('(').next()).unwrap_or_default();
    let class = class.rsplit('/').next().unwrap_or(class);
    let name = frame.file.take().and_then(|file| file.file_name().map(PathBuf::from));
    let Some(name) = name else { return };
    let packages = class.split('.').rev().skip(2).collect::<Vec<_>>().into_iter().rev().collect::<PathBuf>();
    let folders = ["src/test/java", "src/main/java", "src"].map(|folder| project.root.join(folder).join(&packages).join(&name));
    let found = folders.into_iter().find(|path| path.is_file());
    frame.file = found.or_else(|| project.tests.iter().filter_map(|test| test.file.as_ref()).find(|file| file.ends_with(&name)).cloned());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::junit;

    const SOURCE: &str = "package com.shop;\n\nimport org.junit.jupiter.api.*;\n\nclass CartTest {\n    @Test\n    @DisplayName(\"adds two\")\n    void adds() {\n        helper();\n    }\n\n    void helper() {}\n\n    @ParameterizedTest\n    @ValueSource(ints = {1, 2})\n    void doubles(int a) {}\n\n    @Nested\n    class Empty {\n        @Test public void hasNothing() throws Exception {}\n    }\n}\n";

    fn project(root: &Path, manifest: &str) -> TestProject {
        let file = root.join("src/test/java/com/shop/CartTest.java");
        TestProject { id: String::new(), name: "shop".to_owned(), kind: TestKind::Java, root: root.to_path_buf(), manifest: root.join(manifest), tests: tests_in(SOURCE, &file) }
    }

    #[test]
    fn a_test_waits_for_its_debugger_at_the_port_it_is_given() {
        let folder = tempfile::tempdir().unwrap();
        let script = folder.path().join("waits.gradle");
        let maven = waiting(PlannedCommand::new("mvn", vec!["-B".to_owned(), "test".to_owned()], folder.path()), 50123, &script).unwrap();
        assert!(maven.args.last().unwrap().ends_with("suspend=y,address=127.0.0.1:50123") && !script.exists());
        let gradle = waiting(PlannedCommand::new("gradle", vec!["cleanTest".to_owned(), "test".to_owned()], folder.path()), 50123, &script).unwrap();
        assert!(gradle.args.contains(&script.to_string_lossy().into_owned()));
        assert!(std::fs::read_to_string(&script).unwrap().contains("port = 50123"));
        assert!(is_waiting(Some("[INFO] Listening for transport dt_socket at address: 50123"), 50123));
        assert!(is_waiting(Some("Listening for transport dt_socket at address: 127.0.0.1:50123 "), 50123));
        assert!(!is_waiting(Some("Listening for transport dt_socket at address: 5005"), 50123));
        let listens = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listens.local_addr().unwrap().port();
        assert!(is_waiting(None, port));
        drop(listens);
        assert!(!is_waiting(None, port));
    }

    #[test]
    fn marked_methods_are_tests() {
        let found: Vec<(String, usize)> = project(Path::new("shop"), "pom.xml").tests.into_iter().map(|test| (test.full_name, test.line)).collect();
        let one = |name: &str, line| (format!("com.shop.{name}"), line);
        assert_eq!(found, [one("CartTest.adds", 8), one("CartTest.doubles", 16), one("CartTest$Empty.hasNothing", 20)]);
        assert!(may_have_tests(Path::new("shop/src/test/java/A.java")) && may_have_tests(Path::new("CartTest.java")) && !may_have_tests(Path::new("src/main/java/Cart.java")));
    }

    #[test]
    fn a_result_leads_back_to_its_test_and_the_code() {
        let root = tempfile::tempdir().expect("a folder");
        let main = root.path().join("src/main/java/com/shop/Cart.java");
        std::fs::create_dir_all(main.parent().expect("a parent")).expect("a folder");
        std::fs::write(&main, "").expect("written");
        let text = "<testsuite name=\"com.shop.CartTest\"><testcase name=\"doubles(int)[2]\" classname=\"com.shop.CartTest\" time=\"0.1\"><failure message=\"expected: &lt;4&gt; but was: &lt;5&gt;\">\
            org.opentest4j.AssertionFailedError: x\n\tat org.junit.jupiter.api.Assertions.fail(Assertions.java:39)\n\tat app//com.shop.Cart.twice(Cart.java:12)\n\tat com.shop.CartTest.doubles(CartTest.java:16)</failure></testcase></testsuite>";
        let project = project(root.path(), "pom.xml");
        let result = result_of(junit::read(text, root.path()).remove(0), &project);
        assert_eq!((result.name.as_str(), without_values(&result.name)), ("com.shop.CartTest.doubles(int)[2]", "com.shop.CartTest.doubles"));
        let places: Vec<_> = result.result.frames.iter().map(|frame| (frame.file.clone(), frame.line)).collect();
        assert_eq!(places, [(Some(main), 12), (project.tests[0].file.clone(), 16)]);
    }

    #[test]
    fn only_the_wanted_tests_are_asked_for() {
        let root = tempfile::tempdir().expect("a folder");
        for script in ["mvnw", "mvnw.cmd", "gradlew", "gradlew.bat"] {
            std::fs::write(root.path().join(script), "").expect("written");
        }
        let names = ["com.shop.CartTest.adds".to_owned(), "com.shop.CartTest.doubles".to_owned()];
        let args = |manifest: &str| commands(&project(root.path(), manifest), Some(&names)).expect("a command")[0].args.join(" ");
        assert_eq!(args("pom.xml"), "-B test -Dtest=com.shop.CartTest#adds+doubles -Dsurefire.failIfNoSpecifiedTests=false -DfailIfNoTests=false");
        assert_eq!(args("build.gradle.kts"), "cleanTest test --continue --console=plain --tests com.shop.CartTest.adds --tests com.shop.CartTest.doubles");
    }
}
