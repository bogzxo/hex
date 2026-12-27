//! Complete Hex Settings & Keyboard Shortcuts panel widget built on Horizon.UI.
//!
//! Translates the C# `DawnScene.Settings`, `DawnScene.SettingsScope`, and
//! `DawnScene.KeysWindow` surfaces into a single real [`Widget`]:
//! - Top view tabs: **Preferences** (full `horizon_ui::settings::SettingsPage` with categories,
//!   search filtering, advanced disclosures, modified accent indicators, per-row reset, and
//!   keyboard navigation) and **Keyboard Shortcuts** (sortable Command / Keybinding / When /
//!   Source table, `@modified` / `@conflicts` / `@source:*` / `@when:*` filtering, live key/chord
//!   capture, conflict resolution with Replace / Keep Both / Cancel, and Reset All).
//! - **User | Workspace** scope switch with `"Set by workspace"` / `"Also in user"` row notes.
//! - Explicit **Save / Cancel / Defaults** workflow bar with dirty tracking, inline reset
//!   confirmation, and clear status/error/credential-store notices (never echoes secret text).

use horizon_ui::look::corner;
use super::appearance;
use super::choices::{host_choices, known_choices};
use super::keybindings::{KeySource, Keybindings, KeysFilter};
use super::model::{
    CredentialStore, HexSettings, SecretStatus, SettingsScope, UnavailableCredentialStore,
};
use super::persistence::save_to_with_store;
use super::text::said;
use super::ui::{BUILT_IN_PARTS, build_settings_page};
use super::workspace::is_workspace_key;
use glam::Vec2;
use horizon_ui::look::parts::{self, Face, Variant};
use horizon_ui::look::State;
use horizon_core::{Color, Rect};
use horizon_graphics::{Canvas, Font};
use horizon_input::{
    Event, InputEvent, Key, Modifiers, MouseButton, Phase, Pointer, Scroll, ScrollPhase, ScrollUnit,
};
use horizon_ui::commands::{KeyChord, KeyStroke, format_chord};
use horizon_ui::motion::ScrollEase;
use horizon_ui::settings::{
    OnMalformed, SettingKind, SettingsPage, SettingsSource, SettingsStorage, UiSetting,
};
use horizon_ui::{Action, Cursor, EventCtx, Paint, Theme, Widget};
use std::{cell::RefCell, path::PathBuf, rc::Rc};

const TOP_BAR_H: f32 = 40.0;
const SCOPE_BAR_H: f32 = 36.0;
const BANNER_H: f32 = 28.0;
const PRESET_BAR_H: f32 = 38.0;
const OS_ROW_H: f32 = 26.0;
const MAX_PRESET_CHIPS: usize = 12;
const FOOTER_H: f32 = 42.0;
const KEYS_TOOLBAR_H: f32 = 36.0;
const KEYS_HEADER_H: f32 = 26.0;
const KEYS_ROW_H: f32 = 26.0;
const PAD: f32 = 16.0;
const GAP: f32 = 8.0;

/// Active view inside [`SettingsPanel`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SettingsPanelTab {
    #[default]
    Preferences,
    KeyboardShortcuts,
}

/// Sort column in the Keyboard Shortcuts table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum KeysSortColumn {
    #[default]
    Command,
    Keybinding,
    When,
    Source,
}

/// Visual tone for the status/error banner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusTone {
    Info,
    Success,
    Warning,
    Error,
}

/// User-visible notice shown in [`SettingsPanel`]'s banner. Never carries secret material.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsPanelStatus {
    pub tone: StatusTone,
    pub message: String,
}

/// Action requested by an Install/Uninstall button in `Hex · Modules`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ModuleButtonAction {
    Install(crate::modules::ModuleId),
    Uninstall(crate::modules::ModuleId),
}

struct ModuleSettingsSource {
    settings: Rc<RefCell<HexSettings>>,
    catalog: Vec<UiSetting>,
}

impl ModuleSettingsSource {
    fn new(settings: Rc<RefCell<HexSettings>>, registry: &crate::modules::ModuleRegistry) -> Self {
        use crate::modules::{ModuleId, ModuleInstallState};
        let mut catalog = Vec::new();
        for id in [ModuleId::Hidl, ModuleId::Dusk] {
            catalog.push(
                UiSetting::new(
                    id.setting_key(),
                    format!("{} Module", id.title()),
                    SettingKind::Flag,
                    format!("{} ({})", id.description(), id.github_repo()),
                )
                .group(super::ui::MODULES),
            );
        }
        for id in [ModuleId::Hidl, ModuleId::Engine] {
            let state = registry.install_state(id);
            let buttons = match state {
                ModuleInstallState::Installed {
                    dev_fallback: false,
                    ..
                } => vec!["Uninstall"],
                ModuleInstallState::Installed {
                    dev_fallback: true, ..
                } => vec!["Install Release"],
                ModuleInstallState::BuiltIn => vec![],
                ModuleInstallState::Downloading => vec!["Downloading..."],
                ModuleInstallState::NotInstalled | ModuleInstallState::Error(_) => vec!["Install"],
            };
            catalog.push(
                UiSetting::new(
                    format!("module_action_{}", id.id()),
                    format!("{} Package", id.title()),
                    SettingKind::Text,
                    format!(
                        "{}, releases at github.com/{}",
                        state.badge(),
                        id.github_repo()
                    ),
                )
                .group(super::ui::MODULES)
                .buttons(buttons)
                .buttons_only(),
            );
        }
        Self { settings, catalog }
    }
}

impl SettingsSource for ModuleSettingsSource {
    fn section(&self) -> &str {
        "modules"
    }

    fn settings(&self) -> &[UiSetting] {
        &self.catalog
    }

    fn get(&self, key: &str) -> Option<horizon_hidl::Value> {
        let id = key.strip_prefix("module_")?;
        if id.starts_with("action_") {
            return Some(horizon_hidl::Value::String(String::new()));
        }
        Some(horizon_hidl::Value::Bool(
            self.settings.borrow().module_enabled(id),
        ))
    }

    fn is_modified(&self, key: &str) -> bool {
        let Some(id) = key.strip_prefix("module_") else {
            return false;
        };
        if id.starts_with("action_") {
            return false;
        }
        !self.settings.borrow().module_enabled(id)
    }

    fn set(&mut self, key: &str, value: horizon_hidl::Value) {
        if let Some(id) = key.strip_prefix("module_")
            && !id.starts_with("action_")
            && let horizon_hidl::Value::Bool(on) = value
        {
            self.settings.borrow_mut().set_module_enabled(id, on);
        }
    }

    fn reset(&mut self, key: &str) {
        if let Some(id) = key.strip_prefix("module_")
            && !id.starts_with("action_")
        {
            self.settings.borrow_mut().set_module_enabled(id, true);
        }
    }

    fn default_value(&self, key: &str) -> Option<horizon_hidl::Value> {
        let id = key.strip_prefix("module_")?;
        (!id.starts_with("action_")).then_some(horizon_hidl::Value::Bool(true))
    }
}

/// Events emitted to the Hex app host via [`SettingsPanel::take_events`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingsPanelEvent {
    /// A preference changed in memory (or in workspace scope).
    SettingChanged { key: String, scope: SettingsScope },
    /// Keyboard bindings changed in memory.
    KeybindingsChanged,
    /// Save succeeded (may still carry a non-secret warning, e.g. credential store unavailable).
    Saved { credential_warning: bool },
    /// Save failed with a non-secret error message.
    SaveFailed { message: String },
    /// Cancel/Revert restored the baseline snapshot.
    Cancelled,
    /// Defaults were confirmed and applied.
    DefaultsRestored {
        tab: SettingsPanelTab,
        scope: SettingsScope,
    },
    /// A transient toast notice emitted by the panel (e.g. Look/Theme switched, with optional
    /// Undo command id). Avoids pinning a permanent green banner inside Settings.
    Notice {
        tone: StatusTone,
        message: String,
        undo_command: Option<String>,
    },
    /// User pressed Escape when not capturing or confirming.
    CloseRequested,
}

#[derive(Debug, Clone)]
struct PendingClash {
    command: String,
    label: String,
    chord_text: String,
    /// The other commands on the same chord (what Replace takes it off).
    others: Vec<String>,
}

#[derive(Debug, Clone, Default)]
struct KeysUiState {
    filter_text: String,
    filter_focused: bool,
    selected_index: usize,
    scroll: f32,
    scroll_ease: ScrollEase,
    sort_column: KeysSortColumn,
    sort_desc: bool,
    capturing: bool,
    capture_first: Option<KeyStroke>,
    /// The id and the label of the command that gets the key.
    capture_target: Option<(String, String)>,
    pending_clash: Option<PendingClash>,
}

#[derive(Debug, Clone, Copy, Default)]
struct ButtonRects {
    tab_prefs: Rect,
    tab_keys: Rect,
    scope_user: Rect,
    scope_workspace: Rect,
    btn_save: Rect,
    btn_cancel: Rect,
    btn_defaults: Rect,
    confirm_yes: Rect,
    confirm_no: Rect,
    keys_filter: Rect,
    keys_record: Rect,
    keys_clear_key: Rect,
    keys_reset_row: Rect,
    keys_reset_all: Rect,
    keys_headers: [Rect; 4],
    clash_replace: Rect,
    clash_keep_both: Rect,
    clash_cancel: Rect,
    keys_list: Rect,
    body: Rect,
    preset_bar: Rect,
    preset_chips: [Rect; MAX_PRESET_CHIPS],
    preset_chip_count: usize,
    preset_save: Rect,
    preset_delete: Rect,
    preset_undo: Rect,
    os_row: Rect,
    os_pills: [Rect; 3],
    os_pill_count: usize,
}

/// Complete retained Horizon.UI widget hosting Hex Preferences and Keyboard Shortcuts.
pub struct SettingsPanel {
    settings: Rc<RefCell<HexSettings>>,
    baseline_settings: HexSettings,
    keybindings: Rc<RefCell<Keybindings>>,
    baseline_keys: Keybindings,
    storage: Option<Rc<dyn SettingsStorage>>,
    credential_store: Rc<dyn CredentialStore>,
    user_path: Option<PathBuf>,
    keys_path: Option<PathBuf>,
    tab: SettingsPanelTab,
    scope: SettingsScope,
    page: SettingsPage,
    keys_ui: KeysUiState,
    preference_wheel_remaining: [f32; 2],
    preference_event_context: Option<(Font, bool)>,
    confirming_defaults: bool,
    dirty: bool,
    status: Option<SettingsPanelStatus>,
    events: Vec<SettingsPanelEvent>,
    module_requests: Vec<ModuleButtonAction>,
    hover_point: Option<Vec2>,
    last_rects: RefCell<ButtonRects>,
    last_bounds: Rect,
    /// `version` of what the machine offered the Terminal `font` / `profile` rows when the page
    /// was built, and how many more once-a-second looks are worth it (the fonts and WSL
    /// distributions come in on threads of their own, in the first seconds).
    choices_version: u32,
    choices_looks_left: u8,
    choices_clock: f32,
    /// What the last preset applied changed, for *Undo Preset Change*.
    preset_undo: Option<appearance::PresetUndo>,
    /// What the OS asks for (the host reads the platform and says so).
    os_accessibility: appearance::OsAccessibility,
}

/// Once-a-second looks at what the machine offers the Terminal rows, per build of the page.
const CHOICES_LOOKS: u8 = 30;

impl SettingsPanel {
    /// Creates a new panel with side-effect-free defaults (performs no disk I/O).
    pub fn new(settings: Rc<RefCell<HexSettings>>, keybindings: Rc<RefCell<Keybindings>>) -> Self {
        let baseline_settings = settings.borrow().snapshot();
        let baseline_keys = keybindings.borrow().clone();
        let page = build_settings_page(Rc::clone(&settings), SettingsScope::User, None);
        Self {
            settings,
            baseline_settings,
            keybindings,
            baseline_keys,
            storage: None,
            credential_store: Rc::new(UnavailableCredentialStore),
            user_path: None,
            keys_path: None,
            tab: SettingsPanelTab::Preferences,
            scope: SettingsScope::User,
            page,
            keys_ui: KeysUiState::default(),
            preference_wheel_remaining: [0.0; 2],
            preference_event_context: None,
            confirming_defaults: false,
            dirty: false,
            status: None,
            events: Vec::new(),
            module_requests: Vec::new(),
            hover_point: None,
            last_rects: RefCell::new(ButtonRects::default()),
            last_bounds: Rect::ZERO,
            choices_version: 0,
            choices_looks_left: CHOICES_LOOKS,
            // The first tick of a shown window looks at once.
            choices_clock: 1.0,
            preset_undo: None,
            os_accessibility: appearance::OsAccessibility::default(),
        }
    }

    pub fn with_storage(mut self, storage: Rc<dyn SettingsStorage>) -> Self {
        self.storage = Some(Rc::clone(&storage));
        self.rebuild_page();
        self
    }

    pub fn with_paths(mut self, user_path: Option<PathBuf>, keys_path: Option<PathBuf>) -> Self {
        self.user_path = user_path;
        self.keys_path = keys_path;
        self
    }

    pub fn with_credential_store(mut self, store: Rc<dyn CredentialStore>) -> Self {
        self.credential_store = store;
        self
    }

    /// Attaches storage, explicit paths, and credential store to an already-mounted panel.
    pub fn configure_persistence(
        &mut self,
        storage: Rc<dyn SettingsStorage>,
        user_path: Option<PathBuf>,
        keys_path: Option<PathBuf>,
        credential_store: Option<Rc<dyn CredentialStore>>,
    ) {
        self.storage = Some(storage);
        self.user_path = user_path;
        self.keys_path = keys_path;
        if let Some(store) = credential_store {
            self.credential_store = store;
        }
        self.baseline_settings = self.settings.borrow().snapshot();
        self.baseline_keys = self.keybindings.borrow().clone();
        self.dirty = false;
        self.rebuild_page();
    }

    /// Re-captures the Cancel baseline from the current shared settings and keybindings.
    ///
    /// The host calls this after it replaced the model contents behind the shared `Rc`s
    /// (startup load, keybinding re-seed from the live command catalog, workspace switch), so
    /// Cancel restores what is really loaded instead of the construction-time defaults and a
    /// stale baseline never shows the panel as modified.
    pub fn rebaseline(&mut self) {
        self.baseline_settings = self.settings.borrow().snapshot();
        self.baseline_keys = self.keybindings.borrow().clone();
        self.dirty = false;
        self.page.refresh();
    }

    pub fn active_tab(&self) -> SettingsPanelTab {
        self.tab
    }

    pub fn scope(&self) -> SettingsScope {
        self.scope
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    pub fn is_capturing_key(&self) -> bool {
        self.keys_ui.capturing
    }

    pub fn status_message(&self) -> Option<&SettingsPanelStatus> {
        self.status.as_ref()
    }

    pub fn settings_page(&self) -> &SettingsPage {
        &self.page
    }

    pub fn settings_page_mut(&mut self) -> &mut SettingsPage {
        &mut self.page
    }

    pub fn take_events(&mut self) -> Vec<SettingsPanelEvent> {
        std::mem::take(&mut self.events)
    }

    /// Pending `(module, install)` button actions emitted from `Hex · Modules`
    /// (`true` = install from GitHub, `false` = uninstall downloaded copy).
    pub fn take_module_requests(&mut self) -> Vec<(crate::modules::ModuleId, bool)> {
        std::mem::take(&mut self.module_requests)
            .into_iter()
            .map(|req| match req {
                ModuleButtonAction::Install(id) => (id, true),
                ModuleButtonAction::Uninstall(id) => (id, false),
            })
            .collect()
    }

    /// Refreshes the `Hex · Modules` rows when module install state changes.
    pub fn refresh_modules(&mut self) {
        self.rebuild_page();
    }

    pub const fn tab(&self) -> SettingsPanelTab {
        self.tab
    }

    pub fn set_tab(&mut self, tab: SettingsPanelTab) {
        if self.tab != tab {
            self.tab = tab;
            self.preference_wheel_remaining = [0.0; 2];
            self.keys_ui.scroll_ease.stop();
            self.keys_ui.capturing = false;
            self.keys_ui.capture_first = None;
            self.confirming_defaults = false;
        }
    }

    /// Switches between User and Workspace scope (no-op for Workspace if no folder is open).
    pub fn set_scope(&mut self, scope: SettingsScope) {
        if scope == SettingsScope::Workspace && self.settings.borrow().workspace_path().is_none() {
            self.status = Some(SettingsPanelStatus {
                tone: StatusTone::Info,
                message: "Open a workspace folder to edit workspace settings.".to_string(),
            });
            return;
        }
        if self.scope != scope {
            self.scope = scope;
            self.confirming_defaults = false;
            self.rebuild_page();
        }
    }

    /// Updates the open workspace folder and reloads its `.hex/settings.hor` overrides if storage is set.
    pub fn set_workspace_folder(&mut self, folder: Option<PathBuf>) {
        if let Some(storage) = &self.storage {
            let err = self
                .settings
                .borrow_mut()
                .load_workspace(folder.as_deref(), storage.as_ref());
            if let Some(message) = err {
                self.status = Some(SettingsPanelStatus {
                    tone: StatusTone::Error,
                    message: message.to_string(),
                });
            }
        }
        if self.scope == SettingsScope::Workspace
            && self.settings.borrow().workspace_path().is_none()
        {
            self.scope = SettingsScope::User;
        }
        self.baseline_settings = self.settings.borrow().snapshot();
        self.dirty = false;
        self.rebuild_page();
    }

    pub fn set_keys_filter(&mut self, query: &str) {
        self.keys_ui.filter_text = query.to_string();
        self.keys_ui.selected_index = 0;
        self.keys_ui.scroll = 0.0;
        self.keys_ui.scroll_ease.stop();
    }

    pub fn start_capture(&mut self) {
        let rows = self.visible_key_indices();
        let Some(&entry_idx) = rows.get(self.keys_ui.selected_index) else {
            return;
        };
        let (command, label, current) = {
            let keys = self.keybindings.borrow();
            let entry = &keys.entries()[entry_idx];
            (entry.command_id.clone(), entry.label.clone(), super::keys_shown(&entry.shortcut))
        };
        self.keys_ui.capturing = true;
        self.keys_ui.capture_first = None;
        self.keys_ui.capture_target = Some((command, label.clone()));
        self.keys_ui.pending_clash = None;
        self.status = Some(SettingsPanelStatus {
            tone: StatusTone::Info,
            message: said(
                "keys.press_text",
                if cfg!(target_os = "macos") {
                    "Press the new key, with Command, Shift, Option or Control as required. Currently {key}. Esc cancels."
                } else {
                    "Press the new key, with Ctrl, Shift or Alt as required. Currently {key}. Esc cancels."
                },
                &[
                    ("command", label.as_str()),
                    (
                        "key",
                        if current.is_empty() {
                            "Unassigned"
                        } else {
                            current.as_str()
                        },
                    ),
                ],
            ),
        });
    }

    pub fn cancel_capture(&mut self) {
        self.keys_ui.capturing = false;
        self.keys_ui.capture_first = None;
        self.keys_ui.capture_target = None;
    }

    /// Commits pending changes to user settings, workspace settings, and/or keybindings file.
    /// Never writes unprotected API keys as plaintext.
    pub fn save(&mut self) -> Result<(), String> {
        let Some(storage) = self.storage.clone() else {
            let msg = "No storage backend configured; changes remain in memory only.".to_string();
            self.status = Some(SettingsPanelStatus {
                tone: StatusTone::Warning,
                message: msg.clone(),
            });
            self.events.push(SettingsPanelEvent::SaveFailed {
                message: msg.clone(),
            });
            return Err(msg);
        };

        let mut credential_warning = false;
        // A mistake in one of the files keeps none of the others from being saved.
        let mut failed: Vec<String> = Vec::new();
        let user_target = self
            .user_path
            .clone()
            .or_else(|| self.settings.borrow().file_path().map(PathBuf::from));

        if let Some(path) = user_target {
            let res = save_to_with_store(
                storage.as_ref(),
                &path,
                &self.settings.borrow(),
                OnMalformed::Refuse,
                self.credential_store.as_ref(),
            );
            match res {
                Ok(report) => {
                    if report.credential_warning.is_some() {
                        credential_warning = true;
                    }
                }
                Err(err) => failed.push(err.to_string()),
            }
        }

        // Persist workspace overrides if a workspace is open.
        if self.settings.borrow().workspace_path().is_some()
            && let Some(ws_err) = self.settings.borrow_mut().save_workspace(storage.as_ref())
        {
            failed.push(ws_err);
        }

        // Persist keybinding overrides when a path is supplied.
        if let Some(kpath) = &self.keys_path
            && let Err(err) = self.keybindings.borrow().save_to(storage.as_ref(), kpath)
        {
            failed.push(err.to_string());
        }
        if !failed.is_empty() {
            let message = failed.join("; ");
            self.status = Some(SettingsPanelStatus {
                tone: StatusTone::Error,
                message: message.clone(),
            });
            self.events.push(SettingsPanelEvent::SaveFailed {
                message: message.clone(),
            });
            return Err(message);
        }

        self.baseline_settings = self.settings.borrow().snapshot();
        self.baseline_keys = self.keybindings.borrow().clone();
        self.dirty = false;
        self.confirming_defaults = false;
        self.status = Some(if credential_warning {
            SettingsPanelStatus {
                tone: StatusTone::Warning,
                message: "Settings saved. Platform credential store unavailable; unprotected API key was NOT written.".to_string(),
            }
        } else {
            SettingsPanelStatus {
                tone: StatusTone::Success,
                message: "Settings saved.".to_string(),
            }
        });
        self.events
            .push(SettingsPanelEvent::Saved { credential_warning });
        Ok(())
    }

    /// Discards unsaved edits and restores the last loaded/saved baseline snapshot.
    pub fn cancel(&mut self) {
        {
            // What the extensions declare is not an edit, so it outlives the revert.
            let mut held = self.settings.borrow_mut();
            let schema = std::mem::take(&mut held.extension_schema);
            *held = self.baseline_settings.snapshot();
            held.extension_schema = schema;
        }
        *self.keybindings.borrow_mut() = self.baseline_keys.clone();
        self.keys_ui.capturing = false;
        self.keys_ui.capture_first = None;
        self.keys_ui.pending_clash = None;
        self.confirming_defaults = false;
        self.dirty = false;
        self.page.cancel_editor();
        self.rebuild_page();
        self.status = Some(SettingsPanelStatus {
            tone: StatusTone::Info,
            message: "Changes reverted.".to_string(),
        });
        self.events.push(SettingsPanelEvent::Cancelled);
    }

    /// Opens the inline confirmation prompt before resetting defaults.
    pub fn request_defaults(&mut self) {
        self.confirming_defaults = true;
    }

    pub fn cancel_defaults(&mut self) {
        self.confirming_defaults = false;
    }

    /// Confirms resetting defaults for the active tab and scope.
    pub fn confirm_defaults(&mut self) {
        self.confirming_defaults = false;
        match self.tab {
            SettingsPanelTab::KeyboardShortcuts => {
                self.keybindings.borrow_mut().reset_all();
                self.keys_ui.pending_clash = None;
                self.dirty = true;
                self.events.push(SettingsPanelEvent::KeybindingsChanged);
                self.status = Some(SettingsPanelStatus {
                    tone: StatusTone::Info,
                    message: said("keys.back", "Keyboard shortcuts reset to defaults", &[]),
                });
            }
            SettingsPanelTab::Preferences => {
                let mut s = self.settings.borrow_mut();
                match self.scope {
                    SettingsScope::Workspace => {
                        let keys: Vec<String> = s.workspace_values().keys().cloned().collect();
                        for key in keys {
                            s.workspace_values.remove(&key);
                            if let Some(val) = s.user_value(&key) {
                                s.try_apply(&key, val);
                            }
                        }
                    }
                    SettingsScope::User => {
                        let ws_path = s.workspace_path.clone();
                        let ws_values = s.workspace_values.clone();
                        let file_path = s.file_path.clone();
                        let terminal_file = s.terminal_file.clone();
                        *s = HexSettings::default();
                        s.file_path = file_path;
                        s.terminal_file = terminal_file;
                        s.workspace_path = ws_path;
                        s.workspace_values = ws_values.clone();
                        for (k, v) in ws_values {
                            s.try_apply(&k, v);
                        }
                    }
                }
                drop(s);
                self.dirty = true;
                self.page.cancel_editor();
                self.rebuild_page();
                self.status = Some(SettingsPanelStatus {
                    tone: StatusTone::Info,
                    message: "Defaults restored (save to persist).".to_string(),
                });
            }
        }
        self.events.push(SettingsPanelEvent::DefaultsRestored {
            tab: self.tab,
            scope: self.scope,
        });
    }

    /// Re-syncs the embedded `SettingsPage` and dirty flag after external model edits.
    pub fn sync_from_model(&mut self) {
        self.recompute_dirty();
        self.page.refresh();
    }

    /// The Terminal `font` and `profile` rows list what the machine has (installed fixed pitch
    /// fonts, shells, WSL distributions). Those are found on threads of their own, so the page is
    /// built again once when more came in, never while a value is being typed or a choice is open.
    fn look_at_host_choices(&mut self, dt: f32) {
        if self.choices_looks_left == 0 {
            return;
        }
        self.choices_clock += dt;
        if self.choices_clock < 1.0 {
            return;
        }
        self.choices_clock = 0.0;
        if self.page.is_busy() {
            return;
        }
        self.choices_looks_left -= 1;
        if host_choices().version != self.choices_version {
            self.rebuild_page();
            self.choices_looks_left = self.choices_looks_left.max(5);
        }
    }

    fn recompute_dirty(&mut self) {
        let s = self.settings.borrow();
        // Trust grants come from the Tools side, not from this panel, so they never make it dirty.
        let panel_values = |settings: &HexSettings| -> Vec<(String, horizon_hidl::Value)> {
            settings
                .editor_values()
                .into_iter()
                .filter(|(key, _)| key != "workspace_trust")
                .collect()
        };
        let settings_changed = panel_values(&s) != panel_values(&self.baseline_settings)
            || s.workspace_values != self.baseline_settings.workspace_values
            || !s.secret_same_as(&self.baseline_settings)
            || s.terminal != self.baseline_settings.terminal
            || s.extension_settings != self.baseline_settings.extension_settings;
        let keys_changed = self.keybindings.borrow().hand_keys() != self.baseline_keys.hand_keys();
        self.dirty = settings_changed || keys_changed;
    }

    /// Tells the panel which settings the enabled extensions declare, so each is a row under
    /// `Extensions · <name>`. The page is rebuilt only when the declarations changed, and the
    /// baseline keeps the declarations too so Cancel never drops the rows.
    pub fn set_extension_settings(&mut self, groups: Vec<super::ExtensionSettingsGroup>) {
        {
            let mut held = self.settings.borrow_mut();
            if held.extension_schema == groups {
                return;
            }
            held.extension_schema = groups.clone();
        }
        self.baseline_settings.extension_schema = groups;
        self.rebuild_page();
    }

    /// An extension changed its settings itself. That is no edit in this window, so Cancel leaves it.
    pub fn keep_extension_values(&mut self) {
        let values = self.settings.borrow().extension_settings.clone();
        self.baseline_settings.extension_settings = values;
        self.recompute_dirty();
        self.page.refresh();
    }

    fn rebuild_page(&mut self) {
        self.preference_wheel_remaining = [0.0; 2];
        self.choices_version = known_choices().version;
        self.choices_looks_left = CHOICES_LOOKS;
        let mut registry = crate::modules::ModuleRegistry::new();
        registry.discover();
        let mut page =
            build_settings_page(Rc::clone(&self.settings), self.scope, self.storage.clone());
        page.add_source(Box::new(ModuleSettingsSource::new(
            Rc::clone(&self.settings),
            &registry,
        )));
        let base_note = page.note_of.take();
        let badges: std::collections::HashMap<&'static str, String> = crate::modules::ModuleId::ALL
            .into_iter()
            .map(|id| {
                (
                    id.setting_key(),
                    registry.install_state(id).badge().to_owned(),
                )
            })
            .collect();
        page.note_of = Some(Box::new(move |key| {
            if let Some(badge) = badges.get(key) {
                return Some(badge.clone());
            }
            base_note.as_ref().and_then(|f| f(key))
        }));
        page.order_parts(BUILT_IN_PARTS);
        page.refresh();
        let before = std::mem::replace(&mut self.page, page);
        self.page.take_over(before);
    }

    fn consume_page_events(&mut self) {
        let page_events = self.page.take_events();
        if page_events.is_empty() {
            return;
        }
        let mut changed_any = false;
        for ev in page_events {
            match ev {
                horizon_ui::settings::SettingsEvent::Changed { key, .. } => {
                    changed_any = true;
                    if self.scope == SettingsScope::User
                        && is_workspace_key(&key)
                        && self.settings.borrow().is_overridden(&key)
                    {
                        self.status = Some(SettingsPanelStatus {
                            tone: StatusTone::Info,
                            message: format!(
                                "Updated user value for '{key}'; active workspace override remains in effect."
                            ),
                        });
                    } else if key == super::model::PREDICTION_API_KEY
                        && self.settings.borrow().edit_predictions_api_key_status()
                            == SecretStatus::UnprotectedInMemory
                        && !self.credential_store.is_available()
                    {
                        self.status = Some(SettingsPanelStatus {
                            tone: StatusTone::Warning,
                            message: "API key held in memory only; platform credential store unavailable for saving.".to_string(),
                        });
                    }
                    self.recompute_dirty();
                    self.events.push(SettingsPanelEvent::SettingChanged {
                        key,
                        scope: self.scope,
                    });
                }
                horizon_ui::settings::SettingsEvent::Reset { key } => {
                    changed_any = true;
                    self.recompute_dirty();
                    self.events.push(SettingsPanelEvent::SettingChanged {
                        key,
                        scope: self.scope,
                    });
                }
                horizon_ui::settings::SettingsEvent::ResetAllAsked => {
                    self.confirming_defaults = true;
                }
                horizon_ui::settings::SettingsEvent::Close => {
                    self.events.push(SettingsPanelEvent::CloseRequested);
                }
                horizon_ui::settings::SettingsEvent::Refused { key, why } => {
                    self.status = Some(SettingsPanelStatus {
                        tone: StatusTone::Warning,
                        message: format!("{key}: {why}"),
                    });
                }
                horizon_ui::settings::SettingsEvent::Button { key, .. } => {
                    if let Some(raw_id) = key.strip_prefix("module_action_")
                        && let Some(id) = crate::modules::ModuleId::parse(raw_id)
                    {
                        let mut registry = crate::modules::ModuleRegistry::new();
                        registry.discover();
                        let action = match registry.install_state(id) {
                            crate::modules::ModuleInstallState::Installed {
                                dev_fallback: false,
                                ..
                            } => ModuleButtonAction::Uninstall(id),
                            _ => ModuleButtonAction::Install(id),
                        };
                        self.module_requests.push(action);
                    }
                }
            }
        }
        // Preferences apply live: what was changed is written at once.
        if changed_any && self.tab == SettingsPanelTab::Preferences && self.storage.is_some() {
            let saved = self.save().is_ok();
            if saved
                && matches!(
                    self.status,
                    Some(SettingsPanelStatus {
                        tone: StatusTone::Success,
                        ..
                    })
                )
            {
                self.status = None;
            }
        }
    }

    fn visible_key_indices(&self) -> Vec<usize> {
        let kb = self.keybindings.borrow();
        let filter = KeysFilter::parse(&self.keys_ui.filter_text);
        let filtered = kb.filtered(&filter);
        let mut indices: Vec<usize> = filtered
            .iter()
            .filter_map(|entry| {
                kb.entries()
                    .iter()
                    .position(|e| e.command_id == entry.command_id)
            })
            .collect();
        let desc = self.keys_ui.sort_desc;
        indices.sort_by(|&a, &b| {
            let ea = &kb.entries()[a];
            let eb = &kb.entries()[b];
            let ord = match self.keys_ui.sort_column {
                KeysSortColumn::Command => ea
                    .label
                    .to_ascii_lowercase()
                    .cmp(&eb.label.to_ascii_lowercase()),
                KeysSortColumn::Keybinding => ea
                    .shortcut
                    .to_ascii_lowercase()
                    .cmp(&eb.shortcut.to_ascii_lowercase()),
                KeysSortColumn::When => ea.when.label().cmp(eb.when.label()),
                KeysSortColumn::Source => ea.source.label().cmp(eb.source.label()),
            };
            if desc { ord.reverse() } else { ord }
        });
        indices
    }

    fn handle_capture_key(&mut self, key: Key, modifiers: Modifiers) -> bool {
        if key == Key::Escape {
            self.cancel_capture();
            self.status = Some(SettingsPanelStatus {
                tone: StatusTone::Info,
                message: "Key capture cancelled.".to_string(),
            });
            return true;
        }
        if key.is_modifier() {
            return true;
        }
        let stroke = KeyStroke::pressed(key, modifiers);
        let chord = match self.keys_ui.capture_first {
            None if is_chord_prefix_key(stroke) => {
                self.keys_ui.capture_first = Some(stroke);
                self.status = Some(SettingsPanelStatus {
                    tone: StatusTone::Info,
                    message: said(
                        "keys_chords.waiting",
                        "({key}) was pressed, waiting for the second key",
                        &[("key", stroke.to_string().as_str())],
                    ),
                });
                return true;
            }
            None => KeyChord {
                first: stroke,
                second: None,
            },
            Some(first) => KeyChord {
                first,
                second: Some(stroke),
            },
        };
        let chord_text = format_chord(chord);
        let Some((command, label)) = self.keys_ui.capture_target.clone() else {
            self.cancel_capture();
            return true;
        };
        self.cancel_capture();

        let clashes = self.keybindings.borrow().overlaps_on(&chord_text, &command);
        if clashes.is_empty() {
            self.keybindings
                .borrow_mut()
                .rebind(&command, &chord_text, false);
            self.recompute_dirty();
            self.events.push(SettingsPanelEvent::KeybindingsChanged);
            self.status = Some(SettingsPanelStatus {
                tone: StatusTone::Success,
                message: said(
                    "keys.now",
                    "{command} is now {key}",
                    &[("command", label.as_str()), ("key", chord_text.as_str())],
                ),
            });
        } else {
            let names = clashes.join(", ");
            self.keys_ui.pending_clash = Some(PendingClash {
                command,
                label,
                chord_text: chord_text.clone(),
                others: clashes,
            });
            self.status = Some(SettingsPanelStatus {
                tone: StatusTone::Warning,
                message: said(
                    "keys_conflicts.clash_text",
                    "{key} is on {other}. Replace takes it off {other}, Keep Both leaves it on both.",
                    &[("key", chord_text.as_str()), ("other", names.as_str())],
                ),
            });
        }
        true
    }

    fn resolve_clash(&mut self, keep_both: bool) {
        let Some(clash) = self.keys_ui.pending_clash.take() else {
            return;
        };
        self.keybindings
            .borrow_mut()
            .rebind(&clash.command, &clash.chord_text, keep_both);
        self.recompute_dirty();
        self.events.push(SettingsPanelEvent::KeybindingsChanged);
        self.status = Some(SettingsPanelStatus {
            tone: StatusTone::Success,
            message: {
                let others = clash.others.join(", ");
                let filled = [
                    ("command", clash.label.as_str()),
                    ("key", clash.chord_text.as_str()),
                    ("other", others.as_str()),
                ];
                if keep_both {
                    said(
                        "keys_conflicts.kept_both",
                        "{command} is now {key}, shared with {other}",
                        &filled,
                    )
                } else {
                    said(
                        "keys.now_instead",
                        "{command} is now {key}. {other} is unassigned",
                        &filled,
                    )
                }
            },
        });
    }

    fn keys_max_scroll(&self, list: Rect) -> f32 {
        (self.visible_key_indices().len() as f32 * KEYS_ROW_H - list.height).max(0.0)
    }

    // Match the SettingsPage category column's responsive width. The page handles the
    // scroll itself, including clamping against folded groups and the search filter.
    fn preference_nav_width(&self, body: Rect) -> f32 {
        if !self.page.show_nav {
            0.0
        } else if body.width < 560.0 {
            (body.width * 0.37).min(152.0)
        } else {
            210.0 * self.page.zoom_now()
        }
    }

    fn preference_scroll_point(&self, body: Rect, nav: bool) -> Vec2 {
        let nav_width = self.preference_nav_width(body);
        let x = if nav {
            body.x + nav_width * 0.5
        } else {
            body.x + (nav_width + body.width) * 0.5
        };
        Vec2::new(x, body.center().y)
    }

    fn scroll_preferences(&mut self, ctx: &mut EventCtx, point: Vec2, delta: f32) -> bool {
        let event = Event {
            time: 0.0,
            event: InputEvent::Scroll(Scroll {
                delta: Vec2::new(0.0, delta),
                unit: ScrollUnit::Pixels,
                phase: ScrollPhase::None,
            }),
            modifiers: Modifiers::default(),
            mouse: point,
        };
        let bounds = ctx.bounds;
        let (_, handled) = ctx.forward(bounds, |child| self.page.event(child, &event));
        self.consume_page_events();
        handled
    }

    fn compute_layout(&self, bounds: Rect) -> ButtonRects {
        let mut r = ButtonRects::default();
        let mut y = bounds.y;

        // Top view tabs bar (hidden on Preferences — Keyboard Shortcuts opens via the Settings
        // titlebar keyboard icon or Ctrl+K Ctrl+S, matching C# 03_settings.png).
        if self.tab != SettingsPanelTab::Preferences {
            let tab_w = 132.0;
            r.tab_prefs = Rect::new(bounds.x + PAD, y + 6.0, tab_w, TOP_BAR_H - 12.0);
            r.tab_keys = Rect::new(r.tab_prefs.right() + GAP, y + 6.0, 168.0, TOP_BAR_H - 12.0);
            y += TOP_BAR_H;
        }

        // User | Workspace scope bar (Preferences tab only)
        if self.tab == SettingsPanelTab::Preferences {
            r.scope_user = Rect::new(bounds.x + PAD, y + 4.0, 74.0, SCOPE_BAR_H - 8.0);
            r.scope_workspace = Rect::new(
                r.scope_user.right() + 16.0,
                y + 4.0,
                176.0,
                SCOPE_BAR_H - 8.0,
            );
            y += SCOPE_BAR_H;
            y = self.layout_presets(bounds, y, &mut r);
        }

        // Optional status / error / credential warning banner
        let banner_h = if self.status.is_some() || self.keys_ui.pending_clash.is_some() {
            if let Some(ref _c) = self.keys_ui.pending_clash {
                let bx = bounds.right() - PAD;
                r.clash_cancel = Rect::new(bx - 66.0, y + 3.0, 66.0, BANNER_H - 6.0);
                r.clash_keep_both =
                    Rect::new(r.clash_cancel.x - 84.0, y + 3.0, 78.0, BANNER_H - 6.0);
                r.clash_replace =
                    Rect::new(r.clash_keep_both.x - 76.0, y + 3.0, 70.0, BANNER_H - 6.0);
            }
            BANNER_H
        } else {
            0.0
        };
        y += banner_h;

        // Footer bar (Save / Cancel / Defaults or Reset confirmation)
        let footer_h = self.footer_h();
        let fy = (bounds.bottom() - footer_h).max(y);
        let rx = bounds.right() - PAD;
        if footer_h <= 0.0 {
            // no footer: the page has the height
        } else if self.confirming_defaults {
            r.confirm_no = Rect::new(rx - 68.0, fy + 8.0, 68.0, FOOTER_H - 16.0);
            r.confirm_yes = Rect::new(r.confirm_no.x - 118.0, fy + 8.0, 110.0, FOOTER_H - 16.0);
        } else {
            r.btn_save = Rect::new(rx - 74.0, fy + 8.0, 74.0, FOOTER_H - 16.0);
            r.btn_cancel = Rect::new(r.btn_save.x - 82.0, fy + 8.0, 74.0, FOOTER_H - 16.0);
            r.btn_defaults = Rect::new(r.btn_cancel.x - 94.0, fy + 8.0, 86.0, FOOTER_H - 16.0);
        }

        r.body = Rect::new(bounds.x, y, bounds.width, (fy - y).max(0.0));

        // Keyboard Shortcuts toolbar & table geometry
        if self.tab == SettingsPanelTab::KeyboardShortcuts {
            let ty = r.body.y + 5.0;
            let btn_h = KEYS_TOOLBAR_H - 10.0;
            let right_edge = r.body.right() - PAD;
            r.keys_reset_all = Rect::new(right_edge - 80.0, ty, 80.0, btn_h);
            r.keys_reset_row = Rect::new(r.keys_reset_all.x - 74.0, ty, 68.0, btn_h);
            r.keys_clear_key = Rect::new(r.keys_reset_row.x - 68.0, ty, 62.0, btn_h);
            r.keys_record = Rect::new(r.keys_clear_key.x - 82.0, ty, 76.0, btn_h);
            let fw = (r.keys_record.x - (r.body.x + PAD) - GAP).max(80.0);
            r.keys_filter = Rect::new(r.body.x + PAD, ty, fw, btn_h);

            let hy = r.body.y + KEYS_TOOLBAR_H;
            let inner_w = (r.body.width - PAD * 2.0).max(160.0);
            let cols = [0.46f32, 0.23, 0.16, 0.15];
            let mut cx = r.body.x + PAD;
            for i in 0..4 {
                let cw = inner_w * cols[i];
                r.keys_headers[i] = Rect::new(cx, hy, cw, KEYS_HEADER_H);
                cx += cw;
            }
            let ly = hy + KEYS_HEADER_H;
            r.keys_list = Rect::new(r.body.x + PAD, ly, inner_w, (r.body.bottom() - ly).max(0.0));
        }

        r
    }

    fn handle_pointer(
        &mut self,
        ctx: &mut EventCtx,
        pointer: &Pointer,
        rects: &ButtonRects,
    ) -> bool {
        if pointer.phase == Phase::Move {
            self.hover_point = Some(pointer.position);
            if self.tab == SettingsPanelTab::Preferences {
                if rects.os_row.contains(pointer.position)
                    || rects.preset_bar.contains(pointer.position)
                {
                    ctx.redraw();
                }
                return false;
            }
            ctx.redraw();
            return false;
        }
        if pointer.phase != Phase::Down || pointer.button != MouseButton::Left {
            return false;
        }
        let p = pointer.position;
        if rects.tab_prefs.contains(p) {
            self.keys_ui.filter_focused = false;
            self.set_tab(SettingsPanelTab::Preferences);
            ctx.focus();
            return true;
        }
        if rects.tab_keys.contains(p) {
            self.set_tab(SettingsPanelTab::KeyboardShortcuts);
            ctx.focus();
            return true;
        }
        if self.press_presets(p, rects) {
            ctx.redraw();
            return true;
        }
        if self.tab == SettingsPanelTab::Preferences {
            if rects.scope_user.contains(p) {
                self.set_scope(SettingsScope::User);
                ctx.focus();
                return true;
            }
            if rects.scope_workspace.contains(p) {
                self.set_scope(SettingsScope::Workspace);
                ctx.focus();
                return true;
            }
        }
        if self.keys_ui.pending_clash.is_some() {
            if rects.clash_replace.contains(p) {
                self.resolve_clash(false);
                return true;
            }
            if rects.clash_keep_both.contains(p) {
                self.resolve_clash(true);
                return true;
            }
            if rects.clash_cancel.contains(p) {
                self.keys_ui.pending_clash = None;
                self.status = None;
                return true;
            }
        }
        if self.confirming_defaults {
            if rects.confirm_yes.contains(p) {
                self.confirm_defaults();
                return true;
            }
            if rects.confirm_no.contains(p) {
                self.cancel_defaults();
                return true;
            }
        } else {
            if rects.btn_save.contains(p) {
                let _ = self.save();
                return true;
            }
            if rects.btn_cancel.contains(p) {
                self.cancel();
                return true;
            }
            if rects.btn_defaults.contains(p) {
                self.request_defaults();
                return true;
            }
        }

        if self.tab == SettingsPanelTab::KeyboardShortcuts {
            self.keys_ui.filter_focused = rects.keys_filter.contains(p);
            if rects.keys_record.contains(p) {
                self.start_capture();
                return true;
            }
            if rects.keys_clear_key.contains(p) {
                let rows = self.visible_key_indices();
                if let Some(&idx) = rows.get(self.keys_ui.selected_index) {
                    let command = self.keybindings.borrow().entries()[idx].command_id.clone();
                    self.keybindings.borrow_mut().rebind(&command, "", false);
                    self.recompute_dirty();
                    self.events.push(SettingsPanelEvent::KeybindingsChanged);
                }
                return true;
            }
            if rects.keys_reset_row.contains(p) {
                let rows = self.visible_key_indices();
                if let Some(&idx) = rows.get(self.keys_ui.selected_index) {
                    let command = self.keybindings.borrow().entries()[idx].command_id.clone();
                    self.keybindings.borrow_mut().reset_command(&command);
                    self.recompute_dirty();
                    self.events.push(SettingsPanelEvent::KeybindingsChanged);
                }
                return true;
            }
            if rects.keys_reset_all.contains(p) {
                self.confirming_defaults = true;
                return true;
            }
            let columns = [
                KeysSortColumn::Command,
                KeysSortColumn::Keybinding,
                KeysSortColumn::When,
                KeysSortColumn::Source,
            ];
            for (i, col) in columns.into_iter().enumerate() {
                if rects.keys_headers[i].contains(p) {
                    if self.keys_ui.sort_column == col {
                        self.keys_ui.sort_desc = !self.keys_ui.sort_desc;
                    } else {
                        self.keys_ui.sort_column = col;
                        self.keys_ui.sort_desc = false;
                    }
                    return true;
                }
            }
            if rects.keys_list.contains(p) {
                let rel_y = p.y - rects.keys_list.y + self.keys_ui.scroll;
                let row = (rel_y / KEYS_ROW_H).floor() as usize;
                let count = self.visible_key_indices().len();
                if row < count {
                    self.keys_ui.selected_index = row;
                    ctx.focus();
                    return true;
                }
            }
        }
        false
    }

    fn handle_keys_view_key(&mut self, key: Key) -> bool {
        let rows = self.visible_key_indices();
        match key {
            Key::Escape => {
                if !self.keys_ui.filter_text.is_empty() {
                    self.set_keys_filter("");
                } else {
                    self.events.push(SettingsPanelEvent::CloseRequested);
                }
                true
            }
            Key::Up => {
                self.keys_ui.selected_index = self.keys_ui.selected_index.saturating_sub(1);
                true
            }
            Key::Down => {
                if !rows.is_empty() {
                    self.keys_ui.selected_index =
                        (self.keys_ui.selected_index + 1).min(rows.len() - 1);
                }
                true
            }
            Key::PageUp => {
                self.keys_ui.selected_index = self.keys_ui.selected_index.saturating_sub(10);
                true
            }
            Key::PageDown => {
                if !rows.is_empty() {
                    self.keys_ui.selected_index =
                        (self.keys_ui.selected_index + 10).min(rows.len() - 1);
                }
                true
            }
            Key::Home => {
                self.keys_ui.selected_index = 0;
                true
            }
            Key::End => {
                if !rows.is_empty() {
                    self.keys_ui.selected_index = rows.len() - 1;
                }
                true
            }
            Key::Enter if !self.keys_ui.filter_focused || !rows.is_empty() => {
                self.start_capture();
                true
            }
            Key::Backspace if self.keys_ui.filter_focused => {
                self.keys_ui.filter_text.pop();
                self.keys_ui.selected_index = 0;
                true
            }
            Key::Backspace if !self.keys_ui.filter_focused => {
                if let Some(&idx) = rows.get(self.keys_ui.selected_index) {
                    let command = self.keybindings.borrow().entries()[idx].command_id.clone();
                    self.keybindings.borrow_mut().reset_command(&command);
                    self.recompute_dirty();
                    self.events.push(SettingsPanelEvent::KeybindingsChanged);
                }
                true
            }
            Key::Delete if !self.keys_ui.filter_focused => {
                if let Some(&idx) = rows.get(self.keys_ui.selected_index) {
                    let command = self.keybindings.borrow().entries()[idx].command_id.clone();
                    self.keybindings.borrow_mut().rebind(&command, "", false);
                    self.recompute_dirty();
                    self.events.push(SettingsPanelEvent::KeybindingsChanged);
                }
                true
            }
            _ => false,
        }
    }

    fn paint_keys_view(
        &self,
        canvas: &mut Canvas,
        font: &Font,
        theme: &Theme,
        rects: &ButtonRects,
    ) {
        // Filter input well (visibly recessed inside the raised `theme.popup()` modal).
        let filter_r = theme.radius(corner::BUTTON);
        canvas.rounded_rect(rects.keys_filter, filter_r, theme.field());
        canvas.stroke_rect(
            rects.keys_filter,
            filter_r,
            1.0,
            if self.keys_ui.filter_focused {
                theme.accent
            } else {
                theme.line()
            },
        );
        let filter_text = if self.keys_ui.filter_text.is_empty() {
            "Filter commands, @modified, @conflicts, @source:user..."
        } else {
            &self.keys_ui.filter_text
        };
        let filter_ink = if self.keys_ui.filter_text.is_empty() {
            theme.muted
        } else {
            theme.text
        };
        let filter_ty =
            rects.keys_filter.y + (rects.keys_filter.height - font.line_height(12.0)) * 0.5;
        canvas.clipped(rects.keys_filter, |c| {
            c.text(
                font,
                filter_text,
                Vec2::new(rects.keys_filter.x + 10.0, filter_ty),
                12.0,
                filter_ink,
            );
        });
        draw_button(
            canvas,
            font,
            theme,
            rects.keys_record,
            if self.keys_ui.capturing {
                "Capturing..."
            } else {
                "Rebind"
            },
            self.keys_ui.capturing,
            false,
            true,
            true,
        );
        draw_button(
            canvas,
            font,
            theme,
            rects.keys_clear_key,
            "Clear",
            false,
            false,
            false,
            true,
        );
        draw_button(
            canvas,
            font,
            theme,
            rects.keys_reset_row,
            "Reset",
            false,
            false,
            false,
            true,
        );
        draw_button(
            canvas,
            font,
            theme,
            rects.keys_reset_all,
            "Reset All",
            false,
            false,
            false,
            true,
        );

        // Column headers
        let labels = ["Command", "Keybinding", "When", "Source"];
        let cols = [
            KeysSortColumn::Command,
            KeysSortColumn::Keybinding,
            KeysSortColumn::When,
            KeysSortColumn::Source,
        ];
        for i in 0..4 {
            let hr = rects.keys_headers[i];
            canvas.fill_rect(hr, theme.surface);
            let arrow = if self.keys_ui.sort_column == cols[i] {
                if self.keys_ui.sort_desc {
                    " ▼"
                } else {
                    " ▲"
                }
            } else {
                ""
            };
            let text = format!("{}{}", labels[i], arrow);
            let ty = hr.y + (hr.height - font.line_height(12.0)) * 0.5;
            canvas.text(font, &text, Vec2::new(hr.x + 6.0, ty), 12.0, theme.muted);
        }
        let header_bottom = rects.keys_headers[0].bottom();
        canvas.line(
            Vec2::new(rects.keys_list.x, header_bottom),
            Vec2::new(rects.keys_list.right(), header_bottom),
            1.0,
            theme.border,
        );

        // Rows
        let kb = self.keybindings.borrow();
        let conflicts = kb.conflicts();
        let indices = self.visible_key_indices();
        let list_rect = rects.keys_list;
        canvas.clipped(list_rect, |c| {
            let mut y = list_rect.y - self.keys_ui.scroll;
            if indices.is_empty() {
                let msg = "No matching commands.";
                let ty = list_rect.y + 16.0;
                c.text(
                    font,
                    msg,
                    Vec2::new(list_rect.x + 12.0, ty),
                    13.0,
                    theme.muted,
                );
                return;
            }
            for (row_pos, &entry_idx) in indices.iter().enumerate() {
                let row_rect = Rect::new(list_rect.x, y, list_rect.width, KEYS_ROW_H);
                if row_rect.bottom() >= list_rect.y && row_rect.y <= list_rect.bottom() {
                    let entry = &kb.entries()[entry_idx];
                    let selected = row_pos == self.keys_ui.selected_index;
                    let has_conflict = conflicts.iter().any(|cf| cf.command_id == entry.command_id);
                    if selected {
                        c.fill_rect(row_rect, theme.selection);
                    } else if row_pos % 2 == 1 {
                        c.fill_rect(row_rect, theme.surface.with_alpha(0.35));
                    }
                    if entry.source == KeySource::User {
                        c.fill_rect(
                            Rect::new(row_rect.x, row_rect.y + 2.0, 2.5, row_rect.height - 4.0),
                            theme.accent,
                        );
                    }
                    let ty = row_rect.y + (row_rect.height - font.line_height(12.5)) * 0.5;
                    let label_color = if entry.source == KeySource::User {
                        theme.accent
                    } else {
                        theme.text
                    };
                    c.text(
                        font,
                        &entry.label,
                        Vec2::new(rects.keys_headers[0].x + 8.0, ty),
                        12.5,
                        label_color,
                    );
                    // The keys file names the command by this.
                    let id_at = rects.keys_headers[0].x + 8.0 + font.measure(&entry.label, 12.5).x + 12.0;
                    if selected && id_at + font.measure(&entry.command_id, 11.5).x < rects.keys_headers[1].x {
                        let ty = row_rect.y + (row_rect.height - font.line_height(11.5)) * 0.5;
                        c.text(font, &entry.command_id, Vec2::new(id_at, ty), 11.5, theme.muted);
                    }
                    let key_text = if has_conflict && !entry.shortcut.is_empty() {
                        format!("! {}", shown_here(&entry.shortcut))
                    } else {
                        shown_here(&entry.shortcut)
                    };
                    let key_color = if has_conflict {
                        theme.danger
                    } else {
                        theme.text
                    };
                    c.text(
                        font,
                        &key_text,
                        Vec2::new(rects.keys_headers[1].x + 6.0, ty),
                        12.5,
                        key_color,
                    );
                    c.text(
                        font,
                        entry.when.label(),
                        Vec2::new(rects.keys_headers[2].x + 6.0, ty),
                        12.0,
                        theme.muted,
                    );
                    c.text(
                        font,
                        entry.source.label(),
                        Vec2::new(rects.keys_headers[3].x + 6.0, ty),
                        12.0,
                        theme.muted,
                    );
                }
                y += KEYS_ROW_H;
            }
        });
    }
}

// ---- Appearance presets and the OS notices (C# 4.0.9) ---------------------------------------------

impl SettingsPanel {
    /// The height of the Save / Cancel / Defaults bar. Preferences apply live (as in C#), so it
    /// is only there for the keyboard shortcuts and while Reset all asks.
    fn footer_h(&self) -> f32 {
        if self.tab == SettingsPanelTab::Preferences && !self.confirming_defaults {
            0.0
        } else {
            FOOTER_H
        }
    }

    /// Tells the panel what the OS asks for (Reduce Motion, Reduce Transparency, Increase
    /// Contrast), for the notices under the look bar. The host reads the platform and calls this
    /// when it changes.
    pub fn set_os_accessibility(&mut self, os: appearance::OsAccessibility) {
        self.os_accessibility = os;
    }

    /// The look bar is shown on the Preferences tab at user scope ONLY on the Appearance section.
    fn presets_visible(&self) -> bool {
        self.tab == SettingsPanelTab::Preferences
            && self.scope == SettingsScope::User
            && self
                .page
                .current_group()
                .is_some_and(|s| s.starts_with("Appearance"))
    }

    fn os_notices(&self) -> Vec<appearance::OsOverride> {
        appearance::os_overrides(&self.settings.borrow(), self.os_accessibility)
    }

    /// The height of the look bar and the OS notice row, 0 when they are not shown.
    fn presets_height(&self) -> f32 {
        if !self.presets_visible() {
            return 0.0;
        }
        PRESET_BAR_H
            + if self.os_notices().is_empty() {
                0.0
            } else {
                OS_ROW_H
            }
    }

    fn preset_list(&self) -> Vec<appearance::AppearancePreset> {
        appearance::all_presets(&self.settings.borrow(), cfg!(windows))
    }

    /// The name of the look the settings are right now (`None` for Custom).
    fn current_preset_name(&self) -> Option<String> {
        let presets = self.preset_list();
        let settings = self.settings.borrow();
        let terminal = settings.terminal.theme_choice().to_owned();
        appearance::current_preset(&settings, &terminal, &presets).map(|preset| preset.name.clone())
    }

    fn os_label(kind: appearance::OverrideKind) -> &'static str {
        match kind {
            appearance::OverrideKind::ReduceMotion => "Reduce Motion · system",
            appearance::OverrideKind::ReduceTransparency => "Reduce Transparency · system",
            appearance::OverrideKind::IncreaseContrast => "Increase Contrast · system",
        }
    }

    /// Places the look bar (chips, Save, Delete, Undo) and the OS notice pills from `y`; returns
    /// the `y` below them.
    fn layout_presets(&self, bounds: Rect, y: f32, r: &mut ButtonRects) -> f32 {
        if !self.presets_visible() {
            return y;
        }
        let btn_h = PRESET_BAR_H - 10.0;
        let by = y + 5.0;
        r.preset_bar = Rect::new(bounds.x, y, bounds.width, PRESET_BAR_H);
        let rx = bounds.right() - PAD;
        let avail = (bounds.width - PAD * 2.0).max(0.0);
        if avail >= 320.0 {
            r.preset_undo = Rect::new(rx - 142.0, by, 142.0, btn_h);
            r.preset_delete = Rect::new(r.preset_undo.x - GAP - 62.0, by, 62.0, btn_h);
            r.preset_save = Rect::new(r.preset_delete.x - GAP - 86.0, by, 86.0, btn_h);
        } else {
            let third = ((avail - GAP * 2.0) / 3.0).max(0.0);
            r.preset_save = Rect::new(bounds.x + PAD, by, third, btn_h);
            r.preset_delete = Rect::new(r.preset_save.right() + GAP, by, third, btn_h);
            r.preset_undo = Rect::new(r.preset_delete.right() + GAP, by, third, btn_h);
        }
        let limit = r.preset_save.x - GAP;
        let mut x = bounds.x + PAD + 40.0;
        for (i, preset) in self
            .preset_list()
            .iter()
            .take(r.preset_chip_count.max(MAX_PRESET_CHIPS))
            .enumerate()
        {
            let w = (preset.name.chars().count() as f32 * 7.0 + 38.0).max(76.0);
            if x + w > limit {
                break;
            }
            r.preset_chips[i] = Rect::new(x, by, w, btn_h);
            r.preset_chip_count = i + 1;
            x += w + 6.0;
        }
        let notices = self.os_notices();
        if notices.is_empty() {
            return y + PRESET_BAR_H;
        }
        let oy = y + PRESET_BAR_H;
        r.os_row = Rect::new(bounds.x, oy, bounds.width, OS_ROW_H);
        let mut x = bounds.x + PAD;
        for (i, notice) in notices.iter().take(3).enumerate() {
            let w = Self::os_label(notice.kind).chars().count() as f32 * 6.6 + 20.0;
            r.os_pills[i] = Rect::new(x, oy + 3.0, w, OS_ROW_H - 6.0);
            r.os_pill_count = i + 1;
            x += w + 6.0;
        }
        oy + OS_ROW_H
    }

    fn paint_presets(&self, canvas: &mut Canvas, font: &Font, theme: &Theme, r: &ButtonRects) {
        if !self.presets_visible() {
            return;
        }
        let hovered = |rect: Rect| self.hover_point.is_some_and(|p| rect.contains(p));
        canvas.fill_rect(r.preset_bar, theme.popup());
        let ty = r.preset_bar.y + (r.preset_bar.height - font.line_height(12.0)) * 0.5;
        canvas.text(
            font,
            "Look",
            Vec2::new(r.preset_bar.x + PAD, ty),
            12.0,
            theme.muted,
        );
        let presets = self.preset_list();
        let current = self.current_preset_name();
        for (i, preset) in presets.iter().take(r.preset_chip_count).enumerate() {
            let chip = r.preset_chips[i];
            let selected = current
                .as_deref()
                .is_some_and(|name| name.eq_ignore_ascii_case(&preset.name));
            let is_hov = hovered(chip);
            let bg = if selected {
                theme.chosen()
            } else if is_hov {
                theme.hover
            } else {
                theme.filled()
            };
            let border = if selected {
                theme.accent
            } else {
                theme.line()
            };
            canvas.rounded_rect(chip, 6.0, bg);
            canvas.stroke_rect(chip, 6.0, 1.0, border);
            // Mini swatch dot reflecting the preset's theme polarity & accent color.
            let swatch = match preset.name.to_ascii_lowercase().as_str() {
                n if n.contains("solstice") => Color::rgba(0.784, 0.439, 0.227, 1.0),
                n if n.contains("aero") => Color::rgba(0.24, 0.56, 0.94, 1.0),
                n if n.contains("acrylic") || n.contains("frosted") || n.contains("glass") => {
                    Color::rgba(0.42, 0.72, 0.96, 1.0)
                }
                _ => theme.accent,
            };
            canvas.circle(
                Vec2::new(chip.x + 11.0, chip.y + chip.height * 0.5),
                4.0,
                swatch,
            );
            let ty = chip.y + (chip.height - font.line_height(12.0)) * 0.5;
            let semi = font.semibold();
            canvas.text(
                if selected { &semi } else { font },
                &preset.name,
                Vec2::new(chip.x + 21.0, ty),
                12.0,
                if selected {
                    theme.text
                } else {
                    theme.quiet()
                },
            );
        }
        let saved_current = current
            .as_deref()
            .is_some_and(|name| !appearance::is_built_in(name));
        draw_button(
            canvas,
            font,
            theme,
            r.preset_save,
            "Save Preset",
            false,
            hovered(r.preset_save),
            false,
            true,
        );
        draw_button(
            canvas,
            font,
            theme,
            r.preset_delete,
            "Delete",
            false,
            hovered(r.preset_delete),
            false,
            saved_current,
        );
        draw_button(
            canvas,
            font,
            theme,
            r.preset_undo,
            "Undo Preset Change",
            false,
            hovered(r.preset_undo),
            false,
            self.preset_undo.is_some(),
        );
        if current.is_none() {
            let word = "Custom";
            let w = font.measure(word, 11.0).x;
            let x = (r.preset_save.x - GAP - w - 6.0).max(r.preset_bar.x + PAD);
            if r.preset_chip_count == 0 || x > r.preset_chips[r.preset_chip_count - 1].right() {
                canvas.text(font, word, Vec2::new(x, ty), 11.0, theme.muted);
            }
        }
        canvas.line(
            Vec2::new(r.preset_bar.x, r.preset_bar.bottom()),
            Vec2::new(r.preset_bar.right(), r.preset_bar.bottom()),
            1.0,
            theme.border,
        );

        let notices = self.os_notices();
        if notices.is_empty() {
            return;
        }
        canvas.fill_rect(r.os_row, theme.popup());
        let mut shown = notices.first();
        let mut end = r.os_row.x + PAD;
        for (i, notice) in notices.iter().take(r.os_pill_count).enumerate() {
            let pill = r.os_pills[i];
            let radius = theme.radius(corner::FLOAT);
            canvas.rounded_rect(pill, radius, theme.accent.with_alpha(0.16));
            canvas.stroke_rect(pill, radius, 1.0, theme.accent);
            let label = Self::os_label(notice.kind);
            let w = font.measure(label, 11.0).x;
            canvas.text(
                font,
                label,
                Vec2::new(
                    pill.x + (pill.width - w) * 0.5,
                    pill.y + (pill.height - font.line_height(11.0)) * 0.5,
                ),
                11.0,
                theme.text,
            );
            if hovered(pill) {
                shown = Some(notice);
            }
            end = pill.right();
        }
        if let Some(notice) = shown {
            let mut message = notice.message.clone();
            if let Some(key) = notice.kind.setting_key() {
                message.push_str(&format!(" (setting: {key})"));
            }
            let x = end + 12.0;
            let room = Rect::new(
                x,
                r.os_row.y,
                (r.os_row.right() - x - PAD).max(0.0),
                r.os_row.height,
            );
            canvas.clipped(room, |c| {
                c.text(
                    font,
                    &message,
                    Vec2::new(
                        x,
                        r.os_row.y + (r.os_row.height - font.line_height(11.0)) * 0.5,
                    ),
                    11.0,
                    theme.muted,
                );
            });
        }
        canvas.line(
            Vec2::new(r.os_row.x, r.os_row.bottom()),
            Vec2::new(r.os_row.right(), r.os_row.bottom()),
            1.0,
            theme.border,
        );
    }

    /// A click on the look bar. Returns whether it was one of its controls.
    fn press_presets(&mut self, p: Vec2, r: &ButtonRects) -> bool {
        if !self.presets_visible() || !r.preset_bar.contains(p) {
            return false;
        }
        let presets = self.preset_list();
        for (i, preset) in presets.iter().take(r.preset_chip_count).enumerate() {
            if r.preset_chips[i].contains(p) {
                self.apply_preset_named(&preset.name);
                return true;
            }
        }
        if r.preset_save.contains(p) {
            self.save_look();
            return true;
        }
        if r.preset_delete.contains(p) {
            self.delete_look();
            return true;
        }
        if r.preset_undo.contains(p) {
            self.undo_look();
            return true;
        }
        false
    }

    /// Something the look bar did to the settings: preserve the active category, drop any
    /// permanent success banner, and emit a clean toast notice (with optional Undo action).
    fn presets_changed(&mut self, tone: StatusTone, message: String, undo_command: Option<&str>) {
        self.rebuild_page();
        self.recompute_dirty();
        if matches!(tone, StatusTone::Error) {
            self.status = Some(SettingsPanelStatus {
                tone,
                message: message.clone(),
            });
        } else {
            self.status = None;
        }
        self.events.push(SettingsPanelEvent::Notice {
            tone,
            message,
            undo_command: undo_command.map(str::to_owned),
        });
        self.events.push(SettingsPanelEvent::SettingChanged {
            key: "preset".to_owned(),
            scope: self.scope,
        });
    }

    fn apply_preset_named(&mut self, name: &str) {
        let presets = self.preset_list();
        let Some(preset) = presets.iter().find(|preset| preset.name == name) else {
            return;
        };
        let undo = {
            let mut settings = self.settings.borrow_mut();
            let current = settings.terminal.theme_choice().to_owned();
            let (undo, terminal) = appearance::apply_preset(&mut settings, preset, &current);
            if let Some(theme) = terminal {
                settings.terminal.set_theme_choice(theme);
            }
            undo
        };
        self.preset_undo = Some(undo);
        self.presets_changed(
            StatusTone::Success,
            format!("Applied the preset {name}."),
            Some("appearance.undo_preset"),
        );
    }

    fn undo_look(&mut self) {
        let Some(undo) = self.preset_undo.take() else {
            return;
        };
        {
            let mut settings = self.settings.borrow_mut();
            let terminal = appearance::undo_preset(&mut settings, &undo);
            settings.terminal.set_theme_choice(terminal);
        }
        self.presets_changed(
            StatusTone::Info,
            format!("Undid the preset {}.", undo.applied),
            None,
        );
    }

    /// Saves the settings as the user's own look: over the saved one they are, else as `My look N`.
    fn save_look(&mut self) {
        let name = match self.current_preset_name() {
            Some(name) if !appearance::is_built_in(&name) => name,
            _ => {
                let taken: Vec<String> = self.preset_list().into_iter().map(|p| p.name).collect();
                (1..)
                    .map(|n| format!("My preset {n}"))
                    .find(|candidate| !taken.iter().any(|t| t.eq_ignore_ascii_case(candidate)))
                    .unwrap_or_else(|| "My preset".to_owned())
            }
        };
        let result = {
            let mut settings = self.settings.borrow_mut();
            let terminal = settings.terminal.theme_choice().to_owned();
            appearance::save_preset(&mut settings, &name, &terminal)
        };
        match result {
            Ok(kept) => self.presets_changed(
                StatusTone::Success,
                format!("Saved the preset {kept}. Save writes it to your settings."),
                None,
            ),
            Err(appearance::PresetError::Empty) => {
                self.presets_changed(StatusTone::Error, "A preset needs a name.".to_owned(), None);
            }
            Err(appearance::PresetError::BuiltIn) => self.presets_changed(
                StatusTone::Error,
                format!("{name} is one of HexRS's own presets and cannot be overwritten."),
                None,
            ),
        }
    }

    fn delete_look(&mut self) {
        let Some(name) = self
            .current_preset_name()
            .filter(|name| !appearance::is_built_in(name))
        else {
            return;
        };
        let removed = appearance::delete_preset(&mut self.settings.borrow_mut(), &name);
        if removed {
            self.presets_changed(StatusTone::Info, format!("Deleted the preset {name}."), None);
        }
    }
}

impl Widget for SettingsPanel {
    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        Vec2::new(available.x.max(520.0), available.y.max(360.0))
    }

    fn focusable(&self) -> bool {
        true
    }

    fn focus_entered(&mut self, reverse: bool) {
        if self.tab == SettingsPanelTab::Preferences {
            self.page.focus_entered(reverse);
        } else {
            self.keys_ui.filter_focused = !reverse;
        }
    }

    fn cursor(&self, bounds: Rect, point: Vec2) -> Option<Cursor> {
        let rects = self.compute_layout(bounds);
        match self.tab {
            SettingsPanelTab::Preferences if rects.body.contains(point) => {
                self.page.cursor(rects.body, point)
            }
            SettingsPanelTab::KeyboardShortcuts if rects.keys_filter.contains(point) => {
                Some(Cursor::Text)
            }
            _ => None,
        }
    }

    fn accepts_text(&self) -> bool {
        match self.tab {
            SettingsPanelTab::Preferences => self.page.accepts_text(),
            SettingsPanelTab::KeyboardShortcuts => self.keys_ui.filter_focused,
        }
    }

    fn wants_tab(&self) -> bool {
        self.tab == SettingsPanelTab::Preferences && self.page.wants_tab()
    }

    fn accepts_scroll(&self) -> bool {
        true
    }

    fn can_autoscroll_at(&self, bounds: Rect, point: Vec2) -> (bool, bool) {
        let rects = self.compute_layout(bounds);
        let can_scroll = match self.tab {
            SettingsPanelTab::Preferences => {
                rects.body.contains(point)
                    && self.page.overlay_bounds(rects.body, bounds).is_none()
                    && (point.x < rects.body.x + self.preference_nav_width(rects.body)
                        || self.page.accepts_scroll())
            }
            SettingsPanelTab::KeyboardShortcuts => {
                rects.keys_list.contains(point) && self.keys_max_scroll(rects.keys_list) > 0.0
            }
        };
        (false, can_scroll)
    }

    fn autoscroll_at(&mut self, bounds: Rect, anchor: Vec2, delta_px: Vec2) -> bool {
        let rects = self.compute_layout(bounds);
        match self.tab {
            SettingsPanelTab::Preferences => {
                if !self.can_autoscroll_at(bounds, anchor).1 || delta_px.y == 0.0 {
                    return false;
                }
                let Some((font, focused)) = &self.preference_event_context else {
                    return false;
                };
                let nav = anchor.x < rects.body.x + self.preference_nav_width(rects.body);
                self.preference_wheel_remaining[usize::from(nav)] = 0.0;
                let point = self.preference_scroll_point(rects.body, nav);
                let mut ctx = EventCtx::new(
                    rects.body,
                    bounds,
                    *focused,
                    true,
                    false,
                    true,
                    font.clone(),
                );
                self.scroll_preferences(&mut ctx, point, -delta_px.y)
            }
            SettingsPanelTab::KeyboardShortcuts => {
                if !rects.keys_list.contains(anchor) {
                    return false;
                }
                self.keys_ui.scroll_ease.stop();
                let previous = self.keys_ui.scroll;
                self.keys_ui.scroll =
                    (previous + delta_px.y).clamp(0.0, self.keys_max_scroll(rects.keys_list));
                self.keys_ui.scroll != previous
            }
        }
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let rects = self.compute_layout(ctx.bounds);
        *self.last_rects.borrow_mut() = rects;
        let theme = ctx.theme;
        let font = ctx.font;

        // Round bottom corners to match the outer modal frame (14px) with a visibly elevated
        // `theme.popup()` body while keeping the top edge flush beneath the modal titlebar.
        let bottom_r = 14.0;
        ctx.canvas
            .rounded_rect(ctx.bounds, bottom_r, theme.popup());
        let top_h = bottom_r.min(ctx.bounds.height);
        ctx.canvas.fill_rect(
            Rect::new(ctx.bounds.x, ctx.bounds.y, ctx.bounds.width, top_h),
            theme.popup(),
        );

        // Top view tabs bar (hidden on Preferences so User | Workspace sits directly below the
        // Settings titlebar, matching C# 03_settings.png).
        let scope_y = if self.tab != SettingsPanelTab::Preferences {
            let top_bar = Rect::new(ctx.bounds.x, ctx.bounds.y, ctx.bounds.width, TOP_BAR_H);
            ctx.canvas.fill_rect(top_bar, theme.surface);
            draw_button(
                ctx.canvas,
                font,
                theme,
                rects.tab_prefs,
                "Preferences",
                false,
                self.hover_point
                    .is_some_and(|p| rects.tab_prefs.contains(p)),
                false,
                true,
            );
            draw_button(
                ctx.canvas,
                font,
                theme,
                rects.tab_keys,
                "Keyboard Shortcuts",
                true,
                self.hover_point.is_some_and(|p| rects.tab_keys.contains(p)),
                false,
                true,
            );
            if self.dirty {
                let tag = "Unsaved changes";
                let tw = font.measure(tag, 12.0).x;
                ctx.canvas.text(
                    font,
                    tag,
                    Vec2::new(
                        top_bar.right() - PAD - tw,
                        top_bar.y + (top_bar.height - font.line_height(12.0)) * 0.5,
                    ),
                    12.0,
                    theme.accent,
                );
            }
            ctx.canvas.line(
                Vec2::new(top_bar.x, top_bar.bottom()),
                Vec2::new(top_bar.right(), top_bar.bottom()),
                1.0,
                theme.border,
            );
            top_bar.bottom()
        } else {
            ctx.bounds.y
        };

        // Scope bar (Preferences)
        if self.tab == SettingsPanelTab::Preferences {
            let sb = Rect::new(ctx.bounds.x, scope_y, ctx.bounds.width, SCOPE_BAR_H);
            ctx.canvas.fill_rect(sb, theme.popup());
            let has_ws = self.settings.borrow().workspace_path().is_some();
            let ws_label = self
                .settings
                .borrow()
                .workspace_folder()
                .and_then(|p| p.file_name())
                .map(|n| format!("Workspace ({})", n.to_string_lossy()))
                .unwrap_or_else(|| "Workspace (none)".to_string());
            let draw_underline_tab =
                |canvas: &mut Canvas, rect: Rect, label: &str, active: bool, enabled: bool| {
                    let hovered = enabled && self.hover_point.is_some_and(|p| rect.contains(p));
                    let ink = if active {
                        theme.text
                    } else if hovered {
                        theme.text
                    } else if enabled {
                        theme.muted
                    } else {
                        theme.muted.with_alpha(0.45)
                    };
                    let lw = font.measure(label, 12.5).x;
                    let tx = rect.x + (rect.width - lw) * 0.5;
                    let ty = rect.y + (rect.height - font.line_height(12.5)) * 0.5;
                    let semi = font.semibold();
                    canvas.text(
                        if active { &semi } else { font },
                        label,
                        Vec2::new(tx, ty),
                        12.5,
                        ink,
                    );
                    if active {
                        canvas.fill_rect(
                            Rect::new(
                                rect.x + 6.0,
                                rect.bottom() - 2.0,
                                (rect.width - 12.0).max(0.0),
                                2.0,
                            ),
                            theme.accent,
                        );
                    }
                };
            draw_underline_tab(
                ctx.canvas,
                rects.scope_user,
                "User",
                self.scope == SettingsScope::User,
                true,
            );
            draw_underline_tab(
                ctx.canvas,
                rects.scope_workspace,
                &ws_label,
                self.scope == SettingsScope::Workspace,
                has_ws,
            );
            if self.scope == SettingsScope::Workspace {
                ctx.canvas.text(
                    font,
                    "Showing workspace-overridable settings only",
                    Vec2::new(
                        rects.scope_workspace.right() + 12.0,
                        sb.y + (sb.height - font.line_height(12.0)) * 0.5,
                    ),
                    12.0,
                    theme.muted,
                );
            }
            ctx.canvas.line(
                Vec2::new(sb.x, sb.bottom()),
                Vec2::new(sb.right(), sb.bottom()),
                1.0,
                theme.border,
            );
        }

        self.paint_presets(ctx.canvas, font, theme, &rects);

        // Status / conflict banner
        if self.status.is_some() || self.keys_ui.pending_clash.is_some() {
            let by = if self.tab == SettingsPanelTab::Preferences {
                ctx.bounds.y + SCOPE_BAR_H + self.presets_height()
            } else {
                ctx.bounds.y + TOP_BAR_H
            };
            let banner = Rect::new(ctx.bounds.x, by, ctx.bounds.width, BANNER_H);
            let tone = self
                .status
                .as_ref()
                .map(|s| s.tone)
                .unwrap_or(StatusTone::Warning);
            let bg = match tone {
                StatusTone::Error => theme.danger.with_alpha(0.18),
                StatusTone::Warning => theme.accent.with_alpha(0.16),
                StatusTone::Success => theme.success.with_alpha(0.16),
                StatusTone::Info => theme.elevated,
            };
            let fg = match tone {
                StatusTone::Error => theme.danger,
                StatusTone::Success => theme.success,
                StatusTone::Warning | StatusTone::Info => theme.text,
            };
            ctx.canvas.fill_rect(banner, bg);
            if let Some(st) = &self.status {
                ctx.canvas.text(
                    font,
                    &st.message,
                    Vec2::new(
                        banner.x + PAD,
                        banner.y + (banner.height - font.line_height(12.0)) * 0.5,
                    ),
                    12.0,
                    fg,
                );
            }
            if self.keys_ui.pending_clash.is_some() {
                draw_button(
                    ctx.canvas,
                    font,
                    theme,
                    rects.clash_replace,
                    "Replace",
                    false,
                    false,
                    true,
                    true,
                );
                draw_button(
                    ctx.canvas,
                    font,
                    theme,
                    rects.clash_keep_both,
                    "Keep Both",
                    false,
                    false,
                    false,
                    true,
                );
                draw_button(
                    ctx.canvas,
                    font,
                    theme,
                    rects.clash_cancel,
                    "Cancel",
                    false,
                    false,
                    false,
                    true,
                );
            }
        }

        // Body: real SettingsPage or Keyboard Shortcuts table
        match self.tab {
            SettingsPanelTab::Preferences => {
                let mut child = Paint {
                    canvas: ctx.canvas,
                    font: ctx.font,
                    theme: ctx.theme,
                    bounds: rects.body,
                    viewport: rects.body,
                    scale: ctx.scale,
                    focused: ctx.focused,
                    hovered: ctx.hovered,
                    pressed: ctx.pressed,
                    enabled: ctx.enabled,
                };
                self.page.paint(&mut child);
            }
            SettingsPanelTab::KeyboardShortcuts => {
                self.paint_keys_view(ctx.canvas, font, theme, &rects);
            }
        }

        // Footer bar: Save / Cancel / Defaults
        if self.footer_h() <= 0.0 {
            return;
        }
        let footer = Rect::new(
            ctx.bounds.x,
            rects.body.bottom(),
            ctx.bounds.width,
            FOOTER_H,
        );
        let footer_r = 14.0;
        ctx.canvas.rounded_rect(footer, footer_r, theme.surface);
        let footer_top_h = footer_r.min(footer.height);
        ctx.canvas.fill_rect(
            Rect::new(footer.x, footer.y, footer.width, footer_top_h),
            theme.surface,
        );
        ctx.canvas.line(
            Vec2::new(footer.x, footer.y),
            Vec2::new(footer.right(), footer.y),
            1.0,
            theme.border,
        );
        if self.confirming_defaults {
            ctx.canvas.text(
                font,
                "Reset current view to defaults?",
                Vec2::new(
                    footer.x + PAD,
                    footer.y + (footer.height - font.line_height(12.5)) * 0.5,
                ),
                12.5,
                theme.text,
            );
            draw_button(
                ctx.canvas,
                font,
                theme,
                rects.confirm_yes,
                "Confirm Reset",
                false,
                false,
                true,
                true,
            );
            draw_button(
                ctx.canvas,
                font,
                theme,
                rects.confirm_no,
                "Keep",
                false,
                false,
                false,
                true,
            );
        } else {
            let hint = if self.settings.borrow().edit_predictions_api_key_status()
                == SecretStatus::UnprotectedInMemory
                && !self.credential_store.is_available()
            {
                "API key in memory only (credential store unavailable)"
            } else {
                ""
            };
            if !hint.is_empty() {
                ctx.canvas.text(
                    font,
                    hint,
                    Vec2::new(
                        footer.x + PAD,
                        footer.y + (footer.height - font.line_height(11.5)) * 0.5,
                    ),
                    11.5,
                    theme.muted,
                );
            }
            draw_button(
                ctx.canvas,
                font,
                theme,
                rects.btn_defaults,
                "Defaults",
                false,
                false,
                false,
                true,
            );
            draw_button(
                ctx.canvas,
                font,
                theme,
                rects.btn_cancel,
                "Cancel",
                false,
                false,
                false,
                self.dirty,
            );
            draw_button(
                ctx.canvas,
                font,
                theme,
                rects.btn_save,
                "Save",
                false,
                false,
                true,
                self.dirty || self.storage.is_some(),
            );
        }
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        self.last_bounds = ctx.bounds;
        let rects = self.compute_layout(ctx.bounds);
        *self.last_rects.borrow_mut() = rects;

        // Capture mode intercepts key presses before anything else.
        if self.keys_ui.capturing
            && let InputEvent::Key {
                key, down: true, ..
            } = event.event
        {
            if self.handle_capture_key(key, event.modifiers) {
                ctx.consume();
                ctx.redraw();
            }
            return;
        }

        // Ctrl+S saves directly from inside the panel.
        if let InputEvent::Key {
            key: Key::S,
            down: true,
            ..
        } = event.event
            && event.modifiers.primary()
            && !event.modifiers.shift
            && !event.modifiers.alt
        {
            let _ = self.save();
            ctx.consume();
            ctx.redraw();
            return;
        }

        // The id of the selected command, for the keys file.
        if self.tab == SettingsPanelTab::KeyboardShortcuts
            && matches!(event.event, InputEvent::Key { key: Key::C, down: true, .. })
            && event.modifiers.primary()
            && event.modifiers.shift
            && !event.modifiers.alt
        {
            if let Some(&entry_idx) = self.visible_key_indices().get(self.keys_ui.selected_index) {
                let command = self.keybindings.borrow().entries()[entry_idx].command_id.clone();
                let message = format!("Copied the command ID {command}");
                self.status = Some(SettingsPanelStatus { tone: StatusTone::Info, message });
                ctx.copy_text(command);
                ctx.redraw();
            }
            ctx.consume();
            return;
        }

        // Clipboard shortcuts on the Keyboard Shortcuts view (Preferences delegates via EventCtx::absorb).
        if self.tab == SettingsPanelTab::KeyboardShortcuts
            && let InputEvent::Key {
                key, down: true, ..
            } = event.event
            && event.modifiers.primary()
            && !event.modifiers.shift
            && !event.modifiers.alt
        {
            match key {
                Key::C => {
                    let copied = if self.keys_ui.filter_focused {
                        (!self.keys_ui.filter_text.is_empty())
                            .then(|| self.keys_ui.filter_text.clone())
                    } else {
                        let rows = self.visible_key_indices();
                        rows.get(self.keys_ui.selected_index).map(|&idx| {
                            let kb = self.keybindings.borrow();
                            let entry = &kb.entries()[idx];
                            if !entry.shortcut.is_empty() {
                                shown_here(&entry.shortcut)
                            } else {
                                entry.label.clone()
                            }
                        })
                    };
                    if let Some(text) = copied {
                        ctx.copy_text(text);
                        ctx.consume();
                        ctx.redraw();
                        return;
                    }
                }
                Key::X if self.keys_ui.filter_focused && !self.keys_ui.filter_text.is_empty() => {
                    let cut = std::mem::take(&mut self.keys_ui.filter_text);
                    self.keys_ui.selected_index = 0;
                    self.keys_ui.scroll = 0.0;
                    self.keys_ui.scroll_ease.stop();
                    ctx.copy_text(cut);
                    ctx.consume();
                    ctx.redraw();
                    ctx.emit(Action::Changed);
                    return;
                }
                _ => {}
            }
        }

        // If Preferences has an open popup/dropdown overlay, let it intercept clicks/keys first.
        if self.tab == SettingsPanelTab::Preferences
            && self
                .page
                .overlay_bounds(rects.body, ctx.viewport)
                .is_some_and(|ov| match &event.event {
                    InputEvent::Pointer(pointer) => {
                        pointer.phase == Phase::Down && ov.contains(pointer.position)
                    }
                    InputEvent::Scroll(_) => true,
                    _ => false,
                })
        {
            let mut child_ctx = ctx.nested(rects.body);
            child_ctx.focused = ctx.focused && !self.keys_ui.capturing && !self.confirming_defaults;
            child_ctx.hovered = self.hover_point.is_some_and(|p| {
                rects.body.contains(p)
                    || self
                        .page
                        .overlay_bounds(rects.body, ctx.viewport)
                        .is_some_and(|ov| ov.contains(p))
            });
            self.page.event(&mut child_ctx, event);
            ctx.absorb(child_ctx);
            self.consume_page_events();
            return;
        }

        if self.tab == SettingsPanelTab::Preferences {
            if let InputEvent::Scroll(scroll) = &event.event
                && scroll.unit == ScrollUnit::Lines
                && rects.body.contains(event.mouse)
            {
                let nav = event.mouse.x < rects.body.x + self.preference_nav_width(rects.body);
                let row_height = if nav {
                    30.0
                } else {
                    self.page.metrics().control_height
                };
                let delta = scroll.delta.y * 3.0 * row_height * self.page.zoom_now();
                if self.os_accessibility.reduce_motion {
                    let focused =
                        ctx.focused && !self.keys_ui.capturing && !self.confirming_defaults;
                    let mut child = ctx.nested(rects.body);
                    child.focused = focused;
                    let point = self.preference_scroll_point(rects.body, nav);
                    self.scroll_preferences(&mut child, point, delta);
                    ctx.absorb(child);
                } else {
                    let remaining = &mut self.preference_wheel_remaining[usize::from(nav)];
                    if *remaining * delta < 0.0 {
                        *remaining = 0.0;
                    }
                    *remaining += delta;
                    ctx.request_smooth();
                }
                ctx.consume();
                return;
            }
            if matches!(
                &event.event,
                InputEvent::Scroll(_)
                    | InputEvent::Pointer(Pointer {
                        phase: Phase::Down,
                        ..
                    })
            ) {
                self.preference_wheel_remaining = [0.0; 2];
            }
        }

        let handled = match &event.event {
            InputEvent::Pointer(pointer) => self.handle_pointer(ctx, pointer, &rects),
            InputEvent::Scroll(scroll)
                if self.tab == SettingsPanelTab::KeyboardShortcuts
                    && rects.keys_list.contains(event.mouse) =>
            {
                let delta = match scroll.unit {
                    ScrollUnit::Lines => scroll.delta.y * 3.0 * KEYS_ROW_H,
                    _ => scroll.pixels(rects.keys_list.size()).y,
                };
                let max_scroll = self.keys_max_scroll(rects.keys_list);
                let speed = if self.os_accessibility.reduce_motion {
                    0.0
                } else {
                    1.0
                };
                if speed <= 0.0 || scroll.unit != ScrollUnit::Lines {
                    self.keys_ui.scroll = (self.keys_ui.scroll - delta).clamp(0.0, max_scroll);
                    self.keys_ui.scroll_ease.stop();
                } else {
                    self.keys_ui
                        .scroll_ease
                        .wheel(self.keys_ui.scroll, -delta, max_scroll);
                    ctx.request_smooth();
                }
                true
            }
            InputEvent::Key {
                key, down: true, ..
            } if self.tab == SettingsPanelTab::KeyboardShortcuts => self.handle_keys_view_key(*key),
            InputEvent::Text(text)
                if self.tab == SettingsPanelTab::KeyboardShortcuts
                    && self.keys_ui.filter_focused =>
            {
                self.keys_ui.filter_text.push_str(text);
                self.keys_ui.selected_index = 0;
                self.keys_ui.scroll = 0.0;
                self.keys_ui.scroll_ease.stop();
                true
            }
            InputEvent::Paste(text)
                if self.tab == SettingsPanelTab::KeyboardShortcuts
                    && self.keys_ui.filter_focused =>
            {
                let line: String = text.chars().filter(|c| !matches!(c, '\r' | '\n')).collect();
                if !line.is_empty() {
                    self.keys_ui.filter_text.push_str(&line);
                    self.keys_ui.selected_index = 0;
                    self.keys_ui.scroll = 0.0;
                    self.keys_ui.scroll_ease.stop();
                }
                true
            }
            _ => false,
        };

        if handled {
            ctx.consume();
            ctx.redraw();
            ctx.emit(Action::Changed);
            return;
        }

        if self.tab == SettingsPanelTab::Preferences {
            let mut child_ctx = ctx.nested(rects.body);
            child_ctx.focused = ctx.focused && !self.keys_ui.capturing && !self.confirming_defaults;
            child_ctx.hovered = self.hover_point.is_some_and(|p| rects.body.contains(p));
            self.page.event(&mut child_ctx, event);
            ctx.absorb(child_ctx);
            self.consume_page_events();
        }
    }

    fn tick(&mut self, ctx: &mut EventCtx, dt: f32) {
        if self.tab == SettingsPanelTab::Preferences {
            self.look_at_host_choices(dt);
            let rects = self.compute_layout(ctx.bounds);
            let mut child_ctx = ctx.nested(rects.body);
            child_ctx.focused = ctx.focused && !self.keys_ui.capturing && !self.confirming_defaults;
            child_ctx.hovered = self.hover_point.is_some_and(|p| rects.body.contains(p));
            self.preference_event_context = Some((ctx.font.clone(), child_ctx.focused));
            self.page.tick(&mut child_ctx, dt);
            if dt > 0.0 {
                if self.page.overlay_bounds(rects.body, ctx.viewport).is_some() {
                    self.preference_wheel_remaining = [0.0; 2];
                }
                for nav in [false, true] {
                    let index = usize::from(nav);
                    let remaining = self.preference_wheel_remaining[index];
                    if remaining == 0.0 {
                        continue;
                    }
                    let delta = if remaining.abs() <= 0.75 || self.os_accessibility.reduce_motion {
                        remaining
                    } else {
                        remaining * (1.0 - (-32.0 * dt).exp())
                    };
                    let point = self.preference_scroll_point(rects.body, nav);
                    if self.scroll_preferences(&mut child_ctx, point, delta) {
                        self.preference_wheel_remaining[index] -= delta;
                    } else {
                        self.preference_wheel_remaining[index] = 0.0;
                    }
                    if self.preference_wheel_remaining[index] != 0.0 {
                        ctx.request_smooth();
                    }
                }
            }
            ctx.absorb(child_ctx);
            self.consume_page_events();
        } else if self.keys_ui.scroll_ease.needs_frame() || self.keys_ui.scroll_ease.goal.is_some()
        {
            let list = self.compute_layout(ctx.bounds).keys_list;
            let max_scroll = self.keys_max_scroll(list);
            let speed = if self.os_accessibility.reduce_motion {
                0.0
            } else {
                1.0
            };
            self.keys_ui.scroll_ease.clamp(max_scroll);
            self.keys_ui.scroll_ease.take_needs_frame();
            let next = self
                .keys_ui
                .scroll_ease
                .step(self.keys_ui.scroll, dt, speed)
                .clamp(0.0, max_scroll);
            if next != self.keys_ui.scroll {
                self.keys_ui.scroll = next;
                ctx.redraw();
            }
            if self.keys_ui.scroll_ease.needs_frame() || self.keys_ui.scroll_ease.goal.is_some() {
                ctx.request_smooth();
            }
        }
    }

    fn overlay_bounds(&self, bounds: Rect, viewport: Rect) -> Option<Rect> {
        if self.tab == SettingsPanelTab::Preferences {
            let rects = self.compute_layout(bounds);
            self.page.overlay_bounds(rects.body, viewport)
        } else {
            None
        }
    }

    fn paint_overlay(&self, ctx: &mut Paint<'_>) {
        if self.tab == SettingsPanelTab::Preferences {
            let rects = self.compute_layout(ctx.bounds);
            let mut child = Paint {
                canvas: ctx.canvas,
                font: ctx.font,
                theme: ctx.theme,
                bounds: rects.body,
                viewport: ctx.viewport,
                scale: ctx.scale,
                focused: ctx.focused,
                hovered: ctx.hovered,
                pressed: ctx.pressed,
                enabled: ctx.enabled,
            };
            self.page.paint_overlay(&mut child);
        }
    }
}

/// A shortcut as the keyboard of this system says it.
fn shown_here(shortcut: &str) -> String {
    horizon_ui::display::shortcut_shown(shortcut, cfg!(target_os = "macos"))
}

fn is_chord_prefix_key(stroke: KeyStroke) -> bool {
    stroke.control
        && !stroke.alt
        && !stroke.shift
        && matches!(
            stroke.key,
            Key::K | Key::M | Key::E | Key::R | Key::BackSlash
        )
}

#[allow(clippy::too_many_arguments)]
fn draw_button(
    canvas: &mut Canvas,
    font: &Font,
    theme: &Theme,
    rect: Rect,
    label: &str,
    selected: bool,
    hovered: bool,
    primary: bool,
    enabled: bool,
) {
    let variant = match (primary, selected) {
        (true, _) => Variant::Primary,
        (_, true) => Variant::Chosen,
        _ => Variant::Secondary,
    };
    let state = State::over(hovered).unless_off(!enabled);
    parts::button(canvas, font, theme, rect, Face::text(label).at(12.0), variant, state);
}
