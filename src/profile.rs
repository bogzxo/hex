//! Where Hex keeps this user's files, and the guard that keeps test runs out of that folder.
//!
//! Every path into the user's `HexRS` folder starts here. A test run is given a temporary
//! folder instead, and stops at once if anything points it back at the real one.

mod earlier_hex;
mod first_start;

use std::io;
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

/// Makes the folder of this user's files, for nobody else. One that is there already becomes private too, unless somebody has
/// named a folder in which they keep other things. Called before anything is written into it.
pub fn keep_private() {
    if cfg!(windows) {
        return;
    }
    // A folder that can't be made is said where something is saved in it.
    if let Some(folder) = crate::app::session::data_root_dir() {
        let _ = if user_root().as_ref() == Some(&folder) { private_folder(&folder) } else { keep_named_private(&folder) };
    }
    if let Some(earlier) = root_named(EARLIER_FOLDER).filter(|earlier| !in_test_run() && earlier.is_dir()) {
        let _ = private_folder(&earlier);
    }
}

/// For a folder that somebody has named. If others may use it, only what the agents keep in it becomes private.
fn keep_named_private(folder: &Path) -> io::Result<()> {
    if !folder.exists() || is_a_profile(folder)? {
        return private_folder(folder);
    }
    let agents = folder.join("agents");
    ["chats", "doors", "images"].iter().try_for_each(|name| private_folder(&agents.join(name)))
}

/// Whether nothing but Hex has written into `folder`, also when nobody has yet. A name that is missing here leaves the folder as
/// it is.
fn is_a_profile(folder: &Path) -> io::Result<bool> {
    const BEGINS: [&str; 6] = ["hex_", "dawn_", "trusted_", "settings.hor", "instance.json", "first_start"];
    const FILES: [&str; 11] = [
        "keys.hor",
        "engine_keys.hor",
        "sessions.hor",
        "shell_path",
        "explain.txt",
        "copied_from_hex.txt",
        "shortcut_tips.txt",
        "palette-recents.json",
        "bookmarks.json",
        "clips.json",
        "macros.json",
    ];
    const FOLDERS: [&str; 20] = [
        "agents",
        "agent-undo",
        "backups",
        "designer-views",
        "dusk",
        "extension_files",
        "extensions",
        "first_programs",
        "history",
        "local_history",
        "localisation",
        "modules",
        "notes",
        "onboarding",
        "projects",
        "sample_workspaces",
        "scratchpads",
        "terminal",
        "thumbnails",
        "toolchains",
    ];
    let mut names = Vec::new();
    for entry in std::fs::read_dir(folder)? {
        names.push(entry?.file_name().to_string_lossy().into_owned());
    }
    let is_ours = |name: &String| BEGINS.iter().any(|begin| name.starts_with(begin)) || FILES.iter().chain(&FOLDERS).any(|own| name == own);
    // Others call a folder "projects" too, so one of the files that every Hex writes has to be there.
    let is_used = names.iter().any(|name| name.starts_with("hex_session.") || name == crate::settings::SETTINGS_FILE);
    Ok(names.is_empty() || (is_used && names.iter().all(is_ours)))
}

/// Makes `folder` if it isn't there yet. On macOS and Linux only its owner can open it. On Windows a user's folder is
/// private from the start.
pub(crate) fn private_folder(folder: &Path) -> io::Result<()> {
    make_folder(folder)?;
    #[cfg(unix)]
    std::fs::set_permissions(folder, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    Ok(())
}

/// Makes `folder` for nobody else if it isn't there yet. One that is there stays as it is.
pub(crate) fn make_folder(folder: &Path) -> io::Result<()> {
    let mut maker = std::fs::DirBuilder::new();
    maker.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut maker, 0o700);
    maker.create(folder)
}

/// Writes a file that only its owner can read, also when one with other rights is there already.
pub(crate) fn write_private(file: &Path, text: &str) -> io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut opened = options.open(file)?;
    #[cfg(unix)]
    opened.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
    io::Write::write_all(&mut opened, text.as_bytes())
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

    #[cfg(unix)]
    #[test]
    fn the_folder_and_the_file_of_a_running_hex_are_private() {
        use std::os::unix::fs::PermissionsExt;

        let rights = |path: &Path| std::fs::metadata(path).expect("it is there").permissions().mode() & 0o777;
        let place = tempfile::tempdir().expect("a folder");
        let (folder, file) = (place.path().join("share/hexrs"), place.path().join("share/hexrs/instance.json"));
        private_folder(&folder).expect("a new folder");
        write_private(&file, "{}").expect("a new file");
        assert_eq!((rights(&folder), rights(&file)), (0o700, 0o600));
        // As an earlier Hex has left them.
        std::fs::set_permissions(&folder, PermissionsExt::from_mode(0o755)).expect("rights");
        std::fs::set_permissions(&file, PermissionsExt::from_mode(0o644)).expect("rights");
        private_folder(&folder).expect("the folder");
        write_private(&file, "{\"port\":1}").expect("the file");
        assert_eq!((rights(&folder), rights(&file)), (0o700, 0o600));
        assert_eq!(std::fs::read_to_string(&file).expect("the file"), "{\"port\":1}");
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_that_somebody_shares_keeps_its_rights() {
        use std::os::unix::fs::PermissionsExt;

        let rights = |path: &Path| std::fs::metadata(path).expect("it is there").permissions().mode() & 0o777;
        let place = tempfile::tempdir().expect("a folder");
        // What is in a folder that is open for others, and what becomes of it.
        let cases: [(&[&str], u32); 6] = [
            (&[], 0o700),
            (&["settings.hor", "hex_session.lock", "backups", "agents"], 0o700),
            (&["hex_session.hor", "report.odt"], 0o755),
            (&["report.odt"], 0o755),
            (&["projects", "notes"], 0o755),
            (&["settings.hor", "settings.hor.lock"], 0o700),
        ];
        for (at, (names, wanted)) in cases.iter().enumerate() {
            let folder = place.path().join(at.to_string());
            std::fs::create_dir(&folder).expect("a folder");
            std::fs::set_permissions(&folder, PermissionsExt::from_mode(0o755)).expect("rights");
            names.iter().for_each(|name| std::fs::create_dir(folder.join(name)).expect("an entry"));
            keep_named_private(&folder).expect("rights");
            assert_eq!(rights(&folder), *wanted, "{names:?}");
            if *wanted == 0o755 {
                assert_eq!(rights(&folder.join("agents/chats")), 0o700, "{names:?}");
            }
        }
        let new = place.path().join("new/profile");
        keep_named_private(&new).expect("a new folder");
        assert_eq!(rights(&new), 0o700);
    }

    #[test]
    fn cargo_test_executables_are_recognised() {
        assert!(is_harness_name("perf_benchmarks-38410b44336a0aa1"));
        assert!(!is_harness_name("hex-ide"));
        assert!(!is_harness_name("horizon-player"));
    }
}
