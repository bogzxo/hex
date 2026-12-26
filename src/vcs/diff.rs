//! Line diffing, inline diff text, and unified `git diff` parser.
//!
//! Direct Rust port of C# `Hex.Core.Git.{GitLineDiff, GitDiffText}` plus a unified diff model
//! for displaying `git diff` / `git diff --cached` / `git show` output in Hex.

/// A changed range in two line sequences (0-based line indices).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DiffHunk {
    pub old_start: usize,
    pub old_count: usize,
    pub new_start: usize,
    pub new_count: usize,
}

impl DiffHunk {
    #[must_use]
    pub const fn is_added(self) -> bool {
        self.old_count == 0
    }

    #[must_use]
    pub const fn is_deleted(self) -> bool {
        self.new_count == 0
    }
}

/// A contiguous run of added or removed lines in [`DiffText`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DiffRun {
    pub line: usize,
    pub count: usize,
    pub added: bool,
}

/// Inline diff combining old removed lines and new lines into a single document view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffText {
    pub text: String,
    pub runs: Vec<DiffRun>,
    /// Line index where each change block begins (for next/previous change navigation).
    pub changes: Vec<usize>,
    /// Mapping from each new-version line index to its row in `text`.
    pub new_lines: Vec<usize>,
}

impl DiffText {
    /// Builds an inline diff between `before` and `after`.
    #[must_use]
    pub fn of(before: &str, after: &str) -> Self {
        let old = if before.is_empty() {
            Vec::new()
        } else {
            split_diff_lines(before)
        };
        let now = if after.is_empty() {
            Vec::new()
        } else {
            split_diff_lines(after)
        };
        let hunks = diff_lines(&old, &now);
        Self::with_hunks(before, after, &hunks)
    }

    /// The same from changes that are known already. What isn't in one of them is shown as it is in `after`.
    #[must_use]
    pub fn with_hunks(before: &str, after: &str, hunks: &[DiffHunk]) -> Self {
        let lines_of = |text| if str::is_empty(text) { Vec::new() } else { split_diff_lines(text) };
        let (old, now) = (lines_of(before), lines_of(after));
        let ending = if after.contains("\r\n") || (after.is_empty() && before.contains("\r\n")) {
            "\r\n"
        } else {
            "\n"
        };

        let mut lines = Vec::with_capacity(old.len() + now.len());
        let mut runs = Vec::new();
        let mut changes = Vec::new();
        let mut new_lines = vec![0usize; now.len()];
        let mut old_at = 0usize;
        let mut new_at = 0usize;

        for hunk in hunks {
            push_same(&now, hunk.new_start, &mut old_at, &mut new_at, &mut lines, &mut new_lines);
            changes.push(lines.len());
            if hunk.old_count > 0 {
                runs.push(DiffRun {
                    line: lines.len(),
                    count: hunk.old_count,
                    added: false,
                });
                for _ in 0..hunk.old_count {
                    lines.push(old[old_at]);
                    old_at += 1;
                }
            }
            if hunk.new_count > 0 {
                runs.push(DiffRun {
                    line: lines.len(),
                    count: hunk.new_count,
                    added: true,
                });
                for _ in 0..hunk.new_count {
                    new_lines[new_at] = lines.len();
                    lines.push(now[new_at]);
                    new_at += 1;
                }
            }
        }
        push_same(&now, now.len(), &mut old_at, &mut new_at, &mut lines, &mut new_lines);

        Self {
            text: lines.join(ending),
            runs,
            changes,
            new_lines,
        }
    }

    /// Computes 1-based `(old_numbers, new_numbers)` gutter columns (`0` where absent).
    #[must_use]
    pub fn numbers(&self) -> (Vec<u32>, Vec<u32>) {
        let mut count = self.new_lines.len();
        for run in &self.runs {
            if !run.added {
                count += run.count;
            }
        }
        let mut gone = vec![false; count];
        let mut came = vec![false; count];
        for run in &self.runs {
            let end = run.line.saturating_add(run.count).min(count);
            for line in run.line..end {
                if run.added {
                    came[line] = true;
                } else {
                    gone[line] = true;
                }
            }
        }
        let mut olds = vec![0u32; count];
        let mut news = vec![0u32; count];
        let mut old_at = 0u32;
        let mut new_at = 0u32;
        for line in 0..count {
            if !came[line] {
                old_at += 1;
                olds[line] = old_at;
            }
            if !gone[line] {
                new_at += 1;
                news[line] = new_at;
            }
        }
        (olds, news)
    }
}

/// Kind of line inside a parsed unified diff hunk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnifiedLineKind {
    Context,
    Added,
    Removed,
    Header,
    Note,
}

/// A single rendered line from `git diff` output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnifiedLine {
    pub kind: UnifiedLineKind,
    pub old_line: Option<u32>,
    pub new_line: Option<u32>,
    pub text: String,
}

/// One `@@ -old,count +new,count @@` hunk parsed from unified diff output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnifiedHunk {
    pub header: String,
    pub old_start: u32,
    pub old_count: u32,
    pub new_start: u32,
    pub new_count: u32,
    pub lines: Vec<UnifiedLine>,
}

/// Structured unified diff output returned by `git diff`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UnifiedDiff {
    pub raw: String,
    pub headers: Vec<String>,
    pub hunks: Vec<UnifiedHunk>,
    pub added_count: usize,
    pub removed_count: usize,
    pub is_binary: bool,
}

impl UnifiedDiff {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.hunks.is_empty() && !self.is_binary
    }

    /// Parses unified `git diff` output into structured hunks and line numbers.
    #[must_use]
    pub fn parse(raw: &str) -> Self {
        let mut diff = Self {
            raw: raw.to_owned(),
            ..Self::default()
        };
        let mut current: Option<UnifiedHunk> = None;
        let mut old_line = 0u32;
        let mut new_line = 0u32;

        for raw_line in raw.lines() {
            let line = raw_line.trim_end_matches('\r');
            if line.starts_with("Binary files ") || line.starts_with("GIT binary patch") {
                diff.is_binary = true;
            }
            if let Some((os, oc, ns, nc)) = parse_hunk_header(line) {
                if let Some(hunk) = current.take() {
                    diff.hunks.push(hunk);
                }
                old_line = os;
                new_line = ns;
                current = Some(UnifiedHunk {
                    header: line.to_owned(),
                    old_start: os,
                    old_count: oc,
                    new_start: ns,
                    new_count: nc,
                    lines: Vec::new(),
                });
                continue;
            }
            if let Some(hunk) = current.as_mut() {
                if let Some(text) = line.strip_prefix('+') {
                    diff.added_count += 1;
                    hunk.lines.push(UnifiedLine {
                        kind: UnifiedLineKind::Added,
                        old_line: None,
                        new_line: Some(new_line),
                        text: text.to_owned(),
                    });
                    new_line += 1;
                } else if let Some(text) = line.strip_prefix('-') {
                    diff.removed_count += 1;
                    hunk.lines.push(UnifiedLine {
                        kind: UnifiedLineKind::Removed,
                        old_line: Some(old_line),
                        new_line: None,
                        text: text.to_owned(),
                    });
                    old_line += 1;
                } else if let Some(text) = line.strip_prefix(' ') {
                    hunk.lines.push(UnifiedLine {
                        kind: UnifiedLineKind::Context,
                        old_line: Some(old_line),
                        new_line: Some(new_line),
                        text: text.to_owned(),
                    });
                    old_line += 1;
                    new_line += 1;
                } else if line.starts_with('\\') {
                    hunk.lines.push(UnifiedLine {
                        kind: UnifiedLineKind::Note,
                        old_line: None,
                        new_line: None,
                        text: line.to_owned(),
                    });
                } else {
                    diff.hunks.push(current.take().expect("current hunk exists"));
                    diff.headers.push(line.to_owned());
                }
            } else if !line.is_empty() {
                diff.headers.push(line.to_owned());
            }
        }
        if let Some(hunk) = current {
            diff.hunks.push(hunk);
        }
        diff
    }
}

/// Splits text into lines matching C# `GitLineDiff.Lines`.
#[must_use]
pub fn split_diff_lines(text: &str) -> Vec<&str> {
    if text.is_empty() {
        return vec![""];
    }
    text.split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .collect()
}

/// Computes changed hunks between two line slices: Myers' diff the way Git does it, with
/// patience splitting past too many edits (`GitLineDiff.Diff`, see [`super::line_diff`]).
#[must_use]
pub fn diff_lines(before: &[&str], after: &[&str]) -> Vec<DiffHunk> {
    super::line_diff::diff(before, after)
}

fn push_same<'a>(
    now: &[&'a str],
    up_to_new: usize,
    old_at: &mut usize,
    new_at: &mut usize,
    lines: &mut Vec<&'a str>,
    new_lines: &mut [usize],
) {
    while *new_at < up_to_new {
        new_lines[*new_at] = lines.len();
        lines.push(now[*new_at]);
        *old_at += 1;
        *new_at += 1;
    }
}

pub(super) fn parse_hunk_header(line: &str) -> Option<(u32, u32, u32, u32)> {
    let rest = line.strip_prefix("@@ -")?;
    let end = rest.find(" @@")?;
    let ranges = &rest[..end];
    let (old_part, new_part) = ranges.split_once(" +")?;
    let (os, oc) = parse_range(old_part)?;
    let (ns, nc) = parse_range(new_part)?;
    Some((os, oc, ns, nc))
}

fn parse_range(part: &str) -> Option<(u32, u32)> {
    match part.split_once(',') {
        Some((start, count)) => Some((start.parse().ok()?, count.parse().ok()?)),
        None => Some((part.parse().ok()?, 1)),
    }
}
