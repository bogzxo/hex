//! The font and the size of code and of the terminal, which the settings choose. The sizes of everything else are those of
//! [`horizon_ui::look::text`].

use std::sync::Arc;

use horizon_graphics::Font;
use horizon_ui::theme::authored_height_to_em;

use crate::settings::installed_font;

/// The size of code at a zoom of 1, in px.
pub const CODE_PX: f32 = 15.0;
/// The size of the terminal's text at a `text_scale` of 1, in px.
pub const TERMINAL_PX: f32 = 14.5 / 0.16;

/// The font that code and the terminal are written in.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub enum CodeFont {
    #[default]
    Hack,
    CascadiaMono,
    Inter,
    /// One that is installed, by the name of its family.
    Installed(Arc<str>),
}

impl CodeFont {
    #[must_use]
    pub fn key(&self) -> &str {
        match self {
            Self::Hack => "hack",
            Self::CascadiaMono => "cascadia_mono",
            Self::Inter => "inter",
            Self::Installed(family) => family,
        }
    }

    #[must_use]
    pub fn display_name(&self) -> &str {
        match self {
            Self::Hack => "Hack",
            Self::CascadiaMono => "Cascadia Mono",
            Self::Inter => "Inter",
            Self::Installed(family) => family,
        }
    }

    /// The font that a settings file means with this name.
    #[must_use]
    pub fn from_name(name: &str) -> Self {
        let name = name.trim();
        if name.is_empty() { Self::default() } else { Self::shipped(name).unwrap_or_else(|| Self::Installed(name.into())) }
    }

    /// One of those that come with Hex, however its name is written.
    #[must_use]
    pub fn shipped(name: &str) -> Option<Self> {
        let key: String = name
            .chars()
            .filter(|c| !matches!(c, ' ' | '_' | '-'))
            .flat_map(char::to_lowercase)
            .collect();
        match key.as_str() {
            "hack" | "mono" | "monospace" | "default" => Some(Self::Hack),
            "cascadiamono" | "cascadia" => Some(Self::CascadiaMono),
            "inter" => Some(Self::Inter),
            _ => None,
        }
    }

    /// One that isn't installed any more is the usual one. Only the first time that an installed one is asked for reads its file.
    #[must_use]
    pub fn load(&self) -> Font {
        match self {
            Self::Hack => Font::mono(),
            Self::CascadiaMono => Font::cascadia_mono(),
            Self::Inter => Font::inter(),
            Self::Installed(family) => installed_font(family).map_or_else(Font::mono, |font| font.for_code),
        }
    }
}

/// The usual sizes, before the zoom.
#[derive(Debug, Clone, PartialEq)]
pub struct Typography {
    /// Base code font height before `code_zoom` (matches C# Hex default comfortable reading size).
    pub code_height_px: f32,
    /// Base terminal font height before zoom.
    pub terminal_height_px: f32,
    /// Active code font family.
    pub code_font: CodeFont,
}

impl Default for Typography {
    fn default() -> Self {
        Self {
            code_height_px: 15.0,
            terminal_height_px: 14.5,
            code_font: CodeFont::Hack,
        }
    }
}

impl Typography {
    /// Load the unified UI font stack (`Inter` + Codicons + Hack + SystemEmoji fallbacks).
    #[must_use]
    pub fn ui_font(&self) -> Font {
        Font::ui()
    }

    /// Load the active code font face.
    #[must_use]
    pub fn code_font_face(&self) -> Font {
        self.code_font.load()
    }

    /// The font of the terminal: the one for code, unless its letters aren't all as wide as each other. In cells they would lie
    /// over each other or far apart.
    #[must_use]
    pub fn terminal_font_face(&self) -> Font {
        let face = self.code_font.load();
        let [narrow, wide] = ["i", "W"].map(|letter| face.measure(letter, 100.0).x);
        if (narrow - wide).abs() < 1.0 { face } else { Font::mono() }
    }

    /// Load the Codicon icon font face.
    #[must_use]
    pub fn icon_font(&self) -> Font {
        Font::icons()
    }

    /// Exact Rust em pixel size for the code editor at `zoom` (clamped safely to `0.5..=4.0`).
    #[must_use]
    pub fn code_px(&self, font: &Font, zoom: f32) -> f32 {
        let z = if zoom.is_finite() { zoom.clamp(0.5, 4.0) } else { 1.0 };
        authored_height_to_em(self.code_height_px * z, font)
    }

    /// Exact Rust em pixel size for the terminal at `zoom` (clamped safely to `0.5..=4.0`).
    #[must_use]
    pub fn terminal_px(&self, font: &Font, zoom: f32) -> f32 {
        let z = if zoom.is_finite() { zoom.clamp(0.5, 4.0) } else { 1.0 };
        authored_height_to_em(self.terminal_height_px * z, font)
    }
}
