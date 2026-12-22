//! One clickable piece of the breadcrumbs row, painted by hand so the file's own piece can be
//! semibold and carry its language badge (a Devicon logo, or the tinted file glyph), which the
//! flat `Button` cannot do.
//!
//! A piece shows a `5 px`-rounded `rgba(255, 255, 255, 0.06)` pill while the pointer is on it, has
//! the pointer cursor, and emits [`Action::Pressed`] on a click, as the button it replaces did.

use glam::Vec2;
use horizon_core::{Color, Rect};
use horizon_graphics::Font;
use horizon_input::{Event, InputEvent, MouseButton, Phase};
use horizon_ui::{Action, Cursor, EventCtx, Paint, Widget};

/// Room each side of the words.
const SIDE_PAD: f32 = 8.0;
/// The glyph in front of the words, and the gap after it.
const GLYPH_PX: f32 = 12.0;
const GLYPH_GAP: f32 = 6.0;
/// Corner radius of the hover pill.
const PILL_RADIUS: f32 = 5.0;

/// The glyph in front of a piece.
#[derive(Debug, Clone)]
pub(super) enum Glyph {
    /// A Codicon by name (a symbol's, or the plain file).
    Codicon(&'static str, Option<Color>),
    /// A language logo of the Devicon font, with its colour.
    Devicon(char, Color),
}

/// A breadcrumb: an optional glyph and a name; the active file's is semibold.
pub(super) struct CrumbPiece {
    text: String,
    glyph: Option<Glyph>,
    active: bool,
    px: f32,
}

impl CrumbPiece {
    pub(super) fn new(text: &str, glyph: Option<Glyph>, active: bool, px: f32) -> Self {
        Self {
            text: text.to_owned(),
            glyph,
            active,
            px,
        }
    }

    fn face(&self, font: &Font) -> Font {
        if self.active {
            font.semibold()
        } else {
            font.clone()
        }
    }

    /// The width the piece wants: the words, the glyph and its gap, and the room each side.
    pub(super) fn width(&self, font: &Font) -> f32 {
        let glyph = if self.glyph.is_some() {
            GLYPH_PX + GLYPH_GAP
        } else {
            0.0
        };
        (self.face(font).measure(&self.text, self.px).x + SIDE_PAD * 2.0 + glyph).ceil()
    }
}

impl Widget for CrumbPiece {
    fn measure(&self, font: &Font, _available: Vec2) -> Vec2 {
        Vec2::new(self.width(font), 22.0)
    }

    fn cursor(&self, _bounds: Rect, _point: Vec2) -> Option<Cursor> {
        Some(Cursor::Pointer)
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let b = ctx.bounds;
        let theme = ctx.theme;
        if ctx.hovered || ctx.pressed {
            let alpha = if ctx.pressed { 0.10 } else { 0.06 };
            ctx.canvas
                .rounded_rect(b, PILL_RADIUS, Color::rgba(1.0, 1.0, 1.0, alpha));
        }
        let ink = if self.active || ctx.hovered {
            theme.text
        } else {
            theme.muted
        };
        let mut x = b.x + SIDE_PAD;
        if let Some(glyph) = &self.glyph {
            let (font, ch, color) = match glyph {
                Glyph::Codicon(name, tint) => match crate::theme::icon_char(name) {
                    Some(ch) => (Font::icons(), ch, tint.unwrap_or(ink)),
                    None => (Font::icons(), '\0', ink),
                },
                Glyph::Devicon(ch, color) => (Font::devicons(), *ch, *color),
            };
            if ch != '\0' {
                let mut buf = [0u8; 4];
                let text = ch.encode_utf8(&mut buf);
                let gw = font.measure(text, GLYPH_PX).x;
                let gx = (x + (GLYPH_PX - gw) * 0.5).round();
                let y = (b.y + (b.height - font.line_height(GLYPH_PX)) * 0.5).round();
                ctx.canvas
                    .text(&font, text, Vec2::new(gx, y), GLYPH_PX, color);
            }
            x += GLYPH_PX + GLYPH_GAP;
        }
        let face = self.face(ctx.font);
        let y = (b.y + (b.height - face.line_height(self.px)) * 0.5).round();
        ctx.canvas
            .text(&face, &self.text, Vec2::new(x.round(), y), self.px, ink);
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        let InputEvent::Pointer(p) = &event.event else {
            return;
        };
        if p.button != MouseButton::Left || !ctx.enabled {
            return;
        }
        let over = ctx.bounds.contains(p.position);
        match p.phase {
            Phase::Down if over => {
                ctx.capture();
                ctx.consume();
                ctx.redraw();
            }
            Phase::Up if over => {
                ctx.release();
                ctx.emit(Action::Pressed);
                ctx.consume();
                ctx.redraw();
            }
            Phase::Up | Phase::Cancel if ctx.pressed => {
                ctx.release();
                ctx.redraw();
            }
            _ => {}
        }
    }
}

/// The `›` between two crumbs: a `chevron-right` Codicon, `12 px`, dim. It is passive: the pointer
/// goes through it to what is behind.
pub(super) struct CrumbSeparator;

impl Widget for CrumbSeparator {
    fn measure(&self, _font: &Font, _available: Vec2) -> Vec2 {
        Vec2::new(20.0, 22.0)
    }

    fn hit_test_visible(&self) -> bool {
        false
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let b = ctx.bounds;
        let Some(ch) = crate::theme::icon_char("chevron-right") else {
            return;
        };
        let icons = Font::icons();
        let px = 12.0;
        let mut buf = [0u8; 4];
        let text = ch.encode_utf8(&mut buf);
        let w = icons.measure(text, px).x;
        let pos = Vec2::new(
            (b.x + (b.width - w) * 0.5).round(),
            (b.y + (b.height - icons.line_height(px)) * 0.5).round(),
        );
        ctx.canvas
            .text(&icons, text, pos, px, ctx.theme.muted.with_alpha(0.65));
    }
}

/// The breadcrumb bar's ground: the editor's background and a `1 px` hairline along the bottom.
pub(super) struct CrumbGround;

impl Widget for CrumbGround {
    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        available
    }

    fn hit_test_visible(&self) -> bool {
        false
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let b = ctx.bounds;
        ctx.canvas.fill_rect(b, ctx.theme.background);
        ctx.canvas.fill_rect(
            Rect::new(b.x, b.bottom() - 1.0, b.width, 1.0),
            Color::rgba(1.0, 1.0, 1.0, 0.05),
        );
    }
}
