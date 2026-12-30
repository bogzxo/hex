//! The commands `hex` and `hidl` in `~/.local/bin`, for Linux and macOS.

use std::fs;
use std::io;
use std::path::Path;

use crate::earlier;

/// The commands, each with the program that `install.sh` has linked it to.
pub(super) const COMMANDS: [(&str, &str); 2] = [("hex", earlier::ARCHIVE_PROGRAM), ("hidl", "hidl")];

/// Links the commands that this folder has. One of the same name that leads somewhere else isn't touched.
pub(super) fn link(home: &Path, root: &Path, on: bool) -> Result<(), String> {
    let folder = home.join(".local/bin");
    let mut foreign = Vec::new();
    for (name, _) in COMMANDS {
        let (link, program) = (folder.join(name), root.join("bin").join(name));
        let leads_to = fs::read_link(&link).ok();
        let is_ours = leads_to.as_ref().is_some_and(|to| to.starts_with(root));
        let failed = |error: io::Error| format!("{}: {error}", link.display());
        if on && program.is_file() {
            if leads_to.as_ref() == Some(&program) {
                continue;
            }
            if !is_ours && fs::symlink_metadata(&link).is_ok() {
                foreign.push(link.display().to_string());
                continue;
            }
            fs::create_dir_all(&folder).map_err(failed)?;
            // There is one of the two at every moment.
            let new = folder.join(format!(".{name}.new"));
            gone(fs::remove_file(&new)).and_then(|()| std::os::unix::fs::symlink(&program, &new)).and_then(|()| fs::rename(&new, &link)).map_err(failed)?;
        } else if is_ours && !leads_to.is_some_and(|to| is_archive(root, &to)) {
            fs::remove_file(&link).map_err(failed)?;
        }
    }
    if foreign.is_empty() { Ok(()) } else { Err(format!("{} belongs to another program and was kept", foreign.join(" and "))) }
}

/// Takes away the links of an archive that are still there.
pub(super) fn unlink_archive(home: &Path, root: &Path) -> Result<(), String> {
    for (name, _) in COMMANDS {
        let link = home.join(".local/bin").join(name);
        if fs::read_link(&link).is_ok_and(|to| is_archive(root, &to)) {
            fs::remove_file(&link).map_err(|error| format!("{}: {error}", link.display()))?;
        }
    }
    Ok(())
}

/// Whether a command leads to a program that `install.sh` has put into this folder.
fn is_archive(root: &Path, to: &Path) -> bool {
    COMMANDS.iter().any(|(_, program)| to == root.join(program))
}

/// That something isn't there is fine too.
pub(super) fn gone(done: io::Result<()>) -> io::Result<()> {
    match done {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}
