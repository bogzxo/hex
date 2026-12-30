//! Uninstalling. Only files that a signed list names are deleted, one by one, and folders only when nothing is in them any more.

use std::fs;
use std::path::{Path, PathBuf};

use crate::disk::{self, There};
use crate::fault::{Fault, Result};
use crate::install::{Work, remove_empty_folders, remove_folders_of};
use crate::list::{Entry, LIST, SIGNATURE};
use crate::names::Name;
use crate::state::Kind;
use crate::system;

/// What is said to be there at the most, a list of thousands helps nobody.
const SHOWN: usize = 100;

/// What is still there after uninstalling.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Left {
    /// Files in the chosen folder that aren't ours, or that another program holds.
    pub files: Vec<PathBuf>,
    /// The folder with the settings, if it was kept.
    pub settings: Option<PathBuf>,
}

impl Work<'_> {
    /// Takes HexRS off this computer. It must not run, neither may the program that calls this lie in the folder. The settings go into the
    /// Recycle Bin only if that was asked for. If it was stopped in the middle, it goes on when it is called again.
    pub fn uninstall(self, recycle_settings: bool) -> Result<Left> {
        let root = self.home.root().to_path_buf();
        let state = self.home.load(self.trust).unwrap_or_default();
        for name in state.sets.keys() {
            if self.home.stored(name, self.trust).is_ok_and(|signed| self.home.runs(name, &signed)) {
                return Err(Fault::Running);
            }
        }
        self.home.change(self.trust, |state| state.removing = true)?;
        let settings = system::settings_folder(&root).filter(|folder| folder.is_dir());
        let mut left = Vec::new();
        // The starters are named by the lists, so they go before them. The version that was used last goes last, as it has the installer.
        let mut names: Vec<_> = state.sets.keys().cloned().collect();
        names.sort_by_key(|name| Some(name) == state.current.as_ref());
        for name in &names {
            if let Ok(signed) = self.home.stored(name, self.trust) {
                let tops: Vec<Entry> = signed.list().modules.iter().flat_map(|module| &module.files).filter(|entry| entry.top).cloned().collect();
                for entry in &tops {
                    if let Ok(path) = disk::inside(&root, &entry.name) {
                        // What it is called for a moment when it is put there.
                        let new = disk::beside(&path, "new");
                        if matches!(disk::compare(&new, entry.size, entry.sha256), Ok(There::Same)) {
                            self.discard(&new, entry, &mut left);
                        }
                        // One of another version of ours is there under the same name. Its own list has it.
                        if names.len() == 1 || matches!(disk::compare(&path, entry.size, entry.sha256), Ok(There::Same)) {
                            self.discard(&path, entry, &mut left);
                        }
                    }
                }
                remove_folders_of(&root, tops.iter().map(|entry| &entry.name));
            }
        }
        for name in &names {
            if self.remove_set(name, &mut left) {
                self.home.change(self.trust, |state| state.sets.remove(name))?;
            }
        }
        if !left.is_empty() {
            left.truncate(SHOWN);
            return Err(Fault::Held(left.swap_remove(0)));
        }
        if let Some(folder) = settings.as_ref().filter(|_| recycle_settings) {
            self.system.recycle(folder).map_err(|why| Fault::File(folder.clone(), std::io::Error::other(why)))?;
        }
        if let Err(why) = self.system.withdraw(&root) {
            self.talk.say(crate::source::Event::Note(&format!("A shortcut or registry entry couldn't be removed: {why}")));
        }
        if let Some(folder) = settings.as_ref().filter(|_| state.current.is_some()) {
            crate::settings::keep_choices(folder, &state.options);
        }
        self.clear();
        let mut files = Vec::new();
        list_files(&root, &mut files);
        Ok(Left { files, settings: settings.filter(|folder| folder.is_dir()) })
    }

    /// Leaves a folder as it was if nothing was installed in it after all. What was loaded already stays for the next try.
    pub fn leave(self) {
        let state = self.home.load(self.trust).unwrap_or_default();
        self.forget_downloads(false);
        let has_files = |name: &Name| self.home.stored(name, self.trust).is_ok_and(|signed| signed.list().modules.iter().flat_map(|module| &module.files).any(|entry| self.home.has(name, entry)));
        let loaded = fs::read_dir(self.home.parts()).is_ok_and(|mut parts| parts.next().is_some()) || state.sets.keys().any(has_files);
        if state.current.is_none() && !loaded && state.sets.keys().all(|name| self.remove_set(name, &mut Vec::new())) {
            self.clear();
        }
    }

    /// Deletes our own notes and the folders that are empty now.
    fn clear(self) {
        self.forget_downloads(true);
        let (home, setup) = (self.home.clone(), self.home.setup());
        disk::remove_empty(&home.parts());
        disk::remove_empty(&home.versions());
        disk::remove_empty(&home.root().join("bin"));
        let delete = |name: &str| {
            if let Ok(path) = disk::inside(&setup, &Name::new(name).expect("a good name")) {
                let _ = disk::remove(&path);
            }
        };
        // As long as we have the lock nobody else writes a state that would go with ours.
        ["state.new", "state"].into_iter().for_each(delete);
        // Windows deletes no file that is open.
        drop(self.lock);
        LOCKS.into_iter().for_each(delete);
        disk::remove_empty(&setup);
        disk::remove_empty(home.root());
    }

    /// Deletes one version, and says whether nothing of ours is left of it. What is held is named in `left`, and then its list stays too, so
    /// that the next try knows its files.
    pub(crate) fn remove_set(&self, name: &Name, left: &mut Vec<PathBuf>) -> bool {
        let Ok(folder) = self.home.set(name) else { return false };
        if fs::symlink_metadata(&folder).is_err() {
            return true;
        }
        let (list, signature) = (folder.join(LIST), folder.join(SIGNATURE));
        let before = left.len();
        match self.home.stored(name, self.trust) {
            Ok(signed) => {
                let entries = || signed.list().modules.iter().flat_map(|module| &module.files);
                for entry in entries() {
                    // Through a link it would be somebody else's file.
                    if let Ok(path) = disk::inside(&folder, &entry.kept()) {
                        self.discard(&path, entry, left);
                    }
                }
                if left.len() > before {
                    return false;
                }
                remove_empty_folders(&folder, entries());
            }
            // Without its list nobody knows what is ours. Only a folder that never had more than the list can go.
            Err(_) => {
                let only_the_list = |path: PathBuf| [LIST, SIGNATURE].iter().any(|name| path == folder.join(name) || path == folder.join(format!("{name}.new")));
                if !fs::read_dir(&folder).is_ok_and(|mut inside| inside.all(|entry| entry.is_ok_and(|entry| only_the_list(entry.path())))) {
                    return false;
                }
            }
        }
        for path in [disk::beside(&list, "new"), disk::beside(&signature, "new"), list, signature] {
            if disk::remove(&path).is_err() {
                left.push(path);
            }
        }
        disk::remove_empty(&folder);
        left.len() == before
    }

    /// Deletes a file of the list. If somebody has changed it, it goes into the Recycle Bin instead.
    fn discard(&self, path: &Path, entry: &Entry, left: &mut Vec<PathBuf>) {
        let gone = match disk::compare(path, entry.size, entry.sha256) {
            Ok(There::Nothing) => true,
            Ok(There::Same) => disk::remove(path).is_ok(),
            Ok(There::Other) if path.is_dir() => true,
            Ok(There::Other) => self.system.recycle(path).is_ok(),
            Err(_) => false,
        };
        if !gone {
            left.push(path.to_path_buf());
        }
    }
}

fn list_files(folder: &Path, files: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        if files.len() < SHOWN {
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => list_files(&entry.path(), files),
                _ => files.push(entry.path()),
            }
        }
    }
}

/// The empty files that keep two installers apart, the last things that go.
const LOCKS: [&str; 2] = ["state.lock", "work.lock"];

/// Deletes these if nothing else is left of an installation, because uninstalling ended between them.
pub(crate) fn clear_locks(home: &crate::state::Home) {
    let is_lock = |path: &Path| {
        let named = path.file_name().is_some_and(|name| LOCKS.iter().any(|lock| name == *lock));
        named && fs::symlink_metadata(path).is_ok_and(|about| about.is_file() && about.len() == 0)
    };
    let inside: Vec<_> = disk::inside(home.root(), &Name::new("setup").expect("a good name")).and_then(|setup| fs::read_dir(&setup).map_err(|error| disk::fault(&setup, error))).into_iter().flatten().flatten().map(|entry| entry.path()).collect();
    if !inside.is_empty() && inside.iter().all(|path| is_lock(path)) {
        for path in inside {
            let _ = disk::remove(&path);
        }
        disk::remove_empty(&home.setup());
        disk::remove_empty(home.root());
    }
}

/// Whether there is anything to uninstall.
pub fn is_installed(home: &crate::state::Home, trust: &crate::list::Trust) -> bool {
    home.kind(trust).is_ok_and(|kind| kind == Kind::Ours)
}
