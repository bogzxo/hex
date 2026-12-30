//! What this program has around it: its own file, the environment, the folder for temporary files and the programs that it starts. A test
//! can run the installer inside of itself, and then all of this is its own.

use std::ffi::OsString;
use std::io;
use std::path::PathBuf;
use std::process::{Child, Command};

/// The file of this program.
pub(crate) fn own() -> io::Result<PathBuf> {
    #[cfg(feature = "testing")]
    if let Some(own) = crate::testing::own() {
        return Ok(own);
    }
    std::env::current_exe()
}

/// A variable of the environment.
pub(crate) fn variable(name: &str) -> Option<OsString> {
    #[cfg(feature = "testing")]
    if crate::testing::own().is_some() {
        return crate::testing::variable(name);
    }
    std::env::var_os(name)
}

/// The folder for temporary files.
pub(crate) fn temporary() -> PathBuf {
    #[cfg(feature = "testing")]
    if crate::testing::own().is_some() {
        return crate::testing::variable("TEMP").expect("a test has a folder for temporary files").into();
    }
    std::env::temp_dir()
}

/// Starts a program and doesn't wait for it.
pub(crate) fn launch(command: &mut Command) -> io::Result<()> {
    start(command).map(drop)
}

/// Starts a program that somebody may wait for. A test that runs inside of itself only writes down that it would have been started.
pub(crate) fn start(command: &mut Command) -> io::Result<Option<Child>> {
    #[cfg(feature = "testing")]
    if crate::testing::own().is_some() {
        return crate::testing::launched(command).map(|()| None);
    }
    command.spawn().map(Some)
}

/// Deletes the file of this program, and its folder if nothing else is in it. Windows doesn't let a program do that while it runs, so there it
/// happens when it has ended, and the folder stays.
pub(crate) fn delete_own() {
    #[cfg(feature = "testing")]
    if crate::testing::own().is_some() {
        return;
    }
    #[cfg(windows)]
    let _ = self_replace::self_delete();
    #[cfg(unix)]
    if let Ok(own) = std::env::current_exe()
        && std::fs::remove_file(&own).is_ok()
    {
        let _ = own.parent().map(std::fs::remove_dir);
    }
}
