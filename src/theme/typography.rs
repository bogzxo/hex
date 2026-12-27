//! The font and the size of code and of the terminal, which the settings choose. The sizes of everything else are those of
//! [`horizon_ui::look::text`].

use horizon_graphics::Font;
use horizon_ui::theme::authored_height_to_em;

/// Code/terminal font choice matching C# Hex (`flat/skin.hor:7-8`, `HexLooks.VisualStudio.cs:39`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum CodeFont {
    #[default]
    Hack,
    CascadiaMono,
    Inter,
    SystemDefault,
}

impl CodeFont {
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Hack => "hack",
            Self::CascadiaMono => "cascadia_mono",
            Self::Inter => "inter",
            Self::SystemDefault => "default",
        }
    }

    #[must_use]
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Hack => "Hack",
            Self::CascadiaMono => "Cascadia Mono",
            Self::Inter => "Inter",
            Self::SystemDefault => "Default",
        }
    }

    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        let key: String = name
            .chars()
            .filter(|c| !matches!(c, ' ' | '_' | '-'))
            .flat_map(char::to_lowercase)
            .collect();
        match key.as_str() {
            "hack" | "mono" | "monospace" => Some(Self::Hack),
            "cascadiamono" | "cascadia" => Some(Self::CascadiaMono),
            "inter" => Some(Self::Inter),
            "default" | "system" | "systemdefault" => Some(Self::SystemDefault),
            _ => None,
        }
    }

    /// Resolve the real Horizon [`Font`] face lazily (no disk I/O).
    #[must_use]
    pub fn load(self) -> Font {
        match self {
            Self::Hack => Font::mono(),
            Self::CascadiaMono => Font::cascadia_mono(),
            Self::Inter => Font::inter(),
            Self::SystemDefault => Font::default(),
        }
    }
}

/// The usual sizes, before the zoom.
#[derive(Debug, Clone, Copy, PartialEq)]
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

    /// Load the terminal font face (matches C# Hex using the active monospace code font).
    #[must_use]
    pub fn terminal_font_face(&self) -> Font {
        match self.code_font {
            CodeFont::Inter => Font::mono(),
            other => other.load(),
        }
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
