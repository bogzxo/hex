//! A folder for temporary files for each chat. The programs of the agents and all that they start find it in `TEMP`, `TMP` and
//! `TMPDIR`, so that nothing they leave there lies between the files of others.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use tempfile::TempDir;

use crate::app::HexApp;

/// How long a folder stays that a Hex left behind which didn't end in order.
const LEFT_BEHIND: Duration = Duration::from_secs(7 * 24 * 60 * 60);
const BEGINS_WITH: &str = "chat-";

/// Makes a folder in `all`, and takes away what is left there from long ago.
fn new_folder(all: &Path, now: SystemTime) -> std::io::Result<TempDir> {
    std::fs::create_dir_all(all)?;
    let is_old = |entry: &std::fs::DirEntry| {
        let changed = entry.metadata().and_then(|about| about.modified()).ok();
        entry.file_name().to_string_lossy().starts_with(BEGINS_WITH) && changed.and_then(|changed| now.duration_since(changed).ok()).is_some_and(|age| age > LEFT_BEHIND)
    };
    let old: Vec<PathBuf> = std::fs::read_dir(all)?.filter_map(Result::ok).filter(is_old).map(|entry| entry.path()).collect();
    if !old.is_empty() {
        std::thread::spawn(move || old.iter().for_each(|folder| drop(std::fs::remove_dir_all(folder))));
    }
    tempfile::Builder::new().prefix(BEGINS_WITH).tempdir_in(all)
}

impl HexApp {
    /// The folder for the temporary files of a chat. It is there until the chat is deleted or Hex ends. In the folder of the whole
    /// computer it would stand in Git Bash as a part of `/tmp`, where agents aren't to write.
    pub(super) fn agentic_temp_of(&mut self, chat: u64) -> Option<PathBuf> {
        if !self.agentic_state.temps.contains_key(&chat) {
            let all = crate::app::session::rust_hex_data_dir()?.join("agents").join("temp");
            self.agentic_state.temps.insert(chat, new_folder(&all, SystemTime::now()).ok()?);
        }
        self.agentic_state.temps.get(&chat).map(|folder| folder.path().to_path_buf())
    }

    /// Takes the folders of chats away that are gone for good. There can be a lot in them, so the window doesn't wait for it.
    pub(super) fn agentic_forget_temps(&mut self, chats: impl IntoIterator<Item = u64>) {
        let gone: Vec<TempDir> = chats.into_iter().filter_map(|chat| self.agentic_state.temps.remove(&chat)).collect();
        if !gone.is_empty() {
            std::thread::spawn(move || drop(gone));
        }
    }

    /// At the end of Hex.
    pub(super) fn agentic_forget_all_temps(&mut self) {
        let gone: Vec<TempDir> = self.agentic_state.temps.drain().map(|(_, folder)| folder).collect();
        if !gone.is_empty() {
            self.farewell.run("hex-temp-folders", move || drop(gone));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_goes_with_its_chat_and_old_ones_are_taken_away() {
        let all = tempfile::tempdir().expect("a folder");
        let (first, other) = (all.path().join("chat-old"), all.path().join("mine"));
        [&first, &other].into_iter().for_each(|folder| std::fs::create_dir(folder).expect("made"));
        let second = new_folder(all.path(), SystemTime::now()).expect("a folder");
        assert!(first.is_dir() && second.path().is_dir(), "it may belong to another window of Hex");
        let third = new_folder(all.path(), SystemTime::now() + 2 * LEFT_BEHIND).expect("a folder");
        for _ in 0..500 {
            if !first.exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!first.exists() && other.is_dir() && third.path().is_dir());
    }
}
