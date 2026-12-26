//! Hex typography presets and C# `ascent - descent` → Rust em conversion.
//!
//! Uses Horizon's real embedded TrueType fonts (`Inter` for UI, `Hack` for code and
//! terminal by default per `flat/skin.hor`, `Cascadia Mono` for the Visual Studio look,
//! and `Codicon` for workbench icons). Zero hardcoded DPI/em constants like 80 or 72.

use horizon_graphics::Font;
use horizon_ui::theme::{TextRole, authored_height_to_em};

/// `text` cut to `width` with an ellipsis after it, all of it if it fits. A long text takes long to measure, so the place of the cut
/// is halved in and not looked for letter by letter.
pub(crate) fn fit(font: &Font, text: &str, px: f32, width: f32) -> String {
    if width <= 0.0 {
        return String::new();
    }
    if font.measure(text, px).x <= width {
        return text.to_owned();
    }
    let ends: Vec<usize> = text.char_indices().map(|(end, _)| end).collect();
    let fitting = ends.partition_point(|&end| font.measure(&format!("{}\u{2026}", &text[..end]), px).x <= width);
    format!("{}\u{2026}", &text[..ends[fitting.saturating_sub(1)]])
}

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

/// Authored scale constants matching `assets/themes/flat/skin.hor:25-27`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Typography {
    /// Authored TrueType font height in `ascent - descent` pixels (`96.0` in `flat/skin.hor`).
    pub ui_font_size: f32,
    pub body_scale: f32,
    pub caption_scale: f32,
    pub heading_scale: f32,
    pub title_scale: f32,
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
            ui_font_size: 96.0,
            body_scale: 0.165,
            caption_scale: 0.15,
            heading_scale: 0.195,
            title_scale: 0.25,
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

    /// Scale factor of a semantic [`TextRole`] from `flat/skin.hor`.
    #[must_use]
    pub const fn role_scale(&self, role: TextRole) -> f32 {
        match role {
            TextRole::Caption => self.caption_scale,
            TextRole::Body => self.body_scale,
            TextRole::Heading => self.heading_scale,
            TextRole::Title => self.title_scale,
        }
    }

    /// Exact Rust em pixel size for a UI [`TextRole`] on `font`.
    #[must_use]
    pub fn ui_px(&self, font: &Font, role: TextRole) -> f32 {
        authored_height_to_em(self.ui_font_size * self.role_scale(role), font)
    }

    #[must_use]
    pub fn body_px(&self, font: &Font) -> f32 {
        self.ui_px(font, TextRole::Body)
    }

    #[must_use]
    pub fn caption_px(&self, font: &Font) -> f32 {
        self.ui_px(font, TextRole::Caption)
    }

    #[must_use]
    pub fn heading_px(&self, font: &Font) -> f32 {
        self.ui_px(font, TextRole::Heading)
    }

    #[must_use]
    pub fn title_px(&self, font: &Font) -> f32 {
        self.ui_px(font, TextRole::Title)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_keeps_as_many_letters_as_there_is_room_for() {
        let font = Font::ui();
        assert_eq!(fit(&font, "short", 13.0, 200.0), "short");
        assert_eq!(fit(&font, "short", 13.0, 0.0), "");
        for text in ["A name that is longer than its row", "Größe der Überschrift über allem", &"word ".repeat(2_000)] {
            for width in [1.0, 40.0, 90.0, 123.4] {
                let cut = fit(&font, text, 13.0, width);
                let kept = cut.strip_suffix('\u{2026}').expect("the sign that something is missing");
                assert!(text.starts_with(kept));
                assert!(kept.is_empty() || font.measure(&cut, 13.0).x <= width, "{cut:?} in {width}");
                let next = text[kept.len()..].chars().next().unwrap();
                assert!(font.measure(&format!("{kept}{next}\u{2026}"), 13.0).x > width, "{cut:?} in {width}");
            }
        }
    }
}
