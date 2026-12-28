//! What `git diff` writes, read into hunks and lines. Which lines of two texts are different is found by Horizon UI, which shows them.

pub use horizon_ui::compare::{DiffHunk, DiffRun, DiffText, diff_lines, split_diff_lines};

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
