//! Explorer file operations, clipboard, reversible trash, and undo stack.
//! Ported from `Hex.Core.HexTrash`, `Hex.Dawn.HexExplorer.Files`, and `Hex.Dawn.HexExplorer.Clipboard`.

use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::workspace::paths::{
    file_name_str, file_stem_dotnet, free_name, full_path, is_fs_root, is_plain_name, is_under,
    path_key, paths_same, trim_trailing_sep,
};

/// Result of moving or copying one item during paste/drop/transfer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransferResult {
    pub from: PathBuf,
    pub to: Option<PathBuf>,
    pub error: Option<String>,
}

/// Record of a file or directory moved to trash so it can be restored cleanly.
///
/// An item the operating system's own trash took (the Windows Recycle Bin) has an empty
/// `trashed` path: the system's Restore brings it back, not Hex's undo stack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrashRecord {
    pub original: PathBuf,
    pub trashed: PathBuf,
    pub info_file: Option<PathBuf>,
    pub is_dir: bool,
}

impl TrashRecord {
    /// Whether the system's own trash (Recycle Bin) holds the item rather than Hex's trash folder.
    pub fn in_system_trash(&self) -> bool {
        self.trashed.as_os_str().is_empty()
    }
}

/// Reversible file action recorded on the workspace undo stack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UndoEntry {
    CreatedFile { path: PathBuf },
    CreatedDir { path: PathBuf },
    Renamed { from: PathBuf, to: PathBuf },
    Moved { from: PathBuf, to: PathBuf },
    Copied { dest: PathBuf },
    Trashed(TrashRecord),
}

impl UndoEntry {
    pub fn label(&self) -> &'static str {
        match self {
            Self::CreatedFile { .. } => "Create File",
            Self::CreatedDir { .. } => "Create Folder",
            Self::Renamed { .. } => "Rename",
            Self::Moved { .. } => "Move",
            Self::Copied { .. } => "Copy",
            Self::Trashed(_) => "Move to Trash",
        }
    }
}

/// Explorer-internal cut/copy clipboard matching `HexExplorer.Clipboard`.
#[derive(Debug, Clone, Default)]
pub struct FileClipboard {
    paths: Vec<PathBuf>,
    cut: bool,
}

impl FileClipboard {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.paths.is_empty()
    }

    pub fn is_cut(&self) -> bool {
        self.cut && !self.paths.is_empty()
    }

    pub fn paths(&self) -> &[PathBuf] {
        &self.paths
    }

    pub fn clear(&mut self) {
        self.paths.clear();
        self.cut = false;
    }

    pub fn can_paste(&self) -> bool {
        self.paths.iter().any(|p| p.exists())
    }

    pub fn is_cut_path(&self, path: &Path) -> bool {
        self.cut && self.paths.iter().any(|from| is_under(path, from))
    }

    pub(crate) fn set(&mut self, paths: &[PathBuf], cut: bool, workspace_roots: &[PathBuf]) {
        self.paths.clear();
        let mut unique: Vec<PathBuf> = Vec::new();
        let mut seen = BTreeSet::new();
        for p in paths {
            let full = trim_trailing_sep(&full_path(p));
            if seen.insert(path_key(&full)) {
                unique.push(full);
            }
        }
        unique.sort_by_key(|p| p.as_os_str().len());

        for candidate in unique {
            let is_root = workspace_roots.iter().any(|r| paths_same(r, &candidate));
            let covered_by_parent = self.paths.iter().any(|parent| is_under(&candidate, parent));
            if !is_root && !covered_by_parent {
                self.paths.push(candidate);
            }
        }
        self.cut = cut && !self.paths.is_empty();
    }

    pub(crate) fn remove_transferred(&mut self, moved: &Path) {
        self.paths.retain(|p| !paths_same(p, moved));
        if self.paths.is_empty() {
            self.cut = false;
        }
    }
}

/// True when a file is a leftover backup/reject/temp file (`.orig`, `.bak`, `.rej`, `.tmp`).
/// Matches C# `HexExplorer.IsLeftover`.
pub fn is_leftover(path: &Path) -> bool {
    let name = file_name_str(path);
    let (_, ext) = file_stem_dotnet(&name);
    matches!(
        ext.to_ascii_lowercase().as_str(),
        ".orig" | ".bak" | ".rej" | ".tmp"
    )
}

/// Guess the most likely extension for a new file in `folder`.
/// Matches C# `HexExplorer.GuessExtension`.
pub fn guess_extension(folder: &Path, last_made_extension: Option<&str>) -> String {
    let mut common: Option<String> = None;
    if let Ok(entries) = fs::read_dir(folder) {
        let mut counts: HashMap<String, usize> = HashMap::new();
        let mut seen = 0usize;
        for entry in entries.flatten() {
            seen += 1;
            if seen > 500 {
                break;
            }
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let name = file_name_str(&path);
            if name.is_empty() || name.starts_with('.') || is_leftover(&path) {
                continue;
            }
            let (_, ext) = file_stem_dotnet(&name);
            if ext.len() <= 1 {
                continue;
            }
            *counts.entry(ext.to_ascii_lowercase()).or_insert(0) += 1;
        }

        let mut best_count = 0usize;
        for (ext, count) in counts {
            if count > best_count
                || (count == best_count && common.as_deref().is_some_and(|c| ext.as_str() < c))
            {
                best_count = count;
                common = Some(ext);
            }
        }
    }

    if let Some(ext) = common {
        return ext;
    }
    match last_made_extension {
        Some(last) if last.len() > 1 && !last.eq_ignore_ascii_case(".hor") => last.to_string(),
        _ => ".txt".to_string(),
    }
}

/// Move a file or directory to a reversible trash location without permanent deletion.
///
/// - On Unix (non-macOS): uses freedesktop `$XDG_DATA_HOME/Trash` (or `$HOME/.local/share/Trash`)
///   with `files/` and `info/<name>.trashinfo` written before the move.
/// - On macOS: moves into `$HOME/.Trash`.
/// - On Windows: moves into `%LOCALAPPDATA%\Hex\Trash` with `files/` and `info/<name>.trashinfo`
///   (pure `std`, zero `unsafe`; native `SHFileOperationW` Recycle Bin requires host FFI or a crate).
pub(crate) fn move_to_trash(path: &Path) -> io::Result<TrashRecord> {
    let full = trim_trailing_sep(&full_path(path));
    if fs::symlink_metadata(&full).is_err() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("there is no {}", full.display()),
        ));
    }
    if is_fs_root(&full) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "cannot move a filesystem root to trash",
        ));
    }

    let is_dir = full.is_dir();
    let (trash_files, trash_info) = trash_directories()?;
    fs::create_dir_all(&trash_files)?;
    if let Some(info_dir) = &trash_info {
        fs::create_dir_all(info_dir)?;
    }

    let base_name = file_name_str(&full);
    let (stem, ext) = file_stem_dotnet(&base_name);
    let mut dest = trash_files.join(&base_name);
    let mut number = 2usize;
    while dest.exists()
        || trash_info.as_ref().is_some_and(|dir| {
            dir.join(format!("{}.trashinfo", file_name_str(&dest)))
                .exists()
        })
    {
        dest = trash_files.join(format!("{stem} {number}{ext}"));
        number += 1;
    }

    // Write .trashinfo before moving so a trashed item always has restore metadata.
    let info_file = if let Some(info_dir) = trash_info {
        let info_path = info_dir.join(format!("{}.trashinfo", file_name_str(&dest)));
        let encoded = percent_encode_path(&full);
        let stamp = deletion_timestamp();
        let contents = format!("[Trash Info]\nPath={encoded}\nDeletionDate={stamp}\n");
        fs::write(&info_path, contents)?;
        Some(info_path)
    } else {
        None
    };

    if let Err(rename_err) = fs::rename(&full, &dest) {
        // Cross-device fallback: copy into trash, verify, then remove original.
        if let Err(copy_err) = copy_on_disk(&full, &dest) {
            let _ = remove_created(&dest, is_dir);
            if let Some(info) = &info_file {
                let _ = fs::remove_file(info);
            }
            return Err(io::Error::new(
                copy_err.kind(),
                format!("failed to move to trash ({rename_err}); copy fallback failed: {copy_err}"),
            ));
        }
        if let Err(remove_err) = remove_original(&full, is_dir) {
            let _ = remove_created(&dest, is_dir);
            if let Some(info) = &info_file {
                let _ = fs::remove_file(info);
            }
            return Err(remove_err);
        }
    }

    Ok(TrashRecord {
        original: full,
        trashed: dest,
        info_file,
        is_dir,
    })
}

/// Puts a file or folder in the Windows Recycle Bin, the shell's own delete that can be undone
/// from Explorer (what C# `HexTrash.Discard` does with `SHFileOperationW`). The crate forbids
/// `unsafe`, so the same shell call is made through Windows PowerShell's `Microsoft.VisualBasic`
/// file system, the path passed in an environment variable so no quoting can change it.
#[cfg(windows)]
pub(crate) fn recycle_on_system(path: &Path) -> io::Result<()> {
    const SCRIPT: &str = "$ErrorActionPreference = 'Stop'; \
        Add-Type -AssemblyName Microsoft.VisualBasic; \
        $p = $env:HEX_RECYCLE_PATH; \
        if (Test-Path -LiteralPath $p -PathType Container) { \
        [Microsoft.VisualBasic.FileIO.FileSystem]::DeleteDirectory($p, 'OnlyErrorDialogs', 'SendToRecycleBin') } \
        else { [Microsoft.VisualBasic.FileIO.FileSystem]::DeleteFile($p, 'OnlyErrorDialogs', 'SendToRecycleBin') }";

    let output = horizon_tooling::process::hidden("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            SCRIPT,
        ])
        .env("HEX_RECYCLE_PATH", path)
        .output()?;
    if output.status.success() {
        return Ok(());
    }
    let why = String::from_utf8_lossy(&output.stderr);
    Err(io::Error::other(format!(
        "Windows wouldn't put it in the Recycle Bin ({})",
        why.lines().next().unwrap_or("no reason given").trim()
    )))
}

/// No system trash is reachable without `unsafe` or a platform crate off Windows; Hex's own
/// trash folder (freedesktop layout, `~/.Trash` on macOS) takes the item instead.
#[cfg(not(windows))]
pub(crate) fn recycle_on_system(_path: &Path) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "no system trash",
    ))
}

/// Restore a previously trashed item back to its original path without overwriting existing files.
pub(crate) fn restore_from_trash(record: &TrashRecord) -> io::Result<()> {
    if !record.trashed.exists() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!(
                "trashed item no longer exists: {}",
                record.trashed.display()
            ),
        ));
    }
    if record.original.exists() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!(
                "cannot restore because '{}' already exists",
                record.original.display()
            ),
        ));
    }
    if let Some(parent) = record.original.parent() {
        fs::create_dir_all(parent)?;
    }

    if let Err(_rename_err) = fs::rename(&record.trashed, &record.original) {
        if let Err(copy_err) = copy_on_disk(&record.trashed, &record.original) {
            let _ = remove_created(&record.original, record.is_dir);
            return Err(copy_err);
        }
        remove_original(&record.trashed, record.is_dir)?;
    }

    if let Some(info) = &record.info_file {
        let _ = fs::remove_file(info);
    }
    Ok(())
}

fn trash_directories() -> io::Result<(PathBuf, Option<PathBuf>)> {
    if cfg!(windows) {
        // A test that deletes files must not fill the user's trash.
        let base = std::env::var_os("LOCALAPPDATA")
            .filter(|_| !crate::profile::in_test_run())
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::temp_dir().join("hex-trash"))
            .join("HexRS")
            .join("Trash");
        Ok((base.join("files"), Some(base.join("info"))))
    } else if cfg!(target_os = "macos") {
        let home = std::env::var_os("HOME").map(PathBuf::from).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "HOME environment variable is not set",
            )
        })?;
        Ok((home.join(".Trash"), None))
    } else {
        let data_home = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::NotFound,
                    "neither XDG_DATA_HOME nor HOME is set",
                )
            })?;
        let base = data_home.join("Trash");
        Ok((base.join("files"), Some(base.join("info"))))
    }
}

fn remove_created(path: &Path, is_dir: bool) -> io::Result<()> {
    if !path.exists() {
        return Ok(());
    }
    if is_dir {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
}

fn remove_original(path: &Path, is_dir: bool) -> io::Result<()> {
    if is_dir {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
}

fn percent_encode_path(path: &Path) -> String {
    let raw = path.to_string_lossy().replace('\\', "/");
    let mut out = String::with_capacity(raw.len());
    for byte in raw.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'-' | b'_' | b'.' | b'~' | b':') {
            out.push(byte as char);
        } else {
            out.push('%');
            out.push(hex_digit(byte >> 4));
            out.push(hex_digit(byte & 0x0F));
        }
    }
    out
}

fn hex_digit(nibble: u8) -> char {
    match nibble {
        0..=9 => (b'0' + nibble) as char,
        _ => (b'A' + (nibble - 10)) as char,
    }
}

fn deletion_timestamp() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    // Civil date/time (UTC) formatted as YYYY-MM-DDTHH:MM:SS without external date crates.
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hour = rem / 3_600;
    let minute = (rem % 3_600) / 60;
    let second = rem % 60;
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}")
}

/// Howard Hinnant's civil-from-days algorithm.
fn civil_from_days(days_since_epoch: i64) -> (i64, u32, u32) {
    let z = days_since_epoch + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    (year, m as u32, d as u32)
}

/// Copy a file or directory recursively, refusing symlinks/reparse points.
/// Matches C# `HexExplorer.CopyOnDisk`.
pub(crate) fn copy_on_disk(from: &Path, to: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(from)?;
    if meta.file_type().is_symlink() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Recursive copies do not follow symbolic links.",
        ));
    }
    if meta.is_dir() && is_under(to, from) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "A folder cannot be copied into itself.",
        ));
    }
    if meta.is_file() {
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(from, to)?;
        Ok(())
    } else if meta.is_dir() {
        copy_dir_recursive(from, to)
    } else {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            format!("unsupported file type: {}", from.display()),
        ))
    }
}

fn copy_dir_recursive(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let src = entry.path();
        let meta = fs::symlink_metadata(&src)?;
        if meta.file_type().is_symlink() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Recursive copies do not follow symbolic links.",
            ));
        }
        let dst = to.join(entry.file_name());
        if meta.is_dir() {
            copy_dir_recursive(&src, &dst)?;
        } else if meta.is_file() {
            fs::copy(&src, &dst)?;
        }
    }
    Ok(())
}

/// Move a file or directory to a target path that does not already exist.
pub(crate) fn move_on_disk(from: &Path, to: &Path) -> io::Result<()> {
    if fs::symlink_metadata(from).is_err() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("there is no {}", from.display()),
        ));
    }
    // `readme.md` becomes `README.md` though Windows finds it under both names.
    let is_itself = paths_same(from, to);
    if to.exists() && !is_itself {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("'{}' already exists.", file_name_str(to)),
        ));
    }
    if is_itself {
        return fs::rename(from, to);
    }
    if from.is_dir() && is_under(to, from) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "A folder cannot be moved into itself.",
        ));
    }
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent)?;
    }

    if let Err(_rename_err) = fs::rename(from, to) {
        let is_dir = from.is_dir();
        if let Err(copy_err) = copy_on_disk(from, to) {
            let _ = remove_created(to, is_dir);
            return Err(copy_err);
        }
        remove_original(from, is_dir)?;
    }
    Ok(())
}

/// Transfer a batch of sources into `into` (copy or move), matching `HexExplorer.Transfer`.
pub(crate) fn transfer_paths(sources: &[PathBuf], into: &Path, cut: bool) -> Vec<TransferResult> {
    let dest_dir = full_path(into);
    let mut results = Vec::with_capacity(sources.len());

    for source in sources {
        let from = trim_trailing_sep(&full_path(source));
        let outcome = (|| -> io::Result<PathBuf> {
            if !dest_dir.is_dir() {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("destination folder does not exist: {}", dest_dir.display()),
                ));
            }
            if cut
                && from
                    .parent()
                    .is_some_and(|parent| paths_same(parent, &dest_dir))
            {
                return Ok(from.clone());
            }
            if from.is_dir() && is_under(&dest_dir, &from) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "A folder cannot be transferred into itself.",
                ));
            }
            let target = free_name(&dest_dir, &file_name_str(&from));
            if cut {
                move_on_disk(&from, &target)?;
            } else {
                copy_on_disk(&from, &target)?;
            }
            Ok(target)
        })();

        match outcome {
            Ok(to) => results.push(TransferResult {
                from,
                to: Some(to),
                error: None,
            }),
            Err(err) => results.push(TransferResult {
                from,
                to: None,
                error: Some(err.to_string()),
            }),
        }
    }

    results
}

/// Split a relative typed path (e.g. `"sub/Tool.rs"`) into validated path segments.
pub(crate) fn parse_typed_segments(typed: &str) -> io::Result<Vec<String>> {
    let trimmed = typed.trim();
    let normalized = trimmed.replace('\\', "/");
    let parts: Vec<String> = normalized
        .split('/')
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    if parts.is_empty() || !parts.iter().all(|p| is_plain_name(p)) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("invalid name '{trimmed}'"),
        ));
    }
    Ok(parts)
}
