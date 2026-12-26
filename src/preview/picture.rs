//! Local picture viewing: the pan / zoom / fit viewer and the picture-tab controller.
//!
//! Port of the picture tab of C# Hex (`Hex.Dawn/Documents/DawnScene.Images.cs`) and its viewer
//! `Hex.Shell/Pictures/HexPictureView*.cs`:
//!
//! * the whole picture is fitted at first, a small one at its own size, never enlarged;
//! * the wheel zooms round the pointer (a trackpad's fractions of a notch by that fraction of a
//!   step), `+` / `-` zoom round the middle of what is in sight, `0` goes back to fitted and `1` to
//!   one picture pixel per screen pixel, the arrow keys look round (40 px), a drag looks round, a
//!   double click or the trackpad's smart zoom goes between fitted and 1:1;
//! * zoom is 5 % to 3200 % in steps of 1.25;
//! * a picture of 512 px or less each way is drawn with nearest sampling so pixel art stays sharp,
//!   a bigger one smoothed;
//! * its size and zoom are said in the corner as `{width} × {height}   {zoom}%`;
//! * `R` turns the picture a quarter (C# `Turn`) and `C` zooms to cover the room (C# `Cover`).
//!
//! Beyond C#: a checkerboard behind transparent pictures (`B`), a grid between picture pixels from
//! 800 % zoom up (`G`), and the picture's format and file size in the corner.
//!
//! HDR pictures (`.hdr`, `.exr`, `.pfm`) keep their floating point pixels (see [`super::hdr`]):
//! `[` and `]` step the exposure a quarter stop (with Shift a whole stop), `\` puts it back to 0,
//! `T` cycles the tone map (Reinhard, ACES, Linear), and the colour, luminance and nits of the
//! pixel under the pointer are said in the corner. Not ported: false colour, the out-of-gamut
//! zebras and the split comparison with SDR.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use glam::Vec2;
use horizon_core::{Color, Origin, Rect};
use horizon_graphics::{Canvas, Filter, Font, Image};
use horizon_input::{Event, InputEvent, Key, MouseButton, NOTCH_POINTS, Phase, Scroll, ScrollUnit};
use horizon_layout::Style;
use horizon_ui::{Action, Cursor, EventCtx, Paint, Theme, Ui, Widget, WidgetId};

use super::PreviewEvent;
use super::hdr::{EV_STEP, EV_STOP, HdrBuffer, HdrProbe, Look, MAX_EV, MIN_EV, Tonemap};
use super::links::PreviewScope;

/// Most and least a picture is zoomed (C# `HexPictureView.MOST` / `LEAST`).
pub const MOST_ZOOM: f32 = 32.0;
/// See [`MOST_ZOOM`].
pub const LEAST_ZOOM: f32 = 0.05;
/// How much one step of `+`, `-` or a wheel notch zooms by.
pub const ZOOM_STEP: f32 = 1.25;
/// How far an arrow key moves the view.
pub const PAN_STEP: f32 = 40.0;
/// Bigger than this either way and a picture is drawn smoothed (`DawnScene.SMOOTH_FROM`).
pub const SMOOTH_FROM: u32 = 512;
/// The room kept round a picture in the viewer (`Padding = new UIEdges(24)`).
pub const VIEW_PADDING: f32 = 24.0;
/// The longest side a picture shown inside a Markdown page keeps (`MARKDOWN_IMAGE_MAX_EDGE`).
pub const MARKDOWN_IMAGE_MAX_EDGE: u32 = 2048;
/// Largest file that is read for a picture.
pub const MAX_PICTURE_BYTES: u64 = 256 * 1024 * 1024;
/// The action a [`PictureView`] sends when Escape is pressed and [`PictureView::close_on_escape`] is on.
pub const PICTURE_CLOSE: &str = "hex.preview.picture.close";

/// From this zoom up (800 %) the pixel grid is drawn between picture pixels.
pub const GRID_FROM_ZOOM: f32 = 8.0;
/// The side of a checkerboard square in screen pixels.
const CHECKER_CELL: f32 = 16.0;
/// Space between a HUD card or pill and the corner of the viewport.
pub(super) const HUD_MARGIN: f32 = 12.0;

pub(super) const DOUBLE_CLICK_SECONDS: f64 = 0.4;
pub(super) const DOUBLE_CLICK_SLOP: f32 = 6.0;

/// The kinds of picture that open as a picture rather than as text (`DawnScene.PictureKinds` and
/// the HDR formats).
pub const PICTURE_EXTENSIONS: [&str; 10] = [
    "png", "jpg", "jpeg", "bmp", "tga", "gif", "webp", "hdr", "exr", "pfm",
];

/// Whether a path names a picture the viewer shows (`DawnScene.IsPicture`).
#[must_use]
pub fn is_picture_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| PICTURE_EXTENSIONS.iter().any(|k| e.eq_ignore_ascii_case(k)))
}

/// Why a picture could not be shown.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PictureError {
    /// The extension is not one of [`PICTURE_EXTENSIONS`].
    #[error("'{0}' is not an image the viewer can show")]
    NotAPicture(String),
    /// The file is outside the document's folder and the authorised roots.
    #[error("'{0}' is outside the opened folders")]
    Outside(String),
    /// The file is bigger than [`MAX_PICTURE_BYTES`].
    #[error("'{name}' is {bytes} bytes, more than the {limit} the viewer reads")]
    TooLarge {
        name: String,
        bytes: u64,
        limit: u64,
    },
    /// The file could not be read or decoded.
    #[error("'{name}' could not be read: {problem}")]
    Unreadable { name: String, problem: String },
}

/// A decoded picture and what is known about its file.
#[derive(Debug, Clone)]
pub struct LoadedPicture {
    pub path: PathBuf,
    pub image: Image,
    /// The picture's own size in pixels (before any downscale for a Markdown page).
    pub width: u32,
    pub height: u32,
    /// The size of the file in bytes.
    pub bytes: u64,
    /// Whether the picture is drawn smoothed (bigger than [`SMOOTH_FROM`] either way).
    pub smooth: bool,
    /// The floating point pixels of an HDR picture (`.hdr`, `.exr`, `.pfm`), `None` otherwise.
    pub hdr: Option<Arc<HdrBuffer>>,
}

impl LoadedPicture {
    /// Opens a picture the user explicitly asked for (an explorer click, File > Open). `max_edge`
    /// shrinks bigger pictures, `None` keeps them whole.
    pub fn open(path: &Path, max_edge: Option<u32>) -> Result<Self, PictureError> {
        let name = file_name(path);
        if !is_picture_path(path) {
            return Err(PictureError::NotAPicture(name));
        }
        let bytes = std::fs::metadata(path)
            .map_err(|e| PictureError::Unreadable {
                name: name.clone(),
                problem: e.to_string(),
            })?
            .len();
        if bytes > MAX_PICTURE_BYTES {
            return Err(PictureError::TooLarge {
                name,
                bytes,
                limit: MAX_PICTURE_BYTES,
            });
        }
        let data = std::fs::read(path).map_err(|e| PictureError::Unreadable {
            name,
            problem: e.to_string(),
        })?;
        Self::from_bytes(path, &data, max_edge)
    }

    /// Reads the picture that `data` is, a version of a file that Git has for example. `path` only
    /// says what it is called and what kind of picture it is.
    pub fn from_bytes(path: &Path, data: &[u8], max_edge: Option<u32>) -> Result<Self, PictureError> {
        let name = file_name(path);
        let bytes = data.len() as u64;
        if bytes > MAX_PICTURE_BYTES {
            return Err(PictureError::TooLarge {
                name,
                bytes,
                limit: MAX_PICTURE_BYTES,
            });
        }
        let hdr = match HdrBuffer::from_bytes(path, data) {
            Some(Ok(buffer)) => Some(Arc::new(buffer)),
            // A float reader that fails leaves the engine's own picture decoder a go
            Some(Err(_)) | None => None,
        };
        let decoded = if let Some(buffer) = &hdr {
            let smooth = buffer.width() > SMOOTH_FROM || buffer.height() > SMOOTH_FROM;
            let filter = if smooth {
                Filter::Linear
            } else {
                Filter::Nearest
            };
            buffer.image(0.0, Tonemap::default(), filter)
        } else {
            Image::decode(data, Filter::Linear)
        }
        .map_err(|e| PictureError::Unreadable {
            name: name.clone(),
            problem: e.to_string(),
        })?;
        let (width, height) = (decoded.width(), decoded.height());
        let smooth = width > SMOOTH_FROM || height > SMOOTH_FROM;
        let image = match max_edge {
            Some(edge) if width.max(height) > edge => downscale(&decoded, edge, smooth),
            _ if !smooth => nearest_copy(&decoded),
            _ => Ok(decoded.clone()),
        }
        .map_err(|e| PictureError::Unreadable {
            name,
            problem: e.to_string(),
        })?;
        Ok(Self {
            path: path.to_path_buf(),
            image,
            width,
            height,
            bytes,
            smooth,
            hdr,
        })
    }

    /// Opens a picture that a document refers to, only when it lies inside `scope`.
    pub fn open_in_scope(
        path: &Path,
        scope: &PreviewScope,
        max_edge: Option<u32>,
    ) -> Result<Self, PictureError> {
        if !scope.allows(path) {
            return Err(PictureError::Outside(file_name(path)));
        }
        Self::open(path, max_edge)
    }

    /// `{width} × {height}   {zoom}%` (C# `images.info`).
    #[must_use]
    pub fn info_line(&self, zoom_percent: u32) -> String {
        info_line(self.width, self.height, zoom_percent)
    }

    /// The file format from the extension in capitals (`PNG`), empty without one.
    #[must_use]
    pub fn format(&self) -> String {
        format_name(&self.path)
    }
}

/// The file format from a path's extension in capitals (`jpeg` is `JPEG`).
#[must_use]
pub fn format_name(path: &Path) -> String {
    path.extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_uppercase)
        .unwrap_or_default()
}

/// A byte count as people read it: `812 B`, `3.4 KB`, `1.2 MB`.
#[must_use]
pub fn file_size_text(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}

/// A quarter turn clockwise of `image` (a copy, the same filter).
fn turned(image: &Image) -> Result<Image, horizon_graphics::ImageError> {
    let (w, h) = (image.width() as usize, image.height() as usize);
    let src = image.rgba();
    let mut out = vec![0u8; src.len()];
    // Source (x, y) lands at (h - 1 - y, x) in an image h wide and w tall
    for y in 0..h {
        for x in 0..w {
            let from = (y * w + x) * 4;
            let to = (x * h + (h - 1 - y)) * 4;
            out[to..to + 4].copy_from_slice(&src[from..from + 4]);
        }
    }
    Image::from_rgba(h as u32, w as u32, out, image.filter())
}

/// `{width} × {height}   {zoom}%`.
#[must_use]
pub fn info_line(width: u32, height: u32, zoom_percent: u32) -> String {
    format!("{width} × {height}   {zoom_percent}%")
}

fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

fn nearest_copy(image: &Image) -> Result<Image, horizon_graphics::ImageError> {
    Image::from_rgba(image.width(), image.height(), image.rgba(), Filter::Nearest)
}

/// Area-averaged shrink so the longest side is `max_edge`.
fn downscale(
    image: &Image,
    max_edge: u32,
    smooth: bool,
) -> Result<Image, horizon_graphics::ImageError> {
    let (sw, sh) = (image.width() as usize, image.height() as usize);
    let longest = sw.max(sh);
    let edge = max_edge.max(1) as usize;
    let scale = edge as f64 / longest as f64;
    let dw = ((sw as f64 * scale).round() as usize).clamp(1, sw);
    let dh = ((sh as f64 * scale).round() as usize).clamp(1, sh);
    let src = image.rgba();
    let mut out = vec![0u8; dw * dh * 4];
    for dy in 0..dh {
        let y0 = dy * sh / dh;
        let y1 = (((dy + 1) * sh).div_ceil(dh)).clamp(y0 + 1, sh);
        for dx in 0..dw {
            let x0 = dx * sw / dw;
            let x1 = (((dx + 1) * sw).div_ceil(dw)).clamp(x0 + 1, sw);
            // Colour weighted by alpha so a transparent edge does not bleed black
            let (mut r, mut g, mut b, mut a, mut n) = (0u64, 0u64, 0u64, 0u64, 0u64);
            for y in y0..y1 {
                for x in x0..x1 {
                    let at = (y * sw + x) * 4;
                    let alpha = u64::from(src[at + 3]);
                    r += u64::from(src[at]) * alpha;
                    g += u64::from(src[at + 1]) * alpha;
                    b += u64::from(src[at + 2]) * alpha;
                    a += alpha;
                    n += 1;
                }
            }
            let at = (dy * dw + dx) * 4;
            if a > 0 {
                out[at] = (r / a) as u8;
                out[at + 1] = (g / a) as u8;
                out[at + 2] = (b / a) as u8;
            }
            out[at + 3] = (a / n.max(1)) as u8;
        }
    }
    let filter = if smooth {
        Filter::Linear
    } else {
        Filter::Nearest
    };
    Image::from_rgba(dw as u32, dh as u32, out, filter)
}

// ---------------------------------------------------------------------------------------------
// Pure zoom / pan model
// ---------------------------------------------------------------------------------------------

/// How a picture sits in its room: fitted or zoomed, and moved by dragging. All the maths of the
/// viewer, with no widget in it.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PictureTransform {
    /// A picture pixel to so many screen pixels, `0` for fitted to the room.
    zoom: f32,
    /// Where the picture's middle is from the room's.
    offset: Vec2,
}

impl PictureTransform {
    /// Fitted, in the middle.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            zoom: 0.0,
            offset: Vec2::ZERO,
        }
    }

    /// Whether the picture is fitted to the room rather than zoomed by the user.
    #[must_use]
    pub fn is_fitted(&self) -> bool {
        self.zoom <= 0.0
    }

    /// How far the picture was moved from the middle.
    #[must_use]
    pub const fn offset(&self) -> Vec2 {
        self.offset
    }

    /// The scale that fits `image` in `room`, never above 1 (C# `FitScale`).
    #[must_use]
    pub fn fit_scale(image: Vec2, room: Vec2) -> f32 {
        if !(image.x > 0.0 && image.y > 0.0 && room.x > 0.0 && room.y > 0.0)
            || !(image.is_finite() && room.is_finite())
        {
            return 1.0;
        }
        (room.x / image.x).min(room.y / image.y).min(1.0)
    }

    /// How big the picture is drawn now (C# `Shown`).
    #[must_use]
    pub fn shown(&self, image: Vec2, room: Vec2) -> f32 {
        if self.zoom > 0.0 {
            self.zoom
        } else {
            Self::fit_scale(image, room)
        }
    }

    /// The zoom as a whole percentage, for the corner text.
    #[must_use]
    pub fn percent(&self, image: Vec2, room: Vec2) -> u32 {
        (self.shown(image, room) * 100.0).round().max(0.0) as u32
    }

    /// Back to fitted, in the middle (`0`).
    pub fn fit(&mut self) {
        *self = Self::new();
    }

    /// One picture pixel to one screen pixel, in the middle (`1`).
    pub fn actual(&mut self) {
        self.zoom = 1.0;
        self.offset = Vec2::ZERO;
    }

    /// Zoomed so the picture covers the whole room (C# `Cover`).
    pub fn cover(&mut self, image: Vec2, room: Vec2) {
        if !(image.x > 0.0 && image.y > 0.0 && room.x > 0.0 && room.y > 0.0) {
            return;
        }
        self.zoom = (room.x / image.x)
            .max(room.y / image.y)
            .clamp(LEAST_ZOOM, MOST_ZOOM);
        self.offset = Vec2::ZERO;
    }

    /// Zoomed by `factor` from how it is drawn now, round `around` (a point from the room's middle,
    /// the middle when `None`), what is under that point staying under it (C# `ZoomBy`).
    pub fn zoom_by(&mut self, factor: f32, around: Option<Vec2>, image: Vec2, room: Vec2) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        let mut was = self.shown(image, room);
        if !was.is_finite() || was <= 0.0 {
            was = 1.0;
        }
        self.zoom = (was * factor).clamp(LEAST_ZOOM, MOST_ZOOM);
        let from = around.unwrap_or(Vec2::ZERO);
        self.offset = from - (from - self.offset) * (self.zoom / was);
    }

    /// Moves what is in sight by `delta` screen pixels.
    pub fn pan_by(&mut self, delta: Vec2) {
        self.offset += delta;
    }

    /// The trackpad's smart zoom and a double click: between 1:1 and fitted.
    pub fn smart_zoom(&mut self) {
        if self.zoom > 0.0 && (self.zoom - 1.0).abs() < 0.01 {
            self.fit();
        } else {
            self.actual();
        }
    }

    /// Where the picture is drawn in `room` (a rectangle, already inset by any padding). At 1:1 the
    /// corner lands on a whole pixel so the picture is not smeared.
    #[must_use]
    pub fn image_rect(&self, image: Vec2, room: Rect) -> Rect {
        let shown = self.shown(image, room.size());
        let size = image * shown;
        let mut min = room.center() + self.offset - size * 0.5;
        if (shown - 1.0).abs() < f32::EPSILON {
            min = min.round();
        }
        Rect::from_min_size(min, size)
    }
}

/// How much a turn of the wheel zooms by, `None` for one that says nothing. A trackpad's fractions of
/// a notch zoom by that fraction of a step.
pub(super) fn wheel_zoom(scroll: &Scroll, room: Vec2) -> Option<f32> {
    let notches = scroll.pixels(room).y / NOTCH_POINTS;
    if notches.abs() <= f32::EPSILON || scroll.glides() {
        return None;
    }
    Some(if scroll.unit == ScrollUnit::Pixels {
        ZOOM_STEP.powf(notches)
    } else if notches > 0.0 {
        ZOOM_STEP
    } else {
        1.0 / ZOOM_STEP
    })
}

/// The keys that zoom and move an image. `false` when `key` is none of them.
pub(super) fn look_round(transform: &mut PictureTransform, key: &Key, image: Vec2, room: Vec2) -> bool {
    match key {
        Key::Equal | Key::KeypadAdd => transform.zoom_by(ZOOM_STEP, None, image, room),
        Key::Minus | Key::KeypadSubtract => transform.zoom_by(1.0 / ZOOM_STEP, None, image, room),
        Key::Number0 | Key::Keypad0 => transform.fit(),
        Key::Number1 | Key::Keypad1 => transform.actual(),
        Key::Left => transform.pan_by(Vec2::new(PAN_STEP, 0.0)),
        Key::Right => transform.pan_by(Vec2::new(-PAN_STEP, 0.0)),
        Key::Up => transform.pan_by(Vec2::new(0.0, -PAN_STEP)),
        Key::Down => transform.pan_by(Vec2::new(0.0, PAN_STEP)),
        _ => return false,
    }
    true
}

/// `bounds` without the room that is kept round an image.
pub(super) fn room_in(bounds: Rect, padding: f32) -> Rect {
    let pad = padding.max(0.0);
    let inset = Rect::new(
        bounds.x + pad,
        bounds.y + pad,
        (bounds.width - pad * 2.0).max(0.0),
        (bounds.height - pad * 2.0).max(0.0),
    );
    if inset.is_empty() { bounds } else { inset }
}

// ---------------------------------------------------------------------------------------------
// The viewer widget
// ---------------------------------------------------------------------------------------------

/// A picture to look at closely: see the module documentation for the controls.
pub struct PictureView {
    image: Option<Image>,
    transform: PictureTransform,
    /// The colour behind the picture (`vec(0.04, 0.045, 0.06)` in C# `editor.hor`'s `image_view`).
    pub background: Color,
    /// The colour of the size and zoom line in the corner.
    pub info_color: Color,
    /// The size of the corner text in pixels.
    pub info_px: f32,
    /// Whether the corner text is shown.
    pub show_info: bool,
    /// Room kept round the picture.
    pub padding: f32,
    /// Whether Escape sends [`PICTURE_CLOSE`].
    pub close_on_escape: bool,
    /// Whether a checkerboard is drawn behind the picture, to see what is transparent in it.
    pub checkerboard: bool,
    /// Whether a grid is drawn between picture pixels from [`GRID_FROM_ZOOM`] up.
    pub pixel_grid: bool,
    /// The two squares of the checkerboard.
    pub checker_colors: (Color, Color),
    /// The format and size of the file, said before the picture's size in the corner.
    format: String,
    bytes: u64,
    /// The picture as it was loaded, `image` being this turned `turns` quarters.
    original: Option<Image>,
    turns: u8,
    size: Option<(u32, u32)>,
    drag_last: Option<Vec2>,
    last_down: Option<(f64, Vec2)>,
    /// The floating point pixels of an HDR picture, with how they are shown.
    hdr: Option<Arc<HdrBuffer>>,
    exposure: f32,
    tonemap: Tonemap,
    false_color: bool,
    zebras: bool,
    split: bool,
    split_ratio: f32,
    dragging_split: bool,
    zebra_phase: f32,
    /// Where the pointer last was over the picture.
    hover: Option<Vec2>,
}

impl Default for PictureView {
    fn default() -> Self {
        Self::new()
    }
}

impl PictureView {
    #[must_use]
    pub fn new() -> Self {
        Self {
            image: None,
            transform: PictureTransform::new(),
            background: Color::rgb(0.04, 0.045, 0.06),
            info_color: Color::rgb(0.46, 0.52, 0.64),
            info_px: 12.0,
            show_info: true,
            padding: VIEW_PADDING,
            close_on_escape: false,
            checkerboard: false,
            pixel_grid: true,
            checker_colors: (Color::rgb(0.80, 0.80, 0.82), Color::rgb(0.62, 0.62, 0.66)),
            format: String::new(),
            bytes: 0,
            original: None,
            turns: 0,
            size: None,
            drag_last: None,
            last_down: None,
            hdr: None,
            exposure: 0.0,
            tonemap: Tonemap::default(),
            false_color: false,
            zebras: false,
            split: false,
            split_ratio: 0.5,
            dragging_split: false,
            zebra_phase: 0.0,
            hover: None,
        }
    }

    /// Shows `picture` fitted and unturned (another picture starts fresh, nothing of how the last
    /// was looked at is kept). `None` shows nothing. The checkerboard and grid stay as set.
    pub fn set_picture(&mut self, picture: Option<&LoadedPicture>) {
        self.image = picture.map(|p| p.image.clone());
        self.original = None;
        self.turns = 0;
        self.size = picture.map(|p| (p.width, p.height));
        self.format = picture.map(LoadedPicture::format).unwrap_or_default();
        self.bytes = picture.map_or(0, |p| p.bytes);
        self.transform.fit();
        self.drag_last = None;
        self.hdr = picture.and_then(|p| p.hdr.clone());
        self.exposure = 0.0;
        self.tonemap = Tonemap::default();
        self.false_color = false;
        self.zebras = false;
        self.split = false;
        self.split_ratio = 0.5;
        self.dragging_split = false;
        self.zebra_phase = 0.0;
        self.hover = None;
    }

    /// Whether the picture is an HDR one, with an exposure and a tone map.
    #[must_use]
    pub fn is_hdr(&self) -> bool {
        self.hdr.is_some()
    }

    /// The exposure in stops, `0` for a picture that is not HDR.
    #[must_use]
    pub const fn exposure(&self) -> f32 {
        self.exposure
    }

    /// The tone map of an HDR picture.
    #[must_use]
    pub const fn tonemap(&self) -> Tonemap {
        self.tonemap
    }

    /// Sets the exposure in stops, kept between [`MIN_EV`] and [`MAX_EV`], and draws the picture
    /// again. Nothing for a picture that is not HDR.
    pub fn set_exposure(&mut self, ev: f32) {
        if self.hdr.is_none() {
            return;
        }
        let ev = if ev.is_finite() {
            ev.clamp(MIN_EV, MAX_EV)
        } else {
            0.0
        };
        if (ev - self.exposure).abs() > 1e-4 {
            self.exposure = ev;
            self.reshade();
        }
    }

    /// Steps the exposure by `steps` quarter stops (`stops` whole ones when `whole`).
    pub fn step_exposure(&mut self, steps: i32, whole: bool) {
        let step = if whole { EV_STOP } else { EV_STEP };
        self.set_exposure(self.exposure + step * steps as f32);
    }

    /// Chooses the tone map of an HDR picture.
    pub fn set_tonemap(&mut self, tonemap: Tonemap) {
        if self.hdr.is_some() && tonemap != self.tonemap {
            self.tonemap = tonemap;
            self.reshade();
        }
    }

    /// The next tone map: Reinhard, ACES, Linear.
    pub fn cycle_tonemap(&mut self) {
        self.set_tonemap(self.tonemap.next());
    }

    /// How the picture is shown now.
    #[must_use]
    pub const fn look(&self) -> Look {
        Look {
            ev: self.exposure,
            tonemap: self.tonemap,
            false_color: self.false_color,
            zebras: self.zebras,
            split: self.split,
            split_ratio: self.split_ratio,
            zebra_phase: self.zebra_phase,
        }
    }

    /// Advances the 45° out-of-gamut zebra animation (`phase = (phase + dt * 16.0) % 64.0`).
    #[allow(dead_code)]
    pub fn tick_hdr(&mut self, dt: f32) -> bool {
        if self.hdr.is_none() || !self.zebras || !(dt > 0.0 && dt.is_finite()) {
            return false;
        }
        self.zebra_phase = (self.zebra_phase + dt * 16.0) % 64.0;
        self.reshade();
        true
    }

    /// Switches false colour (`0`), the out-of-gamut zebras (`1`) or the split with a clipped screen (`2`).
    /// Gives whether it is on now, `None` for a picture that is not HDR.
    pub fn toggle_overlay(&mut self, which: u8) -> Option<bool> {
        self.hdr.as_ref()?;
        let flag = match which {
            0 => &mut self.false_color,
            1 => &mut self.zebras,
            _ => &mut self.split,
        };
        *flag = !*flag;
        let on = *flag;
        self.reshade();
        Some(on)
    }

    /// Makes the shown picture again from the floating point pixels, with the turn it has.
    fn reshade(&mut self) {
        let Some(buffer) = self.hdr.clone() else {
            return;
        };
        let smooth = buffer.width() > SMOOTH_FROM || buffer.height() > SMOOTH_FROM;
        let filter = if smooth {
            Filter::Linear
        } else {
            Filter::Nearest
        };
        let Ok(mut image) = buffer.image_look(&self.look(), filter) else {
            return;
        };
        for _ in 0..self.turns {
            match turned(&image) {
                Ok(next) => image = next,
                Err(_) => return,
            }
        }
        self.image = Some(image);
        // A turned picture's unturned copy is of the old exposure
        self.original = None;
        if self.turns != 0 {
            let mut base = buffer.image_look(&self.look(), filter).ok();
            std::mem::swap(&mut self.original, &mut base);
        }
    }

    /// The picture pixel (in the picture as loaded, before any turn) under a screen point.
    fn hdr_pixel(&self, bounds: Rect, point: Vec2) -> Option<(u32, u32)> {
        let buffer = self.hdr.as_ref()?;
        let image = self.image.as_ref()?;
        let rect = self.transform.image_rect(image.size(), self.room(bounds));
        if rect.is_empty() || !rect.contains(point) {
            return None;
        }
        let (iw, ih) = (image.width(), image.height());
        let mut x = (((point.x - rect.x) / rect.width) * iw as f32)
            .floor()
            .max(0.0) as u32;
        let mut y = (((point.y - rect.y) / rect.height) * ih as f32)
            .floor()
            .max(0.0) as u32;
        x = x.min(iw.saturating_sub(1));
        y = y.min(ih.saturating_sub(1));
        // Undo the quarter turns, newest first. A turn clockwise lands (x, y) of a w × h picture
        // at (h - 1 - y, x), so (x', y') came from (y', h - 1 - x') where h was the old height.
        let (mut w, mut h) = (iw, ih);
        for _ in 0..self.turns {
            // The picture before this turn was `h` wide and `w` tall
            let (px, py) = (y, w.saturating_sub(1).saturating_sub(x));
            std::mem::swap(&mut w, &mut h);
            x = px;
            y = py;
        }
        Some((x.min(buffer.width() - 1), y.min(buffer.height() - 1)))
    }

    /// The pixel under the pointer, with the exposure and tone map as shown.
    #[must_use]
    pub fn probe(&self, bounds: Rect) -> Option<HdrProbe> {
        let (x, y) = self.hdr_pixel(bounds, self.hover?)?;
        self.hdr.as_ref()?.probe(x, y, self.exposure, self.tonemap)
    }

    /// The HDR line of the corner: format, storage, peak, exposure and tone map.
    #[must_use]
    pub fn hdr_status(&self) -> Option<String> {
        let buffer = self.hdr.as_ref()?;
        Some(format!(
            "{} · {:+.2} EV · {}",
            buffer.status(),
            self.exposure,
            self.tonemap.label()
        ))
    }

    /// Turns the picture a quarter clockwise (C# `Turn`), back to fitted. A picture that cannot be
    /// copied stays as it is.
    pub fn turn(&mut self) {
        let Some(shown) = self.image.as_ref() else {
            return;
        };
        let Ok(next) = turned(shown) else {
            return;
        };
        if self.original.is_none() {
            self.original = self.image.clone();
        }
        self.turns = (self.turns + 1) % 4;
        self.size = self.size.map(|(w, h)| (h, w));
        self.image = Some(if self.turns == 0 {
            self.original.take().unwrap_or(next)
        } else {
            next
        });
        self.transform.fit();
    }

    /// How many quarters the picture is turned clockwise, `0` to `3`.
    #[must_use]
    pub const fn turns(&self) -> u8 {
        self.turns
    }

    /// Zoomed so the picture covers the whole room (C# `Cover`).
    pub fn cover(&mut self, bounds: Rect) {
        let (size, room) = (self.image_size(), self.room(bounds).size());
        self.transform.cover(size, room);
    }

    /// Shows or hides the checkerboard, `true` when it is shown now.
    pub fn toggle_checkerboard(&mut self) -> bool {
        self.checkerboard = !self.checkerboard;
        self.checkerboard
    }

    /// Shows or hides the pixel grid, `true` when it is shown now.
    pub fn toggle_pixel_grid(&mut self) -> bool {
        self.pixel_grid = !self.pixel_grid;
        self.pixel_grid
    }

    /// The picture shown.
    #[must_use]
    pub fn image(&self) -> Option<&Image> {
        self.image.as_ref()
    }

    /// The picture's own size in pixels.
    #[must_use]
    pub const fn picture_size(&self) -> Option<(u32, u32)> {
        self.size
    }

    /// The zoom and pan.
    #[must_use]
    pub const fn transform(&self) -> &PictureTransform {
        &self.transform
    }

    /// The size the picture is drawn at, in the units of the image it holds.
    fn image_size(&self) -> Vec2 {
        self.image.as_ref().map_or(Vec2::ZERO, Image::size)
    }

    fn room(&self, bounds: Rect) -> Rect {
        room_in(bounds, self.padding)
    }

    /// The picture's size and zoom, C#'s `images.info`, `None` without a picture.
    #[must_use]
    pub fn info(&self, bounds: Rect) -> Option<String> {
        let (w, h) = self.size?;
        let shown = self
            .transform
            .percent(self.image_size(), self.room(bounds).size());
        Some(info_line(w, h, shown))
    }

    /// The corner text: format, file size, then [`info`](Self::info) (`PNG · 3.4 KB · 64 × 64   400%`).
    #[must_use]
    pub fn readout(&self, bounds: Rect) -> Option<String> {
        let line = self.info(bounds)?;
        let mut parts: Vec<String> = Vec::with_capacity(3);
        if !self.format.is_empty() {
            parts.push(self.format.clone());
        }
        if self.bytes > 0 {
            parts.push(file_size_text(self.bytes));
        }
        parts.push(line);
        Some(parts.join(" · "))
    }

    /// Whether the pixel grid is on screen now: switched on and zoomed in far enough.
    #[must_use]
    pub fn grid_shown(&self, bounds: Rect) -> bool {
        self.pixel_grid
            && self.image.is_some()
            && self
                .transform
                .shown(self.image_size(), self.room(bounds).size())
                >= GRID_FROM_ZOOM
    }

    /// Back to fitted (`0`).
    pub fn fit(&mut self) {
        self.transform.fit();
    }

    /// One picture pixel to a screen pixel (`1`).
    pub fn actual(&mut self) {
        self.transform.actual();
    }

    /// Zoomed in or out by whole steps round the middle of what is in sight (`+` / `-`).
    pub fn zoom_steps(&mut self, bounds: Rect, steps: i32) {
        let factor = ZOOM_STEP.powi(steps);
        let (size, room) = (self.image_size(), self.room(bounds).size());
        self.transform.zoom_by(factor, None, size, room);
    }

    fn zoom_at(&mut self, bounds: Rect, factor: f32, pointer: Vec2) {
        let (size, room) = (self.image_size(), self.room(bounds).size());
        let around = bounds.contains(pointer).then(|| pointer - bounds.center());
        self.transform.zoom_by(factor, around, size, room);
    }

    fn changed(ctx: &mut EventCtx) {
        ctx.emit(Action::Changed);
        ctx.redraw();
        ctx.consume();
    }
}

/// The two squares of the checkerboard behind transparent images.
#[must_use]
pub fn checker_colors(theme: &crate::theme::Theme) -> (Color, Color) {
    if theme.is_dark() {
        (Color::rgb(0.16, 0.17, 0.20), Color::rgb(0.12, 0.13, 0.16))
    } else {
        (Color::rgb(0.88, 0.89, 0.91), Color::rgb(0.78, 0.79, 0.82))
    }
}

/// The checkerboard behind `picture`, only as far as `view` shows.
pub(super) fn paint_checkerboard(canvas: &mut Canvas, picture: Rect, view: Rect, colors: (Color, Color)) {
    let Some(visible) = picture.intersection(view) else {
        return;
    };
    canvas.fill_rect(visible, colors.0);
    // Squares are counted from the picture's corner so they stay put while it is dragged
    let first_col = ((visible.x - picture.x) / CHECKER_CELL).floor() as i32;
    let first_row = ((visible.y - picture.y) / CHECKER_CELL).floor() as i32;
    let mut row = first_row;
    while picture.y + row as f32 * CHECKER_CELL < visible.bottom() {
        let mut col = first_col;
        while picture.x + col as f32 * CHECKER_CELL < visible.right() {
            if (row + col).rem_euclid(2) == 1 {
                let cell = Rect::new(
                    picture.x + col as f32 * CHECKER_CELL,
                    picture.y + row as f32 * CHECKER_CELL,
                    CHECKER_CELL,
                    CHECKER_CELL,
                );
                if let Some(cell) = cell.intersection(visible) {
                    canvas.fill_rect(cell, colors.1);
                }
            }
            col += 1;
        }
        row += 1;
    }
}

/// The line with a handle between two pictures that are wiped over each other.
pub(super) fn paint_wipe(canvas: &mut Canvas, theme: &Theme, picture: Rect, x: f32) {
    canvas.line(
        Vec2::new(x, picture.y),
        Vec2::new(x, picture.bottom()),
        2.0,
        theme.text.with_alpha(0.9),
    );
    let handle = Rect::new(x - 10.0, picture.center().y - 16.0, 20.0, 32.0);
    canvas.rounded_rect(handle, 6.0, theme.elevated.with_alpha(0.92));
    canvas.stroke_rect(handle, 6.0, 1.0, theme.border);
}

/// Lines between picture pixels, only as far as `view` shows.
pub(super) fn paint_pixel_grid(canvas: &mut Canvas, picture: Rect, view: Rect, shown: f32, pixels: Vec2) {
    let Some(visible) = picture.intersection(view) else {
        return;
    };
    let line = Color::BLACK.with_alpha(0.35);
    let first_x = ((visible.x - picture.x) / shown).ceil().max(0.0) as u32;
    let last_x = (((visible.right() - picture.x) / shown).floor() as u32).min(pixels.x as u32);
    for i in first_x..=last_x {
        let x = (picture.x + i as f32 * shown).round();
        canvas.fill_rect(Rect::new(x, visible.y, 1.0, visible.height), line);
    }
    let first_y = ((visible.y - picture.y) / shown).ceil().max(0.0) as u32;
    let last_y = (((visible.bottom() - picture.y) / shown).floor() as u32).min(pixels.y as u32);
    for i in first_y..=last_y {
        let y = (picture.y + i as f32 * shown).round();
        canvas.fill_rect(Rect::new(visible.x, y, visible.width, 1.0), line);
    }
}

impl Widget for PictureView {
    fn measure(&self, _font: &Font, _available: Vec2) -> Vec2 {
        self.image_size()
    }

    fn focusable(&self) -> bool {
        self.image.is_some()
    }

    fn cursor(&self, _bounds: Rect, _point: Vec2) -> Option<Cursor> {
        self.image.as_ref()?;
        Some(if self.drag_last.is_some() {
            Cursor::Grabbing
        } else {
            Cursor::Grab
        })
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        if ctx.bounds.is_empty() {
            return;
        }
        let theme = ctx.theme;
        let ui_font = Font::ui();
        let mono_font = Font::mono();
        ctx.canvas.fill_rect(ctx.bounds, theme.background);
        let Some(image) = &self.image else {
            return;
        };
        let rect = self
            .transform
            .image_rect(image.size(), self.room(ctx.bounds));
        let bounds = ctx.bounds;
        let shown = rect.width / image.size().x.max(1.0);
        let grid = self.pixel_grid && shown >= GRID_FROM_ZOOM;
        ctx.canvas.clipped(bounds, |canvas| {
            if self.checkerboard {
                paint_checkerboard(canvas, rect, bounds, self.checker_colors);
            }
            canvas.image(image, rect, Color::WHITE);
            // Subtle 1px hairline frame around the displayed picture.
            canvas.stroke_rect(rect, 0.0, 1.0, theme.border.with_alpha(0.7));
            if grid {
                paint_pixel_grid(canvas, rect, bounds, shown, image.size());
            }
            // Draggable vertical SDR | HDR split-wipe divider line and handle pill.
            if self.hdr.is_some() && self.split {
                let split_x = rect.x + rect.width * self.split_ratio.clamp(0.05, 0.95);
                paint_wipe(canvas, theme, rect, split_x);
                let sdr_pos = Vec2::new(rect.x + 8.0, rect.y + 8.0);
                let hdr_pos = Vec2::new((split_x + 8.0).min(rect.right() - 40.0), rect.y + 8.0);
                let _ = canvas.text(&ui_font, "SDR", sdr_pos, self.info_px, theme.text);
                let _ = canvas.text(&ui_font, "HDR", hdr_pos, self.info_px, theme.text);
            }
        });
        // Floating HDR HUD pills along the top-right corner when viewing an HDR picture: 12px off
        // the corner, 10px of padding either side of the label, 6px between pills.
        if self.hdr.is_some() {
            let pills = [
                (
                    format!("{:+.2} EV", self.exposure),
                    self.exposure.abs() > 0.01,
                ),
                (self.tonemap.label().to_owned(), true),
                ("False Color".to_owned(), self.false_color),
                ("Zebras".to_owned(), self.zebras),
                ("Split".to_owned(), self.split),
            ];
            let mut px_right = ctx.bounds.right() - HUD_MARGIN;
            let py = ctx.bounds.y + HUD_MARGIN;
            let pill_h = 24.0;
            let label_px = self.info_px - 1.0;
            for (label, active) in pills.iter().rev() {
                let is_ev = label.ends_with("EV");
                let pf = if is_ev { &mono_font } else { &ui_font };
                let size = pf.measure(label, label_px);
                let pw = size.x + 20.0;
                px_right -= pw;
                if px_right < ctx.bounds.x + HUD_MARGIN {
                    break;
                }
                let pr = Rect::new(px_right, py, pw, pill_h);
                ctx.canvas.rounded_rect(
                    pr,
                    6.0,
                    if *active {
                        theme.accent.with_alpha(0.18)
                    } else {
                        theme.elevated.with_alpha(0.88)
                    },
                );
                ctx.canvas.stroke_rect(
                    pr,
                    6.0,
                    1.0,
                    if *active {
                        theme.accent.with_alpha(0.55)
                    } else {
                        theme.border
                    },
                );
                let _ = ctx.canvas.text(
                    pf,
                    label,
                    Vec2::new(
                        pr.x + 10.0,
                        pr.y + (pill_h - pf.line_height(label_px)) * 0.5,
                    ),
                    label_px,
                    if *active { theme.text } else { theme.muted },
                );
                px_right -= 6.0;
            }
        }
        if self.show_info
            && let Some(text) = self.readout(ctx.bounds)
        {
            // One glass card in the bottom-left corner, 12px off it, 10px of padding inside:
            // the pixel under the pointer, then the storage and exposure, then the size.
            let mut lines: Vec<String> =
                [self.probe(ctx.bounds).map(|p| p.line()), self.hdr_status()]
                    .into_iter()
                    .flatten()
                    .collect();
            lines.push(text);
            let line = mono_font.line_height(self.info_px);
            let widest = lines
                .iter()
                .map(|text| mono_font.measure(text, self.info_px).x)
                .fold(0.0_f32, f32::max);
            let width = (widest + 20.0).min((ctx.bounds.width - 2.0 * HUD_MARGIN).max(0.0));
            let height = lines.len() as f32 * line + (lines.len() as f32 - 1.0) * 2.0 + 20.0;
            let card = Rect::new(
                ctx.bounds.x + HUD_MARGIN,
                ctx.bounds.bottom() - HUD_MARGIN - height,
                width,
                height,
            );
            ctx.canvas
                .rounded_rect(card, 6.0, theme.elevated.with_alpha(0.92));
            ctx.canvas.stroke_rect(card, 6.0, 1.0, theme.border);
            ctx.canvas.clipped(card, |canvas| {
                for (index, text) in lines.iter().enumerate() {
                    let _ = canvas.text(
                        &mono_font,
                        text,
                        Vec2::new(card.x + 10.0, card.y + 10.0 + index as f32 * (line + 2.0)),
                        self.info_px,
                        theme.text,
                    );
                }
            });
        }
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        if self.image.is_none() || !ctx.enabled {
            return;
        }
        let bounds = ctx.bounds;
        match &event.event {
            InputEvent::Scroll(scroll) if bounds.contains(event.mouse) => {
                let Some(factor) = wheel_zoom(scroll, bounds.size()) else {
                    return;
                };
                self.zoom_at(bounds, factor, event.mouse);
                Self::changed(ctx);
            }
            InputEvent::Magnify(amount) if bounds.contains(event.mouse) => {
                let factor = (1.0 + *amount).clamp(0.25, 4.0);
                self.zoom_at(bounds, factor, event.mouse);
                Self::changed(ctx);
            }
            InputEvent::SmartMagnify if bounds.contains(event.mouse) => {
                self.transform.smart_zoom();
                Self::changed(ctx);
            }
            InputEvent::Pointer(p) => match p.phase {
                Phase::Down
                    if matches!(p.button, MouseButton::Left | MouseButton::Middle)
                        && bounds.contains(p.position) =>
                {
                    ctx.focus();
                    ctx.capture();
                    // A double click goes between fitted and a pixel a pixel, like the smart zoom
                    if let Some((time, at)) = self.last_down
                        && event.time - time < DOUBLE_CLICK_SECONDS
                        && at.distance(p.position) < DOUBLE_CLICK_SLOP
                    {
                        self.last_down = None;
                        self.transform.smart_zoom();
                        Self::changed(ctx);
                        return;
                    }
                    self.last_down = Some((event.time, p.position));
                    if self.hdr.is_some() && self.split {
                        let image_size = self.image_size();
                        let img_rect = self.transform.image_rect(image_size, self.room(bounds));
                        let split_x =
                            img_rect.x + img_rect.width * self.split_ratio.clamp(0.05, 0.95);
                        if (p.position.x - split_x).abs() <= 14.0 && img_rect.contains(p.position) {
                            self.dragging_split = true;
                            ctx.consume();
                            return;
                        }
                    }
                    self.drag_last = Some(p.position);
                    ctx.consume();
                }
                Phase::Move => {
                    if self.dragging_split {
                        let image_size = self.image_size();
                        let img_rect = self.transform.image_rect(image_size, self.room(bounds));
                        if img_rect.width > 1.0 {
                            self.split_ratio =
                                ((p.position.x - img_rect.x) / img_rect.width).clamp(0.05, 0.95);
                            self.reshade();
                            ctx.redraw();
                        }
                        return;
                    }
                    if self.hdr.is_some() && self.drag_last.is_none() {
                        let over = bounds.contains(p.position).then_some(p.position);
                        if over != self.hover {
                            self.hover = over;
                            ctx.redraw();
                        }
                    }
                    if let Some(last) = self.drag_last {
                        self.transform.pan_by(p.position - last);
                        self.drag_last = Some(p.position);
                        Self::changed(ctx);
                    }
                }
                Phase::Up | Phase::Cancel if self.dragging_split || self.drag_last.is_some() => {
                    self.dragging_split = false;
                    self.drag_last = None;
                    ctx.release();
                    ctx.redraw();
                }
                _ => {}
            },
            InputEvent::Key {
                key, down: true, ..
            } if ctx.focused && !event.modifiers.primary() && !event.modifiers.alt => {
                let size = self.image_size();
                let room = self.room(bounds).size();
                match key {
                    _ if look_round(&mut self.transform, key, size, room) => {}
                    Key::LeftBracket if self.hdr.is_some() => {
                        self.step_exposure(-1, event.modifiers.shift);
                    }
                    Key::RightBracket if self.hdr.is_some() => {
                        self.step_exposure(1, event.modifiers.shift);
                    }
                    Key::BackSlash if self.hdr.is_some() => self.set_exposure(0.0),
                    Key::T if self.hdr.is_some() => self.cycle_tonemap(),
                    Key::F if self.hdr.is_some() => {
                        self.toggle_overlay(0);
                    }
                    Key::Z if self.hdr.is_some() => {
                        self.toggle_overlay(1);
                    }
                    Key::S if self.hdr.is_some() => {
                        self.toggle_overlay(2);
                    }
                    Key::C => self.cover(bounds),
                    Key::R => self.turn(),
                    Key::B => {
                        self.toggle_checkerboard();
                    }
                    Key::G => {
                        self.toggle_pixel_grid();
                    }
                    Key::Escape if self.close_on_escape => {
                        ctx.emit(Action::Custom(PICTURE_CLOSE.to_owned()));
                        ctx.consume();
                        return;
                    }
                    _ => return,
                }
                Self::changed(ctx);
            }
            _ => {}
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The picture tab
// ---------------------------------------------------------------------------------------------

/// A picture opened from the explorer, shown as the picture it is in a tab of its own (C#
/// `DawnScene.Images`). The tab is the picture's to look at and is never saved.
///
/// ```ignore
/// let mut tab = PicturePreview::new();                       // cheap, no widgets
/// let root = tab.mount(&mut ui, Some(editor_slot), &theme);
/// tab.open(&mut ui, path)?;                                  // decodes the file
/// tab.layout(&mut ui, editor_rect);
/// if let Some(event) = tab.handle_action(widget_id, &action) { ... }
/// ```
pub struct PicturePreview {
    view: Option<WidgetId>,
    anchored: bool,
    picture: Option<LoadedPicture>,
    bounds: Rect,
}

impl Default for PicturePreview {
    fn default() -> Self {
        Self::new()
    }
}

impl PicturePreview {
    /// Cheap and side-effect-free: no widget, no file access.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            view: None,
            anchored: false,
            picture: None,
            bounds: Rect::ZERO,
        }
    }

    /// The widget, once mounted.
    #[must_use]
    pub const fn root(&self) -> Option<WidgetId> {
        self.view
    }

    /// Whether `id` is this view's widget.
    #[must_use]
    pub fn has_widget(&self, id: WidgetId) -> bool {
        self.view == Some(id)
    }

    /// Adds the viewer under `parent` (or at the top of the `Ui`).
    pub fn mount(
        &mut self,
        ui: &mut Ui,
        parent: Option<WidgetId>,
        theme: &crate::theme::Theme,
    ) -> WidgetId {
        if let Some(existing) = self.view {
            return existing;
        }
        let id = match parent {
            Some(p) => ui.add_child(p, PictureView::new()),
            None => ui.add(PictureView::new()),
        };
        self.anchored = parent.is_some();
        self.view = Some(id);
        self.apply_theme(ui, theme);
        if let Some(picture) = &self.picture
            && let Some(view) = ui.get_mut::<PictureView>(id)
        {
            view.set_picture(Some(picture));
        }
        id
    }

    /// Takes the viewer out of the `Ui`. The picture stays loaded for a later [`mount`](Self::mount).
    pub fn unmount(&mut self, ui: &mut Ui) {
        if let Some(id) = self.view.take() {
            ui.remove(id);
        }
    }

    /// Colours the corner text from the workbench theme.
    pub fn apply_theme(&mut self, ui: &mut Ui, theme: &crate::theme::Theme) {
        let Some(id) = self.view else {
            return;
        };
        let colors = theme.colors();
        let px = theme.typography().caption_px(&ui.font);
        if let Some(view) = ui.get_mut::<PictureView>(id) {
            view.background = colors.editor_bg;
            view.info_color = colors.dim_text;
            view.info_px = px;
            view.checker_colors = checker_colors(theme);
        }
    }

    /// Opens a picture the user asked for and shows it fitted. The file is read here.
    pub fn open(&mut self, ui: &mut Ui, path: &Path) -> Result<PictureSummary, PictureError> {
        let picture = LoadedPicture::open(path, None)?;
        let summary = PictureSummary::of(&picture);
        self.show(ui, picture);
        Ok(summary)
    }

    /// Shows a picture that was loaded already.
    pub fn show(&mut self, ui: &mut Ui, picture: LoadedPicture) {
        if let Some(id) = self.view
            && let Some(view) = ui.get_mut::<PictureView>(id)
        {
            view.set_picture(Some(&picture));
        }
        self.picture = Some(picture);
    }

    /// Lets go of the picture (a closed tab frees what it held).
    pub fn clear(&mut self, ui: &mut Ui) {
        self.picture = None;
        if let Some(id) = self.view
            && let Some(view) = ui.get_mut::<PictureView>(id)
        {
            view.set_picture(None);
        }
    }

    /// The picture shown.
    #[must_use]
    pub fn picture(&self) -> Option<&LoadedPicture> {
        self.picture.as_ref()
    }

    /// Shows or hides the viewer.
    pub fn set_visible(&mut self, ui: &mut Ui, visible: bool) {
        if let Some(id) = self.view {
            ui.set_visible(id, visible);
        }
    }

    /// Places the viewer in `bounds` (the host's rectangle for the editor area).
    pub fn layout(&mut self, ui: &mut Ui, bounds: Rect) {
        self.bounds = Rect::from_min_size(Vec2::ZERO, bounds.size());
        let Some(id) = self.view else {
            return;
        };
        let origin = if self.anchored {
            Vec2::ZERO
        } else {
            bounds.min()
        };
        ui.set_style(
            id,
            Style {
                anchor: Origin::TopLeft,
                pivot: Some(Origin::TopLeft),
                position: origin,
                size: bounds.size().max(Vec2::ZERO),
                ..Default::default()
            },
        );
    }

    /// The size and zoom line, `None` without a picture.
    #[must_use]
    pub fn info_line(&self, ui: &Ui) -> Option<String> {
        let view = ui.get::<PictureView>(self.view?)?;
        view.info(self.bounds)
    }

    /// Back to fitted.
    pub fn fit(&mut self, ui: &mut Ui) {
        if let Some(view) = self.view.and_then(|id| ui.get_mut::<PictureView>(id)) {
            view.fit();
        }
    }

    /// One picture pixel to a screen pixel.
    pub fn actual_size(&mut self, ui: &mut Ui) {
        if let Some(view) = self.view.and_then(|id| ui.get_mut::<PictureView>(id)) {
            view.actual();
        }
    }

    /// Zooms by whole steps (`1` in, `-1` out) round the middle.
    pub fn zoom_steps(&mut self, ui: &mut Ui, steps: i32) {
        let bounds = self.bounds;
        if let Some(view) = self.view.and_then(|id| ui.get_mut::<PictureView>(id)) {
            view.zoom_steps(bounds, steps);
        }
    }

    /// Zooms to cover the whole room (C# `Cover`).
    pub fn cover(&mut self, ui: &mut Ui) {
        let bounds = self.bounds;
        if let Some(view) = self.view.and_then(|id| ui.get_mut::<PictureView>(id)) {
            view.cover(bounds);
        }
    }

    /// Turns the picture a quarter clockwise (C# `Turn`).
    pub fn turn(&mut self, ui: &mut Ui) {
        if let Some(view) = self.view.and_then(|id| ui.get_mut::<PictureView>(id)) {
            view.turn();
        }
    }

    /// Shows or hides the checkerboard behind the picture. Gives whether it is shown now.
    pub fn toggle_checkerboard(&mut self, ui: &mut Ui) -> bool {
        self.view
            .and_then(|id| ui.get_mut::<PictureView>(id))
            .is_some_and(PictureView::toggle_checkerboard)
    }

    /// Shows or hides the pixel grid. Gives whether it is on now.
    pub fn toggle_pixel_grid(&mut self, ui: &mut Ui) -> bool {
        self.view
            .and_then(|id| ui.get_mut::<PictureView>(id))
            .is_some_and(PictureView::toggle_pixel_grid)
    }

    /// Whether the shown picture is an HDR one (`.hdr`, `.exr`, `.pfm`).
    #[must_use]
    pub fn is_hdr(&self, ui: &Ui) -> bool {
        self.view
            .and_then(|id| ui.get::<PictureView>(id))
            .is_some_and(PictureView::is_hdr)
    }

    /// Steps the exposure of an HDR picture by quarter stops (whole stops when `whole`). Gives
    /// the exposure and tone map now, `None` when the picture is not HDR.
    pub fn step_exposure(&mut self, ui: &mut Ui, steps: i32, whole: bool) -> Option<String> {
        let view = self.view.and_then(|id| ui.get_mut::<PictureView>(id))?;
        view.is_hdr().then(|| {
            view.step_exposure(steps, whole);
            format!(
                "Exposure {:+.2} EV, {}",
                view.exposure(),
                view.tonemap().label()
            )
        })
    }

    /// Switches an overlay of an HDR picture (`0` false colour, `1` zebras, `2` split). Says what it did.
    pub fn toggle_overlay(&mut self, ui: &mut Ui, which: u8) -> Option<String> {
        let view = self.view.and_then(|id| ui.get_mut::<PictureView>(id))?;
        let on = view.toggle_overlay(which)?;
        let name = [
            "False color",
            "Out-of-gamut zebras",
            "Split with clipped screen",
        ][usize::from(which.min(2))];
        Some(format!("{name} {}", if on { "on" } else { "off" }))
    }

    /// Goes to the next tone map of an HDR picture. Gives it, `None` when the picture is not HDR.
    pub fn cycle_tonemap(&mut self, ui: &mut Ui) -> Option<String> {
        let view = self.view.and_then(|id| ui.get_mut::<PictureView>(id))?;
        view.is_hdr().then(|| {
            view.cycle_tonemap();
            format!("Tone map {}", view.tonemap().label())
        })
    }

    /// Whether the checkerboard is on.
    #[must_use]
    pub fn checkerboard(&self, ui: &Ui) -> bool {
        self.view
            .and_then(|id| ui.get::<PictureView>(id))
            .is_some_and(|v| v.checkerboard)
    }

    /// Whether the pixel grid is on (it shows only when zoomed in far enough).
    #[must_use]
    pub fn pixel_grid(&self, ui: &Ui) -> bool {
        self.view
            .and_then(|id| ui.get::<PictureView>(id))
            .is_some_and(|v| v.pixel_grid)
    }

    /// The corner text with format and file size, `None` without a picture.
    #[must_use]
    pub fn readout(&self, ui: &Ui) -> Option<String> {
        ui.get::<PictureView>(self.view?)?.readout(self.bounds)
    }

    /// Reads what the viewer asked for. Gives the event for the host to carry out.
    pub fn handle_action(&mut self, id: WidgetId, action: &Action) -> Option<PreviewEvent> {
        if self.view != Some(id) {
            return None;
        }
        match action {
            Action::Custom(name) if name == PICTURE_CLOSE => Some(PreviewEvent::Close),
            _ => None,
        }
    }
}

/// What is said when a picture was opened (C# `images.opened`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PictureSummary {
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub bytes: u64,
}

impl PictureSummary {
    fn of(picture: &LoadedPicture) -> Self {
        Self {
            name: file_name(&picture.path),
            width: picture.width,
            height: picture.height,
            bytes: picture.bytes,
        }
    }

    /// A status-bar line (C# `images.opened`).
    #[must_use]
    pub fn status(&self) -> String {
        format!("{}, {} by {}", self.name, self.width, self.height)
    }
}
