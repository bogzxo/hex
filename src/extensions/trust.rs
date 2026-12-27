//! Which extensions of the user may run. Trust belongs to one folder with exactly the files that somebody has looked at,
//! and is kept in Hex's own folder, where no extension and no project can write it.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::manifest::ExtensionManifest;
use super::own_files::OwnFiles;
use crate::settings::workspace_trust_key;
use crate::trust_record::{Kind, Record};

pub const TRUST_FILE: &str = "trusted_extensions.hor";
const KIND: Kind = Kind { word: "trusted_extensions", about: ABOUT };
const ABOUT: &str = "// The extensions that may run, each with the checksum of its files when it was trusted. HexRS writes this, and takes\n\
                     // nothing from it if anything in it is wrong. Extensions in HexRS shows them and takes the trust back.\n";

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
pub struct Trusted(Record);

impl Default for Trusted {
    fn default() -> Self {
        Self(Record::empty(KIND))
    }
}

impl Trusted {
    /// Reads the record. Also says why nothing is trusted if it is there and can't be read.
    pub fn read(file: PathBuf) -> (Self, Option<String>) {
        let (record, wrong) = Record::read(KIND, file);
        (Self(record), wrong)
    }

    /// Reads the record again if another window of Hex has written it. Whether it has, and why the record can't be read.
    pub fn read_again(&mut self) -> (bool, Option<String>) {
        self.0.read_again()
    }

    pub fn knows(&self, folder: &Path) -> bool {
        self.sum_of(folder).is_some()
    }

    /// The checksum with which the extension in `folder` was trusted.
    pub fn sum_of(&self, folder: &Path) -> Option<&str> {
        self.0.sum_of(&key(folder))
    }

    pub fn allows(&self, files: &OwnFiles) -> bool {
        self.sum_of(files.folder()) == Some(files.sum())
    }

    /// From now on it is trusted. An error says that this isn't kept for the next start.
    pub fn give(&mut self, files: &OwnFiles) -> Result<(), String> {
        self.0.give(key(files.folder()), files.sum().to_owned())
    }

    /// An error says that the extension is trusted again at the next start.
    pub fn take_back(&mut self, folder: &Path) -> Result<(), String> {
        self.0.take_back(&key(folder))
    }

    /// Forgets the folders that hold no extension any more, so that what stands in the record is also in the list.
    pub fn forget_missing(&mut self) {
        self.0.forget(|folder| !Path::new(folder).is_dir());
    }
}

/// The real folder, so that a link that leads somewhere else now is another extension.
fn key(folder: &Path) -> String {
    let real = dunce::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf());
    workspace_trust_key(&real)
}
