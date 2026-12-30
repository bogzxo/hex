//! File encoding, BOM detection, line-ending preservation, and atomic saves.
//!
//! Direct Rust translation of `Hex.Core/Editing/DocumentFile.cs`.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

use encoding_rs::Encoding;
use horizon_text::LineEnding;
use thiserror::Error;

use super::legacy;

/// Placeholder character shown when a binary file containing NUL bytes is
/// explicitly opened as text (matches C# `DawnScene.NOTHING_SHOWN = '\u2400'`).
pub const NUL_DISPLAY_CHAR: char = '\u{2400}';

static TEMP_SAVE_SEQ: AtomicU64 = AtomicU64::new(1);

/// Text encodings supported for reading and writing Hex documents.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TextEncoding {
    #[default]
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
    Utf32Le,
    Utf32Be,
    /// One from before Unicode.
    Legacy(&'static Encoding),
}

impl TextEncoding {
    /// Those of Unicode.
    pub const ALL: [Self; 6] = [
        Self::Utf8,
        Self::Utf8Bom,
        Self::Utf16Le,
        Self::Utf16Be,
        Self::Utf32Le,
        Self::Utf32Be,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Legacy(encoding) => legacy::label(encoding),
            Self::Utf8 => "UTF-8",
            Self::Utf8Bom => "UTF-8 with BOM",
            Self::Utf16Le => "UTF-16 LE",
            Self::Utf16Be => "UTF-16 BE",
            Self::Utf32Le => "UTF-32 LE",
            Self::Utf32Be => "UTF-32 BE",
        }
    }

    pub const fn has_bom(self) -> bool {
        matches!(
            self,
            Self::Utf8Bom | Self::Utf16Le | Self::Utf16Be | Self::Utf32Le | Self::Utf32Be
        )
    }

    /// The one from before Unicode, if it is one.
    pub const fn legacy(self) -> Option<&'static Encoding> {
        match self {
            Self::Legacy(encoding) => Some(encoding),
            _ => None,
        }
    }

    pub const fn bom_bytes(self) -> &'static [u8] {
        match self {
            Self::Utf8 | Self::Legacy(_) => &[],
            Self::Utf8Bom => &[0xEF, 0xBB, 0xBF],
            Self::Utf16Le => &[0xFF, 0xFE],
            Self::Utf16Be => &[0xFE, 0xFF],
            Self::Utf32Le => &[0xFF, 0xFE, 0x00, 0x00],
            Self::Utf32Be => &[0x00, 0x00, 0xFE, 0xFF],
        }
    }

    pub fn from_label(label: &str) -> Option<Self> {
        let normalized = label.trim().to_ascii_lowercase();
        match normalized.as_str() {
            "utf-8" | "utf8" => Some(Self::Utf8),
            "utf-8 with bom" | "utf-8 bom" | "utf8-bom" | "utf8bom" => Some(Self::Utf8Bom),
            "utf-16 le" | "utf-16le" | "utf16le" => Some(Self::Utf16Le),
            "utf-16 be" | "utf-16be" | "utf16be" => Some(Self::Utf16Be),
            "utf-32 le" | "utf-32le" | "utf32le" => Some(Self::Utf32Le),
            "utf-32 be" | "utf-32be" | "utf32be" => Some(Self::Utf32Be),
            _ => {
                let mut legacy = legacy::all().map(Self::Legacy);
                legacy.find(|encoding| encoding.label().eq_ignore_ascii_case(&normalized))
            }
        }
    }
}

/// Metadata fingerprint used to avoid re-reading unchanged files on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileStamp {
    pub modified: Option<SystemTime>,
    pub len: u64,
}

impl FileStamp {
    pub fn from_path(path: &Path) -> Option<Self> {
        let meta = fs::metadata(path).ok()?;
        Some(Self {
            modified: meta.modified().ok(),
            len: meta.len(),
        })
    }
}

/// Errors produced when reading, decoding, encoding, or saving documents.
#[derive(Debug, Error)]
pub enum EditorError {
    #[error("file not found: {0}")]
    NotFound(PathBuf),
    #[error("I/O error on '{path}': {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("'{path}' is write-protected or in use by another program ({source})")]
    NotWritable {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("'{path}' isn't valid {encoding}: {reason}")]
    Decode {
        path: PathBuf,
        encoding: &'static str,
        reason: String,
    },
    #[error("'{path}' is a binary file (contains NUL bytes)")]
    BinaryFile {
        path: PathBuf,
        encoding: TextEncoding,
    },
    #[error("{encoding} can't encode '{character}' in line {line}. Select another encoding in the status bar")]
    NoSuchCharacter {
        encoding: &'static str,
        character: char,
        line: usize,
    },
    #[error("'{0}' was modified by another program")]
    Changed(PathBuf),
    #[error("'{0}' wasn't saved, its text is open in another pane. Save it there")]
    TextIsOut(String),
    #[error("'{0}' wasn't saved, because the editor is empty but no edit emptied it")]
    NobodyEmptied(PathBuf),
    #[error("'{0}' is read-only")]
    ReadOnly(String),
    #[error("the file has no path yet")]
    MissingPath,
    #[error("invalid tab index {0}")]
    InvalidTab(usize),
}

impl From<EditorError> for std::io::Error {
    /// What the system said, for those who name the file themselves.
    fn from(error: EditorError) -> Self {
        match error {
            EditorError::Io { source, .. } | EditorError::NotWritable { source, .. } => source,
            other => Self::other(other),
        }
    }
}

/// Decoded document contents plus its original on-disk representation.
#[derive(Debug, Clone)]
pub struct LoadedFile {
    /// Exact decoded text preserving original line endings (`\r\n` and/or `\n`).
    pub disk_text: Arc<str>,
    /// Line-ending normalized text (`\n` only) for Horizon's `TextDocument`. The same copy as `disk_text` when the
    /// file has no other line ends, so that a file of 100 MB is held once.
    pub text: Arc<str>,
    pub encoding: TextEncoding,
    pub line_ending: LineEnding,
    pub contains_nul: bool,
    pub stamp: Option<FileStamp>,
}

impl LoadedFile {
    fn new(disk_text: String, encoding: TextEncoding, stamp: Option<FileStamp>) -> Self {
        let contains_nul = disk_text.contains('\0');
        let line_ending = detect_line_ending(&disk_text);
        let (disk_text, text) = both_texts(disk_text);
        Self { disk_text, text, encoding, line_ending, contains_nul, stamp }
    }
}

/// Detect a Unicode BOM at the start of `bytes` (matches `DocumentFile.EncodingOf`).
pub fn detect_encoding(bytes: &[u8]) -> TextEncoding {
    if bytes.starts_with(&[0x00, 0x00, 0xFE, 0xFF]) {
        TextEncoding::Utf32Be
    } else if bytes.starts_with(&[0xFF, 0xFE, 0x00, 0x00]) {
        TextEncoding::Utf32Le
    } else if bytes.starts_with(&[0xFF, 0xFE]) {
        TextEncoding::Utf16Le
    } else if bytes.starts_with(&[0xFE, 0xFF]) {
        TextEncoding::Utf16Be
    } else if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        TextEncoding::Utf8Bom
    } else {
        TextEncoding::Utf8
    }
}

/// [`decode_bytes`] for bytes nobody needs any more, which become the text without a copy when they are plain UTF-8.
fn decode_owned(bytes: Vec<u8>, path: &Path) -> Result<(String, TextEncoding), EditorError> {
    if detect_encoding(&bytes) != TextEncoding::Utf8 {
        return decode_bytes(&bytes, path);
    }
    match String::from_utf8(bytes) {
        Ok(text) => Ok((text, TextEncoding::Utf8)),
        Err(error) => decode_bytes(error.as_bytes(), path),
    }
}

/// The text of the disk and the one for the editor, one copy when they are the same.
fn both_texts(disk_text: String) -> (Arc<str>, Arc<str>) {
    if disk_text.contains("\r\n") {
        let text = disk_text.replace("\r\n", "\n");
        return (disk_text.into(), text.into());
    }
    let text: Arc<str> = disk_text.into();
    (Arc::clone(&text), text)
}

/// Strictly decode `bytes` using BOM detection. Bytes without one that are no UTF-8 are a text from before Unicode, if they are any.
pub fn decode_bytes(bytes: &[u8], path: &Path) -> Result<(String, TextEncoding), EditorError> {
    let encoding = detect_encoding(bytes);
    let payload = &bytes[encoding.bom_bytes().len()..];
    if encoding == TextEncoding::Utf8
        && std::str::from_utf8(payload).is_err()
        && let Some((text, encoding)) = legacy::read(payload, path)
    {
        return Ok((text, TextEncoding::Legacy(encoding)));
    }
    let text = match encoding {
        TextEncoding::Utf8 | TextEncoding::Utf8Bom | TextEncoding::Legacy(_) => std::str::from_utf8(payload)
            .map(str::to_owned)
            .map_err(|err| EditorError::Decode {
                path: path.to_path_buf(),
                encoding: encoding.label(),
                reason: err.to_string(),
            })?,
        TextEncoding::Utf16Le | TextEncoding::Utf16Be => {
            if payload.len() % 2 != 0 {
                return Err(EditorError::Decode {
                    path: path.to_path_buf(),
                    encoding: encoding.label(),
                    reason: "odd byte count for UTF-16".to_owned(),
                });
            }
            let units = payload.chunks_exact(2).map(|c| match encoding {
                TextEncoding::Utf16Le => u16::from_le_bytes([c[0], c[1]]),
                _ => u16::from_be_bytes([c[0], c[1]]),
            });
            char::decode_utf16(units)
                .collect::<Result<String, _>>()
                .map_err(|err| EditorError::Decode {
                    path: path.to_path_buf(),
                    encoding: encoding.label(),
                    reason: err.to_string(),
                })?
        }
        TextEncoding::Utf32Le | TextEncoding::Utf32Be => {
            if payload.len() % 4 != 0 {
                return Err(EditorError::Decode {
                    path: path.to_path_buf(),
                    encoding: encoding.label(),
                    reason: "the byte count isn't a multiple of 4 (UTF-32)".to_owned(),
                });
            }
            let mut out = String::with_capacity(payload.len() / 4);
            for chunk in payload.chunks_exact(4) {
                let code = match encoding {
                    TextEncoding::Utf32Le => {
                        u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]])
                    }
                    _ => u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]),
                };
                let ch = char::from_u32(code).ok_or_else(|| EditorError::Decode {
                    path: path.to_path_buf(),
                    encoding: encoding.label(),
                    reason: format!("invalid Unicode scalar U+{code:04X}"),
                })?;
                out.push(ch);
            }
            out
        }
    };
    Ok((text, encoding))
}

/// Encode `text` into bytes using `encoding`, emitting a BOM if the encoding includes one. An error for a character that
/// `encoding` doesn't have.
pub fn encode_text(text: &str, encoding: TextEncoding) -> Result<Vec<u8>, EditorError> {
    let bom = encoding.bom_bytes();
    Ok(match encoding {
        TextEncoding::Legacy(old) => legacy::encode(text, old).map_err(|character| EditorError::NoSuchCharacter {
            encoding: encoding.label(),
            character,
            line: text.split(character).next().unwrap_or_default().matches('\n').count() + 1,
        })?,
        TextEncoding::Utf8 | TextEncoding::Utf8Bom => {
            let mut out = Vec::with_capacity(bom.len() + text.len());
            out.extend_from_slice(bom);
            out.extend_from_slice(text.as_bytes());
            out
        }
        TextEncoding::Utf16Le => {
            let mut out = Vec::with_capacity(bom.len() + text.len() * 2);
            out.extend_from_slice(bom);
            for unit in text.encode_utf16() {
                out.extend_from_slice(&unit.to_le_bytes());
            }
            out
        }
        TextEncoding::Utf16Be => {
            let mut out = Vec::with_capacity(bom.len() + text.len() * 2);
            out.extend_from_slice(bom);
            for unit in text.encode_utf16() {
                out.extend_from_slice(&unit.to_be_bytes());
            }
            out
        }
        TextEncoding::Utf32Le => {
            let mut out = Vec::with_capacity(bom.len() + text.chars().count() * 4);
            out.extend_from_slice(bom);
            for ch in text.chars() {
                out.extend_from_slice(&(ch as u32).to_le_bytes());
            }
            out
        }
        TextEncoding::Utf32Be => {
            let mut out = Vec::with_capacity(bom.len() + text.chars().count() * 4);
            out.extend_from_slice(bom);
            for ch in text.chars() {
                out.extend_from_slice(&(ch as u32).to_be_bytes());
            }
            out
        }
    })
}

/// Returns a short status-bar label for a Horizon [`LineEnding`].
pub const fn line_ending_label(ending: LineEnding) -> &'static str {
    match ending {
        LineEnding::Lf => "LF",
        LineEnding::CrLf => "CRLF",
    }
}

/// Returns true if `text` contains both `\r\n` and bare `\n` line endings.
pub fn has_mixed_line_endings(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut saw_crlf = false;
    let mut saw_lf = false;
    for (i, &b) in bytes.iter().enumerate() {
        if b == b'\n' {
            if i > 0 && bytes[i - 1] == b'\r' {
                saw_crlf = true;
            } else {
                saw_lf = true;
            }
            if saw_crlf && saw_lf {
                return true;
            }
        }
    }
    false
}

/// Detects the primary line ending of `text`.
///
/// Mirrors C# `HexDocument.CrLf = source.Contains("\r\n")`.
pub fn detect_line_ending(text: &str) -> LineEnding {
    // Looking for one letter is much quicker, and most files have none.
    if text.contains('\r') && text.contains("\r\n") {
        LineEnding::CrLf
    } else {
        LineEnding::Lf
    }
}

/// Normalizes `\r\n` to `\n` for in-memory editing in Horizon's `TextDocument`.
pub fn normalize_to_lf(text: &str) -> String {
    if text.contains('\r') {
        text.replace("\r\n", "\n")
    } else {
        text.to_owned()
    }
}

/// Restores line endings when saving, preserving per-line endings for mixed files
/// when no explicit line-ending conversion was requested.
///
/// Mirrors `DocumentFile.WithLineEndings` in C#.
pub fn with_line_endings(
    text: &str,
    original: Option<&str>,
    target: LineEnding,
    saved: LineEnding,
) -> String {
    let preferred = match target {
        LineEnding::CrLf => "\r\n",
        LineEnding::Lf => "\n",
    };

    let Some(orig) = original else {
        return match target {
            LineEnding::CrLf => text.replace('\n', "\r\n"),
            LineEnding::Lf => text.to_owned(),
        };
    };

    if target != saved || !has_mixed_line_endings(orig) {
        return match target {
            LineEnding::CrLf => text.replace('\n', "\r\n"),
            LineEnding::Lf => text.to_owned(),
        };
    }

    let before_norm = normalize_to_lf(orig);
    let before: Vec<&str> = before_norm.split('\n').collect();
    let after: Vec<&str> = text.split('\n').collect();

    let mut endings: Vec<&'static str> = Vec::new();
    let orig_bytes = orig.as_bytes();
    for (i, &b) in orig_bytes.iter().enumerate() {
        if b == b'\n' {
            endings.push(if i > 0 && orig_bytes[i - 1] == b'\r' {
                "\r\n"
            } else {
                "\n"
            });
        }
    }

    let crlf_count = endings.iter().filter(|&&e| e == "\r\n").count();
    let dominant = if crlf_count * 2 > endings.len() {
        "\r\n"
    } else if crlf_count * 2 < endings.len() {
        "\n"
    } else {
        preferred
    };

    let source = match_line_indices(&before, &after);
    let mut chosen: Vec<Option<&'static str>> = source
        .iter()
        .map(|&idx| idx.and_then(|i| endings.get(i).copied()))
        .collect();

    let last = after.len().saturating_sub(1);
    let mut out = String::with_capacity(text.len() + endings.len());
    for (i, line) in after.iter().enumerate() {
        out.push_str(line);
        if i >= last {
            continue;
        }
        let ending = match chosen[i] {
            Some(e) => e,
            None => {
                let mut picked = if i > 0 { chosen[i - 1] } else { None };
                let mut next = i + 1;
                while picked.is_none() && next < last {
                    picked = chosen[next];
                    next += 1;
                }
                let e = picked.unwrap_or(dominant);
                chosen[i] = Some(e);
                e
            }
        };
        out.push_str(ending);
    }
    out
}

/// Maps each line index in `after` to its matching line index in `before`
/// using prefix/suffix trimming plus bounded LCS fallback.
fn match_line_indices(before: &[&str], after: &[&str]) -> Vec<Option<usize>> {
    let mut out = vec![None; after.len()];
    let mut prefix = 0;
    let limit = before.len().min(after.len());
    while prefix < limit && before[prefix] == after[prefix] {
        out[prefix] = Some(prefix);
        prefix += 1;
    }

    let mut suffix = 0;
    while suffix < (before.len() - prefix).min(after.len() - prefix)
        && before[before.len() - 1 - suffix] == after[after.len() - 1 - suffix]
    {
        let b_idx = before.len() - 1 - suffix;
        let a_idx = after.len() - 1 - suffix;
        out[a_idx] = Some(b_idx);
        suffix += 1;
    }

    let b_mid = &before[prefix..before.len() - suffix];
    let a_mid = &after[prefix..after.len() - suffix];
    if b_mid.is_empty() || a_mid.is_empty() {
        return out;
    }

    // Keep LCS bounded for huge mixed-ending files; pair overlapping hunk lines directly otherwise.
    if b_mid.len().saturating_mul(a_mid.len()) <= 250_000 {
        let m = b_mid.len();
        let n = a_mid.len();
        let stride = n + 1;
        let mut dp = vec![0u32; (m + 1) * stride];
        for i in (0..m).rev() {
            for j in (0..n).rev() {
                dp[i * stride + j] = if b_mid[i] == a_mid[j] {
                    dp[(i + 1) * stride + j + 1] + 1
                } else {
                    dp[(i + 1) * stride + j].max(dp[i * stride + j + 1])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < m && j < n {
            if b_mid[i] == a_mid[j] {
                out[prefix + j] = Some(prefix + i);
                i += 1;
                j += 1;
            } else if dp[(i + 1) * stride + j] >= dp[i * stride + j + 1] {
                i += 1;
            } else {
                j += 1;
            }
        }
    } else {
        for offset in 0..b_mid.len().min(a_mid.len()) {
            out[prefix + offset] = Some(prefix + offset);
        }
    }

    // As many lines as were there before are the same ones with other words in them.
    let mut line = 0;
    while line < after.len() {
        let from = line;
        while line < after.len() && out[line].is_none() {
            line += 1;
        }
        let first = from.checked_sub(1).and_then(|i| out[i]).map_or(0, |i| i + 1);
        let end = out.get(line).copied().flatten().unwrap_or(before.len());
        if line > from && end - first == line - from {
            for i in from..line {
                out[i] = Some(first + i - from);
            }
        }
        line += 1;
    }
    out
}

/// Reads a document file from disk, detecting encoding, BOM, line ending, and NUL bytes.
pub fn read_document_file(path: &Path) -> Result<LoadedFile, EditorError> {
    let bytes = bytes_of(path)?;
    let stamp = FileStamp::from_path(path);
    let (disk_text, encoding) = decode_owned(bytes, path)?;
    legacy::remember(path, encoding.legacy());
    Ok(LoadedFile::new(disk_text, encoding, stamp))
}

/// [`read_document_file`] for a file whose encoding is known already, with the text it had then. The bytes of an encoding from
/// before Unicode don't tell which one it is, so it stays that one.
pub fn read_again(path: &Path, encoding: TextEncoding, known: Option<&str>) -> Result<LoadedFile, EditorError> {
    let bytes = bytes_of(path)?;
    let stamp = FileStamp::from_path(path);
    if let TextEncoding::Legacy(old) = encoding
        && let Some(text) = legacy::decode(&bytes, old)
        && (known == Some(text.as_str()) || bytes.is_ascii() || std::str::from_utf8(&bytes).is_err())
    {
        return Ok(LoadedFile::new(text, encoding, stamp));
    }
    let (disk_text, encoding) = decode_owned(bytes, path)?;
    legacy::remember(path, encoding.legacy());
    Ok(LoadedFile::new(disk_text, encoding, stamp))
}

/// Reads a file in the encoding that somebody chose, and says whether some of its bytes have no character in it.
pub fn read_as(path: &Path, encoding: TextEncoding) -> Result<(LoadedFile, bool), EditorError> {
    let bytes = bytes_of(path)?;
    let stamp = FileStamp::from_path(path);
    let exact = match encoding {
        TextEncoding::Legacy(old) => legacy::decode(&bytes, old),
        _ => std::str::from_utf8(&bytes).ok().map(str::to_owned),
    };
    let lost = exact.is_none();
    legacy::remember(path, encoding.legacy());
    let text = exact.unwrap_or_else(|| match encoding {
        TextEncoding::Legacy(old) => legacy::decode_lossy(&bytes, old),
        _ => String::from_utf8_lossy(&bytes).into_owned(),
    });
    Ok((LoadedFile::new(text, encoding, stamp), lost))
}

fn bytes_of(path: &Path) -> Result<Vec<u8>, EditorError> {
    if !path.exists() {
        return Err(EditorError::NotFound(path.to_path_buf()));
    }
    fs::read(path).map_err(|source| EditorError::Io {
        path: path.to_path_buf(),
        source,
    })
}

/// A file that is no text in any encoding Hex reads, for opening it anyway: what
/// cannot be read is replaced, so the text no longer holds the file's bytes. `None` for any
/// other file.
pub fn read_binary_lossy(path: &Path) -> Option<LoadedFile> {
    let bytes = fs::read(path).ok()?;
    if decode_bytes(&bytes, path).is_ok() {
        return None;
    }
    let disk_text = String::from_utf8_lossy(&bytes).into_owned();
    let line_ending = detect_line_ending(&disk_text);
    let (disk_text, text) = both_texts(disk_text);
    Some(LoadedFile {
        line_ending,
        disk_text,
        text,
        encoding: TextEncoding::Utf8,
        contains_nul: true,
        stamp: FileStamp::from_path(path),
    })
}

/// Atomically writes `bytes` to `path` via a synced temp file in the destination directory.
/// Follows symbolic links so saves replace the link target rather than the link itself.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), EditorError> {
    write_and_put(path, bytes, true, |_| Ok(true)).map(drop)
}

/// A durable atomic write that checks the destination after syncing the temporary file and before replacing it.
pub(crate) fn write_atomic_if(
    path: &Path,
    bytes: &[u8],
    can_replace: impl FnOnce(&Path) -> std::io::Result<bool>,
) -> Result<bool, EditorError> {
    write_and_put(path, bytes, true, can_replace)
}

/// As [`write_atomic`], without waiting until the disk really has it, which takes seconds on one that is busy. For what
/// Hex notes for itself: the file is whole whatever happens to Hex, and only a power cut may take the last of it.
pub fn write_note(path: &Path, bytes: &[u8]) -> Result<(), EditorError> {
    write_and_put(path, bytes, false, |_| Ok(true)).map(drop)
}

fn write_and_put(
    path: &Path,
    bytes: &[u8],
    flush: bool,
    can_replace: impl FnOnce(&Path) -> std::io::Result<bool>,
) -> Result<bool, EditorError> {
    let target = resolve_write_target(path)?;
    let parent = parent_of(&target)?;
    fs::create_dir_all(parent).map_err(|source| not_written(parent, source))?;
    let temp = write_beside(parent, &target, bytes, flush).map_err(|source| not_written(parent, source))?;
    match can_replace(&target) {
        Ok(true) => put(&temp, &target).map(|()| true),
        decision => {
            let _ = fs::remove_file(temp);
            decision.map_err(|source| not_written(&target, source))
        }
    }
}

fn not_written(path: &Path, source: std::io::Error) -> EditorError {
    let path = path.to_path_buf();
    match source.kind() {
        std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::ReadOnlyFilesystem => EditorError::NotWritable { path, source },
        _ => EditorError::Io { path, source },
    }
}

fn parent_of(target: &Path) -> Result<&Path, EditorError> {
    target.parent().ok_or_else(|| EditorError::Io {
        path: target.to_path_buf(),
        source: std::io::Error::new(std::io::ErrorKind::InvalidInput, "the path has no parent folder"),
    })
}

/// Writes a new file with a name of its own into a folder, for it to become `target`.
fn write_beside(folder: &Path, target: &Path, bytes: &[u8], flush: bool) -> std::io::Result<PathBuf> {
    let seq = TEMP_SAVE_SEQ.fetch_add(1, Ordering::Relaxed);
    let temp = folder.join(format!(".hex-save-{}-{seq}.tmp", std::process::id()));
    let written = (|| {
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        // What only its owner may read isn't open to others for a moment either.
        #[cfg(unix)]
        if let Ok(old) = fs::metadata(target) {
            use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
            options.mode(old.mode() & 0o777);
        }
        let mut file = options.open(&temp)?;
        file.write_all(bytes)?;
        if flush { file.sync_all() } else { Ok(()) }
    })();
    if let Err(why) = written {
        let _ = fs::remove_file(&temp);
        return Err(why);
    }
    #[cfg(not(unix))]
    let _ = target;
    Ok(temp)
}

/// Gives what was written the name of its file.
fn put(temp: &Path, target: &Path) -> Result<(), EditorError> {
    keep_rights(temp, target).and_then(|()| fs::rename(temp, target)).map_err(|source| {
        let _ = fs::remove_file(temp);
        not_written(target, source)
    })
}

/// Windows refuses to replace a file that is write-protected. Linux and macOS only ask whether the folder may be written, so it is
/// checked here. The new file gets the rights, the group and the owner of the old one there, or a script could no longer be run after
/// it was saved. Only the administrator can give a file to somebody else, and a group has to be one of the user's.
#[cfg(unix)]
fn keep_rights(temp: &Path, target: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt, chown};
    let Some(old) = fs::metadata(target).ok().filter(fs::Metadata::is_file) else { return Ok(()) };
    if let Err(why) = fs::OpenOptions::new().write(true).open(target)
        && matches!(why.kind(), std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::ReadOnlyFilesystem)
    {
        return Err(why);
    }
    let new = fs::metadata(temp)?;
    if new.uid() != old.uid() {
        let _ = chown(temp, Some(old.uid()), None);
    }
    let mut mode = old.mode() & 0o777;
    if new.gid() != old.gid() && chown(temp, None, Some(old.gid())).is_err() {
        // Another group gets no more than everybody has.
        mode = mode & 0o707 | (mode & mode << 3 & 0o070);
    }
    // Some disks know no rights. The text is worth more than those.
    let _ = fs::set_permissions(temp, fs::Permissions::from_mode(mode));
    Ok(())
}

#[cfg(not(unix))]
#[allow(clippy::unnecessary_wraps)]
fn keep_rights(_temp: &Path, _target: &Path) -> std::io::Result<()> {
    Ok(())
}

/// What a file will hold, already on the disk under another name. The writing, which a busy disk can hold up for many
/// seconds, is done on another thread that way, and the window only gives it its name. One that isn't used goes away.
#[derive(Debug)]
pub struct Prepared {
    temp: Option<PathBuf>,
    target: PathBuf,
    bytes: Vec<u8>,
}

impl Prepared {
    pub fn write(path: &Path, bytes: Vec<u8>) -> Result<Self, EditorError> {
        let target = resolve_write_target(path)?;
        // A folder that isn't there yet is only made with the file. Until then the text waits in the next one above it.
        let folder = target.ancestors().skip(1).find(|folder| folder.is_dir()).map_or_else(|| parent_of(&target), Ok)?;
        let temp = write_beside(folder, &target, &bytes, true).map_err(|source| not_written(folder, source))?;
        Ok(Self { temp: Some(temp), target, bytes })
    }

    /// Writes many at the same time, as the disk then waits only once. What can't be written is left out.
    pub fn all(files: Vec<(PathBuf, Vec<u8>)>) -> Vec<Self> {
        const AT_ONCE: usize = 8;
        let threads = files.len().min(AT_ONCE);
        let files = std::sync::Mutex::new(files.into_iter());
        let next = || files.lock().unwrap_or_else(std::sync::PoisonError::into_inner).next();
        let work = || std::iter::from_fn(&next).filter_map(|(path, bytes)| Self::write(&path, bytes).ok()).collect::<Vec<_>>();
        std::thread::scope(|scope| {
            let threads: Vec<_> = (0..threads).map(|_| scope.spawn(work)).collect();
            threads.into_iter().flat_map(|thread| thread.join().unwrap_or_default()).collect()
        })
    }

    /// Writes a file, with the one of `ready` that holds just this if there is one.
    pub fn put(ready: &mut Vec<Self>, path: &Path, bytes: &[u8]) -> Result<(), EditorError> {
        let target = resolve_write_target(path)?;
        let Some(at) = ready.iter().position(|it| it.target == target && it.bytes == bytes) else {
            return write_atomic(path, bytes);
        };
        let mut it = ready.swap_remove(at);
        let parent = parent_of(&target)?;
        fs::create_dir_all(parent).map_err(|source| not_written(parent, source))?;
        match it.temp.take() {
            Some(temp) => put(&temp, &target),
            None => write_atomic(path, bytes),
        }
    }
}

impl Drop for Prepared {
    fn drop(&mut self) {
        if let Some(temp) = self.temp.take() {
            let _ = fs::remove_file(temp);
        }
    }
}

fn resolve_write_target(path: &Path) -> Result<PathBuf, EditorError> {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|source| EditorError::Io {
                path: path.to_path_buf(),
                source,
            })?
            .join(path)
    };
    let is_link = |path: &Path| fs::symlink_metadata(path).is_ok_and(|about| about.file_type().is_symlink());
    if !is_link(&absolute) {
        return Ok(absolute);
    }
    if let Ok(resolved) = fs::canonicalize(&absolute) {
        return Ok(resolved);
    }
    // The file that the link names isn't there yet. It is made, and the link stays.
    const MOST_LINKS: usize = 40;
    let mut target = absolute;
    for _ in 0..MOST_LINKS {
        let next = fs::read_link(&target).map_err(|source| not_written(&target, source))?;
        target = parent_of(&target)?.join(next);
        if !is_link(&target) {
            return Ok(target);
        }
    }
    Err(EditorError::Io { path: target, source: std::io::Error::other("the link leads back to itself") })
}

/// Platform-aware path equality (case-insensitive, slash-normalized, and junction/symlink-aware
/// on Windows so LSP servers returning canonical paths still match editor tabs).
pub fn paths_equal(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    #[cfg(windows)]
    {
        let norm = |p: &Path| {
            let s = p.to_string_lossy().replace('/', "\\");
            let stripped = s.strip_prefix("\\\\?\\").unwrap_or(&s);
            stripped.to_ascii_lowercase()
        };
        if norm(a) == norm(b) {
            return true;
        }
        // Handle Windows junctions/symlinks (e.g. `hidl.exe lsp` calling `fs::canonicalize`).
        // Guard with filename equality so non-matching pairs never hit the filesystem.
        let same_name = matches!(
            (a.file_name(), b.file_name()),
            (Some(fa), Some(fb)) if fa.eq_ignore_ascii_case(fb)
        );
        if same_name && let (Ok(ca), Ok(cb)) = (fs::canonicalize(a), fs::canonicalize(b)) {
            return norm(&ca) == norm(&cb);
        }
        false
    }
    #[cfg(not(windows))]
    {
        let norm = |p: &Path| fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        norm(a) == norm(b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_another_thread_wrote_only_gets_its_name() {
        let folder = std::env::temp_dir().join(format!("hex-prepared-{}", std::process::id()));
        let (old, new) = (folder.join("old.txt"), folder.join("deep/er/new.txt"));
        fs::create_dir_all(&folder).unwrap();
        fs::write(&old, "old").unwrap();
        let names = || {
            let mut names: Vec<_> = fs::read_dir(&folder).unwrap().map(|it| it.unwrap().file_name().into_string().unwrap()).collect();
            names.sort();
            names
        };
        let mut ready = Prepared::all(vec![(old.clone(), b"one".to_vec()), (new.clone(), b"two".to_vec())]);
        assert_eq!((ready.len(), fs::read_to_string(&old).unwrap().as_str(), new.exists()), (2, "old", false));
        // Nothing is made in the project that an undo would have to know of.
        assert_eq!(names().iter().filter(|name| !name.starts_with(".hex-save-")).collect::<Vec<_>>(), ["old.txt"]);
        let held = ready.iter().find(|it| it.bytes == b"one").and_then(|it| it.temp.clone()).unwrap();
        Prepared::put(&mut ready, &old, b"one").unwrap();
        Prepared::put(&mut ready, &new, b"two").unwrap();
        assert!(ready.is_empty() && !held.exists());
        assert_eq!((fs::read_to_string(&old).unwrap().as_str(), fs::read_to_string(&new).unwrap().as_str()), ("one", "two"));
        // Another text than the one that waits is written, and what isn't used goes away.
        let mut ready = Prepared::all(vec![(old.clone(), b"three".to_vec())]);
        Prepared::put(&mut ready, &old, b"four").unwrap();
        assert_eq!((ready.len(), fs::read_to_string(&old).unwrap().as_str()), (1, "four"));
        drop(ready);
        assert_eq!(names(), ["deep", "old.txt"]);
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_write_protected_file_stays_as_it_is() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("a.txt");
        fs::write(&file, "old").unwrap();
        let protect = |on: bool| {
            let mut rights = fs::metadata(&file).unwrap().permissions();
            #[allow(clippy::permissions_set_readonly_false)]
            rights.set_readonly(on);
            fs::set_permissions(&file, rights).unwrap();
        };
        protect(true);
        assert!(matches!(write_atomic(&file, b"new"), Err(EditorError::NotWritable { path, .. }) if path == file));
        assert_eq!((fs::read_to_string(&file).unwrap().as_str(), fs::read_dir(folder.path()).unwrap().count()), ("old", 1));
        protect(false);
        write_atomic(&file, b"new").unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "new");
    }

    #[cfg(unix)]
    #[test]
    fn a_script_can_still_be_run_after_it_was_saved() {
        use std::os::unix::fs::PermissionsExt;
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("run.sh");
        fs::write(&file, "old").unwrap();
        for mode in [0o755, 0o600] {
            fs::set_permissions(&file, fs::Permissions::from_mode(mode)).unwrap();
            write_atomic(&file, b"new").unwrap();
            assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o777, mode);
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_link_stays_a_link_and_its_file_is_written() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let folder = tempfile::tempdir().unwrap();
        let at = |name: &str| folder.path().join(name);
        fs::create_dir(at("real")).unwrap();
        fs::write(at("real/a.sh"), "old").unwrap();
        fs::set_permissions(at("real/a.sh"), fs::Permissions::from_mode(0o700)).unwrap();
        symlink("real/a.sh", at("a.sh")).unwrap();
        symlink("a.sh", at("again.sh")).unwrap();
        // The file of this one isn't there yet.
        symlink("real/new.sh", at("new.sh")).unwrap();
        for name in ["a.sh", "again.sh", "new.sh"] {
            write_atomic(&at(name), name.as_bytes()).unwrap();
            assert_eq!(fs::read_to_string(at(name)).unwrap(), name);
            assert!(fs::symlink_metadata(at(name)).unwrap().is_symlink(), "{name}");
        }
        assert_eq!(fs::read_to_string(at("real/a.sh")).unwrap(), "again.sh");
        assert_eq!(fs::metadata(at("real/a.sh")).unwrap().permissions().mode() & 0o777, 0o700);
        assert_eq!(fs::read_dir(at("real")).unwrap().count(), 2, "nothing is left beside them");
        symlink("round.sh", at("round.sh")).unwrap();
        assert!(write_atomic(&at("round.sh"), b"text").is_err());
    }
}
