//! Where the commands of the language servers are. Each file that opens asks for the one of its server. A look into every folder of
//! `PATH` takes some 50 ms, and for a command that isn't there it took them at every file. So what was found is remembered, and
//! looked for again beside the window when somebody comes back to it, since they may have installed something meanwhile.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};

use super::catalog::{ListedDirs, locate_on_path};

#[derive(Default)]
struct Places {
    /// `None` for one that isn't there.
    of: HashMap<String, Option<PathBuf>>,
    /// Goes up when something was installed. A look that began before that doesn't know of it.
    round: u64,
    is_looking: bool,
}

static PLACES: LazyLock<Mutex<Places>> = LazyLock::new(Mutex::default);

fn places() -> MutexGuard<'static, Places> {
    PLACES.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Where a command is, or the program at a path.
pub fn place_of(command: &str) -> Option<PathBuf> {
    // A path is asked about by itself, which costs nothing.
    if Path::new(command).components().count() != 1 {
        return locate_on_path(command);
    }
    known_or(command, || locate_on_path(command))
}

fn known_or(command: &str, look: impl FnOnce() -> Option<PathBuf>) -> Option<PathBuf> {
    let known = places().of.get(command).cloned();
    match known {
        Some(None) => None,
        Some(Some(path)) if path.is_file() => Some(path),
        _ => {
            let found = look();
            places().of.insert(command.to_owned(), found.clone());
            found
        }
    }
}

/// The commands that weren't there are looked for when they are asked about next, since something was installed.
pub(super) fn forget() {
    let mut places = places();
    places.round += 1;
    places.of.retain(|_, place| place.is_some());
}

/// A look at many commands begins. What it finds goes to [`remember`] with what this gives back.
pub(super) fn begin() -> u64 {
    places().round
}

pub(super) fn remember(round: u64, found: impl IntoIterator<Item = (String, Option<PathBuf>)>) {
    let mut places = places();
    if places.round == round {
        places.of.extend(found);
    }
}

/// Looks for all of them again on a thread of its own.
pub fn look_again() {
    let commands: Vec<String> = {
        let mut places = places();
        if places.of.is_empty() || std::mem::replace(&mut places.is_looking, true) {
            return;
        }
        places.of.keys().cloned().collect()
    };
    let work = move || {
        let (round, mut listed) = (begin(), ListedDirs::default());
        let found = commands.into_iter().map(|command| {
            let place = listed.locate(&command);
            (command, place)
        });
        remember(round, found.collect::<Vec<_>>());
        places().is_looking = false;
    };
    if std::thread::Builder::new().name("hex-places".to_owned()).spawn(work).is_err() {
        places().is_looking = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_is_looked_for_once_and_again_after_something_was_installed() {
        let folder = tempfile::tempdir().expect("a folder");
        let program = folder.path().join("server.exe");
        let mut looks = 0;
        let mut ask = |there: Option<&PathBuf>| {
            known_or("a-server", || {
                looks += 1;
                there.cloned()
            })
        };
        assert_eq!((ask(None), ask(None)), (None, None));
        std::fs::write(&program, "").expect("a program");
        assert_eq!(ask(Some(&program)), None, "nothing said that it was installed");
        forget();
        assert_eq!((ask(Some(&program)), ask(None)), (Some(program.clone()), Some(program.clone())));
        std::fs::remove_file(&program).expect("it goes");
        assert_eq!(ask(None), None, "it is gone, which a look at the file says");
        assert_eq!(looks, 3);
    }

    #[test]
    fn a_look_that_began_before_an_install_says_nothing_afterwards() {
        let round = begin();
        forget();
        remember(round, [("a-server".to_owned(), None)]);
        let found = PathBuf::from("found");
        assert_eq!(known_or("a-server", || Some(found.clone())), Some(found));
    }

    #[cfg(windows)]
    #[test]
    fn a_look_beside_the_window_finds_what_the_system_finds() {
        for command in ["cmd", "no-such-command"] {
            assert_eq!(place_of(command), locate_on_path(command));
        }
        places().of.insert("cmd".to_owned(), None);
        look_again();
        let end = std::time::Instant::now() + std::time::Duration::from_secs(50);
        while places().is_looking {
            assert!(std::time::Instant::now() < end, "the look doesn't end");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!((place_of("cmd"), place_of("no-such-command")), (locate_on_path("cmd"), None));
    }
}
