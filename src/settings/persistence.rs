//! Explicit user settings persistence (`settings.hor` + legacy `hex_settings.hor`).
//!
//! Port of `HexSettings.Persistence.cs` and the migration I/O side of `HexSettings.Appearance.cs`.
//! All filesystem access goes strictly through caller-supplied paths and [`SettingsStorage`].
//! Constructing [`HexSettings::default`] performs no I/O.

use super::shared::{Entries, FileMistake, common_after, merged, taken_from};
use super::model::*;
use super::table::{is_gone, is_known, is_usual, usual_values};
use horizon_hidl::Value;
use horizon_ui::settings::{OnMalformed, SettingsReadError, SettingsSections, SettingsStorage};
use std::{
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
};
use thiserror::Error;

/// Errors returned by explicit settings load/save operations.
#[derive(Debug, Error)]
pub enum SettingsError {
    #[error("can't parse the settings: {0}")]
    Read(#[from] SettingsReadError),
    #[error("can't access the settings: {0}")]
    Io(#[from] io::Error),
    #[error("can't save the settings: {0}")]
    Write(String),
    #[error("can't save the settings of the folder: {0}")]
    WorkspaceWrite(String),
    #[error("{0}")]
    CredentialStore(#[from] CredentialError),
}

/// Result returned after saving settings with an explicit [`CredentialStore`].
#[derive(Debug, Clone)]
pub struct SaveReport {
    pub text: String,
    /// Present when an unprotected API key was omitted because the credential store was unavailable.
    pub credential_warning: Option<CredentialError>,
}

/// Summary returned after loading user settings from storage.
#[derive(Debug, Clone)]
pub struct LoadReport {
    pub settings: HexSettings,
    pub used_legacy: bool,
    pub migrated_appearance: bool,
    pub pinned_appearance: bool,
    pub load_error: Option<String>,
    /// Where the file has a mistake. What can be read of it counts all the same, and no save writes over it.
    pub mistake: Option<FileMistake>,
}

/// Whether the file at `path`, which can't be read as settings, has the entry `no_ai: true` anywhere outside of a comment. AI that
/// somebody has switched off isn't switched on by a mistake elsewhere in the file, so in doubt the answer is yes.
fn has_no_ai(storage: &dyn SettingsStorage, path: &Path) -> bool {
    // Text in another encoding still has its Latin letters.
    let bytes = || std::fs::read(path).ok().map(|bytes| bytes.into_iter().filter(|byte| *byte != 0).collect::<Vec<_>>());
    let text = storage.read(path).ok().or_else(|| Some(String::from_utf8_lossy(&bytes()?).into_owned()));
    text.is_some_and(|text| says_no_ai(&text))
}

fn says_no_ai(text: &str) -> bool {
    let is_name = |letter: char| letter.is_alphanumeric() || letter == '_';
    text.match_indices(NO_AI).any(|(at, _)| {
        let line = &text[text[..at].rfind('\n').map_or(0, |end| end + 1)..at];
        let value = text[at + NO_AI.len()..].trim_start_matches('"').trim_start().strip_prefix(':');
        let after = value.and_then(|value| value.trim_start().strip_prefix("true"));
        !line.ends_with(is_name) && !line.trim_start().starts_with("//") && after.is_some_and(|after| !after.starts_with(is_name))
    })
}

/// Reads only the `macos_system_momentum` flag from raw `settings.hor` text, defaulting to `true`.
pub fn prepare_macos_system_momentum(text: &str) -> bool {
    let (sections, _) = SettingsSections::read_some_text(text);
    let editor = SettingsSections::section(&sections, SettingsSections::EDITOR);
    editor
        .iter()
        .find(|(k, _)| k == "macos_system_momentum")
        .and_then(|(_, v)| v.as_bool())
        .unwrap_or(true)
}

/// Loads user settings from `path`, falling back to `legacy_path` (`hex_settings.hor`) if present
/// and `path` has no `editor` section yet. Never touches any path not passed in.
///
/// Of a file with a mistake everything counts that can be read. It costs nobody the rest of their settings, and nothing is written.
pub fn load_with_legacy(
    storage: &dyn SettingsStorage,
    path: &Path,
    legacy_path: Option<&Path>,
    pin_appearance: bool,
    follows_system_by_default: bool,
) -> LoadReport {
    let mut settings = HexSettings::with_system_theme_default(follows_system_by_default);
    settings.file_path = Some(path.to_path_buf());
    // What Hex starts with if there is nothing to read. None of it is a change that somebody made, although the look follows the
    // system on some of them, which isn't the usual value.
    let start = sections_of(&settings, &UnavailableCredentialStore).0;
    settings.synced.set(path, start.iter().map(|(name, entries)| (*name, plain(entries))).collect());

    let (all, wrong) = SettingsSections::try_read_some(storage, path);
    let mut mistake = wrong.map(|wrong| FileMistake::new(path, wrong));
    let whole = mistake.is_none();

    let has_modern_editor = all
        .as_ref()
        .is_some_and(|props| props.iter().any(|(k, _)| k == SettingsSections::EDITOR));

    let mut used_legacy = false;
    let editor_props = if has_modern_editor {
        all.as_ref()
            .map(|props| SettingsSections::section(props, SettingsSections::EDITOR))
    } else if whole
        && let Some(old) = legacy_path
        && storage.exists(old)
    {
        used_legacy = true;
        let (props, wrong) = SettingsSections::try_read_some(storage, old);
        mistake = wrong.map(|wrong| FileMistake::new(old, wrong));
        props
    } else {
        None
    };
    // Nothing is written at the start as long as there is a mistake.
    let whole = mistake.is_none();
    let load_error = mistake.as_ref().map(ToString::to_string);
    settings.load_error.clone_from(&load_error);
    let no_ai = mistake.as_ref().is_some_and(|mistake| has_no_ai(storage, &mistake.file));

    if editor_props.is_none() && all.is_none() {
        let mut pinned_appearance = false;
        if pin_appearance
            && follows_system_by_default
            && !storage.exists(path)
            && legacy_path.is_none_or(|old| !storage.exists(old))
            && write_appearance_marker(storage, path).is_ok()
        {
            pinned_appearance = true;
        }
        if no_ai {
            settings.turn_ai_off_as_in(path);
        }
        return LoadReport {
            settings,
            used_legacy,
            migrated_appearance: false,
            pinned_appearance,
            load_error,
            mistake,
        };
    }

    let mut editor_map: BTreeMap<String, Value> =
        editor_props.unwrap_or_default().into_iter().collect();
    let mut terminal_map: BTreeMap<String, Value> = all
        .as_ref()
        .map(|props| SettingsSections::section(props, SettingsSections::TERMINAL))
        .unwrap_or_default()
        .into_iter()
        .collect();

    let original_path: Option<&Path> = if storage.exists(path) {
        Some(path)
    } else {
        legacy_path.filter(|old| storage.exists(old))
    };
    let marker_path = appearance_marker_path(path);
    let already_current = matches!(
        editor_map.get(APPEARANCE_VERSION_KEY),
        Some(Value::Number(v)) if *v >= f64::from(APPEARANCE_VERSION)
    );

    let mut migrated_appearance = false;
    let mut pinned_appearance = false;

    if already_current {
        settings.appearance_version = Some(APPEARANCE_VERSION);
    } else {
        let pin =
            (pin_appearance || used_legacy || appearance_migration::has_legacy_values(&editor_map))
                && theme_follow_needs_pin(
                    follows_system_by_default,
                    original_path.is_some(),
                    storage.exists(&marker_path),
                );
        let terminal_before = terminal_map.get("theme").cloned();
        migrated_appearance = appearance_migration::migrate(
            &mut editor_map,
            &mut terminal_map,
            follows_system_by_default,
            pin,
        );
        if matches!(
            editor_map.get(APPEARANCE_VERSION_KEY),
            Some(Value::Number(v)) if *v >= f64::from(APPEARANCE_VERSION)
        ) {
            settings.appearance_version = Some(APPEARANCE_VERSION);
        }
        if migrated_appearance
            && whole
            && let Some(orig) = original_path
            && !(storage.exists(path) && all.is_none())
        {
            let _ = backup_appearance(storage, path, orig);
            let editor_entries: Vec<(String, Value, Option<String>)> = editor_map
                .iter()
                .map(|(k, v)| (k.clone(), v.clone(), None))
                .collect();
            let mut sections: Vec<(&str, Vec<(String, Value, Option<String>)>)> =
                vec![(SettingsSections::EDITOR, editor_entries)];
            if terminal_before != terminal_map.get("theme").cloned() {
                let term_entries: Vec<(String, Value, Option<String>)> = terminal_map
                    .iter()
                    .map(|(k, v)| (k.clone(), v.clone(), None))
                    .collect();
                sections.push((SettingsSections::TERMINAL, term_entries));
            }
            if let Ok(text) = SettingsSections::try_write_with(
                storage,
                Some(path),
                &sections,
                &|_, _| None,
                OnMalformed::Refuse,
            ) {
                let _ = storage.write(path, &text);
            }
            if pin && write_appearance_marker(storage, path).is_ok() {
                pinned_appearance = true;
            }
        }
    }

    // Extension settings live in the `extensions` section; migrate legacy `extension_settings` if present.
    let ext_props = if has_modern_editor {
        all.as_ref()
            .map(|props| SettingsSections::section(props, SettingsSections::EXTENSIONS))
    } else if let Some(Value::Object(legacy_exts)) = editor_map.get("extension_settings") {
        Some(legacy_exts.clone())
    } else {
        None
    };

    if let Some(exts) = ext_props {
        for (ext_id, val) in exts {
            let Value::Object(props) = val else {
                continue;
            };
            let inner: BTreeMap<String, Value> = props.into_iter().collect();
            settings.extension_settings.insert(ext_id, inner);
        }
    }

    // The terminal's section: read into Horizon's own store, every key kept for the next save.
    settings.terminal_file = terminal_map
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    settings.terminal.read(&settings.terminal_file);

    if no_ai {
        editor_map.insert(NO_AI.to_owned(), Value::Bool(true));
    }
    settings.user_values = editor_map.clone();
    settings.apply_map(&editor_map);
    settings.migrate_local_ai();
    // From an old place there may be a file here now that was only just written.
    let here = if used_legacy { SettingsSections::try_read(storage, path).ok().flatten() } else { all };
    if let Some(file) = &here {
        let sections = sections_of(&settings, &UnavailableCredentialStore).0;
        let taken = sections.into_iter().map(|(name, entries)| {
            let in_file = SettingsSections::section(file, name);
            // Not all is known of a file with a mistake, so nothing Hex has now counts as a change that somebody made.
            let mut taken = if whole { taken_from(plain(&entries), &in_file) } else { plain(&entries) };
            // A key that stands there for all to read is never written like that, so it isn't among the entries. It was taken
            // all the same, and goes from the file when it is protected or cleared here.
            let known = taken.iter().any(|(key, _)| key == PREDICTION_API_KEY);
            taken.extend(in_file.into_iter().filter(|(key, _)| !known && key == PREDICTION_API_KEY));
            (name, taken)
        });
        settings.synced.set(path, taken.collect());
    }

    LoadReport {
        settings,
        used_legacy,
        migrated_appearance,
        pinned_appearance,
        load_error,
        mistake,
    }
}

/// Convenience loader for a single `settings.hor` path with no legacy fallback.
pub fn load_from(storage: &dyn SettingsStorage, path: &Path) -> LoadReport {
    load_with_legacy(storage, path, None, false, false)
}

/// Builds the `editor` and `extensions` sections ready to write via [`SettingsSections`].
///
/// Matches C# `SectionsForWrite` with strict secret protection:
/// - Writes only values that differ from defaults (except `theme_mode` if present in `user_values`).
/// - Never leaks workspace overrides into the user file.
/// - Never writes `language_overrides` to the user file.
/// - Preserves unknown keys from `user_values` verbatim for forward compatibility.
/// - Preserves existing `protected:...` API key records untouched.
/// - Never writes unprotected API keys as plaintext; omits them when no [`CredentialStore`] is available.
pub fn sections_for_write(
    settings: &HexSettings,
) -> (
    Vec<(String, Value, Option<String>)>,
    Vec<(String, Value, Option<String>)>,
) {
    let (editor, ext, _) = sections_for_write_with_store(settings, &UnavailableCredentialStore);
    (editor, ext)
}

/// Same as [`sections_for_write`], using `store` to protect any new API key.
/// Never writes plaintext secrets and preserves existing `protected:...` records untouched.
pub fn sections_for_write_with_store(
    settings: &HexSettings,
    store: &dyn CredentialStore,
) -> (
    Vec<(String, Value, Option<String>)>,
    Vec<(String, Value, Option<String>)>,
    Option<CredentialError>,
) {
    let mut editor_entries: Vec<(String, Value, Option<String>)> = Vec::new();
    let mut credential_warning: Option<CredentialError> = None;
    if let Some(version) = settings.appearance_version {
        editor_entries.push((
            APPEARANCE_VERSION_KEY.to_string(),
            Value::Number(f64::from(version)),
            None,
        ));
    }

    for (key, current) in settings.editor_values() {
        if key == LANGUAGE_OVERRIDES {
            continue;
        }
        if key == PREDICTION_API_KEY {
            match settings.api_key_for_disk(store) {
                Ok(Some(protected)) => {
                    editor_entries.push((key, Value::String(protected), None));
                }
                Ok(None) => {}
                Err(err) => {
                    // Preserve any previously saved protected record verbatim; never write plaintext.
                    if let Some(Value::String(existing)) =
                        settings.user_values.get(PREDICTION_API_KEY)
                        && existing.starts_with(PROTECTED_PREFIX)
                    {
                        editor_entries.push((key, Value::String(existing.clone()), None));
                    }
                    credential_warning = Some(err);
                }
            }
            continue;
        }
        let own = if settings.workspace_values.contains_key(&key) {
            settings.user_values.get(&key).cloned()
        } else {
            Some(current)
        };
        if let Some(value) = own
            && (!is_usual(&key, &value)
                || (key == "theme_mode" && settings.user_values.contains_key(&key)))
        {
            editor_entries.push((key, value, None));
        }
    }

    // Preserve unknown keys from the loaded file so newer settings or typos survive saves.
    for (key, value) in &settings.user_values {
        if !is_known(key) {
            editor_entries.push((key.clone(), value.clone(), None));
        }
    }

    // Build extensions section sorted case-insensitively.
    let mut ext_ids: Vec<&String> = settings
        .extension_settings
        .iter()
        .filter(|(_, map)| !map.is_empty())
        .map(|(id, _)| id)
        .collect();
    ext_ids.sort_by(|a, b| a.to_ascii_lowercase().cmp(&b.to_ascii_lowercase()));

    let mut ext_entries: Vec<(String, Value, Option<String>)> = Vec::new();
    for id in ext_ids {
        let mut inner: Vec<(String, Value)> = settings.extension_settings[id]
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        inner.sort_by(|a, b| a.0.to_ascii_lowercase().cmp(&b.0.to_ascii_lowercase()));
        ext_entries.push((id.clone(), Value::Object(inner), None));
    }

    (editor_entries, ext_entries, credential_warning)
}

/// Saves `settings` to `path` using [`OnMalformed::Refuse`] and [`UnavailableCredentialStore`].
/// Preserves existing `protected:...` records untouched and fails with
/// [`SettingsError::CredentialStore`] if an unprotected plaintext API key was present
/// (after writing all other non-secret settings safely with no plaintext key).
pub fn save_to(
    storage: &dyn SettingsStorage,
    path: &Path,
    settings: &HexSettings,
) -> Result<String, SettingsError> {
    save_to_with_policy(storage, path, settings, OnMalformed::Refuse)
}

/// Saves `settings` to `path` with the specified malformed-file handling policy.
pub fn save_to_with_policy(
    storage: &dyn SettingsStorage,
    path: &Path,
    settings: &HexSettings,
    on_malformed: OnMalformed,
) -> Result<String, SettingsError> {
    let report = save_to_with_store(
        storage,
        path,
        settings,
        on_malformed,
        &UnavailableCredentialStore,
    )?;
    if let Some(err) = report.credential_warning {
        return Err(SettingsError::CredentialStore(err));
    }
    Ok(report.text)
}

type Section = (&'static str, Vec<(String, Value, Option<String>)>);

/// Everything that goes into the file, and why the key of the predictions doesn't.
fn sections_of(settings: &HexSettings, store: &dyn CredentialStore) -> (Vec<Section>, Option<CredentialError>) {
    let (editor, extensions, warning) = sections_for_write_with_store(settings, store);
    let mut sections = vec![(SettingsSections::EDITOR, editor), (SettingsSections::EXTENSIONS, extensions)];
    if let Some(entries) = super::terminal::terminal_entries_for_write(settings) {
        sections.push((SettingsSections::TERMINAL, entries));
    }
    (sections, warning)
}

fn plain(entries: &[(String, Value, Option<String>)]) -> Entries<Value> {
    entries.iter().map(|(name, value, _)| (name.clone(), value.clone())).collect()
}

/// Saves `settings` using an explicit platform [`CredentialStore`].
/// Returns [`SaveReport::credential_warning`] when an unprotected key was omitted because
/// the credential store was unavailable (non-secret settings are still safely persisted).
pub fn save_to_with_store(
    storage: &dyn SettingsStorage,
    path: &Path,
    settings: &HexSettings,
    on_malformed: OnMalformed,
    store: &dyn CredentialStore,
) -> Result<SaveReport, SettingsError> {
    let (mut sections, credential_warning) = sections_of(settings, store);
    let ours: Vec<_> = sections.iter().map(|(name, entries)| (*name, plain(entries))).collect();
    // What somebody else has written since, in another Hex or by hand, stays. So does all of a file that wasn't there when this
    // Hex started, or had a mistake in it then.
    if let Some(file) = SettingsSections::try_read(storage, path).ok().flatten() {
        let then = settings.synced.of(path).unwrap_or_default();
        let mut same = true;
        for (name, entries) in &mut sections {
            let then = then.iter().find(|(of, _)| of == name).map_or(&[][..], |(_, then)| then);
            let mut in_file = SettingsSections::section(&file, name);
            // What was a setting once isn't kept.
            in_file.retain(|(key, _)| *name != SettingsSections::EDITOR || !is_gone(key));
            let merged = merged(&plain(entries), then, &in_file);
            same &= merged.len() == in_file.len() && merged.iter().all(|entry| in_file.contains(entry));
            let help = |name: &str| entries.iter().find(|(key, ..)| key == name).and_then(|(.., help)| help.clone());
            *entries = merged
                .into_iter()
                .map(|(name, value)| {
                    let help = help(&name);
                    (name, value, help)
                })
                .collect();
        }
        if same {
            settings.synced.set(path, ours);
            let text = storage.read(path)?;
            return Ok(SaveReport { text, credential_warning });
        }
    }
    let text = SettingsSections::try_write_with(
        storage,
        Some(path),
        &sections,
        &|_, _| None,
        on_malformed,
    )
    .map_err(|e| SettingsError::Write(e.to_string()))?;
    storage
        .write(path, &text)
        .map_err(|e| SettingsError::Write(e.to_string()))?;
    settings.synced.set(path, ours);
    Ok(SaveReport {
        text,
        credential_warning,
    })
}

impl HexSettings {
    /// Takes in what somebody wrote in the settings file by hand while Hex runs. What was changed in Hex and isn't in the file yet
    /// stays. A file with a mistake changes nothing but that AI goes off, and the answer says where the mistake is.
    pub fn take_in_file(&mut self, storage: &dyn SettingsStorage, path: &Path) -> Option<FileMistake> {
        let file = match SettingsSections::try_read(storage, path) {
            Ok(file) => file.unwrap_or_default(),
            Err(wrong) => {
                if has_no_ai(storage, path) {
                    self.turn_ai_off_as_in(path);
                }
                return Some(FileMistake::new(path, wrong));
            }
        };
        self.load_error = None;
        type Sections = Vec<(&'static str, Entries<Value>)>;
        let has = |settings: &Self| -> Sections {
            let sections = sections_of(settings, &UnavailableCredentialStore).0;
            sections.into_iter().map(|(name, entries)| (name, plain(&entries))).collect()
        };
        let section = |list: &Sections, name: &str| -> Entries<Value> {
            list.iter().find(|(of, _)| *of == name).map(|(_, entries)| entries.clone()).unwrap_or_default()
        };
        let names = [SettingsSections::EDITOR, SettingsSections::EXTENSIONS, SettingsSections::TERMINAL];
        let (before, then) = (has(self), self.synced.of(path).unwrap_or_default());
        for name in names {
            let ours = section(&before, name);
            let next = merged(&ours, &section(&then, name), &SettingsSections::section(&file, name));
            if next != ours {
                self.take_section(name, &ours, next);
            }
        }
        let after = has(self);
        let common = names.map(|name| {
            let now = SettingsSections::section(&file, name);
            (name, common_after(&section(&before, name), &section(&then, name), &now, &section(&after, name)))
        });
        self.synced.set(path, common.into());
        None
    }

    /// AI goes off because the file at `path` says so. That is no change made in Hex, so it goes on again with the file.
    fn turn_ai_off_as_in(&mut self, path: &Path) {
        let off = Value::Bool(true);
        self.no_ai = true;
        self.user_values.insert(NO_AI.to_owned(), off.clone());
        let mut then = self.synced.of(path).unwrap_or_default();
        if !then.iter().any(|(name, _)| *name == SettingsSections::EDITOR) {
            then.push((SettingsSections::EDITOR, Vec::new()));
        }
        for (_, entries) in then.iter_mut().filter(|(name, _)| *name == SettingsSections::EDITOR) {
            entries.retain(|(key, _)| key != NO_AI);
            entries.push((NO_AI.to_owned(), off.clone()));
        }
        self.synced.set(path, then);
    }

    /// Has `next` in a section of the settings file instead of `ours`.
    fn take_section(&mut self, name: &str, ours: &[(String, Value)], next: Entries<Value>) {
        let gone = |next: &[(String, Value)]| -> Vec<String> {
            let gone = ours.iter().filter(|(key, _)| !next.iter().any(|(of, _)| of == key));
            gone.map(|(key, _)| key.clone()).collect()
        };
        match name {
            SettingsSections::EXTENSIONS => {
                for id in gone(&next) {
                    self.extension_settings.remove(&id);
                }
                for (id, value) in next {
                    if let Value::Object(values) = value {
                        self.extension_settings.insert(id, values.into_iter().collect());
                    }
                }
            }
            SettingsSections::TERMINAL => {
                self.terminal = super::terminal::usual_terminal_settings();
                self.terminal.read(&next);
                self.terminal_file = next;
            }
            _ => {
                for key in gone(&next) {
                    self.user_values.remove(&key);
                    if !self.workspace_values.contains_key(&key)
                        && let Some(usual) = usual_values().get(&key)
                    {
                        self.try_apply(&key, usual.clone());
                    }
                }
                for (key, value) in next {
                    if ours.iter().any(|(of, now)| *of == key && *now == value) {
                        continue;
                    }
                    self.user_values.insert(key.clone(), value.clone());
                    if !self.workspace_values.contains_key(&key) {
                        self.try_apply(&key, value);
                    }
                }
            }
        }
    }
}

pub fn appearance_marker_path(settings_path: &Path) -> PathBuf {
    let mut name = settings_path.as_os_str().to_os_string();
    name.push(APPEARANCE_MARKER_SUFFIX);
    PathBuf::from(name)
}

pub fn appearance_backup_path(settings_path: &Path) -> PathBuf {
    let mut name = settings_path.as_os_str().to_os_string();
    name.push(APPEARANCE_BACKUP_SUFFIX);
    PathBuf::from(name)
}

pub fn backup_appearance(
    storage: &dyn SettingsStorage,
    settings_path: &Path,
    original_path: &Path,
) -> io::Result<()> {
    let backup = appearance_backup_path(settings_path);
    if !storage.exists(&backup) && storage.exists(original_path) {
        let text = storage.read(original_path)?;
        storage.write(&backup, &text)?;
    }
    Ok(())
}

pub fn write_appearance_marker(
    storage: &dyn SettingsStorage,
    settings_path: &Path,
) -> io::Result<()> {
    let marker = appearance_marker_path(settings_path);
    if !storage.exists(&marker) {
        storage.write(&marker, "decided\n")?;
    }
    Ok(())
}

impl HexSettings {
    /// Explicit load from `path` using caller-supplied storage.
    pub fn load_from(storage: &dyn SettingsStorage, path: &Path) -> LoadReport {
        load_from(storage, path)
    }

    /// Explicit load from `path` with optional legacy `hex_settings.hor` fallback.
    pub fn load_with_legacy(
        storage: &dyn SettingsStorage,
        path: &Path,
        legacy_path: Option<&Path>,
        pin_appearance: bool,
        follows_system_by_default: bool,
    ) -> LoadReport {
        load_with_legacy(
            storage,
            path,
            legacy_path,
            pin_appearance,
            follows_system_by_default,
        )
    }

    /// Explicit save to `path` (or [`Self::file_path`] if `path` is `None`).
    pub fn save_to(
        &self,
        storage: &dyn SettingsStorage,
        path: Option<&Path>,
    ) -> Result<Option<String>, SettingsError> {
        let Some(target) = path.or(self.file_path.as_deref()) else {
            return Ok(None);
        };
        save_to(storage, target, self).map(Some)
    }

    /// Explicit save with malformed-file policy.
    pub fn save_with_policy(
        &self,
        storage: &dyn SettingsStorage,
        path: Option<&Path>,
        on_malformed: OnMalformed,
    ) -> Result<Option<String>, SettingsError> {
        let Some(target) = path.or(self.file_path.as_deref()) else {
            return Ok(None);
        };
        save_to_with_policy(storage, target, self, on_malformed).map(Some)
    }

    /// Compares a setting value against its canonical default value.
    pub fn is_default_value(key: &str, value: &Value) -> bool {
        is_usual(key, value)
    }

    /// Returns the default value of a setting key, if it exists in the table.
    pub fn default_value(key: &str) -> Option<Value> {
        usual_values().get(key).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use horizon_ui::settings::DiskStorage;

    #[test]
    fn what_was_a_setting_once_is_read_over_and_leaves_the_file() {
        let folder = std::env::temp_dir().join(format!("hex-gone-settings-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).expect("a folder");
        let file = folder.join("settings.hor");
        std::fs::write(&file, "let editor = { hdr: \"off\", hdr_simulate: true, hdr_headroom_cap: 3, persistent_process: true, persistent_at_login: true, tab_size: 3, of_tomorrow: 1 };\n").expect("written");
        let mut loaded = load_from(&DiskStorage, &file);
        assert_eq!(loaded.settings.tab_size, 3);
        assert!(loaded.load_error.is_none() && loaded.mistake.is_none(), "{:?}", loaded.load_error);
        // Without a change the file stays as it is.
        loaded.settings.tab_size = 5;
        save_to(&DiskStorage, &file, &loaded.settings).expect("saved");
        let text = std::fs::read_to_string(&file).expect("the file");
        assert!(!text.contains("hdr") && !text.contains("persistent") && text.contains("of_tomorrow"), "{text}");
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_save_keeps_what_was_written_into_the_file_since() {
        let folder = std::env::temp_dir().join(format!("hex-kept-settings-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).expect("a folder");
        let file = folder.join("settings.hor");
        let started = || load_from(&DiskStorage, &file).settings;
        let mut first = started();
        first.tab_size = 3;
        first.format_on_save = !first.format_on_save;
        save_to(&DiskStorage, &file, &first).expect("saved");

        // By hand while this Hex runs: one changed, one new, one gone.
        let formats = HexSettings::default().format_on_save;
        let mut second = started();
        second.tab_size = 5;
        second.insert_spaces = !second.insert_spaces;
        second.format_on_save = formats;
        let spaces = second.insert_spaces;
        save_to(&DiskStorage, &file, &second).expect("saved");
        let by_hand = std::fs::read_to_string(&file).expect("the file").replacen("let editor", "// Mine.\nlet editor", 1);
        std::fs::write(&file, &by_hand).expect("written");

        // What it writes when it ends, without a change of its own.
        save_to(&DiskStorage, &file, &first).expect("saved");
        assert_eq!(std::fs::read_to_string(&file).expect("the file"), by_hand);
        // And with one.
        first.theme = "Of mine".to_owned();
        save_to(&DiskStorage, &file, &first).expect("saved");
        let now = started();
        assert_eq!((now.tab_size, now.insert_spaces, now.format_on_save, now.theme.as_str()), (5, spaces, formats, "Of mine"));
        // A key in plain text goes when it is cleared, although it was never in anything that was saved. One that somebody types
        // while Hex runs stays.
        let text = std::fs::read_to_string(&file).expect("the file");
        std::fs::write(&file, text.replacen("tab_size:", &format!("{PREDICTION_API_KEY}: \"secret\", tab_size:"), 1)).expect("written");
        first.theme = "Another".to_owned();
        save_to(&DiskStorage, &file, &first).expect("saved");
        let mut keyed = started();
        assert!(keyed.has_edit_predictions_api_key());
        keyed.clear_edit_predictions_api_key();
        save_to(&DiskStorage, &file, &keyed).expect("saved");
        assert!(!std::fs::read_to_string(&file).expect("the file").contains("secret"));
        std::fs::remove_dir_all(folder).expect("removed");
    }

    /// An older Hex could link computers. What it wrote about that goes with the next save, without a word.
    #[test]
    fn the_settings_of_linked_computers_go_with_the_next_save() {
        let folder = std::env::temp_dir().join(format!("hex-link-settings-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).expect("a folder");
        let file = folder.join("settings.hor");
        let old = "let editor = {\n    tab_size: 7,\n    link: true,\n    link_port: 47833,\n    link_name: \"tower\",\n    module_link: false,\n    of_somebody: 1,\n};\n";
        std::fs::write(&file, old).expect("written");
        let mut settings = load_from(&DiskStorage, &file).settings;
        assert!(settings.load_error.is_none(), "{:?}", settings.load_error);
        settings.tab_size = 5;
        save_to(&DiskStorage, &file, &settings).expect("saved");
        let text = std::fs::read_to_string(&file).expect("the file");
        assert!(text.contains("tab_size: 5") && text.contains("of_somebody"), "{text}");
        assert!(!text.contains("link"), "{text}");
        std::fs::remove_dir_all(folder).expect("removed");
    }

    #[test]
    fn a_file_that_was_mended_or_made_while_hex_runs_keeps_its_settings() {
        let folder = std::env::temp_dir().join(format!("hex-mended-settings-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).expect("a folder");
        let file = folder.join("settings.hor");
        for at_first in [Some("let editor = {\n    tab_size: 7,\n"), None] {
            let _ = std::fs::remove_file(&file);
            if let Some(text) = at_first {
                std::fs::write(&file, text).expect("written");
            }
            let mut hex = load_with_legacy(&DiskStorage, &file, None, false, true).settings;
            assert_eq!(hex.load_error.is_some(), at_first.is_some());
            // What stands in front of the bracket that is missing counts.
            assert_eq!(hex.tab_size == 7, at_first.is_some());
            let usual = hex.theme.clone();
            if let Some(text) = at_first {
                hex.theme = "Too early".to_owned();
                assert!(save_to(&DiskStorage, &file, &hex).is_err());
                assert_eq!(std::fs::read_to_string(&file).expect("the file"), text);
            }
            let mended = "// Mine.\nlet editor = { tab_size: 7, theme_mode: \"light\" };\n";
            std::fs::write(&file, mended).expect("written");
            hex.theme = usual.clone();
            save_to(&DiskStorage, &file, &hex).expect("saved");
            assert_eq!(std::fs::read_to_string(&file).expect("the file"), mended);
            hex.theme = "Of mine".to_owned();
            save_to(&DiskStorage, &file, &hex).expect("saved");
            let now = load_from(&DiskStorage, &file).settings;
            assert_eq!((now.tab_size, now.theme.as_str()), (7, "Of mine"));
            assert_eq!(now.user_values.get("theme_mode"), Some(&Value::String("light".to_owned())));
        }
        std::fs::remove_dir_all(folder).expect("removed");
    }

    /// A text from before the settings were sectioned, or one that says who may do what, counts as far as it can be read.
    #[test]
    fn a_mistake_switches_nothing_on_that_was_off() {
        let text = "let settings = {\n    editor: {\n        no_ai: true,\n        macos_system_momentum: false,\n        no_ai: true,\n    },\n};\n";
        assert!(!prepare_macos_system_momentum(text));
        let folder = std::env::temp_dir().join(format!("hex-no-ai-settings-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).expect("a folder");
        let file = folder.join("settings.hor");
        // Twice, behind something that is missing, behind an address, in quotes, in the old form without sections.
        let off = [
            text,
            "let settings = {\n editor: {\n  tab_size: ,\n  no_ai: true,\n",
            "let settings = { editor: { edit_predictions_api_url: \"http://here\", no_ai: true, rulers: [ } };",
            "let settings = { editor: { \"no_ai\" : true tab_size: 2 } };",
            "let editor = { no_ai:\n true, tab_size: };",
            "no_ai: false, no_ai: true",
            "}}} no_ai: true",
        ];
        let on = ["let settings = { editor: { tab_size: , } };", "let settings = {\n // no_ai: true\n tab_size: ,", "my_no_ai: true, no_ai: truest, no_ai_at_all: true, {"];
        for (texts, is_off) in [(&off[..], true), (&on[..], false)] {
            for text in texts {
                std::fs::write(&file, text).expect("written");
                let mut hex = load_from(&DiskStorage, &file);
                assert!(hex.mistake.is_some(), "{text}");
                assert_eq!(hex.settings.no_ai, is_off, "{text}");
                // While Hex runs somebody writes the same.
                let mut runs = HexSettings::default();
                assert!(runs.take_in_file(&DiskStorage, &file).is_some());
                assert_eq!(runs.no_ai, is_off, "{text}");
                // Once the file is mended, what stands in it counts, and Hex doesn't write the entry anew.
                for settings in [&mut hex.settings, &mut runs] {
                    let mended = "let settings = {\n    editor: {\n        tab_size: 7,\n    },\n};\n";
                    std::fs::write(&file, mended).expect("written");
                    assert_eq!(settings.take_in_file(&DiskStorage, &file), None);
                    assert_eq!((settings.no_ai, settings.tab_size), (false, 7), "{text}");
                    save_to(&DiskStorage, &file, settings).expect("saved");
                    assert!(!std::fs::read_to_string(&file).expect("the file").contains(NO_AI), "{text}");
                }
            }
        }
        // Not even a text at all, as an editor writes it that uses two bytes for a letter.
        let wide: Vec<u8> = "let settings = { editor: { no_ai: true } };".encode_utf16().flat_map(u16::to_le_bytes).chain([0xff, 0xff]).collect();
        std::fs::write(&file, wide).expect("written");
        let hex = load_from(&DiskStorage, &file);
        assert!(hex.mistake.is_some() && hex.settings.no_ai);
        std::fs::remove_dir_all(folder).expect("removed");
    }

    /// Hex keeps the settings of the folder when it closes, and most folders have none.
    #[test]
    fn a_folder_without_settings_gets_no_file_for_them() {
        let folder = std::env::temp_dir().join(format!("hex-no-folder-settings-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).expect("a folder");
        let mut hex = HexSettings::default();
        assert_eq!(hex.load_workspace(Some(&folder), &DiskStorage), None);
        assert_eq!(hex.save_workspace(&DiskStorage), None);
        assert!(!folder.join(".hex").exists());
        assert_eq!(hex.set_workspace("insert_spaces", Value::Bool(!hex.insert_spaces), &DiskStorage), None);
        assert!(folder.join(".hex").join("settings.hor").exists(), "the first setting makes it");
        std::fs::remove_dir_all(folder).expect("removed");
    }

    #[test]
    fn the_settings_of_a_folder_that_were_mended_or_made_meanwhile_stay() {
        let folder = std::env::temp_dir().join(format!("hex-mended-folder-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(folder.join(".hex")).expect("a folder");
        let own = folder.join(".hex").join("settings.hor");
        for at_first in [Some("let editor = { tab_size: 7"), None] {
            let _ = std::fs::remove_file(&own);
            if let Some(text) = at_first {
                std::fs::write(&own, text).expect("written");
            }
            let mut hex = HexSettings::default();
            assert_eq!(hex.load_workspace(Some(&folder), &DiskStorage).is_some(), at_first.is_some());
            std::fs::write(&own, "let editor = { tab_size: 7 };\n").expect("written");
            assert_eq!(hex.set_workspace("insert_spaces", Value::Bool(!hex.insert_spaces), &DiskStorage), None);
            let text = std::fs::read_to_string(&own).expect("the file");
            assert!(text.contains("tab_size: 7") && text.contains("insert_spaces"), "{text}");
        }
        std::fs::remove_dir_all(folder).expect("removed");
    }

    #[test]
    fn mica_stays_and_an_earlier_speed_of_motions_becomes_a_time() {
        let folder = std::env::temp_dir().join(format!("hex-looks-settings-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).expect("a folder");
        let file = folder.join("settings.hor");
        let text = |says: &str| format!("let settings = {{\n\teditor: {{\n\t\tappearance_version: {APPEARANCE_VERSION},\n{says}\t}},\n}};\n");
        std::fs::write(&file, text("\t\tmaterial: \"mica\",\n\t\tui_animation: 2,\n")).expect("written");
        let read = load_from(&DiskStorage, &file).settings;
        assert_eq!((read.material.as_str(), read.motion_time, read.motion_speed()), ("mica", 75.0, 2.0));
        save_to(&DiskStorage, &file, &read).expect("saved");
        let again = load_from(&DiskStorage, &file).settings;
        assert_eq!((again.material.as_str(), again.motion_time), ("mica", 75.0), "{}", std::fs::read_to_string(&file).unwrap_or_default());
        // The new one goes first.
        std::fs::write(&file, text("\t\tmotion_time: 300,\n\t\tui_animation: 2,\n")).expect("written");
        assert_eq!(load_from(&DiskStorage, &file).settings.motion_time, 300.0);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn unused_settings_load_without_error_and_leave_on_next_save() {
        let removed: &[(&str, &str)] = &[
            ("layers_height", "120"),
            ("noon_fleet_width", "240"),
            ("noon_context_width", "260"),
            ("whats_changed_on_update", "false"),
            ("macos_native_menu", "false"),
            ("backdrop_wrap", "false"),
            ("backdrop_terminal", "true"),
            ("terminal_backdrop_scale", "0.8"),
            ("terminal_backdrop_across", "0.2"),
            ("terminal_backdrop_up", "0.3"),
            ("terminal_backdrop_stretch", "1.5"),
            ("backdrop_wrap_margin", "16"),
            ("wrap_flow", "24"),
            ("spell_check", "true"),
            ("spell_check_language", "\"en-US\""),
            ("visual_studio_keys_chosen", "true"),
            ("agents_list_folds", "\"open\""),
            ("agents_resume_after_limit", "false"),
            ("agents_auto_settle_seconds", "60"),
            ("mcp_hint_quiet", "true"),
            ("render_scale_percent", "85"),
            ("render_upscaler", "\"fsr1\""),
            ("render_sharpness", "0.5"),
            ("render_composition", "\"whole_frame\""),
            ("notify_task_finished", "false"),
            ("notify_agent_finished", "false"),
            ("agents_reveal_terminal", "true"),
            ("link_pair_biometrics", "false"),
            ("spelling_system", "false"),
            ("taskbar_progress", "false"),
            ("low_latency", "true"),
            ("edit_predictions_prompt_format", "\"qwen\""),
            ("edit_predictions_kind", "\"fim\""),
            ("edit_predictions_share", "true"),
            ("edit_predictions_terminal", "true"),
            ("edit_predictions_renames", "false"),
            ("edit_predictions_far", "false"),
            ("edit_predictions_system_prompt", "\"short\""),
            ("edit_predictions_link_chat", "true"),
            ("edit_predictions_notice_done", "true"),
            ("llamacpp_autostart", "false"),
            ("local_ai_favourites", "\"qwen\""),
            ("discord_show_file", "false"),
            ("discord_show_workspace", "false"),
            ("discord_show_language_icon", "false"),
            ("discord_idle_minutes", "20"),
            ("discord_hide_globs", "[\"**/*.secret\"]"),
            ("language_server_updates", "false"),
            ("language_servers_checked", "\"2026-12-28\""),
            ("backdrop_image", "\"C:/pictures/sea.png\""),
            ("backdrop_scale", "0.9"),
            ("backdrop_across", "0.1"),
            ("backdrop_up", "0.2"),
            ("backdrop_stretch", "1.2"),
            ("backdrop_opacity", "0.4"),
            ("extension_updates", "false"),
            ("extensions_checked", "\"2026-12-28\""),
        ];
        assert_eq!(removed.len(), 57);
        for (key, _) in removed {
            assert!(is_gone(key) && is_known(key), "{key} should be retired");
            assert!(super::super::table::row_of(key).is_none(), "{key} should have no active row");
        }

        let folder = tempfile::tempdir().expect("a folder");
        let file = folder.path().join("settings.hor");
        let mut body = String::from("let settings = {\n\teditor: {\n");
        body.push_str("\t\ttab_size: 3,\n");
        body.push_str("\t\tformat_on_save: true,\n");
        body.push_str("\t\tcode_font: \"jetbrains\",\n");
        body.push_str("\t\tagents_at_once: 4,\n");
        body.push_str("\t\tof_tomorrow: 1,\n");
        for (key, value) in removed {
            body.push_str(&format!("\t\t{key}: {value},\n"));
        }
        body.push_str("\t},\n};\n");
        std::fs::write(&file, &body).expect("written");

        let mut loaded = load_from(&DiskStorage, &file);
        assert!(loaded.load_error.is_none() && loaded.mistake.is_none(), "{:?}", loaded.load_error);
        assert_eq!(loaded.settings.tab_size, 3);
        assert!(loaded.settings.format_on_save);
        assert_eq!(loaded.settings.code_font, "jetbrains");
        assert_eq!(loaded.settings.agents_at_once, 4);

        loaded.settings.tab_size = 5;
        save_to(&DiskStorage, &file, &loaded.settings).expect("saved");

        let text = std::fs::read_to_string(&file).expect("the file");
        let sections = SettingsSections::try_read(&DiskStorage, &file)
            .expect("valid settings")
            .expect("sections");
        let editor = SettingsSections::section(&sections, SettingsSections::EDITOR);
        for (key, _) in removed {
            assert!(!editor.iter().any(|(k, _)| k == key), "{key} was written back:\n{text}");
            assert!(!text.contains(key), "{key} appeared in saved text:\n{text}");
        }
        assert!(editor.iter().any(|(k, v)| k == "of_tomorrow" && *v == Value::Number(1.0)), "{text}");

        let reloaded = load_from(&DiskStorage, &file);
        assert!(reloaded.load_error.is_none() && reloaded.mistake.is_none(), "{:?}", reloaded.load_error);
        assert_eq!(reloaded.settings.tab_size, 5);
        assert!(reloaded.settings.format_on_save);
        assert_eq!(reloaded.settings.code_font, "jetbrains");
        assert_eq!(reloaded.settings.agents_at_once, 4);
    }
}
