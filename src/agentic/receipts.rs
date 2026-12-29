//! An agent's claim that the tests pass, held against what Hex saw: a test run of its own, and
//! whether any file was written since that run began.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::SystemTime;

use regex::Regex;

/// A test run Hex watched to its end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunReceipt {
    /// When the run began: a file written after that may not have been tested.
    pub started: SystemTime,
    /// `None` when only the exit code is known.
    pub passed: Option<usize>,
    pub failed: usize,
}

/// Whether an answer says that tests pass.
#[must_use]
pub fn claims_passing_tests(answer: &str) -> bool {
    answer
        .to_lowercase()
        .split(['.', '!', '?', '\n'])
        .any(|sentence| {
            let says = |words: &[&str]| words.iter().any(|word| sentence.contains(word));
            says(&["test"])
                && says(&["pass", "green", "succeed"])
                && !says(&[
                    "fail", "not pass", "n't", "should", "will ", "to pass", "once ", "if ",
                ])
        })
}

/// Whether a source file under `root` was written after `since`. Walks the folder: not for the UI
/// thread.
#[must_use]
pub fn written_since(root: &Path, since: SystemTime) -> bool {
    let mut folders: Vec<PathBuf> = vec![root.to_path_buf()];
    let mut looked = 0usize;
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.is_dir() {
                // what builds and tools write is no change to the program
                if !name.starts_with('.')
                    && ![
                        "target",
                        "node_modules",
                        "bin",
                        "obj",
                        "__pycache__",
                        "TestResults",
                    ]
                    .contains(&name.as_ref())
                {
                    folders.push(entry.path());
                }
                continue;
            }
            looked += 1;
            if looked > 100_000 {
                // too many to vouch for
                return true;
            }
            if !name.ends_with(".log") && meta.modified().is_ok_and(|at| at > since) {
                return true;
            }
        }
    }
    false
}

/// The last of these rows of a chat in which the agent ran tests with a command of its own. Hex isn't told how such a run ends.
pub fn ran_by_itself<'a>(rows: impl DoubleEndedIterator<Item = &'a str>) -> Option<&'a str> {
    static TESTS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\b(pytest|unittest|vitest|jest|ctest|cargo (\S+ )?(test|nextest)|(npm|pnpm|yarn|bun|deno|go|dotnet|hidl|mvn|\S*gradlew?)( run)? test)\b").expect("a pattern")
    });
    rows.rev().filter_map(|row| row.strip_prefix("Run ")).find(|command| TESTS.is_match(command))
}

/// The line put under a claim. `by_itself` is what the agent ran, see [`ran_by_itself`].
#[must_use]
pub fn stamp(run: Option<RunReceipt>, stale: bool, by_itself: Option<&str>) -> String {
    if let Some(command) = by_itself.filter(|_| run.is_none() || stale) {
        let command = command.lines().next().unwrap_or_default().replace('`', "'");
        let shown: String = command.chars().take(120).collect();
        let more = if shown.len() < command.len() { "\u{2026}" } else { "" };
        return format!("The agent ran the tests with `{shown}{more}`. Hex can't verify the result.");
    }
    let Some(run) = run else {
        return "Unverified: no test run recorded by Hex.".to_owned();
    };
    if stale {
        return "Outdated: files changed after the last test run of Hex started.".to_owned();
    }
    if run.failed > 0 {
        return format!(
            "\u{2717} Incorrect: {} failed in the last test run of Hex.",
            run.failed
        );
    }
    match run.passed {
        Some(passed) => format!("\u{2713} {passed} tests \u{b7} verified by Hex after the last edit"),
        None => "\u{2713} Test task passed \u{b7} verified by Hex after the last edit".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_statement_that_tests_pass_is_a_claim() {
        assert!(claims_passing_tests("Done. All 12 tests pass now."));
        assert!(!claims_passing_tests("The tests should pass now."));
        assert!(!claims_passing_tests("Two tests fail, one passes."));
        assert!(!claims_passing_tests("I changed the parser."));
    }

    #[test]
    fn a_stamp_never_says_more_than_was_seen() {
        let run = RunReceipt {
            started: SystemTime::UNIX_EPOCH,
            passed: Some(3),
            failed: 0,
        };
        assert!(stamp(Some(run), false, None).starts_with('\u{2713}'));
        assert!(stamp(Some(run), true, None).starts_with("Outdated"));
        assert!(stamp(None, false, None).starts_with("Unverified"));
        // What Hex has seen itself counts for more than what the agent did.
        assert!(stamp(Some(run), false, Some("cargo test")).starts_with('\u{2713}'));
        assert_eq!(stamp(Some(run), true, Some("cargo test")), "The agent ran the tests with `cargo test`. Hex can't verify the result.");
    }

    #[test]
    fn a_command_that_runs_tests_is_known() {
        let ran = |row: &str| ran_by_itself([row, "Read a.txt"].into_iter()).is_some();
        for command in ["python -m unittest -v", "cd lib && pytest -q", "cargo +nightly test", "cargo nextest run", "npm test", "npm run test", "npx vitest run", "dotnet test", "hidl test", "./gradlew test", "go test ./..."] {
            assert!(ran(&format!("Run {command}")), "{command}");
        }
        for row in ["Run cargo build", "Run cat latest.txt", "Run git status", "Read tests/pytest.ini", "Run npm run testing"] {
            assert!(!ran(row), "{row}");
        }
        assert_eq!(ran_by_itself(["Run cargo test a", "Run cargo test b"].into_iter()), Some("cargo test b"));
    }
}
