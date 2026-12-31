//! External disk-change detection for open editor tabs.
//!
//! Mirrors the content-comparison semantics of C# `HexDiskWatch` and
//! `DawnScene.DiskChanges` without spawning background threads.

use std::path::Path;
use std::sync::Arc;

use horizon_text::LineEnding;

use crate::editor::file_io::{FileStamp, TextEncoding, read_again};

/// Per-tab external disk change status.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ExternalChangeState {
    #[default]
    Clean,
    /// The file on disk was modified externally with contents differing from `disk_text`.
    Modified {
        disk_text: Arc<str>,
        text: Arc<str>,
        encoding: TextEncoding,
        line_ending: LineEnding,
        stamp: Option<FileStamp>,
    },
    /// The file on disk no longer exists.
    Deleted,
}

/// Simplified notification kind returned by polling/checking methods.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExternalChangeKind {
    Modified,
    Deleted,
}

impl ExternalChangeState {
    pub const fn kind(&self) -> Option<ExternalChangeKind> {
        match self {
            Self::Clean => None,
            Self::Modified { .. } => Some(ExternalChangeKind::Modified),
            Self::Deleted => Some(ExternalChangeKind::Deleted),
        }
    }

    pub const fn is_pending(&self) -> bool {
        !matches!(self, Self::Clean)
    }
}

/// Compares the file on disk against the tab's last read/written `disk_text` and `stamp`.
///
/// Uses metadata fast-path first so untouched files are not re-read every poll.
/// Only reports `Modified` when decoded text or encoding actually changed, distinguishing
/// Hex's own saves and no-op touches from real external edits.
pub fn check_disk_change(
    path: &Path,
    last_disk_text: Option<&str>,
    last_encoding: TextEncoding,
    last_stamp: Option<FileStamp>,
) -> Option<ExternalChangeState> {
    if path.try_exists().is_ok_and(|is_there| !is_there) {
        return Some(ExternalChangeState::Deleted);
    }

    let current_stamp = FileStamp::from_path(path);
    if current_stamp.is_some() && current_stamp == last_stamp {
        return Some(ExternalChangeState::Clean);
    }

    let loaded = read_again(path, last_encoding, last_disk_text).ok()?;
    let unchanged = last_disk_text.is_some_and(|prev| *prev == *loaded.disk_text)
        && loaded.encoding == last_encoding;
    if unchanged {
        return Some(ExternalChangeState::Clean);
    }

    Some(ExternalChangeState::Modified {
        disk_text: loaded.disk_text,
        text: loaded.text,
        encoding: loaded.encoding,
        line_ending: loaded.line_ending,
        stamp: loaded.stamp,
    })
}

/// Quick check used before overwriting a file during save to avoid silently clobbering
/// external edits made since the document was last opened or saved.
pub fn has_external_conflict(
    path: &Path,
    last_disk_text: Option<&str>,
    last_encoding: TextEncoding,
    last_stamp: Option<FileStamp>,
) -> bool {
    if !path.exists() {
        return false;
    }
    matches!(
        check_disk_change(path, last_disk_text, last_encoding, last_stamp),
        Some(ExternalChangeState::Modified { .. })
    )
}
