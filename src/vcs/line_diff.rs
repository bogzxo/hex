//! Live line diff against Git's copy of a file, and the one-change-at-a-time work built on it.
//!
//! The new side of the diff is the editor's text as it is typed, which no file Git could read
//! holds, so everything here is pure, allocation-light and meant for the background worker.

use std::fmt::Debug;
use std::path::Path;

use super::diff::DiffHunk;
pub use super::diff::diff_lines as diff;

/// A run of lines that differ between two versions of a file.
pub type GitHunk = DiffHunk;

/// What happened to some lines of the editor since Git's copy, as the gutter draws it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GutterKind {
    Added,
    Modified,
    /// Lines taken out from just before `line`, drawn as a wedge at its top (`count` is 0).
    Deleted,
}

/// A run of changed editor lines (0-based) for the gutter, mirrors
/// `horizon_ui::editor::LineChange { line, count, kind }`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GutterChange {
    pub line: usize,
    pub count: usize,
    pub kind: GutterKind,
}

/// Replaces Myers' line diff for files the host can diff structurally (HIDL `.hor` values,
/// blame by value) when such a diff is available. Return `None` to fall back to the line diff.
pub trait StructuralDiff: Send + Sync + Debug {
    /// Whether this provider understands `path` (by extension, usually `.hor`).
    fn handles(&self, path: &Path) -> bool;
    /// Hunks between two versions of a file, in editor lines, or `None` when it cannot say.
    fn diff(&self, before: &str, after: &str) -> Option<Vec<GitHunk>>;
}

/// The text's lines, `\r\n` or `\n`, the way the editor numbers them but without the empty one
/// after a last newline (typing on the empty last line is then a line added, not a change).
#[must_use]
pub fn lines(text: &str) -> Vec<String> {
    if text.is_empty() {
        return vec![String::new()];
    }
    let mut out = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        match rest.find('\n') {
            Some(nl) => {
                let line = &rest[..nl];
                out.push(line.strip_suffix('\r').unwrap_or(line).to_owned());
                rest = &rest[nl + 1..];
            }
            None => {
                out.push(rest.to_owned());
                break;
            }
        }
    }
    out
}

/// Borrowed view of owned lines, for [`diff`].
#[must_use]
pub fn as_strs(lines: &[String]) -> Vec<&str> {
    lines.iter().map(String::as_str).collect()
}

/// A hunk as the gutter draws it, lines taken out marked where they were in the new text. One
/// line changed into three is a changed line and two added ones; three into one is a changed
/// line and a wedge for the two that went.
pub fn add_gutter_changes(hunk: GitHunk, into: &mut Vec<GutterChange>) {
    if hunk.is_deleted() {
        into.push(GutterChange {
            line: hunk.new_start,
            count: 0,
            kind: GutterKind::Deleted,
        });
        return;
    }
    if hunk.is_added() {
        into.push(GutterChange {
            line: hunk.new_start,
            count: hunk.new_count,
            kind: GutterKind::Added,
        });
        return;
    }

    let changed = hunk.old_count.min(hunk.new_count);
    into.push(GutterChange {
        line: hunk.new_start,
        count: changed,
        kind: GutterKind::Modified,
    });
    if hunk.new_count > changed {
        into.push(GutterChange {
            line: hunk.new_start + changed,
            count: hunk.new_count - changed,
            kind: GutterKind::Added,
        });
    } else if hunk.old_count > changed {
        into.push(GutterChange {
            line: hunk.new_start + changed,
            count: 0,
            kind: GutterKind::Deleted,
        });
    }
}

/// Every hunk as gutter changes, in order.
#[must_use]
pub fn gutter_changes(hunks: &[GitHunk]) -> Vec<GutterChange> {
    let mut out = Vec::with_capacity(hunks.len());
    for hunk in hunks {
        add_gutter_changes(*hunk, &mut out);
    }
    out
}

/// The change a line of the editor is in (or the lines taken out just above it), if any.
#[must_use]
pub fn change_at(hunks: &[GitHunk], line: usize) -> Option<GitHunk> {
    hunks.iter().copied().find(|hunk| {
        if hunk.new_count == 0 {
            line == hunk.new_start || line + 1 == hunk.new_start
        } else {
            line >= hunk.new_start && line < hunk.new_start + hunk.new_count
        }
    })
}

/// The hunks between git's copy of a file and the editor's text, worked out fresh. `staged` is
/// `None` for a file Git does not have (every line is then added unless the file is empty).
#[must_use]
pub fn hunks_of(staged: Option<&str>, text: &str) -> Vec<GitHunk> {
    let Some(staged) = staged else {
        return Vec::new();
    };
    let old = lines(staged);
    let now = lines(text);
    diff(&as_strs(&old), &as_strs(&now))
}

/// The index's text with just one change made to it, its own line ending and last newline kept
/// (what `GitRepository::stage_text` writes into the index to stage a single change).
///
/// `staged` is git's copy (empty for none), `text` the editor's text. Returns `None` when the
/// line is in no change.
#[must_use]
pub fn staged_text_with_change(staged: &str, text: &str, line: usize) -> Option<String> {
    let old = if staged.is_empty() { Vec::new() } else { lines(staged) };
    let now = lines(text);
    let hunk = change_at(&diff(&as_strs(&old), &as_strs(&now)), line)?;

    let mut out: Vec<&str> = Vec::with_capacity(old.len() + hunk.new_count);
    out.extend(old.iter().take(hunk.old_start).map(String::as_str));
    out.extend(
        now.iter()
            .skip(hunk.new_start)
            .take(hunk.new_count)
            .map(String::as_str),
    );
    out.extend(
        old.iter()
            .skip(hunk.old_start + hunk.old_count)
            .map(String::as_str),
    );

    let ending = if staged.contains("\r\n") { "\r\n" } else { "\n" };
    let last_newline = if staged.is_empty() {
        text.ends_with('\n')
    } else {
        staged.ends_with('\n')
    };
    let mut written = out.join(ending);
    if last_newline && !out.is_empty() {
        written.push_str(ending);
    }
    Some(written)
}

/// The editor's text with one change put back to git's lines (what a revert-change does, as a
/// single replacement the editor can undo in one step). `None` when the line is in no change.
#[must_use]
pub fn text_with_change_reverted(staged: &str, text: &str, line: usize) -> Option<String> {
    let old = if staged.is_empty() { Vec::new() } else { lines(staged) };
    let now = lines(text);
    let hunk = change_at(&diff(&as_strs(&old), &as_strs(&now)), line)?;

    // Every line of the editor's text as it is, to the last empty one (the diff's lines leave
    // the empty line after the last newline out, which a revert would lose).
    let normalized = text.replace("\r\n", "\n");
    let every: Vec<&str> = normalized.split('\n').collect();
    let mut out: Vec<&str> = Vec::with_capacity(every.len());
    out.extend(every.iter().take(hunk.new_start));
    out.extend(
        old.iter()
            .skip(hunk.old_start)
            .take(hunk.old_count)
            .map(String::as_str),
    );
    out.extend(every.iter().skip(hunk.new_start + hunk.new_count));
    Some(out.join("\n"))
}

/// The 0-based `[start..=end]` range of editor lines that selects exactly `hunk` for
/// `build_patch_for_line_range`.
#[must_use]
pub fn hunk_line_range(hunk: GitHunk) -> (usize, usize) {
    if hunk.new_count == 0 {
        (hunk.new_start, hunk.new_start)
    } else {
        (hunk.new_start, hunk.new_start + hunk.new_count - 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(before: &str, after: &str) -> Vec<GitHunk> {
        let a = lines(before);
        let b = lines(after);
        diff(&as_strs(&a), &as_strs(&b))
    }

    #[test]
    fn lines_drop_the_empty_one_after_a_last_newline() {
        assert_eq!(lines(""), vec![String::new()]);
        assert_eq!(lines("\n"), vec![String::new()]);
        assert_eq!(lines("a\r\nb\n"), vec!["a".to_owned(), "b".to_owned()]);
        assert_eq!(lines("a\nb"), vec!["a".to_owned(), "b".to_owned()]);
    }

    #[test]
    fn same_text_has_no_hunks() {
        assert!(d("a\nb\nc\n", "a\nb\nc\n").is_empty());
    }

    #[test]
    fn one_changed_line_is_one_hunk() {
        let hunks = d("a\nb\nc\n", "a\nB\nc\n");
        assert_eq!(
            hunks,
            vec![GitHunk { old_start: 1, old_count: 1, new_start: 1, new_count: 1 }]
        );
    }

    #[test]
    fn added_and_deleted_lines() {
        assert_eq!(
            d("a\nc\n", "a\nb\nc\n"),
            vec![GitHunk { old_start: 1, old_count: 0, new_start: 1, new_count: 1 }]
        );
        assert_eq!(
            d("a\nb\nc\n", "a\nc\n"),
            vec![GitHunk { old_start: 1, old_count: 1, new_start: 1, new_count: 0 }]
        );
    }

    #[test]
    fn gutter_marks_follow_the_c_sharp_mapping() {
        let one_into_three = GitHunk { old_start: 0, old_count: 1, new_start: 2, new_count: 3 };
        let marks = gutter_changes(&[one_into_three]);
        assert_eq!(
            marks,
            vec![
                GutterChange { line: 2, count: 1, kind: GutterKind::Modified },
                GutterChange { line: 3, count: 2, kind: GutterKind::Added },
            ]
        );
        let three_into_one = GitHunk { old_start: 0, old_count: 3, new_start: 2, new_count: 1 };
        let marks = gutter_changes(&[three_into_one]);
        assert_eq!(
            marks,
            vec![
                GutterChange { line: 2, count: 1, kind: GutterKind::Modified },
                GutterChange { line: 3, count: 0, kind: GutterKind::Deleted },
            ]
        );
    }

    #[test]
    fn staging_one_change_leaves_the_rest_out() {
        let staged = "a\nb\nc\nd\n";
        let text = "A\nb\nc\nD\n";
        let only_first = staged_text_with_change(staged, text, 0).unwrap();
        assert_eq!(only_first, "A\nb\nc\nd\n");
        let only_last = staged_text_with_change(staged, text, 3).unwrap();
        assert_eq!(only_last, "a\nb\nc\nD\n");
        assert!(staged_text_with_change(staged, text, 1).is_none());
    }

    #[test]
    fn reverting_one_change_puts_git_lines_back() {
        let staged = "a\nb\nc\n";
        let text = "a\nX\nc\n";
        assert_eq!(text_with_change_reverted(staged, text, 1).unwrap(), "a\nb\nc\n");
    }

    #[test]
    fn a_big_rewrite_splits_on_the_lines_that_stay() {
        let before: Vec<String> = (0..1600).map(|i| format!("old {i}")).collect();
        let mut after: Vec<String> = (0..1600).map(|i| format!("new {i}")).collect();
        after[800] = before[800].clone();
        let hunks = diff(&as_strs(&before), &as_strs(&after));
        assert!(hunks.len() >= 2, "the one shared line splits the rewrite");
    }
}
