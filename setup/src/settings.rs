//! A copy of the settings from before an update, so that a version that doesn't start can't have spoiled them.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::disk;
use crate::fault::Result;
use crate::names::Name;

/// Settings, keys and lists of open files are small. What is larger is kept as it is and not copied.
const MOST: u64 = 1 << 20;

fn copies(settings: &Path) -> PathBuf {
    settings.join("before-update")
}

/// The files directly in a folder that are small enough. Folders have projects, the Time Machine and the like, which no update changes.
fn small_files(folder: &Path) -> impl Iterator<Item = (PathBuf, std::ffi::OsString)> {
    let small = |entry: &fs::DirEntry| entry.metadata().is_ok_and(|about| about.is_file() && about.len() <= MOST);
    fs::read_dir(folder).into_iter().flatten().flatten().filter(small).map(|entry| (entry.path(), entry.file_name()))
}

/// Copies the settings as this version leaves them.
pub(crate) fn keep(settings: &Path, version: &Name) -> Result<()> {
    if !settings.is_dir() {
        return Ok(());
    }
    let to = copies(settings).join(version.as_str());
    disk::make(&to)?;
    for (path, name) in small_files(settings) {
        match disk::copy(&path, &to.join(name)) {
            // Somebody deleted it in this moment.
            Err(crate::fault::Fault::File(_, error)) if error.kind() == io::ErrorKind::NotFound => {}
            other => other?,
        }
    }
    Ok(())
}

/// Puts the copy back where the version that didn't start has changed something. What it had written is kept beside the copy.
pub(crate) fn bring_back(settings: &Path, version: &Name, failed: &Name) -> Result<()> {
    let spoiled = copies(settings).join(format!("{failed}-did-not-start"));
    for (copy, name) in small_files(&copies(settings).join(version.as_str())) {
        let place = settings.join(&name);
        let now = fs::read(&place).ok();
        if now.is_some() && now == fs::read(&copy).ok() {
            continue;
        }
        if now.is_some() {
            disk::make(&spoiled)?;
            disk::copy(&place, &spoiled.join(&name))?;
        }
        disk::copy(&copy, &place)?;
    }
    Ok(())
}
