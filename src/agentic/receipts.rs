//! An agent's claim that the tests pass, held against what Hex saw: a test run of its own, and
//! whether any file was written since that run began.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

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

/// The line put under a claim.
#[must_use]
pub fn stamp(run: Option<RunReceipt>, stale: bool) -> String {
    let Some(run) = run else {
        return "Unverified: HexRS saw no test run.".to_owned();
    };
    if stale {
        return "Out of date: files changed after HexRS's last test run began.".to_owned();
    }
    if run.failed > 0 {
        return format!(
            "\u{2717} Not so: HexRS's last run had {} failing.",
            run.failed
        );
    }
    match run.passed {
        Some(passed) => format!("\u{2713} {passed} tests \u{b7} verified by HexRS after last edit"),
        None => "\u{2713} Test task passed \u{b7} verified by HexRS after last edit".to_owned(),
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
        assert!(stamp(Some(run), false).starts_with('\u{2713}'));
        assert!(stamp(Some(run), true).starts_with("Out of date"));
        assert!(stamp(None, false).starts_with("Unverified"));
    }
}
