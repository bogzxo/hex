//! Unsaved buffer crash/hot-exit recovery matching C# `HexBackups.cs` and `DawnScene.Backups.cs`.
//!
//! Writes backup files (`<folder>/<key>.hor`) strictly via caller-supplied paths and
//! [`SettingsStorage`]. Never writes over real user files on disk.

use super::session::SessionError;
use crate::editor::{Editor, EditorError, NUL_DISPLAY_CHAR};
use horizon_ui::settings::SettingsStorage;
use std::{
    collections::HashMap,
    io,
    path::{Path, PathBuf},
};

pub const BACKUP_HEADER: &str = "// hex backup of ";
pub const BACKUP_UNTITLED: &str = "untitled:";
pub const BACKUP_EVERY_SECS: f32 = 2.0;

/// One recovered backup entry read from a backup `.hor` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupEntry {
    pub key: String,
    /// Original file path on disk, or `None` for an untitled buffer.
    pub path: Option<PathBuf>,
    pub name: String,
    pub text: String,
    pub backup_file: PathBuf,
}

/// Summary returned when restoring unsaved buffer backups into [`Editor`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BackupRestoreReport {
    pub restored: Vec<String>,
    pub skipped_clean: usize,
    /// Backups of files written after the backup was (a checkout, another editor): what the file
    /// has now is newer than what was lost and is never written over by it.
    pub skipped_newer: usize,
    pub failed: Vec<(String, String)>,
}

/// Whether `file` was written after `backup` was (`File.GetLastWriteTimeUtc(path) > ...(backup.File)`).
/// A time that can't be read says no, so a backup is never dropped for a file that can't be asked.
fn written_after(file: &Path, backup: &Path) -> bool {
    let modified = |path: &Path| std::fs::metadata(path).and_then(|m| m.modified());
    matches!((modified(file), modified(backup)), (Ok(file), Ok(backup)) if file > backup)
}

/// `text` with the line ends and the NULs as a tab shows them.
fn as_shown(text: &str) -> String {
    text.replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\0', &NUL_DISPLAY_CHAR.to_string())
}

/// Deterministic portable backup file stem matching `HexBackups.KeyOf`.
///
/// Uses FNV-1a 64-bit hex so no extra cryptographic crate is needed.
pub fn backup_key_of(path: Option<&Path>, name: &str) -> String {
    match path {
        None => {
            let stem: String = name.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
            let hash = fnv1a_64(name.as_bytes());
            let tag = format!("{:08x}", (hash >> 32) as u32);
            if stem.is_empty() {
                format!("untitled-{tag}")
            } else {
                format!("untitled-{stem}-{tag}")
            }
        }
        Some(p) => {
            let normalized = p.to_string_lossy().replace('\\', "/").to_ascii_lowercase();
            let hash = fnv1a_64(normalized.as_bytes());
            format!("{hash:016x}")
        }
    }
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Formats a backup `.hor` file payload with the C# `// hex backup of ` header line.
pub fn format_backup_text(path: Option<&Path>, name: &str, text: &str) -> String {
    let target = match path {
        None => format!("{BACKUP_UNTITLED}{name}"),
        Some(p) => p.to_string_lossy().replace('\\', "/"),
    };
    format!("{BACKUP_HEADER}{target}\n{text}")
}

/// Parses a single backup `.hor` file payload. Returns `None` if header is missing/invalid.
pub fn parse_backup_text(raw: &str, backup_file: PathBuf) -> Option<BackupEntry> {
    let rest = raw.strip_prefix(BACKUP_HEADER)?;
    let nl = rest.find('\n')?;
    let target = rest[..nl].trim_end_matches('\r');
    let text = rest[nl + 1..].to_string();
    let (path, name) = if let Some(untitled_name) = target.strip_prefix(BACKUP_UNTITLED) {
        (None, untitled_name.to_string())
    } else {
        let p = PathBuf::from(target);
        let stem = p
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(target)
            .to_string();
        (Some(p), stem)
    };
    let key = backup_key_of(path.as_deref(), &name);
    Some(BackupEntry {
        key,
        path,
        name,
        text,
        backup_file,
    })
}

/// Result of [`UnsavedBackups::retarget`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackupRetarget {
    /// The unsaved text now lives in the backup of the new path; the old one was removed.
    Moved,
    /// The tab is clean at its new path, so the obsolete old backup was dropped.
    Dropped,
    /// No backup existed for the old path (or backups are not attached): nothing to migrate.
    Untracked,
    /// The old backup stays untouched (reason is non-secret text).
    Kept(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SeenTab {
    version: u64,
    dirty: bool,
    name: String,
    text_len: usize,
}

/// Manages incremental unsaved buffer snapshots without touching real user files.
#[derive(Debug, Default)]
pub struct UnsavedBackups {
    folder: Option<PathBuf>,
    written_keys: HashMap<String, String>,
    seen: HashMap<String, SeenTab>,
}

impl UnsavedBackups {
    pub fn new(folder: Option<PathBuf>) -> Self {
        Self {
            folder,
            written_keys: HashMap::new(),
            seen: HashMap::new(),
        }
    }

    pub fn folder(&self) -> Option<&Path> {
        self.folder.as_deref()
    }

    pub fn set_folder(&mut self, folder: Option<PathBuf>) {
        self.folder = folder;
    }

    pub fn has(&self, path: Option<&Path>, name: &str) -> bool {
        self.written_keys.contains_key(&backup_key_of(path, name))
    }

    pub fn backup_file_for(&self, path: Option<&Path>, name: &str) -> Option<PathBuf> {
        let folder = self.folder.as_ref()?;
        Some(folder.join(format!("{}.hor", backup_key_of(path, name))))
    }

    /// Writes a backup snapshot unless the exact same text was already persisted.
    /// Returns `Ok(true)` if a write occurred.
    pub fn keep(
        &mut self,
        storage: &dyn SettingsStorage,
        path: Option<&Path>,
        name: &str,
        text: &str,
    ) -> Result<bool, SessionError> {
        let Some(file) = self.backup_file_for(path, name) else {
            return Ok(false);
        };
        let key = backup_key_of(path, name);
        if self.written_keys.get(&key).is_some_and(|last| last == text) {
            return Ok(false);
        }
        let payload = format_backup_text(path, name, text);
        storage.write(&file, &payload)?;
        self.written_keys.insert(key, text.to_string());
        Ok(true)
    }

    /// Removes a document's backup after save or explicit discard.
    pub fn drop_backup(
        &mut self,
        path: Option<&Path>,
        name: &str,
        remove_file: &dyn Fn(&Path) -> io::Result<()>,
    ) {
        let key = backup_key_of(path, name);
        self.seen.remove(&key);
        let existed = self.written_keys.remove(&key).is_some();
        if let Some(folder) = &self.folder {
            let file = folder.join(format!("{key}.hor"));
            if existed || file.exists() {
                let _ = remove_file(&file);
            }
        }
    }

    /// Scans all open tabs in [`Editor`], saving dirty ones and dropping backups for clean ones.
    /// Returns the number of backup files written.
    pub fn sync_editor(
        &mut self,
        editor: &Editor,
        storage: &dyn SettingsStorage,
        remove_file: &dyn Fn(&Path) -> io::Result<()>,
    ) -> usize {
        if self.folder.is_none() {
            return 0;
        }
        let mut writes = 0usize;
        for tab in editor.tabs() {
            let path = tab.path();
            let name = tab.name();
            let key = backup_key_of(path, name);
            let dirty = tab.is_dirty();
            let version = tab.document().version();
            let text_len = tab.document().text().len();
            let state = SeenTab {
                version,
                dirty,
                name: name.to_string(),
                text_len,
            };
            if self.seen.get(&key).is_some_and(|prev| prev == &state) {
                continue;
            }
            self.seen.insert(key.clone(), state);

            if dirty {
                let text = tab.document().text();
                if matches!(self.keep(storage, path, name, &text), Ok(true)) {
                    writes += 1;
                }
            } else if self.written_keys.contains_key(&key) {
                self.drop_backup(path, name, remove_file);
            }
        }
        writes
    }

    /// Moves a document's crash-recovery backup to its new path after `Editor::retarget_path`
    /// succeeded for `old_path -> new_path`.
    ///
    /// Safety rules (no recoverable text is ever dropped):
    /// - the old backup file is removed only **after** the new one was written successfully;
    /// - a failed write keeps the old backup untouched ([`BackupRetarget::Kept`]);
    /// - the live tab text (not the possibly 2 s old backup) is what lands in the new backup;
    /// - a clean tab simply drops the old backup, since nothing is unsaved any more;
    /// - when no tab is open at `new_path` (the retarget never happened) nothing changes.
    pub fn retarget(
        &mut self,
        editor: &Editor,
        storage: &dyn SettingsStorage,
        old_path: &Path,
        new_path: &Path,
        remove_file: &dyn Fn(&Path) -> io::Result<()>,
    ) -> BackupRetarget {
        let Some(folder) = self.folder.clone() else {
            return BackupRetarget::Untracked;
        };
        let old_key = backup_key_of(Some(old_path), "");
        let new_key = backup_key_of(Some(new_path), "");
        let old_file = folder.join(format!("{old_key}.hor"));
        let had_old = self.written_keys.contains_key(&old_key) || storage.exists(&old_file);

        let Some(index) = editor.index_of_path(new_path) else {
            return if had_old {
                BackupRetarget::Kept("no open tab at the new path; old backup kept".to_owned())
            } else {
                BackupRetarget::Untracked
            };
        };
        let Some(tab) = editor.tab(index) else {
            return BackupRetarget::Untracked;
        };

        if !tab.is_dirty() {
            // Nothing is unsaved at the new path any more: the old backup is obsolete.
            if had_old {
                self.drop_backup(Some(old_path), "", remove_file);
            }
            self.seen.remove(&old_key);
            return if had_old {
                BackupRetarget::Dropped
            } else {
                BackupRetarget::Untracked
            };
        }

        let text = tab.document().text();
        let new_file = folder.join(format!("{new_key}.hor"));
        // Rewrite even when the key is unchanged (case-only rename) so the header names the new path.
        let payload = format_backup_text(Some(new_path), "", &text);
        if let Err(err) = storage.write(&new_file, &payload) {
            return BackupRetarget::Kept(format!(
                "could not write backup for '{}': {err}; old backup kept",
                new_path.display()
            ));
        }
        self.written_keys.insert(new_key.clone(), text);
        self.seen.remove(&old_key);
        self.seen.remove(&new_key);
        if old_key != new_key {
            self.written_keys.remove(&old_key);
            if had_old {
                let _ = remove_file(&old_file);
            }
        }
        BackupRetarget::Moved
    }

    /// Parses caller-enumerated `(backup_file, content)` pairs into valid [`BackupEntry`] records.
    pub fn parse_entries(&self, raw_files: &[(PathBuf, String)]) -> Vec<BackupEntry> {
        raw_files
            .iter()
            .filter_map(|(file, text)| parse_backup_text(text, file.clone()))
            .collect()
    }

    /// Restores recoverable unsaved backups into [`Editor`].
    ///
    /// - Skips backups identical to current on-disk content (already saved).
    /// - For missing/deleted files, opens an untitled buffer with the recovered text so no work is lost.
    /// - For existing files with differing text, opens the file and applies the recovered text as
    ///   one undoable edit (`Ctrl+Z` restores disk content).
    pub fn restore_into_editor(
        &mut self,
        entries: Vec<BackupEntry>,
        editor: &mut Editor,
        storage: &dyn SettingsStorage,
    ) -> BackupRestoreReport {
        let mut report = BackupRestoreReport::default();
        for entry in entries {
            let normalized_backup = entry.text.replace("\r\n", "\n");
            match entry.path.as_deref() {
                Some(path) if storage.exists(path) => {
                    if let Ok(on_disk) = storage.read(path)
                        && as_shown(&on_disk) == as_shown(&normalized_backup)
                    {
                        report.skipped_clean += 1;
                        continue;
                    }
                    if written_after(path, &entry.backup_file) {
                        report.skipped_newer += 1;
                        continue;
                    }
                    let opened = match editor.open(path) {
                        Err(EditorError::BinaryFile { .. }) => editor.open_binary_as_text(path),
                        opened => opened,
                    };
                    match opened {
                        Ok(tab_id) => {
                            if let Some(tab) = editor.tab_by_id_mut(tab_id) {
                                tab.document_mut().select_all();
                                tab.document_mut().replace(&entry.text);
                                report.restored.push(entry.name);
                            }
                        }
                        Err(err) => {
                            // Never discard recoverable edits if the underlying file cannot be opened.
                            let tab_id = editor.new_file();
                            if let Some(tab) = editor.tab_by_id_mut(tab_id) {
                                tab.document_mut().set_text(entry.text);
                                report.restored.push(format!("{} (recovered)", entry.name));
                            } else {
                                report.failed.push((entry.name, err.to_string()));
                            }
                        }
                    }
                }
                _ => {
                    // Untitled buffer or original file no longer exists on disk.
                    let tab_id = editor.new_file();
                    if let Some(tab) = editor.tab_by_id_mut(tab_id) {
                        tab.document_mut().set_text(entry.text);
                        report.restored.push(entry.name);
                    }
                }
            }
        }
        report
    }

    pub fn clear_tracking(&mut self) {
        self.written_keys.clear();
        self.seen.clear();
    }
}
