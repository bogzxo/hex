//! Git stash list entry model and parser.
//!
//! Direct Rust port of C# `Hex.Core.Git.GitStashEntry`.

/// Format string passed to `git stash list`.
pub const STASH_LIST_FORMAT: &str = "%gd%x00%s%x00%ct";

/// A single Git stash entry (`stash@{0}` newest first).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitStashEntry {
    pub index: usize,
    pub name: String,
    pub message: String,
    pub timestamp_secs: i64,
}

impl GitStashEntry {
    /// Stash message stripped of the leading `"On <branch>: "` prefix Git adds automatically.
    #[must_use]
    pub fn short_message(&self) -> &str {
        if self.message.starts_with("On ") {
            if let Some(colon) = self.message.find(": ") {
                return &self.message[colon + 2..];
            }
        }
        &self.message
    }

    /// Parses `git stash list --format=%gd%x00%s%x00%ct` output.
    #[must_use]
    pub fn parse_list(output: &str) -> Vec<Self> {
        let mut entries = Vec::new();
        for raw_line in output.split('\n') {
            let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
            if line.is_empty() {
                continue;
            }
            let mut parts = line.split('\0');
            let (Some(name), Some(message), Some(time_raw)) =
                (parts.next(), parts.next(), parts.next())
            else {
                continue;
            };
            let Some(index) = parse_stash_index(name) else {
                continue;
            };
            let timestamp_secs = time_raw.parse::<i64>().unwrap_or(0);
            entries.push(Self {
                index,
                name: name.to_owned(),
                message: message.to_owned(),
                timestamp_secs,
            });
        }
        entries
    }
}

fn parse_stash_index(name: &str) -> Option<usize> {
    let open = name.find('{')?;
    let close = name[open + 1..].find('}')? + open + 1;
    name[open + 1..close].parse::<usize>().ok()
}
