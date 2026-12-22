//! Semantic workbench colors and 16-color terminal ANSI palette resolved from
//! Horizon's real [`Theme`], [`Tokens`], and [`SkinPack`] (`UIPalette`).

use horizon_core::Color;
use std::sync::LazyLock;

use horizon_ui::skin::{Palette, SkinMetrics, SkinPack};
use horizon_ui::theme::{
    READABLE_CONTRAST, SurfaceRole, SyntaxOverrides, Theme as UiTheme, ThemeColors, ThemeMetrics,
    Tokens, contrast_ratio, towards,
};

/// The 16 standard ANSI color names as written in `.hor` theme `terminal` tables.
const TERMINAL_NAMES: [&str; 16] = [
    "black",
    "red",
    "green",
    "yellow",
    "blue",
    "magenta",
    "cyan",
    "white",
    "bright_black",
    "bright_red",
    "bright_green",
    "bright_yellow",
    "bright_blue",
    "bright_magenta",
    "bright_cyan",
    "bright_white",
];

/// Complete semantic workbench color set exposed to the Hex host and feature modules.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WorkbenchColors {
    // Structural surfaces
    pub window_bg: Color,
    pub title_bar_bg: Color,
    pub activity_bar_bg: Color,
    pub sidebar_bg: Color,
    pub editor_bg: Color,
    pub panel_bg: Color,
    pub status_bar_bg: Color,
    pub tab_bar_bg: Color,
    pub tab_active_bg: Color,
    pub tab_inactive_bg: Color,
    pub popup_bg: Color,

    // Interactive surfaces & borders
    pub control_bg: Color,
    pub control_hover_bg: Color,
    pub control_pressed_bg: Color,
    pub hover_overlay: Color,
    pub selection_bg: Color,
    pub line_highlight_bg: Color,
    pub find_match_bg: Color,
    pub border: Color,
    pub subtle_border: Color,
    pub divider: Color,

    // Text & accent inks
    pub text: Color,
    pub control_text: Color,
    pub dim_text: Color,
    pub icon_label: Color,
    pub bar_text: Color,
    pub text_shadow: Color,
    pub link: Color,
    pub accent: Color,
    pub on_accent: Color,
    pub highlight: Color,

    // Diagnostics & VCS status
    pub error: Color,
    pub warning: Color,
    pub success: Color,
    pub info: Color,
    pub disabled_tint: Color,
    pub vcs_added: Color,
    pub vcs_modified: Color,
    pub vcs_deleted: Color,

    // Chrome metrics
    pub corner_radius: f32,
    pub popup_radius: f32,
    pub card_radius: f32,
    pub row_height: f32,
    pub pane_header_height: f32,
    pub spacing: f32,
    pub flush: bool,
    pub is_dark: bool,
}

impl WorkbenchColors {
    /// Resolve workbench colors from a [`UiTheme`] (and optional [`Palette`] from a loaded [`SkinPack`]).
    #[must_use]
    pub fn from_ui_theme(theme: &UiTheme, palette: Option<&Palette>, flush: bool) -> Self {
        let tokens = Tokens::new(*theme);
        let dark = theme.is_dark();
        let panel = tokens.resolve_surface(SurfaceRole::Panel);
        let status = tokens.resolve_surface(SurfaceRole::Status);
        let raised = tokens.resolve_surface(SurfaceRole::Overlay);
        let control = tokens.resolve_surface(SurfaceRole::Control);
        let control_hover = tokens.resolve_surface(SurfaceRole::ControlHover);
        let control_pressed = tokens.resolve_surface(SurfaceRole::ControlPressed);

        let bar = if flush {
            theme.surface
        } else {
            towards(
                theme.surface.with_alpha(1.0),
                theme.background.with_alpha(1.0),
                0.35,
            )
            .with_alpha(theme.surface.a)
        };
        let subtle_border = if theme.border.a > 0.0 {
            theme.border
        } else {
            theme.text.with_alpha(if dark { 0.08 } else { 0.14 })
        };
        let line_highlight_bg = theme.text.with_alpha(if dark { 0.045 } else { 0.04 });
        let find_match_bg = theme.accent.with_alpha(if dark { 0.32 } else { 0.24 });

        let (error, warning, success, info) = match palette {
            Some(p) => (p.error, p.warning, p.success, p.info),
            None => (theme.danger, theme.warning(), theme.success, theme.info()),
        };

        Self {
            window_bg: theme.background,
            title_bar_bg: bar,
            activity_bar_bg: bar,
            sidebar_bg: panel.fill,
            editor_bg: theme.background,
            panel_bg: panel.fill,
            status_bar_bg: status.fill,
            tab_bar_bg: bar,
            tab_active_bg: theme.background,
            tab_inactive_bg: panel.fill,
            popup_bg: raised.fill,

            control_bg: control.fill,
            control_hover_bg: control_hover.fill,
            control_pressed_bg: control_pressed.fill,
            hover_overlay: theme.hover,
            selection_bg: theme.selection,
            line_highlight_bg,
            find_match_bg,
            border: theme.border,
            subtle_border,
            divider: subtle_border,

            text: theme.text,
            control_text: theme.control_text(),
            dim_text: theme.readable_muted(),
            icon_label: theme.icon_label(),
            bar_text: theme.bar_text(),
            text_shadow: theme.text_shadow(),
            link: theme.link(),
            accent: theme.accent,
            on_accent: theme.on_accent,
            highlight: theme.highlight(),

            error,
            warning,
            success,
            info,
            disabled_tint: theme.disabled_tint(),
            vcs_added: success,
            vcs_modified: warning,
            vcs_deleted: error,

            corner_radius: theme.radius(6.0),
            popup_radius: theme.popup_radius(12.0),
            card_radius: theme.card_radius(14.0),
            row_height: theme.row_height(28.0),
            pane_header_height: theme.pane_header_height(28.0),
            spacing: theme.spacing(8.0),
            flush,
            is_dark: dark,
        }
    }
}

/// 16-color ANSI palette for Dusk terminal views.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TerminalAnsiPalette {
    pub foreground: Color,
    pub background: Color,
    pub cursor: Color,
    pub selection: Color,
    pub ansi: [Color; 16],
}

impl TerminalAnsiPalette {
    /// Extract explicit `terminal` colors from `pack` when authored (e.g. `aero.hor`,
    /// `visual_studio.hor`), falling back cleanly to polarity-matched defaults.
    #[must_use]
    pub fn from_skin_and_theme(pack: Option<&SkinPack>, theme: &UiTheme) -> Self {
        let dark = theme.is_dark();
        let mut ansi = if dark {
            DEFAULT_DARK_ANSI
        } else {
            DEFAULT_LIGHT_ANSI
        };
        if let Some(pack) = pack {
            for (idx, key) in TERMINAL_NAMES.iter().enumerate() {
                if let Some(color) = pack.metrics.terminal.get(*key) {
                    ansi[idx] = *color;
                }
            }
        }
        Self {
            foreground: theme.text,
            background: theme.background,
            cursor: theme.accent,
            selection: theme.selection,
            ansi,
        }
    }

    #[must_use]
    pub const fn color(&self, index: u8) -> Color {
        self.ansi[(index as usize) & 0x0F]
    }
}

/// Default ANSI 16 colors matching C# Horizon dark terminal defaults.
const DEFAULT_DARK_ANSI: [Color; 16] = [
    Color::rgba(0.12, 0.12, 0.15, 1.0),
    Color::rgba(0.88, 0.36, 0.39, 1.0),
    Color::rgba(0.42, 0.80, 0.52, 1.0),
    Color::rgba(0.92, 0.78, 0.42, 1.0),
    Color::rgba(0.42, 0.66, 0.96, 1.0),
    Color::rgba(0.76, 0.54, 0.92, 1.0),
    Color::rgba(0.40, 0.80, 0.84, 1.0),
    Color::rgba(0.86, 0.86, 0.90, 1.0),
    Color::rgba(0.44, 0.44, 0.52, 1.0),
    Color::rgba(1.0, 0.48, 0.50, 1.0),
    Color::rgba(0.52, 0.90, 0.62, 1.0),
    Color::rgba(1.0, 0.86, 0.50, 1.0),
    Color::rgba(0.54, 0.76, 1.0, 1.0),
    Color::rgba(0.86, 0.66, 1.0, 1.0),
    Color::rgba(0.52, 0.90, 0.94, 1.0),
    Color::rgba(0.98, 0.98, 1.0, 1.0),
];

/// Default ANSI 16 colors for light themes (matching `aero.hor` legibility on paper).
const DEFAULT_LIGHT_ANSI: [Color; 16] = [
    Color::rgba(0.10, 0.14, 0.21, 1.0),
    Color::rgba(0.66, 0.14, 0.19, 1.0),
    Color::rgba(0.14, 0.44, 0.22, 1.0),
    Color::rgba(0.52, 0.36, 0.0, 1.0),
    Color::rgba(0.08, 0.35, 0.64, 1.0),
    Color::rgba(0.48, 0.22, 0.56, 1.0),
    Color::rgba(0.06, 0.42, 0.48, 1.0),
    Color::rgba(0.86, 0.88, 0.92, 1.0),
    Color::rgba(0.36, 0.40, 0.48, 1.0),
    Color::rgba(0.76, 0.20, 0.26, 1.0),
    Color::rgba(0.18, 0.52, 0.28, 1.0),
    Color::rgba(0.60, 0.42, 0.04, 1.0),
    Color::rgba(0.14, 0.42, 0.72, 1.0),
    Color::rgba(0.56, 0.28, 0.64, 1.0),
    Color::rgba(0.10, 0.50, 0.56, 1.0),
    Color::rgba(1.0, 1.0, 1.0, 1.0),
];

static SOLSTICE_SYNTAX: LazyLock<SyntaxOverrides> = LazyLock::new(|| {
    let metrics = SkinMetrics {
        syntax: [
            ("keyword", Color::rgba(0.76, 0.63, 1.00, 1.0)),
            ("type", Color::rgba(0.36, 0.86, 0.72, 1.0)),
            ("call", Color::rgba(1.00, 0.80, 0.42, 1.0)),
            ("property", Color::rgba(0.47, 0.79, 1.00, 1.0)),
            ("text", Color::rgba(0.70, 0.83, 0.57, 1.0)),
            ("number", Color::rgba(1.00, 0.62, 0.49, 1.0)),
            ("constant", Color::rgba(1.00, 0.68, 0.56, 1.0)),
            ("builtin", Color::rgba(0.97, 0.61, 0.82, 1.0)),
            ("directive", Color::rgba(0.42, 0.90, 0.94, 1.0)),
            ("comment", Color::rgba(0.60, 0.65, 0.75, 1.0)),
            ("control", Color::rgba(0.83, 0.66, 1.00, 1.0)),
        ]
        .into_iter()
        .map(|(key, color)| (key.to_owned(), color))
        .collect(),
        ..SkinMetrics::default()
    };
    metrics.to_theme(ThemeMetrics::NONE, 0.0, None).syntax
});

/// What a line number, the quietest text Hex draws, has to reach on the editor's ground. A little
/// over the WCAG AA `4.5:1`, because thin antialiased digits read lower than their colour says.
const LINE_NUMBER_CONTRAST: f32 = 5.0;

/// `theme` with its muted text moved towards the plain text until even the faint text made of it
/// (`text_faint`: the editor's line numbers) reads on the editor's ground and at `4.5:1` on a
/// panel. A theme that already does is returned as it was.
#[must_use]
pub(super) fn with_readable_quiet_text(theme: UiTheme) -> UiTheme {
    // The grounds as they are without a glass backdrop, which is how they are seen most.
    let ground = theme.background.with_alpha(1.0);
    let panel = theme.surface.with_alpha(1.0);
    let muted = theme.muted;
    let mut settled = theme;
    settled.surface = panel;
    for step in 0..=20 {
        settled.muted = muted.lerp(theme.text.with_alpha(1.0), step as f32 * 0.05);
        let faint = settled.text_faint();
        if contrast_ratio(faint, ground) >= LINE_NUMBER_CONTRAST
            && contrast_ratio(faint, panel) >= READABLE_CONTRAST
        {
            break;
        }
    }
    settled.surface = theme.surface;
    settled
}

/// The fill and the ink of a button painted in the accent (Commit): the accent as it is when some
/// ink reads on it well, else moved away from the best ink until that one does.
#[must_use]
pub fn accent_fill_and_ink(theme: &UiTheme) -> (Color, Color) {
    /// Over AA for the same reason as [`LINE_NUMBER_CONTRAST`]: the caption is small and thin.
    const TARGET: f32 = 5.0;
    let accent = theme.accent.with_alpha(1.0);
    let ink = [
        theme.on_accent,
        theme.text,
        Color::WHITE,
        Color::rgb8(16, 20, 28),
    ]
    .into_iter()
    .map(|ink| ink.with_alpha(1.0))
    .reduce(|best, ink| {
        // The theme's own ink stays unless it falls short and another one reads better.
        if contrast_ratio(best, accent) < TARGET
            && contrast_ratio(ink, accent) > contrast_ratio(best, accent)
        {
            ink
        } else {
            best
        }
    })
    .unwrap_or(Color::WHITE);
    let away = if contrast_ratio(ink, Color::BLACK) > contrast_ratio(ink, Color::WHITE) {
        Color::BLACK
    } else {
        Color::WHITE
    };
    let mut fill = accent;
    for step in 1..=10 {
        if contrast_ratio(ink, fill) >= TARGET {
            break;
        }
        fill = towards(accent, away, step as f32 * 0.05);
    }
    (fill, ink)
}

/// Solstice [`UiTheme`] matching `assets/themes/flat/themes/solstice.hor`
/// and `flat/skin.hor` metrics, available without parsing HIDL.
/// Surfaces follow the dark plum-slate ramp (`#13121A` ground, `#1E1D28` surface, `#2F2D3E`
/// elevated) with Solstice's warm orange accent and crisp `on_accent` contrast.
#[must_use]
pub(super) fn solstice_default_ui_theme() -> UiTheme {
    UiTheme {
        background: Color::rgba(0.075, 0.071, 0.102, 1.0),
        surface: Color::rgba(0.118, 0.114, 0.157, 1.0),
        elevated: Color::rgba(0.184, 0.176, 0.243, 1.0),
        border: Color::rgba(0.212, 0.200, 0.282, 1.0),
        text: Color::rgba(0.941, 0.933, 0.973, 1.0),
        muted: Color::rgba(0.635, 0.616, 0.722, 1.0),
        accent: Color::rgba(0.784, 0.439, 0.227, 1.0),
        on_accent: Color::rgba(1.0, 1.0, 1.0, 1.0),
        danger: Color::rgba(1.0, 0.48, 0.50, 1.0),
        success: Color::rgba(0.482, 0.831, 0.627, 1.0),
        hover: Color::rgba(0.220, 0.208, 0.290, 1.0),
        selection: Color::rgba(0.784, 0.439, 0.227, 0.28),
        metrics: ThemeMetrics {
            body_scale: Some(0.15),
            caption_scale: Some(0.13),
            heading_scale: Some(0.19),
            title_scale: Some(0.24),
            font_size: Some(96.0),
            font_height_ratio: None,
            corner_radius: Some(6.0),
            popup_radius: Some(12.0),
            card_radius: Some(10.0),
            card_inset: Some(8.0),
            row_height: Some(28.0),
            pane_header_height: Some(28.0),
            spacing: Some(6.0),
            toggle_size: Some(18.0),
            button_padding: Some(horizon_core::Insets::new(12.0, 7.0, 12.0, 7.0)),
            progress_inset: Some(horizon_core::Insets::new(3.0, 3.0, 3.0, 3.0)),
            icon_scale: None,
            icon_blink: None,
            progress_fill_over_frame: None,
            smooth: None,
            syntax: *SOLSTICE_SYNTAX,
            colors: ThemeColors {
                control_text: Some(Color::rgba(0.96, 0.95, 0.98, 1.0)),
                bar_text: Some(Color::rgba(1.0, 1.0, 1.0, 1.0)),
                text_shadow: Some(Color::rgba(0.0, 0.0, 0.0, 0.0)),
                highlight: Some(Color::rgba(0.855, 0.522, 0.302, 1.0)),
                disabled_tint: Some(Color::rgba(1.0, 1.0, 1.0, 0.56)),
                icon_label: Some(Color::rgba(0.925, 0.914, 0.949, 1.0)),
                track: Some(Color::rgba(0.078, 0.075, 0.102, 1.0)),
                link: Some(Color::rgba(0.855, 0.522, 0.302, 1.0)),
                warning: Some(Color::rgba(1.0, 0.80, 0.34, 1.0)),
                info: Some(Color::rgba(0.38, 0.74, 1.0, 1.0)),
            },
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{AVAILABLE_THEMES, Theme};

    #[test]
    fn line_numbers_and_accent_buttons_read_in_every_theme() {
        for (key, _) in AVAILABLE_THEMES {
            let theme = Theme::by_name(key).expect("a shipped theme loads");
            let mut ui = *theme.ui_theme();
            ui.surface = ui.surface.with_alpha(1.0);
            let faint = contrast_ratio(ui.text_faint(), ui.background.with_alpha(1.0));
            assert!(
                faint >= READABLE_CONTRAST,
                "{key}: line numbers {faint:.2}:1"
            );
            let (fill, ink) = accent_fill_and_ink(&ui);
            let button = contrast_ratio(ink, fill);
            assert!(
                button >= READABLE_CONTRAST,
                "{key}: accent button {button:.2}:1"
            );
        }
    }

    #[test]
    fn a_theme_that_already_reads_keeps_its_muted_colour() {
        let mut theme = solstice_default_ui_theme();
        theme.muted = theme.text;
        assert_eq!(with_readable_quiet_text(theme).muted, theme.text);
    }
}
