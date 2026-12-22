//! The picture that travels when the same document changes workspace: the file's icon leaves
//! the editor tab and becomes the thing in the Engine viewport, and back again.

use std::path::{Path, PathBuf};

use horizon_core::Rect;
use horizon_ui::{Paint, Widget};

use super::thumbs::{self, Thumb};

/// How long the picture travels, in seconds.
pub(crate) const MORPH_SECS: f32 = 0.2;

/// What the Engine view has of a document's picture so far.
pub(crate) struct Picture(pub(super) Thumb);

pub(crate) struct MorphPicture {
    path: PathBuf,
    thumb: Thumb,
    /// How much of the picture has taken the icon's place, from 0 to 1.
    shown: f32,
}

impl MorphPicture {
    pub(crate) fn new(path: &Path) -> Self {
        Self {
            path: path.to_owned(),
            thumb: Thumb::Icon,
            shown: 0.0,
        }
    }

    /// The picture, once the thumbnails have it.
    pub(crate) fn set_picture(&mut self, picture: Option<Picture>) {
        if let Some(Picture(thumb @ Thumb::Ready(_))) = picture {
            self.thumb = thumb;
        }
    }

    pub(crate) fn set_shown(&mut self, shown: f32) {
        self.shown = shown.clamp(0.0, 1.0);
    }

    pub(crate) fn has_picture(&self) -> bool {
        matches!(self.thumb, Thumb::Ready(_))
    }
}

/// Where the picture is `t` of the way from `from` to `to`.
pub(crate) fn travel(from: Rect, to: Rect, t: f32) -> Rect {
    let left = 1.0 - t.clamp(0.0, 1.0);
    let eased = 1.0 - left * left * left;
    Rect::from_min_size(
        from.min().lerp(to.min(), eased),
        from.size().lerp(to.size(), eased),
    )
}

impl Widget for MorphPicture {
    fn hit_test_visible(&self) -> bool {
        false
    }

    fn measure(&self, _font: &horizon_graphics::Font, available: glam::Vec2) -> glam::Vec2 {
        available
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let picture = if self.has_picture() { self.shown } else { 0.0 };
        if picture < 1.0 {
            thumbs::paint(
                ctx.canvas,
                ctx.theme,
                ctx.font,
                ctx.bounds,
                &Thumb::Icon,
                &self.path,
                false,
                1.0 - picture,
            );
        }
        if picture > 0.0 {
            thumbs::paint(
                ctx.canvas,
                ctx.theme,
                ctx.font,
                ctx.bounds,
                &self.thumb,
                &self.path,
                false,
                picture,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_picture_goes_from_one_place_to_the_other() {
        let from = Rect::new(10.0, 20.0, 16.0, 16.0);
        let to = Rect::new(300.0, 200.0, 64.0, 64.0);
        assert_eq!(travel(from, to, 0.0), from);
        assert_eq!(travel(from, to, 1.0), to);
        assert_eq!(travel(from, to, 7.0), to);
        let half = travel(from, to, 0.5);
        assert!(half.x > from.x && half.x < to.x);
        assert!(half.width > from.width && half.width < to.width);
    }
}
