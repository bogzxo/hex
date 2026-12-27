//! The image of a scene above what a chat has changed, with the switch that has Hex make it anew after each change.

use horizon_core::Color;
use horizon_graphics::{Canvas, Font};
use horizon_ui::look::{control, height, line, parts, space, text};

use super::{AgenticView, Hit, Rect, Theme};
use crate::agentic::steps::{LookFrom, Shot};

const FOLLOW: &str = "Follow the agent";
const OPEN: &str = "Open in Engine";
/// How high the image is at most, as a part of its width.
const TALLEST: f32 = 0.75;

/// What the scene looks like that the agent works on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewPreview {
    /// The newest image, and from where it was made. Before the first one there is only the switch.
    pub shot: Option<(Shot, LookFrom)>,
    /// Hex makes one itself when the agent has changed the scene.
    pub follows: bool,
}

impl AgenticView {
    /// How high it is in a column that is `wide`.
    pub(super) fn preview_high(&self, wide: f32) -> f32 {
        match self.snap.preview.as_ref().map(|preview| &preview.shot) {
            Some(Some((shot, _))) => {
                let [across, high] = shot.size.map(|side| side.max(1) as f32);
                (wide * (high / across).min(TALLEST)).round()
            }
            Some(None) => height::HEAD,
            None => 0.0,
        }
    }

    pub(super) fn paint_preview(&self, canvas: &mut Canvas, font: &Font, t: &Theme, area: Rect, hits: &mut Vec<(Rect, Hit)>) {
        let Some(preview) = &self.snap.preview else { return };
        let follows = |canvas: &mut Canvas, room: Rect| {
            let switch = parts::switch(canvas, t, room, Some(preview.follows), self.state(Hit::Follow));
            parts::word(canvas, font, Rect { width: (switch.x - room.x).max(0.0), ..room }, FOLLOW, text::SIDE, t.ink());
        };
        let Some((shot, look)) = &preview.shot else {
            follows(canvas, Rect::new(area.x + space::EDGE, area.y, (area.width - space::EDGE * 2.0).max(0.0), area.height));
            parts::rule(canvas, t, area.x, area.bottom() - line::THIN, area.width);
            hits.push((area, Hit::Follow));
            return;
        };

        // The one before stays until the new one is read, or it would blink at each change.
        let mut last = self.preview_image.borrow_mut();
        if let Some(image) = self.shots.get(&shot.file) {
            *last = Some((self.snap.selected_chat, image));
        }
        match &*last {
            Some((chat, image)) if *chat == self.snap.selected_chat => canvas.image(image, area, Color::WHITE),
            _ => canvas.fill_rect(area, t.field()),
        }

        let plate_wide = |said: &str| font.measure(said, text::SIDE).x + space::GAP * 2.0;
        let place = Rect::new(area.x + space::GAP, area.y + space::GAP, plate_wide(FOLLOW) + control::SWITCH[0] + space::GAP, height::BUTTON);
        parts::plate(canvas, t, place);
        follows(canvas, Rect::new(place.x + space::GAP, place.y, place.width - space::GAP * 2.0, place.height));
        hits.push((place, Hit::Follow));

        let face = parts::Face::text(OPEN);
        let wide = parts::button_width(font, face, parts::Variant::Secondary);
        let button = Rect::new(area.right() - space::GAP - wide, place.y, wide, height::BUTTON);
        if button.x > place.right() + space::GAP {
            parts::plate(canvas, t, button);
            parts::button(canvas, font, t, button, face, parts::Variant::Secondary, self.state(Hit::OpenPreview));
            hits.push((button, Hit::OpenPreview));
        }

        // What fills the image. In a low one it would lie on what it names.
        if let Some(entity) = look.entity.as_deref().filter(|_| area.height > height::HEAD * 3.0) {
            let wide = plate_wide(entity).min(area.width - space::GAP * 2.0);
            let plate = Rect::new(place.x, area.bottom() - space::GAP - height::BUTTON, wide, height::BUTTON);
            parts::plate(canvas, t, plate);
            parts::word(canvas, font, Rect::new(plate.x + space::GAP, plate.y, wide - space::GAP * 2.0 + line::THIN, plate.height), entity, text::SIDE, t.ink());
        }
    }
}
