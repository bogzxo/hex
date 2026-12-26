//! Two versions of an image, to see what changed: beside each other, wiped over each other, or with the pixels that
//! differ marked. Both are zoomed and moved together, and a pixel of one is always where that pixel is in the other.

use std::path::PathBuf;

use glam::Vec2;
use horizon_core::{Color, Rect};
use horizon_graphics::{Canvas, Filter, Font, Image};
use horizon_input::{Event, InputEvent, Key, MouseButton, Phase};
use horizon_ui::{Action, Cursor, EventCtx, Paint, Widget};

use super::picture::{
    DOUBLE_CLICK_SECONDS, DOUBLE_CLICK_SLOP, GRID_FROM_ZOOM, HUD_MARGIN, LoadedPicture, PictureTransform, SMOOTH_FROM,
    VIEW_PADDING, file_size_text, look_round, paint_checkerboard, paint_pixel_grid, paint_wipe, room_in, wheel_zoom,
};

/// Two images of more pixels than this together aren't compared pixel by pixel.
const MOST_COMPARED: u64 = 1 << 26;
/// How near the pointer has to be to the line between two versions to take hold of it.
const WIPE_REACH: f32 = 10.0;
/// The space between two versions that stand beside each other.
const GAP: f32 = 1.0;
/// How much is seen of what stayed the same while the differences are marked.
const UNCHANGED: f32 = 0.3;

/// How two versions of an image are looked at.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PairMode {
    #[default]
    SideBySide,
    /// The second one over the first one, from a line on that can be moved.
    Swipe,
    /// The pixels that differ, over what stayed the same.
    Difference,
}

/// The bytes of one version of a file, and what that version is called.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    /// The file, which says what kind of image it is.
    pub path: PathBuf,
    pub caption: String,
    /// `None` when there is no such file in this version.
    pub bytes: Option<Vec<u8>>,
}

/// One version of an image that was read.
struct Side {
    caption: String,
    /// Why there is nothing to see when it couldn't be read.
    picture: Option<Result<LoadedPicture, String>>,
}

impl Side {
    fn read(version: &Version) -> Self {
        let picture = version.bytes.as_deref().map(|bytes| {
            if bytes.starts_with(b"version https://git-lfs.") {
                return Err("This version is stored in Git LFS and isn't on this PC.".to_owned());
            }
            LoadedPicture::from_bytes(&version.path, bytes, None).map_err(|why| why.to_string())
        });
        Self { caption: version.caption.clone(), picture }
    }

    fn image(&self) -> Option<&LoadedPicture> {
        self.picture.as_ref()?.as_ref().ok()
    }

    fn size(&self) -> Vec2 {
        self.image().map_or(Vec2::ZERO, |it| Vec2::new(it.width as f32, it.height as f32))
    }

    /// `Index · 64 × 64 · 3.4 KB`.
    fn line(&self) -> String {
        match self.image() {
            Some(it) => format!("{} · {} × {} · {}", self.caption, it.width, it.height, file_size_text(it.bytes)),
            None => self.caption.clone(),
        }
    }
}

/// The pixels that differ, as an image in white that is as strong as they do.
struct Marks {
    image: Image,
    differ: u64,
    of: u64,
}

impl Marks {
    fn between(before: &Image, after: &Image) -> Option<Self> {
        let (width, height) = (before.width().max(after.width()), before.height().max(after.height()));
        let of = u64::from(width) * u64::from(height);
        if of > MOST_COMPARED {
            return None;
        }
        let images = [(before, before.rgba()), (after, after.rgba())];
        let row_of = |side: usize, y: u32| {
            let (image, pixels) = &images[side];
            let row = image.width() as usize * 4;
            if y < image.height() { &pixels[y as usize * row..][..row] } else { &[] }
        };
        let mut marks = vec![0; of as usize * 4];
        let mut differ = 0;
        for (y, out) in (0..height).zip(marks.chunks_exact_mut(width as usize * 4)) {
            let (old, new) = (row_of(0, y), row_of(1, y));
            if old == new {
                continue;
            }
            for (x, out) in out.chunks_exact_mut(4).enumerate() {
                let strength = match (old.get(x * 4..x * 4 + 4), new.get(x * 4..x * 4 + 4)) {
                    // The color of what is transparent is nobody's business.
                    (Some(old), Some(new)) if old[3] == 0 && new[3] == 0 => 0,
                    (Some(old), Some(new)) => old.iter().zip(new).map(|(old, new)| old.abs_diff(*new)).max().unwrap_or(0),
                    (None, None) => 0,
                    _ => u8::MAX,
                };
                if strength > 0 {
                    differ += 1;
                    out.copy_from_slice(&[255, 255, 255, 120 + (u16::from(strength) * 135 / 255) as u8]);
                }
            }
        }
        let filter = if width.max(height) > SMOOTH_FROM { Filter::Linear } else { Filter::Nearest };
        Some(Self { image: Image::from_rgba(width, height, marks, filter).ok()?, differ, of })
    }

    fn line(&self) -> String {
        match self.differ {
            0 => "All pixels are the same".to_owned(),
            1 => "1 pixel differs".to_owned(),
            differ => {
                let part = differ as f64 * 100.0 / self.of as f64;
                let part = if part < 0.1 { "less than 0.1".to_owned() } else { format!("{part:.1}") };
                format!("{differ} pixels differ, {part} %")
            }
        }
    }
}

/// Both versions of an image, read and compared. That takes a while for large ones, so it's done beside the window.
pub struct PicturePair {
    sides: [Side; 2],
    marks: Option<Marks>,
}

impl PicturePair {
    pub fn read(versions: &[Version; 2]) -> Self {
        let sides = versions.each_ref().map(Side::read);
        let marks = match (sides[0].image(), sides[1].image()) {
            (Some(before), Some(after)) => Marks::between(&before.image, &after.image),
            _ => None,
        };
        Self { sides, marks }
    }

    /// Which version there is when there is only one.
    fn only(&self) -> Option<usize> {
        match (&self.sides[0].picture, &self.sides[1].picture) {
            (Some(_), Some(_)) => None,
            (Some(_), None) => Some(0),
            (None, _) => Some(1),
        }
    }

    /// The room that both of them need.
    fn extent(&self) -> Vec2 {
        self.sides[0].size().max(self.sides[1].size())
    }
}

/// Two versions of an image to look at closely.
pub struct PairView {
    pair: Option<PicturePair>,
    mode: PairMode,
    transform: PictureTransform,
    /// Where the line of [`PairMode::Swipe`] is, as a part of the width.
    wipe: f32,
    is_wiping: bool,
    drag_last: Option<Vec2>,
    last_down: Option<(f64, Vec2)>,
    pub checkerboard: bool,
    pub pixel_grid: bool,
    pub checker_colors: (Color, Color),
    pub info_px: f32,
}

impl Default for PairView {
    fn default() -> Self {
        Self {
            pair: None,
            mode: PairMode::default(),
            transform: PictureTransform::new(),
            wipe: 0.5,
            is_wiping: false,
            drag_last: None,
            last_down: None,
            checkerboard: false,
            pixel_grid: true,
            checker_colors: (Color::WHITE, Color::WHITE),
            info_px: 12.0,
        }
    }
}

impl PairView {
    /// Shows `pair`. The zoom and the way it's looked at stay, because it may be the same image after a change.
    pub fn set_pair(&mut self, pair: PicturePair) {
        self.pair = Some(pair);
    }

    /// Whether there are two versions, so that there is a choice of how to look at them.
    pub fn has_two(&self) -> bool {
        self.pair.as_ref().is_some_and(|pair| pair.only().is_none())
    }

    pub const fn mode(&self) -> PairMode {
        self.mode
    }

    pub fn set_mode(&mut self, mode: PairMode) {
        self.mode = mode;
    }

    pub fn fit(&mut self) {
        self.transform.fit();
    }

    pub fn actual(&mut self) {
        self.transform.actual();
    }

    pub fn zoom_by(&mut self, bounds: Rect, factor: f32) {
        self.transform.zoom_by(factor, None, self.extent(), self.room(bounds));
    }

    fn extent(&self) -> Vec2 {
        self.pair.as_ref().map_or(Vec2::ZERO, PicturePair::extent)
    }

    /// Whether the versions stand beside each other. One alone gets all the room.
    fn is_beside(&self) -> bool {
        self.mode == PairMode::SideBySide && self.has_two()
    }

    /// The parts of the view that a version is shown in.
    fn parts(&self, bounds: Rect) -> [Rect; 2] {
        if !self.is_beside() {
            return [bounds, bounds];
        }
        let width = ((bounds.width - GAP) * 0.5).max(0.0);
        let part = |x| Rect::new(x, bounds.y, width, bounds.height);
        [part(bounds.x), part(bounds.right() - width)]
    }

    fn room(&self, bounds: Rect) -> Vec2 {
        room_in(self.parts(bounds)[0], VIEW_PADDING).size()
    }

    /// Where both versions together are in `part`.
    fn frame(&self, part: Rect) -> Rect {
        self.transform.image_rect(self.extent(), room_in(part, VIEW_PADDING))
    }

    /// The size and the zoom for the status bar.
    pub fn info(&self, bounds: Rect) -> Option<String> {
        let pair = self.pair.as_ref()?;
        let sizes = pair.sides.each_ref().map(|side| side.image().map(|it| format!("{} × {}", it.width, it.height)));
        let sizes = match sizes {
            [Some(before), Some(after)] if before != after => format!("{before} → {after}"),
            [_, Some(size)] | [Some(size), None] => size,
            [None, None] => return None,
        };
        Some(format!("{sizes}   {}%", self.transform.percent(pair.extent(), self.room(bounds))))
    }

    fn wipe_at(&self, bounds: Rect) -> Option<f32> {
        let frame = self.frame(bounds);
        (self.mode == PairMode::Swipe && self.has_two()).then(|| frame.x + frame.width * self.wipe)
    }

    fn holds_wipe(&self, bounds: Rect, point: Vec2) -> bool {
        self.wipe_at(bounds).is_some_and(|x| (point.x - x).abs() <= WIPE_REACH && bounds.contains(point))
    }

    fn zoom_at(&mut self, bounds: Rect, factor: f32, pointer: Vec2) {
        let part = self.parts(bounds).into_iter().find(|part| part.contains(pointer));
        let around = part.map(|part| pointer - part.center());
        self.transform.zoom_by(factor, around, self.extent(), self.room(bounds));
    }

    /// Paints one version where it belongs in `frame`, as far as `seen` shows.
    fn paint_side(&self, canvas: &mut Canvas, side: &Side, frame: Rect, seen: Rect, border: Color) {
        let Some(picture) = side.image() else {
            return;
        };
        let shown = frame.width / self.extent().x.max(1.0);
        let rect = Rect::from_min_size(frame.min(), side.size() * shown);
        canvas.clipped(seen, |canvas| {
            if self.checkerboard {
                paint_checkerboard(canvas, rect, seen, self.checker_colors);
            }
            canvas.image(&picture.image, rect, Color::WHITE);
            canvas.stroke_rect(rect, 0.0, 1.0, border);
            if self.pixel_grid && shown >= GRID_FROM_ZOOM {
                paint_pixel_grid(canvas, rect, seen, shown, side.size());
            }
        });
    }

    /// A line of text on a card in a lower corner of `part`.
    fn paint_card(&self, ctx: &mut Paint<'_>, part: Rect, text: &str, is_right: bool) {
        let font = Font::ui();
        let height = font.line_height(self.info_px) + 12.0;
        let width = (font.measure(text, self.info_px).x + 20.0).min((part.width - 2.0 * HUD_MARGIN).max(0.0));
        let x = if is_right { part.right() - HUD_MARGIN - width } else { part.x + HUD_MARGIN };
        let card = Rect::new(x, part.bottom() - HUD_MARGIN - height, width, height);
        ctx.canvas.rounded_rect(card, 6.0, ctx.theme.elevated.with_alpha(0.92));
        ctx.canvas.stroke_rect(card, 6.0, 1.0, ctx.theme.border);
        let color = ctx.theme.text;
        ctx.canvas.clipped(card, |canvas| {
            let _ = canvas.text(&font, text, Vec2::new(card.x + 10.0, card.y + 6.0), self.info_px, color);
        });
    }

    fn paint_reason(&self, ctx: &mut Paint<'_>, part: Rect, why: &str) {
        let font = Font::ui();
        let size = font.measure(why, self.info_px);
        let at = Vec2::new((part.center().x - size.x * 0.5).max(part.x + HUD_MARGIN), part.center().y - size.y * 0.5);
        let color = ctx.theme.muted;
        ctx.canvas.clipped(part, |canvas| {
            let _ = canvas.text(&font, why, at.round(), self.info_px, color);
        });
    }

    fn changed(ctx: &mut EventCtx) {
        ctx.emit(Action::Changed);
        ctx.redraw();
        ctx.consume();
    }
}

impl Widget for PairView {
    fn measure(&self, _font: &Font, _available: Vec2) -> Vec2 {
        self.extent()
    }

    fn focusable(&self) -> bool {
        self.pair.is_some()
    }

    fn cursor(&self, bounds: Rect, point: Vec2) -> Option<Cursor> {
        self.pair.as_ref()?;
        Some(if self.is_wiping || self.drag_last.is_none() && self.holds_wipe(bounds, point) {
            Cursor::ResizeHorizontal
        } else if self.drag_last.is_some() {
            Cursor::Grabbing
        } else {
            Cursor::Grab
        })
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let bounds = ctx.bounds;
        if bounds.is_empty() {
            return;
        }
        ctx.canvas.fill_rect(bounds, ctx.theme.background);
        let Some(pair) = &self.pair else {
            self.paint_reason(ctx, bounds, "Reading both versions...");
            return;
        };
        let border = ctx.theme.border.with_alpha(0.7);
        let parts = self.parts(bounds);
        let alone = pair.only();
        let is_marked = alone.is_none() && self.mode == PairMode::Difference;
        let wipe = self.wipe_at(bounds);

        for (index, side) in pair.sides.iter().enumerate() {
            let part = parts[index];
            if alone.is_some_and(|only| only != index) || is_marked {
                continue;
            }
            let seen = match wipe {
                Some(x) if index == 0 => Rect::new(part.x, part.y, (x - part.x).clamp(0.0, part.width), part.height),
                Some(x) => {
                    let from = x.clamp(part.x, part.right());
                    Rect::new(from, part.y, part.right() - from, part.height)
                }
                None => part,
            };
            if !seen.is_empty() {
                self.paint_side(ctx.canvas, side, self.frame(part), seen, border);
            }
            if let Some(Err(why)) = &side.picture {
                self.paint_reason(ctx, if wipe.is_some() { seen } else { part }, why);
            }
        }
        if is_marked {
            self.paint_marks(ctx, pair, bounds);
        }
        if let Some(x) = wipe {
            let (frame, theme) = (self.frame(bounds), ctx.theme);
            ctx.canvas.clipped(bounds, |canvas| paint_wipe(canvas, theme, frame, x));
        }
        if self.is_beside() {
            ctx.canvas.fill_rect(Rect::new(parts[0].right(), bounds.y, GAP, bounds.height), ctx.theme.border);
        }

        if let Some(only) = alone {
            let what = if only == 1 { "New file" } else { "Deleted file" };
            self.paint_card(ctx, bounds, &format!("{what} · {}", pair.sides[only].line()), false);
        } else if is_marked {
            let line = pair.marks.as_ref().map(Marks::line);
            self.paint_card(ctx, bounds, line.as_deref().unwrap_or("These versions can't be compared"), false);
        } else {
            self.paint_card(ctx, parts[0], &pair.sides[0].line(), false);
            self.paint_card(ctx, parts[1], &pair.sides[1].line(), wipe.is_some());
        }
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        if self.pair.is_none() || !ctx.enabled {
            return;
        }
        let bounds = ctx.bounds;
        match &event.event {
            InputEvent::Scroll(scroll) if bounds.contains(event.mouse) => {
                if let Some(factor) = wheel_zoom(scroll, bounds.size()) {
                    self.zoom_at(bounds, factor, event.mouse);
                    Self::changed(ctx);
                }
            }
            InputEvent::Magnify(amount) if bounds.contains(event.mouse) => {
                self.zoom_at(bounds, (1.0 + *amount).clamp(0.25, 4.0), event.mouse);
                Self::changed(ctx);
            }
            InputEvent::SmartMagnify if bounds.contains(event.mouse) => {
                self.transform.smart_zoom();
                Self::changed(ctx);
            }
            InputEvent::Pointer(p) => match p.phase {
                Phase::Down
                    if matches!(p.button, MouseButton::Left | MouseButton::Middle) && bounds.contains(p.position) =>
                {
                    ctx.focus();
                    ctx.capture();
                    ctx.consume();
                    if self.holds_wipe(bounds, p.position) {
                        self.is_wiping = true;
                        return;
                    }
                    let is_second = self.last_down.is_some_and(|(time, at)| {
                        event.time - time < DOUBLE_CLICK_SECONDS && at.distance(p.position) < DOUBLE_CLICK_SLOP
                    });
                    if is_second {
                        self.last_down = None;
                        self.transform.smart_zoom();
                        Self::changed(ctx);
                        return;
                    }
                    self.last_down = Some((event.time, p.position));
                    self.drag_last = Some(p.position);
                }
                Phase::Move if self.is_wiping => {
                    let frame = self.frame(bounds);
                    self.wipe = ((p.position.x - frame.x) / frame.width.max(1.0)).clamp(0.0, 1.0);
                    Self::changed(ctx);
                }
                Phase::Move => {
                    if let Some(last) = self.drag_last {
                        self.transform.pan_by(p.position - last);
                        self.drag_last = Some(p.position);
                        Self::changed(ctx);
                    }
                }
                Phase::Up | Phase::Cancel if self.is_wiping || self.drag_last.is_some() => {
                    self.is_wiping = false;
                    self.drag_last = None;
                    ctx.release();
                    ctx.redraw();
                }
                _ => {}
            },
            InputEvent::Key { key, down: true, .. }
                if ctx.focused && !event.modifiers.primary() && !event.modifiers.alt =>
            {
                let (extent, room) = (self.extent(), self.room(bounds));
                match key {
                    _ if look_round(&mut self.transform, key, extent, room) => {}
                    Key::S => self.mode = PairMode::SideBySide,
                    Key::W => self.mode = PairMode::Swipe,
                    Key::D => self.mode = PairMode::Difference,
                    Key::B => self.checkerboard = !self.checkerboard,
                    Key::G => self.pixel_grid = !self.pixel_grid,
                    _ => return,
                }
                Self::changed(ctx);
            }
            _ => {}
        }
    }
}

impl PairView {
    /// What stayed the same is dim, and what differs is in the red of the theme.
    fn paint_marks(&self, ctx: &mut Paint<'_>, pair: &PicturePair, bounds: Rect) {
        let (frame, color) = (self.frame(bounds), ctx.theme.danger);
        let shown = frame.width / self.extent().x.max(1.0);
        let below = pair.sides.iter().rev().find_map(|side| Some((side.image()?, side.size())));
        ctx.canvas.clipped(bounds, |canvas| {
            if let Some((picture, size)) = below {
                let rect = Rect::from_min_size(frame.min(), size * shown);
                canvas.image(&picture.image, rect, Color::WHITE.with_alpha(UNCHANGED));
            }
            if let Some(marks) = &pair.marks {
                canvas.image(&marks.image, frame, color);
            }
            canvas.stroke_rect(frame, 0.0, 1.0, ctx.theme.border.with_alpha(0.7));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hidl_project::model::game2d::png::encode as png;

    fn version(caption: &str, bytes: Option<Vec<u8>>) -> Version {
        Version { path: PathBuf::from("a.png"), caption: caption.to_owned(), bytes }
    }

    fn pair(before: Option<Vec<u8>>, after: Option<Vec<u8>>) -> PicturePair {
        PicturePair::read(&[version("Index", before), version("Working Tree", after)])
    }

    const RED: [u8; 4] = [200, 0, 0, 255];
    const CLEAR: [u8; 4] = [9, 9, 9, 0];

    #[test]
    fn the_pixels_that_differ_are_counted_and_a_larger_version_differs_where_it_is_larger() {
        let red = || Some(png(4, 4, |_, _| RED));
        let marks = |after| pair(red(), Some(after)).marks.expect("two images");
        assert_eq!(marks(png(4, 4, |_, _| RED)).line(), "All pixels are the same");
        assert_eq!(marks(png(4, 4, |x, y| if (x, y) == (1, 2) { [201, 0, 0, 255] } else { RED })).line(), "1 pixel differs");
        assert_eq!(marks(png(4, 6, |_, _| RED)).line(), "8 pixels differ, 33.3 %");

        // The color behind what is transparent isn't seen, so another one is no difference.
        let clear = |shade| Some(png(2, 2, move |_, _| if shade { CLEAR } else { [0; 4] }));
        assert_eq!(pair(clear(true), clear(false)).marks.expect("two images").differ, 0);
    }

    #[test]
    fn a_version_that_is_missing_or_cannot_be_read_says_so() {
        let red = || Some(png(4, 2, |_, _| RED));
        assert_eq!((pair(None, red()).only(), pair(red(), None).only(), pair(red(), red()).only()), (Some(1), Some(0), None));
        assert_eq!(pair(None, red()).sides[1].line(), format!("Working Tree · 4 × 2 · {} B", red().unwrap().len()));

        let pointer = b"version https://git-lfs.github.com/spec/v1\noid sha256:0\nsize 1\n".to_vec();
        for (bytes, part) in [(pointer, "Git LFS"), (b"no image".to_vec(), "could not be read")] {
            let pair = pair(red(), Some(bytes));
            let Some(Err(why)) = &pair.sides[1].picture else { panic!("no image") };
            assert!(why.contains(part), "{why}");
            assert!(pair.marks.is_none() && pair.only().is_none());
        }
    }

    #[test]
    fn a_pixel_is_at_the_same_place_in_both_versions() {
        let mut view = PairView::default();
        view.set_pair(pair(Some(png(4, 4, |_, _| RED)), Some(png(8, 4, |_, _| RED))));
        let bounds = Rect::new(10.0, 20.0, 401.0, 300.0);
        let [left, right] = view.parts(bounds);
        assert_eq!((left.width, right.x - left.right(), right.right()), (200.0, GAP, bounds.right()));
        view.zoom_at(bounds, 4.0, Vec2::new(40.0, 60.0));
        assert_eq!(view.frame(right).min() - view.frame(left).min(), right.min() - left.min());
        assert_eq!(view.info(bounds).as_deref(), Some("4 × 4 → 8 × 4   400%"));

        // Alone or over each other they get all the room.
        view.set_mode(PairMode::Swipe);
        assert_eq!(view.parts(bounds), [bounds, bounds]);
        assert!(view.wipe_at(bounds).is_some());
        view.set_pair(pair(None, Some(png(8, 4, |_, _| RED))));
        view.set_mode(PairMode::SideBySide);
        assert_eq!(view.parts(bounds), [bounds, bounds]);
        assert_eq!(view.info(bounds).as_deref(), Some("8 × 4   400%"));
    }
}
