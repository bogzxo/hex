//! Live line diff against Git's copy of a file, and the one-change-at-a-time work built on it.
//!
//! Direct Rust port of C# `Hex.Core.Git.GitLineDiff` (Myers' diff with patience splitting for
//! big rewrites) plus the gutter mapping, stage-change and revert-change text work of
//! `Hex.Dawn.HexGit.Changes` / `HexGit.Hunks`.
//!
//! The new side of the diff is the editor's text as it is typed, which no file Git could read
//! holds, so everything here is pure, allocation-light and meant for the background worker.

use std::collections::HashMap;
use std::fmt::Debug;
use std::path::Path;

use super::diff::DiffHunk;

/// A run of lines that differ between two versions of a file (the C# `GitHunk`).
pub type GitHunk = DiffHunk;

/// Past this many lines added and taken out the middle is called one big change (Myers' memory
/// goes as the square of it).
const MOST_EDITS: usize = 3000;
/// How deep the patience splitting goes before what is left is called one change.
const MOST_DEPTH: usize = 32;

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

/// The runs of lines that differ, in order (Myers, patience past [`MOST_EDITS`]).
#[must_use]
pub fn diff(before: &[&str], after: &[&str]) -> Vec<GitHunk> {
    let mut hunks = Vec::new();

    // What is the same at either end is left out first; an edit is nearly always a few lines in
    // the middle of a file.
    let mut start = 0usize;
    let mut old_end = before.len();
    let mut new_end = after.len();
    while start < old_end && start < new_end && before[start] == after[start] {
        start += 1;
    }
    while old_end > start && new_end > start && before[old_end - 1] == after[new_end - 1] {
        old_end -= 1;
        new_end -= 1;
    }
    if start == old_end && start == new_end {
        return hunks;
    }

    let mut same: Vec<(usize, usize)> = Vec::new();
    match_range(before, start, old_end, after, start, new_end, &mut same, 0);

    // The gaps between the lines that are the same are the hunks.
    let mut old_at = start;
    let mut new_at = start;
    for (old_line, new_line) in same {
        if old_line > old_at || new_line > new_at {
            hunks.push(GitHunk {
                old_start: old_at,
                old_count: old_line - old_at,
                new_start: new_at,
                new_count: new_line - new_at,
            });
        }
        old_at = old_line + 1;
        new_at = new_line + 1;
    }
    if old_end > old_at || new_end > new_at {
        hunks.push(GitHunk {
            old_start: old_at,
            old_count: old_end - old_at,
            new_start: new_at,
            new_count: new_end - new_at,
        });
    }
    hunks
}

/// Adds the lines that are the same in two ranges to `same`, in order. Myers when the edits
/// between them are few enough, past that patience: the lines that come up once on each side are
/// fixed points and the gaps between them are gone into on their own.
#[allow(clippy::too_many_arguments)]
fn match_range(
    a: &[&str],
    a_from: usize,
    a_to: usize,
    b: &[&str],
    b_from: usize,
    b_to: usize,
    same: &mut Vec<(usize, usize)>,
    depth: usize,
) {
    let (mut a_from, mut b_from, mut a_to, mut b_to) = (a_from, b_from, a_to, b_to);
    while a_from < a_to && b_from < b_to && a[a_from] == b[b_from] {
        same.push((a_from, b_from));
        a_from += 1;
        b_from += 1;
    }
    let mut tail: Vec<(usize, usize)> = Vec::new();
    while a_to > a_from && b_to > b_from && a[a_to - 1] == b[b_to - 1] {
        a_to -= 1;
        b_to -= 1;
        tail.push((a_to, b_to));
    }

    if a_from < a_to && b_from < b_to {
        if let Some(found) = myers(a, a_from, a_to - a_from, b, b_from, b_to - b_from) {
            same.extend(found);
        } else if depth < MOST_DEPTH {
            let fixed = anchors(a, a_from, a_to, b, b_from, b_to);
            if !fixed.is_empty() {
                let mut old_at = a_from;
                let mut new_at = b_from;
                for (old_line, new_line) in fixed {
                    match_range(a, old_at, old_line, b, new_at, new_line, same, depth + 1);
                    same.push((old_line, new_line));
                    old_at = old_line + 1;
                    new_at = new_line + 1;
                }
                match_range(a, old_at, a_to, b, new_at, b_to, same, depth + 1);
            }
        }
    }

    tail.reverse();
    same.extend(tail);
}

/// Patience's fixed points: lines there exactly once in each range, as the longest run of them
/// that is in the same order on both sides. Empty when there are none.
fn anchors(
    a: &[&str],
    a_from: usize,
    a_to: usize,
    b: &[&str],
    b_from: usize,
    b_to: usize,
) -> Vec<(usize, usize)> {
    // Each line's place on either side, -1 for more than once and -2 for not yet seen.
    let mut seen: HashMap<&str, (isize, isize)> = HashMap::new();
    for i in a_from..a_to {
        let next = match seen.get(a[i]) {
            Some(had) => (-1, had.1),
            None => (i as isize, -2),
        };
        seen.insert(a[i], next);
    }
    for j in b_from..b_to {
        if let Some(had) = seen.get(b[j]).copied() {
            let new_side = if had.1 == -2 { j as isize } else { -1 };
            seen.insert(b[j], (had.0, new_side));
        }
    }

    let mut pairs: Vec<(usize, usize)> = seen
        .values()
        .filter(|(old_line, new_line)| *old_line >= 0 && *new_line >= 0)
        .map(|(old_line, new_line)| (*old_line as usize, *new_line as usize))
        .collect();
    pairs.sort_by_key(|pair| pair.0);

    // The longest run rising on the new side too (patience sorting).
    let mut tops: Vec<usize> = Vec::new();
    let mut back: Vec<isize> = vec![-1; pairs.len()];
    for i in 0..pairs.len() {
        let (mut low, mut high) = (0usize, tops.len());
        while low < high {
            let middle = (low + high) / 2;
            if pairs[tops[middle]].1 < pairs[i].1 {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        back[i] = if low > 0 { tops[low - 1] as isize } else { -1 };
        if low == tops.len() {
            tops.push(i);
        } else {
            tops[low] = i;
        }
    }

    let mut run = Vec::new();
    let mut at = tops.last().map_or(-1, |top| *top as isize);
    while at >= 0 {
        run.push(pairs[at as usize]);
        at = back[at as usize];
    }
    run.reverse();
    run
}

/// The lines that are the same in both ranges as pairs of where they are in each, in order.
/// Myers' greedy forward search with every step's furthest reaches kept to walk back through.
/// `None` for too many edits.
fn myers(
    a: &[&str],
    a_start: usize,
    n: usize,
    b: &[&str],
    b_start: usize,
    m: usize,
) -> Option<Vec<(usize, usize)>> {
    let max = n + m;
    let offset = (max + 1) as isize;
    let mut v: Vec<isize> = vec![0; 2 * max + 3];
    let at = |k: isize| (offset + k) as usize;
    let n_i = n as isize;
    let m_i = m as isize;

    let mut trace: Vec<Vec<isize>> = Vec::new();
    let mut found: Option<usize> = None;
    let limit = max.min(MOST_EDITS);

    let mut d = 0usize;
    'search: while d <= limit {
        let di = d as isize;
        let mut k = -di;
        while k <= di {
            let mut x = if k == -di || (k != di && v[at(k - 1)] < v[at(k + 1)]) {
                v[at(k + 1)]
            } else {
                v[at(k - 1)] + 1
            };
            let mut y = x - k;
            while x < n_i && y < m_i && y >= 0 && a[a_start + x as usize] == b[b_start + y as usize]
            {
                x += 1;
                y += 1;
            }
            v[at(k)] = x;
            if x >= n_i && y >= m_i {
                found = Some(d);
                break 'search;
            }
            k += 2;
        }
        // Where each diagonal got to after this many edits, -d to d.
        trace.push(v[at(-di)..=at(di)].to_vec());
        d += 1;
    }

    let found = found?;

    // Back from the end, every diagonal stretch is lines that are the same.
    let mut same: Vec<(usize, usize)> = Vec::new();
    let mut px = n_i;
    let mut py = m_i;
    for d in (1..=found).rev() {
        let di = d as isize;
        let previous = &trace[d - 1];
        let reach = |diagonal: isize| previous[(diagonal + di - 1) as usize];
        let k = px - py;
        let prev_k = if k == -di || (k != di && reach(k - 1) < reach(k + 1)) {
            k + 1
        } else {
            k - 1
        };
        let prev_x = reach(prev_k);
        let prev_y = prev_x - prev_k;

        while px > prev_x && py > prev_y {
            px -= 1;
            py -= 1;
            same.push((a_start + px as usize, b_start + py as usize));
        }
        px = prev_x;
        py = prev_y;
    }
    while px > 0 && py > 0 {
        px -= 1;
        py -= 1;
        same.push((a_start + px as usize, b_start + py as usize));
    }
    same.reverse();
    Some(same)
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
