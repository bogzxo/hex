//! Where Hex keeps this user's files, and the guard that keeps test runs out of that folder.
//!
//! Every path into the user's `HexRust` folder starts here. A test run is given a temporary
//! folder instead, and stops at once if anything points it back at the real one.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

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

/// `%LOCALAPPDATA%\HexRust` or its counterpart, whoever is asking.
fn real_root() -> Option<PathBuf> {
    let variable = |name: &str| {
        std::env::var_os(name)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    };
    if cfg!(target_os = "windows") {
        Some(variable("LOCALAPPDATA")?.join("HexRust"))
    } else if cfg!(target_os = "macos") {
        Some(variable("HOME")?.join("Library/Application Support/HexRust"))
    } else {
        match variable("XDG_DATA_HOME") {
            Some(data) => Some(data.join("hex-rust")),
            None => Some(variable("HOME")?.join(".local/share/hex-rust")),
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
        !(in_test_run() && real_root().is_some_and(|real| is_inside(&path, &real))),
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
            crate::modules::modules_root_dir(),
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
    fn cargo_test_executables_are_recognised() {
        assert!(is_harness_name("perf_benchmarks-38410b44336a0aa1"));
        assert!(!is_harness_name("hex-ide"));
        assert!(!is_harness_name("horizon-player"));
    }
}
