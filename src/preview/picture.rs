//! An image in a tab of its own, and reading the file it's in.
//!
//! How it is looked at is Horizon's [`ImageInspector`]: the zoom, the facts in the corners and the light of an HDR image. An
//! image of 512 px or less each way is drawn with hard edges, so that pixel art stays sharp, a larger one smoothly until it is
//! seen from close by.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use glam::Vec2;
use horizon_core::{Origin, Rect};
use horizon_graphics::{Filter, Image};
use horizon_layout::Style;
use horizon_ui::image_tools::hdr::{HdrBuffer, HdrLook};
use horizon_ui::image_tools::{ImageInspector, Overlay};
use horizon_ui::image_view::{ImageView, STEP, Zoom};
use horizon_ui::{Ui, WidgetId};

use super::links::PreviewScope;

/// Bigger than this either way and an image is drawn smoothly.
pub const SMOOTH_FROM: u32 = 512;
/// The longest side a picture shown inside a Markdown page keeps.
pub const MARKDOWN_IMAGE_MAX_EDGE: u32 = 2048;
/// Largest file that is read for a picture.
pub const MAX_PICTURE_BYTES: u64 = 256 * 1024 * 1024;
/// The kinds of files that open as an image rather than as text.
pub const PICTURE_EXTENSIONS: [&str; 10] = [
    "png", "jpg", "jpeg", "bmp", "tga", "gif", "webp", "hdr", "exr", "pfm",
];

/// Whether a path names a picture the viewer shows.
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
            buffer.image(&HdrLook::default(), filter)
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
            _ if !smooth => Ok(decoded.with_filter(Filter::Nearest)),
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

    /// The format and the size of the file: `PNG · 3.4 KB`.
    #[must_use]
    pub fn facts(&self) -> String {
        let size = file_size_text(self.bytes);
        let format = format_name(&self.path);
        if format.is_empty() { size } else { format!("{format} · {size}") }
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

fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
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

/// An image in a tab of its own. The tab is there to look at it and is never saved.
///
/// ```ignore
/// let mut tab = PicturePreview::new();                       // cheap, no widgets
/// let root = tab.mount(&mut ui, Some(editor_slot));
/// tab.open(&mut ui, path)?;                                  // decodes the file
/// tab.layout(&mut ui, editor_rect);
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
    pub fn mount(&mut self, ui: &mut Ui, parent: Option<WidgetId>) -> WidgetId {
        if let Some(existing) = self.view {
            return existing;
        }
        let id = match parent {
            Some(p) => ui.add_child(p, ImageInspector::new()),
            None => ui.add(ImageInspector::new()),
        };
        self.anchored = parent.is_some();
        self.view = Some(id);
        if let Some(picture) = &self.picture
            && let Some(view) = ui.get_mut::<ImageInspector>(id)
        {
            show_in(view, picture);
        }
        id
    }

    /// Takes the viewer out of the `Ui`. The picture stays loaded for a later [`mount`](Self::mount).
    pub fn unmount(&mut self, ui: &mut Ui) {
        if let Some(id) = self.view.take() {
            ui.remove(id);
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
            && let Some(view) = ui.get_mut::<ImageInspector>(id)
        {
            show_in(view, &picture);
        }
        self.picture = Some(picture);
    }

    /// Lets go of the picture (a closed tab frees what it held).
    pub fn clear(&mut self, ui: &mut Ui) {
        self.picture = None;
        if let Some(id) = self.view
            && let Some(view) = ui.get_mut::<ImageInspector>(id)
        {
            view.show_nothing();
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
        self.shown(ui)?.size_line(self.bounds)
    }

    fn shown<'a>(&self, ui: &'a Ui) -> Option<&'a ImageInspector> {
        ui.get::<ImageInspector>(self.view?)
    }

    fn with_view<T>(&self, ui: &mut Ui, change: impl FnOnce(&mut ImageView) -> T) -> Option<T> {
        ui.get_mut::<ImageInspector>(self.view?).map(|view| view.change_view(change))
    }

    /// Changes the zoom, which gets the size of the image and that of its room as well.
    fn zoom(&self, ui: &mut Ui, change: impl FnOnce(&mut Zoom, Vec2, Vec2)) {
        self.with_view(ui, |view| view.with_view(self.bounds, change));
    }

    /// Back to fitted.
    pub fn fit(&mut self, ui: &mut Ui) {
        self.zoom(ui, |zoom, _, _| zoom.fit());
    }

    /// One picture pixel to a screen pixel.
    pub fn actual_size(&mut self, ui: &mut Ui) {
        self.zoom(ui, |zoom, _, _| zoom.real_size());
    }

    /// Zooms by whole steps (`1` in, `-1` out) round the middle.
    pub fn zoom_steps(&mut self, ui: &mut Ui, steps: i32) {
        self.zoom(ui, |zoom, content, room| zoom.zoom_by(STEP.powi(steps), Vec2::ZERO, content, room));
    }

    /// Zooms to cover the whole room.
    pub fn cover(&mut self, ui: &mut Ui) {
        self.zoom(ui, Zoom::cover);
    }

    /// Turns the picture a quarter clockwise.
    pub fn turn(&mut self, ui: &mut Ui) {
        self.with_view(ui, ImageView::turn);
    }

    /// Shows or hides the checkerboard behind the picture. Gives whether it is shown now.
    pub fn toggle_checkerboard(&mut self, ui: &mut Ui) -> bool {
        let toggle = |view: &mut ImageView| {
            view.has_checks = !view.has_checks;
            view.has_checks
        };
        self.with_view(ui, toggle).unwrap_or(false)
    }

    /// Shows or hides the pixel grid. Gives whether it is on now.
    pub fn toggle_pixel_grid(&mut self, ui: &mut Ui) -> bool {
        let toggle = |view: &mut ImageView| {
            view.has_grid = !view.has_grid;
            view.has_grid
        };
        self.with_view(ui, toggle).unwrap_or(false)
    }

    /// Changes the light of an HDR image. Gives what `change` says, and nothing for any other image.
    fn with_light(&self, ui: &mut Ui, change: impl FnOnce(&mut ImageInspector) -> String) -> Option<String> {
        ui.get_mut::<ImageInspector>(self.view?).filter(|view| view.is_hdr()).map(change)
    }

    /// Whether the shown image is an HDR one (`.hdr`, `.exr`, `.pfm`).
    #[must_use]
    pub fn is_hdr(&self, ui: &Ui) -> bool {
        self.shown(ui).is_some_and(ImageInspector::is_hdr)
    }

    /// Changes the exposure of an HDR image by quarters of a stop, or by whole ones. Says the exposure and the tone map now.
    pub fn step_exposure(&mut self, ui: &mut Ui, steps: i32, whole: bool) -> Option<String> {
        self.with_light(ui, |view| {
            view.step_exposure(steps, whole);
            format!("Exposure {:+.2} EV, {}", view.look().ev, view.look().tone_map_name())
        })
    }

    /// Switches an overlay of an HDR image. Says what it did.
    pub fn toggle_overlay(&mut self, ui: &mut Ui, overlay: Overlay) -> Option<String> {
        self.with_light(ui, |view| {
            let name = match overlay {
                Overlay::FalseColor => "False color",
                Overlay::Zebras => "Out-of-gamut zebras",
                Overlay::Split => "Split with clipped screen",
            };
            format!("{name} {}", if view.toggle(overlay) == Some(true) { "on" } else { "off" })
        })
    }

    /// Goes on to the next tone map of an HDR image, and says which one that is.
    pub fn cycle_tonemap(&mut self, ui: &mut Ui) -> Option<String> {
        self.with_light(ui, |view| {
            view.change_look(HdrLook::next_tone_map);
            format!("Tone map {}", view.look().tone_map_name())
        })
    }

    /// Whether the checkerboard is on.
    #[must_use]
    pub fn checkerboard(&self, ui: &Ui) -> bool {
        self.shown(ui).is_some_and(|shown| shown.view().has_checks)
    }

    /// Whether the pixel grid is on (it shows only when zoomed in far enough).
    #[must_use]
    pub fn pixel_grid(&self, ui: &Ui) -> bool {
        self.shown(ui).is_some_and(|shown| shown.view().has_grid)
    }

    /// The text of the corner with format and file size, `None` without an image.
    #[must_use]
    pub fn readout(&self, ui: &Ui) -> Option<String> {
        self.shown(ui)?.facts_line(self.bounds)
    }
}

fn show_in(view: &mut ImageInspector, picture: &LoadedPicture) {
    let (image, facts) = (picture.image.clone(), picture.facts());
    match &picture.hdr {
        Some(light) => view.show_hdr(light.clone(), image, facts),
        None => view.show(image, facts),
    }
}

/// What is said when a picture was opened.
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

    /// A status-bar line.
    #[must_use]
    pub fn status(&self) -> String {
        format!("{}, {} by {}", self.name, self.width, self.height)
    }
}
