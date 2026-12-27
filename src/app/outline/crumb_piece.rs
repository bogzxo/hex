//! The parts of the breadcrumbs row: a word that can be pressed, the arrow between two, and the ground they stand on, which says at
//! its right what is wrong in the file.

use glam::Vec2;
use horizon_core::Rect;
use horizon_graphics::Font;
use horizon_input::{Event, InputEvent, MouseButton, Phase};
use horizon_ui::{Action, Cursor, EventCtx, Paint, Widget};

use horizon_ui::look::{Icon, corner, height, icon, parts, space, text};
use horizon_ui::theme::Tone;

/// Room at each side of a word, so that it is easy to hit.
const PAD: f32 = space::TIGHT;

/// A folder, the file or a declaration. The last one is where the caret is.
pub(super) struct CrumbPiece {
    text: String,
    is_last: bool,
}

impl CrumbPiece {
    pub(super) fn new(text: &str, is_last: bool) -> Self {
        Self { text: text.to_owned(), is_last }
    }

    pub(super) fn width(&self, font: &Font) -> f32 {
        (font.measure(&self.text, text::SIDE).x + PAD * 2.0).ceil()
    }
}

impl Widget for CrumbPiece {
    fn measure(&self, font: &Font, _available: Vec2) -> Vec2 {
        Vec2::new(self.width(font), height::CHIP)
    }

    fn cursor(&self, _bounds: Rect, _point: Vec2) -> Option<Cursor> {
        Some(Cursor::Pointer)
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let (area, t) = (ctx.bounds, ctx.theme);
        let is_held = ctx.hovered || ctx.pressed;
        if is_held {
            ctx.canvas.rounded_rect(area, corner::FIELD, if ctx.pressed { t.filled() } else { t.hover });
        }
        let ink = if self.is_last || is_held { t.ink() } else { t.quiet() };
        let room = Rect::new(area.x + PAD, area.y, area.width, area.height);
        parts::word(ctx.canvas, ctx.font, room, &self.text, text::SIDE, ink);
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

/// The arrow between two of them. The pointer goes through it to what is behind.
pub(super) struct CrumbSeparator;

impl CrumbSeparator {
    pub(super) const WIDE: f32 = icon::ARROW;
}

impl Widget for CrumbSeparator {
    fn measure(&self, _font: &Font, _available: Vec2) -> Vec2 {
        Vec2::new(Self::WIDE, height::CHIP)
    }

    fn hit_test_visible(&self) -> bool {
        false
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        parts::sign(ctx.canvas, ctx.bounds, Icon::RIGHT, icon::ARROW, ctx.theme.quiet());
    }
}

/// What the row stands on.
#[derive(Default)]
pub(super) struct CrumbGround {
    /// Said at the right, as far as the words leave room for it.
    pub says: (String, Tone),
}

impl Widget for CrumbGround {
    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        available
    }

    fn hit_test_visible(&self) -> bool {
        false
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let (area, t) = (ctx.bounds, ctx.theme);
        ctx.canvas.fill_rect(area, t.window());
        let (says, tone) = &self.says;
        if !says.is_empty() {
            let room = Rect::new(area.x, area.y, area.width - space::EDGE, area.height);
            parts::word_at_end(ctx.canvas, ctx.font, room, says, text::SIDE, t.ink_of(*tone));
        }
    }
}
