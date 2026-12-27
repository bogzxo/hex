//! Switchable user profiles (`.hex-profile`, JSON or HIDL) matching C# `HexProfiles.cs`.
//!
//! All disk operations use caller-supplied directory paths and [`SettingsStorage`].

use super::model::{HexSettings, USUAL_LOOK};
use horizon_hidl::{HidlDocument, HidlObject, Value, run_with_host};
use horizon_ui::settings::SettingsStorage;
use std::{
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
};
use thiserror::Error;

pub const PROFILE_EXTENSION: &str = ".hex-profile";
pub const ACTIVE_PROFILE_FILE: &str = ".active";
const PROFILE_OBJECT_NAME: &str = "profile";

pub const KEYMAP_VSCODE: &str = "vscode";
pub const KEYMAP_VISUAL_STUDIO: &str = "vs";
pub const KEYMAP_VIM: &str = "vim";
pub const KEYMAP_HELIX: &str = "helix";
pub const ALLOWED_KEYMAPS: &[&str] = &[
    KEYMAP_VSCODE,
    KEYMAP_VISUAL_STUDIO,
    KEYMAP_VIM,
    KEYMAP_HELIX,
];

#[derive(Debug, Error)]
pub enum ProfileError {
    #[error("profile parse error: {0}")]
    Format(String),
    #[error("profile I/O error: {0}")]
    Io(#[from] io::Error),
}

/// Result returned when applying a profile onto [`HexSettings`].
#[derive(Debug, Clone)]
pub struct ProfileSwitchResult {
    pub profile: HexProfile,
    pub applied_overrides: usize,
    pub restart_required_modules: Vec<String>,
}

/// A switchable user profile bundling look preset, module flags, keymap, and setting overrides.
#[derive(Debug, Clone, PartialEq)]
pub struct HexProfile {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub look_preset: String,
    pub enabled_modules: BTreeMap<String, bool>,
    pub keymap: String,
    pub settings_overrides: BTreeMap<String, Value>,
    pub built_in: bool,
}

impl Default for HexProfile {
    fn default() -> Self {
        Self {
            id: "default".to_string(),
            name: "Default".to_string(),
            icon: "account".to_string(),
            look_preset: USUAL_LOOK.to_string(),
            enabled_modules: BTreeMap::new(),
            keymap: KEYMAP_VSCODE.to_string(),
            settings_overrides: BTreeMap::new(),
            built_in: false,
        }
    }
}

impl HexProfile {
    pub fn with_override(mut self, key: impl Into<String>, value: Value) -> Self {
        self.settings_overrides.insert(key.into(), value);
        self
    }
}

pub fn is_valid_keymap(keymap: &str) -> bool {
    let lower = keymap.trim().to_ascii_lowercase();
    ALLOWED_KEYMAPS.contains(&lower.as_str())
}

pub fn normalize_keymap(keymap: &str) -> &'static str {
    match keymap.trim().to_ascii_lowercase().as_str() {
        KEYMAP_VISUAL_STUDIO => KEYMAP_VISUAL_STUDIO,
        KEYMAP_VIM => KEYMAP_VIM,
        KEYMAP_HELIX => KEYMAP_HELIX,
        _ => KEYMAP_VSCODE,
    }
}

/// Produces a filesystem-safe profile identifier slug matching `HexProfiles.NormalizeId`.
pub fn normalize_id(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "profile".to_string();
    }
    let mut out = String::with_capacity(trimmed.len());
    let mut last_dash = false;
    for ch in trimmed.chars() {
        let lower = ch.to_ascii_lowercase();
        if lower.is_ascii_lowercase() || lower.is_ascii_digit() {
            out.push(lower);
            last_dash = false;
        } else if matches!(lower, '-' | '_' | ' ' | '.') {
            let sep = if lower == '_' { '_' } else { '-' };
            if !out.is_empty() && !last_dash {
                out.push(sep);
                last_dash = true;
            }
        }
    }
    while out.ends_with(['-', '_']) {
        out.pop();
    }
    if out.is_empty() {
        "profile".to_string()
    } else {
        out
    }
}

pub fn profile_path(directory: &Path, id: &str) -> PathBuf {
    directory.join(format!("{}{}", normalize_id(id), PROFILE_EXTENSION))
}

/// Built-in starter profiles shipped with Hex.
pub fn built_in_profiles() -> Vec<HexProfile> {
    let mut default_modules = BTreeMap::new();
    for &(id, _, enabled) in super::model::BUILT_IN_MODULES {
        default_modules.insert(id.to_string(), enabled);
    }

    let default_profile = HexProfile {
        id: "default".to_string(),
        name: "Default".to_string(),
        icon: "account".to_string(),
        look_preset: USUAL_LOOK.to_string(),
        enabled_modules: default_modules,
        keymap: KEYMAP_VSCODE.to_string(),
        settings_overrides: BTreeMap::new(),
        built_in: true,
    };

    let game_dev = HexProfile {
        id: "game-dev".to_string(),
        name: "Game Dev".to_string(),
        icon: "game".to_string(),
        look_preset: "Fluid Glass".to_string(),
        keymap: KEYMAP_VISUAL_STUDIO.to_string(),
        built_in: true,
        enabled_modules: BTreeMap::from([
            ("designer".into(), true),
            ("horizon".into(), true),
            ("graphics".into(), true),
            ("link".into(), true),
            ("local_ai".into(), true),
            ("agentic".into(), true),
            ("notebooks".into(), false),
            ("photos".into(), false),
        ]),
        settings_overrides: BTreeMap::from([
            ("minimap".into(), Value::Bool(true)),
            ("inlay_hints".into(), Value::Bool(true)),
            ("code_lens_references".into(), Value::Bool(true)),
            ("semantic_highlighting".into(), Value::Bool(true)),
            ("sticky_scroll".into(), Value::Bool(true)),
        ]),
    };

    let minimal_focus = HexProfile {
        id: "minimal-focus".to_string(),
        name: "Minimal Focus".to_string(),
        icon: "eye".to_string(),
        look_preset: "Flat".to_string(),
        keymap: KEYMAP_VIM.to_string(),
        built_in: true,
        enabled_modules: BTreeMap::from([
            ("link".into(), false),
            ("local_ai".into(), false),
            ("agentic".into(), false),
            ("notebooks".into(), false),
            ("designer".into(), false),
            ("photos".into(), false),
            ("horizon".into(), false),
            ("graphics".into(), false),
        ]),
        settings_overrides: BTreeMap::from([
            ("minimap".into(), Value::Bool(false)),
            ("sticky_scroll".into(), Value::Bool(false)),
            ("git_blame".into(), Value::Bool(false)),
            ("inlay_hints".into(), Value::Bool(false)),
            ("code_lens_references".into(), Value::Bool(false)),
            ("decorative_effects".into(), Value::Bool(false)),
        ]),
    };

    let ai_swarm = HexProfile {
        id: "ai-swarm".to_string(),
        name: "AI Swarm".to_string(),
        icon: "sparkle".to_string(),
        look_preset: "Frosted Glass".to_string(),
        keymap: KEYMAP_VSCODE.to_string(),
        built_in: true,
        enabled_modules: BTreeMap::from([
            ("agentic".into(), true),
            ("local_ai".into(), true),
            ("link".into(), true),
            ("notebooks".into(), true),
            ("designer".into(), true),
            ("horizon".into(), true),
            ("graphics".into(), true),
            ("photos".into(), true),
        ]),
        settings_overrides: BTreeMap::from([
            ("mcp_server".into(), Value::Bool(true)),
            ("no_ai".into(), Value::Bool(false)),
            ("agents_resume_after_limit".into(), Value::Bool(true)),
            ("minimap".into(), Value::Bool(true)),
            ("inlay_hints".into(), Value::Bool(true)),
        ]),
    };

    vec![default_profile, game_dev, minimal_focus, ai_swarm]
}

pub fn find_built_in(id: &str) -> Option<HexProfile> {
    let safe = normalize_id(id);
    built_in_profiles()
        .into_iter()
        .find(|p| p.id.eq_ignore_ascii_case(&safe))
}

pub fn active_profile_id(storage: &dyn SettingsStorage, directory: &Path) -> String {
    let path = directory.join(ACTIVE_PROFILE_FILE);
    if let Ok(text) = storage.read(&path) {
        let trimmed = text.trim();
        if !trimmed.is_empty() {
            return normalize_id(trimmed);
        }
    }
    "default".to_string()
}

pub fn set_active_profile_id(
    storage: &dyn SettingsStorage,
    directory: &Path,
    id: &str,
) -> Result<(), ProfileError> {
    let normalized = normalize_id(id);
    let path = directory.join(ACTIVE_PROFILE_FILE);
    storage.write(&path, &format!("{normalized}\n"))?;
    Ok(())
}

pub fn save_profile(
    storage: &dyn SettingsStorage,
    directory: &Path,
    profile: &mut HexProfile,
) -> Result<PathBuf, ProfileError> {
    let source_id = if profile.id.is_empty() {
        profile.name.as_str()
    } else {
        profile.id.as_str()
    };
    profile.id = normalize_id(source_id);
    if profile.name.trim().is_empty() {
        profile.name = profile.id.clone();
    }
    profile.keymap = normalize_keymap(&profile.keymap).to_string();

    let path = profile_path(directory, &profile.id);
    let json = serialize_json(profile)?;
    storage.write(&path, &json)?;
    Ok(path)
}

pub fn load_profile(
    storage: &dyn SettingsStorage,
    directory: &Path,
    id: &str,
) -> Result<Option<HexProfile>, ProfileError> {
    let safe = normalize_id(id);
    let path = profile_path(directory, &safe);
    if storage.exists(&path) {
        let text = storage.read(&path)?;
        let mut parsed = parse_profile(&text, Some(&safe))?;
        if find_built_in(&safe).is_some() {
            parsed.built_in = true;
        }
        return Ok(Some(parsed));
    }
    Ok(find_built_in(&safe))
}

pub fn export_profile(
    storage: &dyn SettingsStorage,
    profile: &HexProfile,
    file_path: &Path,
    as_hidl: bool,
) -> Result<(), ProfileError> {
    let text = if as_hidl {
        serialize_hidl(profile)?
    } else {
        serialize_json(profile)?
    };
    storage.write(file_path, &text)?;
    Ok(())
}

pub fn import_profile(
    storage: &dyn SettingsStorage,
    file_path: &Path,
    directory: Option<&Path>,
) -> Result<HexProfile, ProfileError> {
    let text = storage.read(file_path)?;
    let fallback = file_path
        .file_stem()
        .and_then(|s| s.to_str())
        .map(normalize_id);
    let mut profile = parse_profile(&text, fallback.as_deref())?;
    if let Some(dir) = directory {
        save_profile(storage, dir, &mut profile)?;
    }
    Ok(profile)
}

/// Applies `profile` onto `settings` and persists the active profile id if `directory` is provided.
pub fn switch_to(
    profile: &HexProfile,
    settings: &mut HexSettings,
    storage: Option<&dyn SettingsStorage>,
    directory: Option<&Path>,
) -> Result<ProfileSwitchResult, ProfileError> {
    if !profile.look_preset.trim().is_empty() {
        settings.preset = profile.look_preset.clone();
    }
    let keymap = normalize_keymap(&profile.keymap);
    settings.visual_studio_keys = keymap == KEYMAP_VISUAL_STUDIO;

    let mut restart_required_modules = Vec::new();
    for (module_id, &enabled) in &profile.enabled_modules {
        let was = settings.module_enabled(module_id);
        if was != enabled {
            restart_required_modules.push(module_id.clone());
        }
        settings.set_module_enabled(module_id, enabled);
    }

    let mut applied_overrides = 0usize;
    for (key, value) in &profile.settings_overrides {
        if settings.try_apply(key, value.clone()) {
            applied_overrides += 1;
        }
    }

    if let (Some(storage), Some(dir)) = (storage, directory) {
        let id = if profile.id.is_empty() {
            profile.name.as_str()
        } else {
            profile.id.as_str()
        };
        set_active_profile_id(storage, dir, id)?;
    }

    Ok(ProfileSwitchResult {
        profile: profile.clone(),
        applied_overrides,
        restart_required_modules,
    })
}

pub fn serialize_json(profile: &HexProfile) -> Result<String, ProfileError> {
    let mut root = serde_json::Map::new();
    let id = normalize_id(if profile.id.is_empty() {
        &profile.name
    } else {
        &profile.id
    });
    let name = if profile.name.trim().is_empty() {
        id.clone()
    } else {
        profile.name.clone()
    };
    let icon = if profile.icon.trim().is_empty() {
        "account".to_string()
    } else {
        profile.icon.clone()
    };
    let look = if profile.look_preset.trim().is_empty() {
        USUAL_LOOK.to_string()
    } else {
        profile.look_preset.clone()
    };
    root.insert("id".to_string(), serde_json::Value::String(id));
    root.insert("name".to_string(), serde_json::Value::String(name));
    root.insert("icon".to_string(), serde_json::Value::String(icon));
    root.insert("look_preset".to_string(), serde_json::Value::String(look));
    root.insert(
        "keymap".to_string(),
        serde_json::Value::String(normalize_keymap(&profile.keymap).to_string()),
    );

    let mut modules = serde_json::Map::new();
    for (k, &v) in &profile.enabled_modules {
        modules.insert(k.clone(), serde_json::Value::Bool(v));
    }
    root.insert("enabled_modules".to_string(), serde_json::Value::Object(modules));

    let mut overrides = serde_json::Map::new();
    for (k, v) in &profile.settings_overrides {
        // Never export unprotected API keys into portable .hex-profile files.
        if k == super::model::PREDICTION_API_KEY
            && !matches!(v, Value::String(s) if s.starts_with(super::model::PROTECTED_PREFIX))
        {
            continue;
        }
        overrides.insert(k.clone(), value_to_json(v));
    }
    root.insert(
        "settings_overrides".to_string(),
        serde_json::Value::Object(overrides),
    );

    let mut text = serde_json::to_string_pretty(&serde_json::Value::Object(root))
        .map_err(|e| ProfileError::Format(e.to_string()))?;
    text.push('\n');
    Ok(text)
}

pub fn serialize_hidl(profile: &HexProfile) -> Result<String, ProfileError> {
    let id = normalize_id(if profile.id.is_empty() {
        &profile.name
    } else {
        &profile.id
    });
    let name = if profile.name.trim().is_empty() {
        id.clone()
    } else {
        profile.name.clone()
    };
    let icon = if profile.icon.trim().is_empty() {
        "account".to_string()
    } else {
        profile.icon.clone()
    };
    let look = if profile.look_preset.trim().is_empty() {
        USUAL_LOOK.to_string()
    } else {
        profile.look_preset.clone()
    };

    let mut modules = HidlObject::new();
    for (k, &v) in &profile.enabled_modules {
        modules = modules.add(k, v);
    }

    let mut overrides = HidlObject::new();
    for (k, v) in &profile.settings_overrides {
        // Never export unprotected API keys into portable .hex-profile files.
        if k == super::model::PREDICTION_API_KEY
            && !matches!(v, Value::String(s) if s.starts_with(super::model::PROTECTED_PREFIX))
        {
            continue;
        }
        overrides = overrides.add(k, v.clone());
    }

    let obj = HidlObject::new()
        .add("id", id)
        .add("name", name)
        .add("icon", icon)
        .add("look_preset", look)
        .add("keymap", normalize_keymap(&profile.keymap))
        .add("enabled_modules", modules)
        .add("settings_overrides", overrides);

    HidlDocument::new()
        .comment("HexRS user profile (.hex-profile).")
        .declare(PROFILE_OBJECT_NAME, obj, None)
        .write()
        .map_err(|e| ProfileError::Format(e.to_string()))
}

/// Parses a `.hex-profile` from either JSON or HIDL format.
pub fn parse_profile(content: &str, fallback_id: Option<&str>) -> Result<HexProfile, ProfileError> {
    let trimmed = content.trim_start();
    if trimmed.starts_with('{') {
        parse_json(trimmed, fallback_id)
    } else {
        parse_hidl(content, fallback_id)
    }
}

fn parse_json(json: &str, fallback_id: Option<&str>) -> Result<HexProfile, ProfileError> {
    let root: serde_json::Value =
        serde_json::from_str(json).map_err(|e| ProfileError::Format(e.to_string()))?;
    let serde_json::Value::Object(map) = root else {
        return Err(ProfileError::Format(
            "Profile JSON root must be an object.".to_string(),
        ));
    };
    let name = map
        .get("name")
        .and_then(|v| v.as_str())
        .or(fallback_id)
        .unwrap_or("Profile")
        .to_string();
    let id = normalize_id(
        map.get("id")
            .and_then(|v| v.as_str())
            .or(fallback_id)
            .unwrap_or(&name),
    );
    let icon = map
        .get("icon")
        .and_then(|v| v.as_str())
        .unwrap_or("account")
        .to_string();
    let look_preset = map
        .get("look_preset")
        .or_else(|| map.get("lookPreset"))
        .and_then(|v| v.as_str())
        .unwrap_or(USUAL_LOOK)
        .to_string();
    let keymap = normalize_keymap(
        map.get("keymap")
            .and_then(|v| v.as_str())
            .unwrap_or(KEYMAP_VSCODE),
    )
    .to_string();

    let mut enabled_modules = BTreeMap::new();
    if let Some(serde_json::Value::Object(mods)) = map
        .get("enabled_modules")
        .or_else(|| map.get("enabledModules"))
    {
        for (k, v) in mods {
            if let Some(b) = v.as_bool() {
                enabled_modules.insert(k.clone(), b);
            }
        }
    }

    let mut settings_overrides = BTreeMap::new();
    if let Some(serde_json::Value::Object(ovrs)) = map
        .get("settings_overrides")
        .or_else(|| map.get("settingsOverrides"))
    {
        for (k, v) in ovrs {
            settings_overrides.insert(k.clone(), json_to_value(v));
        }
    }

    Ok(HexProfile {
        id,
        name,
        icon,
        look_preset,
        enabled_modules,
        keymap,
        settings_overrides,
        built_in: false,
    })
}

fn parse_hidl(hidl: &str, fallback_id: Option<&str>) -> Result<HexProfile, ProfileError> {
    let globals = run_with_host(hidl, |name, _| {
        Err(format!("a profile file can't call {name}"))
    })
    .map_err(|e| ProfileError::Format(e.to_string()))?;

    let Some((_, Value::Object(entries))) = globals.iter().find(|(k, _)| k == PROFILE_OBJECT_NAME)
    else {
        return Err(ProfileError::Format(
            "HIDL profile must declare `let profile = { ... };`.".to_string(),
        ));
    };

    let get_str = |key: &str| -> Option<&str> {
        entries
            .iter()
            .find(|(k, _)| k == key)
            .and_then(|(_, v)| v.as_str())
    };
    let name = get_str("name")
        .or(fallback_id)
        .unwrap_or("Profile")
        .to_string();
    let id = normalize_id(get_str("id").or(fallback_id).unwrap_or(&name));
    let icon = get_str("icon").unwrap_or("account").to_string();
    let look_preset = get_str("look_preset").unwrap_or(USUAL_LOOK).to_string();
    let keymap = normalize_keymap(get_str("keymap").unwrap_or(KEYMAP_VSCODE)).to_string();

    let mut enabled_modules = BTreeMap::new();
    if let Some((_, Value::Object(mods))) = entries.iter().find(|(k, _)| k == "enabled_modules") {
        for (k, v) in mods {
            if let Value::Bool(flag) = v {
                enabled_modules.insert(k.clone(), *flag);
            }
        }
    }

    let mut settings_overrides = BTreeMap::new();
    if let Some((_, Value::Object(ovrs))) =
        entries.iter().find(|(k, _)| k == "settings_overrides")
    {
        for (k, v) in ovrs {
            settings_overrides.insert(k.clone(), v.clone());
        }
    }

    Ok(HexProfile {
        id,
        name,
        icon,
        look_preset,
        enabled_modules,
        keymap,
        settings_overrides,
        built_in: false,
    })
}

fn value_to_json(value: &Value) -> serde_json::Value {
    match value {
        Value::Null => serde_json::Value::Null,
        Value::Bool(b) => serde_json::Value::Bool(*b),
        Value::Number(n) => serde_json::Number::from_f64(*n)
            .map(serde_json::Value::Number)
            .unwrap_or(serde_json::Value::Null),
        Value::Measure(..) => serde_json::Value::String(horizon::hidl::write_value(value)),
        Value::String(s) => serde_json::Value::String(s.clone()),
        Value::Array(items) => serde_json::Value::Array(items.iter().map(value_to_json).collect()),
        Value::Object(entries) => {
            let mut map = serde_json::Map::new();
            for (k, v) in entries {
                map.insert(k.clone(), value_to_json(v));
            }
            serde_json::Value::Object(map)
        }
        Value::Vector(v) => serde_json::Value::Array(
            v.iter()
                .filter_map(|f| {
                    serde_json::Number::from_f64(f64::from(*f)).map(serde_json::Value::Number)
                })
                .collect(),
        ),
        Value::Function(_) => serde_json::Value::Null,
    }
}

fn json_to_value(json: &serde_json::Value) -> Value {
    match json {
        serde_json::Value::Null => Value::Null,
        serde_json::Value::Bool(b) => Value::Bool(*b),
        serde_json::Value::Number(n) => Value::Number(n.as_f64().unwrap_or(0.0)),
        serde_json::Value::String(s) => Value::String(s.clone()),
        serde_json::Value::Array(items) => Value::Array(items.iter().map(json_to_value).collect()),
        serde_json::Value::Object(map) => Value::Object(
            map.iter()
                .map(|(k, v)| (k.clone(), json_to_value(v)))
                .collect(),
        ),
    }
}
