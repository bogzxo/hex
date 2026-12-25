//! Which extensions of the user may run. Trust belongs to one folder with exactly the files that somebody has looked at,
//! and is kept in Hex's own folder, where no extension and no project can write it.

use std::collections::BTreeMap;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use hidl_syntax::data;
use horizon_ui::settings::{DiskStorage, SettingsStorage};

use super::manifest::ExtensionManifest;
use super::own_files::OwnFiles;
use super::runtime::file_stamp;
use crate::settings::workspace_trust_key;

pub const TRUST_FILE: &str = "trusted_extensions.hor";
const WORD: &str = "trusted_extensions";
const ABOUT: &str = "// The extensions that may run, each with the checksum of its files when it was trusted. Hex writes this, and takes\n\
                     // nothing from it if anything in it is wrong. Extensions in Hex shows them and takes the trust back.\n";

/// How far an extension of the user is trusted, as the list of extensions shows it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Trust {
    /// It came with Hex.
    #[default]
    NotNeeded,
    /// Nobody was asked yet, or somebody said no.
    Missing,
    /// It was trusted, and now a file is another one.
    Changed,
    Given,
}

/// An extension as somebody is asked about it. The answer counts for these files and no others.
pub struct Look {
    pub manifest: ExtensionManifest,
    pub files: Arc<OwnFiles>,
    pub was_trusted: bool,
}

/// The record, by the folder of the extension.
#[derive(Default)]
pub struct Trusted {
    /// `None` keeps it for this run only.
    file: Option<PathBuf>,
    /// How the file looked when it was read.
    stamp: Option<(SystemTime, u64)>,
    sums: BTreeMap<String, String>,
}

impl Trusted {
    /// Reads the record. Also says why nothing is trusted if it is there and can't be read.
    pub fn read(file: PathBuf) -> (Self, Option<String>) {
        // Taken first, so that a change while it is read counts as one.
        let stamp = file_stamp(&file);
        let (sums, wrong) = match read(&file) {
            Ok(sums) => (sums, None),
            Err(why) => (BTreeMap::new(), Some(why)),
        };
        (Self { file: Some(file), stamp, sums }, wrong)
    }

    /// Reads the record again if another window of Hex has written it. Whether it has, and why the record can't be read.
    pub fn read_again(&mut self) -> (bool, Option<String>) {
        let Some(file) = &self.file else { return (false, None) };
        if file_stamp(file) == self.stamp {
            return (false, None);
        }
        let (now, wrong) = Self::read(file.clone());
        *self = now;
        (true, wrong)
    }

    pub fn knows(&self, folder: &Path) -> bool {
        self.sums.contains_key(&key(folder))
    }

    /// The checksum with which the extension in `folder` was trusted.
    pub fn sum_of(&self, folder: &Path) -> Option<&str> {
        self.sums.get(&key(folder)).map(String::as_str)
    }

    pub fn allows(&self, files: &OwnFiles) -> bool {
        self.sum_of(files.folder()) == Some(files.sum())
    }

    /// From now on it is trusted. An error says that this isn't kept for the next start.
    pub fn give(&mut self, files: &OwnFiles) -> Result<(), String> {
        let (key, sum) = (key(files.folder()), files.sum().to_owned());
        self.sums.insert(key.clone(), sum.clone());
        self.keep(|sums| {
            sums.insert(key, sum);
        })
    }

    /// An error says that the extension is trusted again at the next start.
    pub fn take_back(&mut self, folder: &Path) -> Result<(), String> {
        let key = key(folder);
        self.sums.remove(&key);
        self.keep(|sums| {
            sums.remove(&key);
        })
    }

    /// Forgets the folders that hold no extension any more, so that what stands in the record is also in the list.
    pub fn forget_missing(&mut self) {
        let is_gone = |folder: &String| !Path::new(folder).is_dir();
        if self.sums.keys().any(is_gone) {
            self.sums.retain(|folder, _| !is_gone(folder));
            // They are left out again at the next start if this can't be written.
            let _ = self.keep(|sums| sums.retain(|folder, _| !is_gone(folder)));
        }
    }

    /// Puts one change into the file, whatever another Hex has written there since. Without the lock a Hex that gives
    /// trust could bring back what this one takes away.
    fn keep(&self, change: impl FnOnce(&mut BTreeMap<String, String>)) -> Result<(), String> {
        let Some(file) = &self.file else { return Ok(()) };
        let told = |error: std::io::Error| format!("{}: {error}", file.display());
        if let Some(folder) = file.parent() {
            std::fs::create_dir_all(folder).map_err(told)?;
        }
        let lock = File::create(file.with_extension("lock")).map_err(told)?;
        lock.lock().map_err(told)?;
        let mut sums = read(file).unwrap_or_default();
        change(&mut sums);
        let mut text = format!("{ABOUT}{WORD} {{\n");
        for (folder, sum) in &sums {
            text += &format!("    {}: \"{sum}\",\n", quoted(folder));
        }
        text += "}\n";
        DiskStorage.write(file, &text).map_err(told)
    }
}

/// All or nothing: a record with one mistake in it could have others that nobody sees.
fn read(file: &Path) -> Result<BTreeMap<String, String>, String> {
    let text = match DiskStorage.read(file) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(error) => return Err(error.to_string()),
    };
    let data = data::read(&text).map_err(|wrong| wrong.first().map_or_else(String::new, |one| one.message.clone()))?;
    if data.kind != WORD {
        return Err(format!("it begins with '{}' and not with '{WORD}'", data.kind));
    }
    let mut sums = BTreeMap::new();
    for entry in &data.entries {
        let sum = match &entry.item.value {
            data::Value::Text(sum) if sum.len() == 64 && sum.bytes().all(|byte| byte.is_ascii_hexdigit()) => sum,
            _ => return Err(format!("what stands behind {} is no checksum", entry.key)),
        };
        sums.insert(entry.key.to_string(), sum.clone());
    }
    Ok(sums)
}

/// A folder has no control characters in its name, so these two are all that could end the text early.
fn quoted(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

/// The real folder, so that a link that leads somewhere else now is another extension.
fn key(folder: &Path) -> String {
    let real = dunce::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf());
    workspace_trust_key(&real)
}
