//! What this program has around it: its own file, the environment, the folder for temporary files and the programs that it starts. A test
//! can run the installer inside of itself, and then all of this is its own.

use std::ffi::OsString;
use std::io;
use std::path::PathBuf;
use std::process::Command;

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
    #[cfg(feature = "testing")]
    if crate::testing::own().is_some() {
        return crate::testing::launched(command);
    }
    command.spawn().map(drop)
}

/// Deletes the file of this program when it has ended. Windows doesn't let a program do that while it runs.
pub(crate) fn delete_own() {
    #[cfg(feature = "testing")]
    if crate::testing::own().is_some() {
        return;
    }
    #[cfg(windows)]
    let _ = self_replace::self_delete();
}
