//! The small starters. `bin/hex`, `bin/hidl`, `HexRS` and `HexRS-Setup` stay at their place through all versions and start the program of the
//! version that counts. Starting HexRS is also the moment in which a new version takes over.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};

use crate::disk;
use crate::earlier;
use crate::fault::{Fault, Result};
use crate::list::Trust;
use crate::names::Name;
use crate::process;
use crate::settings;
use crate::state::{Home, Returned, State};
use crate::system;

/// After so many starts that ended at once the version before comes back.
const TRIES: u32 = 2;
/// HexRS sets this in the environment of the starter for "Restart Now", and closes itself then. The starter waits for that, as otherwise it
/// would find the old version still at work and start it once more.
pub const RESTART: &str = "HEXRS_RESTART";
/// The starter sets this for a Hex that starts again by itself, since that is no start of the user.
pub const AGAIN: &str = "HEXRS_STARTED_AGAIN";
/// How long it waits. Whoever still answers a question about unsaved files by then gets the new version at the next start.
const CLOSES_WITHIN: std::time::Duration = std::time::Duration::from_secs(20);
/// How long a program has to run until a new version counts as good. HexRS calls [`runs_well`] then, or when it is closed before.
pub const LONG_ENOUGH: std::time::Duration = std::time::Duration::from_secs(10);

/// A program to start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Start {
    /// The program.
    pub program: PathBuf,
    /// The version it belongs to.
    pub version: String,
    /// The folder of an earlier Hex that isn't removed yet.
    pub earlier: Option<PathBuf>,
}

/// Finds the program for a starter. For HexRS itself, `takes_over` lets a waiting version take the place of the old one, if that doesn't
/// run any more. Whatever happened to an update before, this finds a version that is whole, as long as there is one.
pub fn choose(home: &Home, starter: &str, takes_over: bool, trust: &Trust) -> Result<Start> {
    let mut state = home.state(trust)?;
    if state.removing {
        return Err(Fault::Removing);
    }
    // An installer at work holds this only for a moment. If the state can't be written, for example on a full disk, the old version starts.
    if takes_over && let Ok(new) = take_over(home, &state, trust) {
        state = new;
    }
    let first_whole = state.kept().find_map(|name| home.whole(&state, name, trust).map(|signed| (name, signed)));
    let (name, signed) = match first_whole {
        Some(found) => found,
        // Then at least the program itself. It can say what is missing and offer the repair.
        None => state.kept().find_map(|name| home.stored(name, trust).ok().map(|signed| (name, signed))).ok_or_else(|| Fault::NotWhole("Hex".into()))?,
    };
    let program = signed.list().starts.get(starter).ok_or_else(|| Fault::Missing(format!("A program for {starter}")))?;
    let path = program.under(&home.set(name)?);
    if !path.is_file() {
        return Err(Fault::NotWhole(program.to_string()));
    }
    Ok(Start { program: path, version: signed.list().version.to_string(), earlier: state.earlier.first().cloned() })
}

/// Switches to the next version, or back to the one before if this one has failed.
fn take_over(home: &Home, state: &State, trust: &Trust) -> Result<State> {
    let Some(current) = &state.current else { return Ok(state.clone()) };
    let runs = |name: &Name| home.stored(name, trust).is_ok_and(|signed| home.runs(name, &signed));
    let whole = |name: &Option<Name>| name.clone().filter(|name| home.whole(state, name, trust).is_some());
    let trial = state.trial.as_ref().filter(|trial| trial.set == *current);
    let waits = whole(&state.next);
    if (waits.is_none() && trial.is_none()) || runs(current) {
        return Ok(state.clone());
    }
    let settings = system::settings_folder(home.root());
    if let Some(next) = waits {
        if let Some(settings) = &settings {
            settings::keep(settings, current)?;
        }
        return home
            .change(trust, |now| {
                // An installer may have changed it in between.
                if now.next.as_ref() == Some(&next) && now.current.as_ref() == Some(current) {
                    now.switch();
                    count(now);
                }
            })
            .map(|(state, ())| state);
    }
    let failed = trial.is_some_and(|trial| trial.starts >= TRIES);
    if failed && let Some(before) = whole(&state.before) {
        if let Some(settings) = &settings {
            settings::bring_back(settings, &before, current)?;
        }
        return home
            .change(trust, |now| {
                if now.current.as_ref() == Some(current) && now.before.as_ref() == Some(&before) {
                    let version = |name: &Name| now.sets.get(name).map_or_else(|| name.to_string(), |set| set.version.clone());
                    let returned = Returned { from: version(current), to: version(&before) };
                    now.skipped.push(returned.from.clone());
                    now.wanted = now.sets.get(&before).map(|set| set.modules.clone()).unwrap_or_default();
                    now.returned = Some(returned);
                    now.current = now.before.take();
                    now.trial = None;
                }
            })
            .map(|(state, ())| state);
    }
    home.change(trust, count).map(|(state, ())| state)
}

/// One more start that hasn't told yet how it went.
fn count(state: &mut State) {
    if let Some(trial) = &mut state.trial {
        trial.starts += 1;
    }
}

/// HexRS calls this each time when it has run for [`LONG_ENOUGH`] or was closed in the usual way before. From then on its version is one to
/// go back to, the system lists it, and an earlier Hex can go. A program of its own does the last two, so that Hex can be closed meanwhile. It is
/// given back for whoever wants to work in the same folder afterwards.
pub fn runs_well(home: &Home, trust: &Trust) -> Result<Option<Child>> {
    let state = home.state(trust)?;
    let is_new = state.trial.is_some();
    if is_new || state.current.as_ref().and_then(|name| state.sets.get(name)).is_some_and(|set| !set.good) {
        home.change(trust, |state| {
            let runs = state.trial.take().map(|trial| trial.set).or_else(|| state.current.clone());
            if let Some(set) = runs.and_then(|name| state.sets.get_mut(&name)) {
                set.good = true;
            }
        })?;
    }
    if is_new || !state.earlier.is_empty() {
        let nothing = std::process::Stdio::null;
        let setup = home.starter("HexRS-Setup");
        let mut command = Command::new(&setup);
        command.args(["--quiet", "--finish"]).stdin(nothing()).stdout(nothing()).stderr(nothing());
        return process::start(&mut command).map_err(|error| disk::fault(&setup, error));
    }
    Ok(None)
}

/// What HexRS tells the user once, that it went back by itself.
pub fn returned(home: &Home, trust: &Trust) -> Result<Option<Returned>> {
    if home.state(trust)?.returned.is_none() {
        return Ok(None);
    }
    home.change(trust, |state| state.returned.take()).map(|(_, returned)| returned)
}

/// The folder of an installation, seen from a program in it, `versions/5.0.0/hex-ide.exe` or `bin/hex.exe`.
pub fn root_of(program: &Path) -> Option<&Path> {
    program.ancestors().skip(1).find(|folder| {
        let setup = folder.join("setup");
        setup.join("state").is_file() || (setup.is_dir() && folder.join("versions").is_dir())
    })
}

/// The folder of the installation that a starter belongs to. On macOS the one in the app lies among the other apps, and there the usual folder
/// is the only one.
fn root_of_starter(own: &Path) -> Option<PathBuf> {
    let find = |program: &Path| {
        root_of(program).map(Path::to_path_buf).or_else(|| {
            let is_app = cfg!(target_os = "macos") && program.parent().is_some_and(|folder| folder.ends_with("Contents/MacOS"));
            if is_app { system::usual_root() } else { None }
        })
    };
    // macOS can report the link under ~/.local/bin as the executable's path.
    find(own).or_else(|| find(&own.canonicalize().ok()?))
}

/// All that a starter does. It gives back the exit code of the program.
pub fn main(trust: &Trust) -> Result<i32> {
    let own = std::env::current_exe().map_err(|error| Fault::File("this program".into(), error))?;
    if let Some(installer) = earlier::installer_beside(&own) {
        return earlier::start_installer(&own, &installer, &std::env::args_os().skip(1).map(|argument| argument.to_string_lossy().into_owned()).collect::<Vec<_>>());
    }
    // "Install HexRS.app" has the installer beside this starter, see `packaging/macos_app.sh`.
    if let Some(installer) = own.parent().filter(|folder| cfg!(target_os = "macos") && folder.ends_with("Contents/MacOS")).map(|folder| folder.join("HexRS-Setup")).filter(|path| path.is_file()) {
        let mut command = Command::new(&installer);
        command.args(std::env::args_os().skip(1));
        return run(command, &installer, true);
    }
    let root = root_of_starter(&own).ok_or_else(|| Fault::NotInstalled(own.clone()))?;
    let home = Home::new(&root)?;
    let starter = own.file_stem().and_then(|name| name.to_str()).unwrap_or_default();
    let is_hex = ["hex", "hexrs"].contains(&starter.to_ascii_lowercase().as_str());
    let is_again = is_hex && std::env::var_os(RESTART).is_some();
    if is_again {
        wait_until_closed(&home, trust)?;
    }
    let start = choose(&home, starter, is_hex, trust)?;
    let arguments: Vec<OsString> = std::env::args_os().skip(1).collect();
    let mut command = Command::new(&start.program);
    // A terminal in Hex passes on what Hex got, so it is taken away as well.
    command.args(&arguments).env_remove(RESTART).env_remove(AGAIN);
    if is_again {
        command.env(AGAIN, "1");
    }
    // Portable, with the settings beside the versions and not in one of them.
    if std::env::var_os("HEX_RUST_DATA_DIR").is_none() && std::env::var_os("HEX_HOME").is_none() && root.join("data").is_dir() {
        command.env("HEX_RUST_DATA_DIR", root.join("data"));
    }
    if let Some(earlier) = &start.earlier {
        command.env(earlier::FOLDER, earlier);
    }
    // HexRS has a window, and nobody waits for one in a terminal. It answers in the terminal only when it was asked something.
    let asks = arguments.first().is_some_and(|first| first.to_string_lossy().starts_with("--"));
    // The app stays one app on macOS only if it becomes the program.
    run(command, &start.program, !is_hex || asks || cfg!(target_os = "macos"))
}

fn wait_until_closed(home: &Home, trust: &Trust) -> Result<()> {
    let until = std::time::Instant::now() + CLOSES_WITHIN;
    let state = home.state(trust)?;
    if let Some(current) = &state.current
        && let Ok(signed) = home.stored(current, trust)
    {
        while home.runs(current, &signed) && std::time::Instant::now() < until {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
    Ok(())
}

fn run(mut command: Command, program: &Path, wait: bool) -> Result<i32> {
    #[cfg(unix)]
    if wait {
        use std::os::unix::process::CommandExt;
        return Err(disk::fault(program, command.exec()));
    }
    // Ctrl+C goes to both. The program decides what it means, and the starter waits for it.
    #[cfg(windows)]
    if wait {
        let _ = ctrlc::set_handler(|| {});
    }
    let mut child = command.spawn().map_err(|error| disk::fault(program, error))?;
    if !wait {
        return Ok(0);
    }
    child.wait().map(|status| status.code().unwrap_or(1)).map_err(|error| disk::fault(program, error))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn an_unrelated_versions_folder_is_not_an_installation() {
        let home = tempfile::tempdir().unwrap();
        fs::create_dir(home.path().join("versions")).unwrap();
        fs::create_dir(home.path().join("Downloads")).unwrap();
        let installer = home.path().join("Downloads/HexRS-Setup");
        fs::write(&installer, "").unwrap();
        assert_eq!(root_of(&installer), None);
    }

    #[test]
    fn an_installation_is_found_when_its_state_is_missing() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().join("HexRS Versions");
        fs::create_dir_all(root.join("setup")).unwrap();
        fs::create_dir_all(root.join("versions/5.2.0")).unwrap();
        let program = root.join("versions/5.2.0/hex-ide");
        fs::write(&program, "").unwrap();
        assert_eq!(root_of(&program), Some(root.as_path()));
    }

    #[cfg(unix)]
    #[test]
    fn a_starter_link_outside_the_installation_finds_its_root() {
        use std::os::unix::fs::symlink;

        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().join("HexRS Versions");
        let commands = folder.path().join(".local/bin");
        fs::create_dir(folder.path().join("versions")).unwrap();
        fs::create_dir_all(root.join("setup")).unwrap();
        fs::create_dir_all(root.join("versions")).unwrap();
        fs::create_dir_all(root.join("bin")).unwrap();
        fs::create_dir_all(&commands).unwrap();
        for name in ["hex", "hidl"] {
            let installed = root.join("bin").join(name);
            let command = commands.join(name);
            fs::write(&installed, "").unwrap();
            symlink(&installed, &command).unwrap();
            assert_eq!(root_of_starter(&command), Some(root.canonicalize().unwrap()));
        }
    }
}
