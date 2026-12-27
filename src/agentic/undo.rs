//! What each turn of an agent changed, kept so that it can be taken back: a whole turn, one file
//! or one hunk. Only the files a turn touched are kept, their text before and after, on disk under
//! the chat's own folder and never more than [`MOST_BYTES_PER_CHAT`] of it.
//!
//! Taking something back never writes over later work: where the user changed the same lines since,
//! it says so and leaves the file alone. Every text here has `\n` line endings; the caller puts
//! back the file's own.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::vcs::line_diff::{self, GitHunk};

/// The most kept for one chat; the oldest turns go first.
pub const MOST_BYTES_PER_CHAT: u64 = 50 * 1024 * 1024;
/// The largest file whose text is kept.
const MOST_FILE_BYTES: u64 = 4 * 1024 * 1024;
/// The most files remembered as being there before a turn.
const MOST_EXISTING: usize = 50_000;
/// The most hunks listed for one file.
const MOST_HUNKS: usize = 24;

/// One line range of a file that a turn changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HunkSummary {
    /// 1-based, in the file as the turn left it.
    pub line: usize,
    pub added: usize,
    pub removed: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileSummary {
    pub path: PathBuf,
    /// The file name, for the list.
    pub name: String,
    pub created: bool,
    pub deleted: bool,
    /// What was there before is known, so it can be put back.
    pub undoable: bool,
    pub hunks: Vec<HunkSummary>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnSummary {
    pub number: u32,
    /// The first line of what was asked.
    pub label: String,
    pub files: Vec<FileSummary>,
}

/// What a file held before a turn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Before {
    Absent,
    Text(String),
    /// It was written before Hex could read it.
    Unknown,
}

/// The kept state of one file of one turn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stored {
    pub path: PathBuf,
    pub before: Before,
    /// `None` when the turn deleted the file.
    pub after: Option<String>,
}

#[derive(Debug)]
struct Touched {
    path: PathBuf,
    /// The file as Hex first saw it in this turn; `Some(None)` when it was not there.
    early: Option<Option<String>>,
    edits: Vec<(String, String)>,
    /// The whole text of the last full write.
    written: Option<String>,
}

/// The turn that is running.
#[derive(Debug)]
pub struct ActiveTurn {
    label: String,
    files: Vec<Touched>,
    /// Keys of the files there when the turn began, filled by a thread.
    existing: std::sync::mpsc::Receiver<Option<HashSet<String>>>,
}

fn lf(text: &str) -> String {
    text.replace("\r\n", "\n")
}

/// The text of a file with `\n` endings: `Ok(None)` when it is not there.
pub fn read_text(path: &Path) -> Result<Option<String>, ()> {
    match fs::metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Ok(meta) if meta.len() <= MOST_FILE_BYTES => fs::read_to_string(path)
            .map(|text| Some(lf(&text)))
            .map_err(|_| ()),
        _ => Err(()),
    }
}

fn key(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    if cfg!(windows) {
        text.to_lowercase()
    } else {
        text
    }
}

fn walk_files(root: &Path) -> Option<HashSet<String>> {
    let mut found = HashSet::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                let name = entry.file_name();
                if !["target", "node_modules", ".git", "bin", "obj"]
                    .iter()
                    .any(|skipped| name.eq_ignore_ascii_case(skipped))
                {
                    folders.push(entry.path());
                }
            } else {
                if found.len() >= MOST_EXISTING {
                    return None;
                }
                found.insert(key(&entry.path()));
            }
        }
    }
    Some(found)
}

/// `content` with the edits `(old, new)` undone, newest first. `None` when any of them can't be
/// undone for certain: its new text is gone, was changed or is there more than once.
#[must_use]
pub fn revert_edits(content: &str, edits: &[(String, String)]) -> Option<String> {
    let crlf = content.contains("\r\n");
    let ending = |text: &str| {
        if crlf {
            lf(text).replace('\n', "\r\n")
        } else {
            lf(text)
        }
    };
    let mut text = content.to_owned();
    for (old, new) in edits.iter().rev() {
        let (old, new) = (ending(old), ending(new));
        if old.is_empty() || new.is_empty() {
            return None;
        }
        // An edit that never landed, or was undone already: its new text is only part of the old.
        if old.contains(&new) && text.contains(&old) {
            return None;
        }
        let mut found = text.match_indices(&new);
        let (at, _) = found.next()?;
        if found.next().is_some() {
            return None;
        }
        text.replace_range(at..at + new.len(), &old);
    }
    Some(text)
}

impl ActiveTurn {
    /// Starts to follow a turn run in `folder`, for the request `asked`.
    #[must_use]
    pub fn begin(folder: &Path, asked: &str) -> Self {
        let (send, existing) = std::sync::mpsc::channel();
        let folder = folder.to_path_buf();
        std::thread::spawn(move || {
            // the turn may be over and forgotten
            let _ = send.send(walk_files(&folder));
        });
        let first = asked.lines().map(str::trim).find(|line| !line.is_empty());
        Self {
            label: first.unwrap_or("").chars().take(48).collect(),
            files: Vec::new(),
            existing,
        }
    }

    /// The files that the agent has changed so far.
    pub fn paths(&self) -> impl Iterator<Item = &Path> {
        self.files.iter().map(|file| file.path.as_path())
    }

    /// The agent said it changes `path`: `old` became `new`, or `new` is the whole file.
    pub fn touched(&mut self, path: &Path, tool: &str, old: &str, new: &str) {
        let at = match self.files.iter().position(|f| key(&f.path) == key(path)) {
            Some(at) => at,
            None => {
                self.files.push(Touched {
                    path: path.to_path_buf(),
                    early: read_text(path).ok(),
                    edits: Vec::new(),
                    written: None,
                });
                self.files.len() - 1
            }
        };
        let file = &mut self.files[at];
        if tool == "Write" {
            file.written = Some(lf(new));
            file.edits.clear();
        } else {
            file.edits.push((lf(old), lf(new)));
        }
    }

    /// The turn is over: works out what each file held before and holds now. `known` gives the
    /// text Hex had of a file, such as an open tab's saved text.
    fn settle(self, known: impl Fn(&Path) -> Option<String>) -> (String, Vec<Stored>) {
        let existing = self.existing.try_recv().ok().flatten();
        let mut stored = Vec::new();
        for file in self.files {
            let Ok(now) = read_text(&file.path) else {
                continue;
            };
            let unrecorded = file.written.is_some()
                || file.edits.is_empty()
                || file.edits.iter().any(|(o, n)| o.is_empty() || n.is_empty());
            let undone = (!unrecorded)
                .then(|| {
                    now.as_deref()
                        .and_then(|now| revert_edits(now, &file.edits))
                })
                .flatten();
            let early = file.early;
            let before = if let Some(text) = undone {
                Before::Text(text)
            } else if let Some(Some(early)) = &early
                && Some(early) != now.as_ref()
                && Some(early) != file.written.as_ref()
            {
                Before::Text(early.clone())
            } else if existing
                .as_ref()
                .is_some_and(|there| !there.contains(&key(&file.path)))
                || early == Some(None)
            {
                Before::Absent
            } else {
                match known(&file.path).map(|text| lf(&text)) {
                    Some(text) if Some(&text) != now.as_ref() => Before::Text(text),
                    _ => Before::Unknown,
                }
            };
            // What the agent wrote, so that a later change of the user's counts as the user's
            let after = match (file.written, &now) {
                (Some(written), Some(_)) => Some(written),
                _ => now,
            };
            let nothing = match (&before, &after) {
                (Before::Absent, None) => true,
                (Before::Text(before), Some(after)) => before == after,
                _ => false,
            };
            if !nothing {
                stored.push(Stored {
                    path: file.path,
                    before,
                    after,
                });
            }
        }
        (self.label, stored)
    }
}

/// Splits keeping the endings, so that putting the parts together gives the text again.
fn parts(text: &str) -> Vec<&str> {
    text.split_inclusive('\n').collect()
}

fn overlaps(user: &GitHunk, start: usize, end: usize) -> bool {
    let user_end = user.old_start + user.old_count;
    if user.old_count == 0 || start == end {
        user.old_start <= end && start <= user_end
    } else {
        user.old_start < end && start < user_end
    }
}

/// What the file should hold with the turn's change (or only its hunk `hunk`) taken back:
/// `Ok(None)` to delete it. `before` and `after` are what the turn found and left, `current` what
/// is there now. An error says why nothing may be written.
pub fn undo_text(
    before: &Before,
    after: Option<&str>,
    current: Option<&str>,
    hunk: Option<usize>,
) -> Result<Option<String>, &'static str> {
    const CHANGED: &str = "the same lines were changed since";
    let before = match before {
        Before::Unknown => return Err("what it replaced wasn't recorded"),
        Before::Absent => None,
        Before::Text(text) => Some(text.as_str()),
    };
    let (Some(before), Some(after), Some(current)) = (before, after, current) else {
        // A file made or deleted as a whole is put back only when nothing happened to it since
        return if current == after {
            Ok(before.map(str::to_owned))
        } else {
            Err(CHANGED)
        };
    };
    if hunk.is_none() && current == after {
        return Ok(Some(before.to_owned()));
    }
    let (old, new, now) = (parts(before), parts(after), parts(current));
    let agent = line_diff::diff(&old, &new);
    let user = line_diff::diff(&new, &now);
    let mut wanted: Vec<&GitHunk> = match hunk {
        Some(at) => vec![agent.get(at).ok_or("that change is gone")?],
        None => agent.iter().collect(),
    };
    // from the bottom up, so the places above stay where they are
    wanted.sort_by(|a, b| b.new_start.cmp(&a.new_start));
    let mut out = now.clone();
    for change in wanted {
        let (start, end) = (change.new_start, change.new_start + change.new_count);
        if user.iter().any(|u| overlaps(u, start, end)) {
            return Err(CHANGED);
        }
        let moved: isize = user
            .iter()
            .filter(|u| u.old_start + u.old_count <= start)
            .map(|u| u.new_count as isize - u.old_count as isize)
            .sum();
        let from = start.checked_add_signed(moved).ok_or(CHANGED)?;
        let to = from + change.new_count;
        if to > out.len() {
            return Err(CHANGED);
        }
        out.splice(
            from..to,
            old[change.old_start..change.old_start + change.old_count]
                .iter()
                .copied(),
        );
    }
    Ok(Some(out.concat()))
}

fn summarize(stored: &Stored) -> FileSummary {
    let hunks = match (&stored.before, &stored.after) {
        (Before::Text(before), Some(after)) => line_diff::diff(&parts(before), &parts(after))
            .into_iter()
            .take(MOST_HUNKS)
            .map(|h| HunkSummary {
                line: h.new_start + 1,
                added: h.new_count,
                removed: h.old_count,
            })
            .collect(),
        _ => Vec::new(),
    };
    FileSummary {
        path: stored.path.clone(),
        name: stored.path.file_name().map_or_else(
            || stored.path.to_string_lossy().into_owned(),
            |name| name.to_string_lossy().into_owned(),
        ),
        created: stored.before == Before::Absent,
        deleted: stored.after.is_none(),
        undoable: stored.before != Before::Unknown,
        hunks,
    }
}

/// The kept turns of all chats, under one folder.
#[derive(Debug, Clone)]
pub struct UndoStore {
    root: PathBuf,
}

impl UndoStore {
    #[must_use]
    pub fn new(data_dir: &Path) -> Self {
        Self {
            root: data_dir.join("agent-undo"),
        }
    }

    fn chat_dir(&self, chat: u64) -> PathBuf {
        self.root.join(chat.to_string())
    }

    /// The numbers of the kept turns of a chat, oldest first.
    fn turns(&self, chat: u64) -> Vec<u32> {
        let mut turns: Vec<u32> = fs::read_dir(self.chat_dir(chat))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| entry.file_name().to_str()?.parse().ok())
            .collect();
        turns.sort_unstable();
        turns
    }

    fn index(&self, chat: u64, turn: u32) -> Option<Value> {
        let text = fs::read_to_string(self.chat_dir(chat).join(turn.to_string()).join("turn.json"));
        serde_json::from_str(&text.ok()?).ok()
    }

    fn write(&self, chat: u64, turn: u32, label: &str, files: &[Stored]) -> std::io::Result<()> {
        let folder = self.chat_dir(chat).join(turn.to_string());
        fs::create_dir_all(&folder)?;
        let mut entries = Vec::with_capacity(files.len());
        for (at, file) in files.iter().enumerate() {
            let before = match &file.before {
                Before::Absent => "absent",
                Before::Unknown => "unknown",
                Before::Text(text) => {
                    fs::write(folder.join(format!("{at}.before")), text)?;
                    "text"
                }
            };
            if let Some(after) = &file.after {
                fs::write(folder.join(format!("{at}.after")), after)?;
            }
            entries.push(json!({
                "path": file.path.to_string_lossy(),
                "before": before,
                "after": file.after.is_some(),
                "done": false,
            }));
        }
        fs::write(
            folder.join("turn.json"),
            json!({ "label": label, "files": entries }).to_string(),
        )
    }

    /// Keeps a finished turn. `None` when it changed nothing.
    pub fn finish(
        &self,
        chat: u64,
        turn: ActiveTurn,
        known: impl Fn(&Path) -> Option<String>,
    ) -> std::io::Result<Option<u32>> {
        let (label, files) = turn.settle(known);
        if files.is_empty() {
            return Ok(None);
        }
        let number = self.turns(chat).last().map_or(1, |last| last + 1);
        self.write(chat, number, &label, &files)?;
        self.prune(chat);
        Ok(Some(number))
    }

    fn prune(&self, chat: u64) {
        let turns = self.turns(chat);
        let size = |turn: u32| -> u64 {
            fs::read_dir(self.chat_dir(chat).join(turn.to_string()))
                .into_iter()
                .flatten()
                .flatten()
                .filter_map(|entry| entry.metadata().ok())
                .map(|meta| meta.len())
                .sum()
        };
        let mut total = 0;
        // newest first: everything from the first turn that no longer fits is let go
        for &turn in turns.iter().rev() {
            total += size(turn);
            if total > MOST_BYTES_PER_CHAT {
                let _ = fs::remove_dir_all(self.chat_dir(chat).join(turn.to_string()));
            }
        }
    }

    /// The kept state of file `file` of a turn, unless it was taken back already.
    #[must_use]
    pub fn load(&self, chat: u64, turn: u32, file: usize) -> Option<Stored> {
        let index = self.index(chat, turn)?;
        let entry = index.get("files")?.get(file)?;
        if entry.get("done")?.as_bool()? {
            return None;
        }
        let folder = self.chat_dir(chat).join(turn.to_string());
        let before = match entry.get("before")?.as_str()? {
            "absent" => Before::Absent,
            "text" => Before::Text(fs::read_to_string(folder.join(format!("{file}.before"))).ok()?),
            _ => Before::Unknown,
        };
        let after = if entry.get("after")?.as_bool()? {
            Some(fs::read_to_string(folder.join(format!("{file}.after"))).ok()?)
        } else {
            None
        };
        Some(Stored {
            path: PathBuf::from(entry.get("path")?.as_str()?),
            before,
            after,
        })
    }

    /// The places of the files of a turn that can still be listed.
    #[must_use]
    pub fn files(&self, chat: u64, turn: u32) -> Vec<usize> {
        let count = self
            .index(chat, turn)
            .and_then(|index| Some(index.get("files")?.as_array()?.len()))
            .unwrap_or(0);
        (0..count)
            .filter(|&file| self.load(chat, turn, file).is_some())
            .collect()
    }

    /// A file of a turn was taken back: `after` is its new kept state when only a hunk was,
    /// `None` when all of it was.
    pub fn taken_back(&self, chat: u64, turn: u32, file: usize, after: Option<&str>) {
        let folder = self.chat_dir(chat).join(turn.to_string());
        if let Some(after) = after {
            let _ = fs::write(folder.join(format!("{file}.after")), after);
            return;
        }
        let Some(mut index) = self.index(chat, turn) else {
            return;
        };
        if let Some(entry) = index.get_mut("files").and_then(|files| files.get_mut(file)) {
            entry["done"] = json!(true);
        }
        let _ = fs::write(folder.join("turn.json"), index.to_string());
    }

    /// What can still be taken back of a chat, newest turn first. The place of a file in its turn
    /// is [`UndoStore::files`] at the same position.
    #[must_use]
    pub fn summaries(&self, chat: u64) -> Vec<TurnSummary> {
        self.turns(chat)
            .into_iter()
            .rev()
            .filter_map(|number| {
                let label = self.index(chat, number)?.get("label")?.as_str()?.to_owned();
                let files: Vec<FileSummary> = self
                    .files(chat, number)
                    .into_iter()
                    .filter_map(|file| self.load(chat, number, file))
                    .map(|stored| summarize(&stored))
                    .collect();
                (!files.is_empty()).then_some(TurnSummary {
                    number,
                    label,
                    files,
                })
            })
            .collect()
    }

    /// Lets go of everything kept for a chat that was closed or cleared.
    pub fn forget(&self, chat: u64) {
        let folder = self.chat_dir(chat);
        if folder.is_dir() {
            let _ = fs::remove_dir_all(folder);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(value: &str) -> Before {
        Before::Text(value.to_owned())
    }

    #[test]
    fn later_edits_elsewhere_are_kept() {
        let before = text("a\nb\nc\nd\ne\n");
        let after = "a\nB\nc\nd\ne\n";
        let current = "a\nB\nc\nd\nE\n";
        assert_eq!(
            undo_text(&before, Some(after), Some(current), None),
            Ok(Some("a\nb\nc\nd\nE\n".to_owned()))
        );
    }

    #[test]
    fn a_line_the_user_changed_again_is_never_written_over() {
        let before = text("a\nb\n");
        assert!(undo_text(&before, Some("a\nB\n"), Some("a\nmine\n"), None).is_err());
        assert!(undo_text(&Before::Absent, Some("new\n"), Some("new, mine\n"), None).is_err());
        assert!(undo_text(&Before::Unknown, Some("x"), Some("x"), None).is_err());
    }

    #[test]
    fn one_hunk_of_two_is_taken_back() {
        let before = text("a\nb\nc\nd\ne\n");
        let after = "A\nb\nc\nd\nE\n";
        assert_eq!(
            undo_text(&before, Some(after), Some(after), Some(1)),
            Ok(Some("A\nb\nc\nd\ne\n".to_owned()))
        );
    }

    #[test]
    fn whole_files_are_made_and_deleted() {
        assert_eq!(
            undo_text(&Before::Absent, Some("x\n"), Some("x\n"), None),
            Ok(None)
        );
        assert_eq!(
            undo_text(&text("x\n"), None, None, None),
            Ok(Some("x\n".to_owned()))
        );
    }
}
