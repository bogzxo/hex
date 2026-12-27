//! Appearance presets and the OS accessibility overrides of Hex 4.0.9 (C# `HexLooks`,
//! `HexPresets`, `DawnScene.Looks.cs`, `DawnScene.Appearance.cs`).
//!
//! * A *preset* is a name and the visual settings it sets by their keys. The built-in ones come
//!   with Hex; the user saves their own from whatever the settings are at, applies and deletes
//!   them. Applying one returns a [`PresetUndo`], the one-click *Undo Preset Change* of the
//!   notice that says the preset was applied.
//! * The OS can ask for less motion, less transparency or more contrast. When it does, Hex does as
//!   it asks over what the user chose; [`os_overrides`] says which of the user's choices that
//!   overrode so the settings page can show a notice beside them.
//!
//! Everything here is pure: it reads and writes a [`HexSettings`] in memory, never a file and
//! never the OS. The caller saves the settings and reads the OS (see [`OsAccessibility`]).

use std::collections::BTreeMap;

use horizon_hidl::Value;

use super::model::{
    AERO_COLOR_KEY, AERO_INTENSITY_KEY, AERO_NAME, AERO_THEME, AERO_TRANSPARENCY_KEY,
    BUILT_IN_PRESETS, DEFAULT_CARET_GLIDE, GLASS_CLEAR_BEND, GLASS_CLEAR_BLUR, GLASS_CLEAR_CLARITY, HexSettings,
    SavedPreset, USUAL_LOOK,
};

/// The key a preset keeps the terminal's theme under (shared by Dawn and Dusk).
pub const TERMINAL_THEME_KEY: &str = "terminal_theme";
/// What the terminal theme says to follow the workbench's.
pub const TERMINAL_THEME_MATCH: &str = "match";
/// The built-in Flat look's name.
pub const FLAT: &str = "Flat";
/// The Windows-only built-ins.
pub const WINDOWS_ACRYLIC: &str = "Windows Acrylic";
pub const WINDOWS_MICA: &str = "Windows Mica";

/// Effective material for the current OS: maps saved `"acrylic"` / `"mica"` gracefully to
/// `"glass"` on non-Windows platforms where DWM system backdrops do not exist.
#[must_use]
pub fn effective_material(saved: &str) -> &'static str {
    let lower = saved.trim().to_ascii_lowercase();
    match lower.as_str() {
        #[cfg(target_os = "windows")]
        "acrylic" => "acrylic",
        #[cfg(target_os = "windows")]
        "mica" => "mica",
        #[cfg(not(target_os = "windows"))]
        "acrylic" | "mica" => "glass",
        "glass" => "glass",
        _ => "solid",
    }
}

/// Whether selecting `theme` (family or variant key) should automatically request the native
/// Windows Acrylic backdrop when `material` is still `"solid"` / default.
#[must_use]
pub fn theme_requests_acrylic(theme: &str) -> bool {
    let lower = theme.trim().to_ascii_lowercase();
    matches!(lower.as_str(), "acrylic" | "acrylic_light" | "acrylic_dark")
        || lower.starts_with("acrylic")
}

/// Resolves the effective compositor material combining explicit `settings.material` with the
/// selected theme family so choosing `Windows Acrylic` / `Windows Acrylic Light` automatically
/// turns on native Acrylic without requiring a separate Material dropdown flip.
#[must_use]
pub fn effective_material_for_theme(saved: &str, theme: &str) -> &'static str {
    let explicit = effective_material(saved);
    if explicit == "solid" && theme_requests_acrylic(theme) {
        effective_material("acrylic")
    } else {
        explicit
    }
}

/// The settings a preset captures and sets (C# `HexPresets.Keys`).
pub const PRESET_KEYS: &[&str] = &[
    "theme",
    "theme_mode",
    "material",
    "glass_blur",
    "glass_clarity",
    "glass_bend",
    AERO_COLOR_KEY,
    AERO_INTENSITY_KEY,
    AERO_TRANSPARENCY_KEY,
    "motion",
    "ui_animation",
    "caret_glide",
    "decorative_effects",
    "effect_sparks",
    "effect_typing_sparks",
    "effect_caret_glow",
    "effect_spotlight",
    "effect_ripples",
    "effect_trail",
    "hdr",
    "hdr_headroom_cap",
    "frame_rate",
    "haptics",
    "scroll_speed",
    "middle_scroll_speed",
    "macos_system_momentum",
    "code_font",
    "row_density",
    "csharp_colors",
    "visual_studio_keys",
];

/// How near two numbers have to be to be the same setting (a slider lands where the pointer was).
const NEAR: f64 = 0.002;

/// A named snapshot of appearance choices.
#[derive(Debug, Clone, PartialEq)]
pub struct AppearancePreset {
    pub name: String,
    pub values: BTreeMap<String, Value>,
    /// One Hex comes with: it can be applied, not saved over or deleted.
    pub built_in: bool,
}

/// Why a preset was not saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresetError {
    /// The name is empty.
    Empty,
    /// The name is one of the built-in looks.
    BuiltIn,
}

fn string(text: &str) -> Value {
    Value::String(text.to_owned())
}

/// Flat's values: solid panels, no lights and no sparks, the caret jumping.
fn flat_values() -> BTreeMap<String, Value> {
    let mut values = BTreeMap::new();
    values.insert("material".to_owned(), string("solid"));
    for key in [
        "decorative_effects",
        "effect_typing_sparks",
        "effect_sparks",
        "effect_caret_glow",
        "effect_spotlight",
        "effect_ripples",
        "effect_trail",
    ] {
        values.insert(key.to_owned(), Value::Bool(false));
    }
    values.insert("motion".to_owned(), string("system"));
    values.insert("ui_animation".to_owned(), Value::Number(1.0));
    values.insert("caret_glide".to_owned(), Value::Number(0.0));
    values
}

/// The glass looks: the glass material with `blur`, `clarity` and `bend`, the caret gliding.
fn glass_values(blur: f32, clarity: f32, bend: f32) -> BTreeMap<String, Value> {
    let mut values = flat_values();
    values.insert("material".to_owned(), string("glass"));
    values.insert("glass_blur".to_owned(), Value::Number(f64::from(blur)));
    values.insert(
        "glass_clarity".to_owned(),
        Value::Number(f64::from(clarity)),
    );
    values.insert("glass_bend".to_owned(), Value::Number(f64::from(bend)));
    values.insert("effect_caret_glow".to_owned(), Value::Bool(true));
    values.insert("caret_glide".to_owned(), Value::Number(0.1));
    values
}

fn preset(name: &str, values: BTreeMap<String, Value>) -> AppearancePreset {
    AppearancePreset {
        name: name.to_owned(),
        values,
        built_in: true,
    }
}

/// The looks Hex comes with, in the order they are listed (C# `HexPresets.BuiltIn`); Windows
/// Acrylic only with `windows`.
#[must_use]
pub fn built_in_presets(windows: bool) -> Vec<AppearancePreset> {
    // What a new Hex starts with. It says nothing of light and dark, as the theme has both and their own setting picks one.
    let mut solstice = flat_values();
    solstice.insert("theme".to_owned(), string("solstice"));
    solstice.insert("caret_glide".to_owned(), Value::Number(f64::from(DEFAULT_CARET_GLIDE)));
    solstice.insert(TERMINAL_THEME_KEY.to_owned(), string(TERMINAL_THEME_MATCH));
    solstice.insert("csharp_colors".to_owned(), string("resharper"));

    let fluid = glass_values(GLASS_CLEAR_BLUR, GLASS_CLEAR_CLARITY, GLASS_CLEAR_BEND);

    // Thick and blurry, little coming through, no bend: easier behind a wall of text.
    let frosted = glass_values(40.0, 0.35, 0.0);

    let mut aero = flat_values();
    aero.insert("theme".to_owned(), string(AERO_THEME));
    aero.insert("theme_mode".to_owned(), string("light"));
    aero.insert(
        "material".to_owned(),
        string(if windows { "acrylic" } else { "glass" }),
    );
    aero.insert(TERMINAL_THEME_KEY.to_owned(), string(TERMINAL_THEME_MATCH));

    let mut acrylic = flat_values();
    acrylic.insert("theme".to_owned(), string("acrylic"));
    acrylic.insert("theme_mode".to_owned(), string("system"));
    acrylic.insert("material".to_owned(), string("acrylic"));
    acrylic.insert(TERMINAL_THEME_KEY.to_owned(), string(TERMINAL_THEME_MATCH));

    let mut mica = flat_values();
    mica.insert("theme".to_owned(), string("acrylic"));
    mica.insert("theme_mode".to_owned(), string("system"));
    mica.insert("material".to_owned(), string("mica"));
    mica.insert(TERMINAL_THEME_KEY.to_owned(), string(TERMINAL_THEME_MATCH));

    let mut visual_studio = flat_values();
    visual_studio.insert("theme".to_owned(), string("visual_studio"));
    visual_studio.insert("theme_mode".to_owned(), string("dark"));
    visual_studio.insert("visual_studio_keys".to_owned(), Value::Bool(true));
    visual_studio.insert("csharp_colors".to_owned(), string("visual_studio"));
    visual_studio.insert(TERMINAL_THEME_KEY.to_owned(), string(TERMINAL_THEME_MATCH));

    let mut presets = vec![
        preset(USUAL_LOOK, solstice),
        preset("Fluid Glass", fluid),
        preset("Frosted Glass", frosted),
        preset(AERO_NAME, aero),
    ];
    if windows {
        presets.push(preset(WINDOWS_ACRYLIC, acrylic));
        presets.push(preset(WINDOWS_MICA, mica));
    }
    presets.push(preset("Visual Studio", visual_studio));
    presets
}

/// Whether `name` is one of the built-in looks (any case), whatever the platform.
#[must_use]
pub fn is_built_in(name: &str) -> bool {
    let name = name.trim();
    BUILT_IN_PRESETS
        .iter()
        .chain([AERO_NAME, FLAT, WINDOWS_MICA].iter())
        .any(|built_in| built_in.eq_ignore_ascii_case(name))
}

/// The built-in looks, then the user's own (`settings.presets`).
#[must_use]
pub fn all_presets(settings: &HexSettings, windows: bool) -> Vec<AppearancePreset> {
    let mut all = built_in_presets(windows);
    all.extend(settings.presets.iter().map(|saved| AppearancePreset {
        name: saved.name.clone(),
        values: saved.values.clone(),
        built_in: false,
    }));
    all
}

/// What `settings` hold of [`PRESET_KEYS`], and `terminal_theme`.
#[must_use]
pub fn capture(settings: &HexSettings, terminal_theme: &str) -> BTreeMap<String, Value> {
    let mut captured = BTreeMap::new();
    for key in PRESET_KEYS {
        if let Some(value) = settings.value_of(key) {
            captured.insert((*key).to_owned(), value);
        }
    }
    captured.insert(TERMINAL_THEME_KEY.to_owned(), string(terminal_theme));
    captured
}

/// Whether two values are the same setting, numbers within [`NEAR`].
#[must_use]
pub fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(a), Value::Number(b)) => (a - b).abs() <= NEAR,
        (Value::String(a), Value::String(b)) => a.eq_ignore_ascii_case(b),
        _ => a == b,
    }
}

/// The preset the settings are, if they are one: the one named by `settings.preset` when it still
/// matches, else the first that does. Dragging a slider after picking leaves none (Custom).
#[must_use]
pub fn current_preset<'a>(
    settings: &HexSettings,
    terminal_theme: &str,
    presets: &'a [AppearancePreset],
) -> Option<&'a AppearancePreset> {
    let matches = |preset: &AppearancePreset| {
        preset.values.iter().all(|(key, wanted)| {
            if key == TERMINAL_THEME_KEY {
                return same(&string(terminal_theme), wanted)
                    || matches!(wanted, Value::String(w) if w == TERMINAL_THEME_MATCH);
            }
            if !PRESET_KEYS.contains(&key.as_str()) {
                return true;
            }
            settings.value_of(key).is_some_and(|now| same(&now, wanted))
        })
    };
    presets
        .iter()
        .find(|preset| preset.name.eq_ignore_ascii_case(&settings.preset) && matches(preset))
        .or_else(|| presets.iter().find(|preset| matches(preset)))
}

/// Saves the settings as the user's preset `name`, over one of theirs of that name (any case) and
/// never over a built-in. The preset becomes the picked one. Returns the name kept.
///
/// # Errors
/// [`PresetError::Empty`] for no name, [`PresetError::BuiltIn`] for the name of a built-in look.
pub fn save_preset(
    settings: &mut HexSettings,
    name: &str,
    terminal_theme: &str,
) -> Result<String, PresetError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(PresetError::Empty);
    }
    if is_built_in(name) {
        return Err(PresetError::BuiltIn);
    }
    let values = capture(settings, terminal_theme);
    let kept = match settings
        .presets
        .iter_mut()
        .find(|saved| saved.name.eq_ignore_ascii_case(name))
    {
        Some(existing) => {
            existing.values = values;
            existing.name.clone()
        }
        None => {
            settings.presets.push(SavedPreset {
                name: name.to_owned(),
                values,
            });
            name.to_owned()
        }
    };
    settings.preset.clone_from(&kept);
    Ok(kept)
}

/// Deletes the user's preset `name`. Returns whether there was one. When it was the picked one the
/// settings keep their values and say Custom.
pub fn delete_preset(settings: &mut HexSettings, name: &str) -> bool {
    let before = settings.presets.len();
    settings
        .presets
        .retain(|saved| !saved.name.eq_ignore_ascii_case(name.trim()));
    let removed = settings.presets.len() != before;
    if removed && settings.preset.eq_ignore_ascii_case(name.trim()) {
        settings.preset.clear();
    }
    removed
}

/// What applying a preset changed, kept to take it back (the notice's *Undo* button).
#[derive(Debug, Clone, PartialEq)]
pub struct PresetUndo {
    /// The preset applied.
    pub applied: String,
    previous_values: BTreeMap<String, Value>,
    previous_preset: String,
    previous_terminal_theme: String,
}

/// Applies `preset`: sets every value it has that [`PRESET_KEYS`] allows and leaves the rest
/// alone (the glass looks never touch the colours somebody chose). Returns what to undo it with
/// and the terminal theme the preset wants (`None` to leave the terminal's), for the caller to set.
pub fn apply_preset(
    settings: &mut HexSettings,
    preset: &AppearancePreset,
    terminal_theme: &str,
) -> (PresetUndo, Option<String>) {
    let undo = PresetUndo {
        applied: preset.name.clone(),
        previous_values: capture(settings, terminal_theme),
        previous_preset: settings.preset.clone(),
        previous_terminal_theme: terminal_theme.to_owned(),
    };
    for (key, value) in &preset.values {
        if PRESET_KEYS.contains(&key.as_str()) {
            settings.try_apply(key, value.clone());
        }
    }
    settings.preset.clone_from(&preset.name);
    let terminal = match preset.values.get(TERMINAL_THEME_KEY) {
        Some(Value::String(theme)) => Some(theme.clone()),
        _ => None,
    };
    (undo, terminal)
}

/// Takes back what [`apply_preset`] did. Returns the terminal theme to set again.
pub fn undo_preset(settings: &mut HexSettings, undo: &PresetUndo) -> String {
    for (key, value) in &undo.previous_values {
        if PRESET_KEYS.contains(&key.as_str()) {
            settings.try_apply(key, value.clone());
        }
    }
    settings.preset.clone_from(&undo.previous_preset);
    undo.previous_terminal_theme.clone()
}

// ---- OS accessibility ----------------------------------------------------------------------------

/// What the OS asks for (C# `OsReduceMotion`, `OsReduceTransparency`, `OsIncreaseContrast`). The
/// caller reads it from the platform; self-tests pass the default so they stay deterministic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct OsAccessibility {
    pub reduce_motion: bool,
    pub reduce_transparency: bool,
    pub increase_contrast: bool,
}

/// What is in force once the OS has been heard (C# `ResolveAccessibilityTraits`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EffectiveTraits {
    pub motion_enabled: bool,
    pub glass_enabled: bool,
    pub high_contrast: bool,
}

/// The motion, glass and contrast in force: the OS wins over the user's choice. `self_test` keeps
/// the user's own and no extra contrast, whatever the OS says.
#[must_use]
pub const fn resolve_traits(
    user_glass: bool,
    os: OsAccessibility,
    self_test: bool,
) -> EffectiveTraits {
    if self_test {
        return EffectiveTraits {
            motion_enabled: true,
            glass_enabled: user_glass,
            high_contrast: false,
        };
    }
    EffectiveTraits {
        motion_enabled: !os.reduce_motion,
        glass_enabled: user_glass && !os.reduce_transparency,
        high_contrast: os.increase_contrast,
    }
}

/// Which setting a notice is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverrideKind {
    ReduceMotion,
    ReduceTransparency,
    IncreaseContrast,
}

impl OverrideKind {
    /// The key of the setting the notice stands beside (`None` for contrast, which has none).
    #[must_use]
    pub const fn setting_key(self) -> Option<&'static str> {
        match self {
            Self::ReduceMotion => Some("motion"),
            Self::ReduceTransparency => Some("material"),
            Self::IncreaseContrast => None,
        }
    }
}

/// A user's choice the OS overrode, and the words for the notice beside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OsOverride {
    pub kind: OverrideKind,
    pub message: String,
}

/// The notices for what the OS overrides of the user's settings: Reduce Motion while the user
/// has motion at all, Reduce Transparency while the material is glass or acrylic, Increase
/// Contrast always (it adds, whatever was chosen).
#[must_use]
pub fn os_overrides(settings: &HexSettings, os: OsAccessibility) -> Vec<OsOverride> {
    let mut notices = Vec::new();
    if os.reduce_motion && settings.motion != "reduced" {
        notices.push(OsOverride {
            kind: OverrideKind::ReduceMotion,
            message: "Your system asks for Reduce Motion, so Hex keeps animations and effects \
                      off whatever this says."
                .to_owned(),
        });
    }
    if os.reduce_transparency && settings.material != "solid" {
        notices.push(OsOverride {
            kind: OverrideKind::ReduceTransparency,
            message: "Your system asks for Reduce Transparency, so Hex draws solid panels \
                      instead of the glass or acrylic chosen here."
                .to_owned(),
        });
    }
    if os.increase_contrast {
        notices.push(OsOverride {
            kind: OverrideKind::IncreaseContrast,
            message: "Your system asks for Increase Contrast, so Hex draws sharper outlines \
                      and text on every theme."
                .to_owned(),
        });
    }
    notices
}

/// An outline colour (RGBA) pulled toward the text colour while the OS asks for more contrast,
/// and never fainter than 0.72 alpha (C# `ApplyContrastOutline`).
#[must_use]
pub fn contrast_outline(outline: [f32; 4], text: [f32; 4], increase_contrast: bool) -> [f32; 4] {
    if !increase_contrast {
        return outline;
    }
    let mix = |a: f32, b: f32| a + (b - a) * 0.35;
    [
        mix(outline[0], text[0]),
        mix(outline[1], text[1]),
        mix(outline[2], text[2]),
        mix(outline[3], text[3]).max(0.72).max(outline[3]),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_ins_start_with_the_usual_look_and_acrylic_is_windows_only() {
        let names = |windows| -> Vec<String> {
            built_in_presets(windows)
                .into_iter()
                .map(|p| p.name)
                .collect()
        };
        assert_eq!(names(false)[0], USUAL_LOOK);
        assert!(!names(false).iter().any(|n| n == WINDOWS_ACRYLIC));
        assert!(names(true).iter().any(|n| n == WINDOWS_ACRYLIC));
    }

    #[test]
    fn applying_a_preset_sets_its_values_and_undo_takes_them_back() {
        let mut settings = HexSettings::default();
        let before = capture(&settings, "match");
        let presets = built_in_presets(false);
        let fluid = presets
            .iter()
            .find(|p| p.name == "Fluid Glass")
            .expect("fluid");
        let (undo, terminal) = apply_preset(&mut settings, fluid, "match");
        assert_eq!(settings.material, "glass");
        assert_eq!(settings.preset, "Fluid Glass");
        assert!(terminal.is_none());
        let terminal = undo_preset(&mut settings, &undo);
        assert_eq!(terminal, "match");
        assert_eq!(capture(&settings, "match"), before);
        assert_eq!(settings.preset, USUAL_LOOK);
    }

    #[test]
    fn a_saved_preset_is_kept_replaced_and_deleted_and_built_ins_are_safe() {
        let mut settings = HexSettings::default();
        assert_eq!(
            save_preset(&mut settings, "  ", "match"),
            Err(PresetError::Empty)
        );
        assert_eq!(
            save_preset(&mut settings, "solstice", "match"),
            Err(PresetError::BuiltIn)
        );
        settings.material = "glass".to_owned();
        assert_eq!(
            save_preset(&mut settings, "Mine", "match"),
            Ok("Mine".to_owned())
        );
        settings.material = "solid".to_owned();
        assert_eq!(
            save_preset(&mut settings, "mine", "match"),
            Ok("Mine".to_owned())
        );
        assert_eq!(settings.presets.len(), 1);
        let all = all_presets(&settings, false);
        let mine = all.iter().find(|p| p.name == "Mine").expect("mine");
        assert!(!mine.built_in);
        assert_eq!(
            mine.values.get("material"),
            Some(&Value::String("solid".to_owned()))
        );
        assert!(delete_preset(&mut settings, "MINE"));
        assert!(!delete_preset(&mut settings, "Mine"));
        assert!(settings.preset.is_empty());
    }

    #[test]
    fn a_new_hex_has_the_usual_look_in_light_and_dark() {
        let mut settings = HexSettings::default();
        for mode in ["dark", "light", "system"] {
            settings.theme_mode = mode.to_owned();
            let presets = all_presets(&settings, true);
            let current = current_preset(&settings, settings.terminal.theme_choice(), &presets);
            assert_eq!(current.map(|preset| preset.name.as_str()), Some(USUAL_LOOK), "{mode}");
        }
    }

    #[test]
    fn the_current_preset_is_none_after_a_change() {
        let mut settings = HexSettings::default();
        let presets = all_presets(&settings, false);
        let fluid = presets
            .iter()
            .find(|p| p.name == "Fluid Glass")
            .expect("fluid");
        apply_preset(&mut settings, fluid, "match");
        assert_eq!(
            current_preset(&settings, "match", &presets).map(|p| p.name.as_str()),
            Some("Fluid Glass")
        );
        settings.try_apply("glass_blur", Value::Number(3.0));
        assert!(current_preset(&settings, "match", &presets).is_none());
    }

    #[test]
    fn the_os_wins_over_the_users_choice() {
        let os = OsAccessibility {
            reduce_motion: true,
            reduce_transparency: true,
            increase_contrast: true,
        };
        let traits = resolve_traits(true, os, false);
        assert!(!traits.motion_enabled && !traits.glass_enabled && traits.high_contrast);
        let test = resolve_traits(true, os, true);
        assert!(test.motion_enabled && test.glass_enabled && !test.high_contrast);
    }

    #[test]
    fn notices_name_only_what_the_os_overrode() {
        let mut settings = HexSettings::default();
        settings.material = "solid".to_owned();
        settings.motion = "reduced".to_owned();
        let os = OsAccessibility {
            reduce_motion: true,
            reduce_transparency: true,
            increase_contrast: false,
        };
        assert!(os_overrides(&settings, os).is_empty());
        settings.material = "glass".to_owned();
        settings.motion = "system".to_owned();
        let kinds: Vec<_> = os_overrides(&settings, os).iter().map(|o| o.kind).collect();
        assert_eq!(
            kinds,
            [OverrideKind::ReduceMotion, OverrideKind::ReduceTransparency]
        );
    }

    #[test]
    fn contrast_pulls_the_outline_toward_the_text() {
        let outline = [0.2, 0.2, 0.2, 0.3];
        let text = [1.0, 1.0, 1.0, 1.0];
        assert_eq!(contrast_outline(outline, text, false), outline);
        let boosted = contrast_outline(outline, text, true);
        assert!(boosted[0] > 0.2 && boosted[3] >= 0.72);
    }
}
