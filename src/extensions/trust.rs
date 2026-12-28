//! Which extensions of the user may run. Trust belongs to one folder with exactly the files that somebody has looked at,
//! and is kept in Hex's own folder, where no extension and no project can write it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::manifest::ExtensionManifest;
use super::own_files::OwnFiles;
use crate::settings::workspace_trust_key;
use crate::trust_record::{Kind, Record};

pub const TRUST_FILE: &str = "trusted_extensions.hor";
const KIND: Kind = Kind { word: "trusted_extensions", about: ABOUT };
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
pub struct Trusted {
    record: Record,
    /// What somebody started without a word about later. It counts until Hex is closed, and nobody writes it down.
    for_now: HashMap<String, String>,
}

impl Default for Trusted {
    fn default() -> Self {
        Self::of(Record::empty(KIND))
    }
}

impl Trusted {
    /// Reads the record. Also says why nothing is trusted if it is there and can't be read.
    pub fn read(file: PathBuf) -> (Self, Option<String>) {
        let (record, wrong) = Record::read(KIND, file);
        (Self::of(record), wrong)
    }

    fn of(record: Record) -> Self {
        Self { record, for_now: HashMap::new() }
    }

    /// Reads the record again if another window of Hex has written it. Whether it has, and why the record can't be read.
    pub fn read_again(&mut self) -> (bool, Option<String>) {
        self.record.read_again()
    }

    pub fn knows(&self, folder: &Path) -> bool {
        self.sum_of(folder).is_some()
    }

    /// The checksum with which the extension in `folder` was trusted.
    pub fn sum_of(&self, folder: &Path) -> Option<&str> {
        let key = key(folder);
        self.for_now.get(&key).map(String::as_str).or_else(|| self.record.sum_of(&key))
    }

    pub fn allows(&self, files: &OwnFiles) -> bool {
        self.sum_of(files.folder()) == Some(files.sum())
    }

    /// From now on it is trusted. An error says that this isn't kept for the next start.
    pub fn give(&mut self, files: &OwnFiles) -> Result<(), String> {
        let key = key(files.folder());
        self.for_now.remove(&key);
        self.record.give(key, files.sum().to_owned())
    }

    /// It may run until Hex is closed. At the next start it is as if nobody had said so.
    pub fn give_for_now(&mut self, files: &OwnFiles) {
        self.for_now.insert(key(files.folder()), files.sum().to_owned());
    }

    /// An error says that the extension is trusted again at the next start.
    pub fn take_back(&mut self, folder: &Path) -> Result<(), String> {
        let key = key(folder);
        self.for_now.remove(&key);
        self.record.take_back(&key)
    }

    /// Forgets the folders that hold no extension any more, so that what stands in the record is also in the list.
    pub fn forget_missing(&mut self) {
        self.record.forget(|folder| !Path::new(folder).is_dir());
    }
}

/// The real folder, so that a link that leads somewhere else now is another extension.
fn key(folder: &Path) -> String {
    let real = dunce::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf());
    workspace_trust_key(&real)
}
