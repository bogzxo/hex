//! Project/workspace settings scoping (`.hex/settings.hor`) matching C# `HexSettings.Workspace.cs`.
//!
//! Workspace settings override user settings while a folder is open and are never written
//! into the user's `settings.hor`. Security-sensitive keys (`tools_for_other_programs`, `link*`, `no_ai`,
//! `agent_data_folder`, `discord_presence`) cannot be overridden by a workspace.

use super::shared::{Entries, FileMistake, merged, taken_from};
use super::model::*;
use super::table::usual_values;
use horizon_hidl::Value;
use horizon_ui::settings::{OnMalformed, SettingsSections, SettingsStorage};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

const MAX_RETRY_BACKOFF_SECONDS: u64 = 60;

/// Keys with workspace scope (editor, files, search, git, predictions opt-out, run/debug, canvas).
pub const WORKSPACE_KEYS: &[&str] = &[
    "tab_size",
    "insert_spaces",
    "detect_indentation",
    "line_numbers",
    "indent_guides",
    "linked_editing",
    "continue_lines",
    "editorconfig",
    "rulers",
    "render_whitespace",
    "cursor_style",
    "sticky_scroll",
    "breadcrumbs",
    "problems_in_lines",
    "diff_unified",
    "diff_ignore_whitespace",
    "diff_hide_unchanged",
    "fix_all_on_save",
    "organize_imports_on_save",
    "format_on_save",
    "format_on_type",
    "wrap_code",
    "minimap",
    "inlay_hints",
    "code_lens_references",
    "mark_symbol",
    "scroll_past_end",
    "word_suggestions",
    "semantic_highlighting",
    "code_font",
    "code_zoom",
    "line_height",
    "trim_whitespace",
    "final_newline",
    "auto_save",
    "auto_save_delay",
    "auto_save_on_focus_change",
    "files_exclude",
    "search_exclude",
    "search_use_ignore_files",
    "explorer_auto_reveal",
    "show_hidden_files",
    "git_blame",
    "git_pull_mode",
    "git_account",
    "git_smart_commit",
    "git_subject_length",
    "git_line_length",
    "edit_predictions_workspace",
    EDIT_PREDICTIONS_EXCLUDE,
    "run_to_terminal",
    "debugger_path",
    "snap",
    "canvas_handles",
    LANGUAGE_OVERRIDES,
];

/// Appearance/interaction keys allowed inside `.hex/settings.hor`.
pub const APPEARANCE_WORKSPACE_KEYS: &[&str] = &[
    "theme",
    "theme_mode",
    "material",
    "motion",
    "decorative_effects",
    "effect_typing_sparks",
    "motion_time",
    "caret_glide",
    "glass_blur",
    "glass_clarity",
    "glass_bend",
    "hdr",
    "hdr_simulate",
    "hdr_headroom_cap",
    "frame_rate",
    "reduce_on_battery",
    "text_smoothing",
    "scroll_speed",
    "middle_scroll_speed",
    "haptics",
    "macos_system_momentum",
    "interface_size",
    "row_density",
];

/// Whether a key has workspace scope.
pub fn is_workspace_key(key: &str) -> bool {
    WORKSPACE_KEYS.contains(&key) || APPEARANCE_WORKSPACE_KEYS.contains(&key)
}

/// Computes `<folder>/.hex/settings.hor`.
pub fn workspace_path_of(folder: &Path) -> PathBuf {
    folder.join(WORKSPACE_FOLDER).join(WORKSPACE_FILE)
}

/// Case-insensitive on Windows, exact elsewhere.
fn same_path(a: &Path, b: &Path) -> bool {
    if cfg!(windows) {
        a.to_string_lossy()
            .replace('/', "\\")
            .eq_ignore_ascii_case(&b.to_string_lossy().replace('/', "\\"))
    } else {
        a == b
    }
}

/// Outcome of a pending workspace retry attempt.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WorkspaceRetryOutcome {
    pub current_saved: bool,
    pub retry_in_seconds: Option<f64>,
}

/// Annotation describing how the other scope affects a setting row in the Settings UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScopeNote {
    /// Shown on User tab when the open workspace overrides the value.
    SetByWorkspace { workspace_value: String },
    /// Shown on Workspace tab when the user modified the setting and workspace hasn't overridden it.
    AlsoInUser { user_value: String },
}

impl HexSettings {
    /// Path to the active workspace's `.hex/settings.hor`, or `None` when no folder is open.
    pub fn workspace_path(&self) -> Option<&Path> {
        self.workspace_path.as_deref()
    }

    /// Root folder of the active workspace (parent of `.hex`).
    pub fn workspace_folder(&self) -> Option<&Path> {
        self.workspace_path.as_deref()?.parent()?.parent()
    }

    /// Active workspace override map (only keys explicitly set for the folder).
    pub fn workspace_values(&self) -> &BTreeMap<String, Value> {
        &self.workspace_values
    }

    /// Whether the active workspace overrides `key`.
    pub fn is_overridden(&self, key: &str) -> bool {
        self.workspace_values.contains_key(key)
    }

    /// Returns the user's value for `key` regardless of workspace override,
    /// falling back to the canonical default value.
    pub fn user_value(&self, key: &str) -> Option<Value> {
        if self.is_overridden(key) {
            self.user_values
                .get(key)
                .or_else(|| usual_values().get(key))
                .cloned()
        } else {
            self.value_of(key)
        }
    }

    /// Stores the user's value for a setting while keeping any active workspace override in effect.
    /// Pass `None` to reset the user value back to default.
    pub fn set_user(&mut self, key: &str, value: Option<Value>) {
        match value {
            Some(v) => {
                self.user_values.insert(key.to_string(), v);
            }
            None => {
                self.user_values.remove(key);
            }
        }
    }

    /// Computes the scope annotation badge for a key in the given UI tab.
    pub fn scope_note(&self, key: &str, scope: SettingsScope) -> Option<ScopeNote> {
        if !is_workspace_key(key) || self.workspace_path.is_none() {
            return None;
        }
        match scope {
            SettingsScope::User => {
                let ws_val = self.workspace_values.get(key)?;
                Some(ScopeNote::SetByWorkspace {
                    workspace_value: horizon_hidl::write_value(ws_val),
                })
            }
            SettingsScope::Workspace => {
                if self.is_overridden(key) {
                    return None;
                }
                let user_val = self.user_value(key)?;
                let default_val = usual_values().get(key)?;
                if horizon_hidl::write_value(&user_val) == horizon_hidl::write_value(default_val) {
                    None
                } else {
                    Some(ScopeNote::AlsoInUser {
                        user_value: horizon_hidl::write_value(&user_val),
                    })
                }
            }
        }
    }

    /// Sets or clears a per-file manual language override (workspace scope only).
    /// When a workspace is open, persists immediately to `.hex/settings.hor` via `storage`.
    pub fn set_language_override(
        &mut self,
        file_path: &str,
        language_id: Option<&str>,
        storage: Option<&dyn SettingsStorage>,
    ) -> Option<String> {
        let key = portable_path_str(file_path);
        match language_id {
            Some(id) if !id.is_empty() => {
                self.language_overrides.insert(key, id.to_string());
            }
            _ => {
                self.language_overrides.remove(&key);
            }
        }
        self.language_overrides_changed = self.language_overrides_changed.wrapping_add(1);

        let storage = storage?;
        if self.workspace_path.is_none() {
            return None;
        }
        if self.language_overrides.is_empty() {
            self.remove_workspace(LANGUAGE_OVERRIDES, storage)
        } else {
            let value = self.language_overrides_value();
            self.set_workspace(LANGUAGE_OVERRIDES, value, storage)
        }
    }

    pub(crate) fn read_language_overrides(&mut self, values: &BTreeMap<String, Value>) {
        let Some(Value::Object(entries)) = values.get(LANGUAGE_OVERRIDES) else {
            return;
        };
        self.language_overrides.clear();
        let folder = self.workspace_folder().map(Path::to_path_buf);
        for (raw_path, val) in entries {
            let Value::String(id) = val else {
                continue;
            };
            if id.is_empty() {
                continue;
            }
            let p = Path::new(raw_path);
            let full = if p.is_absolute() || folder.is_none() {
                portable_path_str(raw_path)
            } else {
                let joined = folder.as_ref().unwrap().join(p);
                portable_path_str(&joined.to_string_lossy())
            };
            self.language_overrides.insert(full, id.clone());
        }
        self.language_overrides_changed = self.language_overrides_changed.wrapping_add(1);
    }

    pub(crate) fn language_overrides_value(&self) -> Value {
        let folder = self.workspace_folder();
        let mut entries: Vec<(String, Value)> = self
            .language_overrides
            .iter()
            .map(|(full, id)| {
                let written = if let Some(root) = folder
                    && let Ok(rel) = Path::new(full).strip_prefix(root)
                {
                    portable_path_str(&rel.to_string_lossy())
                } else {
                    portable_path_str(full)
                };
                (written, Value::String(id.clone()))
            })
            .collect();
        entries.sort_by(|a, b| a.0.to_ascii_lowercase().cmp(&b.0.to_ascii_lowercase()));
        Value::Object(entries)
    }

    /// Loads a folder's `.hex/settings.hor` overrides (or clears overrides if `folder` is `None`).
    ///
    /// Restores user values (or defaults) for previously overridden keys before applying the new
    /// folder's overrides. If the file for the *same* workspace is malformed, keeps existing
    /// overrides intact and returns the mistake. Of another folder's file what can be read counts.
    pub fn load_workspace(
        &mut self,
        folder: Option<&Path>,
        storage: &dyn SettingsStorage,
    ) -> Option<FileMistake> {
        let at = folder.map(workspace_path_of);
        let mut read: Option<BTreeMap<String, Value>> = None;
        let mut in_file = Vec::new();
        let mut error: Option<FileMistake> = None;

        if let Some(target) = &at {
            let (file, wrong) = SettingsSections::try_read_some(storage, target);
            error = wrong.map(|wrong| FileMistake::new(target, wrong));
            let editor = file.map(|file| SettingsSections::section(&file, SettingsSections::EDITOR));
            let pending = self.pending_workspace_writes.iter().find(|w| same_path(&w.path, target));
            read = match (pending, editor) {
                (Some(waits), Some(editor)) if error.is_none() => {
                    Some(merged(&waits.editor_values, &waits.then, &editor).into_iter().collect())
                }
                (Some(waits), _) => Some(waits.editor_values.iter().cloned().collect()),
                (None, editor) => {
                    in_file = editor.clone().unwrap_or_default();
                    editor.map(|editor| editor.into_iter().collect())
                }
            };
        }

        let same = match (&at, &self.workspace_path) {
            (Some(a), Some(b)) => same_path(a, b),
            _ => false,
        };
        if error.is_some() && same {
            return error;
        }

        // Restore user values for every key previously overridden by the old workspace.
        let mut restore = BTreeMap::new();
        for key in self.workspace_values.keys() {
            if let Some(val) = self
                .user_values
                .get(key)
                .or_else(|| usual_values().get(key))
            {
                restore.insert(key.clone(), val.clone());
            }
        }
        self.apply_map(&restore);
        self.workspace_values.clear();
        self.workspace_path = at;

        let Some(mut incoming) = read else {
            return error;
        };

        appearance_migration::map_workspace(&mut incoming, self);
        let current_snapshot: BTreeMap<String, Value> = self.editor_values().into_iter().collect();

        for (key, value) in incoming {
            if !is_workspace_key(&key) && !Self::discord_folder_may_set(&key, &value) {
                continue;
            }
            if let Some(user_val) = current_snapshot.get(&key) {
                self.user_values.insert(key.clone(), user_val.clone());
            }
            self.workspace_values.insert(key, value);
        }

        let overlay = self.workspace_values.clone();
        self.apply_map(&overlay);
        if let Some(path) = self.workspace_path.as_deref().filter(|_| !in_file.is_empty()) {
            self.workspace_synced.set(path, taken_from(overlay.into_iter().collect(), &in_file));
        }
        error
    }

    /// Sets a workspace-scoped key and persists `.hex/settings.hor` via `storage`.
    /// Returns `Some(error_message)` on the first save failure (subsequent failures stay queued).
    pub fn set_workspace(
        &mut self,
        key: &str,
        value: Value,
        storage: &dyn SettingsStorage,
    ) -> Option<String> {
        self.set_workspace_at(key, value, storage, 0)
    }

    /// Same as [`Self::set_workspace`], recording `now_ms` for retry backoff scheduling.
    pub fn set_workspace_at(
        &mut self,
        key: &str,
        value: Value,
        storage: &dyn SettingsStorage,
        now_ms: u64,
    ) -> Option<String> {
        if !is_workspace_key(key) || self.workspace_path.is_none() {
            return None;
        }
        if !self.is_overridden(key)
            && let Some(user_val) = self.value_of(key)
        {
            self.user_values.insert(key.to_string(), user_val);
        }
        self.workspace_values.insert(key.to_string(), value.clone());
        self.try_apply(key, value);
        self.save_workspace_at(storage, now_ms)
    }

    /// Removes a workspace override so the user's value applies again.
    pub fn remove_workspace(&mut self, key: &str, storage: &dyn SettingsStorage) -> Option<String> {
        self.remove_workspace_at(key, storage, 0)
    }

    /// Same as [`Self::remove_workspace`], recording `now_ms` for retry backoff scheduling.
    pub fn remove_workspace_at(
        &mut self,
        key: &str,
        storage: &dyn SettingsStorage,
        now_ms: u64,
    ) -> Option<String> {
        if self.workspace_values.remove(key).is_none() {
            return None;
        }
        if let Some(restore) = self
            .user_values
            .get(key)
            .or_else(|| usual_values().get(key))
            .cloned()
        {
            self.try_apply(key, restore);
        }
        self.save_workspace_at(storage, now_ms)
    }

    /// Writes the active workspace's `.hex/settings.hor` overrides via `storage`.
    pub fn save_workspace(&mut self, storage: &dyn SettingsStorage) -> Option<String> {
        self.save_workspace_at(storage, 0)
    }

    /// Writes the active workspace's `.hex/settings.hor`, queuing for retry with backoff on error.
    pub fn save_workspace_at(
        &mut self,
        storage: &dyn SettingsStorage,
        now_ms: u64,
    ) -> Option<String> {
        let target = self.workspace_path.clone()?;
        let entries: Vec<(String, Value)> = self
            .workspace_values
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let then = self.workspace_synced.of(&target).unwrap_or_default();

        match write_workspace_file(storage, &target, &entries, &then) {
            Ok(()) => {
                self.workspace_synced.set(&target, entries);
                self.forget_workspace_write(&target);
                None
            }
            Err(err) => {
                let already_pending = self.workspace_write_pending(&target);
                self.remember_workspace_write(target, entries, then, now_ms);
                if already_pending {
                    None
                } else {
                    Some(format!("couldn't keep the folder's settings: {err}"))
                }
            }
        }
    }

    pub fn workspace_write_pending(&self, path: &Path) -> bool {
        self.pending_workspace_writes
            .iter()
            .any(|w| same_path(&w.path, path))
    }

    pub fn pending_workspace_write_count(&self) -> usize {
        self.pending_workspace_writes.len()
    }

    /// Carries queued workspace writes over from a previous `HexSettings` instance after reload.
    pub fn keep_workspace_writes_from(&mut self, previous: &HexSettings) {
        self.pending_workspace_writes = previous.pending_workspace_writes.clone();
        self.workspace_retry_at_ms = previous.workspace_retry_at_ms;
        self.workspace_retry_failures = previous.workspace_retry_failures;
    }

    /// Retries any pending workspace settings writes whose backoff window has elapsed.
    pub fn retry_workspace_writes(
        &mut self,
        storage: &dyn SettingsStorage,
        now_ms: u64,
        force: bool,
    ) -> WorkspaceRetryOutcome {
        if self.pending_workspace_writes.is_empty() {
            return WorkspaceRetryOutcome {
                current_saved: false,
                retry_in_seconds: None,
            };
        }
        if !force && now_ms < self.workspace_retry_at_ms {
            let remaining = (self.workspace_retry_at_ms - now_ms) as f64 / 1000.0;
            return WorkspaceRetryOutcome {
                current_saved: false,
                retry_in_seconds: Some(remaining),
            };
        }

        let mut current_saved = false;
        let current_path = self.workspace_path.clone();
        let queued = std::mem::take(&mut self.pending_workspace_writes);
        let mut remaining_writes = Vec::new();

        for write in queued {
            match write_workspace_file(storage, &write.path, &write.editor_values, &write.then) {
                Ok(()) => {
                    self.workspace_synced.set(&write.path, write.editor_values);
                    if let Some(ref cur) = current_path
                        && same_path(&write.path, cur)
                    {
                        current_saved = true;
                    }
                }
                Err(_) => remaining_writes.push(write),
            }
        }

        self.pending_workspace_writes = remaining_writes;
        if self.pending_workspace_writes.is_empty() {
            self.workspace_retry_failures = 0;
            self.workspace_retry_at_ms = 0;
            return WorkspaceRetryOutcome {
                current_saved,
                retry_in_seconds: None,
            };
        }

        // It is never given up. A file with a mistake may be repaired after an hour, and what waits goes into it then.
        self.workspace_retry_failures = self.workspace_retry_failures.saturating_add(1);
        let exp = (self.workspace_retry_failures - 1).min(6);
        let delay_seconds = (1u64 << exp).min(MAX_RETRY_BACKOFF_SECONDS);
        self.workspace_retry_at_ms = now_ms.saturating_add(delay_seconds * 1000);
        WorkspaceRetryOutcome {
            current_saved,
            retry_in_seconds: Some(delay_seconds as f64),
        }
    }

    fn remember_workspace_write(
        &mut self,
        path: PathBuf,
        editor_values: Entries<Value>,
        then: Entries<Value>,
        now_ms: u64,
    ) {
        if let Some(existing) = self
            .pending_workspace_writes
            .iter_mut()
            .find(|w| same_path(&w.path, &path))
        {
            existing.editor_values = editor_values;
            existing.then = then;
        } else {
            self.pending_workspace_writes.push(PendingWorkspaceWrite {
                path,
                editor_values,
                then,
            });
        }
        self.workspace_retry_failures = 0;
        self.workspace_retry_at_ms = now_ms.saturating_add(1000);
    }

    fn forget_workspace_write(&mut self, path: &Path) {
        self.pending_workspace_writes
            .retain(|w| !same_path(&w.path, path));
        if self.pending_workspace_writes.is_empty() {
            self.workspace_retry_failures = 0;
            self.workspace_retry_at_ms = 0;
        }
    }
}

/// Puts `ours` into the folder's file. What somebody else has written in it since it had `then` in common with Hex stays.
fn write_workspace_file(
    storage: &dyn SettingsStorage,
    path: &Path,
    ours: &[(String, Value)],
    then: &[(String, Value)],
) -> Result<(), String> {
    let entries = match SettingsSections::try_read(storage, path).ok().flatten() {
        Some(file) => {
            let now = SettingsSections::section(&file, SettingsSections::EDITOR);
            let entries = merged(ours, then, &now);
            if entries.len() == now.len() && entries.iter().all(|entry| now.contains(entry)) {
                return Ok(());
            }
            entries
        }
        // A folder without settings of its own gets no file that says so, which git would call a change.
        None if ours.is_empty() => return Ok(()),
        None => ours.to_vec(),
    };
    let entries: Vec<(String, Value, Option<String>)> = entries.into_iter().map(|(k, v)| (k, v, None)).collect();
    let sections = [(SettingsSections::EDITOR, entries)];
    let text = SettingsSections::try_write_with(
        storage,
        Some(path),
        &sections,
        &|_, _| None,
        OnMalformed::Refuse,
    )
    .map_err(|e| e.to_string())?;
    storage.write(path, &text).map_err(|e| e.to_string())
}
