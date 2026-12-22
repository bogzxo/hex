//! Git blame porcelain parser and relative timestamp formatter.
//!
//! Direct Rust port of C# `Hex.Core.Git.GitBlame` and `Hex.Dawn.HexGit.Ago`.

use std::collections::{HashMap, HashSet};

/// Blame metadata for a single source line. Uncommitted lines have `commit: None`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GitBlameLine {
    /// Full SHA-1 (40) or SHA-256 (64) commit hash, or `None` for working-tree lines.
    pub commit: Option<String>,
    pub author: String,
    pub mail: String,
    pub timestamp_secs: i64,
    /// Author timezone offset in minutes east of UTC (e.g. `+0200` -> `120`).
    pub tz_offset_minutes: i32,
    pub summary: String,
}

impl GitBlameLine {
    #[must_use]
    pub fn committed(&self) -> bool {
        self.commit.is_some()
    }

    /// Abbreviated 8-character hash matching `git log --oneline`.
    #[must_use]
    pub fn short_hash(&self) -> &str {
        match &self.commit {
            Some(hash) => &hash[..hash.len().min(8)],
            None => "",
        }
    }

    /// Compact inline metadata hint matching C# `HexGit.NoteOf`.
    #[must_use]
    pub fn inline_note(&self, now_secs: i64) -> String {
        if !self.committed() {
            return "\u{00B7} Not Committed Yet".to_owned();
        }
        let ago = format_relative_time(self.timestamp_secs, now_secs);
        if self.summary.is_empty() {
            format!("\u{00B7} {}, {ago}", self.author)
        } else {
            format!("\u{00B7} {}, {ago} \u{2022} {}", self.author, self.summary)
        }
    }
}

/// Parses `git blame --porcelain` output into one [`GitBlameLine`] per line of the file.
///
/// Deduplicates commit records and author strings matching C# `GitBlame.Parse`.
#[must_use]
pub fn parse_blame_porcelain(porcelain: &str) -> Vec<GitBlameLine> {
    let mut lines: Vec<GitBlameLine> = Vec::new();
    let mut commits: HashMap<String, GitBlameLine> = HashMap::new();
    let mut strings: HashSet<String> = HashSet::new();

    let mut current_known: Option<GitBlameLine> = None;
    let mut hash: Option<String> = None;
    let mut author = String::new();
    let mut mail = String::new();
    let mut summary = String::new();
    let mut time: i64 = 0;
    let mut zone: i32 = 0;

    for raw_line in porcelain.split('\n') {
        let raw = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if raw.is_empty() {
            continue;
        }

        // Source line content (prefixed with '\t') terminates the metadata block for this line.
        if raw.starts_with('\t') {
            if let Some(known) = &current_known {
                lines.push(known.clone());
                continue;
            }
            let Some(commit_hash) = hash.take() else {
                continue;
            };
            let entry = commits
                .entry(commit_hash.clone())
                .or_insert_with(|| GitBlameLine {
                    commit: (!is_all_zeros(&commit_hash)).then_some(commit_hash),
                    author: std::mem::take(&mut author),
                    mail: std::mem::take(&mut mail),
                    timestamp_secs: time,
                    tz_offset_minutes: zone,
                    summary: std::mem::take(&mut summary),
                })
                .clone();
            current_known = Some(entry.clone());
            lines.push(entry);
            continue;
        }

        let (key, value) = match raw.find(' ') {
            Some(space) => (&raw[..space], &raw[space + 1..]),
            None => (raw, ""),
        };

        // Header line: "<hash> <orig-line> <final-line> [<num-lines>]" (SHA-1=40, SHA-256=64).
        if (key.len() == 40 || key.len() == 64) && is_lower_hex(key) {
            if let Some(known) = commits.get(key) {
                current_known = Some(known.clone());
                hash = None;
            } else {
                current_known = None;
                hash = Some(key.to_owned());
                author.clear();
                mail.clear();
                summary.clear();
                time = 0;
                zone = 0;
            }
            continue;
        }

        if current_known.is_some() {
            continue;
        }

        match key {
            "author" => author = intern(&mut strings, value),
            "author-mail" => mail = intern(&mut strings, value.trim_matches(['<', '>'])),
            "author-time" => {
                if let Ok(parsed) = value.parse::<i64>() {
                    time = parsed;
                }
            }
            "author-tz" => zone = parse_tz_minutes(value),
            "summary" => summary = value.to_owned(),
            _ => {}
        }
    }

    lines
}

/// Formats a Unix timestamp as a human-friendly relative string matching C# `HexGit.Ago`.
#[must_use]
pub fn format_relative_time(timestamp_secs: i64, now_secs: i64) -> String {
    if timestamp_secs <= 0 {
        return String::new();
    }
    let elapsed = (now_secs - timestamp_secs).max(0);
    if elapsed < 60 {
        return "just now".to_owned();
    }
    let minutes = elapsed / 60;
    if minutes < 60 {
        return plural(minutes, "minute");
    }
    let hours = minutes / 60;
    if hours < 24 {
        return plural(hours, "hour");
    }
    let days = hours / 24;
    if days < 30 {
        return plural(days, "day");
    }
    let months = days / 30;
    if months < 12 {
        return plural(months, "month");
    }
    plural(days / 365, "year")
}

/// Current wall-clock time as Unix epoch seconds (0 if clock is before epoch).
#[must_use]
pub fn now_unix_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn plural(count: i64, unit: &str) -> String {
    if count == 1 {
        let article = if unit == "hour" { "an" } else { "a" };
        format!("{article} {unit} ago")
    } else {
        format!("{count} {unit}s ago")
    }
}

fn intern(set: &mut HashSet<String>, value: &str) -> String {
    if value.is_empty() {
        return String::new();
    }
    if let Some(existing) = set.get(value) {
        return existing.clone();
    }
    let owned = value.to_owned();
    set.insert(owned.clone());
    owned
}

fn is_lower_hex(word: &str) -> bool {
    word.bytes()
        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn is_all_zeros(word: &str) -> bool {
    word.bytes().all(|b| b == b'0')
}

fn parse_tz_minutes(value: &str) -> i32 {
    let bytes = value.as_bytes();
    if bytes.len() != 5 {
        return 0;
    }
    let sign = match bytes[0] {
        b'-' => -1,
        b'+' => 1,
        _ => return 0,
    };
    let (Ok(hours), Ok(minutes)) = (value[1..3].parse::<i32>(), value[3..5].parse::<i32>()) else {
        return 0;
    };
    sign * (hours * 60 + minutes)
}
