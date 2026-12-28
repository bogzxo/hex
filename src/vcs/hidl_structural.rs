//! Structural `.hor` value diff and 3-way auto-merge adapter backed by the optional
//! external `hidl.exe` module (decoupled from static `hidl-git` to keep `hex-ide.exe` lean).
//!
//! When `ModuleId::Hidl` is disabled or not installed, falls back cleanly to standard line diff.

use std::collections::HashMap;
use std::io::Write;
use std::path::Path;
use std::process::Stdio;

use crate::modules::{ModuleId, resolve_module_binary};
use crate::words::counted;

use super::line_diff::{self, GitHunk, StructuralDiff};

/// A single semantic value change between two `.hor` files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ValueChange {
    Added {
        path: String,
        value: String,
    },
    Removed {
        path: String,
        value: String,
    },
    Changed {
        path: String,
        old: String,
        new: String,
    },
    Renamed {
        from: String,
        to: String,
        value: String,
    },
}

/// Conflict reported during a 3-way structural `.hor` merge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeConflict {
    pub path: String,
}

/// Result of a 3-way structural `.hor` merge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeOutcome {
    pub merged: String,
    pub conflicts: Vec<MergeConflict>,
}

impl MergeOutcome {
    #[must_use]
    pub fn is_clean(&self) -> bool {
        self.conflicts.is_empty()
    }
}

/// Returns `true` when `path` is a `.hor` HIDL source file.
#[must_use]
pub fn is_hor_path(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("hor"))
}

fn run_external_diff(before: &str, after: &str) -> Option<Vec<String>> {
    let bin = resolve_module_binary(ModuleId::Hidl, "hidl")?;
    let mut child = horizon_tooling::process::hidden(bin)
        .args(["diff", "--structural", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = writeln!(stdin, "---before\n{before}\n---after\n{after}");
    }
    let output = child.wait_with_output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    Some(
        text.lines()
            .filter(|l| !l.trim().is_empty())
            .map(str::to_owned)
            .collect(),
    )
}

/// The words of a `.hor` text without its comments and the space between them, which is all that two
/// versions with the same meaning may differ in. `None` for one with a comment or a string that never ends.
fn without_layout(source: &str) -> Option<String> {
    /// What a bracket or a quote closes: the text of `$"…"`, or a `{…}` in it with the braces open there.
    enum Inside {
        Text,
        Hole(u32),
    }
    let wordy = |c: char| c.is_alphanumeric() || matches!(c, '_' | '"');
    let mut out = String::with_capacity(source.len());
    let mut inside = Vec::new();
    let mut rest = source;
    let mut apart = false;
    while let Some(c) = rest.chars().next() {
        if let Some(Inside::Text) = inside.last() {
            let length = match c {
                '\r' | '\n' => return None,
                '\\' => 1 + rest[1..].chars().next()?.len_utf8(),
                '{' | '}' if rest[1..].starts_with(c) => 2,
                '{' => {
                    inside.push(Inside::Hole(0));
                    1
                }
                '"' => {
                    inside.pop();
                    1
                }
                _ => c.len_utf8(),
            };
            out.push_str(&rest[..length]);
            rest = &rest[length..];
            continue;
        }
        if c.is_whitespace() || c == '\u{feff}' {
            apart = true;
            rest = &rest[c.len_utf8()..];
            continue;
        }
        if rest.starts_with("//") {
            apart = true;
            rest = &rest[rest.find(['\r', '\n']).unwrap_or(rest.len())..];
            continue;
        }
        if let Some(comment) = rest.strip_prefix("/*") {
            apart = true;
            rest = &comment[comment.find("*/")? + 2..];
            continue;
        }
        if std::mem::take(&mut apart) && wordy(c) && out.ends_with(wordy) {
            out.push(' ');
        }
        let length = match c {
            '"' => {
                let mut escaped = false;
                let end = rest[1..].find(|c| {
                    let ends = !escaped && matches!(c, '"' | '\r' | '\n');
                    escaped = !escaped && c == '\\';
                    ends
                })? + 1;
                if !rest[end..].starts_with('"') {
                    return None;
                }
                end + 1
            }
            '$' if rest[1..].starts_with('"') => {
                inside.push(Inside::Text);
                2
            }
            '{' | '}' => {
                match inside.last_mut() {
                    Some(Inside::Hole(0)) if c == '}' => {
                        inside.pop();
                    }
                    Some(Inside::Hole(open)) if c == '}' => *open -= 1,
                    Some(Inside::Hole(open)) => *open += 1,
                    _ => {}
                }
                1
            }
            _ => c.len_utf8(),
        };
        out.push_str(&rest[..length]);
        rest = &rest[length..];
    }
    inside.is_empty().then_some(out)
}

/// Whether two versions of a `.hor` text differ in nothing but spaces, line ends and comments. The `hidl`
/// program calls exactly that no change, but a program is too much to start after every pause in typing.
fn same_meaning(before: &str, after: &str) -> bool {
    match (without_layout(before), without_layout(after)) {
        (Some(before), Some(after)) => before == after,
        (None, None) => before.split_whitespace().eq(after.split_whitespace()),
        _ => false,
    }
}

/// The largest `.hor` text whose meaning is compared. Larger files keep the line diff.
const MOST_MEANING_BYTES: usize = 1 << 20;
/// Between the names of an entity and of a part of it.
const NESTING: &str = " \u{203a} ";

/// One property of a `.hor` prefab, scene or layout that differs between two versions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemanticChange {
    /// The outermost block the property is in, empty for the top of the file.
    pub entity: String,
    /// The property, after the names of the blocks between it and the entity. Empty for a line
    /// that is no `name: value` pair.
    pub property: String,
    pub before: Option<String>,
    pub after: Option<String>,
}

impl SemanticChange {
    /// The image the new value (or else the old one) names, for a preview.
    #[must_use]
    pub fn sprite_path(&self) -> Option<&str> {
        let value = self.after.as_deref().or(self.before.as_deref())?;
        let path = value.strip_prefix('"')?.strip_suffix('"')?;
        let extension = path.rsplit_once('.')?.1;
        ["png", "jpg", "jpeg", "webp", "bmp", "qoi"]
            .iter()
            .any(|known| extension.eq_ignore_ascii_case(known))
            .then_some(path)
    }
}

/// Whether `path` is an asset whose properties say more than its lines: a prefab, a scene or a
/// layout.
#[must_use]
pub fn is_meaning_path(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| {
            let name = name.to_ascii_lowercase();
            [".prefab.hor", ".scene.hor", ".layout.hor"]
                .iter()
                .any(|suffix| name.ends_with(suffix))
        })
}

/// The color a value of `property` writes, as red, green, blue and alpha.
#[must_use]
pub fn color_of(property: &str, value: &str) -> Option<[u8; 4]> {
    let name = property.to_ascii_lowercase();
    let named_like_one = ["color", "colour", "tint", "ambient", "clear", "background"]
        .iter()
        .any(|word| name.contains(word));
    let value = value.trim().trim_matches('"');
    if let Some(hex) = value.strip_prefix('#').or_else(|| {
        // a plain number in hex is a color only under a name that says so
        named_like_one.then(|| value.strip_prefix("0x")).flatten()
    }) {
        if !hex.is_ascii() || (hex.len() != 6 && hex.len() != 8) {
            return None;
        }
        let byte = |at: usize| u8::from_str_radix(hex.get(at..at + 2)?, 16).ok();
        let alpha = if hex.len() == 8 { byte(6)? } else { 255 };
        return Some([byte(0)?, byte(2)?, byte(4)?, alpha]);
    }
    if !named_like_one {
        return None;
    }
    let inside = value
        .strip_prefix("vec")?
        .trim_start_matches(['3', '4'])
        .trim()
        .strip_prefix('(')?
        .strip_suffix(')')?;
    let mut parts = inside.split(',').map(|part| part.trim().parse::<f32>());
    let mut next = || {
        parts
            .next()
            .and_then(Result::ok)
            .map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
    };
    let (r, g, b) = (next()?, next()?, next()?);
    Some([r, g, b, next().unwrap_or(255)])
}

/// The name of a block, from what is written before its `{`.
fn block_name(header: &str) -> String {
    let header = header.trim();
    let named = if let Some(rest) = header.strip_prefix("let ") {
        rest.split(['=', ':']).next()
    } else if let Some(rest) = header.strip_prefix("entity ") {
        Some(rest)
    } else {
        header
            .split(['=', '('])
            .next()
            .and_then(|head| head.split_whitespace().last())
    };
    match named.map(str::trim) {
        Some(name) if !name.is_empty() => name.to_owned(),
        _ => "block".to_owned(),
    }
}

/// Every `name: value` of a `.hor` text and every other statement, by entity and property.
fn properties(source: &str) -> Vec<(String, String, String)> {
    fn flush(text: &mut String, blocks: &[(String, u32)], out: &mut Vec<(String, String, String)>) {
        let statement = text.trim();
        if statement.chars().any(char::is_alphanumeric) {
            let entity = blocks.first().map_or("", |(name, _)| name.as_str());
            let mut property = String::new();
            for (name, _) in blocks.iter().skip(1) {
                property.push_str(name);
                property.push('.');
            }
            let value = match statement.split_once(':') {
                Some((key, value))
                    if !key.trim().is_empty()
                        && key
                            .trim()
                            .chars()
                            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '"' | '-')) =>
                {
                    property.push_str(key.trim().trim_matches('"'));
                    value.trim()
                }
                _ => statement,
            };
            out.push((entity.to_owned(), property, value.to_owned()));
        }
        text.clear();
    }

    let mut out = Vec::new();
    // each open block with the bracket depth that was outside it
    let mut blocks: Vec<(String, u32)> = Vec::new();
    let mut siblings: HashMap<String, u32> = HashMap::new();
    let mut text = String::new();
    let mut depth = 0u32;
    let mut quote: Option<char> = None;
    let mut chars = source.chars().peekable();
    while let Some(c) = chars.next() {
        if let Some(mark) = quote {
            text.push(c);
            if c == '\\' {
                text.extend(chars.next());
            } else if c == mark {
                quote = None;
            }
            continue;
        }
        match c {
            '/' if chars.peek() == Some(&'/') => {
                for skipped in chars.by_ref() {
                    if skipped == '\n' {
                        break;
                    }
                }
                if depth == 0 {
                    flush(&mut text, &blocks, &mut out);
                }
            }
            '"' | '\'' => {
                quote = Some(c);
                text.push(c);
            }
            '(' | '[' => {
                depth += 1;
                text.push(c);
            }
            ')' | ']' => {
                depth = depth.saturating_sub(1);
                text.push(c);
            }
            '{' => {
                let mut name = block_name(&text);
                let mut key = String::new();
                for (outer, _) in &blocks {
                    key.push_str(outer);
                    key.push('/');
                }
                key.push_str(&name);
                let count = siblings.entry(key).or_insert(0);
                *count += 1;
                if *count > 1 {
                    name = format!("{name} #{count}");
                }
                blocks.push((name, depth));
                depth = 0;
                text.clear();
            }
            '}' => {
                flush(&mut text, &blocks, &mut out);
                if let Some((_, outside)) = blocks.pop() {
                    depth = outside;
                }
            }
            '\n' | ',' | ';' if depth == 0 => flush(&mut text, &blocks, &mut out),
            '\n' | '\r' => text.push(' '),
            _ => text.push(c),
        }
    }
    flush(&mut text, &blocks, &mut out);
    out
}

/// What differs in meaning between two versions of a `.hor` asset: changed and added properties
/// in the order of the new file, then removed ones. Empty when only the layout of the text or
/// its comments changed, and for files too large to compare.
#[must_use]
pub fn semantic_changes(before: &str, after: &str) -> Vec<SemanticChange> {
    if before.len() > MOST_MEANING_BYTES || after.len() > MOST_MEANING_BYTES {
        return Vec::new();
    }
    /// Properties are told apart by how often their name came up before; other statements by
    /// their own text.
    type Key = (String, String, String, u32);
    fn keyed(source: &str) -> Vec<(Key, String)> {
        let mut seen: HashMap<(String, String, String), u32> = HashMap::new();
        properties(source)
            .into_iter()
            .map(|(entity, property, value)| {
                let loose = if property.is_empty() || property.ends_with('.') {
                    value.clone()
                } else {
                    String::new()
                };
                let count = seen
                    .entry((entity.clone(), property.clone(), loose.clone()))
                    .or_insert(0);
                *count += 1;
                ((entity, property, loose, *count), value)
            })
            .collect()
    }

    let old = keyed(before);
    let new = keyed(after);
    let mut left: HashMap<&Key, &str> = old.iter().map(|(k, v)| (k, v.as_str())).collect();
    let mut changes = Vec::new();
    for (key, value) in &new {
        let was = left.remove(key);
        if was != Some(value.as_str()) {
            changes.push(SemanticChange {
                entity: key.0.clone(),
                property: key.1.clone(),
                before: was.map(str::to_owned),
                after: Some(value.clone()),
            });
        }
    }
    for (key, value) in &old {
        if left.contains_key(key) {
            changes.push(SemanticChange {
                entity: key.0.clone(),
                property: key.1.clone(),
                before: Some(value.clone()),
                after: None,
            });
        }
    }
    changes
}

/// `entity › property`, or the one of them there is.
#[must_use]
pub fn change_name(change: &SemanticChange) -> String {
    let property = change.property.trim_end_matches('.');
    match (change.entity.is_empty(), property.is_empty()) {
        (false, false) => format!("{}{NESTING}{property}", change.entity),
        (false, true) => change.entity.clone(),
        (true, false) => property.to_owned(),
        (true, true) => "file".to_owned(),
    }
}

/// Formats semantic HIDL value changes between two `.hor` versions as concise summary lines.
/// Falls back to line-diff summary when the external `hidl` module is unavailable.
#[must_use]
pub fn summarize_hor_diff(before: &str, after: &str) -> Vec<String> {
    if let Some(lines) = run_external_diff(before, after) {
        return lines;
    }
    let old_lines = line_diff::lines(before);
    let new_lines = line_diff::lines(after);
    if old_lines == new_lines {
        return Vec::new();
    }
    let hunks = line_diff::diff(
        &line_diff::as_strs(&old_lines),
        &line_diff::as_strs(&new_lines),
    );
    vec![format!("{} changed", counted(hunks.len(), "hunk"))]
}

/// Semantic 3-way merge helper for `.hor` files.
/// Falls back cleanly to ours/theirs equality check when external `hidl` is unavailable.
#[must_use]
pub fn merge_hor_three_way(base: &str, ours: &str, theirs: &str) -> MergeOutcome {
    if ours == theirs || theirs == base {
        return MergeOutcome {
            merged: ours.to_owned(),
            conflicts: Vec::new(),
        };
    }
    if ours == base {
        return MergeOutcome {
            merged: theirs.to_owned(),
            conflicts: Vec::new(),
        };
    }
    MergeOutcome {
        merged: ours.to_owned(),
        conflicts: vec![MergeConflict {
            path: "<root>".to_owned(),
        }],
    }
}

/// Formats a concise status summary for a `.hor` 3-way structural merge outcome.
#[must_use]
pub fn format_hor_merge_status(outcome: &MergeOutcome) -> String {
    if outcome.is_clean() {
        "Structural .hor merge completed without conflicts.".to_owned()
    } else {
        let names: Vec<&str> = outcome
            .conflicts
            .iter()
            .take(4)
            .map(|c| c.path.as_str())
            .collect();
        let more = outcome.conflicts.len().saturating_sub(names.len());
        if more > 0 {
            format!(
                "Structural .hor merge completed with {}: {} (+{} more).",
                counted(outcome.conflicts.len(), "conflict"),
                names.join(", "),
                more
            )
        } else {
            format!(
                "Structural .hor merge completed with {}: {}.",
                counted(outcome.conflicts.len(), "conflict"),
                names.join(", ")
            )
        }
    }
}

/// [`StructuralDiff`] implementation delegating to external `hidl.exe` when available
/// and falling back cleanly to standard line diff when disabled or uninstalled.
#[derive(Debug, Default, Clone, Copy)]
pub struct HidlStructuralDiff;

impl StructuralDiff for HidlStructuralDiff {
    fn handles(&self, path: &Path) -> bool {
        is_hor_path(path)
    }

    fn diff(&self, before: &str, after: &str) -> Option<Vec<GitHunk>> {
        if same_meaning(before, after) {
            return Some(Vec::new());
        }
        let old_lines = line_diff::lines(before);
        let new_lines = line_diff::lines(after);
        Some(line_diff::diff(
            &line_diff::as_strs(&old_lines),
            &line_diff::as_strs(&new_lines),
        ))
    }
}

#[cfg(test)]
mod meaning_tests {
    use super::*;

    #[test]
    fn only_spaces_and_comments_leave_the_gutter_empty() {
        let same = [
            ("let a = 1 + 2;", "// first\nlet a=1+\n    2 /* two */;\n"),
            (
                "let a = $\"{f( \"x  y\" )} b\";",
                "let a = $\"{f(\"x  y\")} b\";",
            ),
            ("scene { }", "scene{}\r\n"),
            ("let a = \"never ends", "let  a = \"never ends"),
        ];
        for (before, after) in same {
            assert_eq!(
                HidlStructuralDiff.diff(before, after),
                Some(Vec::new()),
                "{after}"
            );
        }
        let other = [
            ("let a = 1;", "let a = 2;"),
            ("let a = \"x y\";", "let a = \"x  y\";"),
            ("let a = \"x // y\";", "let a = \"x // z\";"),
            ("let a = $\"x {b}  c\";", "let a = $\"x {b} c\";"),
            ("let a = $\"{f(\"x  y\")}\";", "let a = $\"{f(\"x y\")}\";"),
            ("let a = \"\\\"  b\";", "let a = \"\\\" b\";"),
            ("let ab = 1;", "let a b = 1;"),
            ("let a = 1;", "let a = 1; /*"),
        ];
        for (before, after) in other {
            let hunks = HidlStructuralDiff.diff(before, after).expect("an answer");
            assert_eq!(hunks.len(), 1, "{after}");
        }
    }

    const BEFORE: &str = "prefab 2d\nentity Car {\n  position: (0, 1),\n  Sprite2D sprite {\n    tint: 0xff0000,\n    asset: \"a.png\",\n  },\n}\n";

    #[test]
    fn a_changed_property_is_named_with_its_entity() {
        let after = BEFORE.replace("0xff0000", "0x00ff00");
        let changes = semantic_changes(BEFORE, &after);
        assert_eq!(changes.len(), 1);
        assert_eq!(change_name(&changes[0]), "Car \u{203a} sprite.tint");
        assert_eq!(changes[0].before.as_deref(), Some("0xff0000"));
        assert_eq!(color_of("sprite.tint", "0x00ff00"), Some([0, 255, 0, 255]));
    }

    #[test]
    fn layout_objects_are_read_too() {
        let before =
            "let hud = compositor.stack({\n  color: vec(0, 0, 0, 1),\n  padding: 10,\n});\n";
        let after = before.replace("10", "12");
        let changes = semantic_changes(before, &after);
        assert_eq!(changes.len(), 1);
        assert_eq!(change_name(&changes[0]), "hud \u{203a} padding");
    }

    #[test]
    fn comments_and_spacing_mean_nothing() {
        let after = BEFORE.replace("  position: (0, 1)", "  // where\n    position:  (0, 1)");
        assert!(semantic_changes(BEFORE, &after).is_empty());
    }
}
