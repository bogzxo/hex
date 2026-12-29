//! Plain data of the Test Explorer (C# `HexTestExplorer`, `DotnetTest`, `DotnetTestResult`):
//! what a project, suite and test is, how a test came out and what a run asks for.
//! No widgets, no processes, no I/O.

use std::path::PathBuf;
use std::time::Duration;

/// The test frameworks the explorer finds and runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TestKind {
    /// `cargo test`.
    Rust,
    /// `dotnet test` (xUnit, NUnit, MSTest).
    Dotnet,
    /// `pytest`, or `unittest` when pytest is not installed.
    Python,
    /// `hidl test` (the `hidl` executable next to Hex).
    Hidl,
    /// vitest, jest, mocha or `node --test`, for TypeScript too.
    JavaScript,
    /// `go test`.
    Go,
    /// JUnit or TestNG, by way of Maven or Gradle.
    Java,
    /// `ctest`, for C and C++.
    CTest,
    /// `dub test`.
    D,
}

impl TestKind {
    /// Every one of them, in the order in which they are named.
    pub fn all() -> impl Iterator<Item = Self> {
        std::iter::successors(Some(Self::Hidl), |kind| match kind {
            Self::Hidl => Some(Self::Python),
            Self::Python => Some(Self::Rust),
            Self::Rust => Some(Self::Dotnet),
            Self::Dotnet => Some(Self::JavaScript),
            Self::JavaScript => Some(Self::Go),
            Self::Go => Some(Self::Java),
            Self::Java => Some(Self::CTest),
            Self::CTest => Some(Self::D),
            Self::D => None,
        })
    }

    /// What most tests of it are known by.
    #[must_use]
    pub const fn mark(self) -> &'static str {
        match self {
            Self::Hidl => "test \"...\"",
            Self::Python => "test_*",
            Self::Rust => "#[test]",
            Self::Dotnet => "[Fact]",
            Self::JavaScript => "test(...)",
            Self::Go => "func Test*",
            Self::Java => "@Test",
            Self::CTest => "add_test",
            Self::D => "unittest",
        }
    }

    /// Name shown after a project.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Rust => "Rust",
            Self::Dotnet => ".NET",
            Self::Python => "Python",
            Self::Hidl => "HIDL",
            Self::JavaScript => "JavaScript",
            Self::Go => "Go",
            Self::Java => "Java",
            Self::CTest => "C++",
            Self::D => "D",
        }
    }

    /// Codicon of a project row.
    #[must_use]
    pub const fn icon(self) -> &'static str {
        match self {
            Self::Rust | Self::JavaScript | Self::Go | Self::D => "package",
            Self::Dotnet | Self::Java | Self::CTest => "symbol_namespace",
            Self::Python => "symbol_method",
            Self::Hidl => "symbol_structure",
        }
    }
}

/// How a test last came out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TestOutcome {
    /// Never run, or its result was dropped by a newer run that did not report it.
    #[default]
    NotRun,
    Passed,
    Failed,
    Skipped,
}

/// One test found in the source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestCase {
    /// The name a run is asked for and results come back by (`ns.Class.Method`, `a::b::name`,
    /// `dir/test_x.py::Class::name`, `scripts/Doors.hor::the door opens`).
    pub full_name: String,
    /// The group it is shown under (namespace and class, module path, Python class, script).
    pub suite: String,
    /// The short name shown in the row.
    pub name: String,
    /// The scene that a test of HIDL plays in.
    pub scene: Option<String>,
    pub file: Option<PathBuf>,
    /// 1-based line of the declaration, 0 when unknown.
    pub line: usize,
}

/// A place tests are run from: a crate, a test project, a Python folder or the HIDL tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestProject {
    /// Stable id (the manifest path, or the root for Python and HIDL).
    pub id: String,
    pub name: String,
    pub kind: TestKind,
    /// The folder every command runs in.
    pub root: PathBuf,
    /// `Cargo.toml`, the `.csproj`, or the root again.
    pub manifest: PathBuf,
    pub tests: Vec<TestCase>,
}

/// One line of a failure's stack, with where it points when it names a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StackFrame {
    pub text: String,
    pub file: Option<PathBuf>,
    /// 1-based, 0 when the frame names no line.
    pub line: usize,
}

/// What one run said about one test (or one case of a theory).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestResult {
    pub outcome: TestOutcome,
    pub duration: Option<Duration>,
    /// How many ticks of the game it took, for a test that plays in a scene.
    pub ticks: Option<u64>,
    /// For how many values it ran, if it has parameters.
    pub cases: Option<u64>,
    /// What makes up the same values again.
    pub seed: Option<u64>,
    pub message: String,
    pub frames: Vec<StackFrame>,
    /// What the test wrote itself, where the output tells it apart from the failure.
    pub printed: String,
}

impl TestResult {
    #[must_use]
    pub fn new(outcome: TestOutcome) -> Self {
        Self {
            outcome,
            duration: None,
            ticks: None,
            cases: None,
            seed: None,
            message: String::new(),
            frames: Vec::new(),
            printed: String::new(),
        }
    }
}

/// A result with the name it was reported under (a theory case carries its arguments).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaseResult {
    pub name: String,
    pub result: TestResult,
}

/// What a run is asked to run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunRequest {
    /// `TestProject::id`.
    pub project: String,
    /// The tests (by `TestCase::full_name`), `None` for the whole project.
    pub names: Option<Vec<String>>,
    /// What the notice calls it ("All of hex-ide", "test_parse").
    pub what: String,
    /// Handed to the debugger rather than run.
    pub debug: bool,
}

/// What the explorer says to the host while it works.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestNotice {
    pub text: String,
    pub is_error: bool,
}

impl TestNotice {
    pub(crate) fn say(text: impl Into<String>, is_error: bool) -> Self {
        Self {
            text: text.into(),
            is_error,
        }
    }
}

/// The part of a name before its arguments (`A.B(x: 1)` is `A.B`).
#[must_use]
pub fn without_arguments(name: &str) -> &str {
    match name.find('(') {
        Some(at) if name.ends_with(')') => &name[..at],
        _ => name,
    }
}

/// Key of a test in the controller's maps.
#[must_use]
pub fn test_key(project: &str, base: &str) -> String {
    format!("{project}\u{1f}{base}")
}

/// A duration the way a row shows it: `12 ms`, `1.2 s`, `2 min 5 s`.
#[must_use]
pub fn format_duration(duration: Duration) -> String {
    let ms = duration.as_secs_f64() * 1000.0;
    if ms < 1.0 {
        "< 1 ms".to_owned()
    } else if ms < 1000.0 {
        format!("{ms:.0} ms")
    } else if ms < 60_000.0 {
        format!("{:.1} s", ms / 1000.0)
    } else {
        let total = duration.as_secs();
        format!("{} min {} s", total / 60, total % 60)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_arguments() {
        assert_eq!(without_arguments("A.B.C(x: 1, y: \"z\")"), "A.B.C");
        assert_eq!(without_arguments("A.B.C"), "A.B.C");
    }

    #[test]
    fn formats_durations() {
        assert_eq!(format_duration(Duration::from_millis(12)), "12 ms");
        assert_eq!(format_duration(Duration::from_millis(1500)), "1.5 s");
        assert_eq!(format_duration(Duration::from_secs(125)), "2 min 5 s");
    }
}
