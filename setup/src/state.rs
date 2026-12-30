//! What is installed in a folder, and which version the next start takes.
//!
//! ```text
//! HexRS.exe, bin/hex.exe, bin/hidl.exe   small starters that stay through all versions
//! versions/5.0.0/                        one whole version with its signed list
//! versions/5.0.1/                        the next one, beside the one that runs
//! setup/state                            which of them counts
//! setup/parts/                           downloads that aren't finished
//! ```
//!
//! A version counts only when `setup/state` names it, and that file is replaced in one go after everything else is on the disk. So whatever
//! happens before is a folder that nobody looks at, and the next installer finishes or deletes it.

use std::collections::BTreeMap;
use std::fs::{self, File, TryLockError};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::disk::{self, There};
use crate::fault::{Fault, Result};
use crate::list::{COMMAND, Entry, LIST, SIGNATURE, Signed, Trust};
use crate::names::{Digest, Name};

const STATE_MOST: u64 = 1 << 20;

/// What the user chose beside the modules.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    /// A shortcut in the Start menu.
    pub start_menu: bool,
    /// A shortcut on the desktop.
    pub desktop: bool,
    /// `hex` in a terminal starts HexRS.
    pub command: bool,
    /// HexRS opens `.hor` files.
    pub files: bool,
    /// HexRS is offered under "Open with" for images.
    pub images: bool,
    /// "Open in Hex" is in the menu of files and folders.
    pub explorer: bool,
    /// More endings for which it is offered under "Open with", taken over from an earlier Hex.
    pub endings: Vec<String>,
    /// Look for updates at every third start.
    pub look: bool,
    /// Load them in the background. Otherwise Hex only says that there is one.
    pub load: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self { start_menu: true, desktop: false, command: true, files: true, images: false, explorer: false, endings: Vec::new(), look: true, load: true }
    }
}

/// A folder in `versions`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Set {
    /// The version, which can be in two folders after a repair.
    pub version: String,
    /// The number of its list.
    pub serial: u64,
    /// The modules of which every file is there.
    pub modules: Vec<String>,
    /// Where its list came from, for what is loaded later.
    pub from: String,
    /// It takes the place of this damaged one, which isn't worth going back to.
    #[serde(default)]
    pub repairs: Option<Name>,
    /// It ran for a while at least once.
    #[serde(default)]
    pub good: bool,
}

/// The first starts of a new version.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trial {
    /// The folder.
    pub set: Name,
    /// How often it was started without telling that it runs.
    pub starts: u32,
}

/// HexRS went back by itself.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Returned {
    /// The version that didn't start.
    pub from: String,
    /// The version before it.
    pub to: String,
}

/// The content of `setup/state`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct State {
    /// The version that starts.
    pub current: Option<Name>,
    /// The one that the next start of HexRS switches to.
    pub next: Option<Name>,
    /// The one to go back to.
    pub before: Option<Name>,
    /// The one that isn't whole yet.
    pub building: Option<Name>,
    /// All folders in `versions` that are ours.
    pub sets: BTreeMap<Name, Set>,
    /// The modules that somebody chose. It is more than the current version has while they are loaded.
    pub wanted: Vec<String>,
    /// What else was chosen.
    pub options: Options,
    /// The highest number of a list that was seen, and its checksum.
    pub seen: Option<(u64, Digest)>,
    /// When the address was asked last for an update, in seconds since 1970.
    pub looked: Option<u64>,
    /// How often the user has started Hex since then. A state from before 5.1 doesn't have it.
    #[serde(default)]
    pub starts: u32,
    /// Versions that aren't offered.
    pub skipped: Vec<String>,
    /// The new version hasn't shown yet that it runs.
    pub trial: Option<Trial>,
    /// What HexRS should tell the user once.
    pub returned: Option<Returned>,
    /// The folders of an earlier Hex that goes when this one has shown that it runs.
    pub earlier: Vec<PathBuf>,
    /// It is being uninstalled.
    pub removing: bool,
}

impl State {
    /// The folders that somebody may start or go back to, the best one first.
    pub(crate) fn kept(&self) -> impl Iterator<Item = &Name> {
        [&self.current, &self.next, &self.before].into_iter().flatten()
    }

    /// The next version becomes the current one.
    pub(crate) fn switch(&mut self) {
        let Some(next) = self.next.take() else { return };
        let old = self.current.replace(next.clone());
        let about = self.sets.get(&next);
        if old.is_none() || about.is_none_or(|set| set.repairs != old) {
            self.before = old;
        }
        self.trial = about.is_some_and(|set| !set.good).then_some(Trial { set: next, starts: 0 });
    }

    fn write(&self) -> Vec<u8> {
        let body = serde_json::to_vec_pretty(self).expect("a state is plain data");
        [Digest::of(&body).to_string().as_bytes(), b"\n", &body].concat()
    }

    fn read(bytes: &[u8]) -> Option<Self> {
        let (sum, body) = bytes.split_at_checked(64)?;
        let body = body.strip_prefix(b"\n")?;
        if Digest::read(std::str::from_utf8(sum).ok()?)? != Digest::of(body) {
            return None;
        }
        serde_json::from_slice(body).ok()
    }
}

/// Lets nobody else in as long as it lives. The system opens it when the program ends, however it ends.
pub(crate) struct Lock(#[allow(dead_code)] File);

/// What a folder is to us.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// It isn't there or has nothing in it.
    Free,
    /// HexRS is in it.
    Ours,
    /// Something else is in it.
    Foreign,
}

/// The folder that HexRS is installed in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Home(PathBuf);

impl Home {
    /// Takes a path as it was typed.
    pub fn new(root: &Path) -> Result<Self> {
        std::path::absolute(root).map(Self).map_err(|error| Fault::File(root.into(), error))
    }

    /// The chosen folder.
    pub fn root(&self) -> &Path {
        &self.0
    }

    pub(crate) fn setup(&self) -> PathBuf {
        self.0.join("setup")
    }

    pub(crate) fn parts(&self) -> PathBuf {
        self.setup().join("parts")
    }

    pub(crate) fn versions(&self) -> PathBuf {
        self.0.join("versions")
    }

    fn state_file(&self) -> PathBuf {
        self.setup().join("state")
    }

    /// The folder of a version. It is an error if somebody has made it a link.
    pub(crate) fn set(&self, name: &Name) -> Result<PathBuf> {
        disk::inside(&self.versions(), name)
    }

    /// Whether HexRS is here, and whether it may be put here.
    pub fn kind(&self, trust: &Trust) -> Result<Kind> {
        let entries = |folder: &Path| -> Vec<PathBuf> { fs::read_dir(folder).into_iter().flatten().flatten().map(|entry| entry.path()).collect() };
        match fs::symlink_metadata(&self.0) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Kind::Free),
            Err(error) => return Err(disk::fault(&self.0, error)),
            Ok(_) if !self.0.is_dir() => return Err(Fault::BadFolder(self.0.clone(), "is a file, not a folder")),
            Ok(_) => {}
        }
        if self.load(trust).is_some() {
            return Ok(Kind::Ours);
        }
        // What an installer leaves that ended before it had written its first state, or after it had deleted its last.
        let ours = ["state", "state.new", "state.lock", "work.lock"];
        let empty = |path: &Path| {
            let inside = entries(path);
            match path.file_name().and_then(|name| name.to_str()) {
                Some("setup") if path.is_dir() => inside.iter().all(|path| match path.file_name().and_then(|name| name.to_str()) {
                    Some("parts") => path.is_dir() && entries(path).is_empty(),
                    Some(name) => ours.contains(&name) && path.is_file(),
                    None => false,
                }),
                Some("versions" | "bin") => path.is_dir() && inside.is_empty(),
                _ => false,
            }
        };
        let others: Vec<_> = entries(&self.0).into_iter().filter(|path| !empty(path)).collect();
        if others.is_empty() {
            return Ok(Kind::Free);
        }
        // Files of somebody's own beside those of an archive stay there, so they are no hindrance.
        let is_taken = |name: &str| ["setup", "versions", "bin", "HexRS", "HexRS-Setup"].contains(&name);
        let is_archive = !others.iter().filter_map(|path| path.file_name()?.to_str()).any(is_taken) && crate::earlier::archive_in(&self.0).is_some_and(|names| !names.iter().any(|name| is_taken(name)));
        Ok(if is_archive { Kind::Free } else { Kind::Foreign })
    }

    /// The state as it was written, or as the folders of the versions show it if that file is lost.
    pub(crate) fn load(&self, trust: &Trust) -> Option<State> {
        disk::read_small(&self.state_file(), STATE_MOST).ok().and_then(|bytes| State::read(&bytes)).or_else(|| self.recover(trust))
    }

    /// The state of an installation, or that there is none.
    pub fn state(&self, trust: &Trust) -> Result<State> {
        self.load(trust).ok_or_else(|| Fault::NotInstalled(self.0.clone()))
    }

    /// Finds the versions that have a signed list and all files of the modules that are always there.
    fn recover(&self, trust: &Trust) -> Option<State> {
        let mut state = State { options: Options { command: self.starter(COMMAND).is_file(), ..Options::default() }, ..State::default() };
        for entry in fs::read_dir(self.versions()).ok()?.flatten() {
            let Some(name) = entry.file_name().to_str().and_then(|name| Name::new(name).ok()) else { continue };
            let Ok(signed) = self.stored(&name, trust) else { continue };
            let list = signed.list();
            let whole = |id: &String| list.entries(std::slice::from_ref(id)).all(|entry| self.has(&name, entry));
            let modules: Vec<_> = list.modules.iter().map(|module| module.id.clone()).filter(whole).collect();
            if list.modules.iter().any(|module| module.always && !modules.contains(&module.id)) {
                continue;
            }
            let seen = (list.serial, Digest::of(signed.bytes()));
            state.seen = state.seen.max(Some(seen));
            state.sets.insert(name, Set { version: list.version.to_string(), serial: list.serial, modules, good: true, ..Set::default() });
        }
        let mut newest: Vec<_> = state.sets.iter().map(|(name, set)| (set.serial, name.clone())).collect();
        newest.sort();
        let current = newest.pop()?.1;
        state.wanted = state.sets[&current].modules.clone();
        state.before = newest.pop().map(|(_, name)| name);
        state.current = Some(current);
        Some(state)
    }

    /// A starter by its name in the list without the ending.
    pub(crate) fn starter(&self, name: &str) -> PathBuf {
        self.0.join(format!("{name}{}", std::env::consts::EXE_SUFFIX))
    }

    /// Whether a file of a version is there with its right size. Its checksum would take a second for all of them, too long for each start.
    pub(crate) fn has(&self, set: &Name, entry: &Entry) -> bool {
        self.set(set).and_then(|folder| disk::inside(&folder, &entry.kept())).is_ok_and(|path| fs::symlink_metadata(path).is_ok_and(|about| about.is_file() && about.len() == entry.size))
    }

    /// The list that a version was installed with. Its signature is checked again each time.
    pub(crate) fn stored(&self, set: &Name, trust: &Trust) -> Result<Signed> {
        let folder = self.set(set)?;
        let read = |name: &str| disk::read_small(&folder.join(name), 4 << 20).map_err(|_| Fault::NotWhole(format!("The list of {set}")));
        trust.open(read(LIST)?, read(SIGNATURE)?)
    }

    /// Whether every file of a version is there.
    pub(crate) fn whole(&self, state: &State, name: &Name, trust: &Trust) -> Option<Signed> {
        let set = state.sets.get(name)?;
        let signed = self.stored(name, trust).ok()?;
        let whole = signed.list().entries(&set.modules).all(|entry| self.has(name, entry));
        whole.then_some(signed)
    }

    /// The first file of these modules that isn't as the list says. This reads all of them.
    pub(crate) fn damaged(&self, name: &Name, signed: &Signed, modules: &[String]) -> Result<Vec<Name>> {
        let folder = self.set(name)?;
        let mut damaged = Vec::new();
        for entry in signed.list().entries(modules) {
            if disk::compare(&disk::inside(&folder, &entry.kept())?, entry.size, entry.sha256)? != There::Same {
                damaged.push(entry.name.clone());
            }
        }
        Ok(damaged)
    }

    /// Whether one of the programs of a version runs that a starter starts.
    pub(crate) fn runs(&self, name: &Name, signed: &Signed) -> bool {
        self.set(name).is_ok_and(|folder| signed.list().starts.values().collect::<std::collections::BTreeSet<_>>().into_iter().any(|program| disk::runs(&program.under(&folder))))
    }

    /// Whether Hex itself runs in a version. The window of this installer lies there too, and doesn't count.
    pub(crate) fn hex_runs(&self, name: &Name, signed: &Signed) -> bool {
        let hex = signed.list().starts.get("HexRS");
        self.set(name).is_ok_and(|folder| hex.is_some_and(|program| disk::runs(&program.under(&folder))))
    }

    /// Changes the state in one go. Nobody else changes it at the same time, and nobody ever reads half of it.
    pub(crate) fn change<T>(&self, trust: &Trust, act: impl FnOnce(&mut State) -> T) -> Result<(State, T)> {
        let _lock = self.lock("state.lock", Duration::from_secs(10))?;
        let mut state = self.load(trust).unwrap_or_default();
        let before = state.clone();
        let result = act(&mut state);
        if state != before || !self.state_file().is_file() {
            disk::replace_with(&self.state_file(), &state.write())?;
        }
        Ok((state, result))
    }

    /// For an installer, for as long as it works. It waits this long for another one.
    pub(crate) fn work(&self, patience: Duration) -> Result<Lock> {
        self.lock("work.lock", patience)
    }

    fn lock(&self, name: &str, most: Duration) -> Result<Lock> {
        let path = disk::inside(&self.setup(), &Name::new(name).expect("a good name"))?;
        let file = File::options().read(true).write(true).create(true).truncate(false).open(&path).map_err(|error| disk::fault(&path, error))?;
        let until = Instant::now() + most;
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(Lock(file)),
                Err(TryLockError::WouldBlock) if Instant::now() < until => std::thread::sleep(Duration::from_millis(20)),
                Err(TryLockError::WouldBlock) => return Err(Fault::OtherInstaller),
                Err(TryLockError::Error(error)) => return Err(disk::fault(&path, error)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(text: &str) -> Option<Name> {
        Some(Name::new(text).unwrap())
    }

    #[test]
    fn a_state_that_is_torn_or_changed_isn_t_read() {
        let state = State { current: name("5.0.0"), wanted: vec!["hidl".into()], ..State::default() };
        let bytes = state.write();
        assert_eq!(State::read(&bytes), Some(state));
        for cut in [0, 10, 64, 65, bytes.len() / 2, bytes.len() - 1] {
            assert_eq!(State::read(&bytes[..cut]), None, "{cut}");
        }
        for at in [0, 70, bytes.len() - 2] {
            let mut bytes = bytes.clone();
            bytes[at] ^= 1;
            assert_eq!(State::read(&bytes), None, "{at}");
        }
        assert_eq!(State::read(&vec![0; bytes.len()]), None);
    }

    #[test]
    fn a_switch_keeps_the_version_before_unless_it_was_repaired() {
        let mut state = State { current: name("5.0.1"), next: name("5.0.1-2"), before: name("5.0.0"), ..State::default() };
        state.sets.insert(name("5.0.1-2").unwrap(), Set { repairs: name("5.0.1"), ..Set::default() });
        state.sets.insert(name("5.0.2").unwrap(), Set::default());
        state.switch();
        assert_eq!((&state.current, &state.before, &state.next), (&name("5.0.1-2"), &name("5.0.0"), &None));
        state.next = name("5.0.2");
        state.switch();
        assert_eq!((&state.current, &state.before), (&name("5.0.2"), &name("5.0.1-2")));
        assert_eq!(state.trial, Some(Trial { set: name("5.0.2").unwrap(), starts: 0 }));
        state.switch();
        assert_eq!(state.current, name("5.0.2"));
    }
}
