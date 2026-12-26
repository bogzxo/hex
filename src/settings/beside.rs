//! What several windows of Hex have in common beside the settings. The session, which are the open tabs and the
//! folder, belongs to the window that was there first. The lists of recent files and folders belong to all of them.

use super::session::{RecentFiles, SessionError};
use horizon_ui::settings::SettingsStorage;
use std::fs::{File, TryLockError};
use std::path::{Path, PathBuf};

/// Whether this window writes the session. The one that does has a lock on a file in the settings folder, and the
/// system takes a lock back however a program ends. A window beside it keeps its tabs to itself until that one is gone,
/// or what was open would come back as whichever of them wrote last.
#[derive(Debug, Default)]
pub struct Claim {
    lock: Option<File>,
    beside: bool,
}

impl Claim {
    /// Takes the session if no other window has it.
    pub fn ask(&mut self, at: &Path) {
        if self.lock.is_some() {
            return;
        }
        // Where no file can be locked there is no way to tell, and a session written twice is better than none.
        let file = File::options().create(true).truncate(false).write(true).open(at).ok();
        self.beside = file.as_ref().is_some_and(|file| matches!(file.try_lock(), Err(TryLockError::WouldBlock)));
        self.lock = file.filter(|_| !self.beside);
    }

    /// Whether the session belongs to another window.
    pub fn is_beside(&self) -> bool {
        self.beside
    }

    /// Lets the next window have it.
    pub fn give_back(&mut self) {
        self.lock = None;
    }
}

/// A list of recent files or folders that every window adds to.
#[derive(Debug, Default)]
pub struct Recents {
    list: RecentFiles,
    /// What the file held when it was last read or written here. If it holds something else by now, another window
    /// wrote it.
    known: Option<String>,
    /// What was opened (`true`) or is to be forgotten since then, the newest last.
    changes: Vec<(PathBuf, bool)>,
    /// The list was cleared, so what other windows have opened goes as well.
    cleared: bool,
}

impl Recents {
    pub fn list(&self) -> &RecentFiles {
        &self.list
    }

    /// Reads the file. Whether there is one.
    pub fn read(&mut self, storage: &dyn SettingsStorage, path: &Path) -> Result<bool, SessionError> {
        *self = Self::default();
        if !storage.exists(path) {
            return Ok(false);
        }
        let text = storage.read(path)?;
        self.list = RecentFiles::from_text(&text);
        self.known = Some(text);
        Ok(true)
    }

    pub fn remember(&mut self, path: PathBuf) {
        self.list.remember(path.clone(), None);
        self.changes.push((path, true));
    }

    pub fn forget(&mut self, path: &Path) {
        self.list.forget(path);
        self.changes.push((path.to_path_buf(), false));
    }

    pub fn clear(&mut self) {
        self.list = RecentFiles::new();
        self.changes.clear();
        self.cleared = true;
    }

    /// Writes the list, with what other windows have added to the file meanwhile.
    pub fn save(&mut self, storage: &dyn SettingsStorage, path: &Path) -> Result<(), SessionError> {
        let there = if storage.exists(path) { storage.read(path).ok() } else { None };
        if !self.cleared
            && there != self.known
            && let Some(there) = &there
        {
            self.list = RecentFiles::from_text(there);
            for (path, opened) in &self.changes {
                if *opened {
                    self.list.remember(path.clone(), None);
                } else {
                    self.list.forget(path);
                }
            }
        }
        let text = self.list.to_text();
        if there.as_deref().unwrap_or_default() != text {
            storage.write(path, &text)?;
        }
        self.known = Some(text);
        self.changes.clear();
        self.cleared = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use horizon_ui::settings::DiskStorage;

    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("hex-beside-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).expect("a folder");
        folder
    }

    #[test]
    fn the_session_belongs_to_one_window_and_to_the_next_when_that_is_gone() {
        let folder = folder("claim");
        let at = folder.join("session.lock");
        let (mut first, mut second) = (Claim::default(), Claim::default());
        first.ask(&at);
        second.ask(&at);
        assert_eq!((first.is_beside(), second.is_beside()), (false, true));
        // Asked again it stays with the first.
        first.ask(&at);
        second.ask(&at);
        assert_eq!((first.is_beside(), second.is_beside()), (false, true));
        drop(first);
        second.ask(&at);
        assert!(!second.is_beside());
        let mut third = Claim::default();
        third.ask(&at);
        assert!(third.is_beside());
        second.give_back();
        third.ask(&at);
        assert!(!third.is_beside());
        // Without a place for the file nobody is kept from writing.
        let mut nowhere = Claim::default();
        nowhere.ask(&folder.join("no").join("such").join("folder"));
        assert!(!nowhere.is_beside());
        drop(third);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn what_two_windows_open_is_in_the_list_of_both() {
        let folder = folder("recents");
        let at = folder.join("recent.txt");
        let paths = |list: &Recents| list.list().entries().iter().map(|path| path.display().to_string()).collect::<Vec<_>>();
        let (mut one, mut two) = (Recents::default(), Recents::default());
        assert!(!one.read(&DiskStorage, &at).expect("no file"));
        one.remember("a".into());
        one.save(&DiskStorage, &at).expect("saved");
        assert!(two.read(&DiskStorage, &at).expect("the file"));
        two.remember("b".into());
        two.save(&DiskStorage, &at).expect("saved");
        one.remember("c".into());
        one.save(&DiskStorage, &at).expect("saved");
        assert_eq!(paths(&one), ["c", "b", "a"]);
        // What was opened here again goes to the front, what is forgotten here goes, and the rest stays.
        two.remember("a".into());
        two.forget(Path::new("b"));
        two.save(&DiskStorage, &at).expect("saved");
        assert_eq!(paths(&two), ["a", "c"]);
        // A cleared list doesn't come back from the other window.
        one.clear();
        one.save(&DiskStorage, &at).expect("saved");
        assert!(paths(&one).is_empty());
        two.remember("d".into());
        two.save(&DiskStorage, &at).expect("saved");
        assert_eq!(paths(&two), ["d"]);
        let _ = std::fs::remove_dir_all(&folder);
    }
}
