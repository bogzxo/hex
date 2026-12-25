//! Hex extension discovery, enablement, settings, activation, and contribution registry.
//!
//! Direct Rust translation of `Hex.Dawn/Extensions/HexExtensions*.cs` and
//! `Hex.Core/Extensions/HexExtensionCatalog.cs` (manifest/registry/activation surface).
//!
//! Never reads default user extension directories, never launches processes, and
//! keeps [`Extensions::default`] cheap and side-effect-free.

mod gate;
mod machine;
mod manager_view;
mod manifest;
mod own_files;
mod prepared;
mod project;
mod running;
mod runtime;
mod time_limit;
mod trust;
mod view_host;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use horizon_hidl::Value;

use crate::bridge::AppAction;

pub use self::gate::Guarded;
pub use self::machine::{Answer, Ask, Waits};
pub use self::manager_view::{
    ExtensionCardSnapshot, ExtensionFilter, ExtensionsManagerView, ManagerAction,
};
pub use self::manifest::{
    CURRENT_HOST_ABI, ExtensionCommandInfo, ExtensionError, ExtensionManifest,
    ExtensionManifestFormat, ExtensionSetting, ExtensionSettingKind, ExtensionSource,
    ExtensionViewContribution, HIDL_MANIFEST_FILE, MODULE_MANIFEST_FILE, ModuleKind,
    ModuleManifestData, discover_in_root, is_agent_system_text, is_legacy_markdown_preview,
    is_newer_version, parse_hidl_manifest, parse_module_manifest, resolve_confined_path,
};
pub use self::own_files::OwnFiles;
pub use self::prepared::Prepared;
pub use self::project::PROJECT_FILE;
pub use self::running::Asked;
pub use self::runtime::{
    EditorContextSnapshot, ExtensionEditRequest, ExtensionMenuItem, ExtensionNotice,
    ExtensionTextPos, ExtensionUiRequest, is_missing_capability_note,
};
pub use self::trust::{Look, TRUST_FILE, Trust};
pub use self::view_host::{
    ApprovedEditQueue, ExtensionContributedView, PendingExtensionEdit, ViewHostAction,
    mount_view_layout, view_matches_document,
};

use self::machine::{Event, spoken_path};
use self::running::{Running, Runs};
use self::runtime::ActiveExtension;
use self::trust::Trusted;

/// In front of the id of an extension, the command that asks whether it may run.
pub const ASK_FOR_TRUST: &str = "ext-trust:";

/// One discovered extension entry plus its enablement, runtime status, and error state.
pub struct ExtensionRecord {
    pub manifest: ExtensionManifest,
    pub enabled: bool,
    pub failed: Option<String>,
    pub trust: Trust,
    /// Of the older form.
    runtime: Option<ActiveExtension>,
    /// Of one that is a project.
    runs: Option<Runs>,
}

impl ExtensionRecord {
    pub fn id(&self) -> &str {
        &self.manifest.id
    }

    pub fn name(&self) -> &str {
        &self.manifest.name
    }

    pub fn is_active(&self) -> bool {
        (self.runtime.is_some() || self.runs.is_some()) && self.failed.is_none()
    }

    pub fn commands(&self) -> Vec<ExtensionCommandInfo> {
        if !self.enabled || self.failed.is_some() {
            return Vec::new();
        }
        if let Some(runs) = &self.runs {
            return runs.machine().command_infos(&self.manifest.id, &self.manifest.name);
        }
        self.runtime
            .as_ref()
            .map(|rt| rt.command_infos(&self.manifest.id, &self.manifest.name))
            .unwrap_or_default()
    }

    pub fn views(&self) -> Vec<ExtensionViewContribution> {
        if !self.enabled || self.failed.is_some() {
            return Vec::new();
        }
        self.runtime
            .as_ref()
            .map(ActiveExtension::views)
            .unwrap_or_default()
    }
}

/// Extension discovery, enablement, settings, and contribution registry for Hex IDE.
///
/// [`Extensions::default`] performs no disk I/O and spawns no background work.
/// Pass explicit roots to [`Extensions::discover`] or [`Extensions::discover_all`].
pub struct Extensions {
    entries: Vec<ExtensionRecord>,
    disabled_ids: HashSet<String>,
    settings_values: HashMap<String, HashMap<String, Value>>,
    agentic_enabled: bool,
    trusted: Trusted,
    running: Running,
    left_side_shown: bool,
    right_side_shown: bool,
    actions: Vec<AppAction>,
    notices: Vec<ExtensionNotice>,
    edit_requests: Vec<ExtensionEditRequest>,
    approved_edits: ApprovedEditQueue,
    ui_requests: Vec<ExtensionUiRequest>,
}

impl Default for Extensions {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            disabled_ids: HashSet::new(),
            settings_values: HashMap::new(),
            agentic_enabled: true,
            trusted: Trusted::default(),
            running: Running::default(),
            left_side_shown: true,
            right_side_shown: false,
            actions: Vec::new(),
            notices: Vec::new(),
            edit_requests: Vec::new(),
            approved_edits: ApprovedEditQueue::new(),
            ui_requests: Vec::new(),
        }
    }
}

impl Extensions {
    pub fn new() -> Self {
        Self::default()
    }

    // ---------------------------------------------------------------------
    // Discovery (explicit roots only)
    // ---------------------------------------------------------------------

    /// Discovers extension manifests from explicitly supplied `(root, source)` pairs.
    /// Deduplicates by case-insensitive extension ID (keeping the first found, as C# does).
    /// Returns the number of newly added extensions.
    pub fn discover(&mut self, roots: &[(PathBuf, ExtensionSource)]) -> usize {
        let mut added = 0;
        for (root, source) in roots {
            added += self.discover_folder(root, *source);
        }
        added
    }

    /// Discovers extension manifests directly inside a single explicitly supplied `root`.
    pub fn discover_folder(&mut self, root: &Path, source: ExtensionSource) -> usize {
        let manifests = discover_in_root(root, source, self.agentic_enabled);
        let mut added = 0;
        for manifest in manifests {
            if self
                .entries
                .iter()
                .any(|e| e.manifest.id.eq_ignore_ascii_case(&manifest.id))
            {
                continue;
            }
            let enabled = !self.is_disabled_key(&manifest.id);
            let trust = match source {
                ExtensionSource::BuiltIn => Trust::NotNeeded,
                // Whether its files are still the same is seen when it starts.
                ExtensionSource::User if self.trusted.knows(&manifest.folder) => Trust::Given,
                ExtensionSource::User => Trust::Missing,
            };
            self.entries.push(ExtensionRecord {
                trust,
                failed: manifest.wrong.clone(),
                manifest,
                enabled,
                runtime: None,
                runs: None,
            });
            added += 1;
        }
        self.guard_extensions();
        added
    }

    /// Convenience helper accepting optional explicit built-in and user roots.
    pub fn discover_all(
        &mut self,
        built_in_root: Option<&Path>,
        user_root: Option<&Path>,
    ) -> usize {
        let mut added = 0;
        if let Some(root) = built_in_root {
            added += self.discover_folder(root, ExtensionSource::BuiltIn);
        }
        if let Some(root) = user_root {
            added += self.discover_folder(root, ExtensionSource::User);
        }
        added
    }

    /// Clears all discovered extensions and shuts down active runtimes.
    pub fn clear(&mut self) {
        for index in 0..self.entries.len() {
            self.stop(index);
        }
        self.entries.clear();
        self.actions.clear();
        self.notices.clear();
        self.edit_requests.clear();
        self.ui_requests.clear();
    }

    // ---------------------------------------------------------------------
    // Enablement & settings
    // ---------------------------------------------------------------------

    pub fn set_agentic_enabled(&mut self, enabled: bool) {
        self.agentic_enabled = enabled;
    }

    /// Reads which extensions of the user may run, from the file in Hex's own folder. Says why if it can't be read, and
    /// then none may.
    pub fn read_trusted(&mut self, file: PathBuf) -> Option<String> {
        let (trusted, wrong) = Trusted::read(file);
        self.trusted = trusted;
        self.trusted.forget_missing();
        wrong
    }

    /// The checksum with which an extension of the user was trusted.
    pub fn trusted_sum(&self, id: &str) -> Option<String> {
        self.trusted.sum_of(&self.get(id)?.manifest.folder).map(str::to_owned)
    }

    /// Reads an extension of the user for the question whether it may run. Nothing of it is run or compiled.
    pub fn look_at(&mut self, id: &str) -> Result<Look, ExtensionError> {
        self.heed_the_record();
        let known = &self.get(id).ok_or_else(|| ExtensionError::NotFound(id.to_owned()))?.manifest;
        if known.format != ExtensionManifestFormat::Project {
            return Err(ExtensionError::TooOld(known.id.clone()));
        }
        let unreadable = |message| ExtensionError::Runtime { extension: known.id.clone(), message };
        let files = OwnFiles::read(&known.folder).map_err(unreadable)?;
        let manifest = running::manifest_of(known, &files)?;
        Ok(Look { manifest, files: Arc::new(files), was_trusted: self.trusted.knows(&known.folder) })
    }

    /// Somebody said yes to these files, so they run now and at each start until one of them changes.
    pub fn trust(&mut self, look: Look) -> Result<(), ExtensionError> {
        let id = look.manifest.id;
        let index = self.find_index(&id).ok_or_else(|| ExtensionError::NotFound(id.clone()))?;
        if let Err(why) = self.trusted.give(&look.files) {
            self.note(index, format!("It runs now, but Hex will ask again at its next start. {why}"));
        }
        self.disabled_ids.remove(&id.to_ascii_lowercase());
        self.entries[index].enabled = true;
        self.activate_index(index, Some(Prepared::of_files(id, look.files)))
    }

    /// The extension stops at once and doesn't start again before somebody is asked anew.
    pub fn take_trust_back(&mut self, id: &str) -> Result<(), ExtensionError> {
        let index = self.find_index(id).ok_or_else(|| ExtensionError::NotFound(id.to_owned()))?;
        self.stop(index);
        self.approved_edits.clear_for_extension(id);
        let entry = &mut self.entries[index];
        entry.failed = None;
        entry.trust = Trust::Missing;
        let folder = entry.manifest.folder.clone();
        if let Err(why) = self.trusted.take_back(&folder) {
            self.note(index, format!("It is stopped, but Hex couldn't write that down and will start it again. {why}"));
        }
        Ok(())
    }

    fn note(&mut self, index: usize, text: String) {
        let manifest = &self.entries[index].manifest;
        self.notices.push(ExtensionNotice::Notify {
            extension_id: manifest.id.clone(),
            extension_name: manifest.name.clone(),
            text,
            is_error: true,
        });
    }

    pub fn set_disabled_ids(&mut self, ids: impl IntoIterator<Item = String>) {
        self.disabled_ids = ids.into_iter().map(|s| s.to_ascii_lowercase()).collect();
        for index in 0..self.entries.len() {
            let disabled = self.is_disabled_key(&self.entries[index].manifest.id);
            self.entries[index].enabled = !disabled;
            if disabled {
                self.stop(index);
            }
        }
    }

    pub fn disabled_ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = self.disabled_ids.iter().cloned().collect();
        ids.sort();
        ids
    }

    pub fn is_enabled(&self, id: &str) -> bool {
        self.get(id).is_some_and(|e| e.enabled)
    }

    /// Enables or disables an extension. Enabling a HIDL extension activates it;
    /// disabling shuts down its runtime and clears its contributed commands/views.
    pub fn set_enabled(&mut self, id: &str, enabled: bool) -> Result<(), ExtensionError> {
        let key = id.to_ascii_lowercase();
        if enabled {
            self.disabled_ids.remove(&key);
        } else {
            self.disabled_ids.insert(key);
        }

        let Some(index) = self.find_index(id) else {
            return Err(ExtensionError::NotFound(id.to_owned()));
        };
        self.entries[index].enabled = enabled;
        if enabled {
            self.entries[index].failed = None;
            if self.entries[index].manifest.format != ExtensionManifestFormat::ModuleJson {
                return self.activate_index(index, None);
            }
            Ok(())
        } else {
            self.stop(index);
            self.entries[index].failed = None;
            Ok(())
        }
    }

    pub fn settings_schema(&self, id: &str) -> &[ExtensionSetting] {
        self.get(id)
            .map(|e| e.manifest.settings.as_slice())
            .unwrap_or(&[])
    }

    pub fn setting_value(&self, id: &str, key: &str) -> Option<Value> {
        if let Some(map) = self.find_settings_map(id)
            && let Some(val) = map.get(key)
        {
            return Some(val.clone());
        }
        self.get(id)?
            .manifest
            .settings
            .iter()
            .find(|s| s.key == key)
            .map(|s| s.default.clone())
    }

    pub fn set_setting_value(
        &mut self,
        id: &str,
        key: &str,
        raw_value: Value,
    ) -> Result<(), ExtensionError> {
        let Some(index) = self.find_index(id) else {
            return Err(ExtensionError::NotFound(id.to_owned()));
        };
        let fitted = if let Some(decl) = self.entries[index]
            .manifest
            .settings
            .iter()
            .find(|s| s.key == key)
        {
            decl.fitted(&raw_value)
                .ok_or_else(|| ExtensionError::InvalidSettingValue {
                    extension: self.entries[index].manifest.id.clone(),
                    key: key.to_owned(),
                })?
        } else {
            raw_value
        };

        let ext_id = self.entries[index].manifest.id.clone();
        self.settings_values
            .entry(ext_id.to_ascii_lowercase())
            .or_default()
            .insert(key.to_owned(), fitted.clone());
        self.setting_in_machine(index, key, &fitted);

        let should_notify = self.entries[index].enabled && self.entries[index].failed.is_none();
        let mut pending_res = None;
        if let Some(rt) = self.entries[index].runtime.as_mut() {
            rt.set_setting(key, fitted.clone());
            if should_notify {
                pending_res = Some(rt.raise_optional(
                    &ext_id,
                    "on_setting",
                    vec![Value::String(key.to_owned()), fitted],
                ));
            }
        }
        if let Some(res) = pending_res {
            self.collect_effects_from(index);
            if let Err(err) = res {
                self.entries[index].failed = Some(err.to_string());
                return Err(err);
            }
        }
        Ok(())
    }

    pub fn all_settings_values(&self) -> &HashMap<String, HashMap<String, Value>> {
        &self.settings_values
    }

    pub fn restore_settings_values(&mut self, values: HashMap<String, HashMap<String, Value>>) {
        self.settings_values = values
            .into_iter()
            .map(|(k, v)| (k.to_ascii_lowercase(), v))
            .collect();
    }

    // ---------------------------------------------------------------------
    // Activation & lifecycle events
    // ---------------------------------------------------------------------

    /// Loads and starts a single discovered HIDL extension (`on_start(hex)`).
    /// Packaged `module.json` manifests are validated for ABI compatibility only
    /// (no dynamic libraries or child processes are loaded).
    pub fn activate(&mut self, id: &str) -> Result<(), ExtensionError> {
        let Some(index) = self.find_index(id) else {
            return Err(ExtensionError::NotFound(id.to_owned()));
        };
        if !self.entries[index].enabled {
            return Err(ExtensionError::Disabled(
                self.entries[index].manifest.id.clone(),
            ));
        }
        self.activate_index(index, None)
    }

    /// Starts an extension from what another thread has read of it. `None` when it isn't to be started any more, since
    /// somebody switched it off meanwhile, took the trust in it back, or it was started some other way.
    pub fn activate_prepared(&mut self, prepared: Prepared) -> Option<Result<(), ExtensionError>> {
        let index = self.find_index(&prepared.id)?;
        let entry = &self.entries[index];
        if !entry.enabled
            || entry.is_active()
            || entry.trust == Trust::Missing
        {
            return None;
        }
        Some(self.activate_index(index, Some(prepared)))
    }

    pub fn deactivate(&mut self, id: &str) -> bool {
        let Some(index) = self.find_index(id) else {
            return false;
        };
        self.stop(index)
    }

    /// Activates every enabled HIDL extension in discovery order.
    pub fn activate_enabled(&mut self) -> Vec<(String, Result<(), ExtensionError>)> {
        let mut results = Vec::new();
        for index in 0..self.entries.len() {
            if !self.entries[index].enabled {
                continue;
            }
            if self.entries[index].manifest.format == ExtensionManifestFormat::ModuleJson {
                continue;
            }
            let id = self.entries[index].manifest.id.clone();
            let res = self.activate_index(index, None);
            results.push((id, res));
        }
        results
    }

    /// Takes the lines of the last snapshot back from the extensions, so that the next one can
    /// change them where the text was edited instead of copying all of it. `None` if an extension wrote into them.
    pub fn take_editor_lines(&mut self) -> Option<Arc<Vec<String>>> {
        for entry in &mut self.entries {
            if let Some(rt) = entry.runtime.as_mut() {
                rt.effects_mut().editor.lines = Arc::default();
            }
        }
        let mut screen = self.running.screen.borrow_mut();
        let lines = std::mem::take(&mut screen.snapshot.lines);
        (!std::mem::take(&mut screen.is_written)).then_some(lines)
    }

    /// The lines each active extension was given.
    #[cfg(test)]
    pub(crate) fn given_lines(&self) -> Vec<Arc<Vec<String>>> {
        let running = self.entries.iter().filter_map(|e| e.runtime.as_ref());
        let shared = self.running.screen.borrow().snapshot.lines.clone();
        running
            .map(|rt| rt.effects_mut().editor.lines.clone())
            .chain([shared])
            .collect()
    }

    /// Updates the read-only snapshot of the active editor document exposed to extensions.
    pub fn set_editor_snapshot(&mut self, snapshot: EditorContextSnapshot) {
        for entry in &mut self.entries {
            if let Some(rt) = entry.runtime.as_mut() {
                rt.set_editor_snapshot(snapshot.clone());
            }
        }
        self.running.screen.borrow_mut().snapshot = snapshot;
    }

    pub fn set_sides_shown(&mut self, left: bool, right: bool) {
        self.left_side_shown = left;
        self.right_side_shown = right;
        for entry in &mut self.entries {
            if let Some(rt) = entry.runtime.as_mut() {
                rt.set_sides(left, right);
            }
        }
    }

    /// Dispatches a lifecycle event (e.g. `on_open`, `on_change`, `on_save`) to all
    /// active enabled extensions.
    /// Whether an extension that runs has a function for `event`. Without one the text of the
    /// editor needs no copy.
    pub fn listens_to(&self, event: &str) -> bool {
        let in_machines = match event {
            "on_open" => self.machines_listen_to(Event::Open),
            "on_save" => self.machines_listen_to(Event::Save),
            "on_change" => self.machines_listen_to(Event::Change),
            "on_tab" => self.machines_listen_to(Event::Tab),
            _ => false,
        };
        in_machines || self.entries.iter().any(|e| {
            let runtime = e.runtime.as_ref();
            e.enabled && e.failed.is_none() && runtime.is_some_and(|rt| rt.listens_to(event))
        })
    }

    pub fn raise_event(&mut self, event: &str, args: &[Value]) {
        for index in 0..self.entries.len() {
            if !self.entries[index].enabled || self.entries[index].failed.is_some() {
                continue;
            }
            let id = self.entries[index].manifest.id.clone();
            let Some(rt) = self.entries[index].runtime.as_mut() else {
                continue;
            };
            let res = rt.raise_optional(&id, event, args.to_vec());
            self.collect_effects_from(index);
            if let Err(err) = res {
                self.note_failure(index, &err);
            }
        }
    }

    /// An extension whose function threw is done for: kept as failed and said in a notice.
    fn note_failure(&mut self, index: usize, err: &ExtensionError) {
        let msg = err.to_string();
        self.entries[index].failed = Some(msg.clone());
        self.note(index, msg);
    }

    /// Whether [`Self::tick`] has something to do this frame (a timer is due, watched files are
    /// due a look), so the host can bring the editor snapshot up to date first and skip it otherwise.
    pub fn work_due(&self) -> bool {
        self.machines_due(Instant::now()) || self.entries.iter().any(|e| {
            e.enabled
                && e.failed.is_none()
                && e.runtime.as_ref().is_some_and(ActiveExtension::work_due)
        })
    }

    /// Per-frame: calls the timers that are due (`hex.every`, `hex.after`) and tells the extensions
    /// about watched files that changed and were left alone since (`on_file_changed`). Cheap when
    /// no extension has anything scheduled.
    pub fn tick(&mut self) {
        self.run_due_machines(Instant::now());
        for index in 0..self.entries.len() {
            if !self.entries[index].enabled || self.entries[index].failed.is_some() {
                continue;
            }
            let id = self.entries[index].manifest.id.clone();
            let Some(rt) = self.entries[index].runtime.as_mut() else {
                continue;
            };
            if !rt.has_scheduled_work() {
                continue;
            }
            let mut result = rt.run_due_timers(&id);
            if result.is_ok() {
                for path in rt.changed_watched_files() {
                    result = rt.raise_optional(
                        &id,
                        "on_file_changed",
                        vec![Value::String(path.to_string_lossy().into_owned())],
                    );
                    if result.is_err() {
                        break;
                    }
                }
            }
            self.collect_effects_from(index);
            if let Err(err) = result {
                self.note_failure(index, &err);
            }
        }
    }

    /// Text extensions copied with `hex.copy`, for the host to put on the clipboard.
    pub fn take_clipboard(&mut self) -> Vec<String> {
        let mut out = self.take_copied();
        for entry in &mut self.entries {
            if let Some(rt) = entry.runtime.as_mut() {
                out.extend(rt.take_clipboard());
            }
        }
        out
    }

    /// The folders of the workspace changed (`on_workspace_changed`).
    pub fn raise_on_workspace_changed(&mut self) {
        self.raise_event("on_workspace_changed", &[]);
    }

    /// A file was run (`on_run`).
    pub fn raise_on_run(&mut self, path: &Path) {
        self.raise_event(
            "on_run",
            &[Value::String(path.to_string_lossy().into_owned())],
        );
    }

    /// Tab pressed in the code of the file on screen with one caret and nothing selected: handed to
    /// each enabled extension's `on_tab(hex, file)` until one answers `true`, which is then all the
    /// key does (`HexExtensions.Tab`). `false` when none took it.
    pub fn raise_on_tab(&mut self, path: Option<&Path>) -> bool {
        let file = path.map_or(Value::Null, |p| {
            Value::String(p.to_string_lossy().into_owned())
        });
        for index in 0..self.entries.len() {
            if !self.entries[index].enabled || self.entries[index].failed.is_some() {
                continue;
            }
            if self.tab_in_machine(index) {
                return true;
            }
            let id = self.entries[index].manifest.id.clone();
            let Some(rt) = self.entries[index].runtime.as_mut() else {
                continue;
            };
            let result = rt.raise_returning(&id, "on_tab", vec![file.clone()]);
            self.collect_effects_from(index);
            match result {
                Ok(Some(Value::Bool(true))) => return true,
                Ok(_) => {}
                Err(err) => self.note_failure(index, &err),
            }
        }
        false
    }

    pub fn raise_on_open(&mut self, path: &Path) {
        self.raise_in_machines(Event::Open, &spoken_path(path));
        self.raise_event(
            "on_open",
            &[Value::String(path.to_string_lossy().into_owned())],
        );
    }

    pub fn raise_on_save(&mut self, path: &Path) {
        self.raise_in_machines(Event::Save, &spoken_path(path));
        self.raise_event(
            "on_save",
            &[Value::String(path.to_string_lossy().into_owned())],
        );
    }

    /// The older ones hear of it at once, the others when the typing rests.
    pub fn raise_on_change(&mut self, path: &Path) {
        self.note_typing(path);
        self.raise_event(
            "on_change",
            &[Value::String(path.to_string_lossy().into_owned())],
        );
    }

    // ---------------------------------------------------------------------
    // Queries & command invocation
    // ---------------------------------------------------------------------

    pub fn list(&self) -> &[ExtensionRecord] {
        &self.entries
    }

    pub fn get(&self, id: &str) -> Option<&ExtensionRecord> {
        self.find_index(id).map(|i| &self.entries[i])
    }

    /// Returns true if an enabled, non-failed built-in extension declares `native`.
    pub fn native_on(&self, native: &str) -> bool {
        self.entries.iter().any(|e| {
            e.enabled && e.failed.is_none() && e.manifest.native.as_deref() == Some(native)
        })
    }

    pub fn status_summary(&self) -> (usize, usize, usize) {
        let total = self.entries.len();
        let enabled = self.entries.iter().filter(|e| e.enabled).count();
        let active = self.entries.iter().filter(|e| e.is_active()).count();
        (total, enabled, active)
    }

    pub fn commands(&self) -> Vec<ExtensionCommandInfo> {
        let mut out = Vec::new();
        for entry in &self.entries {
            out.extend(entry.commands());
        }
        out
    }

    /// Owned palette action ID routed through [`AppAction::RunCommand`].
    pub fn command_action_id(cmd: &ExtensionCommandInfo) -> String {
        // A contributed view's entry already carries its `ext-view:` id.
        if cmd.id.starts_with("ext-view:") {
            return cmd.id.clone();
        }
        format!("ext:{}:{}", cmd.extension_id, cmd.name)
    }

    /// Palette entries that open the contributed views that apply to a document (`path`, `defines`
    /// are its `#define`s), routed as `ext-view:<extension>:<view>`. C# puts a button for each at
    /// the end of the tabs; the palette has them for the same files.
    pub fn view_commands(
        &self,
        path: Option<&Path>,
        defines: &[&str],
    ) -> Vec<ExtensionCommandInfo> {
        let mut out = Vec::new();
        for entry in &self.entries {
            for view in entry.views() {
                if !view_matches_document(&view, path, defines) {
                    continue;
                }
                out.push(ExtensionCommandInfo {
                    id: format!("ext-view:{}:{}", entry.manifest.id, view.id),
                    title: view.title.clone(),
                    extension_id: entry.manifest.id.clone(),
                    extension_name: entry.manifest.name.clone(),
                    name: view.title,
                    shortcut: None,
                });
            }
        }
        out
    }

    /// Owned palette label matching C# `"{extension.Name}: {name} ({key})"`.
    pub fn command_palette_label(cmd: &ExtensionCommandInfo) -> String {
        match &cmd.shortcut {
            Some(key) if !key.is_empty() => {
                format!("{}: {}   ({key})", cmd.extension_name, cmd.name)
            }
            _ => format!("{}: {}", cmd.extension_name, cmd.name),
        }
    }

    pub fn views(&self) -> Vec<ExtensionViewContribution> {
        let mut out = Vec::new();
        for entry in &self.entries {
            out.extend(entry.views());
        }
        out
    }

    /// Executes a registered extension command by extension ID and command name.
    pub fn invoke_command(
        &mut self,
        extension_id: &str,
        command_name: &str,
    ) -> Result<(), ExtensionError> {
        let Some(index) = self.find_index(extension_id) else {
            return Err(ExtensionError::NotFound(extension_id.to_owned()));
        };
        if !self.entries[index].enabled {
            return Err(ExtensionError::Disabled(
                self.entries[index].manifest.id.clone(),
            ));
        }
        if self.entries[index].runs.is_some() {
            return self.command_in_machine(index, command_name);
        }
        let id = self.entries[index].manifest.id.clone();
        let Some(rt) = self.entries[index].runtime.as_mut() else {
            return Err(ExtensionError::NotActive(id));
        };
        let res = rt.invoke_command(&id, command_name);
        self.collect_effects_from(index);
        if let Err(err) = &res {
            self.entries[index].failed = Some(err.to_string());
        }
        res
    }

    /// Convenience dispatcher for `AppAction::RunCommand("ext:<id>:<command>")`.
    pub fn handle_run_command(&mut self, command_id: &str) -> Option<Result<(), ExtensionError>> {
        let rest = command_id.strip_prefix("ext:")?;
        let (ext_id, cmd_name) = rest.split_once(':')?;
        Some(self.invoke_command(ext_id, cmd_name))
    }

    /// Invokes a callback previously returned inside an [`ExtensionUiRequest`].
    pub fn invoke_ui_callback(
        &mut self,
        extension_id: &str,
        callback: &Value,
        args: Vec<Value>,
    ) -> Result<(), ExtensionError> {
        let Some(index) = self.find_index(extension_id) else {
            return Err(ExtensionError::NotFound(extension_id.to_owned()));
        };
        let id = self.entries[index].manifest.id.clone();
        let Some(rt) = self.entries[index].runtime.as_mut() else {
            return Err(ExtensionError::NotActive(id));
        };
        let res = rt.invoke_callback(&id, callback, args);
        self.collect_effects_from(index);
        if let Err(err) = &res {
            self.entries[index].failed = Some(err.to_string());
        }
        res
    }

    // ---------------------------------------------------------------------
    // Draining queued host effects
    // ---------------------------------------------------------------------

    pub fn drain_actions(&mut self) -> Vec<AppAction> {
        std::mem::take(&mut self.actions)
    }

    pub fn drain_notices(&mut self) -> Vec<ExtensionNotice> {
        std::mem::take(&mut self.notices)
    }

    pub fn drain_edit_requests(&mut self) -> Vec<ExtensionEditRequest> {
        std::mem::take(&mut self.edit_requests)
    }

    pub fn drain_ui_requests(&mut self) -> Vec<ExtensionUiRequest> {
        std::mem::take(&mut self.ui_requests)
    }

    pub fn approved_edits(&self) -> &ApprovedEditQueue {
        &self.approved_edits
    }

    pub fn approved_edits_mut(&mut self) -> &mut ApprovedEditQueue {
        &mut self.approved_edits
    }

    /// Moves drained `edit_requests` into the caller-reviewed [`ApprovedEditQueue`].
    pub fn stage_edits_for_approval(&mut self) -> usize {
        let count = self.edit_requests.len();
        let queued = std::mem::take(&mut self.edit_requests);
        self.approved_edits.extend(queued);
        count
    }

    // ---------------------------------------------------------------------
    // Horizon.UI manager & contributed view mount / dispatch APIs
    // ---------------------------------------------------------------------

    /// Returns contributed views applicable to a document (`when` matches `.ext` or `#define`).
    pub fn views_for_document(
        &self,
        path: Option<&Path>,
        defines: &[&str],
    ) -> Vec<ExtensionViewContribution> {
        self.views()
            .into_iter()
            .filter(|v| view_matches_document(v, path, defines))
            .collect()
    }

    /// Constructs a real Horizon.UI [`ExtensionsManagerView`] populated from this registry.
    pub fn mount_manager_view(&self) -> ExtensionsManagerView {
        let mut view = ExtensionsManagerView::from_registry(self);
        view.set_notices(self.notices.clone());
        view.set_pending_edits(self.approved_edits.pending().to_vec());
        view
    }

    /// Refreshes an existing [`ExtensionsManagerView`] from this registry.
    pub fn sync_manager_view(&self, view: &mut ExtensionsManagerView) {
        view.sync_from(self);
        view.set_notices(self.notices.clone());
        view.set_pending_edits(self.approved_edits.pending().to_vec());
    }

    /// Dispatches one action emitted by [`ExtensionsManagerView`].
    /// Returns `Ok(Some(request))` when an edit is approved from [`Self::approved_edits_mut`]
    /// so the host can apply it to the real `Editor`; `OpenView` pushes
    /// `AppAction::RunCommand("ext-view:<ext_id>:<view_id>")` to `drain_actions()`.
    pub fn apply_manager_action(
        &mut self,
        action: ManagerAction,
    ) -> Result<Option<ExtensionEditRequest>, ExtensionError> {
        match action {
            ManagerAction::SetEnabled {
                extension_id,
                enabled,
            } => {
                self.set_enabled(&extension_id, enabled)?;
                if !enabled {
                    self.approved_edits.clear_for_extension(&extension_id);
                }
                Ok(None)
            }
            ManagerAction::Activate { extension_id } => {
                self.activate(&extension_id)?;
                Ok(None)
            }
            ManagerAction::Deactivate { extension_id } => {
                self.deactivate(&extension_id);
                self.approved_edits.clear_for_extension(&extension_id);
                Ok(None)
            }
            // Only the window can ask.
            ManagerAction::AskForTrust { extension_id } => {
                self.actions.push(AppAction::RunCommand(format!("{ASK_FOR_TRUST}{extension_id}")));
                Ok(None)
            }
            ManagerAction::TakeTrustBack { extension_id } => {
                self.take_trust_back(&extension_id)?;
                Ok(None)
            }
            ManagerAction::SetSetting {
                extension_id,
                key,
                value,
            } => {
                self.set_setting_value(&extension_id, &key, value)?;
                Ok(None)
            }
            ManagerAction::RunCommand {
                extension_id,
                command,
            } => {
                self.invoke_command(&extension_id, &command)?;
                Ok(None)
            }
            ManagerAction::OpenView {
                extension_id,
                view_id,
            } => {
                self.actions.push(AppAction::RunCommand(format!(
                    "ext-view:{extension_id}:{view_id}"
                )));
                Ok(None)
            }
            ManagerAction::ApproveEdit(id) => Ok(self.approved_edits.approve(id)),
            ManagerAction::RejectEdit(id) => {
                self.approved_edits.reject(id);
                Ok(None)
            }
            ManagerAction::DismissNotice(idx) => {
                if idx < self.notices.len() {
                    self.notices.remove(idx);
                }
                Ok(None)
            }
        }
    }

    /// Creates a real Horizon.UI [`ExtensionContributedView`] and loads its confined `.hor` layout.
    pub fn mount_contributed_view(
        &self,
        extension_id: &str,
        view_id: &str,
    ) -> Result<ExtensionContributedView, ExtensionError> {
        let Some(rec) = self.get(extension_id) else {
            return Err(ExtensionError::NotFound(extension_id.to_owned()));
        };
        let Some(contrib) = rec.views().into_iter().find(|v| v.id == view_id) else {
            return Err(ExtensionError::InvalidManifest {
                path: rec.manifest.manifest_path.clone(),
                reason: format!("view '{view_id}' is not registered by '{extension_id}'"),
            });
        };
        let mut view = ExtensionContributedView::new(
            contrib,
            rec.manifest.name.clone(),
            rec.manifest.folder.clone(),
        );
        let _ = view.load_layout();
        view.set_pending_edits(self.approved_edits.pending().to_vec());
        Ok(view)
    }

    /// Dispatches one action emitted by [`ExtensionContributedView`].
    pub fn apply_view_host_action(
        &mut self,
        action: ViewHostAction,
    ) -> Result<Option<ExtensionEditRequest>, ExtensionError> {
        match action {
            ViewHostAction::Reload { extension_id, .. } => {
                self.activate(&extension_id)?;
                Ok(None)
            }
            ViewHostAction::Close { .. } | ViewHostAction::CancelPrompt => Ok(None),
            ViewHostAction::InvokeMenuItem {
                extension_id,
                callback,
            } => {
                self.invoke_ui_callback(&extension_id, &callback, Vec::new())?;
                Ok(None)
            }
            ViewHostAction::SubmitPrompt {
                extension_id,
                callback,
                value,
            } => {
                self.invoke_ui_callback(&extension_id, &callback, vec![Value::String(value)])?;
                Ok(None)
            }
            ViewHostAction::ApproveEdit(id) => Ok(self.approved_edits.approve(id)),
            ViewHostAction::RejectEdit(id) => {
                self.approved_edits.reject(id);
                Ok(None)
            }
        }
    }

    // ---------------------------------------------------------------------
    // Private helpers
    // ---------------------------------------------------------------------

    fn is_disabled_key(&self, id: &str) -> bool {
        self.disabled_ids.contains(&id.to_ascii_lowercase())
    }

    fn find_index(&self, id: &str) -> Option<usize> {
        self.entries
            .iter()
            .position(|e| e.manifest.id.eq_ignore_ascii_case(id))
    }

    fn find_settings_map(&self, id: &str) -> Option<&HashMap<String, Value>> {
        self.settings_values.get(&id.to_ascii_lowercase())
    }

    fn activate_index(
        &mut self,
        index: usize,
        prepared: Option<Prepared>,
    ) -> Result<(), ExtensionError> {
        let entry = &mut self.entries[index];
        entry.failed = None;
        if let Some(module) = &entry.manifest.module {
            if !module.is_host_abi_compatible(CURRENT_HOST_ABI) {
                let err = ExtensionError::InvalidManifest {
                    path: entry.manifest.manifest_path.clone(),
                    reason: format!(
                        "incompatible host ABI '{}' (expected '{CURRENT_HOST_ABI}')",
                        module.host_abi
                    ),
                };
                entry.failed = Some(err.to_string());
                return Err(err);
            }
            return Ok(());
        }

        if entry.manifest.format == ExtensionManifestFormat::Project {
            let started = self.start_machine(index, prepared.and_then(|prepared| prepared.project));
            // That somebody has to be asked first is no failure of the extension.
            if let Err(err) = &started && !err.is_about_trust() {
                self.entries[index].failed = Some(err.to_string());
            }
            return started;
        }
        // It reads its files one by one while it runs, so nobody could say what was trusted.
        if entry.manifest.source == ExtensionSource::User {
            return Err(ExtensionError::TooOld(entry.manifest.id.clone()));
        }

        let initial_settings = self
            .settings_values
            .get(&entry.manifest.id.to_ascii_lowercase())
            .cloned()
            .unwrap_or_default();

        let mut rt = match ActiveExtension::load(
            &mut entry.manifest,
            initial_settings,
            self.running.screen.borrow().snapshot.clone(),
            self.left_side_shown,
            self.right_side_shown,
            prepared.as_ref(),
        ) {
            Ok(rt) => rt,
            Err(err) => {
                entry.failed = Some(err.to_string());
                return Err(err);
            }
        };

        let start_res = rt.call_on_start(&entry.manifest.id);
        entry.runtime = Some(rt);
        self.collect_effects_from(index);
        if let Err(err) = start_res {
            self.entries[index].failed = Some(err.to_string());
            return Err(err);
        }
        Ok(())
    }

    fn collect_effects_from(&mut self, index: usize) {
        let id_key = self.entries[index].manifest.id.to_ascii_lowercase();
        let Some(rt) = self.entries[index].runtime.as_ref() else {
            return;
        };
        let mut eff = rt.effects_mut();
        let found = std::mem::take(&mut eff.diagnostics);
        self.notices.append(&mut eff.notices);
        self.actions.append(&mut eff.actions);
        self.edit_requests.append(&mut eff.edits);
        self.ui_requests.append(&mut eff.ui_requests);
        if !eff.settings_dirty.is_empty() {
            let store = self.settings_values.entry(id_key).or_default();
            for (k, v) in eff.settings_dirty.drain() {
                self.running.new_values.insert((self.entries[index].manifest.id.clone(), k.clone()));
                store.insert(k, v);
            }
        }
        drop(eff);
        let id = self.entries[index].manifest.id.clone();
        for (file, items) in found {
            self.set_problems(&id, file, items);
        }
    }
}
