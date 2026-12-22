//! Hex workbench visual identity, theme catalog, palette, typography, and iconography.
//!
//! Reproduces C# Hex's default **Solstice** theme (plum slate ground with Dawn's orange
//! accent, flush docked panes, rounded controls/popups), plus all shipped Hex/Horizon
//! flat themes (`solstice_day`, `solstice_dusk`, `solstice_noon`, `graphite`, `acrylic`,
//! `acrylic_light`, `aero`, `dark`, `light`, `horizon`, `midnight`, `slate`, `sunset`,
//! `visual_studio`).
//!
//! All `.hor` themes and app icons are embedded locally from `assets/themes/` and
//! `assets/icons/`. UI/code/terminal/icon fonts come directly from `horizon_graphics::Font`
//! (`Inter`, `Hack`, `Cascadia Mono`, `Codicon`).
//!
//! [`Theme::default`] is cheap, deterministic, and side-effect-free (no HIDL parse, no
//! image decode, no disk I/O). Call [`Theme::by_name`], [`Theme::resolve`], or
//! [`Theme::ensure_skin_loaded`] to load the full [`SkinPack`] through Horizon's HIDL runtime.

mod catalog;
mod frame;
mod icons;
mod menus;
mod palette;
mod typography;
mod welcome;

pub use catalog::{
    AERO_DEFAULT_COLOR, AERO_DEFAULT_INTENSITY, AERO_LEAST_INTENSITY, AERO_MOST_INTENSITY,
    AERO_SWATCHES, AVAILABLE_THEMES, AeroSwatch, FAMILIES, LOADING_COLOR, LookPreset, ThemeFamily,
    ThemeMode, USUAL_LOOK, USUAL_SKIN, USUAL_TERMINAL_THEME, USUAL_THEME, family_of,
    find_aero_swatch, is_flush, is_light_variant, is_windows_only_theme, matching_terminal_theme,
    platform_themes, resolve_exact, resolve_variant, skin_and_family, theme_title, variant_of,
};
pub use frame::{
    COMMAND_STRIP_H, COMMAND_STRIP_PAD, FRAME_RAIL, FRAME_REVEAL, FrameDecoration, FrameLook,
    caption_look, glass_caption, solid_caption,
};
pub use icons::{
    ACTIVITY_ENTRIES, ACTIVITY_SETTINGS_ICON, ActivityEntry, AppIconVariant, MONOGRAM_SVG,
    SWEEP_SVG, activity_icon_char, bottom_tab_icon_char, bottom_tab_icon_name, icon_char,
    names as icon_names, sidebar_icon_char, sidebar_icon_name,
};
pub use menus::{
    MainMenuController, MenuState, TabMenuAction, TabMenuFacts, build_editor_context_menu,
    build_tab_context_menu, menu_index,
};
pub use palette::{TerminalAnsiPalette, WorkbenchColors, accent_fill_and_ink};
pub use typography::{CodeFont, Typography};
pub use welcome::{
    WelcomeStep, WelcomeView, file_icon_for_path, has_layouts_near, middle_truncate,
};

use horizon_core::Color;
use horizon_graphics::{Font, Image, ImageError};
use horizon_ui::Ui;
use horizon_ui::skin::{SkinLoadError, SkinPack};
use horizon_ui::theme::Theme as UiTheme;

use crate::bridge::{BottomTab, SidebarView};

/// Errors produced when resolving or loading a Hex theme.
#[derive(Debug, thiserror::Error)]
pub enum ThemeError {
    #[error("unknown theme '{0}'")]
    UnknownTheme(String),
    #[error("failed to load theme '{theme}': {source}")]
    LoadFailed {
        theme: String,
        #[source]
        source: SkinLoadError,
    },
}

/// Active Hex workbench theme state, resolved palette, typography, and optional loaded [`SkinPack`].
#[derive(Debug, Clone)]
pub struct Theme {
    key: String,
    title: String,
    family: String,
    mode: ThemeMode,
    system_dark: Option<bool>,
    glassy: bool,
    backdrop_active: bool,
    backdrop_translucent: bool,
    aero_color: &'static str,
    aero_intensity: u8,
    ui_theme: UiTheme,
    skin_pack: Option<SkinPack>,
    colors: WorkbenchColors,
    typography: Typography,
    terminal_theme: String,
    terminal_palette: TerminalAnsiPalette,
}

impl Default for Theme {
    /// Cheap, side-effect-free Solstice workbench identity (no HIDL parsing or image decode).
    fn default() -> Self {
        let ui_theme = palette::with_readable_quiet_text(palette::solstice_default_ui_theme());
        let flush = catalog::is_flush(ui_theme.radius(6.0), USUAL_THEME, false);
        let colors = WorkbenchColors::from_ui_theme(&ui_theme, None, flush);
        let terminal_palette = TerminalAnsiPalette::from_skin_and_theme(None, &ui_theme);
        Self {
            key: USUAL_THEME.to_owned(),
            title: "Solstice".to_owned(),
            family: "solstice".to_owned(),
            mode: ThemeMode::System,
            system_dark: Some(true),
            glassy: false,
            backdrop_active: false,
            backdrop_translucent: false,
            aero_color: AERO_DEFAULT_COLOR,
            aero_intensity: AERO_DEFAULT_INTENSITY,
            ui_theme,
            skin_pack: None,
            colors,
            typography: Typography::default(),
            terminal_theme: USUAL_TERMINAL_THEME.to_owned(),
            terminal_palette,
        }
    }
}

impl Theme {
    /// Load any shipped Hex or Horizon flat theme by key or display title (case-insensitive).
    /// Also accepts `"flat:<name>"` prefixed keys and family names (`"fluent"`, `"classic"`).
    /// Preserves explicit light variants (`"solstice_day"`, `"acrylic_light"`, `"light"`).
    pub fn by_name(name: &str) -> Result<Self, ThemeError> {
        let key = catalog::resolve_exact(name)
            .ok_or_else(|| ThemeError::UnknownTheme(name.to_owned()))?;
        let mut theme = Self::default();
        theme.mode = if catalog::is_light_variant(USUAL_SKIN, key) {
            ThemeMode::Light
        } else {
            ThemeMode::Dark
        };
        theme.load_key(key)?;
        Ok(theme)
    }

    /// Resolve a theme name or family using C# `HexAppearance.ThemeFor` light/dark pairing.
    pub fn resolve(
        name_or_family: &str,
        mode: ThemeMode,
        system_dark: Option<bool>,
    ) -> Result<Self, ThemeError> {
        let key = catalog::resolve_variant(name_or_family, mode, system_dark)
            .ok_or_else(|| ThemeError::UnknownTheme(name_or_family.to_owned()))?;
        let mut theme = Self::default();
        theme.mode = mode;
        theme.system_dark = system_dark;
        theme.load_key(key)?;
        Ok(theme)
    }

    /// Build a [`Theme`] matching one of C# Hex's built-in [`LookPreset`]s.
    pub fn from_look(look: LookPreset, system_dark: Option<bool>) -> Result<Self, ThemeError> {
        let mut theme = Self::resolve(look.theme_family(), look.theme_mode(), system_dark)?;
        theme.glassy = look.glassy();
        if look.uses_cascadia_mono() {
            theme.typography.code_font = CodeFont::CascadiaMono;
        }
        theme.refresh_colors();
        Ok(theme)
    }

    /// Switch to a different theme by key/title, preserving current typography preferences.
    pub fn select(&mut self, name: &str) -> Result<(), ThemeError> {
        let key = catalog::resolve_exact(name)
            .ok_or_else(|| ThemeError::UnknownTheme(name.to_owned()))?;
        self.mode = if catalog::is_light_variant(USUAL_SKIN, key) {
            ThemeMode::Light
        } else {
            ThemeMode::Dark
        };
        self.load_key(key)
    }

    /// Update the appearance mode preference (`System`, `Light`, `Dark`) and re-resolve paired variants.
    pub fn set_mode(
        &mut self,
        mode: ThemeMode,
        system_dark: Option<bool>,
    ) -> Result<(), ThemeError> {
        self.mode = mode;
        self.system_dark = system_dark;
        if let Some(key) = catalog::resolve_variant(&self.family, mode, system_dark)
            && key != self.key
        {
            self.load_key(key)?;
        }
        Ok(())
    }

    /// Notify the theme that the OS dark/light preference changed.
    /// Returns `Ok(true)` if the resolved variant changed.
    pub fn set_system_dark(&mut self, system_dark: Option<bool>) -> Result<bool, ThemeError> {
        self.system_dark = system_dark;
        if self.mode != ThemeMode::System {
            return Ok(false);
        }
        if let Some(key) = catalog::resolve_variant(&self.family, self.mode, system_dark)
            && key != self.key
        {
            self.load_key(key)?;
            return Ok(true);
        }
        Ok(false)
    }

    /// Select a Windows Aero window frame color swatch by ID (default `"sky"`).
    pub fn set_aero_color(&mut self, id: &str) {
        let swatch = catalog::find_aero_swatch(id);
        self.aero_color = swatch.id;
        self.aero_intensity = swatch.intensity;
    }

    /// Active Windows Aero frame color swatch.
    #[must_use]
    pub fn aero_swatch(&self) -> AeroSwatch {
        catalog::find_aero_swatch(self.aero_color)
    }

    /// Set the Aero colorization intensity (clamped to C# `10..=85`).
    pub fn set_aero_intensity(&mut self, intensity: u8) {
        self.aero_intensity = intensity.clamp(AERO_LEAST_INTENSITY, AERO_MOST_INTENSITY);
    }

    #[must_use]
    pub const fn aero_intensity(&self) -> u8 {
        self.aero_intensity
    }

    /// Select the code/terminal font family.
    pub fn set_code_font(&mut self, font: CodeFont) {
        self.typography.code_font = font;
    }

    #[must_use]
    pub const fn code_font(&self) -> CodeFont {
        self.typography.code_font
    }

    /// Mark whether translucent glass/acrylic chrome is active (affects `is_flush`).
    pub fn set_glassy(&mut self, glassy: bool) {
        if self.glassy != glassy {
            self.glassy = glassy;
            self.refresh_colors();
        }
    }

    #[must_use]
    pub const fn is_glassy(&self) -> bool {
        self.glassy
    }

    /// True when Windows Acrylic/Mica translucent chrome alphas are currently active.
    #[must_use]
    pub const fn backdrop_translucent(&self) -> bool {
        self.backdrop_translucent
    }

    /// Record whether the window swapchain currently has a live native DWM backdrop active.
    pub fn set_backdrop_active(&mut self, active: bool) {
        self.backdrop_active = active;
    }

    /// True when the window swapchain currently reports a live native DWM backdrop.
    #[must_use]
    pub const fn is_backdrop_active(&self) -> bool {
        self.backdrop_active
    }

    /// Adjust surface alphas for Windows-exclusive Acrylic/Mica backdrops.
    /// Translucency is enabled ONLY when a live native compositor backdrop is active
    /// (`self.backdrop_active`), the window is focused, and Reduce Transparency is off; otherwise
    /// every surface stays 100% opaque (`1.0`) so fallback mode never shows black gaps.
    pub fn apply_backdrop_alphas(
        &mut self,
        material: &str,
        focused: bool,
        reduce_transparency: bool,
    ) {
        let effective =
            crate::settings::appearance::effective_material_for_theme(material, &self.key);
        let native_backdrop = self.backdrop_active
            && cfg!(target_os = "windows")
            && matches!(effective, "acrylic" | "mica")
            && focused
            && !reduce_transparency;
        let (bg_a, surface_a, elevated_a) = if native_backdrop {
            if self.ui_theme.is_dark() {
                (0.54, 0.60, 0.78)
            } else {
                (0.62, 0.70, 0.86)
            }
        } else {
            (1.0, 1.0, 1.0)
        };
        let changed = self.backdrop_translucent != native_backdrop
            || (self.ui_theme.background.a - bg_a).abs() > 0.001
            || (self.ui_theme.surface.a - surface_a).abs() > 0.001
            || (self.ui_theme.elevated.a - elevated_a).abs() > 0.001;
        if !changed {
            return;
        }
        self.backdrop_translucent = native_backdrop;
        self.ui_theme.background.a = bg_a;
        self.ui_theme.surface.a = surface_a;
        self.ui_theme.elevated.a = elevated_a;
        self.refresh_colors();
    }

    /// Ensure the full HIDL [`SkinPack`] is loaded (lazy upgrade from `Theme::default()`).
    pub fn ensure_skin_loaded(&mut self) -> Result<&SkinPack, ThemeError> {
        if self.skin_pack.is_none() {
            let key = self.key.clone();
            self.load_key(&key)?;
        }
        Ok(self.skin_pack.as_ref().expect("skin_pack populated"))
    }

    /// Apply this theme (and loaded [`SkinPack`], when present) directly to a Horizon [`Ui`].
    ///
    /// Also binds the real `Inter` UI font if `ui.font` has not been set to another face
    /// by the caller, ensuring `Theme::text_size` converts C# `ascent - descent` scale units accurately.
    pub fn apply_to_ui(&self, ui: &mut Ui) {
        if let Some(pack) = &self.skin_pack {
            ui.set_skin(Some(pack.clone()));
        }
        let theme = self.ui_theme.with_font(&ui.font);
        ui.set_theme(theme);
    }

    /// Apply this theme AND switch `ui.font` to Hex's `Inter` UI font.
    pub fn apply_to_ui_with_fonts(&self, ui: &mut Ui) {
        ui.font = self.typography.ui_font();
        self.apply_to_ui(ui);
    }

    // ---- Accessors ------------------------------------------------------------------------------

    #[must_use]
    pub fn key(&self) -> &str {
        &self.key
    }

    #[must_use]
    pub fn title(&self) -> &str {
        &self.title
    }

    #[must_use]
    pub fn family(&self) -> &str {
        &self.family
    }

    #[must_use]
    pub const fn mode(&self) -> ThemeMode {
        self.mode
    }

    #[must_use]
    pub fn is_dark(&self) -> bool {
        self.colors.is_dark
    }

    #[must_use]
    pub fn is_light(&self) -> bool {
        !self.colors.is_dark
    }

    #[must_use]
    pub const fn is_flush(&self) -> bool {
        self.colors.flush
    }

    #[must_use]
    pub const fn loading_color() -> Color {
        LOADING_COLOR
    }

    #[must_use]
    pub const fn ui_theme(&self) -> &UiTheme {
        &self.ui_theme
    }

    #[must_use]
    pub const fn skin_pack(&self) -> Option<&SkinPack> {
        self.skin_pack.as_ref()
    }

    #[must_use]
    pub const fn colors(&self) -> &WorkbenchColors {
        &self.colors
    }

    #[must_use]
    pub const fn typography(&self) -> &Typography {
        &self.typography
    }

    #[must_use]
    pub fn terminal_theme_name(&self) -> &str {
        &self.terminal_theme
    }

    #[must_use]
    pub const fn terminal_palette(&self) -> &TerminalAnsiPalette {
        &self.terminal_palette
    }

    // ---- Fonts & Icons --------------------------------------------------------------------------

    #[must_use]
    pub fn ui_font(&self) -> Font {
        self.typography.ui_font()
    }

    #[must_use]
    pub fn code_font_face(&self) -> Font {
        self.typography.code_font_face()
    }

    #[must_use]
    pub fn terminal_font_face(&self) -> Font {
        self.typography.terminal_font_face()
    }

    #[must_use]
    pub fn icon_font(&self) -> Font {
        self.typography.icon_font()
    }

    #[must_use]
    pub fn codicon(name: &str) -> Option<char> {
        icons::icon_char(name)
    }

    #[must_use]
    pub const fn sidebar_icon(view: SidebarView) -> &'static str {
        icons::sidebar_icon_name(view)
    }

    #[must_use]
    pub fn sidebar_icon_char(view: SidebarView) -> Option<char> {
        icons::sidebar_icon_char(view)
    }

    #[must_use]
    pub const fn bottom_tab_icon(tab: BottomTab) -> &'static str {
        icons::bottom_tab_icon_name(tab)
    }

    #[must_use]
    pub fn bottom_tab_icon_char(tab: BottomTab) -> Option<char> {
        icons::bottom_tab_icon_char(tab)
    }

    #[must_use]
    pub const fn app_icon_png(variant: AppIconVariant) -> &'static [u8] {
        variant.png_bytes()
    }

    pub fn decode_app_icon(variant: AppIconVariant) -> Result<Image, ImageError> {
        variant.decode()
    }

    #[must_use]
    pub const fn app_monogram_svg() -> &'static str {
        MONOGRAM_SVG
    }

    #[must_use]
    pub const fn app_sweep_svg() -> &'static str {
        SWEEP_SVG
    }

    // ---- Catalog queries ------------------------------------------------------------------------

    #[must_use]
    pub const fn available_themes() -> &'static [(&'static str, &'static str)] {
        AVAILABLE_THEMES
    }

    #[must_use]
    pub const fn families() -> &'static [ThemeFamily] {
        FAMILIES
    }

    #[must_use]
    pub const fn aero_swatches() -> &'static [AeroSwatch] {
        AERO_SWATCHES
    }

    #[must_use]
    pub const fn built_in_looks() -> &'static [LookPreset] {
        &LookPreset::ALL
    }

    // ---- Internals ------------------------------------------------------------------------------

    fn load_key(&mut self, key: &str) -> Result<(), ThemeError> {
        let pack = catalog::load_skin_pack(key).map_err(|source| ThemeError::LoadFailed {
            theme: key.to_owned(),
            source,
        })?;
        let base = if catalog::is_light_variant(USUAL_SKIN, key) {
            UiTheme::light()
        } else {
            UiTheme::dark()
        };
        let ui_theme = palette::with_readable_quiet_text(pack.apply_to_theme(&base));
        let pal = pack.palette(&base);
        let flush = catalog::is_flush(ui_theme.radius(6.0), key, self.glassy);
        self.key = key.to_owned();
        self.title = catalog::theme_title(key).to_owned();
        self.family = catalog::family_of(USUAL_SKIN, key).to_owned();
        self.terminal_theme = catalog::matching_terminal_theme(USUAL_SKIN, key);
        self.terminal_palette = TerminalAnsiPalette::from_skin_and_theme(Some(&pack), &ui_theme);
        self.colors = WorkbenchColors::from_ui_theme(&ui_theme, Some(&pal), flush);
        self.ui_theme = ui_theme;
        if let Some(body) = ui_theme.metrics.body_scale {
            self.typography.body_scale = body;
        }
        if let Some(caption) = ui_theme.metrics.caption_scale {
            self.typography.caption_scale = caption;
        }
        if let Some(heading) = ui_theme.metrics.heading_scale {
            self.typography.heading_scale = heading;
        }
        if let Some(title) = ui_theme.metrics.title_scale {
            self.typography.title_scale = title;
        }
        if let Some(font_size) = ui_theme.metrics.font_size {
            self.typography.ui_font_size = font_size;
        }
        self.skin_pack = Some(pack);
        Ok(())
    }

    fn refresh_colors(&mut self) {
        let flush = catalog::is_flush(self.ui_theme.radius(6.0), &self.key, self.glassy);
        let pal = self.skin_pack.as_ref().map(|p| {
            let base = if catalog::is_light_variant(USUAL_SKIN, &self.key) {
                UiTheme::light()
            } else {
                UiTheme::dark()
            };
            p.palette(&base)
        });
        self.colors = WorkbenchColors::from_ui_theme(&self.ui_theme, pal.as_ref(), flush);
    }
}
