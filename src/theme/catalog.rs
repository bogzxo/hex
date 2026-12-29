//! Theme catalog, embedded `.hor` flat skin assets, mode pairing, Aero swatches,
//! and built-in Hex look presets (matching C# `HexSettings.Appearance.cs`,
//! `HexAppearance.cs`, `HexAeroColors.cs`, `HexLooks.cs`, and `HexIdentity.cs`).

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use horizon_core::Color;
use horizon_ui::skin::{AssetResolver, FLAT, SkinLoadError, SkinPack};

/// Default skin, theme and look name (C# `HexSettings.cs:26`).
pub const USUAL_SKIN: &str = "flat";
pub const USUAL_THEME: &str = "solstice";
pub const USUAL_LOOK: &str = "Solstice";

/// Window clear/boot color before the first frame paints (C# `HexIdentity.LOADING_COLOR`).
/// The ground of Solstice, so that nothing changes its color when the window has begun.
pub const LOADING_COLOR: Color = Color::rgb8(0x15, 0x14, 0x1B);

/// Base flat skin file path inside the embedded virtual asset tree.
pub const FLAT_SKIN_PATH: &str = "flat/skin.hor";

/// Appearance mode preference (C# `HexSettings.ThemeMode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ThemeMode {
    #[default]
    System,
    Light,
    Dark,
}

impl ThemeMode {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "system" | "auto" => Some(Self::System),
            "light" | "day" => Some(Self::Light),
            "dark" | "night" => Some(Self::Dark),
            _ => None,
        }
    }
}

/// High-level theme family entry shown in Hex's Appearance settings (C# `HexAppearance.Families`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ThemeFamily {
    pub key: &'static str,
    pub title: &'static str,
}

/// All built-in theme families in C# `HexAppearance.Families` order.
pub const FAMILIES: &[ThemeFamily] = &[
    ThemeFamily { key: "solstice", title: "Solstice" },
    ThemeFamily { key: "graphite", title: "Graphite" },
    ThemeFamily { key: "fluent", title: "Fluent" },
    ThemeFamily { key: "classic", title: "Classic" },
    ThemeFamily { key: "horizon", title: "Horizon" },
    ThemeFamily { key: "midnight", title: "Midnight" },
    ThemeFamily { key: "slate", title: "Slate" },
    ThemeFamily { key: "sunset", title: "Sunset" },
    ThemeFamily { key: "visual_studio", title: "Visual Studio" },
    ThemeFamily { key: "aero", title: "Windows Aero" },
];

/// Every shipped `.hor` theme in `assets/themes/flat/themes/`, usual theme (`solstice`) first.
/// Tuple: `(key, display_title)`.
pub const AVAILABLE_THEMES: &[(&str, &str)] = &[
    ("solstice", "Solstice"),
    ("solstice_day", "Solstice Day"),
    ("solstice_dusk", "Solstice Dusk"),
    ("solstice_noon", "Solstice Noon"),
    ("solstice_day_dusk", "Solstice Day Dusk"),
    ("solstice_day_noon", "Solstice Day Noon"),
    ("graphite", "Graphite"),
    ("acrylic", "Acrylic Dark"),
    ("acrylic_light", "Acrylic Light"),
    ("aero", "Windows Aero"),
    ("dark", "Dark"),
    ("light", "Light"),
    ("horizon", "Horizon"),
    ("midnight", "Midnight"),
    ("slate", "Slate"),
    ("sunset", "Sunset"),
    ("visual_studio", "Visual Studio"),
];

/// Whether a theme relies on Windows-exclusive DWM Acrylic/Mica backdrops.
#[must_use]
pub fn is_windows_only_theme(key: &str) -> bool {
    key.eq_ignore_ascii_case("acrylic") || key.eq_ignore_ascii_case("acrylic_light")
}

/// Themes offered to the current platform (Windows-exclusive Acrylic themes are hidden on
/// non-Windows OSes while still resolving gracefully if saved in settings).
#[must_use]
pub fn platform_themes() -> Vec<(&'static str, &'static str)> {
    AVAILABLE_THEMES
        .iter()
        .copied()
        .filter(|&(key, _)| cfg!(target_os = "windows") || !is_windows_only_theme(key))
        .collect()
}

/// Windows Aero frame color swatch (C# `HexAeroColors.Swatch`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AeroSwatch {
    pub id: &'static str,
    pub rgb: u32,
    pub intensity: u8,
}

impl AeroSwatch {
    #[must_use]
    pub const fn color(self) -> Color {
        Color::rgb8(
            ((self.rgb >> 16) & 0xFF) as u8,
            ((self.rgb >> 8) & 0xFF) as u8,
            (self.rgb & 0xFF) as u8,
        )
    }
}

pub const AERO_DEFAULT_COLOR: &str = "sky";
pub const AERO_DEFAULT_INTENSITY: u8 = 42;
pub const AERO_LEAST_INTENSITY: u8 = 10;
pub const AERO_MOST_INTENSITY: u8 = 85;

/// All 16 Windows Aero color swatches (exact C# `HexAeroColors.cs`).
pub const AERO_SWATCHES: &[AeroSwatch] = &[
    AeroSwatch { id: "sky", rgb: 0x74B8FC, intensity: 42 },
    AeroSwatch { id: "twilight", rgb: 0x0046AD, intensity: 66 },
    AeroSwatch { id: "sea", rgb: 0x32CDCD, intensity: 50 },
    AeroSwatch { id: "leaf", rgb: 0x14A600, intensity: 40 },
    AeroSwatch { id: "lime", rgb: 0x97D937, intensity: 40 },
    AeroSwatch { id: "sun", rgb: 0xFADC0E, intensity: 33 },
    AeroSwatch { id: "pumpkin", rgb: 0xFF9C00, intensity: 50 },
    AeroSwatch { id: "ruby", rgb: 0xCE0F0F, intensity: 66 },
    AeroSwatch { id: "fuchsia", rgb: 0xFF0099, intensity: 40 },
    AeroSwatch { id: "blush", rgb: 0xFCC7F8, intensity: 44 },
    AeroSwatch { id: "violet", rgb: 0x6E3BA1, intensity: 52 },
    AeroSwatch { id: "lavender", rgb: 0x8D5A94, intensity: 32 },
    AeroSwatch { id: "taupe", rgb: 0x98844C, intensity: 40 },
    AeroSwatch { id: "chocolate", rgb: 0x4F1B1B, intensity: 66 },
    AeroSwatch { id: "slate", rgb: 0x555555, intensity: 50 },
    AeroSwatch { id: "frost", rgb: 0xFCFCFC, intensity: 33 },
];

#[must_use]
pub fn find_aero_swatch(id: &str) -> AeroSwatch {
    let key = id.trim();
    AERO_SWATCHES
        .iter()
        .copied()
        .find(|s| s.id.eq_ignore_ascii_case(key))
        .unwrap_or(AERO_SWATCHES[0])
}

/// Built-in Hex visual look presets (C# `HexLooks.BuiltIn`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LookPreset {
    Solstice,
    SolsticeDay,
    Graphite,
    Acrylic,
    AcrylicLight,
    Fluid,
    Frosted,
    Flat,
    VisualStudio,
    WindowsAero,
}

impl LookPreset {
    pub const ALL: [Self; 10] = [
        Self::Solstice,
        Self::SolsticeDay,
        Self::Graphite,
        Self::Acrylic,
        Self::AcrylicLight,
        Self::Fluid,
        Self::Frosted,
        Self::Flat,
        Self::VisualStudio,
        Self::WindowsAero,
    ];

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Solstice => "Solstice",
            Self::SolsticeDay => "Solstice Day",
            Self::Graphite => "Graphite",
            Self::Acrylic => "Acrylic Dark",
            Self::AcrylicLight => "Acrylic Light",
            Self::Fluid => "Fluid Glass",
            Self::Frosted => "Frosted Glass",
            Self::Flat => "Flat",
            Self::VisualStudio => "Visual Studio",
            Self::WindowsAero => "Windows Aero",
        }
    }

    #[must_use]
    pub const fn theme_family(self) -> &'static str {
        match self {
            Self::Solstice | Self::SolsticeDay => "solstice",
            Self::Graphite => "graphite",
            Self::Acrylic | Self::AcrylicLight => "fluent",
            Self::VisualStudio => "visual_studio",
            Self::WindowsAero => "aero",
            Self::Fluid | Self::Frosted | Self::Flat => USUAL_THEME,
        }
    }

    #[must_use]
    pub const fn theme_mode(self) -> ThemeMode {
        match self {
            Self::Solstice | Self::Fluid | Self::Frosted | Self::Flat => ThemeMode::System,
            Self::SolsticeDay | Self::AcrylicLight | Self::WindowsAero => ThemeMode::Light,
            Self::Graphite | Self::Acrylic | Self::VisualStudio => ThemeMode::Dark,
        }
    }

    #[must_use]
    pub const fn material(self) -> &'static str {
        match self {
            Self::Fluid | Self::Frosted => "glass",
            Self::Acrylic | Self::AcrylicLight | Self::WindowsAero => "acrylic",
            _ => "solid",
        }
    }

    #[must_use]
    pub const fn glassy(self) -> bool {
        matches!(self, Self::Fluid | Self::Frosted | Self::Acrylic | Self::AcrylicLight | Self::WindowsAero)
    }

    #[must_use]
    pub const fn animation_speed(self) -> f32 {
        match self {
            Self::Acrylic | Self::AcrylicLight => 0.75,
            _ => 1.0,
        }
    }

    #[must_use]
    pub const fn uses_cascadia_mono(self) -> bool {
        matches!(self, Self::VisualStudio)
    }

    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        let key = name.trim();
        Self::ALL
            .into_iter()
            .find(|look| look.name().eq_ignore_ascii_case(key))
    }
}

/// Split `"skin:family"` into `(skin, family)`, defaulting skin to `"flat"`.
#[must_use]
pub fn skin_and_family(theme: &str) -> (&str, &str) {
    match theme.split_once(':') {
        Some((skin, family)) if !skin.is_empty() => (skin, family),
        _ => (USUAL_SKIN, theme),
    }
}

/// Map a theme variant name to its family key (C# `HexSettings.FamilyOf`).
#[must_use]
pub fn family_of<'a>(skin: &str, theme: &'a str) -> &'a str {
    if skin != USUAL_SKIN {
        return theme;
    }
    match theme {
        "solstice" | "solstice_day" | "solstice_dusk" | "solstice_noon" | "solstice_day_dusk"
        | "solstice_day_noon" => "solstice",
        "acrylic" | "acrylic_light" => "fluent",
        "dark" | "light" => "classic",
        other => other,
    }
}

/// Whether a flat theme variant is light or dark (C# `HexSettings.ModeOf`).
#[must_use]
pub fn is_light_variant(skin: &str, theme: &str) -> bool {
    skin == USUAL_SKIN
        && matches!(
            theme,
            "light" | "solstice_day" | "solstice_day_dusk" | "solstice_day_noon" | "acrylic_light" | "aero"
        )
}

/// Pick the paired dark or light variant for a two-mode family (C# `HexSettings.VariantOf`).
#[must_use]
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

/// Resolve an explicit theme key or title directly (preserving light variants like
/// `solstice_day`, `acrylic_light`, `light`), mapping pure family names (`fluent`, `classic`)
/// to their default dark variant.
#[must_use]
pub fn resolve_exact(name: &str) -> Option<&'static str> {
    let trimmed = name.trim();
    let (skin, raw) = skin_and_family(trimmed);
    if !skin.eq_ignore_ascii_case(USUAL_SKIN) {
        return None;
    }
    let normalized = normalize_key(raw);
    if let Some((k, _)) = AVAILABLE_THEMES
        .iter()
        .find(|(k, title)| k.eq_ignore_ascii_case(&normalized) || title.eq_ignore_ascii_case(raw))
    {
        return Some(*k);
    }
    variant_of(&normalized, false)
}

/// Resolve a family or variant name + mode preference + optional system polarity
/// into a canonical shipped theme key (matching C# `HexAppearance.ThemeFor` and `HexSettings.VariantOf`).
#[must_use]
pub fn resolve_variant(name_or_family: &str, mode: ThemeMode, system_dark: Option<bool>) -> Option<&'static str> {
    let trimmed = name_or_family.trim();
    let (skin, raw) = skin_and_family(trimmed);
    if !skin.eq_ignore_ascii_case(USUAL_SKIN) {
        return None;
    }
    let normalized = normalize_key(raw);
    let follow_light = match mode {
        ThemeMode::Light => Some(true),
        ThemeMode::Dark => Some(false),
        ThemeMode::System => system_dark.map(|d| !d),
    };

    // If the caller supplied a family name (`fluent`, `classic`, `solstice`), resolve by mode.
    if let Some(light) = follow_light {
        if let Some(paired) = variant_of(&normalized, light) {
            return Some(paired);
        }
    } else if let Some(default_variant) = variant_of(&normalized, false) {
        return Some(default_variant);
    }

    // Check explicit variant names (and allow mode switching for paired families).
    let canonical = AVAILABLE_THEMES
        .iter()
        .find(|(k, title)| {
            k.eq_ignore_ascii_case(&normalized) || title.eq_ignore_ascii_case(raw)
        })
        .map(|(k, _)| *k)?;

    if canonical == "aero" {
        return Some("aero");
    }

    // Keep explicit Dusk/Noon accents intact when requested directly.
    if matches!(
        canonical,
        "solstice_dusk" | "solstice_noon" | "solstice_day_dusk" | "solstice_day_noon"
    ) {
        return Some(canonical);
    }

    if let Some(light) = follow_light {
        let fam = family_of(USUAL_SKIN, canonical);
        if let Some(paired) = variant_of(fam, light) {
            return Some(paired);
        }
        // C# HexAppearance.ThemeFor fallback for single-mode dark themes following system light.
        if mode == ThemeMode::System && light {
            return Some(match canonical {
                "graphite" => "solstice_day",
                _ => canonical,
            });
        }
    }
    Some(canonical)
}

/// Whether docked panes sit flush without gaps or rounded outer corners.
/// Solstice now uses rounded islands by default (matching C# Hex); flush layout is opt-in only
/// when `corner_radius <= 0.0`.
#[must_use]
pub fn is_flush(corner_radius: f32, _theme_name: &str, _glassy: bool) -> bool {
    corner_radius <= 0.0
}

/// Display title for a shipped theme key, falling back to the key itself.
#[must_use]
pub fn theme_title(key: &str) -> &str {
    AVAILABLE_THEMES
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, title)| *title)
        .unwrap_or(key)
}

fn normalize_key(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.trim().chars() {
        if ch == '-' || ch == ' ' {
            out.push('_');
        } else {
            out.extend(ch.to_lowercase());
        }
    }
    out
}

/// The themes that Hex has beside those of Horizon. Its Graphite takes the place of the one there.
const OWN_THEMES: &[(&str, &str)] = &[
    ("flat/themes/acrylic.hor", include_str!("../../assets/themes/flat/themes/acrylic.hor")),
    ("flat/themes/acrylic_light.hor", include_str!("../../assets/themes/flat/themes/acrylic_light.hor")),
    ("flat/themes/aero.hor", include_str!("../../assets/themes/flat/themes/aero.hor")),
    ("flat/themes/graphite.hor", include_str!("../../assets/themes/flat/themes/graphite.hor")),
    ("flat/themes/solstice.hor", include_str!("../../assets/themes/flat/themes/solstice.hor")),
    ("flat/themes/solstice_day.hor", include_str!("../../assets/themes/flat/themes/solstice_day.hor")),
    ("flat/themes/solstice_day_dusk.hor", include_str!("../../assets/themes/flat/themes/solstice_day_dusk.hor")),
    ("flat/themes/solstice_day_noon.hor", include_str!("../../assets/themes/flat/themes/solstice_day_noon.hor")),
    ("flat/themes/solstice_dusk.hor", include_str!("../../assets/themes/flat/themes/solstice_dusk.hor")),
    ("flat/themes/solstice_noon.hor", include_str!("../../assets/themes/flat/themes/solstice_noon.hor")),
];

/// The flat skin and all themes, with those of Hex first. Horizon has the skin, so its sizes are the same in every program.
fn embedded() -> impl Iterator<Item = &'static (&'static str, &'static str)> {
    let is_own = |path: &str| OWN_THEMES.iter().any(|(own, _)| *own == path);
    OWN_THEMES.iter().chain(FLAT.iter().filter(move |(path, _)| !is_own(path)))
}

pub(super) struct EmbeddedFlatResolver;

impl AssetResolver for EmbeddedFlatResolver {
    fn read(&self, path: &str) -> Option<Vec<u8>> {
        let normalized = path.replace('\\', "/");
        embedded()
            .find(|(k, _)| *k == normalized)
            .map(|(_, content)| content.as_bytes().to_vec())
    }

    fn list(&self, directory: &str, extension: &str) -> Vec<String> {
        let prefix = format!("{}/", directory.trim_end_matches('/').replace('\\', "/"));
        embedded()
            .filter_map(|(k, _)| k.strip_prefix(prefix.as_str()))
            .filter(|name| !name.contains('/') && name.ends_with(extension))
            .map(str::to_owned)
            .collect()
    }
}

/// Load a real [`SkinPack`] from the embedded flat skin and themes. That runs the scripts of all themes, and the
/// files are part of the program, so each theme is read once and the next window or changed setting gets a copy.
pub(super) fn load_skin_pack(theme_key: &str) -> Result<SkinPack, SkinLoadError> {
    static LOADED: Mutex<BTreeMap<String, SkinPack>> = Mutex::new(BTreeMap::new());
    let mut loaded = LOADED.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(pack) = loaded.get(theme_key) {
        return Ok(pack.clone());
    }
    let pack = SkinPack::load_themed(FLAT_SKIN_PATH, &EmbeddedFlatResolver, Some(theme_key))?;
    loaded.insert(theme_key.to_owned(), pack.clone());
    Ok(pack)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    /// A second copy of the skin stood here once, and Hex went on with its old sizes when Horizon got new ones.
    #[test]
    fn hex_has_no_copy_of_what_horizon_has() {
        let mut waiting = vec![Path::new(env!("CARGO_MANIFEST_DIR")).join("assets")];
        let mut files = vec![];
        while let Some(folder) = waiting.pop() {
            for entry in std::fs::read_dir(&folder).expect("the assets of Hex") {
                let path = entry.expect("an entry").path();
                match path.extension() {
                    _ if path.is_dir() => waiting.push(path),
                    Some(kind) if kind == "hor" => files.push(path),
                    _ => {}
                }
            }
        }
        assert!(files.len() >= OWN_THEMES.len(), "the themes of Hex weren't found");
        let plain = |text: &str| text.split_whitespace().collect::<String>();
        for path in &files {
            assert_ne!(path.file_name().expect("a name"), "skin.hor", "{} is a skin, and Horizon has that", path.display());
            let text = plain(&std::fs::read_to_string(path).expect("a text"));
            let twin = FLAT.iter().find(|(_, theirs)| plain(theirs) == text);
            assert!(twin.is_none(), "{} is the same as {} of Horizon", path.display(), twin.expect("the twin").0);
        }
        // Whoever gives a theme the name of one that Horizon has takes its place, which only Graphite is meant to.
        let named_alike: Vec<&str> = OWN_THEMES.iter().map(|(path, _)| *path).filter(|own| FLAT.iter().any(|(path, _)| path == own)).collect();
        assert_eq!(named_alike, ["flat/themes/graphite.hor"]);
    }

    #[test]
    fn the_sizes_of_a_theme_are_those_of_horizon() {
        let theirs = FLAT.iter().find(|(path, _)| *path == FLAT_SKIN_PATH).expect("the skin of Horizon").1;
        assert_eq!(EmbeddedFlatResolver.read(FLAT_SKIN_PATH).as_deref(), Some(theirs.as_bytes()));
        // A theme says colors. Windows Aero alone has the sizes of the system it looks like.
        for (path, theme) in OWN_THEMES.iter().filter(|(path, _)| !path.ends_with("/aero.hor")) {
            for size in ["corner_radius", "popup_radius", "card_radius", "row_height", "text_scale"] {
                assert!(!theme.contains(size), "{path} says {size} itself");
            }
        }
        for (key, _) in AVAILABLE_THEMES {
            load_skin_pack(key).unwrap_or_else(|error| panic!("{key} can't be read, {error:?}"));
        }
    }
}
