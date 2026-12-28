//! Tests of Go. `go test -json` says in a line of JSON what each of them does.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;
use serde::Deserialize;

use super::model::{TestCase, TestKind, TestOutcome, TestProject, TestResult};
use super::runners::{ParsedResult, PlannedCommand, extract_frames};

/// One line of the output.
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Event {
    action: String,
    #[serde(default)]
    package: String,
    test: Option<String>,
    elapsed: Option<f64>,
    output: Option<String>,
}

/// The modules with tests. A file belongs to the nearest `go.mod` above it.
#[must_use]
pub fn projects(workspace: &Path, files: &[PathBuf], read: impl Fn(&Path) -> Option<String>) -> Vec<TestProject> {
    let mut by_module: BTreeMap<PathBuf, Vec<TestCase>> = BTreeMap::new();
    for file in files {
        let mut above = file.ancestors().skip(1).take_while(|folder| folder.starts_with(workspace));
        let Some(root) = above.find(|folder| folder.join("go.mod").is_file()) else { continue };
        let Some(source) = read(file) else { continue };
        by_module.entry(root.to_path_buf()).or_default().extend(tests_in(&source, file, root));
    }
    let project = |(root, tests): (PathBuf, Vec<TestCase>)| TestProject {
        id: format!("{}#go", root.to_string_lossy().replace('\\', "/")),
        name: module_of(&root),
        kind: TestKind::Go,
        manifest: root.join("go.mod"),
        root,
        tests,
    };
    by_module.into_iter().map(project).collect()
}

/// The name of a module, which its packages begin with.
fn module_of(root: &Path) -> String {
    let text = std::fs::read_to_string(root.join("go.mod")).unwrap_or_default();
    let name = text.lines().find_map(|line| line.trim().strip_prefix("module ")).map(|name| name.trim().trim_matches('"').to_owned());
    name.unwrap_or_else(|| root.file_name().map_or_else(|| "Go".to_owned(), |name| name.to_string_lossy().into_owned()))
}

/// The folder of a package below the module, `.` for the module itself.
fn folder_of(package: &str, module: &str) -> String {
    match package.strip_prefix(module) {
        Some("") => ".".to_owned(),
        Some(rest) => rest.trim_start_matches('/').to_owned(),
        None => package.to_owned(),
    }
}

/// The tests of a file, each named by the folder of its package.
#[must_use]
pub fn tests_in(source: &str, file: &Path, root: &Path) -> Vec<TestCase> {
    static FUNCTION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^func ((?:Test|Example|Fuzz)(?:[^a-z\s(]\w*)?)\(").expect("a pattern of a test"));
    let folder = file.parent().and_then(|folder| folder.strip_prefix(root).ok()).map(|folder| folder.to_string_lossy().replace('\\', "/")).unwrap_or_default();
    let folder = if folder.is_empty() { ".".to_owned() } else { folder };
    let test = |(at, line): (usize, &str)| {
        let name = FUNCTION.captures(line)?[1].to_owned();
        // It prepares the others and is none itself.
        (name != "TestMain").then(|| TestCase {
            full_name: format!("{folder}::{name}"),
            suite: folder.clone(),
            name,
            scene: None,
            file: Some(file.to_path_buf()),
            line: at + 1,
        })
    };
    source.lines().enumerate().filter_map(test).collect()
}

/// The command for these tests, or for all.
#[must_use]
pub fn commands(project: &TestProject, names: Option<&[String]>) -> Vec<PlannedCommand> {
    let mut args = vec!["test".to_owned(), "-json".to_owned()];
    match names {
        None => args.push("./...".to_owned()),
        Some(names) => {
            let split = names.iter().filter_map(|name| name.split_once("::"));
            let (folders, tests): (BTreeSet<&str>, BTreeSet<&str>) = split.map(|(folder, test)| (folder, test.split('/').next().unwrap_or(test))).unzip();
            args.extend(["-run".to_owned(), format!("^(?:{})$", tests.into_iter().collect::<Vec<_>>().join("|"))]);
            args.extend(folders.into_iter().map(|folder| if folder == "." { ".".to_owned() } else { format!("./{folder}") }));
        }
    }
    vec![PlannedCommand::new("go", args, &project.root)]
}

/// Reads the output, with what each test has said so far.
pub struct Reader {
    module: String,
    said: HashMap<String, String>,
}

impl Reader {
    #[must_use]
    pub fn new(root: &Path) -> Self {
        Self { module: module_of(root), said: HashMap::new() }
    }

    /// The test that is over with this line.
    pub fn feed(&mut self, line: &str, root: &Path) -> Option<ParsedResult> {
        let event: Event = read(line)?;
        let folder = folder_of(&event.package, &self.module);
        let name = format!("{folder}::{}", event.test?);
        if let Some(output) = event.output {
            self.said.entry(name).or_default().push_str(&output);
            return None;
        }
        let outcome = match event.action.as_str() {
            "pass" => TestOutcome::Passed,
            "fail" => TestOutcome::Failed,
            "skip" => TestOutcome::Skipped,
            _ => return None,
        };
        let mut result = TestResult::new(outcome);
        result.duration = event.elapsed.map(Duration::from_secs_f64);
        let said = self.said.remove(&name).unwrap_or_default();
        if outcome != TestOutcome::Passed {
            let is_frame = |line: &&str| ["=== ", "--- "].iter().any(|word| line.trim_start().starts_with(word));
            let kept: Vec<&str> = said.lines().filter(|line| !is_frame(line)).map(str::trim_end).collect();
            result.message = kept.join("\n").trim().to_owned();
            // Files are named without their folder there.
            result.frames = extract_frames(&result.message, &root.join(&folder)).into_iter().filter(|frame| frame.file.is_some()).collect();
        }
        Some(ParsedResult { name, result })
    }
}

/// A line of the output as somebody reads it, none for one that only counts for programs.
#[must_use]
pub fn shown(line: &str) -> Option<String> {
    match read(line) {
        Some(event) => event.output.map(|text| text.trim_end().to_owned()).filter(|text| !text.is_empty()),
        None => Some(line.to_owned()),
    }
}

fn read(line: &str) -> Option<Event> {
    line.starts_with('{').then(|| serde_json::from_str(line).ok()).flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tests_of_a_module_are_found_and_asked_for() {
        let root = tempfile::tempdir().expect("a folder");
        let root = root.path();
        std::fs::create_dir_all(root.join("cart")).expect("a folder");
        std::fs::write(root.join("go.mod"), "module example.com/shop\n\ngo 1.24\n").expect("written");
        let files = [root.join("cart/cart_test.go"), root.join("shop_test.go")];
        std::fs::write(&files[0], "package cart\n\nfunc TestMain(m *testing.M) {}\nfunc TestAdds(t *testing.T) {\n}\nfunc Testing() {}\nfunc FuzzPrice(f *testing.F) {}\n").expect("written");
        std::fs::write(&files[1], "package shop\nfunc Test_opens(t *testing.T) {}\n").expect("written");
        let project = projects(root, &files, |path| std::fs::read_to_string(path).ok()).remove(0);
        assert_eq!(project.name, "example.com/shop");
        let found: Vec<(&str, usize)> = project.tests.iter().map(|test| (test.full_name.as_str(), test.line)).collect();
        assert_eq!(found, [("cart::TestAdds", 4), ("cart::FuzzPrice", 7), (".::Test_opens", 2)]);
        let args = |names: Option<&[String]>| commands(&project, names)[0].args.join(" ");
        assert_eq!(args(None), "test -json ./...");
        assert_eq!(args(Some(&["cart::TestAdds/two".to_owned(), ".::Test_opens".to_owned()])), "test -json -run ^(?:TestAdds|Test_opens)$ . ./cart");

        let mut reader = Reader::new(root);
        let lines = [
            r#"{"Action":"run","Package":"example.com/shop/cart","Test":"TestAdds"}"#,
            r#"{"Action":"output","Package":"example.com/shop/cart","Test":"TestAdds","Output":"=== RUN   TestAdds\n"}"#,
            r#"{"Action":"output","Package":"example.com/shop/cart","Test":"TestAdds","Output":"    cart_test.go:5: got 3, want 2\n"}"#,
            r#"{"Action":"output","Package":"example.com/shop/cart","Test":"TestAdds","Output":"--- FAIL: TestAdds (0.01s)\n"}"#,
        ];
        assert!(lines.iter().all(|line| reader.feed(line, root).is_none()));
        let failed = reader.feed(r#"{"Action":"fail","Package":"example.com/shop/cart","Test":"TestAdds","Elapsed":0.01}"#, root).expect("a result");
        assert_eq!((failed.name.as_str(), failed.result.message.as_str()), ("cart::TestAdds", "cart_test.go:5: got 3, want 2"));
        assert_eq!((failed.result.frames[0].file.as_deref(), failed.result.frames[0].line), (Some(root.join("cart/cart_test.go").as_path()), 5));
        assert_eq!(shown(lines[2]).as_deref(), Some("    cart_test.go:5: got 3, want 2"));
        assert_eq!((shown(lines[0]), shown("go: downloading").as_deref()), (None, Some("go: downloading")));
    }
}
