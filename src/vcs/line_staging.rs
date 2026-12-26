//! Exact line and range staging patch generator.
//!
//! Direct Rust port of C# `Hex.Core.Git.GitLineStaging`. Given a unified diff hunk, raw unified
//! diff text, or `(before, after)` text plus a selected line range, emits valid unified diff
//! patches with recalculated `@@` headers for `git apply --cached --unidiff-zero`,
//! `git apply --cached -R`, or `git apply -R`.

use std::collections::HashSet;
use std::ops::RangeInclusive;

use super::diff::{diff_lines, split_diff_lines};

/// Classification of a single line inside a unified diff hunk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PatchLineKind {
    Context,
    Added,
    Removed,
}

/// A single line inside a unified diff hunk with 1-based line numbers where applicable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PatchLine {
    pub kind: PatchLineKind,
    pub text: String,
    pub old_line: u32,
    pub new_line: u32,
    pub no_newline_at_end: bool,
}

/// A parsed unified diff hunk (`@@ -oldStart,oldCount +newStart,newCount @@`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PatchHunk {
    pub old_start: u32,
    pub old_count: u32,
    pub new_start: u32,
    pub new_count: u32,
    pub lines: Vec<PatchLine>,
    pub header_context: String,
}

/// A parsed file entry from a unified diff.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedFileDiff {
    pub old_path: String,
    pub new_path: String,
    pub hunks: Vec<PatchHunk>,
    pub is_new_file: bool,
    pub is_deleted_file: bool,
}

/// Parses unified diff output into per-file diff structures containing hunks and lines.
#[must_use]
pub fn parse_unified_diff_files(raw_diff: &str) -> Vec<ParsedFileDiff> {
    if raw_diff.trim().is_empty() {
        return Vec::new();
    }
    let normalized = raw_diff.replace("\r\n", "\n");
    let raw_lines: Vec<&str> = normalized.split('\n').collect();
    let mut files = Vec::new();

    let mut old_path = String::new();
    let mut new_path = String::new();
    let mut is_new_file = false;
    let mut is_deleted_file = false;
    let mut current_hunks: Vec<PatchHunk> = Vec::new();

    let flush_file = |files: &mut Vec<ParsedFileDiff>,
                      old_path: &mut String,
                      new_path: &mut String,
                      is_new_file: &mut bool,
                      is_deleted_file: &mut bool,
                      current_hunks: &mut Vec<PatchHunk>| {
        if current_hunks.is_empty() && old_path.is_empty() && new_path.is_empty() {
            return;
        }
        let resolved_old = if old_path.is_empty() {
            new_path.clone()
        } else {
            old_path.clone()
        };
        let resolved_new = if new_path.is_empty() {
            old_path.clone()
        } else {
            new_path.clone()
        };
        if !current_hunks.is_empty() {
            files.push(ParsedFileDiff {
                old_path: resolved_old,
                new_path: resolved_new,
                hunks: std::mem::take(current_hunks),
                is_new_file: *is_new_file,
                is_deleted_file: *is_deleted_file,
            });
        }
        old_path.clear();
        new_path.clear();
        *is_new_file = false;
        *is_deleted_file = false;
        current_hunks.clear();
    };

    let mut i = 0usize;
    while i < raw_lines.len() {
        let line = raw_lines[i];
        if line.starts_with("diff --git ") {
            flush_file(
                &mut files,
                &mut old_path,
                &mut new_path,
                &mut is_new_file,
                &mut is_deleted_file,
                &mut current_hunks,
            );
            if let Some((a, b)) = parse_diff_git_header(line) {
                old_path = a;
                new_path = b;
            }
            i += 1;
            continue;
        }
        if line.starts_with("new file mode ") {
            is_new_file = true;
            i += 1;
            continue;
        }
        if line.starts_with("deleted file mode ") {
            is_deleted_file = true;
            i += 1;
            continue;
        }
        if let Some(rest) = line.strip_prefix("--- ") {
            let parsed = strip_diff_prefix(rest.trim(), 'a');
            if parsed == "/dev/null" {
                is_new_file = true;
            } else if !parsed.is_empty() {
                old_path = parsed.to_owned();
            }
            i += 1;
            continue;
        }
        if let Some(rest) = line.strip_prefix("+++ ") {
            let parsed = strip_diff_prefix(rest.trim(), 'b');
            if parsed == "/dev/null" {
                is_deleted_file = true;
            } else if !parsed.is_empty() {
                new_path = parsed.to_owned();
            }
            i += 1;
            continue;
        }
        if let Some((old_start, old_count, new_start, new_count, header_context)) =
            parse_hunk_header(line)
        {
            i += 1;
            let mut hunk_lines: Vec<PatchLine> = Vec::new();
            let mut old_line = old_start.max(1);
            let mut new_line = new_start.max(1);
            while i < raw_lines.len() {
                let body = raw_lines[i];
                if body.starts_with("diff --git ")
                    || body.starts_with("--- ")
                    || body.starts_with("+++ ")
                    || body.starts_with("@@ ")
                {
                    break;
                }
                if body.starts_with("\\ No newline at end of file") {
                    if let Some(last) = hunk_lines.last_mut() {
                        last.no_newline_at_end = true;
                    }
                    i += 1;
                    continue;
                }
                if body.is_empty() {
                    if i == raw_lines.len() - 1 {
                        i += 1;
                        break;
                    }
                    hunk_lines.push(PatchLine {
                        kind: PatchLineKind::Context,
                        text: String::new(),
                        old_line,
                        new_line,
                        no_newline_at_end: false,
                    });
                    old_line += 1;
                    new_line += 1;
                    i += 1;
                    continue;
                }
                let mut chars = body.chars();
                let prefix = chars.next().unwrap_or('\0');
                let text = chars.as_str().to_owned();
                match prefix {
                    ' ' => {
                        hunk_lines.push(PatchLine {
                            kind: PatchLineKind::Context,
                            text,
                            old_line,
                            new_line,
                            no_newline_at_end: false,
                        });
                        old_line += 1;
                        new_line += 1;
                    }
                    '+' => {
                        hunk_lines.push(PatchLine {
                            kind: PatchLineKind::Added,
                            text,
                            old_line: 0,
                            new_line,
                            no_newline_at_end: false,
                        });
                        new_line += 1;
                    }
                    '-' => {
                        hunk_lines.push(PatchLine {
                            kind: PatchLineKind::Removed,
                            text,
                            old_line,
                            new_line: 0,
                            no_newline_at_end: false,
                        });
                        old_line += 1;
                    }
                    _ => break,
                }
                i += 1;
            }
            current_hunks.push(PatchHunk {
                old_start,
                old_count,
                new_start,
                new_count,
                lines: hunk_lines,
                header_context,
            });
            continue;
        }
        i += 1;
    }

    flush_file(
        &mut files,
        &mut old_path,
        &mut new_path,
        &mut is_new_file,
        &mut is_deleted_file,
        &mut current_hunks,
    );
    files
}

/// Builds a valid unified diff patch containing only `selected_indices` from `hunk`.
///
/// When `reverse` is `false` (staging), unselected `+` lines are dropped and unselected `-` lines
/// become context. When `reverse` is `true` (unstaging/reverting), unselected `-` lines are dropped
/// and unselected `+` lines become context so reverse-apply matches the target cleanly.
#[must_use]
pub fn build_patch(
    file_path: &str,
    hunk: &PatchHunk,
    selected_indices: &HashSet<usize>,
    reverse: bool,
    is_new_file: bool,
    is_deleted_file: bool,
) -> Option<String> {
    if hunk.lines.is_empty() || selected_indices.is_empty() {
        return None;
    }
    let normalized_path = normalize_relative_path(file_path);
    if normalized_path.is_empty() {
        return None;
    }

    let mut emitted: Vec<(char, &str, bool)> = Vec::with_capacity(hunk.lines.len());
    let mut old_count = 0u32;
    let mut new_count = 0u32;
    let mut has_any_change = false;

    for (i, line) in hunk.lines.iter().enumerate() {
        match line.kind {
            PatchLineKind::Context => {
                emitted.push((' ', &line.text, line.no_newline_at_end));
                old_count += 1;
                new_count += 1;
            }
            PatchLineKind::Added => {
                if selected_indices.contains(&i) {
                    emitted.push(('+', &line.text, line.no_newline_at_end));
                    new_count += 1;
                    has_any_change = true;
                } else if reverse {
                    emitted.push((' ', &line.text, line.no_newline_at_end));
                    old_count += 1;
                    new_count += 1;
                }
            }
            PatchLineKind::Removed => {
                if selected_indices.contains(&i) {
                    emitted.push(('-', &line.text, line.no_newline_at_end));
                    old_count += 1;
                    has_any_change = true;
                } else if !reverse {
                    emitted.push((' ', &line.text, line.no_newline_at_end));
                    old_count += 1;
                    new_count += 1;
                }
            }
        }
    }

    if !has_any_change {
        return None;
    }

    let old_start = if old_count == 0 {
        0
    } else {
        hunk.old_start.max(1)
    };
    let new_start = if new_count == 0 {
        0
    } else {
        hunk.new_start.max(1)
    };

    let mut out = String::new();
    append_file_header(
        &mut out,
        &normalized_path,
        is_new_file && !reverse && old_count == 0,
        is_deleted_file && !reverse && new_count == 0,
    );
    append_hunk_header(
        &mut out,
        old_start,
        old_count,
        new_start,
        new_count,
        &hunk.header_context,
    );
    for (prefix, text, no_newline) in emitted {
        out.push(prefix);
        out.push_str(text);
        out.push('\n');
        if no_newline {
            out.push_str("\\ No newline at end of file\n");
        }
    }
    Some(out)
}

/// Builds a patch from raw unified diff text selecting flat indices across all hunks of the first file.
#[must_use]
pub fn build_patch_from_raw(
    raw_unified_diff: &str,
    selected_indices: &HashSet<usize>,
    reverse: bool,
    file_path_override: Option<&str>,
) -> Option<String> {
    if raw_unified_diff.trim().is_empty() || selected_indices.is_empty() {
        return None;
    }
    let mut parsed = parse_unified_diff_files(raw_unified_diff);
    if parsed.is_empty() {
        let override_path = file_path_override.filter(|p| !p.trim().is_empty())?;
        let norm = normalize_relative_path(override_path);
        let synthetic = format!("--- a/{norm}\n+++ b/{norm}\n{raw_unified_diff}");
        parsed = parse_unified_diff_files(&synthetic);
        if parsed.is_empty() {
            return None;
        }
    }

    let file = &parsed[0];
    if file.hunks.is_empty() {
        return None;
    }
    let target = file_path_override
        .filter(|p| !p.trim().is_empty())
        .unwrap_or_else(|| {
            if file.new_path != "/dev/null" {
                &file.new_path
            } else {
                &file.old_path
            }
        });

    if file.hunks.len() == 1 {
        return build_patch(
            target,
            &file.hunks[0],
            selected_indices,
            reverse,
            file.is_new_file,
            file.is_deleted_file,
        );
    }

    let mut body = String::new();
    let mut offset = 0usize;
    let mut matched = 0usize;
    for hunk in &file.hunks {
        let mut local = HashSet::new();
        for i in 0..hunk.lines.len() {
            if selected_indices.contains(&(offset + i)) {
                local.insert(i);
            }
        }
        offset += hunk.lines.len();
        if local.is_empty() {
            continue;
        }
        let Some(patch) = build_patch(
            target,
            hunk,
            &local,
            reverse,
            file.is_new_file,
            file.is_deleted_file,
        ) else {
            continue;
        };
        let Some(at) = patch.find("@@ ") else {
            continue;
        };
        if matched == 0 {
            body.push_str(&patch);
        } else {
            body.push_str(&patch[at..]);
        }
        matched += 1;
    }
    (matched > 0).then_some(body)
}

/// Builds a patch staging/unstaging/reverting changes intersecting `[start_line..=end_line]` (0-based in `after_text`).
#[must_use]
pub fn build_patch_for_line_range(
    file_path: &str,
    before_text: &str,
    after_text: &str,
    start_line: usize,
    end_line: usize,
    reverse: bool,
) -> Option<String> {
    let picked = start_line.min(end_line)..=start_line.max(end_line);
    let path = normalize_relative_path(file_path);
    if path.is_empty() {
        return None;
    }
    let (before, after) = (before_text.replace("\r\n", "\n"), after_text.replace("\r\n", "\n"));
    // Deleted lines are above a line of the editor. The line over them stands for them too when nothing else is picked.
    let made = [0, 1].into_iter().find_map(|over| with_picked(&before, &after, &picked, over, reverse))?;
    let (from, to) = if reverse { (made, after) } else { (before, made) };
    unified(&path, &from, &to, !reverse && from.is_empty())
}

/// `before` with the picked changes made to it. With `reverse`, `after` with them taken back. `None` when none is picked.
/// Lines deleted up to `over` lines below the last picked one count as picked.
fn with_picked(before: &str, after: &str, picked: &RangeInclusive<usize>, over: usize, reverse: bool) -> Option<String> {
    let lines = |text| if text == "" { Vec::new() } else { split_diff_lines(text) };
    let (old, new) = (lines(before), lines(after));
    let mut made: Vec<&str> = Vec::with_capacity(old.len().max(new.len()));
    let (mut same_from, mut any) = (0, false);
    for hunk in diff_lines(&old, &new) {
        let removed = &old[hunk.old_start..hunk.old_start + hunk.old_count];
        let added = &new[hunk.new_start..hunk.new_start + hunk.new_count];
        let takes: Vec<bool> = (hunk.new_start..).take(added.len()).map(|line| picked.contains(&line)).collect();
        let takes_all = if added.is_empty() {
            (*picked.start()..=picked.end() + over).contains(&hunk.new_start)
        } else {
            takes.iter().all(|taken| *taken)
        };
        any |= takes_all || takes.contains(&true);
        made.extend(&old[same_from..hunk.old_start]);
        same_from = hunk.old_start + hunk.old_count;
        if removed.len() == added.len() {
            // Each new line stands for the old one it replaces, and stays in its place.
            made.extend(takes.iter().zip(removed.iter().zip(added)).map(|(taken, (old, new))| if *taken == reverse { old } else { new }));
        } else {
            if takes_all == reverse {
                made.extend(removed);
            }
            made.extend(takes.iter().zip(added).filter(|(taken, _)| **taken != reverse).map(|(_, line)| line));
        }
    }
    made.extend(&old[same_from..]);
    // Some lines of a new file. The last of them ends like the others.
    if old.is_empty() && !reverse && !picked.contains(&new.len().saturating_sub(1)) {
        made.push("");
    }
    any.then(|| made.join("\n"))
}

/// The change from one text to the other as git writes it. `None` when they are the same.
fn unified(path: &str, from: &str, to: &str, is_new: bool) -> Option<String> {
    const CONTEXT: usize = 3;
    // Each line keeps its newline, so a last one without is another line than one that has it.
    let old: Vec<&str> = from.split_inclusive('\n').collect();
    let new: Vec<&str> = to.split_inclusive('\n').collect();
    let hunks = diff_lines(&old, &new);
    let mut out = String::new();
    append_file_header(&mut out, path, is_new, false);
    // Changes whose surroundings would touch are one hunk, because git wants each line only once.
    for near in hunks.chunk_by(|one, next| next.old_start - (one.old_start + one.old_count) <= 2 * CONTEXT) {
        let (first, last) = (near[0], near[near.len() - 1]);
        let above = first.old_start.min(CONTEXT);
        let old_at = first.old_start - above;
        let new_at = first.new_start - above;
        let last_end = last.old_start + last.old_count;
        let below = (old.len() - last_end).min(CONTEXT);
        let old_count = last_end + below - old_at;
        let new_count = last.new_start + last.new_count + below - new_at;
        // A side without a line is said to start at the line above.
        let start = |at: usize, count: usize| (at + usize::from(count > 0)) as u32;
        let (old_start, new_start) = (start(old_at, old_count), start(new_at, new_count));
        append_hunk_header(&mut out, old_start, old_count as u32, new_start, new_count as u32, "");

        let mut put = |sign: char, lines: &[&str]| {
            for line in lines {
                out.push(sign);
                out.push_str(line);
                if !line.ends_with('\n') {
                    out.push_str("\n\\ No newline at end of file\n");
                }
            }
        };
        let mut same_from = old_at;
        for hunk in near {
            put(' ', &old[same_from..hunk.old_start]);
            put('-', &old[hunk.old_start..hunk.old_start + hunk.old_count]);
            put('+', &new[hunk.new_start..hunk.new_start + hunk.new_count]);
            same_from = hunk.old_start + hunk.old_count;
        }
        put(' ', &old[same_from..last_end + below]);
    }
    (!hunks.is_empty()).then_some(out)
}

fn append_file_header(out: &mut String, normalized_path: &str, is_new: bool, is_deleted: bool) {
    if is_new {
        out.push_str("new file mode 100644\n--- /dev/null\n+++ b/");
        out.push_str(normalized_path);
        out.push('\n');
    } else if is_deleted {
        out.push_str("deleted file mode 100644\n--- a/");
        out.push_str(normalized_path);
        out.push_str("\n+++ /dev/null\n");
    } else {
        out.push_str("--- a/");
        out.push_str(normalized_path);
        out.push_str("\n+++ b/");
        out.push_str(normalized_path);
        out.push('\n');
    }
}

fn append_hunk_header(
    out: &mut String,
    old_start: u32,
    old_count: u32,
    new_start: u32,
    new_count: u32,
    context: &str,
) {
    out.push_str(&format!("@@ -{old_start},{old_count} +{new_start},{new_count} @@"));
    if !context.is_empty() {
        out.push(' ');
        out.push_str(context);
    }
    out.push('\n');
}

fn normalize_relative_path(path: &str) -> String {
    let mut normalized = path.trim().replace('\\', "/");
    if let Some(rest) = normalized
        .strip_prefix("a/")
        .or_else(|| normalized.strip_prefix("b/"))
    {
        normalized = rest.to_owned();
    }
    while let Some(rest) = normalized.strip_prefix("./") {
        normalized = rest.to_owned();
    }
    normalized
}

fn strip_diff_prefix(path: &str, expected: char) -> &str {
    if path == "/dev/null" {
        return path;
    }
    let path = match path.find('\t') {
        Some(tab) => &path[..tab],
        None => path,
    };
    let mut chars = path.chars();
    if chars.next() == Some(expected) && chars.next() == Some('/') {
        chars.as_str()
    } else {
        path
    }
}

fn parse_diff_git_header(line: &str) -> Option<(String, String)> {
    let rest = line.strip_prefix("diff --git ")?.trim();
    let b_idx = rest.find(" b/")?;
    let left = rest[..b_idx].trim();
    let right = rest[b_idx + 1..].trim();
    let a = left.strip_prefix("a/").unwrap_or(left);
    let b = right.strip_prefix("b/").unwrap_or(right);
    (!a.is_empty() && !b.is_empty()).then(|| (a.to_owned(), b.to_owned()))
}

fn parse_hunk_header(line: &str) -> Option<(u32, u32, u32, u32, String)> {
    let rest = line.strip_prefix("@@ -")?;
    let close = rest.find(" @@")?;
    let ranges = rest[..close].trim();
    let (old_part, new_part) = ranges.split_once('+')?;
    let (os, oc) = parse_range_pair(old_part.trim())?;
    let (ns, nc) = parse_range_pair(new_part.trim())?;
    let context = rest[close + 3..].trim_start().to_owned();
    Some((os, oc, ns, nc, context))
}

fn parse_range_pair(part: &str) -> Option<(u32, u32)> {
    match part.split_once(',') {
        Some((s, c)) => Some((s.parse().ok()?, c.parse().ok()?)),
        None => Some((part.parse().ok()?, 1)),
    }
}
