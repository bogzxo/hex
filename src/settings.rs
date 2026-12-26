//! Hex settings, project/user scopes, keyboard bindings, profiles, `.editorconfig`,
//! recent files, and session persistence.
//!
//! Defaults are completely side-effect-free (no disk I/O, no environment reads, never
//! touches user configuration folders). All persistence is explicit via caller-supplied
//! paths and [`horizon_ui::settings::SettingsStorage`].

pub mod appearance;
mod backups;
mod choices;
mod editorconfig;
mod extensions;
mod keybindings;
mod model;
mod panel;
mod persistence;
mod profiles;
mod session;
pub(crate) mod shared;
mod table;
mod text;
mod terminal;
mod ui;
mod workspace;

pub use editorconfig::{
    EDITORCONFIG_FILE, EditorConfigSection, EditorConfigValues, ParsedEditorConfig,
    evaluate_values as evaluate_editorconfig_values, for_path as editorconfig_for_path,
    matches_glob as editorconfig_matches_glob, parse_editorconfig,
};
pub use keybindings::{
    CONFLICTS_TOKEN, DEFAULT_EXTRAS, ExtensionShortcut, GO_BACK, GO_FORWARD, KeyBindingEntry, KeyClash,
    KeyConflict, KeySource, KeyWhen, Keybindings, KeybindingsError, KeysFilter, MODIFIED_TOKEN, QUIT, REDO, REPLACE,
    SOURCE_TOKEN, TIME_MACHINE, VISUAL_STUDIO_EXTRAS, VISUAL_STUDIO_LAYER, WHEN_TOKEN,
    chords_overlap, default_hex_commands, keys_by_id, keys_shown, parse_keys_hor, write_keys_hor,
};
pub use model::{
    AERO_COLOR_IDS, AERO_COLOR_KEY, AERO_DEFAULT_COLOR, AERO_DEFAULT_INTENSITY,
    AERO_INTENSITY_KEY, AERO_LEAST_INTENSITY, AERO_MOST_INTENSITY, AERO_NAME, AERO_SWATCHES,
    AERO_THEME, AERO_TRANSPARENCY_KEY, AGENT_DATA_FOLDER, APPEARANCE_BACKUP_SUFFIX,
    APPEARANCE_MARKER_SUFFIX, APPEARANCE_VERSION, APPEARANCE_VERSION_KEY, AddedServer, AeroSwatch,
    BUILT_IN_MODULES, BUILT_IN_MODULE_IDS, BUILT_IN_PRESETS, CredentialError, CredentialStore,
    DEFAULT_CARET_GLIDE, DEFAULT_CATALOG,
    DEFAULT_LINK_PORT, DEFAULT_LLAMACPP_CONTEXT, DEFAULT_LLAMACPP_PORT, DEFAULT_WRAP_FLOW,
    DISCORD_FOLDER_KEYS, DISCORD_PRESENCE, EDIT_PREDICTIONS_EXCLUDE, ENGINE_KEYS_FILE,
    FRAME_RATES, GLASS_CLEAR_BEND, GLASS_CLEAR_BLUR, GLASS_CLEAR_CLARITY, GRIDS,
    HAPTICS_CHOICES, HapticPolicy, HexSettings, KEYS_FILE, KEYS_FILE_BEFORE, LANGUAGE_OVERRIDES,
    LEAST_HDR_HEADROOM_CAP, LEAST_INTERFACE_SIZE, LEAST_STRETCH, LEGACY_FILE, LEGACY_KEYS_FILE,
    LLAMACPP, LLAMACPP_AUTO_OFFLOAD, LLAMACPP_OFFLOADS, LOCAL_AI_ENGINES, LOCAL_AI_LLAMACPP,
    LOCAL_AI_OLLAMA, LOCAL_AI_UI_MODES, MATCH_TERMINAL_THEME, MOST_HDR_HEADROOM_CAP,
    MOST_INTERFACE_SIZE, MOST_STRETCH, OLLAMA_OPENAI_URL, OLLAMA_URL, PREDICTION_API_KEY,
    PREDICTION_KEY_ENV, PREDICTION_KINDS, PREDICTION_PROMPT_FORMATS, PROTECTED_PREFIX,
    PredictionTuning, ProtectedSecret, RECENT_FILE, SESSION_FILE,
    SETTINGS_FILE, SavedPreset, SecretStatus, SettingsScope, TERMINAL_SESSIONS_FILE, THINKINGS,
    THINK_MODEL, UnavailableCredentialStore,
    USUAL_AI_EDIT_MAX_TOKENS, USUAL_DISCORD_HIDE_GLOBS,
    USUAL_EDIT_PREDICTIONS_DISABLED_LANGUAGES, USUAL_EDIT_PREDICTIONS_EXCLUDE, USUAL_FILES_EXCLUDE,
    USUAL_LOOK, USUAL_SEARCH_EXCLUDE, USUAL_SKIN, USUAL_TERMINAL_THEME, USUAL_THEME,
    WORKSPACE_FILE, WORKSPACE_FOLDER, aero_swatch_find, appearance_migration, clean_patterns,
    family_of, matching_terminal_theme, mode_of, parse_rulers, portable_path_str, rulers_text,
    scroll_speed_of, skin_and_family, theme_follow_needs_pin, variant_of, workspace_trust_key,
};
pub use shared::FileMistake;
pub use panel::{
    KeysSortColumn, SettingsPanel, SettingsPanelEvent, SettingsPanelStatus, SettingsPanelTab,
    StatusTone,
};
pub use persistence::{
    LoadReport, SaveReport, SettingsError, appearance_backup_path, appearance_marker_path,
    backup_appearance, load_from, load_with_legacy, prepare_macos_system_momentum,
    prepare_modules_from_text, save_to, save_to_with_policy, save_to_with_store,
    sections_for_write, sections_for_write_with_store, write_appearance_marker,
};
pub use profiles::{
    ACTIVE_PROFILE_FILE, ALLOWED_KEYMAPS, HexProfile, KEYMAP_HELIX, KEYMAP_VIM,
    KEYMAP_VISUAL_STUDIO, KEYMAP_VSCODE, PROFILE_EXTENSION, ProfileError, ProfileSwitchResult,
    active_profile_id, built_in_profiles, export_profile, find_built_in, import_profile,
    is_valid_keymap, load_profile, normalize_id, normalize_keymap, parse_profile, profile_path,
    save_profile, serialize_hidl, serialize_json, set_active_profile_id, switch_to as switch_profile,
};
pub use backups::{
    BACKUP_AFTER, BACKUP_AGAIN, BACKUP_HEADER, BACKUP_UNTITLED, BackupEntry, BackupRestoreReport,
    BackupRetarget, UnsavedBackups, backup_key_of, format_backup_text, no_copy, parse_backup_text,
};
pub use session::{
    AuxiliaryWindowSnapshot, DAWN_DOCK_BOTTOM_ID, DAWN_DOCK_PROPERTIES_ID, DAWN_DOCK_SIDEBAR_ID,
    DAWN_REF_HEIGHT, DAWN_REF_WIDTH, DOCK_LAYOUT_FILE, DockSnapshot, HexSide, MAX_PANEL,
    MAX_RECENT, MAX_SIDE, MIN_PANEL, MIN_SIDE, OpenDocumentRef, RecentFiles,
    SESSION_SAVE_EVERY, SESSION_VERSION, TEXT_FILE, SessionController, SessionError, SessionPaths,
    SessionSaveReport, SessionState, SplitSnapshot, StartupReport, WindowBounds,
};
pub use extensions::{
    EXTENSION_SECTION, ExtensionSettingsGroup, ExtensionSettingsSource, extension_row_key,
};
pub use text::{HexText, fill as fill_text, install_texts, load_texts, said};
pub use choices::{
    BUNDLED_FONTS, FontFacts, HostChoices, ShellChoice, SystemFont, code_font_choices, font_choices,
    host_choices, known_choices, profile_choices, read_font_facts, scan_system_fonts, system_font_file,
};
pub use terminal::{
    TerminalSettingsSource, terminal_catalog, terminal_catalog_with, terminal_entries_for_write, terminal_group,
    terminal_row_keys, usual_terminal_settings,
};
pub use table::{SettingRow, is_known, is_usual, ranges, row_of, rows, usual_values};
pub use ui::{
    AGENTS, AI, BACKDROP, BUILT_IN_PARTS, BUILT_IN_SECTIONS, CARET, CODE, DESIGNER, DISCORD,
    DISPLAY, FILES, GIT, GIT_ENABLED, HORIZON, HexSettingsSource, KEYS, LATENCY, LINK,
    LINK_AGENTS, LINK_PUBLISH, LINK_SYNC, LOCAL_AI_WINDOW, LOOKS, MATERIAL, MODULES, MOTION,
    PHOTOS, POWER, RENDERING, RUN, SAVE, SCROLLING, STARTUP, SettingsChangeNotice, TEXT,
    TEXT_SIZE, THEME, WINDOW, build_settings_page, is_local_ai_windows, legacy_keywords,
    requires_git, scoped_catalog, settings_catalog,
};
pub use workspace::{
    APPEARANCE_WORKSPACE_KEYS, ScopeNote, WORKSPACE_KEYS, WorkspaceRetryOutcome, is_workspace_key,
    workspace_path_of,
};

/// Canonical crate-root alias expected by `src/lib.rs` and `src/app.rs`.
pub type Settings = HexSettings;

use crate::bridge::AppSnapshot;

impl HexSettings {
    /// Applies persisted dock visibility and code zoom onto an [`AppSnapshot`].
    pub fn apply_to_snapshot(&self, snapshot: &mut AppSnapshot) {
        snapshot.sidebar_visible = !self.side_bar_hidden;
        snapshot.bottom_visible = !self.panel_hidden;
        snapshot.code_zoom = self.code_zoom;
    }

    /// Captures dock visibility, workspace root, and code zoom from an [`AppSnapshot`].
    pub fn capture_from_snapshot(&mut self, snapshot: &AppSnapshot) {
        self.side_bar_hidden = !snapshot.sidebar_visible;
        self.panel_hidden = !snapshot.bottom_visible;
        self.code_zoom = snapshot.code_zoom.clamp(0.5, 3.0);
        if let Some(root) = &snapshot.workspace_root {
            self.last_workspace = portable_path_str(&root.to_string_lossy());
        }
    }
}
