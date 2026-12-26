//! Files that more than one Hex writes, and that people edit while Hex runs: a save only puts in what this Hex changed.

use horizon_ui::settings::{SettingsReadError, SettingsSections, SettingsStorage};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

/// A mistake in a file that people write by hand, and where it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileMistake {
    pub file: PathBuf,
    pub message: String,
    /// From 1, or 0 when it is about the whole file.
    pub line: usize,
    pub column: usize,
}

impl FileMistake {
    pub(super) fn new(file: &Path, wrong: SettingsReadError) -> Self {
        Self { file: file.to_path_buf(), message: wrong.message, line: wrong.line, column: wrong.column }
    }

    /// What is wrong in the settings at `file`, if something is.
    pub fn in_settings(storage: &dyn SettingsStorage, file: &Path) -> Option<Self> {
        SettingsSections::try_read(storage, file).err().map(|wrong| Self::new(file, wrong))
    }

    /// `settings.hor`, or `.hex/settings.hor` for the one of a project.
    pub fn name(&self) -> String {
        let name = self.file.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let of_a_project = self.file.parent().is_some_and(|folder| folder.ends_with(super::model::WORKSPACE_FOLDER));
        if of_a_project { format!("{}/{name}", super::model::WORKSPACE_FOLDER) } else { name }
    }
}

impl std::fmt::Display for FileMistake {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let message = self.message.trim_end_matches('.');
        match self.line {
            0 => write!(f, "{} can't be read, {message}", self.name()),
            line => write!(f, "{} has a mistake in line {line}, {message}", self.name()),
        }
    }
}

/// Names and values as a file lists them.
pub type Entries<V> = Vec<(String, V)>;

/// What this Hex had in memory when it last read or wrote a file. Copies share it, because it is about the file and not about them.
#[derive(Debug)]
pub struct LastSynced<T>(Arc<Mutex<Option<(PathBuf, T)>>>);

impl<T> Clone for LastSynced<T> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<T> Default for LastSynced<T> {
    fn default() -> Self {
        Self(Arc::default())
    }
}

impl<T: Clone> LastSynced<T> {
    pub fn set(&self, path: &Path, now: T) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some((path.to_path_buf(), now));
    }

    /// What was in common with whichever file it was.
    pub fn last(&self) -> Option<T> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).as_ref().map(|(_, then)| then.clone())
    }

    /// `None` when the last file was another one, or none.
    pub fn of(&self, path: &Path) -> Option<T> {
        let last = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        last.as_ref().filter(|(of, _)| of == path).map(|(_, then)| then.clone())
    }
}

/// `ours` for everything that differs from `then`, what this Hex last had in common with the file, and the file as it is `now` for
/// all the rest.
pub fn merged<V: Clone + PartialEq>(ours: &[(String, V)], then: &[(String, V)], now: &[(String, V)]) -> Entries<V> {
    fn find<'a, V>(list: &'a [(String, V)], name: &str) -> Option<&'a V> {
        list.iter().find(|(key, _)| key == name).map(|(_, value)| value)
    }
    let kept = ours.iter().filter_map(|(name, value)| {
        let value = if find(then, name) == Some(value) { find(now, name)? } else { value };
        Some((name.clone(), value.clone()))
    });
    let unknown = now.iter().filter(|(name, _)| find(ours, name).is_none() && find(then, name).is_none());
    kept.chain(unknown.cloned()).collect()
}

/// The entries of `ours` that `file` has too, which are the ones a load took from it.
pub fn taken_from<V: Clone, W>(ours: Entries<V>, file: &[(String, W)]) -> Entries<V> {
    ours.into_iter().filter(|(name, _)| file.iter().any(|(key, _)| key == name)).collect()
}

/// What Hex and a file have in common after what somebody wrote in it was taken in: `before` and `after` are what Hex had, `then`
/// what was in common until now, and `now` is the file. What was changed in Hex and isn't in the file yet counts as such still.
pub fn common_after<V: Clone + PartialEq>(
    before: &[(String, V)],
    then: &[(String, V)],
    now: &[(String, V)],
    after: &[(String, V)],
) -> Entries<V> {
    fn find<'a, V>(list: &'a [(String, V)], name: &str) -> Option<&'a V> {
        list.iter().find(|(key, _)| key == name).map(|(_, value)| value)
    }
    let common = now.iter().filter_map(|(name, in_file)| {
        let changed_here = find(before, name) != find(then, name);
        let value = if changed_here { in_file } else { find(after, name)? };
        Some((name.clone(), value.clone()))
    });
    common.collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_was_changed_here_is_put_in() {
        let list = |text: &str| -> Entries<String> {
            text.split_whitespace().filter_map(|pair| pair.split_once('=')).map(|(name, value)| (name.to_owned(), value.to_owned())).collect()
        };
        let then = list("same=1 mine=1 theirs=1 both=1 gone=1 taken=1 mine_gone=1");
        let ours = list("same=1 mine=2 theirs=1 both=2 gone=1 taken=1 new=2");
        let now = list("same=1 mine=1 theirs=3 both=3 taken=1 mine_gone=1 other=3");
        assert_eq!(merged(&ours, &then, &now), list("same=1 mine=2 theirs=3 both=2 taken=1 new=2 other=3"));
        assert_eq!(merged(&then, &then, &now), now.iter().filter(|(name, _)| name != "other").chain(now.iter().filter(|(name, _)| name == "other")).cloned().collect::<Vec<_>>());
    }
}
