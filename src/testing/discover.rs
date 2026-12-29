//! Test discovery (C# `DotnetTests.Discover`, `HexTestExplorer.Python`, `.CTest`): the tests are
//! found by reading the source, so nothing is built or run and it is cheap enough for a
//! background thread. Rust (`#[test]`), .NET (`[Fact]`, `[Theory]`, `[Test]`, `[TestMethod]`),
//! Python (`test_*` functions, `Test*` and `TestCase` classes) and HIDL (`test_*` functions of any script). What
//! belongs to JavaScript, Go, Java, C++ and D stands in their own modules.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use regex::Regex;

use super::model::{TestCase, TestKind, TestProject};
use super::{go, java, javascript, native};

/// Folders no test is looked for in.
const SKIPPED_DIRS: &[&str] = &[
    ".git",
    ".hg",
    ".svn",
    "target",
    "node_modules",
    "bin",
    "obj",
    ".venv",
    "venv",
    "env",
    "__pycache__",
    ".tox",
    ".mypy_cache",
    ".pytest_cache",
    "dist",
    "build",
    ".vs",
    ".idea",
    ".hex",
    ".cache",
    "site-packages",
];
/// How deep below a workspace root projects are looked for.
const MAX_DEPTH: usize = 7;
/// Largest source file read.
const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;
/// Files and projects kept, a runaway tree must not stall the thread.
const MAX_ENTRIES: usize = 20_000;

/// Every test project under `roots`, with its tests, sorted by name. Blocking; call from a thread.
#[must_use]
pub fn discover_projects(roots: &[PathBuf]) -> Vec<TestProject> {
    let mut found = Vec::new();
    for root in roots {
        let mut walk = Walk::default();
        walk.visit(root, 0);
        found.extend(walk.rust_manifests.iter().filter_map(|m| rust_project(m)));
        found.extend(walk.csprojs.iter().filter_map(|p| dotnet_project(p)));
        found.extend(python_projects(root, &walk.python_files));
        if let Some(project) = hidl_project(root, &walk.hidl_files) {
            found.push(project);
        }
        found.extend(javascript::projects(root, &walk.javascript_files, read_source));
        found.extend(go::projects(root, &walk.go_files, read_source));
        found.extend(java::projects(root, &walk.java_files, read_source));
        found.extend(native::dub_projects(root, &walk.d_files, read_source));
        found.extend(native::cmake_project(&walk.cmake_lists, &walk.cpp_files, read_source));
    }
    found.retain(|project| !project.tests.is_empty());
    found.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.id.cmp(&b.id))
    });
    found.dedup_by(|a, b| a.id == b.id);
    found
}

#[derive(Default)]
struct Walk {
    rust_manifests: Vec<PathBuf>,
    csprojs: Vec<PathBuf>,
    python_files: Vec<PathBuf>,
    hidl_files: Vec<PathBuf>,
    javascript_files: Vec<PathBuf>,
    go_files: Vec<PathBuf>,
    java_files: Vec<PathBuf>,
    d_files: Vec<PathBuf>,
    cpp_files: Vec<PathBuf>,
    cmake_lists: Vec<PathBuf>,
    seen: usize,
}

impl Walk {
    fn visit(&mut self, dir: &Path, depth: usize) {
        if depth > MAX_DEPTH || self.seen > MAX_ENTRIES {
            return;
        }
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        let mut subdirs = Vec::new();
        for entry in entries.flatten() {
            self.seen += 1;
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                if !SKIPPED_DIRS.contains(&name.as_str()) {
                    subdirs.push(path);
                }
                continue;
            }
            let lower = name.to_ascii_lowercase();
            if lower == "cargo.toml" {
                self.rust_manifests.push(path);
            } else if lower.ends_with(".csproj") {
                self.csprojs.push(path);
            } else if lower.ends_with(".py")
                && (lower.starts_with("test_") || lower.ends_with("_test.py") || lower == OWN_NAME)
            {
                self.python_files.push(path);
            } else if may_have_hidl_tests(&lower) {
                self.hidl_files.push(path);
            } else if lower == "cmakelists.txt" {
                self.cmake_lists.push(path);
            } else if lower.ends_with("_test.go") {
                self.go_files.push(path);
            } else if lower.ends_with(".d") {
                self.d_files.push(path);
            } else if [".cpp", ".cc", ".cxx", ".c"].iter().any(|ending| lower.ends_with(ending)) {
                self.cpp_files.push(path);
            } else if javascript::may_have_tests(&path) {
                self.javascript_files.push(path);
            } else if java::may_have_tests(&path) {
                self.java_files.push(path);
            }
        }
        subdirs.sort();
        for sub in subdirs {
            self.visit(&sub, depth + 1);
        }
    }
}

/// Whether a file of this name is a script. Scenes, prefabs, layouts and the files with data have a second ending, and can be long.
fn may_have_hidl_tests(name: &str) -> bool {
    name.strip_suffix(".hor").is_some_and(|stem| !stem.strip_suffix(".test").unwrap_or(stem).contains('.') && stem != "project")
}

fn read_source(path: &Path) -> Option<String> {
    let meta = fs::metadata(path).ok()?;
    if meta.len() > MAX_FILE_BYTES {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    Some(
        String::from_utf8_lossy(&bytes)
            .trim_start_matches('\u{feff}')
            .to_owned(),
    )
}

fn files_under(dir: &Path, extension: &str) -> Vec<PathBuf> {
    fn go(dir: &Path, extension: &str, depth: usize, out: &mut Vec<PathBuf>) {
        if depth > MAX_DEPTH || out.len() > MAX_ENTRIES {
            return;
        }
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        let mut paths: Vec<_> = entries.flatten().map(|e| e.path()).collect();
        paths.sort();
        for path in paths {
            if path.is_dir() {
                let skip = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| SKIPPED_DIRS.contains(&n));
                if !skip {
                    go(&path, extension, depth + 1, out);
                }
            } else if path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case(extension))
            {
                out.push(path);
            }
        }
    }
    let mut out = Vec::new();
    go(dir, extension, 0, &mut out);
    out
}

fn forward(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn id_of(path: &Path) -> String {
    forward(path)
}

// ---------------------------------------------------------------------------------------------
// Rust
// ---------------------------------------------------------------------------------------------

fn rust_project(manifest: &Path) -> Option<TestProject> {
    let text = read_source(manifest)?;
    if !text.contains("[package]") {
        return None;
    }
    let root = manifest.parent()?.to_path_buf();
    let name = package_name(&text).unwrap_or_else(|| {
        root.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("crate")
            .to_owned()
    });
    let mut tests = Vec::new();
    for sub in ["src", "tests"] {
        for file in files_under(&root.join(sub), "rs") {
            let module = rust_module_path(&root, &file);
            if let Some(source) = read_source(&file) {
                tests.extend(rust_tests_in(&source, &file, &module));
            }
        }
    }
    Some(TestProject {
        id: id_of(manifest),
        name,
        kind: TestKind::Rust,
        root,
        manifest: manifest.to_path_buf(),
        tests,
    })
}

fn package_name(manifest: &str) -> Option<String> {
    let mut in_package = false;
    for line in manifest.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_package = line == "[package]";
        } else if in_package && let Some(rest) = line.strip_prefix("name") {
            let value = rest.trim_start().strip_prefix('=')?.trim();
            return Some(value.trim_matches('"').to_owned());
        }
    }
    None
}

/// `src/a/b.rs` is `a::b`, `src/a/mod.rs` is `a`, `src/lib.rs` is nothing and `tests/x.rs` is
/// nothing either (an integration test is a crate of its own, its tests are named from the file).
fn rust_module_path(root: &Path, file: &Path) -> Vec<String> {
    let Ok(rel) = file.strip_prefix(root) else {
        return Vec::new();
    };
    let mut parts: Vec<String> = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    let first = parts.first().cloned().unwrap_or_default();
    if parts.is_empty() {
        return parts;
    }
    parts.remove(0);
    if first == "tests" {
        // tests/a/b.rs is a helper module of tests/a.rs only when nested; its own crate otherwise.
        return Vec::new();
    }
    if let Some(last) = parts.pop() {
        let stem = last.strip_suffix(".rs").unwrap_or(&last).to_owned();
        if !matches!(stem.as_str(), "lib" | "main" | "mod") {
            parts.push(stem);
        }
    }
    parts
}

/// The `#[test]` functions of one Rust source file.
#[must_use]
pub fn rust_tests_in(source: &str, file: &Path, module: &[String]) -> Vec<TestCase> {
    let attr = Regex::new(
        r"^\s*#\[\s*(test|tokio::test|async_std::test|rstest|test_case|wasm_bindgen_test|sqlx::test)\b",
    )
    .expect("rust test attribute pattern");
    let function =
        Regex::new(r"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?(?:unsafe\s+)?fn\s+([A-Za-z_]\w*)")
            .expect("rust fn pattern");
    let module_decl = Regex::new(r"^\s*(?:pub(?:\([^)]*\))?\s+)?mod\s+([A-Za-z_]\w*)\s*\{")
        .expect("rust mod pattern");
    let file_label = file
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("tests")
        .to_owned();

    // (module name, brace depth at which it was opened)
    let mut stack: Vec<(String, i32)> = Vec::new();
    let mut depth: i32 = 0;
    let mut pending = false;
    let mut found = Vec::new();
    let mut in_block_comment = false;
    for (index, raw) in source.lines().enumerate() {
        let mut line = raw;
        if in_block_comment {
            if let Some(end) = line.find("*/") {
                in_block_comment = false;
                line = &line[end + 2..];
            } else {
                continue;
            }
        }
        let code = strip_rust_line(line, &mut in_block_comment);
        if attr.is_match(&code) {
            pending = true;
        }
        if let Some(caps) = module_decl.captures(&code) {
            stack.push((caps[1].to_owned(), depth));
        } else if pending && let Some(caps) = function.captures(&code) {
            let name = caps[1].to_owned();
            let mut path: Vec<String> = module.to_vec();
            path.extend(stack.iter().map(|(m, _)| m.clone()));
            let suite = if path.is_empty() {
                file_label.clone()
            } else {
                path.join("::")
            };
            path.push(name.clone());
            found.push(TestCase {
                full_name: path.join("::"),
                suite,
                name,
                scene: None,
                file: Some(file.to_path_buf()),
                line: index + 1,
            });
            pending = false;
        } else if pending && !code.trim().is_empty() && !code.trim_start().starts_with("#[") {
            pending = false;
        }
        for ch in code.chars() {
            match ch {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    while stack.last().is_some_and(|(_, at)| *at >= depth) {
                        stack.pop();
                    }
                }
                _ => {}
            }
        }
    }
    found
}

/// A Rust line without its `//` comment, string contents blanked so braces in them do not count.
fn strip_rust_line(line: &str, in_block_comment: &mut bool) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    let mut in_string = false;
    while let Some(c) = chars.next() {
        if *in_block_comment {
            if c == '*' && chars.peek() == Some(&'/') {
                chars.next();
                *in_block_comment = false;
            }
            continue;
        }
        if in_string {
            if c == '\\' {
                chars.next();
            } else if c == '"' {
                in_string = false;
                out.push('"');
            }
            continue;
        }
        match c {
            '/' if chars.peek() == Some(&'/') => break,
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                *in_block_comment = true;
            }
            '"' => {
                in_string = true;
                out.push('"');
            }
            '\'' => {
                // A char literal like '{' is skipped, a lifetime stays.
                let rest: String = chars.clone().take(3).collect();
                if rest.chars().nth(1) == Some('\'') {
                    chars.next();
                    chars.next();
                } else if rest.starts_with('\\') && rest.chars().nth(2) == Some('\'') {
                    chars.next();
                    chars.next();
                    chars.next();
                } else {
                    out.push(c);
                }
            }
            _ => out.push(c),
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------
// .NET
// ---------------------------------------------------------------------------------------------

fn dotnet_project(csproj: &Path) -> Option<TestProject> {
    let text = read_source(csproj)?;
    let is_test = text.contains("Microsoft.NET.Test.Sdk")
        || text.contains("xunit")
        || text.contains("NUnit")
        || text.contains("MSTest")
        || text.contains("<IsTestProject>true");
    if !is_test {
        return None;
    }
    let root = csproj.parent()?.to_path_buf();
    let name = csproj.file_stem()?.to_string_lossy().into_owned();
    let mut tests = Vec::new();
    for file in files_under(&root, "cs") {
        if let Some(source) = read_source(&file) {
            tests.extend(dotnet_tests_in(&source, &file));
        }
    }
    Some(TestProject {
        id: id_of(csproj),
        name,
        kind: TestKind::Dotnet,
        root,
        manifest: csproj.to_path_buf(),
        tests,
    })
}

/// The test methods of one C# file, named `Namespace.Class.Method`.
#[must_use]
pub fn dotnet_tests_in(source: &str, file: &Path) -> Vec<TestCase> {
    let attr = Regex::new(r"^\s*\[\s*(?:[\w.]+\.)?(Fact|Theory|Test|TestCase|TestMethod|DataTestMethod|SkippableFact|UITest)\b")
        .expect("dotnet attribute pattern");
    let namespace = Regex::new(r"^\s*namespace\s+([\w.]+)").expect("namespace pattern");
    let class = Regex::new(
        r"^\s*(?:(?:public|internal|private|protected|sealed|static|abstract|partial|unsafe|file)\s+)*(?:class|record)\s+(\w+)",
    )
    .expect("class pattern");
    let method = Regex::new(
        r"^\s*(?:(?:public|internal|private|protected|static|async|override|virtual|new|unsafe)\s+)*[\w<>\[\],.? ]+?\s+(\w+)\s*(?:<[^>]*>)?\s*\(",
    )
    .expect("method pattern");

    let mut ns = String::new();
    // (class name, brace depth when its body opened)
    let mut classes: Vec<(String, i32)> = Vec::new();
    let mut pending_class: Option<String> = None;
    let mut depth: i32 = 0;
    let mut pending = false;
    let mut found = Vec::new();
    for (index, raw) in source.lines().enumerate() {
        let line = match raw.find("//") {
            Some(at) if !raw[..at].contains('"') => &raw[..at],
            _ => raw,
        };
        if let Some(caps) = namespace.captures(line) {
            ns = caps[1].to_owned();
        }
        if let Some(caps) = class.captures(line) {
            pending_class = Some(caps[1].to_owned());
        }
        if attr.is_match(line) {
            pending = true;
        } else if pending && !line.trim().is_empty() && !line.trim_start().starts_with('[') {
            if let Some(caps) = method.captures(line) {
                let name = caps[1].to_owned();
                if !matches!(
                    name.as_str(),
                    "if" | "while" | "for" | "foreach" | "switch" | "using" | "return"
                ) {
                    let class_path: Vec<&str> = classes.iter().map(|(c, _)| c.as_str()).collect();
                    let class_name = class_path.join("+");
                    let suite = if ns.is_empty() {
                        class_name.clone()
                    } else {
                        format!("{ns}.{class_name}")
                    };
                    let full_class = class_path.join(".");
                    let full_name = match (ns.is_empty(), full_class.is_empty()) {
                        (true, true) => name.clone(),
                        (true, false) => format!("{full_class}.{name}"),
                        (false, true) => format!("{ns}.{name}"),
                        (false, false) => format!("{ns}.{full_class}.{name}"),
                    };
                    found.push(TestCase {
                        full_name,
                        suite,
                        name,
                        scene: None,
                        file: Some(file.to_path_buf()),
                        line: index + 1,
                    });
                }
            }
            pending = false;
        }
        for ch in line.chars() {
            match ch {
                '{' => {
                    if let Some(class) = pending_class.take() {
                        classes.push((class, depth));
                    }
                    depth += 1;
                }
                '}' => {
                    depth -= 1;
                    while classes.last().is_some_and(|(_, at)| *at >= depth) {
                        classes.pop();
                    }
                }
                _ => {}
            }
        }
        // A file-scoped namespace (`namespace X;`) has no braces; a class with `;` is a record.
        if line.trim_end().ends_with(';') {
            pending_class = None;
        }
    }
    found
}

// ---------------------------------------------------------------------------------------------
// Python
// ---------------------------------------------------------------------------------------------

const PYTHON_MARKERS: &[&str] = &[
    "pytest.ini",
    "pyproject.toml",
    "setup.cfg",
    "tox.ini",
    "setup.py",
    "conftest.py",
];

/// How Django names the file with the tests of an app.
const OWN_NAME: &str = "tests.py";

fn python_projects(workspace: &Path, files: &[PathBuf]) -> Vec<TestProject> {
    let mut by_root: BTreeMap<PathBuf, Vec<PathBuf>> = BTreeMap::new();
    for file in files {
        let root = python_root_of(workspace, file);
        by_root.entry(root).or_default().push(file.clone());
    }
    by_root
        .into_iter()
        .filter_map(|(root, files)| {
            let is_own = |file: &&PathBuf| file.file_name().is_some_and(|name| name.eq_ignore_ascii_case(OWN_NAME));
            // Only the runner of a framework looks into these.
            let has_runner = files.iter().any(|file| is_own(&file)) && super::runners::runner_of_stack(&root).is_some();
            let files: Vec<&PathBuf> = files.iter().filter(|file| has_runner || !is_own(file)).collect();
            if files.is_empty() {
                return None;
            }
            let mut tests = Vec::new();
            for file in files {
                if let Some(source) = read_source(file) {
                    tests.extend(python_tests_in(&source, file, &root));
                }
            }
            let name = root
                .file_name()
                .and_then(|n| n.to_str())
                .map_or_else(|| "python".to_owned(), str::to_owned);
            Some(TestProject {
                id: id_of(&root),
                name,
                kind: TestKind::Python,
                manifest: root.clone(),
                root,
                tests,
            })
        })
        .collect()
}

/// The nearest folder at or above the file, no higher than the workspace, that configures
/// Python (pytest.ini, pyproject.toml, ...); the workspace itself when none does.
fn python_root_of(workspace: &Path, file: &Path) -> PathBuf {
    let mut dir = file.parent();
    while let Some(current) = dir {
        if PYTHON_MARKERS.iter().any(|m| current.join(m).is_file()) {
            return current.to_path_buf();
        }
        if current == workspace {
            break;
        }
        dir = current.parent();
    }
    workspace.to_path_buf()
}

/// The tests of one Python file, named by pytest node id (`dir/test_x.py::Class::test_y`).
#[must_use]
pub fn python_tests_in(source: &str, file: &Path, root: &Path) -> Vec<TestCase> {
    let class = Regex::new(r"^class\s+(\w+)\s*(?:\(([^)]*)\))?\s*:").expect("python class pattern");
    let function =
        Regex::new(r"^(\s*)(?:async\s+)?def\s+(test\w*)\s*\(").expect("python def pattern");
    let rel = file
        .strip_prefix(root)
        .map_or_else(|_| forward(file), forward);
    let mut current_class: Option<(String, bool)> = None;
    let mut found = Vec::new();
    for (index, line) in source.lines().enumerate() {
        if let Some(caps) = class.captures(line) {
            let name = caps[1].to_owned();
            let bases = caps.get(2).map_or("", |m| m.as_str());
            let collected = name.starts_with("Test") || bases.contains("TestCase");
            current_class = Some((name, collected));
            continue;
        }
        if !line.is_empty()
            && !line.starts_with(char::is_whitespace)
            && !line.starts_with('#')
            && !line.starts_with('@')
        {
            // Another top-level statement ends the class body.
            if !line.starts_with("def ") && !line.starts_with("async def ") {
                current_class = None;
            }
        }
        let Some(caps) = function.captures(line) else {
            continue;
        };
        let indent = caps[1].len();
        let name = caps[2].to_owned();
        if indent == 0 {
            current_class = None;
            found.push(TestCase {
                full_name: format!("{rel}::{name}"),
                suite: rel.clone(),
                name,
                scene: None,
                file: Some(file.to_path_buf()),
                line: index + 1,
            });
        } else if let Some((class, true)) = &current_class {
            found.push(TestCase {
                full_name: format!("{rel}::{class}::{name}"),
                suite: format!("{rel}::{class}"),
                name,
                scene: None,
                file: Some(file.to_path_buf()),
                line: index + 1,
            });
        }
    }
    found
}

// ---------------------------------------------------------------------------------------------
// HIDL
// ---------------------------------------------------------------------------------------------

fn hidl_project(root: &Path, files: &[PathBuf]) -> Option<TestProject> {
    let mut files: Vec<(String, &PathBuf)> =
        files.iter().map(|file| (file.strip_prefix(root).map_or_else(|_| forward(file), forward), file)).collect();
    files.sort();
    let of_file = |(path, file): (String, &PathBuf)| Some(super::hidl::tests_in(&read_source(file)?, file, &path));
    let tests: Vec<TestCase> = files.into_iter().filter_map(of_file).flatten().collect();
    if tests.is_empty() {
        return None;
    }
    let name = root
        .file_name()
        .and_then(|n| n.to_str())
        .map_or_else(|| "HIDL".to_owned(), |n| format!("{n} (HIDL)"));
    Some(TestProject {
        id: format!("{}#hidl", id_of(root)),
        name,
        kind: TestKind::Hidl,
        root: root.to_path_buf(),
        manifest: root.to_path_buf(),
        tests,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_rust_tests_in_nested_modules() {
        let source = "fn helper() {}\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn adds() { let _ = \"{\"; }\n    mod deep {\n        #[test]\n        fn nested() {}\n    }\n    #[test]\n    fn after() {}\n}\n";
        let found = rust_tests_in(source, Path::new("src/a.rs"), &["a".to_owned()]);
        let names: Vec<_> = found.iter().map(|t| t.full_name.as_str()).collect();
        assert_eq!(
            names,
            [
                "a::tests::adds",
                "a::tests::deep::nested",
                "a::tests::after"
            ]
        );
    }

    #[test]
    fn finds_dotnet_tests() {
        let source = "namespace My.Tests;\npublic class FooTests\n{\n    [Fact]\n    public void Adds() {}\n    [Theory]\n    [InlineData(1)]\n    public async Task Subtracts(int x) {}\n    public void NotATest() {}\n}\n";
        let found = dotnet_tests_in(source, Path::new("FooTests.cs"));
        let names: Vec<_> = found.iter().map(|t| t.full_name.as_str()).collect();
        assert_eq!(
            names,
            ["My.Tests.FooTests.Adds", "My.Tests.FooTests.Subtracts"]
        );
    }

    #[test]
    fn finds_hidl_tests_in_any_script() {
        let folder = std::env::temp_dir().join(format!("hex-hidl-tests-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(folder.join("scripts")).expect("a folder");
        for (path, text) in [
            ("project.hor", "project { name: \"Tests\" }\n"),
            ("scripts/Points.hor", "namespace Tests.Points;\n\nfunc sum(a: int): int => a;\n\ntest \"a sum of one\" { assert sum(1) == 1; }\n"),
            ("scripts/More.test.hor", "test \"one\" { assert true; }\ntest \"two\" { assert true; }\n"),
            ("scripts/None.hor", "func tested(): bool => true;\n"),
            ("scripts/Main.scene.hor", "test \"no script\" { assert true; }\n"),
        ] {
            fs::write(folder.join(path), text).expect("a file");
        }
        let found = discover_projects(std::slice::from_ref(&folder));
        let tests: Vec<_> = found.iter().flat_map(|project| &project.tests).map(|test| (test.name.as_str(), test.line)).collect();
        assert_eq!(found.len(), 1);
        assert_eq!(tests, [("one", 1), ("two", 2), ("a sum of one", 5)]);
        let _ = fs::remove_dir_all(folder);
    }

    #[test]
    fn finds_python_tests() {
        let source = "def test_top():\n    pass\n\nclass TestThing:\n    def test_a(self):\n        pass\n    def helper(self):\n        pass\n";
        let found = python_tests_in(source, Path::new("/r/t/test_x.py"), Path::new("/r"));
        let names: Vec<_> = found.iter().map(|t| t.full_name.as_str()).collect();
        assert_eq!(
            names,
            ["t/test_x.py::test_top", "t/test_x.py::TestThing::test_a"]
        );
    }
}
