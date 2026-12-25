//! What an ordinary repository has in its git folder.
//!
//! Git goes by more than the settings. An old form of a remote or a file that leads to another git folder counts just
//! as much. So the names are compared with a list as well, and what isn't on it is shown with the unknown settings.
//! The settings and the hooks themselves aren't looked at here.

use std::fs;
use std::path::{Path, PathBuf};

use super::harmless::leads_elsewhere;

/// Something in a git folder that Hex doesn't know as harmless.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Part {
    pub shown: String,
    /// What a yes holds for.
    pub raw: Vec<u8>,
    /// Whether it only counts in one linked work tree.
    pub is_of_tree: bool,
}

impl Part {
    pub fn new(shown: String, raw: &[u8]) -> Self {
        // What is shown says where it stands, so the same text in another place is something else.
        let raw = [shown.as_bytes(), b"\0", raw].concat();
        Self { shown, raw, is_of_tree: false }
    }
}

/// Files that git writes, and below them those that a widely used program keeps there and git doesn't read. One of those
/// only belongs here by its exact name and with the program beside it.
const FILES: &[&str] = &[
    "config",
    "config.worktree",
    "description",
    "index",
    "packed-refs",
    "packed-refs.new",
    "shallow",
    "gc.log",
    "gc.pid",
    "add_edit.patch",
    "addp-hunk-edit.diff",
    "fsmonitor--daemon.ipc",
    "gitk.cache",
    // Vim, while somebody writes a message
    ".commit_editmsg.swp",
    ".merge_msg.swp",
    ".tag_editmsg.swp",
    // Sourcetree
    "sourcetreeconfig",
    // git-machete
    "machete",
    // The Finder of macOS
    ".ds_store",
    // The Explorer of Windows
    "desktop.ini",
    "thumbs.db",
];
const FOLDERS: &[&str] = &[
    "refs",
    "objects",
    "info",
    "hooks",
    "logs",
    "reftable",
    "rr-cache",
    "worktrees",
    "modules",
    "rebase-merge",
    "rebase-apply",
    "sequencer",
    "notes_merge_worktree",
    "lost-found",
    "fsmonitor--daemon",
    // git svn
    "svn",
    // Git LFS
    "lfs",
    // git-annex
    "annex",
    // git-filter-repo
    "filter-repo",
    // GitKraken and GitLens
    "gk",
    // T3 Code
    "t3-checkpoint-indexes",
];
/// An index for one command, that of a commit of a few files and the shared part of a split one.
const INDEXES: &[&str] = &["index.", "next-index-", "sharedindex."];
/// What is left of a file that was being written or put aside.
const ENDS: &[&str] = &[".lock", ".bak", ".orig", ".old", "~"];
/// Only the folder of a linked work tree has these, and git goes on where they say.
const OF_A_TREE: &[&str] = &["commondir", "gitdir"];
/// Git still takes the address of a remote from there if the config has none.
const OLD_REMOTES: &[&str] = &["remotes", "branches"];
/// Where git reads what it finds without a name in any list.
const LOOKED_INTO: &[&str] = &["info", "objects", "objects/info", "objects/pack", "worktrees"];
/// The same with every folder below.
const LOOKED_THROUGH: &[&str] = &["refs", "logs"];
const MOST_LOOKED_THROUGH: usize = 20_000;
/// What git reads and an ordinary repository can have. By itself it starts nothing, but it can decide where a program
/// that somebody has said yes to is used, so the yes holds for its content too.
const READ_BY_GIT: &[&str] = &["info/attributes", "info/grafts", "objects/info/alternates"];
const DEEPEST: usize = 16;

/// What a git folder has beside the ordinary.
#[derive(Debug, Default)]
pub(super) struct Layout {
    pub parts: Vec<Part>,
    /// The addresses of remotes in the old form.
    pub addresses: Vec<String>,
}

impl Layout {
    /// Reads the names in `folder`. An error if something in it leads to another computer or can't be read.
    pub fn of(folder: &Path, is_of_tree: bool) -> Result<Self, String> {
        let mut layout = Self::default();
        for entry in entries_in(folder)? {
            let name = entry.name.as_str();
            let small = name.to_lowercase();
            let to = entry.leads_to(folder)?;
            if to.is_some() && OLD_REMOTES.iter().chain(OF_A_TREE).any(|special| *special == small) {
                return Err(not_followed(&entry.path));
            }
            if let Some(to) = to {
                layout.parts.push(Part::new(format!("{name} leads to {to}"), b""));
            } else if OLD_REMOTES.contains(&small.as_str()) {
                layout.old_remotes(&entry.path, name, 0)?;
            } else if OF_A_TREE.contains(&small.as_str()) {
                if !is_of_tree {
                    let bytes = read(&entry.path)?;
                    layout.parts.push(Part::new(format!("{name} = {}", first_line(&bytes)), &bytes));
                }
            } else if !is_ordinary(name, &small, entry.is_folder) && !(is_of_tree && small == "locked") {
                layout.parts.push(Part::new(name.to_owned(), b""));
            }
        }
        let mut open: Vec<(String, bool)> = LOOKED_INTO.iter().map(|inner| ((*inner).to_owned(), false)).collect();
        open.extend(LOOKED_THROUGH.iter().map(|inner| ((*inner).to_owned(), true)));
        let mut looked_at = 0;
        while let Some((inner, goes_on)) = open.pop() {
            looked_at += 1;
            if looked_at > MOST_LOOKED_THROUGH {
                layout.parts.push(Part::new("refs has too many folders to look at".to_owned(), b""));
                break;
            }
            for entry in entries_in(&folder.join(&inner))? {
                let name = format!("{inner}/{}", entry.name);
                if let Some(to) = entry.leads_to(folder)? {
                    layout.parts.push(Part::new(format!("{name} leads to {to}"), b""));
                } else if goes_on && entry.is_folder {
                    open.push((name, true));
                }
            }
        }
        // The question about the hooks shows what stands in them, wherever that is on this computer.
        for entry in entries_in(&folder.join("hooks"))? {
            entry.leads_to(folder)?;
        }
        layout.parts.sort_by(|one, other| one.raw.cmp(&other.raw));
        Ok(layout)
    }

    fn old_remotes(&mut self, folder: &Path, name: &str, depth: usize) -> Result<(), String> {
        if depth > DEEPEST {
            return Err(format!("{} goes too deep.", folder.display()));
        }
        for entry in entries_in(folder)? {
            let name = format!("{name}/{}", entry.name);
            if entry.is_link {
                return Err(not_followed(&entry.path));
            }
            if entry.is_folder {
                self.old_remotes(&entry.path, &name, depth + 1)?;
            } else {
                let bytes = read(&entry.path)?;
                self.addresses.extend(addresses(&String::from_utf8_lossy(&bytes)));
                self.parts.push(Part::new(format!("{name} = {}", first_line(&bytes)), &bytes));
            }
        }
        Ok(())
    }
}

/// The ordinary files in a shared git folder that count for a yes, each with what is in it.
pub(super) fn read_by_git(common: &Path) -> Result<Vec<(&'static str, Vec<u8>)>, String> {
    let mut files = Vec::new();
    for name in READ_BY_GIT {
        match fs::read(common.join(name)) {
            Ok(bytes) => files.push((*name, bytes)),
            Err(error) if is_missing(&error) => {}
            Err(error) => return Err(format!("{}: {error}", common.join(name).display())),
        }
    }
    Ok(files)
}

fn not_followed(link: &Path) -> String {
    format!("{} is a link, which Hex doesn't follow.", link.display())
}

/// Every address that a remote in an old form could mean. In `remotes` each has `URL:` in front, in `branches` the
/// first line is one, with the branch behind a `#`.
fn addresses(text: &str) -> Vec<String> {
    let with_name = text.lines().filter_map(|line| line.strip_prefix("URL:"));
    let first = text.lines().next().and_then(|line| line.split('#').next());
    with_name.chain(first).map(|address| address.trim().to_owned()).filter(|address| !address.is_empty()).collect()
}

fn is_ordinary(name: &str, small: &str, is_folder: bool) -> bool {
    if is_folder {
        return FOLDERS.contains(&small);
    }
    let whole = ENDS.iter().find_map(|end| small.strip_suffix(end)).unwrap_or(small);
    // `ORIG_HEAD` and `MERGE_MSG`, which are commits and texts.
    let is_state = |name: &str| !name.is_empty() && name.bytes().all(|byte| byte.is_ascii_uppercase() || byte == b'_');
    let is_known = FILES.contains(&whole) || INDEXES.iter().any(|start| whole.starts_with(start));
    let is_new_shallow = whole.strip_prefix("shallow_").is_some_and(|rest| rest.len() == 6);
    is_known || is_new_shallow || !OF_A_TREE.contains(&whole) && name.get(..whole.len()).is_some_and(is_state)
}

struct Entry {
    path: PathBuf,
    name: String,
    is_folder: bool,
    is_link: bool,
}

impl Entry {
    /// Where a link goes. An error if that is another computer, which nobody should ask by mistake.
    fn leads_to(&self, from: &Path) -> Result<Option<String>, String> {
        if !self.is_link {
            return Ok(None);
        }
        if is_link_elsewhere(from, &self.path) {
            return Err(format!("{} leads to another computer.", self.path.display()));
        }
        let to = fs::read_link(&self.path).map_err(|error| format!("{}: {error}", self.path.display()))?;
        Ok(Some(to.display().to_string()))
    }
}

/// What is in a folder, which is nothing if it isn't there.
fn entries_in(folder: &Path) -> Result<Vec<Entry>, String> {
    let told = |error: std::io::Error| format!("{}: {error}", folder.display());
    let entries = match fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) if is_missing(&error) => return Ok(Vec::new()),
        Err(error) => return Err(told(error)),
    };
    let entry = |entry: std::io::Result<fs::DirEntry>| -> Result<Entry, String> {
        let entry = entry.map_err(told)?;
        let kind = entry.file_type().map_err(told)?;
        let name = entry.file_name().to_string_lossy().into_owned();
        Ok(Entry { path: entry.path(), name, is_folder: kind.is_dir(), is_link: kind.is_symlink() })
    };
    entries.map(entry).collect()
}

/// The folders in a folder. An error if there is a link, or a file that git follows like one.
pub(super) fn folders_in(folder: &Path) -> Result<Vec<PathBuf>, String> {
    let entries = entries_in(folder)?;
    if let Some(link) = entries.iter().find(|entry| entry.is_link) {
        return Err(not_followed(&link.path));
    }
    for file in entries.iter().filter(|entry| !entry.is_folder) {
        if read(&file.path)?.starts_with(b"gitdir:") {
            return Err(not_followed(&file.path));
        }
    }
    Ok(entries.into_iter().filter(|entry| entry.is_folder).map(|entry| entry.path).collect())
}

/// Whether `path` is a link to another computer, without going there.
pub(super) fn is_link_elsewhere(from: &Path, path: &Path) -> bool {
    let to = fs::read_link(path).ok().map(|to| path.parent().unwrap_or(path).join(to));
    to.is_some_and(|to| leads_elsewhere(from, &to))
}

pub(super) fn is_missing(error: &std::io::Error) -> bool {
    matches!(error.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory)
}

fn read(file: &Path) -> Result<Vec<u8>, String> {
    fs::read(file).map_err(|error| format!("{}: {error}", file.display()))
}

fn first_line(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).lines().next().unwrap_or_default().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_git_leaves_behind_is_ordinary_and_the_rest_isnt() {
        let is_file = |name: &str| is_ordinary(name, &name.to_lowercase(), false);
        for name in [
            "HEAD",
            "ORIG_HEAD",
            "MERGE_MSG",
            "BISECT_ANCESTORS_OK",
            "HEAD.lock",
            "ADD_EDIT.patch",
            "index",
            "index.lock",
            "index.stash.1234",
            "sharedindex.0123456789",
            "config.lock",
            "config.bak",
            "packed-refs",
            "packed-refs.new",
            "shallow",
            "shallow_a1B2c3",
            "next-index-1234.lock",
            ".COMMIT_EDITMSG.swp",
        ] {
            assert!(is_file(name), "{name}");
        }
        for name in ["commondir", "gitdir", "COMMONDIR", "commondir.bak", "somethingnew", "Head", "refs", "config.d", "shallow_x", ".commondir.swp", ""] {
            assert!(!is_file(name), "{name}");
        }
        let is_folder = |name: &str| is_ordinary(name, name, true);
        assert!(is_folder("modules") && is_folder("lfs") && is_folder("lost-found") && is_folder("gk") && is_folder("t3-checkpoint-indexes"));
        assert!(!is_folder("plugins") && !is_folder("gk2") && !is_file("t3-checkpoint-index-1"));
    }

    #[test]
    fn both_old_forms_of_a_remote_name_their_address() {
        assert_eq!(addresses("URL: ../a\nPull: main\nURL:../b\n"), ["../a", "../b", "URL: ../a"]);
        assert_eq!(addresses("../a#main\n"), ["../a"]);
    }
}
