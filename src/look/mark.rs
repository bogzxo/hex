//! The mark of Hex, the sun over the water. Every drawing of it is in one file, made by `packaging/mark.py`.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, PoisonError};

use glam::Vec2;
use horizon::desktop::icon_frame;
use horizon_core::{Color, Rect};
use horizon_graphics::{Canvas, Filter, Font, Image};
use horizon_input::{Event, InputEvent, MouseButton, Phase};
use horizon_ui::{Action, Cursor, EventCtx, Paint, Widget};

/// An icon file of Windows with a drawing for each size. The program and its windows have the same one.
pub const FILE: &[u8] = include_bytes!("../../assets/mark/hexrs.ico");

/// The drawing for a width in pixels, the next larger one if there is none.
fn drawing(pixels: u32) -> Image {
    static DRAWINGS: LazyLock<Mutex<HashMap<u32, Image>>> = LazyLock::new(Mutex::default);
    let mut drawings = DRAWINGS.lock().unwrap_or_else(PoisonError::into_inner);
    let read = || {
        let frame = icon_frame(FILE, pixels).expect("the mark is an icon file");
        Image::decode(frame, Filter::Linear).expect("its drawings are PNG files")
    };
    drawings.entry(pixels).or_insert_with(read).clone()
}

/// The mark for a place that is so many pixels of the display wide.
pub fn image(pixels: f32) -> Image {
    drawing(pixels.round().max(1.0) as u32)
}

/// Paints the mark into the middle of `area`, on whole pixels, so that its lines are sharp.
pub fn paint(canvas: &mut Canvas, area: Rect, opacity: f32) {
    let scale = canvas.pixel_scale();
    let pixels = (area.width.min(area.height) * scale).round().max(1.0);
    let side = Vec2::splat(pixels / scale);
    let corner = ((area.center() - side * 0.5) * scale).round() / scale;
    canvas.image(&drawing(pixels as u32), Rect::from_min_size(corner, side), Color::WHITE.with_alpha(opacity));
}

/// The mark as a widget of its own.
#[derive(Default)]
pub struct Mark {
    /// Whether a press on it is for something, and says [`Action::Pressed`].
    pub opens: bool,
}

impl Widget for Mark {
    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        available
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        paint(ctx.canvas, ctx.bounds, 1.0);
    }

    fn hit_test_visible(&self) -> bool {
        self.opens
    }

    fn leaves_focus(&self) -> bool {
        true
    }

    fn cursor(&self, _bounds: Rect, _point: Vec2) -> Option<Cursor> {
        self.opens.then_some(Cursor::Pointer)
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        if let InputEvent::Pointer(pointer) = &event.event
            && pointer.phase == Phase::Down
            && pointer.button == MouseButton::Left
            && ctx.bounds.contains(pointer.position)
        {
            ctx.emit(Action::Pressed);
            ctx.consume();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_title_bar_the_taskbar_and_the_welcome_screen_find_their_own_size() {
        // 16, 24 and 64 at 100, 125, 150 and 200 %.
        for pixels in [16, 20, 24, 32, 30, 36, 48, 64, 96, 128] {
            assert_eq!(drawing(pixels).size(), Vec2::splat(pixels as f32), "{pixels} px");
        }
        assert_eq!(drawing(22).size(), Vec2::splat(24.0), "the next larger one");
    }
}
