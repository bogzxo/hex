//! Extension manifest discovery and metadata/settings schema parsing.
//!
//! What an extension of today says is in `project.rs`, this is for the older ones:
//! * `extension.hor` (HIDL extensions — `HexExtension.cs` / `HexExtensionCatalog.cs`)
//! * `module.json` (packaged module manifest — `HexModuleManifest.cs`)

use std::fs;
use std::path::{Component, Path, PathBuf};

use horizon_hidl::{Runtime, Value};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::project::{PROJECT_FILE, read_manifest};

pub const HIDL_MANIFEST_FILE: &str = "extension.hor";
pub const MODULE_MANIFEST_FILE: &str = "module.json";
pub const CURRENT_HOST_ABI: &str = "hex-module-v1";

/// Where an extension was discovered from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExtensionSource {
    /// Bundled with Hex (allowed to declare `native: "..."`).
    BuiltIn,
    /// Installed in a user/workspace extension root supplied by the host.
    User,
}

/// Which manifest format described an extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExtensionManifestFormat {
    /// `project.hor`, with an `extension` in it.
    Project,
    /// `extension.hor`, of the Move editor and the agents.
    Hidl,
    ModuleJson,
}

/// Errors produced during extension discovery, parsing, activation, or command execution.
#[derive(Debug, Error)]
pub enum ExtensionError {
    #[error("extension '{0}' was not found")]
    NotFound(String),
    #[error("extension '{0}' is disabled")]
    Disabled(String),
    #[error("extension '{0}' is not active")]
    NotActive(String),
    #[error("command '{command}' was not registered by extension '{extension}'")]
    CommandNotFound { extension: String, command: String },
    #[error("setting '{key}' has an invalid value for extension '{extension}'")]
    InvalidSettingValue { extension: String, key: String },
    #[error("I/O error on '{path}': {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("invalid manifest in '{path}': {reason}")]
    InvalidManifest { path: PathBuf, reason: String },
    #[error("extension '{extension}' runtime error: {message}")]
    Runtime { extension: String, message: String },
    #[error("extension '{0}' isn't trusted yet")]
    NotTrusted(String),
    #[error("extension '{0}' has changed since it was trusted")]
    Changed(String),
    #[error("extension '{0}' is written for an older version of Hex")]
    TooOld(String),
    #[error("process launching is disabled in this host")]
    ProcessLaunchDisabled,
}

impl ExtensionError {
    /// Whether it doesn't run only because somebody has to say yes first.
    pub fn is_about_trust(&self) -> bool {
        matches!(self, Self::NotTrusted(_) | Self::Changed(_))
    }
}

/// Supported setting control kinds matching `ExtensionSetting` in C#.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExtensionSettingKind {
    Text,
    Path,
    Number,
    Flag,
    Choice,
}

impl ExtensionSettingKind {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "path" => Self::Path,
            "number" => Self::Number,
            "flag" => Self::Flag,
            "choice" => Self::Choice,
            _ => Self::Text,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Path => "path",
            Self::Number => "number",
            Self::Flag => "flag",
            Self::Choice => "choice",
        }
    }
}

/// One setting declared in `extension.settings` (port of C# `ExtensionSetting`).
#[derive(Debug, Clone, PartialEq)]
pub struct ExtensionSetting {
    pub key: String,
    pub title: String,
    pub about: String,
    pub kind: ExtensionSettingKind,
    pub default: Value,
    pub choices: Vec<String>,
    pub labels: Vec<String>,
    pub help: Vec<String>,
    pub least: f64,
    pub most: f64,
    pub step: f64,
    pub slider: bool,
    /// A number without a part behind the dot, an `int` in the script.
    pub is_whole: bool,
}

impl ExtensionSetting {
    pub fn ranged(&self) -> bool {
        self.most > self.least
    }

    /// Validates and clamps a setting value to this declaration (C# `ExtensionSetting.Fitted`).
    pub fn fitted(&self, value: &Value) -> Option<Value> {
        match (self.kind, value) {
            (ExtensionSettingKind::Number, Value::Number(n)) if n.is_finite() => {
                let v = if self.ranged() {
                    n.clamp(self.least, self.most)
                } else {
                    *n
                };
                Some(Value::Number(v))
            }
            (ExtensionSettingKind::Number, _) => None,
            (ExtensionSettingKind::Flag, Value::Bool(b)) => Some(Value::Bool(*b)),
            (ExtensionSettingKind::Flag, _) => None,
            (ExtensionSettingKind::Choice, Value::String(s)) => {
                if self.choices.iter().any(|c| c == s) {
                    Some(Value::String(s.clone()))
                } else {
                    None
                }
            }
            (ExtensionSettingKind::Choice, _) => None,
            (ExtensionSettingKind::Text | ExtensionSettingKind::Path, Value::String(s)) => {
                Some(Value::String(s.clone()))
            }
            _ => None,
        }
    }
}

/// View contribution registered by an extension via `hex.view({ ... })`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionViewContribution {
    pub extension_id: String,
    pub id: String,
    pub title: String,
    pub icon: String,
    pub layout: String,
    pub when: Option<String>,
    pub left: bool,
    pub right: bool,
}

/// Command contribution metadata registered by an extension via `hex.command(...)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionCommandInfo {
    /// Palette dispatch ID (`"ext:<extension_id>:<name>"`), matching `app.rs`.
    pub id: String,
    /// Human-readable command title (matches `name`).
    pub title: String,
    pub extension_id: String,
    pub extension_name: String,
    pub name: String,
    pub shortcut: Option<String>,
}

/// Packaged module kind matching `HexModuleManifest.cs`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ModuleKind {
    Managed,
    Native,
    Process,
}

/// Raw JSON schema for `module.json` (`HexModuleManifest.cs`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModuleManifestData {
    pub id: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub host_abi: String,
    pub kind: ModuleKind,
    #[serde(default)]
    pub entry_assembly: Option<String>,
    #[serde(default)]
    pub entry_type: Option<String>,
    #[serde(default)]
    pub native_library: Option<String>,
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default)]
    pub requires: Vec<String>,
    #[serde(default)]
    pub files: Vec<String>,
}

impl ModuleManifestData {
    pub fn is_host_abi_compatible(&self, expected_abi: &str) -> bool {
        self.host_abi.trim().is_empty() || self.host_abi.eq_ignore_ascii_case(expected_abi)
    }
}

/// Discovered extension manifest metadata (does not execute `on_start`).
#[derive(Debug, Clone, PartialEq)]
pub struct ExtensionManifest {
    pub id: String,
    pub folder: PathBuf,
    pub manifest_path: PathBuf,
    pub format: ExtensionManifestFormat,
    pub source: ExtensionSource,
    pub name: String,
    pub description: String,
    pub version: String,
    pub author: String,
    pub settings_layout: Option<String>,
    pub native: Option<String>,
    pub is_agent_system: bool,
    pub settings: Vec<ExtensionSetting>,
    pub module: Option<ModuleManifestData>,
    /// What is wrong with the manifest itself, so that it can't start.
    pub wrong: Option<String>,
}

impl ExtensionManifest {
    /// One whose `project.hor` can't be read. Its folder has to say what it is called.
    fn broken(folder: &Path, source: ExtensionSource, wrong: String) -> Self {
        let id = folder.file_name().and_then(|name| name.to_str()).unwrap_or("extension").to_owned();
        Self {
            name: id.clone(),
            id,
            folder: folder.to_path_buf(),
            manifest_path: folder.join(PROJECT_FILE),
            format: ExtensionManifestFormat::Project,
            source,
            description: String::new(),
            version: String::new(),
            author: String::new(),
            settings_layout: None,
            native: None,
            is_agent_system: false,
            settings: Vec::new(),
            module: None,
            wrong: Some(wrong),
        }
    }
}

/// Matches `HexExtensionCatalog.IsLegacyMarkdownPreview`.
pub fn is_legacy_markdown_preview(folder: &Path) -> bool {
    folder
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("markdown_preview"))
}

/// Matches `HexExtensionCatalog.IsAgentSystem`: checks text without executing code.
pub fn is_agent_system_text(source: &str) -> bool {
    source.contains("hex.agent(")
}

/// Matches `HexExtensionCatalog.IsNewer` (supports optional `v` prefix and prerelease suffixes).
pub fn is_newer_version(version: &str, than: &str) -> bool {
    if let (Some(a), Some(b)) = (parse_numeric_version(version), parse_numeric_version(than)) {
        return a > b;
    }
    !version.is_empty() && !version.eq_ignore_ascii_case(than) && version > than
}

fn parse_numeric_version(raw: &str) -> Option<(u64, u64, u64, u64)> {
    let trimmed = raw
        .trim()
        .strip_prefix('v')
        .or_else(|| raw.trim().strip_prefix('V'))
        .unwrap_or(raw.trim());
    let head = trimmed
        .split(['-', '+', ' '])
        .next()
        .unwrap_or("")
        .trim();
    if head.is_empty() {
        return None;
    }
    let mut parts = [0u64; 4];
    let mut count = 0;
    for seg in head.split('.') {
        if count >= 4 {
            return None;
        }
        parts[count] = seg.parse::<u64>().ok()?;
        count += 1;
    }
    Some((parts[0], parts[1], parts[2], parts[3]))
}

/// Discovers direct child extension folders inside an explicitly supplied `root`.
/// Never inspects default user directories or follows parent escapes.
pub fn discover_in_root(
    root: &Path,
    source: ExtensionSource,
    agentic_enabled: bool,
) -> Vec<ExtensionManifest> {
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    let mut dirs: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort_by(|a, b| {
        let an = a.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let bn = b.file_name().and_then(|n| n.to_str()).unwrap_or("");
        an.to_ascii_lowercase().cmp(&bn.to_ascii_lowercase())
    });

    let mut found = Vec::new();
    for folder in dirs {
        if is_legacy_markdown_preview(&folder) {
            continue;
        }
        let project_path = folder.join(PROJECT_FILE);
        if project_path.is_file() {
            let text = fs::read_to_string(&project_path);
            let read = text.map_err(|error| ExtensionError::Io { path: project_path.clone(), source: error });
            match read.and_then(|text| read_manifest(&folder, source, &text)) {
                Ok(Some(manifest)) => found.push(manifest),
                Ok(None) => {}
                // It is listed all the same, with what is wrong. Otherwise it would just not be there.
                Err(error) => found.push(ExtensionManifest::broken(&folder, source, error.to_string())),
            }
            continue;
        }
        let hidl_path = folder.join(HIDL_MANIFEST_FILE);
        let module_path = folder.join(MODULE_MANIFEST_FILE);
        if hidl_path.is_file() {
            let Ok(text) = fs::read_to_string(&hidl_path) else {
                continue;
            };
            if !agentic_enabled && is_agent_system_text(&text) {
                continue;
            }
            if let Ok(manifest) = parse_hidl_manifest(&folder, &hidl_path, source, &text) {
                found.push(manifest);
            }
        } else if module_path.is_file() {
            let Ok(text) = fs::read_to_string(&module_path) else {
                continue;
            };
            if let Ok(manifest) = parse_module_manifest(&folder, &module_path, source, &text) {
                found.push(manifest);
            }
        }
    }
    found
}

/// Extracts metadata and settings schema from a `extension.hor` file without running
/// `on_start` or top-level `include(...)` files.
pub fn parse_hidl_manifest(
    folder: &Path,
    manifest_path: &Path,
    source: ExtensionSource,
    source_text: &str,
) -> Result<ExtensionManifest, ExtensionError> {
    let id = folder
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("extension")
        .to_owned();
    let mut manifest = ExtensionManifest {
        id: id.clone(),
        folder: folder.to_path_buf(),
        manifest_path: manifest_path.to_path_buf(),
        format: ExtensionManifestFormat::Hidl,
        source,
        name: id,
        description: String::new(),
        version: String::new(),
        author: String::new(),
        settings_layout: None,
        native: None,
        is_agent_system: is_agent_system_text(source_text),
        settings: Vec::new(),
        module: None,
        wrong: None,
    };

    // Safely evaluate only the `let extension = { ... };` object literal when present.
    if let Some(obj_literal) = extract_extension_object_literal(source_text) {
        let mut rt = Runtime::new();
        let script = format!("let extension = {obj_literal}; extension");
        let value = rt
            .run(&script, |_, _| Err("side effects disabled during discovery".to_owned()))
            .map_err(|e| ExtensionError::InvalidManifest {
                path: manifest_path.to_path_buf(),
                reason: e.to_string(),
            })?;
        apply_extension_value(&mut manifest, &value);
    }

    Ok(manifest)
}

/// Parses a `module.json` manifest matching `HexModuleManifest.cs`.
pub fn parse_module_manifest(
    folder: &Path,
    manifest_path: &Path,
    source: ExtensionSource,
    source_text: &str,
) -> Result<ExtensionManifest, ExtensionError> {
    let data: ModuleManifestData =
        serde_json::from_str(source_text).map_err(|e| ExtensionError::InvalidManifest {
            path: manifest_path.to_path_buf(),
            reason: e.to_string(),
        })?;
    let id = if data.id.trim().is_empty() {
        folder
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("module")
            .to_owned()
    } else {
        data.id.clone()
    };
    Ok(ExtensionManifest {
        name: id.clone(),
        id,
        folder: folder.to_path_buf(),
        manifest_path: manifest_path.to_path_buf(),
        format: ExtensionManifestFormat::ModuleJson,
        source,
        description: format!("Packaged {:?} module (ABI: {})", data.kind, data.host_abi),
        version: data.version.clone(),
        author: String::new(),
        settings_layout: None,
        native: None,
        is_agent_system: false,
        settings: Vec::new(),
        module: Some(data),
        wrong: None,
    })
}

/// Populates manifest fields from an evaluated `extension` HIDL [`Value::Object`].
pub fn apply_extension_value(manifest: &mut ExtensionManifest, value: &Value) {
    if let Some(name) = value.get("name").and_then(Value::as_str) {
        manifest.name = name.to_owned();
    }
    if let Some(desc) = value.get("description").and_then(Value::as_str) {
        manifest.description = desc.to_owned();
    }
    if let Some(ver) = value.get("version").and_then(Value::as_str) {
        manifest.version = ver.to_owned();
    }
    if let Some(author) = value.get("author").and_then(Value::as_str) {
        manifest.author = author.to_owned();
    }
    if let Some(layout) = value.get("settings_layout").and_then(Value::as_str) {
        manifest.settings_layout = Some(layout.to_owned());
    }
    // Only built-in extensions are allowed to declare a native host implementation.
    manifest.native = if manifest.source == ExtensionSource::BuiltIn {
        value.get("native").and_then(Value::as_str).map(str::to_owned)
    } else {
        None
    };

    manifest.settings.clear();
    if let Some(entries) = value.get("settings").and_then(Value::as_object) {
        for (key, setting_val) in entries {
            if setting_val.as_object().is_some() {
                manifest.settings.push(setting_from_value(key, setting_val));
            }
        }
    }
}

fn setting_from_value(key: &str, value: &Value) -> ExtensionSetting {
    let mut kind = value
        .get("kind")
        .and_then(Value::as_str)
        .map(ExtensionSettingKind::parse)
        .unwrap_or(ExtensionSettingKind::Text);
    let choices = if kind == ExtensionSettingKind::Choice {
        string_array(value, "choices")
    } else {
        Vec::new()
    };
    if kind == ExtensionSettingKind::Choice && choices.is_empty() {
        kind = ExtensionSettingKind::Text;
    }

    let least = value.get("least").and_then(Value::as_f64).unwrap_or(0.0);
    let most = value.get("most").and_then(Value::as_f64).unwrap_or(0.0);
    let step = value.get("step").and_then(Value::as_f64).unwrap_or(0.0);
    let slider = value.get("slider").and_then(Value::as_bool).unwrap_or(false);

    let fallback = value.get("default").cloned().unwrap_or_else(|| match kind {
        ExtensionSettingKind::Number => Value::Number(least),
        ExtensionSettingKind::Flag => Value::Bool(false),
        ExtensionSettingKind::Choice => Value::String(choices[0].clone()),
        ExtensionSettingKind::Text | ExtensionSettingKind::Path => Value::String(String::new()),
    });

    let mut setting = ExtensionSetting {
        key: key.to_owned(),
        title: value
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or(key)
            .to_owned(),
        about: value
            .get("about")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
        kind,
        default: fallback.clone(),
        choices: choices.clone(),
        labels: if kind == ExtensionSettingKind::Choice {
            string_array(value, "labels")
        } else {
            Vec::new()
        },
        help: if kind == ExtensionSettingKind::Choice {
            string_array(value, "help")
        } else {
            Vec::new()
        },
        least,
        most,
        step,
        slider,
        is_whole: false,
    };

    if let Some(fitted) = setting.fitted(&fallback) {
        setting.default = fitted;
    } else if kind == ExtensionSettingKind::Choice {
        setting.default = Value::String(choices[0].clone());
    }
    setting
}

fn string_array(value: &Value, key: &str) -> Vec<String> {
    let Some(items) = value.get(key).and_then(Value::as_array) else {
        return Vec::new();
    };
    items
        .iter()
        .map(|item| match item {
            Value::String(s) => s.clone(),
            Value::Number(n) => n.to_string(),
            Value::Bool(b) => b.to_string(),
            _ => String::new(),
        })
        .collect()
}

/// Resolves `relative` strictly inside `base_dir`, blocking `..` and symlink escapes.
pub fn resolve_confined_path(base_dir: &Path, relative: &str) -> Result<PathBuf, String> {
    let rel = Path::new(relative);
    if rel.is_absolute() {
        return Err(format!("path '{relative}' must be relative to extension folder"));
    }
    for component in rel.components() {
        if matches!(
            component,
            Component::ParentDir | Component::Prefix(_) | Component::RootDir
        ) {
            return Err(format!("path '{relative}' escapes extension folder"));
        }
    }
    let joined = base_dir.join(rel);
    let canon_base = fs::canonicalize(base_dir)
        .map_err(|e| format!("cannot resolve extension folder: {e}"))?;
    let canon_target = fs::canonicalize(&joined)
        .map_err(|e| format!("cannot resolve '{relative}': {e}"))?;
    if !canon_target.starts_with(&canon_base) {
        return Err(format!("path '{relative}' escapes extension folder"));
    }
    Ok(canon_target)
}

/// Extracts the `{ ... }` object literal of a top-level `let extension = { ... }` statement
/// while respecting strings (`"`, `'`, `` ` ``) and comments (`//`, `/* */`).
fn extract_extension_object_literal(source: &str) -> Option<&str> {
    let bytes = source.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        // Skip comments and strings at top level.
        if skip_comment_or_string(bytes, &mut i) {
            continue;
        }
        if bytes[i..].starts_with(b"let")
            && (i == 0 || !is_ident_char(bytes[i - 1]))
            && bytes.get(i + 3).is_some_and(|&c| c.is_ascii_whitespace())
        {
            let mut j = i + 3;
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if bytes[j..].starts_with(b"extension")
                && bytes
                    .get(j + 9)
                    .is_some_and(|&c| c.is_ascii_whitespace() || c == b'=')
            {
                let mut k = j + 9;
                while k < bytes.len() && bytes[k].is_ascii_whitespace() {
                    k += 1;
                }
                if bytes.get(k) == Some(&b'=') {
                    k += 1;
                    while k < bytes.len() && bytes[k].is_ascii_whitespace() {
                        k += 1;
                    }
                    if bytes.get(k) == Some(&b'{') {
                        let start = k;
                        let mut depth = 0usize;
                        let mut p = k;
                        while p < bytes.len() {
                            if skip_comment_or_string(bytes, &mut p) {
                                continue;
                            }
                            match bytes[p] {
                                b'{' => depth += 1,
                                b'}' => {
                                    depth = depth.saturating_sub(1);
                                    if depth == 0 {
                                        return Some(&source[start..=p]);
                                    }
                                }
                                _ => {}
                            }
                            p += 1;
                        }
                        return None;
                    }
                }
            }
        }
        i += 1;
    }
    None
}

fn is_ident_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn skip_comment_or_string(bytes: &[u8], i: &mut usize) -> bool {
    match bytes.get(*i) {
        Some(b'/') if bytes.get(*i + 1) == Some(&b'/') => {
            *i += 2;
            while *i < bytes.len() && bytes[*i] != b'\n' {
                *i += 1;
            }
            true
        }
        Some(b'/') if bytes.get(*i + 1) == Some(&b'*') => {
            *i += 2;
            while *i + 1 < bytes.len() && !(bytes[*i] == b'*' && bytes[*i + 1] == b'/') {
                *i += 1;
            }
            *i = (*i + 2).min(bytes.len());
            true
        }
        Some(&quote @ (b'"' | b'\'' | b'`')) => {
            *i += 1;
            while *i < bytes.len() {
                if bytes[*i] == b'\\' {
                    *i = (*i + 2).min(bytes.len());
                    continue;
                }
                if bytes[*i] == quote {
                    *i += 1;
                    break;
                }
                *i += 1;
            }
            true
        }
        _ => false,
    }
}
