//! Minimal `.editorconfig` reader matching C# `HexEditorConfig.cs`.
//!
//! Walks upward from a file's folder up to `MOST_FOLDERS` (32), stopping at the first
//! file with `root = true`, then merges matching sections furthest-to-nearest.

use horizon_ui::settings::SettingsStorage;
use regex::Regex;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

pub const EDITORCONFIG_FILE: &str = ".editorconfig";
const MOST_FOLDERS: usize = 32;

/// Editor-relevant values extracted from matching `.editorconfig` files.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EditorConfigValues {
    pub use_tabs: Option<bool>,
    pub indent_size: Option<i32>,
    pub tab_width: Option<i32>,
    pub trim_trailing_whitespace: Option<bool>,
    pub insert_final_newline: Option<bool>,
}

impl EditorConfigValues {
    pub fn any(&self) -> bool {
        self.use_tabs.is_some()
            || self.indent_size.is_some()
            || self.tab_width.is_some()
            || self.trim_trailing_whitespace.is_some()
            || self.insert_final_newline.is_some()
    }
}

/// A parsed `.editorconfig` section (`glob` and lowercased `key -> value` pairs).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditorConfigSection {
    pub glob: String,
    pub pairs: BTreeMap<String, String>,
}

/// Result of parsing a single `.editorconfig` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedEditorConfig {
    pub root: bool,
    pub sections: Vec<EditorConfigSection>,
}

/// Evaluates `.editorconfig` rules applying to `file_path` using caller-supplied `storage`.
pub fn for_path(file_path: &Path, storage: &dyn SettingsStorage) -> EditorConfigValues {
    let mut found: Vec<(PathBuf, ParsedEditorConfig)> = Vec::new();
    let mut cursor = file_path.parent();
    for _ in 0..MOST_FOLDERS {
        let Some(folder) = cursor else {
            break;
        };
        if folder.as_os_str().is_empty() {
            break;
        }
        let candidate = folder.join(EDITORCONFIG_FILE);
        if storage.exists(&candidate)
            && let Ok(text) = storage.read(&candidate)
        {
            let parsed = parse_editorconfig(&text);
            let is_root = parsed.root;
            found.push((folder.to_path_buf(), parsed));
            if is_root {
                break;
            }
        }
        cursor = folder.parent();
    }

    let mut pairs = BTreeMap::new();
    for (folder, parsed) in found.into_iter().rev() {
        let relative = file_path
            .strip_prefix(&folder)
            .ok()
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or_default();
        if relative.is_empty() {
            continue;
        }
        for section in &parsed.sections {
            if matches_glob(&section.glob, &relative) {
                for (k, v) in &section.pairs {
                    pairs.insert(k.clone(), v.clone());
                }
            }
        }
    }
    evaluate_values(&pairs)
}

/// Parses raw `.editorconfig` file text into `root` flag and ordered sections.
pub fn parse_editorconfig(text: &str) -> ParsedEditorConfig {
    let mut root = false;
    let mut sections: Vec<EditorConfigSection> = Vec::new();
    let mut current: Option<EditorConfigSection> = None;

    for raw in text.split('\n') {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') {
            if let Some(prev) = current.take() {
                sections.push(prev);
            }
            if let Some(end) = line.rfind(']')
                && end > 1
            {
                current = Some(EditorConfigSection {
                    glob: line[1..end].trim().to_string(),
                    pairs: BTreeMap::new(),
                });
            }
            continue;
        }
        let Some(eq) = line.find('=') else {
            continue;
        };
        if eq == 0 {
            continue;
        }
        let key = line[..eq].trim().to_ascii_lowercase();
        let mut value = line[eq + 1..].trim();
        if let Some(idx) = value.find([';', '#'])
            && idx > 0
            && value.as_bytes()[idx - 1].is_ascii_whitespace()
        {
            value = value[..idx].trim_end();
        }
        let value = value.to_ascii_lowercase();
        if let Some(sec) = current.as_mut() {
            sec.pairs.insert(key, value);
        } else if key == "root" {
            root = value == "true";
        }
    }
    if let Some(prev) = current {
        sections.push(prev);
    }
    ParsedEditorConfig { root, sections }
}

/// Resolves `EditorConfigValues` from merged key/value pairs (`indent_size = tab` inherits `tab_width`).
pub fn evaluate_values(pairs: &BTreeMap<String, String>) -> EditorConfigValues {
    let mut use_tabs = match pairs.get("indent_style").map(String::as_str) {
        Some("tab") => Some(true),
        Some("space") => Some(false),
        _ => None,
    };
    let mut tab_width = pairs.get("tab_width").and_then(|s| parse_whole(s));
    let sized = pairs.get("indent_size").map(String::as_str);
    let mut indent_size = if sized == Some("tab") {
        use_tabs = use_tabs.or(Some(true));
        tab_width
    } else {
        sized.and_then(parse_whole)
    };
    tab_width = tab_width.or(indent_size);
    indent_size = indent_size.or(tab_width);

    EditorConfigValues {
        use_tabs,
        indent_size,
        tab_width,
        trim_trailing_whitespace: pairs.get("trim_trailing_whitespace").and_then(|s| parse_flag(s)),
        insert_final_newline: pairs.get("insert_final_newline").and_then(|s| parse_flag(s)),
    }
}

fn parse_whole(text: &str) -> Option<i32> {
    text.parse::<i32>().ok().filter(|v| (1..=64).contains(v))
}

fn parse_flag(text: &str) -> Option<bool> {
    match text {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

/// Matches an `.editorconfig` section glob against a forward-slash relative path.
pub fn matches_glob(glob: &str, relative: &str) -> bool {
    if glob.is_empty() {
        return false;
    }
    let pattern = if glob.contains('/') {
        glob.trim_start_matches('/').to_string()
    } else {
        format!("**/{glob}")
    };
    let regex_body = to_regex(&pattern);
    let prefix = if cfg!(windows) { "(?i)^" } else { "^" };
    Regex::new(&format!("{prefix}{regex_body}$"))
        .is_ok_and(|re| re.is_match(relative))
}

fn to_regex(glob: &str) -> String {
    let chars: Vec<char> = glob.chars().collect();
    let mut out = String::with_capacity(glob.len() * 2);
    let mut braces = 0usize;
    let mut i = 0usize;
    while i < chars.len() {
        match chars[i] {
            '*' if i + 1 < chars.len() && chars[i + 1] == '*' => {
                i += 1;
                if i + 1 < chars.len() && chars[i + 1] == '/' {
                    i += 1;
                    out.push_str("(?:.*/)?");
                } else {
                    out.push_str(".*");
                }
            }
            '*' => out.push_str("[^/]*"),
            '?' => out.push_str("[^/]"),
            '{' => {
                braces += 1;
                out.push_str("(?:");
            }
            '}' if braces > 0 => {
                braces -= 1;
                out.push(')');
            }
            ',' if braces > 0 => out.push('|'),
            '[' => {
                if let Some(rel_close) = chars[i + 1..].iter().position(|&c| c == ']') {
                    let close = i + 1 + rel_close;
                    let inner: String = chars[i + 1..close].iter().collect();
                    out.push('[');
                    if let Some(rest) = inner.strip_prefix('!') {
                        out.push('^');
                        out.push_str(&regex::escape(rest));
                    } else {
                        out.push_str(&regex::escape(&inner));
                    }
                    out.push(']');
                    i = close;
                } else {
                    out.push_str("\\[");
                }
            }
            '\\' if i + 1 < chars.len() => {
                i += 1;
                out.push_str(&regex::escape(&chars[i].to_string()));
            }
            c => out.push_str(&regex::escape(&c.to_string())),
        }
        i += 1;
    }
    if braces == 0 {
        out
    } else {
        regex::escape(glob)
    }
}
