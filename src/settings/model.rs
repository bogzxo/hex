//! Core Hex settings model, constants, appearance helpers, and appearance v2 migration.
//!
//! Port of `HexSettings.cs`, `HexSettings.Appearance.cs`, `HexSettings.Languages.cs`,
//! `HexSettings.AiEdit.cs`, `HexSettings.Discord.cs`, `HexSettings.LlamaCpp.cs`,
//! `HexSettings.LocalAi.cs`, `HexSettings.Prediction.cs`, `HexSettings.Modules.cs`,
//! `HexAeroColors.cs`, `HexAddedServer.cs`, and `AppearanceMigration.cs`.

use super::shared::{Entries, LastSynced};
use horizon_hidl::Value;
use horizon_terminal::settings::TerminalSettings;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

// ---- File and folder constants ------------------------------------------------------------------

/// Legacy standalone editor settings file name (pre-sectioned format).
pub const LEGACY_FILE: &str = "hex_settings.hor";
/// Current sectioned settings file shared by Dawn, Dusk, and extensions.
pub const SETTINGS_FILE: &str = "settings.hor";
/// Folder inside a project holding workspace overrides.
pub const WORKSPACE_FOLDER: &str = ".hex";
/// Workspace overrides file inside [`WORKSPACE_FOLDER`].
pub const WORKSPACE_FILE: &str = "settings.hor";
/// The lists of recent files and folders in the settings folder.
pub const RECENT_FILE: &str = "hex_recent.txt";
pub const RECENT_FOLDERS_FILE: &str = "hex_recent_folders.txt";
/// User keyboard shortcut overrides file in the settings folder.
pub const KEYS_FILE: &str = "dawn_keys.hor";
/// Legacy keyboard shortcut overrides file name.
pub const LEGACY_KEYS_FILE: &str = "keys.hor";
/// The keys as they were while the file named a command by its menu label.
pub const KEYS_FILE_BEFORE: &str = "dawn_keys.before-14.hor";
/// Separate persistent Horizon Engine shortcut overrides file.
pub const ENGINE_KEYS_FILE: &str = "engine_keys.hor";
/// Dawn editor session persistence file (open documents, active tab, windows, dock).
pub const SESSION_FILE: &str = "hex_session.hor";
/// Dusk terminal session persistence file.
pub const TERMINAL_SESSIONS_FILE: &str = "sessions.hor";
/// Marker file suffix recording that appearance migration/pinning was decided.
pub const APPEARANCE_MARKER_SUFFIX: &str = ".appearance";
/// Backup suffix created before rewriting legacy appearance keys.
pub const APPEARANCE_BACKUP_SUFFIX: &str = ".before-appearance-1";
/// Appearance schema version.
pub const APPEARANCE_VERSION: i32 = 1;
/// Key storing the appearance schema version inside the `editor` section.
pub const APPEARANCE_VERSION_KEY: &str = "appearance_version";
/// Sentinel terminal theme meaning "match the active editor theme".
pub const MATCH_TERMINAL_THEME: &str = "match";

// ---- Default values and ranges ------------------------------------------------------------------

pub const USUAL_SKIN: &str = "flat";
pub const USUAL_THEME: &str = "solstice";
pub const USUAL_TERMINAL_THEME: &str = "solstice_dusk";
pub const USUAL_LOOK: &str = "Solstice";
pub const DEFAULT_CATALOG: &str = "bogzxo/hex-extensions";

pub const GRIDS: &[f32] = &[0.0, 2.0, 4.0, 8.0, 16.0];
pub const LEAST_INTERFACE_SIZE: f32 = 0.75;
pub const MOST_INTERFACE_SIZE: f32 = 2.0;
pub const LEAST_STRETCH: f32 = 0.25;
pub const MOST_STRETCH: f32 = 4.0;
pub const LEAST_HDR_HEADROOM_CAP: f32 = 1.0;
pub const MOST_HDR_HEADROOM_CAP: f32 = 4.0;
pub const DEFAULT_LINK_PORT: i32 = 47833;
pub const DEFAULT_CARET_GLIDE: f32 = 0.08;
pub const DEFAULT_WRAP_FLOW: f32 = 12.0;
pub const GLASS_CLEAR_BLUR: f32 = 16.0;
pub const GLASS_CLEAR_CLARITY: f32 = 0.85;
pub const GLASS_CLEAR_BEND: f32 = 6.0;

pub const LLAMACPP: &str = "llamacpp";
pub const LOCAL_AI_LLAMACPP: &str = "llamacpp";
pub const LOCAL_AI_OLLAMA: &str = "ollama";
pub const DEFAULT_LLAMACPP_PORT: i32 = 8080;
pub const DEFAULT_LLAMACPP_CONTEXT: i32 = 16384;
pub const LLAMACPP_AUTO_OFFLOAD: &str = "auto";
pub const LLAMACPP_OFFLOADS: &[&str] = &["auto", "gpu", "cpu", "hybrid"];

pub const USUAL_AI_EDIT_MAX_TOKENS: i32 = 4096;
pub const EDIT_PREDICTIONS_EXCLUDE: &str = "edit_predictions_exclude";
pub const PREDICTION_API_KEY: &str = "edit_predictions_api_key";
/// Prefix marking a platform-protected API key record inside `settings.hor`.
pub const PROTECTED_PREFIX: &str = "protected:";
/// Environment variable name documented for external API keys (never auto-read by defaults).
pub const PREDICTION_KEY_ENV: &str = "HEX_EDIT_PREDICTION_API_KEY";
pub const OLLAMA_URL: &str = "http://localhost:11434";
pub const OLLAMA_OPENAI_URL: &str = "http://localhost:11434/v1/completions";
pub const THINK_MODEL: &str = "model";
pub const THINKINGS: &[&str] = &["model", "off", "on", "low", "medium", "high"];
pub const LOCAL_AI_ENGINES: &[&str] = &[LOCAL_AI_LLAMACPP, LOCAL_AI_OLLAMA];
pub const LOCAL_AI_UI_MODES: &[&str] = &["auto", "simple", "advanced"];
pub const HAPTICS_CHOICES: &[&str] = &["off", "snaps", "all"];
pub const FRAME_RATES: &[&str] = &["display", "60", "30"];
pub const PREDICTION_PROMPT_FORMATS: &[&str] = &[
    "infer",
    "zeta21",
    "zeta2",
    "qwen",
    "code_llama",
    "star_coder",
    "deepseek_coder",
    "code_gemma",
    "codestral",
];
pub const PREDICTION_KINDS: &[&str] = &["auto", "edit_model", "fim", "instruct", "fim_instruct"];

pub const AGENT_DATA_FOLDER: &str = "agent_data_folder";
pub const DISCORD_PRESENCE: &str = "discord_presence";
pub const DISCORD_FOLDER_KEYS: &[&str] = &[
    "discord_show_file",
    "discord_show_workspace",
    "discord_show_language_icon",
];
pub const LANGUAGE_OVERRIDES: &str = "language_overrides";

pub const USUAL_FILES_EXCLUDE: &[&str] = &[
    "**/.git",
    "**/.svn",
    "**/.hg",
    "**/CVS",
    "**/.DS_Store",
    "**/Thumbs.db",
    "**/.vs",
];

pub const USUAL_SEARCH_EXCLUDE: &[&str] = &[
    "**/node_modules",
    "**/bin",
    "**/obj",
    "**/venv",
    "**/.venv",
    "**/__pycache__",
    "**/target",
    "**/dist",
    "**/.terraform",
    "**/.gradle",
    "**/.tox",
    "**/.pytest_cache",
    "**/Build History",
];

pub const USUAL_DISCORD_HIDE_GLOBS: &[&str] = &[
    "**/.env*",
    "**/secrets/**",
    "**/*.pem",
    "**/*.key",
    "**/*.pfx",
    "**/*.p12",
    "**/id_rsa*",
    "**/id_ed25519*",
];

pub const USUAL_EDIT_PREDICTIONS_EXCLUDE: &[&str] = &[
    "**/.env",
    "**/.env.*",
    "**/*.pem",
    "**/*.key",
    "**/*.pfx",
    "**/*.p12",
    "**/id_rsa*",
    "**/id_ed25519*",
    "**/*secret*",
    "**/*credential*",
    "**/.npmrc",
    "**/.pypirc",
    "**/.netrc",
    "**/*.kdbx",
];

pub const USUAL_EDIT_PREDICTIONS_DISABLED_LANGUAGES: &[&str] = &["plaintext", "markdown"];

pub const BUILT_IN_MODULE_IDS: &[&str] = &[
    "hidl",
    "link",
    "local_ai",
    "agentic",
    "dusk",
    "notebooks",
    "designer",
    "photos",
    "horizon",
];

/// Built-in module descriptors mapping module id -> (setting_key, default_enabled).
pub const BUILT_IN_MODULES: &[(&str, &str, bool)] = &[
    ("hidl", "module_hidl", true),
    ("link", "module_link", true),
    ("local_ai", "module_local_ai", true),
    ("agentic", "module_agentic", true),
    ("dusk", "module_dusk", true),
    ("notebooks", "module_notebooks", true),
    ("designer", "module_designer", true),
    ("photos", "module_photos", true),
    ("horizon", "module_horizon", true),
];

/// Built-in look preset names recognized during appearance migration.
pub const BUILT_IN_PRESETS: &[&str] = &[
    "Solstice",
    "Fluid Glass",
    "Frosted Glass",
    "Windows Acrylic",
    "Visual Studio",
];

// ---- Aero swatches (`HexAeroColors.cs`) ---------------------------------------------------------

pub const AERO_THEME: &str = "aero";
pub const AERO_NAME: &str = "Windows Aero";
pub const AERO_DEFAULT_COLOR: &str = "sky";
pub const AERO_COLOR_KEY: &str = "aero_color";
pub const AERO_INTENSITY_KEY: &str = "aero_intensity";
pub const AERO_TRANSPARENCY_KEY: &str = "aero_transparency";
pub const AERO_DEFAULT_INTENSITY: i32 = 42;
pub const AERO_LEAST_INTENSITY: i32 = 10;
pub const AERO_MOST_INTENSITY: i32 = 85;

/// One Windows Aero window colour swatch with its original sRGB hex value and default intensity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AeroSwatch {
    pub id: &'static str,
    pub rgb: u32,
    pub intensity: i32,
}

impl AeroSwatch {
    /// Returns normalized sRGB colour channels `[r, g, b]` in `0.0..=1.0`.
    pub fn color_rgb(self) -> [f32; 3] {
        [
            ((self.rgb >> 16) & 255) as f32 / 255.0,
            ((self.rgb >> 8) & 255) as f32 / 255.0,
            (self.rgb & 255) as f32 / 255.0,
        ]
    }
}

pub const AERO_SWATCHES: &[AeroSwatch] = &[
    AeroSwatch {
        id: "sky",
        rgb: 0x74B8FC,
        intensity: 42,
    },
    AeroSwatch {
        id: "twilight",
        rgb: 0x0046AD,
        intensity: 66,
    },
    AeroSwatch {
        id: "sea",
        rgb: 0x32CDCD,
        intensity: 50,
    },
    AeroSwatch {
        id: "leaf",
        rgb: 0x14A600,
        intensity: 40,
    },
    AeroSwatch {
        id: "lime",
        rgb: 0x97D937,
        intensity: 40,
    },
    AeroSwatch {
        id: "sun",
        rgb: 0xFADC0E,
        intensity: 33,
    },
    AeroSwatch {
        id: "pumpkin",
        rgb: 0xFF9C00,
        intensity: 50,
    },
    AeroSwatch {
        id: "ruby",
        rgb: 0xCE0F0F,
        intensity: 66,
    },
    AeroSwatch {
        id: "fuchsia",
        rgb: 0xFF0099,
        intensity: 40,
    },
    AeroSwatch {
        id: "blush",
        rgb: 0xFCC7F8,
        intensity: 44,
    },
    AeroSwatch {
        id: "violet",
        rgb: 0x6E3BA1,
        intensity: 52,
    },
    AeroSwatch {
        id: "lavender",
        rgb: 0x8D5A94,
        intensity: 32,
    },
    AeroSwatch {
        id: "taupe",
        rgb: 0x98844C,
        intensity: 40,
    },
    AeroSwatch {
        id: "chocolate",
        rgb: 0x4F1B1B,
        intensity: 66,
    },
    AeroSwatch {
        id: "slate",
        rgb: 0x555555,
        intensity: 50,
    },
    AeroSwatch {
        id: "frost",
        rgb: 0xFCFCFC,
        intensity: 33,
    },
];

pub const AERO_COLOR_IDS: &[&str] = &[
    "sky",
    "twilight",
    "sea",
    "leaf",
    "lime",
    "sun",
    "pumpkin",
    "ruby",
    "fuchsia",
    "blush",
    "violet",
    "lavender",
    "taupe",
    "chocolate",
    "slate",
    "frost",
];

pub fn aero_swatch_find(id: &str) -> AeroSwatch {
    AERO_SWATCHES
        .iter()
        .copied()
        .find(|s| s.id == id)
        .unwrap_or(AERO_SWATCHES[0])
}

// ---- Enums & helper records ---------------------------------------------------------------------

/// Active settings scope matching VS Code / Hex's User vs Workspace tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SettingsScope {
    #[default]
    User,
    Workspace,
}

/// Trackpad haptic pulse policy corresponding to `HexSettings.Haptics`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum HapticPolicy {
    Off,
    #[default]
    Snaps,
    All,
}

impl HapticPolicy {
    pub fn from_setting(value: &str) -> Self {
        match value {
            "off" => Self::Off,
            "all" => Self::All,
            _ => Self::Snaps,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Snaps => "snaps",
            Self::All => "all",
        }
    }
}

/// The key a folder's trust is kept under: the path with forward slashes, no trailing slash, and
/// lower case where the file system ignores case (Windows, macOS).
pub fn workspace_trust_key(folder: &std::path::Path) -> String {
    let mut key = portable_path_str(&folder.to_string_lossy());
    while key.len() > 1 && key.ends_with('/') && !key.ends_with(":/") {
        key.pop();
    }
    if cfg!(any(windows, target_os = "macos")) {
        key = key.to_lowercase();
    }
    key
}

/// A custom language server added in settings (`HexAddedServer`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddedServer {
    pub language: String,
    pub name: String,
    pub extensions: Vec<String>,
    pub command: String,
    pub arguments: Vec<String>,
}

/// Clamped sampling/tuning parameters for edit predictions and local AI chat.
#[derive(Debug, Clone, PartialEq)]
pub struct PredictionTuning {
    pub temperature: f32,
    pub top_p: f32,
    pub top_k: i32,
    pub context: i32,
    pub repeat_penalty: f32,
    pub thinking: String,
}

impl Default for PredictionTuning {
    fn default() -> Self {
        Self {
            temperature: 0.0,
            top_p: 0.0,
            top_k: 0,
            context: 0,
            repeat_penalty: 0.0,
            thinking: THINK_MODEL.to_string(),
        }
    }
}

impl PredictionTuning {
    pub fn clamped(&self) -> Self {
        let thinking = if THINKINGS.contains(&self.thinking.as_str()) {
            self.thinking.clone()
        } else {
            THINK_MODEL.to_string()
        };
        Self {
            temperature: if self.temperature.is_finite() {
                self.temperature.clamp(0.0, 2.0)
            } else {
                0.0
            },
            top_p: if self.top_p.is_finite() {
                self.top_p.clamp(0.0, 1.0)
            } else {
                0.0
            },
            top_k: self.top_k.clamp(0, 200),
            context: self.context.clamp(0, 262_144),
            repeat_penalty: if self.repeat_penalty.is_finite() {
                self.repeat_penalty.clamp(0.0, 2.0)
            } else {
                0.0
            },
            thinking,
        }
    }
}

/// Errors from platform credential protection (never contain secret material).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CredentialError {
    #[error("platform credential store is unavailable; unprotected API key was not written")]
    Unavailable,
    #[error("protected credential record could not be read")]
    Unreadable,
    #[error("credential store rejected protection request: {0}")]
    Rejected(&'static str),
}

/// Platform credential store adapter (DPAPI / Keychain / Secret Service).
/// Implementations must never log or include secret material in error strings.
pub trait CredentialStore {
    fn is_available(&self) -> bool;
    fn is_protected(&self, stored: &str) -> bool {
        stored.starts_with(PROTECTED_PREFIX)
    }
    fn wrap(&self, plaintext: &str) -> Result<String, CredentialError>;
    fn unwrap(&self, protected: &str) -> Result<String, CredentialError>;
}

/// Default credential store indicating that no platform secret store is wired in.
#[derive(Debug, Clone, Copy, Default)]
pub struct UnavailableCredentialStore;

impl CredentialStore for UnavailableCredentialStore {
    fn is_available(&self) -> bool {
        false
    }

    fn wrap(&self, _plaintext: &str) -> Result<String, CredentialError> {
        Err(CredentialError::Unavailable)
    }

    fn unwrap(&self, _protected: &str) -> Result<String, CredentialError> {
        Err(CredentialError::Unavailable)
    }
}

/// Safe user-visible status of a stored API key (never exposes key text).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SecretStatus {
    #[default]
    Empty,
    /// Stored as an opaque `protected:...` record preserved verbatim on disk.
    Protected,
    /// Held in memory only; cannot be persisted as plaintext without a [`CredentialStore`].
    UnprotectedInMemory,
    /// A protected record exists but could not be unwrapped by the supplied store.
    Unreadable,
}

/// Redacted container for sensitive API keys.
///
/// Guarantees via its `Debug` implementation and persistence helpers that unprotected
/// plaintext secrets are never echoed, logged, or written unencrypted to disk.
#[derive(Clone, Default)]
pub struct ProtectedSecret {
    plaintext: Option<String>,
    protected_record: Option<String>,
    unreadable: bool,
}

impl std::fmt::Debug for ProtectedSecret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.status() {
            SecretStatus::Empty => f.write_str("<empty>"),
            SecretStatus::Protected => f.write_str("<protected>"),
            SecretStatus::UnprotectedInMemory => f.write_str("<unprotected-in-memory>"),
            SecretStatus::Unreadable => f.write_str("<unreadable>"),
        }
    }
}

impl ProtectedSecret {
    pub const fn empty() -> Self {
        Self {
            plaintext: None,
            protected_record: None,
            unreadable: false,
        }
    }

    pub fn status(&self) -> SecretStatus {
        if self.unreadable {
            SecretStatus::Unreadable
        } else if self.protected_record.is_some() {
            SecretStatus::Protected
        } else if self.plaintext.as_deref().is_some_and(|s| !s.is_empty()) {
            SecretStatus::UnprotectedInMemory
        } else {
            SecretStatus::Empty
        }
    }

    pub fn is_set(&self) -> bool {
        self.protected_record.is_some() || self.plaintext.as_deref().is_some_and(|s| !s.is_empty())
    }

    pub fn is_protected(&self) -> bool {
        self.protected_record.is_some()
    }

    pub fn is_unreadable(&self) -> bool {
        self.unreadable
    }

    /// Masked summary safe for UI, MCP, or diagnostics (`"set"` or `""`).
    pub fn masked(&self) -> &'static str {
        if self.is_set() { "set" } else { "" }
    }

    /// Stores a new plaintext value in memory only, clearing any previous protected record.
    pub fn set_plaintext(&mut self, value: &str) {
        let trimmed = value.trim();
        self.protected_record = None;
        self.unreadable = false;
        self.plaintext = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        };
    }

    pub fn clear(&mut self) {
        self.plaintext = None;
        self.protected_record = None;
        self.unreadable = false;
    }

    /// Loads a value read from a settings file.
    /// Protected records (`protected:...`) are retained untouched without unwrapping.
    /// Unprotected text is held in memory only and will never be re-written as plaintext.
    pub fn load_from_file(&mut self, stored: &str) {
        let trimmed = stored.trim();
        if trimmed.is_empty() {
            self.clear();
        } else if trimmed.starts_with(PROTECTED_PREFIX) {
            self.plaintext = None;
            self.unreadable = false;
            self.protected_record = Some(trimmed.to_string());
        } else {
            self.set_plaintext(trimmed);
        }
    }

    /// Returns the opaque string safe to write to disk:
    /// - `Ok(None)` when empty (omit the key).
    /// - `Ok(Some(protected))` preserving an existing `protected:...` record verbatim.
    /// - Calls `store.wrap` for in-memory plaintext; refuses plaintext writes with `Err(Unavailable)`.
    pub fn to_disk_record(
        &self,
        store: &dyn CredentialStore,
    ) -> Result<Option<String>, CredentialError> {
        if let Some(record) = &self.protected_record {
            return Ok(Some(record.clone()));
        }
        let Some(plain) = self.plaintext.as_deref().filter(|s| !s.is_empty()) else {
            return Ok(None);
        };
        if !store.is_available() {
            return Err(CredentialError::Unavailable);
        }
        let wrapped = store.wrap(plain)?;
        if !store.is_protected(&wrapped) {
            return Err(CredentialError::Rejected(
                "wrapped record missing protected prefix",
            ));
        }
        Ok(Some(wrapped))
    }

    /// Returns the existing raw protected record if present (for untouched preservation).
    pub fn protected_record(&self) -> Option<&str> {
        self.protected_record.as_deref()
    }

    /// Resolves the plaintext secret only when explicitly requested with a [`CredentialStore`].
    pub fn resolve(&self, store: &dyn CredentialStore) -> Result<Option<String>, CredentialError> {
        if let Some(plain) = &self.plaintext {
            return Ok(Some(plain.clone()));
        }
        if let Some(record) = &self.protected_record {
            if !store.is_available() {
                return Err(CredentialError::Unavailable);
            }
            return store.unwrap(record).map(Some);
        }
        Ok(None)
    }

    /// Marks the protected record as unreadable (without discarding the untouched record).
    pub fn mark_unreadable(&mut self, unreadable: bool) {
        self.unreadable = unreadable;
    }

    /// Checks equality by protection status and opaque record (never logs contents).
    pub fn same_stored(&self, other: &Self) -> bool {
        self.protected_record == other.protected_record
            && self.plaintext == other.plaintext
            && self.unreadable == other.unreadable
    }
}

/// A saved look preset entry (`(name, values)`).
#[derive(Debug, Clone, PartialEq)]
pub struct SavedPreset {
    pub name: String,
    pub values: BTreeMap<String, Value>,
}

/// Queued workspace settings write waiting for retry after an I/O failure.
#[derive(Debug, Clone)]
pub(crate) struct PendingWorkspaceWrite {
    pub path: std::path::PathBuf,
    pub editor_values: Vec<(String, Value)>,
    /// What this Hex had in common with the file, so that nothing somebody wrote in it meanwhile is lost.
    pub then: Vec<(String, Value)>,
}

// ---- Main HexSettings struct --------------------------------------------------------------------

/// Complete Hex editor settings with side-effect-free defaults matching C# `HexSettings`.
///
/// Constructing `HexSettings::default()` performs zero disk I/O, reads no environment variables,
/// and never touches real user configuration folders. Use explicit load/save methods in
/// `crate::settings::persistence` and `crate::settings::workspace` with caller-supplied paths
/// and [`horizon_ui::settings::SettingsStorage`].
#[derive(Debug, Clone)]
pub struct HexSettings {
    // ---- Appearance ----
    pub theme: String,
    pub theme_mode: String,
    pub material: String,
    pub aero_color: String,
    pub aero_intensity: f32,
    pub aero_transparency: bool,
    pub motion: String,
    pub decorative_effects: bool,
    pub effect_typing_sparks: bool,
    pub hdr: String,
    pub hdr_simulate: bool,
    pub reduce_on_battery: bool,
    pub preset: String,
    pub presets: Vec<SavedPreset>,
    pub animation_speed: f32,
    pub(crate) appearance_version: Option<i32>,
    pub(crate) legacy_theme_variant: Option<String>,

    // ---- Panel sizes and layout ----
    pub left_width: f32,
    pub right_width: f32,
    pub noon_fleet_width: f32,
    pub noon_context_width: f32,
    pub layers_height: f32,
    pub panel_height: f32,
    pub side_bar_hidden: bool,
    pub panel_hidden: bool,
    pub properties_hidden: bool,
    pub panel_collapsed: bool,
    pub snap: f32,

    // ---- Scale & scrolling ----
    pub interface_size: f32,
    pub code_zoom: f32,
    pub scroll_speed: f32,
    pub middle_scroll_speed: f32,
    pub canvas_handles: bool,

    // ---- Startup & window ----
    pub reopen_last: bool,
    pub whats_changed_on_update: bool,
    pub persistent_process: bool,
    pub persistent_at_login: bool,
    pub macos_native_menu: bool,

    // ---- Backdrop ----
    pub backdrop_on: bool,
    pub backdrop_wrap: bool,
    pub backdrop_terminal: bool,
    pub backdrop_image: String,
    pub backdrop_scale: f32,
    pub backdrop_across: f32,
    pub backdrop_up: f32,
    pub backdrop_stretch: f32,
    pub backdrop_opacity: f32,
    pub terminal_backdrop_scale: f32,
    pub terminal_backdrop_across: f32,
    pub terminal_backdrop_up: f32,
    pub terminal_backdrop_stretch: f32,
    pub backdrop_wrap_margin: f32,
    pub wrap_flow: f32,

    // ---- Rendering & native ----
    pub render_scale: String,
    pub render_scale_percent: f32,
    pub render_upscaler: String,
    pub render_sharpness: f32,
    pub render_composition: String,
    pub text_smoothing: String,
    pub hdr_headroom_cap: f32,
    pub haptics: String,
    pub frame_rate: String,
    pub notify_task_finished: bool,
    pub notify_agent_finished: bool,
    pub agents_reveal_terminal: bool,
    pub link_pair_biometrics: bool,
    pub macos_system_momentum: bool,
    pub spelling_system: bool,
    pub taskbar_progress: bool,

    // ---- Effects & glass ----
    pub effect_sparks: bool,
    pub effect_caret_glow: bool,
    pub effect_spotlight: bool,
    pub effect_ripples: bool,
    pub effect_trail: bool,
    pub glass_blur: f32,
    pub glass_clarity: f32,
    pub glass_bend: f32,
    pub caret_glide: f32,
    pub low_latency: bool,

    // ---- Editor & text ----
    pub tab_size: i32,
    pub insert_spaces: bool,
    pub detect_indentation: bool,
    pub line_numbers: bool,
    pub indent_guides: bool,
    /// The names of an opening and a closing tag change together.
    pub linked_editing: bool,
    /// Enter begins the next item of a list in Markdown and goes on with a comment.
    pub continue_lines: bool,
    /// Characters that nobody sees or that look like another one are marked.
    pub unicode_highlight: bool,
    pub use_editorconfig: bool,
    pub rulers: Vec<i32>,
    pub render_whitespace: String,
    pub cursor_style: String,
    pub caret_fast_after: f32,
    pub caret_fast_rate: f32,
    pub sticky_scroll: bool,
    pub breadcrumbs: bool,
    /// A click in the file tree or on a search result reuses one tab.
    pub preview_tabs: bool,
    pub column_selection: bool,
    pub problems_in_lines: bool,
    pub diff_unified: bool,
    pub diff_ignore_whitespace: bool,
    pub diff_hide_unchanged: bool,
    pub fix_all_on_save: bool,
    pub organize_imports_on_save: bool,
    pub format_on_save: bool,
    pub format_on_type: bool,
    pub trim_whitespace: bool,
    pub final_newline: bool,
    pub auto_save: bool,
    pub auto_save_delay: f32,
    /// Going to another tab, another part of the window or another program saves what was written.
    pub auto_save_on_focus_change: bool,
    pub wrap_code: bool,
    pub minimap: bool,
    pub spell_check: bool,
    pub spell_check_language: String,
    pub inlay_hints: bool,
    pub code_lens_references: bool,
    pub mark_symbol: bool,
    pub scroll_past_end: bool,
    pub word_suggestions: bool,
    pub semantic_highlighting: bool,
    pub code_font: String,
    pub csharp_colors: String,

    // ---- Keyboard & onboarding ----
    pub visual_studio_keys: bool,
    pub visual_studio_keys_chosen: bool,
    pub welcome_done: String,
    pub welcome_checklist_hidden: bool,
    /// Shows every tool at once, instead of each on its first use.
    pub show_all_tools: bool,
    pub agents_list_folds: String,

    // ---- Agents, MCP & Link ----
    pub mcp_server: bool,
    pub no_ai: bool,
    pub agents_resume_after_limit: bool,
    pub agents_auto_settle_seconds: i32,
    pub agent_data_folder: String,
    pub mcp_hint_quiet: bool,
    pub link: bool,
    pub link_port: i32,
    pub link_name: String,
    pub link_colour: String,
    pub link_discoverable: bool,
    pub link_allow_public: bool,
    pub link_map_public_port: bool,
    pub link_talk_open_on_message: bool,
    pub link_invite_rights: String,
    pub link_system_file_folders: Vec<String>,

    // ---- Git ----
    pub git_enabled: bool,
    pub git_blame: bool,
    pub git_autofetch: bool,
    pub git_autofetch_interval: f32,
    pub git_pull_mode: String,
    pub git_account: String,
    pub git_confirm_sync: bool,
    pub git_smart_commit: String,
    pub git_subject_length: i32,
    pub git_line_length: i32,

    // ---- Run & Debug ----
    pub run_to_terminal: bool,
    pub debugger_path: String,
    pub debug_just_my_code: bool,
    pub debug_open_panel: bool,
    pub debug_toolbar_floats: bool,
    // ---- HIDL ----
    pub hidl_fix_on_save: bool,
    pub hidl_live_values: bool,
    pub exception_breakpoints: BTreeMap<String, bool>,
    /// The folders whose code may run, as [`workspace_trust_key`] writes them. Read from the user's own file only, never
    /// from a folder's `.hex/settings.hor`. Fed to `Tools::policy` and written back when a grant or a revoke changes it.
    pub trusted_folders: BTreeSet<String>,

    // ---- Languages & Files ----
    pub server_paths: BTreeMap<String, String>,
    pub server_settings: BTreeMap<String, serde_json::Map<String, serde_json::Value>>,
    pub csharp_analyzers_moved: bool,
    pub file_associations: BTreeMap<String, String>,
    pub files_exclude: Vec<String>,
    pub search_exclude: Vec<String>,
    pub search_use_ignore_files: bool,
    pub explorer_auto_reveal: bool,
    pub added_servers: Vec<AddedServer>,
    pub server_updates: bool,
    pub servers_checked: String,
    pub server_latest: BTreeMap<String, String>,
    pub server_skipped: BTreeMap<String, String>,
    /// File-id -> language-id overrides (workspace scope only, never saved to user file).
    pub language_overrides: BTreeMap<String, String>,
    pub language_overrides_changed: u64,

    // ---- Edit predictions ----
    pub edit_predictions: bool,
    pub edit_predictions_invocation: String,
    pub edit_predictions_mode: String,
    pub edit_predictions_provider: String,
    pub edit_predictions_api_url: String,
    pub(crate) edit_predictions_api_key: ProtectedSecret,
    pub edit_predictions_model: String,
    pub edit_predictions_prompt_format: String,
    pub edit_predictions_kind: String,
    pub edit_predictions_max_tokens: i32,
    pub edit_predictions_debounce: i32,
    pub edit_predictions_disabled_languages: Vec<String>,
    pub edit_predictions_exclude: Vec<String>,
    pub edit_predictions_workspace: bool,
    pub edit_predictions_share: bool,
    pub edit_predictions_terminal: bool,
    pub edit_predictions_renames: bool,
    pub edit_predictions_far: bool,
    pub edit_predictions_system_prompt: String,
    pub edit_predictions_temperature: f32,
    pub edit_predictions_top_p: f32,
    pub edit_predictions_top_k: i32,
    pub edit_predictions_context: i32,
    pub edit_predictions_repeat_penalty: f32,
    pub edit_predictions_thinking: String,
    pub edit_predictions_link_chat: bool,
    pub edit_predictions_notice_done: bool,

    // ---- llama.cpp ----
    pub llamacpp_folder: String,
    pub llamacpp_models: String,
    pub llamacpp_server: String,
    pub llamacpp_model: String,
    pub llamacpp_alias: String,
    pub llamacpp_port: i32,
    pub llamacpp_context: i32,
    pub llamacpp_offload: String,
    pub llamacpp_extra_args: String,
    pub llamacpp_autostart: bool,

    // ---- Local AI ----
    pub local_ai_predict_model: String,
    pub local_ai_chat_model: String,
    pub local_ai_engine: String,
    pub local_ai_model_folders: String,
    pub local_ai_favourites: String,
    pub local_ai_presets: String,
    pub local_ai_ui_mode: String,
    pub local_ai_setup: String,

    // ---- AI Edit ----
    pub ai_edit_model: String,
    pub ai_edit_thinking: bool,
    pub ai_edit_max_tokens: i32,

    // ---- Discord ----
    pub discord_presence: bool,
    pub discord_show_file: bool,
    pub discord_show_workspace: bool,
    pub discord_show_language_icon: bool,
    pub discord_idle_minutes: i32,
    pub discord_hide_globs: Vec<String>,

    // ---- Extensions & workspace tracking ----
    pub last_workspace: String,
    pub disabled_extensions: HashSet<String>,
    pub extension_catalog: String,
    pub extension_sources: Vec<String>,
    pub extension_updates: bool,
    pub extensions_checked: String,
    pub catalog_extensions: HashSet<String>,
    pub extension_settings: BTreeMap<String, BTreeMap<String, Value>>,
    /// The settings the enabled extensions declare, for the Settings window to show as rows
    /// (never saved; the host sets it from the extension host).
    pub extension_schema: Vec<super::extensions::ExtensionSettingsGroup>,

    // ---- Terminal (Horizon's own store, the `terminal` section of settings.hor) ----
    pub terminal: TerminalSettings,
    /// The `terminal` section as the file had it (every key, so unknown ones survive a save).
    pub(crate) terminal_file: Vec<(String, Value)>,

    // ---- Optional module flags ----
    pub(crate) module_flags: HashMap<String, bool>,

    // ---- Scope bookkeeping ----
    pub(crate) user_values: BTreeMap<String, Value>,
    pub(crate) workspace_values: BTreeMap<String, Value>,
    pub(crate) workspace_path: Option<std::path::PathBuf>,
    pub(crate) synced: LastSynced<Vec<(&'static str, Entries<Value>)>>,
    pub(crate) workspace_synced: LastSynced<Entries<Value>>,
    pub(crate) file_path: Option<std::path::PathBuf>,
    pub(crate) load_error: Option<String>,
    pub(crate) pending_workspace_writes: Vec<PendingWorkspaceWrite>,
    pub(crate) workspace_retry_at_ms: u64,
    pub(crate) workspace_retry_failures: u32,
}

impl Default for HexSettings {
    fn default() -> Self {
        Self {
            theme: USUAL_THEME.to_string(),
            theme_mode: "dark".to_string(),
            material: "solid".to_string(),
            aero_color: AERO_DEFAULT_COLOR.to_string(),
            aero_intensity: AERO_DEFAULT_INTENSITY as f32,
            aero_transparency: true,
            motion: "system".to_string(),
            decorative_effects: false,
            effect_typing_sparks: false,
            hdr: "auto".to_string(),
            hdr_simulate: false,
            reduce_on_battery: true,
            preset: USUAL_LOOK.to_string(),
            presets: Vec::new(),
            animation_speed: 1.0,
            appearance_version: None,
            legacy_theme_variant: None,

            left_width: 0.0,
            right_width: 0.0,
            noon_fleet_width: 0.0,
            noon_context_width: 0.0,
            layers_height: 0.0,
            panel_height: 0.0,
            side_bar_hidden: false,
            panel_hidden: false,
            properties_hidden: false,
            panel_collapsed: true,
            snap: 0.0,

            interface_size: 1.0,
            code_zoom: 1.0,
            scroll_speed: 1.0,
            middle_scroll_speed: 1.0,
            canvas_handles: true,

            reopen_last: true,
            whats_changed_on_update: true,
            persistent_process: false,
            persistent_at_login: false,
            macos_native_menu: true,

            backdrop_on: false,
            backdrop_wrap: true,
            backdrop_terminal: false,
            backdrop_image: String::new(),
            backdrop_scale: 0.5,
            backdrop_across: 0.0,
            backdrop_up: 0.0,
            backdrop_stretch: 1.0,
            backdrop_opacity: 0.22,
            terminal_backdrop_scale: 0.5,
            terminal_backdrop_across: 0.0,
            terminal_backdrop_up: 0.0,
            terminal_backdrop_stretch: 1.0,
            backdrop_wrap_margin: 8.0,
            wrap_flow: DEFAULT_WRAP_FLOW,

            render_scale: "auto".to_string(),
            render_scale_percent: 75.0,
            render_upscaler: "cas".to_string(),
            render_sharpness: 0.0,
            render_composition: "native_ui".to_string(),
            text_smoothing: "auto".to_string(),
            hdr_headroom_cap: 2.5,
            haptics: "snaps".to_string(),
            frame_rate: "display".to_string(),
            notify_task_finished: true,
            notify_agent_finished: true,
            agents_reveal_terminal: false,
            link_pair_biometrics: true,
            macos_system_momentum: true,
            spelling_system: true,
            taskbar_progress: true,

            effect_sparks: false,
            effect_caret_glow: false,
            effect_spotlight: false,
            effect_ripples: false,
            effect_trail: false,
            glass_blur: GLASS_CLEAR_BLUR,
            glass_clarity: GLASS_CLEAR_CLARITY,
            glass_bend: GLASS_CLEAR_BEND,
            caret_glide: DEFAULT_CARET_GLIDE,
            low_latency: false,

            tab_size: 4,
            insert_spaces: true,
            detect_indentation: true,
            line_numbers: true,
            indent_guides: true,
            linked_editing: true,
            continue_lines: true,
            unicode_highlight: true,
            use_editorconfig: true,
            rulers: Vec::new(),
            render_whitespace: "selection".to_string(),
            cursor_style: "line".to_string(),
            caret_fast_after: 1.0,
            caret_fast_rate: 80.0,
            sticky_scroll: true,
            breadcrumbs: true,
            preview_tabs: true,
            column_selection: false,
            problems_in_lines: true,
            diff_unified: false,
            diff_ignore_whitespace: false,
            diff_hide_unchanged: false,
            fix_all_on_save: false,
            organize_imports_on_save: false,
            format_on_save: false,
            format_on_type: true,
            trim_whitespace: true,
            final_newline: false,
            auto_save: false,
            auto_save_delay: 1.0,
            auto_save_on_focus_change: false,
            wrap_code: false,
            minimap: true,
            spell_check: false,
            spell_check_language: String::new(),
            inlay_hints: true,
            code_lens_references: true,
            mark_symbol: true,
            scroll_past_end: true,
            word_suggestions: true,
            semantic_highlighting: true,
            code_font: "hack".to_string(),
            csharp_colors: "resharper".to_string(),

            visual_studio_keys: false,
            visual_studio_keys_chosen: false,
            welcome_done: String::new(),
            welcome_checklist_hidden: true,
            show_all_tools: false,
            agents_list_folds: String::new(),

            mcp_server: true,
            no_ai: false,
            agents_resume_after_limit: true,
            agents_auto_settle_seconds: 30,
            agent_data_folder: String::new(),
            mcp_hint_quiet: false,
            link: false,
            link_port: DEFAULT_LINK_PORT,
            link_name: String::new(),
            link_colour: String::new(),
            link_discoverable: true,
            link_allow_public: false,
            link_map_public_port: false,
            link_talk_open_on_message: true,
            link_invite_rights: "work_together".to_string(),
            link_system_file_folders: Vec::new(),

            git_enabled: true,
            git_blame: false,
            git_autofetch: false,
            git_autofetch_interval: 3.0,
            git_pull_mode: "default".to_string(),
            git_account: String::new(),
            git_confirm_sync: true,
            git_smart_commit: "ask".to_string(),
            git_subject_length: 50,
            git_line_length: 72,

            run_to_terminal: false,
            debugger_path: String::new(),
            debug_just_my_code: true,
            debug_open_panel: true,
            debug_toolbar_floats: false,
            hidl_fix_on_save: true,
            hidl_live_values: true,
            exception_breakpoints: BTreeMap::new(),
            trusted_folders: BTreeSet::new(),

            server_paths: BTreeMap::new(),
            server_settings: BTreeMap::new(),
            csharp_analyzers_moved: false,
            file_associations: BTreeMap::new(),
            files_exclude: USUAL_FILES_EXCLUDE
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
            search_exclude: USUAL_SEARCH_EXCLUDE
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
            search_use_ignore_files: true,
            explorer_auto_reveal: true,
            added_servers: Vec::new(),
            server_updates: true,
            servers_checked: String::new(),
            server_latest: BTreeMap::new(),
            server_skipped: BTreeMap::new(),
            language_overrides: BTreeMap::new(),
            language_overrides_changed: 0,

            edit_predictions: false,
            edit_predictions_invocation: "after_typing".to_string(),
            edit_predictions_mode: "eager".to_string(),
            edit_predictions_provider: "ollama".to_string(),
            edit_predictions_api_url: OLLAMA_URL.to_string(),
            edit_predictions_api_key: ProtectedSecret::empty(),
            edit_predictions_model: String::new(),
            edit_predictions_prompt_format: "infer".to_string(),
            edit_predictions_kind: "auto".to_string(),
            edit_predictions_max_tokens: 256,
            edit_predictions_debounce: 100,
            edit_predictions_disabled_languages: USUAL_EDIT_PREDICTIONS_DISABLED_LANGUAGES
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
            edit_predictions_exclude: USUAL_EDIT_PREDICTIONS_EXCLUDE
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
            edit_predictions_workspace: true,
            edit_predictions_share: false,
            edit_predictions_terminal: false,
            edit_predictions_renames: true,
            edit_predictions_far: true,
            edit_predictions_system_prompt: String::new(),
            edit_predictions_temperature: 0.0,
            edit_predictions_top_p: 0.0,
            edit_predictions_top_k: 0,
            edit_predictions_context: 0,
            edit_predictions_repeat_penalty: 0.0,
            edit_predictions_thinking: THINK_MODEL.to_string(),
            edit_predictions_link_chat: false,
            edit_predictions_notice_done: false,

            llamacpp_folder: String::new(),
            llamacpp_models: String::new(),
            llamacpp_server: String::new(),
            llamacpp_model: String::new(),
            llamacpp_alias: "local".to_string(),
            llamacpp_port: DEFAULT_LLAMACPP_PORT,
            llamacpp_context: DEFAULT_LLAMACPP_CONTEXT,
            llamacpp_offload: LLAMACPP_AUTO_OFFLOAD.to_string(),
            llamacpp_extra_args: String::new(),
            llamacpp_autostart: true,

            local_ai_predict_model: String::new(),
            local_ai_chat_model: String::new(),
            local_ai_engine: LOCAL_AI_LLAMACPP.to_string(),
            local_ai_model_folders: String::new(),
            local_ai_favourites: String::new(),
            local_ai_presets: String::new(),
            local_ai_ui_mode: "auto".to_string(),
            local_ai_setup: String::new(),

            ai_edit_model: String::new(),
            ai_edit_thinking: true,
            ai_edit_max_tokens: USUAL_AI_EDIT_MAX_TOKENS,

            discord_presence: false,
            discord_show_file: true,
            discord_show_workspace: true,
            discord_show_language_icon: true,
            discord_idle_minutes: 10,
            discord_hide_globs: USUAL_DISCORD_HIDE_GLOBS
                .iter()
                .map(|s| (*s).to_string())
                .collect(),

            last_workspace: String::new(),
            disabled_extensions: HashSet::new(),
            extension_catalog: DEFAULT_CATALOG.to_string(),
            extension_sources: Vec::new(),
            extension_updates: true,
            extensions_checked: String::new(),
            catalog_extensions: HashSet::new(),
            extension_settings: BTreeMap::new(),
            extension_schema: Vec::new(),

            terminal: super::terminal::usual_terminal_settings(),
            terminal_file: Vec::new(),

            module_flags: HashMap::new(),

            user_values: BTreeMap::new(),
            workspace_values: BTreeMap::new(),
            workspace_path: None,
            synced: LastSynced::default(),
            workspace_synced: LastSynced::default(),
            file_path: None,
            load_error: None,
            pending_workspace_writes: Vec::new(),
            workspace_retry_at_ms: 0,
            workspace_retry_failures: 0,
        }
    }
}

impl HexSettings {
    /// Creates default settings without touching disk or environment.
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates default settings configured with whether the platform follows system appearance by default.
    pub fn with_system_theme_default(follows_system: bool) -> Self {
        Self {
            theme_mode: if follows_system { "system" } else { "dark" }.to_string(),
            ..Self::default()
        }
    }

    /// Returns a clean clone without pending disk writes.
    pub fn snapshot(&self) -> Self {
        let mut copy = self.clone();
        copy.pending_workspace_writes.clear();
        copy
    }

    pub fn file_path(&self) -> Option<&std::path::Path> {
        self.file_path.as_deref()
    }

    pub fn load_error(&self) -> Option<&str> {
        self.load_error.as_deref()
    }

    pub fn set_aero_color(&mut self, id: &str) {
        if self.aero_color == id {
            return;
        }
        let swatch = aero_swatch_find(id);
        self.aero_color = swatch.id.to_string();
        self.aero_intensity = swatch.intensity as f32;
    }

    /// The skin prefix of [`Self::theme`] (`flat` when no colon is present).
    pub fn editor_skin(&self) -> &str {
        skin_and_family(&self.theme).0
    }

    pub fn set_editor_skin(&mut self, skin: &str) {
        let current = self.editor_theme();
        self.theme = family_of(skin, &current);
    }

    /// The resolved palette variant name used by the skin picker and palette tools.
    pub fn editor_theme(&self) -> String {
        let (skin, family) = skin_and_family(&self.theme);
        if skin == USUAL_SKIN
            && self.theme_mode == "system"
            && let Some(legacy) = &self.legacy_theme_variant
            && family_of(skin, legacy) == family
        {
            return legacy.clone();
        }
        if skin == USUAL_SKIN {
            variant_of(family, self.theme_mode == "light")
                .unwrap_or(family)
                .to_string()
        } else {
            family.to_string()
        }
    }

    pub fn set_editor_theme(&mut self, value: &str) {
        if value == self.editor_theme() {
            return;
        }
        let skin = self.editor_skin().to_string();
        // Solstice with another accent is no light or dark side of it, so the mode alone would never lead there.
        let is_accent = matches!(value, "solstice_dusk" | "solstice_noon" | "solstice_day_dusk" | "solstice_day_noon");
        self.theme = if is_accent && skin == USUAL_SKIN { value.to_owned() } else { family_of(&skin, value) };
        self.legacy_theme_variant = Some(value.to_string());
        if self.theme_mode != "system" {
            self.theme_mode = mode_of(&skin, value).to_string();
        }
    }

    pub fn ui_animation(&self) -> f32 {
        if self.motion == "reduced" {
            0.0
        } else {
            self.animation_speed
        }
    }

    pub fn set_ui_animation(&mut self, value: f32) {
        if value == 0.0 {
            self.motion = "reduced".to_string();
            self.animation_speed = 1.0;
        } else {
            self.motion = "system".to_string();
            self.animation_speed = value.clamp(0.25, 3.0);
        }
    }

    pub fn haptic_policy(&self) -> HapticPolicy {
        HapticPolicy::from_setting(&self.haptics)
    }

    pub fn prediction_shortcut_only(&self) -> bool {
        self.edit_predictions_invocation == "shortcut"
    }

    pub fn prediction_subtle(&self) -> bool {
        self.edit_predictions_mode == "subtle"
    }

    pub fn prediction_tuning(&self) -> PredictionTuning {
        PredictionTuning {
            temperature: self.edit_predictions_temperature,
            top_p: self.edit_predictions_top_p,
            top_k: self.edit_predictions_top_k,
            context: self.edit_predictions_context,
            repeat_penalty: self.edit_predictions_repeat_penalty,
            thinking: self.edit_predictions_thinking.clone(),
        }
        .clamped()
    }

    /// Returns whether the configured code model uses chat prompting rather than zeta2 FIM.
    pub fn code_model_chats(&self) -> bool {
        let mut format = self
            .edit_predictions_prompt_format
            .trim()
            .to_ascii_lowercase();
        if format.is_empty() || format == "infer" {
            let source = if self.edit_predictions_provider == LLAMACPP {
                std::path::Path::new(&self.llamacpp_model)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
            } else {
                self.edit_predictions_model.as_str()
            };
            let normalized: String = source
                .to_ascii_lowercase()
                .chars()
                .filter(|c| !matches!(c, '-' | '_' | '.'))
                .collect();
            format = if normalized.contains("zeta2") {
                "zeta2".to_string()
            } else {
                "other".to_string()
            };
        }
        !matches!(format.as_str(), "zeta2" | "zeta21")
    }

    /// Returns the effective Local AI UI mode (`"simple"` or `"advanced"`).
    pub fn local_ai_ui_mode_in_force(&self) -> &'static str {
        match self.local_ai_ui_mode.as_str() {
            "simple" => "simple",
            "advanced" => "advanced",
            _ if self.local_ai_predict_model.is_empty()
                && self.local_ai_chat_model.is_empty()
                && self.local_ai_setup.is_empty() =>
            {
                "simple"
            }
            _ => {
                let customized = (!self.local_ai_presets.is_empty()
                    && self.local_ai_setup.is_empty())
                    || self.llamacpp_port != DEFAULT_LLAMACPP_PORT
                    || self.llamacpp_context != DEFAULT_LLAMACPP_CONTEXT
                    || self.llamacpp_offload != LLAMACPP_AUTO_OFFLOAD
                    || !self.llamacpp_extra_args.is_empty()
                    || !self.llamacpp_folder.is_empty()
                    || !self.llamacpp_models.is_empty()
                    || !self.local_ai_model_folders.is_empty()
                    || self.llamacpp_alias != "local";
                if customized { "advanced" } else { "simple" }
            }
        }
    }

    /// Returns effective edit-prediction exclude globs: user patterns plus any workspace additions.
    /// A workspace can add patterns, never remove user patterns.
    pub fn edit_predictions_exclude_in_force(&self) -> Vec<String> {
        if !self.is_overridden(EDIT_PREDICTIONS_EXCLUDE) {
            return self.edit_predictions_exclude.clone();
        }
        let Some(Value::Array(user_items)) = self.user_values.get(EDIT_PREDICTIONS_EXCLUDE) else {
            return self.edit_predictions_exclude.clone();
        };
        let mut combined = clean_patterns(user_items);
        for pattern in &self.edit_predictions_exclude {
            if !combined.iter().any(|existing| existing == pattern) {
                combined.push(pattern.clone());
            }
        }
        combined
    }

    /// Returns every extension source in order: primary catalog first, then additional sources, deduplicated.
    pub fn all_extension_sources(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        let all = std::iter::once(&self.extension_catalog).chain(self.extension_sources.iter());
        for source in all {
            if source.is_empty() {
                continue;
            }
            let key = source.to_ascii_lowercase();
            if seen.insert(key) {
                out.push(source.clone());
            }
        }
        out
    }

    /// Returns whether an optional built-in module is enabled by configuration.
    pub fn module_enabled(&self, id: &str) -> bool {
        let key = id.to_ascii_lowercase();
        if let Some(&enabled) = self.module_flags.get(&key) {
            return enabled;
        }
        BUILT_IN_MODULES
            .iter()
            .find(|(module_id, _, _)| module_id.eq_ignore_ascii_case(id))
            .map(|(_, _, default_enabled)| *default_enabled)
            .unwrap_or(false)
    }

    /// Sets a user-only optional module preference.
    pub fn set_module_enabled(&mut self, id: &str, enabled: bool) {
        let key = id.to_ascii_lowercase();
        let default_enabled = BUILT_IN_MODULES
            .iter()
            .find(|(module_id, _, _)| module_id.eq_ignore_ascii_case(id))
            .map(|(_, _, d)| *d)
            .unwrap_or(false);
        if enabled == default_enabled {
            self.module_flags.remove(&key);
        } else {
            self.module_flags.insert(key, enabled);
        }
    }

    /// Returns whether a setting key holds a secret value that must be masked.
    pub fn is_secret(key: &str) -> bool {
        key == PREDICTION_API_KEY
    }

    /// Masks a secret setting value to `"set"` or `""`.
    pub fn masked_value(key: &str, value: Option<Value>) -> Option<Value> {
        if !Self::is_secret(key) {
            return value;
        }
        let is_set = matches!(value, Some(Value::String(ref s)) if !s.is_empty());
        Some(Value::String(if is_set { "set" } else { "" }.to_string()))
    }

    /// Whether a setting may only be changed by the user directly, never by an agent tool.
    pub fn agents_cannot_set(key: &str) -> bool {
        key == AGENT_DATA_FOLDER || key == DISCORD_PRESENCE
    }

    /// Whether a folder's `.hex/settings.hor` may set a Discord key (privacy downgrade only: `false`).
    pub fn discord_folder_may_set(key: &str, value: &Value) -> bool {
        DISCORD_FOLDER_KEYS.contains(&key) && matches!(value, Value::Bool(false))
    }

    /// Migrates `llamacpp_model` into `local_ai_predict_model` when unset.
    pub fn migrate_local_ai(&mut self) {
        if self.local_ai_predict_model.is_empty()
            && self.edit_predictions_provider == LLAMACPP
            && !self.llamacpp_model.is_empty()
        {
            self.local_ai_predict_model = self.llamacpp_model.replace('\\', "/");
        }
    }

    // ---- Protected API key accessors (never echo or write plaintext) ----

    pub fn edit_predictions_api_key_status(&self) -> SecretStatus {
        self.edit_predictions_api_key.status()
    }

    pub fn has_edit_predictions_api_key(&self) -> bool {
        self.edit_predictions_api_key.is_set()
    }

    pub fn edit_predictions_api_key_is_protected(&self) -> bool {
        self.edit_predictions_api_key.is_protected()
    }

    pub fn edit_predictions_api_key_unreadable(&self) -> bool {
        self.edit_predictions_api_key.is_unreadable()
    }

    pub fn edit_predictions_api_key_masked(&self) -> &'static str {
        self.edit_predictions_api_key.masked()
    }

    /// Sets a new plaintext API key in memory only; saving requires a [`CredentialStore`].
    pub fn set_edit_predictions_api_key(&mut self, plaintext: &str) {
        self.edit_predictions_api_key.set_plaintext(plaintext);
    }

    /// Clears both in-memory plaintext and any stored protected record.
    pub fn clear_edit_predictions_api_key(&mut self) {
        self.edit_predictions_api_key.clear();
    }

    /// Loads a stored settings-file value: `protected:...` records stay untouched;
    /// unprotected values stay in memory only and are never re-written as plaintext.
    pub fn load_stored_api_key(&mut self, stored: &str) {
        self.edit_predictions_api_key.load_from_file(stored);
    }

    /// Resolves the API key using an explicit platform [`CredentialStore`].
    pub fn resolve_edit_predictions_api_key(
        &self,
        store: &dyn CredentialStore,
    ) -> Result<Option<String>, CredentialError> {
        self.edit_predictions_api_key.resolve(store)
    }

    /// The key that requests for predictions and edits carry: the one of the environment, or the one that was typed or
    /// written into the settings.
    pub fn prediction_key(&self) -> Option<String> {
        let key = std::env::var(PREDICTION_KEY_ENV).ok();
        let typed = || self.resolve_edit_predictions_api_key(&UnavailableCredentialStore).ok().flatten();
        key.filter(|key| !key.is_empty()).or_else(typed).filter(|key| !key.is_empty())
    }

    /// Returns the opaque string safe for persistence (or `Err(Unavailable)` for unprotected keys).
    pub fn api_key_for_disk(
        &self,
        store: &dyn CredentialStore,
    ) -> Result<Option<String>, CredentialError> {
        self.edit_predictions_api_key.to_disk_record(store)
    }

    /// Raw protected record (`protected:...`), if present, for untouched preservation.
    pub fn protected_api_key_record(&self) -> Option<&str> {
        self.edit_predictions_api_key.protected_record()
    }

    /// Secret snapshot handle used by revert/cancel tracking without exposing key text.
    pub(crate) fn secret_same_as(&self, other: &HexSettings) -> bool {
        self.edit_predictions_api_key
            .same_stored(&other.edit_predictions_api_key)
    }
}

// ---- Pure helper functions ----------------------------------------------------------------------

/// Splits a combined theme identifier (`"skin:family"` or `"family"`) into `(skin, family)`.
pub fn skin_and_family(theme: &str) -> (&str, &str) {
    match theme.find(':') {
        None => (USUAL_SKIN, theme),
        Some(colon) => (&theme[..colon], &theme[colon + 1..]),
    }
}

/// Maps a `(skin, theme)` pair to the canonical appearance v2 theme family identifier.
pub fn family_of(skin: &str, theme: &str) -> String {
    if skin != USUAL_SKIN {
        return format!("{skin}:{theme}");
    }
    match theme {
        "solstice_day" | "solstice_dusk" | "solstice_noon" | "solstice_day_dusk"
        | "solstice_day_noon" => "solstice".to_string(),
        "acrylic" | "acrylic_light" => "fluent".to_string(),
        "dark" | "light" => "classic".to_string(),
        other => other.to_string(),
    }
}

/// Determines `"light"` or `"dark"` mode for a `(skin, theme)` pair.
pub fn mode_of(skin: &str, theme: &str) -> &'static str {
    if skin == USUAL_SKIN
        && matches!(
            theme,
            "light"
                | "solstice_day"
                | "solstice_day_dusk"
                | "solstice_day_noon"
                | "acrylic_light"
                | AERO_THEME
        )
    {
        "light"
    } else {
        "dark"
    }
}

/// Returns the light/dark variant name for a multi-mode family, or `None` for single-mode families.
pub fn variant_of(family: &str, light: bool) -> Option<&'static str> {
    match (family, light) {
        ("solstice", false) => Some("solstice"),
        ("solstice", true) => Some("solstice_day"),
        ("fluent", false) => Some("acrylic"),
        ("fluent", true) => Some("acrylic_light"),
        ("classic", false) => Some("dark"),
        ("classic", true) => Some("light"),
        _ => None,
    }
}

/// Maps an editor `(skin, variant)` pair to its matching terminal theme name.
pub fn matching_terminal_theme<'a>(skin: &str, variant: &'a str) -> &'a str {
    if skin != USUAL_SKIN {
        return USUAL_TERMINAL_THEME;
    }
    match variant {
        "solstice" => "solstice_dusk",
        "solstice_day" => "solstice_day_dusk",
        "" => USUAL_TERMINAL_THEME,
        other => other,
    }
}

/// Clamps scroll speed to `[0.25, 5.0]`, falling back to `1.0` for non-finite values.
pub fn scroll_speed_of(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.25, 5.0)
    } else {
        1.0
    }
}

/// Parses ruler column specifications (`"80, 120"`) keeping unique integers in `1..=500`.
pub fn parse_rulers(text: &str) -> Vec<i32> {
    let mut columns = Vec::new();
    for part in text.split([',', ' ', ';']).filter(|p| !p.is_empty()) {
        if let Ok(column) = part.parse::<i32>()
            && (1..=500).contains(&column)
            && !columns.contains(&column)
        {
            columns.push(column);
        }
    }
    columns
}

/// Formats ruler columns as `"80, 120"`.
pub fn rulers_text(columns: &[i32]) -> String {
    columns
        .iter()
        .map(|c| c.to_string())
        .collect::<Vec<_>>()
        .join(", ")
}

/// Trims, drops non-string/empty entries, and deduplicates glob patterns preserving order.
pub fn clean_patterns(items: &[Value]) -> Vec<String> {
    let mut out = Vec::new();
    for item in items {
        if let Value::String(text) = item {
            let trimmed = text.trim();
            if !trimmed.is_empty() && !out.iter().any(|existing: &String| existing == trimmed) {
                out.push(trimmed.to_string());
            }
        }
    }
    out
}

/// Whether `theme_mode` must be pinned to off for an existing install when the platform follows system theme by default.
pub fn theme_follow_needs_pin(follows: bool, file_exists: bool, decided: bool) -> bool {
    follows && file_exists && !decided
}

/// Normalizes backslashes to forward slashes for portable path storage inside `.hor` files.
pub fn portable_path_str(path: &str) -> String {
    path.replace('\\', "/")
}

// ---- Appearance v2 migration (`AppearanceMigration.cs`) -----------------------------------------

pub mod appearance_migration {
    use super::*;

    /// Returns the new key name(s) that a legacy appearance key maps to, if renamed.
    pub fn renamed_to(key: &str) -> Option<&'static str> {
        Some(match key {
            "editor_skin" | "editor_theme" => "theme",
            "theme_follow_system" => "theme_mode",
            "effect_glass" => "material",
            "effect_motion" => "caret_glide",
            "effects" => "decorative_effects and effect_typing_sparks",
            "hdr_mode" => "hdr and hdr_simulate",
            "hdr_battery_sdr" => "reduce_on_battery",
            "look" => "preset",
            "looks" => "presets",
            _ => return None,
        })
    }

    pub fn has_legacy_values(editor: &BTreeMap<String, Value>) -> bool {
        editor.keys().any(|k| renamed_to(k).is_some())
            || matches!(editor.get("ui_animation"), Some(Value::Number(n)) if *n == 0.0)
    }

    pub fn migrate(
        editor: &mut BTreeMap<String, Value>,
        terminal: &mut BTreeMap<String, Value>,
        follows_by_default: bool,
        pin_follow_system: bool,
    ) -> bool {
        if matches!(
            editor.get(APPEARANCE_VERSION_KEY),
            Some(Value::Number(v)) if *v >= f64::from(APPEARANCE_VERSION)
        ) {
            return false;
        }
        let terminal_theme = match terminal.get("theme") {
            Some(Value::String(s)) => Some(s.clone()),
            _ => None,
        };
        if !pin_follow_system && !has_legacy_values(editor) {
            return false;
        }
        let skin = get_str(editor, "editor_skin", USUAL_SKIN);
        let variant = get_str(editor, "editor_theme", USUAL_THEME);
        if pin_follow_system && !editor.contains_key("theme") && !editor.contains_key("theme_mode")
        {
            editor
                .entry("theme_follow_system".to_string())
                .or_insert(Value::Bool(false));
        }
        map_values(editor, USUAL_SKIN, USUAL_THEME, follows_by_default, false);
        if let Some(term) = terminal_theme
            && matches_terminal(&skin, &variant, &term)
        {
            terminal.insert(
                "theme".to_string(),
                Value::String(MATCH_TERMINAL_THEME.to_string()),
            );
        }
        editor.insert(
            APPEARANCE_VERSION_KEY.to_string(),
            Value::Number(f64::from(APPEARANCE_VERSION)),
        );
        true
    }

    /// Maps legacy appearance keys inside a workspace overlay without modifying disk.
    pub fn map_workspace(values: &mut BTreeMap<String, Value>, user: &HexSettings) {
        if matches!(
            values.get(APPEARANCE_VERSION_KEY),
            Some(Value::Number(v)) if *v >= f64::from(APPEARANCE_VERSION)
        ) {
            return;
        }
        map_values(
            values,
            user.editor_skin(),
            &user.editor_theme(),
            user.theme_mode == "system",
            true,
        );
    }

    /// Maps legacy keys inside a saved look preset dictionary.
    pub fn map_preset(values: &mut BTreeMap<String, Value>, follows_system: bool) {
        let skin = get_str(values, "editor_skin", USUAL_SKIN);
        let variant = get_str(values, "editor_theme", USUAL_THEME);
        let has_theme = values.contains_key("editor_skin") || values.contains_key("editor_theme");
        let follows = follows_system
            && has_theme
            && skin == USUAL_SKIN
            && matches!(variant.as_str(), "acrylic" | "acrylic_light");
        map_values(values, &skin, &variant, follows, true);
        if matches!(values.get("ui_animation"), Some(Value::Number(_))) {
            values
                .entry("motion".to_string())
                .or_insert_with(|| Value::String("system".to_string()));
        }
        if has_theme
            && let Some(Value::String(term)) = values.get("terminal_theme").cloned()
            && matches_terminal(&skin, &variant, &term)
        {
            values.insert(
                "terminal_theme".to_string(),
                Value::String(MATCH_TERMINAL_THEME.to_string()),
            );
        }
    }

    fn map_values(
        values: &mut BTreeMap<String, Value>,
        default_skin: &str,
        default_variant: &str,
        follows: bool,
        overlay: bool,
    ) {
        let has_skin = matches!(values.get("editor_skin"), Some(Value::String(_)));
        let has_theme = matches!(values.get("editor_theme"), Some(Value::String(_)));
        let has_follow = matches!(values.get("theme_follow_system"), Some(Value::Bool(_)));
        let skin = get_str(values, "editor_skin", default_skin);
        let variant = get_str(values, "editor_theme", default_variant);

        if has_skin || has_theme {
            values
                .entry("theme".to_string())
                .or_insert_with(|| Value::String(family_of(&skin, &variant)));
        }
        if has_follow || has_theme || !overlay {
            let follow = get_bool(values, "theme_follow_system", follows);
            let mode = if follow {
                "system"
            } else {
                mode_of(&skin, &variant)
            };
            values
                .entry("theme_mode".to_string())
                .or_insert_with(|| Value::String(mode.to_string()));
        }
        if (has_skin || has_theme)
            && skin == USUAL_SKIN
            && matches!(variant.as_str(), "acrylic" | "acrylic_light")
        {
            values
                .entry("material".to_string())
                .or_insert_with(|| Value::String("acrylic".to_string()));
        } else if let Some(Value::Bool(glass)) = values.get("effect_glass") {
            let glass = *glass;
            values.entry("material".to_string()).or_insert_with(|| {
                Value::String(if glass { "glass" } else { "solid" }.to_string())
            });
        }
        if let Some(Value::Number(speed)) = values.get("ui_animation") {
            let speed = *speed;
            if !overlay || speed == 0.0 {
                values.entry("motion".to_string()).or_insert_with(|| {
                    Value::String(if speed == 0.0 { "reduced" } else { "system" }.to_string())
                });
            }
            if speed == 0.0 {
                values.insert("ui_animation".to_string(), Value::Number(1.0));
            }
        }
        let motion_off = matches!(values.get("effect_motion"), Some(Value::Bool(false)));
        if motion_off
            || (!overlay
                && values.contains_key("caret_glide")
                && !get_bool(values, "effect_motion", false))
        {
            values.insert("caret_glide".to_string(), Value::Number(0.0));
        }
        if let Some(Value::String(effects)) = values.get("effects").cloned()
            && matches!(effects.as_str(), "none" | "subtle" | "all")
        {
            let sparks = get_bool(values, "effect_sparks", false);
            values
                .entry("decorative_effects".to_string())
                .or_insert(Value::Bool(effects != "none"));
            values
                .entry("effect_typing_sparks".to_string())
                .or_insert(Value::Bool(effects == "all" && sparks));
        }
        if let Some(Value::String(hdr)) = values.get("hdr_mode").cloned()
            && matches!(hdr.as_str(), "auto" | "off" | "on")
        {
            values.entry("hdr".to_string()).or_insert_with(|| {
                Value::String(if hdr == "off" { "off" } else { "auto" }.to_string())
            });
            values
                .entry("hdr_simulate".to_string())
                .or_insert(Value::Bool(hdr == "on"));
        }
        if let Some(Value::Bool(battery)) = values.get("hdr_battery_sdr") {
            let battery = *battery;
            values
                .entry("reduce_on_battery".to_string())
                .or_insert(Value::Bool(battery));
        }
        if let Some(Value::Object(looks)) = values.get("looks").cloned() {
            let follow = get_bool(values, "theme_follow_system", follows);
            let mut presets = Vec::new();
            for (name, look) in looks {
                let Value::Object(entries) = look else {
                    continue;
                };
                let mut preset: BTreeMap<String, Value> = entries.into_iter().collect();
                map_preset(&mut preset, follow);
                presets.push((name, Value::Object(preset.into_iter().collect())));
            }
            values
                .entry("presets".to_string())
                .or_insert(Value::Object(presets));
        }
        if let Some(Value::String(picked)) = values.get("look").cloned() {
            if picked == "Visual Studio" {
                values
                    .entry("visual_studio_keys".to_string())
                    .or_insert(Value::Bool(true));
            }
            let exists = BUILT_IN_PRESETS
                .iter()
                .any(|p| p.eq_ignore_ascii_case(&picked))
                || matches!(
                    values.get("presets"),
                    Some(Value::Object(presets))
                        if presets.iter().any(|(k, _)| k.eq_ignore_ascii_case(&picked))
                );
            values
                .entry("preset".to_string())
                .or_insert_with(|| Value::String(if exists { picked } else { String::new() }));
        }

        for old in [
            "editor_skin",
            "editor_theme",
            "theme_follow_system",
            "effect_glass",
            "effect_motion",
            "effects",
            "hdr_mode",
            "hdr_battery_sdr",
            "look",
            "looks",
        ] {
            values.remove(old);
        }
    }

    fn matches_terminal(skin: &str, variant: &str, terminal: &str) -> bool {
        terminal == matching_terminal_theme(skin, variant)
            || (skin == USUAL_SKIN && family_of(skin, variant) == family_of(skin, terminal))
    }

    fn get_str(map: &BTreeMap<String, Value>, key: &str, fallback: &str) -> String {
        match map.get(key) {
            Some(Value::String(s)) => s.clone(),
            _ => fallback.to_string(),
        }
    }

    fn get_bool(map: &BTreeMap<String, Value>, key: &str, fallback: bool) -> bool {
        match map.get(key) {
            Some(Value::Bool(b)) => *b,
            _ => fallback,
        }
    }
}
