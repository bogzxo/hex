//! What Git knows about a file with a conflict: its markers, the stages in the index, the encoding of the file and the state it had on
//! the disk. The texts are merged and shown by [`horizon_ui::merge`].
//!
//! Nothing here runs Git or writes a file. Saving a result is always a [`MergeSaveRequest`] for the app.

use std::path::{Path, PathBuf};

use horizon_ui::compare::CompareSide;
use horizon_ui::merge::{MergeRegion, MergeTexts};

use crate::editor::{EditorError, TextEncoding, decode_bytes, encode_text, legacy};

const MARKER_START: &str = "<<<<<<<";
const MARKER_BASE: &str = "|||||||";
const MARKER_MIDDLE: &str = "=======";
const MARKER_END: &str = ">>>>>>>";

/// Git operation left paused in the middle of conflict resolution.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum GitOperation {
    #[default]
    None,
    Merging,
    Rebasing,
    CherryPicking,
    Reverting,
}

impl GitOperation {
    #[must_use]
    pub const fn verb(self) -> Option<&'static str> {
        match self {
            Self::Merging => Some("merge"),
            Self::Rebasing => Some("rebase"),
            Self::CherryPicking => Some("cherry-pick"),
            Self::Reverting => Some("revert"),
            Self::None => None,
        }
    }

    #[must_use]
    pub const fn continue_label(self) -> &'static str {
        match self {
            Self::Merging => "Continue Merge",
            Self::Rebasing => "Continue Rebase",
            Self::CherryPicking => "Continue Cherry-Pick",
            Self::Reverting => "Continue Revert",
            Self::None => "",
        }
    }

    #[must_use]
    pub const fn abort_label(self) -> &'static str {
        match self {
            Self::Merging => "Abort Merge",
            Self::Rebasing => "Abort Rebase",
            Self::CherryPicking => "Abort Cherry-Pick",
            Self::Reverting => "Abort Revert",
            Self::None => "",
        }
    }

    /// What a repository in the middle of it is doing.
    #[must_use]
    pub const fn doing(self) -> &'static str {
        match self {
            Self::Merging => "merging",
            Self::Rebasing => "rebasing",
            Self::CherryPicking => "cherry-picking",
            Self::Reverting => "reverting",
            Self::None => "",
        }
    }

    /// What is lost with it, for the question before.
    #[must_use]
    pub const fn abort_warning(self) -> &'static str {
        match self {
            Self::Merging => "The files go back to how they were before the merge. Conflicts that you have resolved and what you have staged since then are lost.",
            Self::Rebasing => "The branch goes back to how it was before the rebase. Conflicts that you have resolved and every change to its files since then are lost.",
            Self::CherryPicking => "The files go back to how they were before the cherry-pick. Conflicts that you have resolved and what you have staged since then are lost.",
            Self::Reverting => "The files go back to how they were before the revert. Conflicts that you have resolved and what you have staged since then are lost.",
            Self::None => "",
        }
    }
}

/// Line-number bounds of one conflict marker block inside a text buffer (0-based line indices).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GitConflict {
    pub start: usize,
    /// Line index of `|||||||` when diff3 markers are present, otherwise `None`.
    pub base: Option<usize>,
    pub middle: usize,
    pub end: usize,
}

impl GitConflict {
    /// Exclusive end line index of the current (`<<<<<<<` .. base/middle) section.
    #[must_use]
    pub fn current_end(self) -> usize {
        self.base.unwrap_or(self.middle)
    }
}

/// Side choice for settling a single marker conflict block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GitConflictPick {
    Current,
    Incoming,
    /// The current lines first.
    Both,
    BothIncomingFirst,
}

/// Finds all complete conflict-marker blocks in `lines`, ignoring stray partial markers.
#[must_use]
pub fn find_conflicts(lines: &[String]) -> Vec<GitConflict> {
    let mut found = Vec::new();
    let mut i = 0usize;
    while i < lines.len() {
        if !lines[i].starts_with(MARKER_START) {
            i += 1;
            continue;
        }
        let mut base_line = None;
        let mut middle = None;
        let mut end = None;
        for (j, line) in lines.iter().enumerate().skip(i + 1) {
            if line.starts_with(MARKER_START) {
                break;
            }
            if middle.is_none() && base_line.is_none() && line.starts_with(MARKER_BASE) {
                base_line = Some(j);
            } else if middle.is_none()
                && line.starts_with(MARKER_MIDDLE)
                && line.trim_end().len() == MARKER_MIDDLE.len()
            {
                middle = Some(j);
            } else if middle.is_some() && line.starts_with(MARKER_END) {
                end = Some(j);
                break;
            }
        }
        if let (Some(mid), Some(fin)) = (middle, end) {
            found.push(GitConflict {
                start: i,
                base: base_line,
                middle: mid,
                end: fin,
            });
            i = fin + 1;
        } else {
            i += 1;
        }
    }
    found
}

/// Replaces `conflict` inside `lines` with what was picked of it.
#[must_use]
pub fn settle_conflict(
    lines: &[String],
    conflict: GitConflict,
    pick: GitConflictPick,
) -> Vec<String> {
    let mut settled = Vec::with_capacity(lines.len());
    settled.extend(lines[..conflict.start].iter().cloned());
    let current = &lines[conflict.start + 1..conflict.current_end()];
    let incoming = &lines[conflict.middle + 1..conflict.end];
    match pick {
        GitConflictPick::Current => settled.extend_from_slice(current),
        GitConflictPick::Incoming => settled.extend_from_slice(incoming),
        GitConflictPick::Both => settled.extend(current.iter().chain(incoming).cloned()),
        GitConflictPick::BothIncomingFirst => settled.extend(incoming.iter().chain(current).cloned()),
    }
    settled.extend(lines[conflict.end + 1..].iter().cloned());
    settled
}

/// One Git index stage entry parsed from `git ls-files -u -z`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitIndexStage {
    pub mode: String,
    pub object_id: String,
}

impl GitIndexStage {
    #[must_use]
    pub fn is_executable(&self) -> bool {
        self.mode == "100755"
    }

    #[must_use]
    pub fn is_unsupported_mode(&self) -> bool {
        self.mode != "100644" && self.mode != "100755"
    }
}

/// Base (stage 1), mine/ours (stage 2), and theirs/incoming (stage 3) entries for an unmerged path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitUnmergedFile {
    pub path: String,
    pub base: Option<GitIndexStage>,
    pub mine: Option<GitIndexStage>,
    pub theirs: Option<GitIndexStage>,
}

/// Parses NUL-terminated `git ls-files -u -z` output, optionally filtered to one repo-relative path.
#[must_use]
pub fn parse_unmerged_stages(output: &str, filter_path: Option<&str>) -> Vec<GitUnmergedFile> {
    let mut order: Vec<String> = Vec::new();
    let mut map: std::collections::HashMap<String, GitUnmergedFile> =
        std::collections::HashMap::new();

    for entry in output.split('\0') {
        if entry.is_empty() {
            continue;
        }
        let Some((meta, name)) = entry.split_once('\t') else {
            continue;
        };
        if let Some(target) = filter_path {
            if name != target {
                continue;
            }
        }
        let mut parts = meta.split(' ');
        let (Some(mode), Some(object_id), Some(stage_num)) =
            (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let file = map.entry(name.to_owned()).or_insert_with(|| {
            order.push(name.to_owned());
            GitUnmergedFile {
                path: name.to_owned(),
                base: None,
                mine: None,
                theirs: None,
            }
        });
        let stage = GitIndexStage {
            mode: mode.to_owned(),
            object_id: object_id.to_owned(),
        };
        match stage_num {
            "1" => file.base = Some(stage),
            "2" => file.mine = Some(stage),
            "3" => file.theirs = Some(stage),
            _ => {}
        }
    }

    order
        .into_iter()
        .filter_map(|key| map.remove(&key))
        .collect()
}

/// Detected line-ending convention preserved when saving merged results.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LineEnding {
    #[default]
    Lf,
    Crlf,
    Cr,
}

impl LineEnding {
    #[must_use]
    pub fn detect(text: &str) -> Self {
        let mut crlf = 0usize;
        let mut lf = 0usize;
        let mut cr = 0usize;
        let bytes = text.as_bytes();
        let mut i = 0usize;
        while i < bytes.len() {
            match bytes[i] {
                b'\r' if bytes.get(i + 1) == Some(&b'\n') => {
                    crlf += 1;
                    i += 2;
                }
                b'\r' => {
                    cr += 1;
                    i += 1;
                }
                b'\n' => {
                    lf += 1;
                    i += 1;
                }
                _ => i += 1,
            }
        }
        if crlf >= lf && crlf >= cr && crlf > 0 {
            Self::Crlf
        } else if cr > lf && cr > 0 {
            Self::Cr
        } else {
            Self::Lf
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Lf => "\n",
            Self::Crlf => "\r\n",
            Self::Cr => "\r",
        }
    }
}

/// The text of one side, or `None` for something that is no text. `like` is the encoding of the side that is kept, which the bytes of
/// an encoding from before Unicode don't tell.
pub(super) fn text_of(bytes: &[u8], like: Option<TextEncoding>) -> Option<(String, TextEncoding)> {
    if let Some(encoding @ TextEncoding::Legacy(old)) = like
        && std::str::from_utf8(bytes).is_err()
        && let Some(text) = legacy::decode(bytes, old)
    {
        return Some((text, encoding));
    }
    decode_bytes(bytes, Path::new("")).ok().filter(|(text, _)| !text.contains('\0'))
}

/// Raw binary sides preserved when text decoding fails or one side deleted the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MergeBinarySides {
    pub base: Vec<u8>,
    pub mine: Vec<u8>,
    pub theirs: Vec<u8>,
}

/// What there is of a file with a conflict.
#[derive(Clone, Debug)]
pub enum MergeSides {
    Texts(MergeTexts),
    /// It has no lines, or one side has deleted it.
    Files(MergeBinarySides),
}

/// A file with a conflict, and how its result is written: like the own side.
#[derive(Clone, Debug)]
pub struct MergeFile {
    pub of: MergeSides,
    pub line_ending: LineEnding,
    pub has_final_newline: bool,
    pub encoding: TextEncoding,
}

impl MergeFile {
    /// A file as Git left it, with markers around the lines that nobody has decided about.
    #[must_use]
    pub fn from_markers(text: &str, encoding: TextEncoding) -> Self {
        let regions = regions_from_markers(&normalize_line_endings(text));
        Self::like(text, encoding, MergeTexts { regions, ..MergeTexts::default() })
    }

    /// The three versions that Git has of a file. `base` is empty when both sides made it.
    #[must_use]
    pub fn from_three_bytes(base: &[u8], mine: &[u8], theirs: &[u8]) -> Self {
        let own = text_of(mine, None);
        let like = own.as_ref().map(|(_, encoding)| *encoding);
        match (text_of(base, like), own, text_of(theirs, like)) {
            (Some((base, _)), Some((mine, encoding)), Some((theirs, _))) => Self::like(&mine, encoding, MergeTexts::of(&base, &mine, &theirs)),
            _ => Self::binary(base.to_vec(), mine.to_vec(), theirs.to_vec()),
        }
    }

    fn like(own: &str, encoding: TextEncoding, texts: MergeTexts) -> Self {
        Self {
            of: MergeSides::Texts(texts),
            line_ending: LineEnding::detect(own),
            has_final_newline: own.ends_with(['\n', '\r']),
            encoding,
        }
    }

    /// A file of which one side is kept as a whole.
    #[must_use]
    pub fn binary(base: Vec<u8>, mine: Vec<u8>, theirs: Vec<u8>) -> Self {
        Self {
            of: MergeSides::Files(MergeBinarySides { base, mine, theirs }),
            line_ending: LineEnding::Lf,
            has_final_newline: false,
            encoding: TextEncoding::Utf8,
        }
    }

    /// `None` for a file that has no lines to merge.
    #[must_use]
    pub const fn texts(&self) -> Option<&MergeTexts> {
        match &self.of {
            MergeSides::Texts(texts) => Some(texts),
            MergeSides::Files(_) => None,
        }
    }

    /// Encodes `edited` preserving this file's encoding, BOM, line endings, and final newline. An error for a character that the
    /// encoding doesn't have.
    #[must_use]
    pub fn encode_result(&self, edited: &str) -> (String, Result<Vec<u8>, EditorError>) {
        let mut text = normalize_line_endings(edited);
        if !text.is_empty() {
            let ends_nl = text.ends_with('\n');
            if self.has_final_newline && !ends_nl {
                text.push('\n');
            } else if !self.has_final_newline && ends_nl {
                text.pop();
            }
        }
        let text = text.replace('\n', self.line_ending.as_str());
        let bytes = encode_text(&text, self.encoding);
        (text, bytes)
    }
}

/// Complete merge conflict session handed to [`crate::vcs::MergeConflictView`].
#[derive(Clone, Debug)]
pub struct MergeSessionData {
    pub repo: Option<PathBuf>,
    pub path: PathBuf,
    pub title: String,
    /// What the own side and the other one are called, and what they had in common.
    pub sides: [CompareSide; 3],
    pub file: MergeFile,
    pub stages: Option<GitUnmergedFile>,
    pub mine_deleted: bool,
    pub theirs_deleted: bool,
    /// Working-tree file fingerprint captured when the session was opened. A save is refused when
    /// the file on disk no longer matches it.
    pub disk: DiskStamp,
}

/// Explicit user-mediated save request emitted by [`crate::vcs::MergeConflictView`].
///
/// The merge editor never writes directly to disk or runs `git add`. The host first asks the Git
/// worker to verify `expected_stages` (index) and `expected_disk` (working-tree file), writes
/// `bytes` only after a clean verification, and then optionally asks the worker to stage the result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MergeSaveRequest {
    pub repo: Option<PathBuf>,
    pub path: PathBuf,
    pub text: String,
    pub bytes: Vec<u8>,
    pub encoding: TextEncoding,
    pub line_ending: LineEnding,
    pub delete_file: bool,
    pub stage_after: bool,
    pub expected_stages: Option<GitUnmergedFile>,
    pub expected_disk: DiskStamp,
    pub unresolved_count: usize,
}

/// Largest file whose content is hashed for [`DiskStamp`]; bigger files compare by size and mtime.
const HASH_LIMIT: u64 = 64 * 1024 * 1024;

/// What a working-tree path currently is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DiskKind {
    #[default]
    Missing,
    File,
    Symlink,
    Directory,
    Other,
}

impl DiskKind {
    /// Phrase usable after "is" / "was" in user-facing messages.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Missing => "missing",
            Self::File => "a regular file",
            Self::Symlink => "a symbolic link",
            Self::Directory => "a folder",
            Self::Other => "a special file",
        }
    }
}

/// Fingerprint of a working-tree file used to detect external edits between opening a merge
/// session and saving or staging its result.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DiskStamp {
    pub kind: DiskKind,
    pub len: u64,
    pub modified: Option<std::time::SystemTime>,
    /// FNV-1a 64-bit hash of the content (regular files up to 64 MiB).
    pub hash: Option<u64>,
}

impl DiskStamp {
    /// Stamp of a path that does not exist.
    pub const MISSING: Self = Self {
        kind: DiskKind::Missing,
        len: 0,
        modified: None,
        hash: None,
    };

    /// FNV-1a 64-bit content hash (change detection only, not a security boundary).
    #[must_use]
    pub fn content_hash(bytes: &[u8]) -> u64 {
        let mut hash = 0xcbf2_9ce4_8422_2325_u64;
        for byte in bytes {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
        hash
    }

    /// Reads the current fingerprint of `path` without following symbolic links.
    ///
    /// A missing path is `Ok(Self::MISSING)`; any other I/O failure is an error.
    pub fn capture(path: &std::path::Path) -> Result<Self, String> {
        let meta = match std::fs::symlink_metadata(path) {
            Ok(meta) => meta,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Self::MISSING),
            Err(err) => return Err(format!("{}: {err}", path.display())),
        };
        let file_type = meta.file_type();
        let kind = if file_type.is_symlink() {
            DiskKind::Symlink
        } else if file_type.is_dir() {
            DiskKind::Directory
        } else if file_type.is_file() {
            DiskKind::File
        } else {
            DiskKind::Other
        };
        let mut stamp = Self {
            kind,
            len: meta.len(),
            modified: meta.modified().ok(),
            hash: None,
        };
        if kind == DiskKind::File && stamp.len <= HASH_LIMIT {
            let bytes = std::fs::read(path).map_err(|err| format!("{}: {err}", path.display()))?;
            // Re-stat after reading so length and hash describe the same bytes.
            stamp.len = bytes.len() as u64;
            stamp.hash = Some(Self::content_hash(&bytes));
        }
        Ok(stamp)
    }

    /// Whether `other` describes the same file state: same kind and size, and the same content
    /// hash when both are known (otherwise the same modification time).
    #[must_use]
    pub fn matches(&self, other: &Self) -> bool {
        if self.kind != other.kind || self.len != other.len {
            return false;
        }
        match (self.hash, other.hash) {
            (Some(a), Some(b)) => a == b,
            _ => self.modified == other.modified,
        }
    }

    /// Short reason why `self` (current) no longer matches `expected`.
    #[must_use]
    pub fn difference_from(&self, expected: &Self) -> String {
        if self.kind != expected.kind {
            return format!("it is now {} (was {})", self.kind.label(), expected.kind.label());
        }
        if self.len != expected.len {
            return format!("its size changed from {} to {} bytes", expected.len, self.len);
        }
        "its content changed".to_owned()
    }
}

/// Why a merge save or stage was refused before touching the working tree or the index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MergeRefusalKind {
    /// The path is not inside the repository, or differs from the path the session was opened for.
    WrongPath,
    /// The unmerged index stages differ from those the session was built from.
    IndexChanged,
    /// The file is no longer unmerged in the index (resolved, staged, or the operation ended).
    IndexResolved,
    /// The working-tree file changed (or became a link/folder) since the session was opened.
    DiskChanged,
    /// The working-tree file could not be read.
    DiskUnreadable,
    /// Git is disabled, missing, or reported an error.
    Git,
}

/// Completed merge verification or staging work, delivered to the host regardless of how many
/// other Git requests were issued in the meantime (results are matched by `ticket`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MergeWorkResult {
    /// Index stages and working-tree file were checked; `Ok` carries the current disk stamp.
    SaveVerified {
        repo: PathBuf,
        path: PathBuf,
        ticket: u64,
        result: Result<DiskStamp, MergeRefusal>,
    },
    /// The resolved file was (or was refused to be) staged.
    Staged {
        repo: PathBuf,
        path: PathBuf,
        ticket: u64,
        result: Result<(), MergeRefusal>,
    },
}

/// Actionable refusal returned by the Git worker for a merge save or stage request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MergeRefusal {
    pub kind: MergeRefusalKind,
    pub message: String,
}

impl MergeRefusal {
    #[must_use]
    pub fn new(kind: MergeRefusalKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }
}

fn regions_from_markers(normalized: &str) -> Vec<MergeRegion> {
    let lines = split_normalized_lines(normalized);
    let mut regions = Vec::new();
    let mut start = 0usize;
    for conflict in find_conflicts(&lines) {
        if start < conflict.start {
            regions.push(MergeRegion::Clean {
                lines: lines[start..conflict.start].to_vec(),
                base_lines: None,
            });
        }
        let base_lines = conflict
            .base
            .map(|b| lines[b + 1..conflict.middle].to_vec());
        let mine_lines = lines[conflict.start + 1..conflict.current_end()].to_vec();
        let theirs_lines = lines[conflict.middle + 1..conflict.end].to_vec();
        regions.push(MergeRegion::Conflict {
            base_lines,
            mine_lines,
            theirs_lines,
        });
        start = conflict.end + 1;
    }
    if start < lines.len() || regions.is_empty() {
        regions.push(MergeRegion::Clean {
            lines: lines[start..].to_vec(),
            base_lines: None,
        });
    }
    regions
}

fn normalize_line_endings(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

fn split_normalized_lines(normalized: &str) -> Vec<String> {
    if normalized.is_empty() {
        return Vec::new();
    }
    let trimmed = normalized.strip_suffix('\n').unwrap_or(normalized);
    if trimmed.is_empty() {
        return vec![String::new()];
    }
    trimmed.split('\n').map(str::to_owned).collect()
}
