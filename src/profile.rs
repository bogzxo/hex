//! Where Hex keeps this user's files, and the guard that keeps test runs out of that folder.
//!
//! Every path into the user's `HexRS` folder starts here. A test run is given a temporary
//! folder instead, and stops at once if anything points it back at the real one.

mod earlier_hex;
mod first_start;

use std::path::{Path, PathBuf};
use std::sync::{LazyLock, OnceLock};

use horizon::desktop::BoundsStore;

use self::first_start::{Taken, take_along};

/// Whether this process is a test run. Unit tests are known from the build, integration tests
/// from the hashed name Cargo gives their executables.
pub(crate) fn in_test_run() -> bool {
    static HARNESS: LazyLock<bool> = LazyLock::new(|| {
        std::env::current_exe()
            .ok()
            .and_then(|exe| exe.file_stem()?.to_str().map(is_harness_name))
            .unwrap_or(false)
    });
    cfg!(test) || *HARNESS
}

fn is_harness_name(stem: &str) -> bool {
    stem.rsplit_once('-')
        .is_some_and(|(_, hash)| hash.len() == 16 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// The name of the folder, as is usual on each system.
pub const FOLDER: &str = if cfg!(any(windows, target_os = "macos")) { "HexRS" } else { "hexrs" };
/// The one of an earlier Hex.
const EARLIER_FOLDER: &str = if cfg!(any(windows, target_os = "macos")) { "HexRust" } else { "hex-rust" };
/// There if the new folder can't hold what is in the earlier one. This run then goes on with the earlier one.
static STAYS_IN: OnceLock<PathBuf> = OnceLock::new();

/// `%LOCALAPPDATA%\HexRS` or its counterpart, whoever is asking.
fn real_root() -> Option<PathBuf> {
    STAYS_IN.get().cloned().or_else(|| root_named(FOLDER))
}

/// Takes along what an earlier Hex kept, if this is the first start of this one. Says what went wrong with it. Called before
/// anything reads a setting.
pub fn begin() -> Option<String> {
    let to = root_named(FOLDER)?;
    // Not for a run with a folder of its own, a program that carries its data beside itself, and a test.
    if in_test_run() || crate::app::session::data_root_dir()? != to {
        return None;
    }
    let from = root_named(EARLIER_FOLDER)?;
    let taken = take_along(&from, &to);
    if taken == Taken::Nothing
        && let Some(old) = earlier_hex::folder()
        && let Err(why) = earlier_hex::take_settings(&old, &to)
    {
        return Some(format!("The settings of the earlier Hex couldn't be taken along. They are still in {}. {why}", old.display()));
    }
    if matches!(taken, Taken::AllBut(_))
        && let Ok(Some(bounds)) = BoundsStore::new("hex-ide").load()
    {
        // Without it the window comes up where any new one does.
        let _ = BoundsStore::new(FOLDER).save(&bounds);
    }
    match taken {
        Taken::Nothing => None,
        Taken::AllBut(left) if left.is_empty() => None,
        Taken::AllBut(left) => {
            Some(format!("These files of the earlier Hex couldn't be copied. They are still there.\n{}", left.join("\n")))
        }
        Taken::Failed(why) => {
            let said = format!(
                "The settings couldn't be copied to {}, so Hex uses those in {} and tries again at the next start. {why}",
                to.display(),
                from.display()
            );
            STAYS_IN.set(from).ok()?;
            Some(said)
        }
    }
}

fn root_named(name: &str) -> Option<PathBuf> {
    let variable = |name: &str| {
        std::env::var_os(name)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    };
    if cfg!(target_os = "windows") {
        Some(variable("LOCALAPPDATA")?.join(name))
    } else if cfg!(target_os = "macos") {
        Some(variable("HOME")?.join("Library/Application Support").join(name))
    } else {
        match variable("XDG_DATA_HOME") {
            Some(data) => Some(data.join(name)),
            None => Some(variable("HOME")?.join(".local/share").join(name)),
        }
    }
}

/// The folder Hex uses when nothing names another: the user's own, or a temporary one under test.
pub(crate) fn user_root() -> Option<PathBuf> {
    if in_test_run() {
        let name = format!("hex-test-data-{}", std::process::id());
        Some(std::env::temp_dir().join(name))
    } else {
        real_root()
    }
}

/// Passes a folder named by the environment through, unless a test run would reach the real one.
pub(crate) fn guard(path: PathBuf) -> PathBuf {
    assert!(
        !(in_test_run() && [FOLDER, EARLIER_FOLDER].iter().filter_map(|name| root_named(name)).any(|real| is_inside(&path, &real))),
        "a test resolved to the real Hex profile: {}",
        path.display()
    );
    path
}

fn is_inside(path: &Path, root: &Path) -> bool {
    let fold = |p: &Path| {
        let text = p.to_string_lossy().replace('\\', "/");
        if cfg!(windows) {
            text.to_lowercase()
        } else {
            text
        }
    };
    let (path, root) = (fold(path), fold(root));
    path.strip_prefix(root.trim_end_matches('/'))
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_folder_a_test_resolves_is_the_real_profile() {
        let real = real_root().expect("a user folder on this machine");
        for path in [
            user_root(),
            crate::app::session::data_root_dir(),
        ] {
            let path = path.expect("a folder");
            assert!(!is_inside(&path, &real), "{}", path.display());
        }
    }

    #[test]
    #[should_panic(expected = "real Hex profile")]
    fn a_test_pointed_at_the_real_profile_stops() {
        let real = real_root().expect("a user folder on this machine");
        guard(real.join("agents"));
    }

    #[test]
    #[should_panic(expected = "real Hex profile")]
    fn a_test_pointed_at_the_folder_of_an_earlier_hex_stops() {
        guard(root_named(EARLIER_FOLDER).expect("a user folder on this machine").join("settings.hor"));
    }

    #[test]
    fn cargo_test_executables_are_recognised() {
        assert!(is_harness_name("perf_benchmarks-38410b44336a0aa1"));
        assert!(!is_harness_name("hex-ide"));
        assert!(!is_harness_name("horizon-player"));
    }
}
