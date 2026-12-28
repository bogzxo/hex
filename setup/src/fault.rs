//! What can go wrong, in words for the person in front of it, and as numbers for scripts.

use std::fmt;
use std::io;
use std::path::PathBuf;

/// Why something wasn't done. In every case what was installed before is still whole.
#[derive(Debug)]
pub enum Fault {
    /// This build has no key of ours, so nothing can be checked.
    NoKey,
    /// The list isn't signed by us, or not at all.
    NotSigned,
    /// A download isn't the file that the signed list names. It was deleted.
    NotOurs(String),
    /// The list is signed, but this program can't use it.
    BadList(String),
    /// The list is signed, but older than one that was seen before.
    Older {
        /// The version of the list that was refused.
        theirs: String,
        /// The number of the newest list that was seen.
        ours: u64,
    },
    /// Two different lists have the same number.
    TwoLists(u64),
    /// The address can't be reached or the connection broke too often.
    NoConnection(String),
    /// The address answers, but the file isn't there.
    Missing(String),
    /// The disk has no room.
    Full {
        /// How much is needed, or 0 if it became full in the middle.
        needs: u64,
        /// How much is free.
        free: u64,
    },
    /// Another program holds this file.
    Held(PathBuf),
    /// A folder of ours is a link to somewhere else.
    Link(PathBuf),
    /// The chosen folder has something in it that isn't HexRS.
    NotOurFolder(PathBuf),
    /// The chosen folder can't be used at all.
    BadFolder(PathBuf, &'static str),
    /// Another installer works on the same folder.
    OtherInstaller,
    /// HexRS runs, and this can only be done when it doesn't.
    Running,
    /// Somebody made one version portable. An update would leave its settings behind.
    PortableData(PathBuf),
    /// There is no HexRS in this folder.
    NotInstalled(PathBuf),
    /// No module has this name.
    UnknownModule(String),
    /// This module can't be removed.
    Always(String),
    /// There is no version before this one.
    NothingBefore,
    /// Files of the installed version are missing or damaged.
    NotWhole(String),
    /// It is being uninstalled.
    Removing,
    /// Somebody pressed Cancel.
    Stopped,
    /// Windows, macOS or Linux refused something.
    File(PathBuf, io::Error),
}

/// The usual result.
pub type Result<T> = std::result::Result<T, Fault>;

impl Fault {
    /// Whether the same again could go on where this ended. Otherwise what is half done is of no use.
    pub(crate) fn can_go_on(&self) -> bool {
        matches!(self, Self::NoConnection(_) | Self::Held(_) | Self::Stopped)
    }

    /// What a script gets as exit code. Once given, a number keeps its meaning.
    pub fn code(&self) -> i32 {
        match self {
            Self::File(..) | Self::Held(_) | Self::Link(_) => 1,
            Self::UnknownModule(_) | Self::Always(_) | Self::BadFolder(..) => 2,
            Self::NoKey | Self::NotSigned | Self::NotOurs(_) | Self::BadList(_) | Self::Older { .. } | Self::TwoLists(_) => 20,
            Self::Full { .. } => 21,
            Self::NoConnection(_) | Self::Missing(_) => 22,
            Self::Running | Self::PortableData(_) => 23,
            Self::NotOurFolder(_) | Self::NotInstalled(_) | Self::Removing => 24,
            Self::OtherInstaller => 25,
            Self::NothingBefore | Self::NotWhole(_) => 26,
            Self::Stopped => 27,
        }
    }
}

/// A size as people read it, 3.4 MB or 102 MB.
pub fn size(bytes: u64) -> String {
    let mega = bytes as f64 / 1e6;
    match bytes {
        0..100_000 => format!("{} KB", bytes.div_ceil(1000)),
        100_000..10_000_000 => format!("{mega:.1} MB"),
        _ => format!("{mega:.0} MB"),
    }
}

impl fmt::Display for Fault {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoKey => write!(out, "This build has no signing key and can't verify downloads."),
            Self::NotSigned => write!(out, "The file list has no valid signature. Nothing was downloaded."),
            Self::NotOurs(name) => write!(out, "{name} doesn't match the signed list. It was deleted and not unpacked."),
            Self::BadList(why) => write!(out, "Can't read the file list: {why}."),
            Self::Older { theirs, ours } => write!(out, "The file list of {theirs} is older than list {ours}, which was already installed."),
            Self::TwoLists(serial) => write!(out, "Two different file lists have the number {serial}. Nothing was downloaded."),
            Self::NoConnection(why) => write!(out, "No connection: {why}."),
            Self::Missing(address) => write!(out, "{address} not found."),
            Self::Full { needs: 0, .. } => write!(out, "The disk is full. Partial files were removed, the installed version is unchanged."),
            Self::Full { needs, free } => write!(out, "Not enough disk space: {} required, {} free. Nothing was written.", size(*needs), size(*free)),
            Self::Held(path) => write!(out, "{} is in use by another program. Close it, then try again.", path.display()),
            Self::Link(path) => write!(out, "{} is a link to another folder and wasn't changed.", path.display()),
            Self::NotOurFolder(path) => write!(out, "{} isn't empty and doesn't contain Hex. Choose an empty folder.", path.display()),
            Self::BadFolder(path, why) => write!(out, "{} {why}.", path.display()),
            Self::OtherInstaller => write!(out, "Another installer is using this folder. Close it, then try again."),
            Self::Running => write!(out, "Hex is running. Close it, then try again."),
            Self::PortableData(path) => write!(out, "{} contains settings inside a version folder. Move it next to the folder \"versions\" first, or an update would lose them.", path.display()),
            Self::NotInstalled(path) => write!(out, "Hex isn't installed in {}.", path.display()),
            Self::UnknownModule(name) => write!(out, "Unknown module \"{name}\"."),
            Self::Always(name) => write!(out, "Can't remove {name}: all other modules require it."),
            Self::NothingBefore => write!(out, "No previous version available."),
            Self::NotWhole(what) => write!(out, "{what} is missing or damaged. Run Repair."),
            Self::Removing => write!(out, "Uninstalling Hex wasn't completed. Uninstall it again."),
            Self::Stopped => write!(out, "Canceled. The installed version is unchanged."),
            Self::File(path, error) => write!(out, "{}: {error}", path.display()),
        }
    }
}

impl std::error::Error for Fault {}
