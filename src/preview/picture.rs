//! An image in a tab of its own, and reading the file it's in.
//!
//! How it is looked at is Horizon's [`ImageView`]: fitted at first, zoomed with the wheel, moved by dragging, turned with `R`.
//! Added here are the facts in the corner, that is the format, the size of the file, the size of the image, the zoom and
//! the color under the pointer, and how an HDR image is shown.
//!
//! Those (`.hdr`, `.exr`, `.pfm`) keep their floating point pixels (see [`super::hdr`]). `[` and `]` step the exposure a
//! quarter stop, with Shift a whole stop, and `\` puts it back to 0. `T` goes through the tone maps, `F` shows false colors,
//! `Z` marks what is out of gamut, and `S` compares with a clipped screen.
//!
//! An image of 512 px or less each way is drawn with hard edges, so that pixel art stays sharp, a larger one smoothly until
//! it is seen from close by.

use horizon_ui::look::text;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use glam::Vec2;
use horizon_core::{Color, Origin, Rect};
use horizon_graphics::{Canvas, Filter, Font, Image};
use horizon_input::{Event, InputEvent, Key, MouseButton, Phase};
use horizon_layout::Style;
use horizon_ui::image_view::{ImageView, STEP, Zoom};
use horizon_ui::{Action, Cursor, EventCtx, Paint, Theme, Ui, Widget, WidgetId};

use super::PreviewEvent;
use super::hdr::{EV_STEP, EV_STOP, HdrBuffer, HdrProbe, Look, MAX_EV, MIN_EV, Tonemap};
use super::links::PreviewScope;

/// Bigger than this either way and a picture is drawn smoothed (`DawnScene.SMOOTH_FROM`).
pub const SMOOTH_FROM: u32 = 512;
/// The longest side a picture shown inside a Markdown page keeps (`MARKDOWN_IMAGE_MAX_EDGE`).
pub const MARKDOWN_IMAGE_MAX_EDGE: u32 = 2048;
/// Largest file that is read for a picture.
pub const MAX_PICTURE_BYTES: u64 = 256 * 1024 * 1024;
/// The action a [`PictureView`] sends when Escape is pressed and [`PictureView::close_on_escape`] is on.
pub const PICTURE_CLOSE: &str = "hex.preview.picture.close";

/// Space between a HUD card or pill and the corner of the viewport.
pub(super) const HUD_MARGIN: f32 = 12.0;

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
// The viewer widget
// ---------------------------------------------------------------------------------------------

/// An image to look at closely: see the module documentation for the controls.
pub struct PictureView {
    view: ImageView,
    /// The size of the corner text in pixels.
    pub info_px: f32,
    /// Whether the corner text is shown.
    pub show_info: bool,
    /// Whether Escape sends [`PICTURE_CLOSE`].
    pub close_on_escape: bool,
    /// The format and size of the file, said before the image's size in the corner.
    format: String,
    bytes: u64,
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
            view: ImageView::new(None).with_zoom(),
            info_px: 12.0,
            show_info: true,
            close_on_escape: false,
            format: String::new(),
            bytes: 0,
            hdr: None,
            exposure: 0.0,
            tonemap: Tonemap::default(),
            false_color: false,
            zebras: false,
            split: false,
            split_ratio: 0.5,
            dragging_split: false,
            zebra_phase: 0.0,
        }
    }

    /// Shows `picture` fitted and unturned (another picture starts fresh, nothing of how the last
    /// was looked at is kept). `None` shows nothing. The squares behind it and the grid stay as set.
    pub fn set_picture(&mut self, picture: Option<&LoadedPicture>) {
        self.view.set_image(picture.map(|p| p.image.clone()));
        self.view.reset();
        *self = Self {
            format: picture.map(LoadedPicture::format).unwrap_or_default(),
            bytes: picture.map_or(0, |p| p.bytes),
            hdr: picture.and_then(|p| p.hdr.clone()),
            info_px: self.info_px,
            show_info: self.show_info,
            close_on_escape: self.close_on_escape,
            view: std::mem::take(&mut self.view),
            ..Self::new()
        };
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
        let is_large = buffer.width().max(buffer.height()) > SMOOTH_FROM;
        let filter = if is_large { Filter::Linear } else { Filter::Nearest };
        if let Ok(image) = buffer.image_look(&self.look(), filter) {
            self.view.set_image(Some(image));
        }
    }

    /// The pixel under the pointer of an HDR image, with the exposure and tone map as shown.
    #[must_use]
    pub fn probe(&self) -> Option<HdrProbe> {
        let (x, y) = self.view.pixel()?;
        self.hdr.as_ref()?.probe(x, y, self.exposure, self.tonemap)
    }

    /// Where the pointer is on the image and what color is there: `x 12, y 30   #1E90FF`, with the alpha in percent when one
    /// can see through.
    #[must_use]
    pub fn color_line(&self) -> Option<String> {
        let ((x, y), [red, green, blue, alpha]) = (self.view.pixel()?, self.view.color()?);
        let line = format!("x {x}, y {y}   #{red:02X}{green:02X}{blue:02X}");
        Some(if alpha == u8::MAX { line } else { format!("{line}   {:.0} %", f32::from(alpha) / 2.55) })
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

    /// The image and how it is looked at.
    #[must_use]
    pub const fn view(&self) -> &ImageView {
        &self.view
    }

    /// See [`Self::view`].
    pub const fn view_mut(&mut self) -> &mut ImageView {
        &mut self.view
    }

    /// The picture's size and zoom, `None` without a picture.
    #[must_use]
    pub fn info(&self, bounds: Rect) -> Option<String> {
        self.view.image()?;
        let size = self.view.content_size().as_uvec2();
        Some(info_line(size.x, size.y, self.view.percent(bounds)))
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

    /// What an HDR image does with an event of its own: the line of the comparison and the keys for its light.
    fn event_hdr(&mut self, ctx: &mut EventCtx, event: &Event) -> bool {
        let image = self.view.target_rect(ctx.bounds);
        match &event.event {
            InputEvent::Pointer(p) => match p.phase {
                Phase::Down if self.split && matches!(p.button, MouseButton::Left | MouseButton::Middle) => {
                    let split_x = image.x + image.width * self.split_ratio;
                    let is_near = (p.position.x - split_x).abs() <= 14.0;
                    if !is_near || !image.contains(p.position) || !ctx.bounds.contains(p.position) {
                        return false;
                    }
                    self.dragging_split = true;
                    ctx.focus();
                    ctx.capture();
                }
                Phase::Move if self.dragging_split => {
                    self.split_ratio = ((p.position.x - image.x) / image.width.max(1.0)).clamp(0.05, 0.95);
                    self.reshade();
                }
                Phase::Up | Phase::Cancel if self.dragging_split => {
                    self.dragging_split = false;
                    ctx.release();
                }
                _ => return false,
            },
            InputEvent::Key { key, down: true, .. }
                if ctx.focused && !event.modifiers.primary() && !event.modifiers.alt =>
            {
                match key {
                    Key::LeftBracket => self.step_exposure(-1, event.modifiers.shift),
                    Key::RightBracket => self.step_exposure(1, event.modifiers.shift),
                    Key::BackSlash => self.set_exposure(0.0),
                    Key::T => self.cycle_tonemap(),
                    Key::F => _ = self.toggle_overlay(0),
                    Key::Z => _ = self.toggle_overlay(1),
                    Key::S => _ = self.toggle_overlay(2),
                    _ => return false,
                }
                ctx.emit(Action::Changed);
            }
            _ => return false,
        }
        ctx.redraw();
        ctx.consume();
        true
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

impl Widget for PictureView {
    fn measure(&self, font: &Font, available: Vec2) -> Vec2 {
        self.view.measure(font, available)
    }

    fn focusable(&self) -> bool {
        self.view.focusable()
    }

    fn cursor(&self, bounds: Rect, point: Vec2) -> Option<Cursor> {
        self.view.cursor(bounds, point)
    }

    fn tick(&mut self, ctx: &mut EventCtx, dt: f32) {
        self.view.tick(ctx, dt);
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let (theme, bounds) = (ctx.theme, ctx.bounds);
        if bounds.is_empty() {
            return;
        }
        let ui_font = Font::ui();
        let mono_font = Font::mono();
        ctx.canvas.fill_rect(bounds, theme.background);
        if self.view.image().is_none() {
            return;
        }
        self.view.paint(ctx);
        // The line between a clipped screen and the HDR image.
        if self.hdr.is_some() && self.split {
            let rect = self.view.target_rect(bounds);
            ctx.canvas.clipped(bounds, |canvas| {
                let split_x = rect.x + rect.width * self.split_ratio;
                paint_wipe(canvas, theme, rect, split_x);
                let sdr_pos = Vec2::new(rect.x + 8.0, rect.y + 8.0);
                let hdr_pos = Vec2::new((split_x + 8.0).min(rect.right() - 40.0), rect.y + 8.0);
                let _ = canvas.text(&ui_font, "SDR", sdr_pos, self.info_px, theme.text);
                let _ = canvas.text(&ui_font, "HDR", hdr_pos, self.info_px, theme.text);
            });
        }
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
            let pixel = self.probe().map(|p| p.line()).or_else(|| self.color_line());
            let mut lines: Vec<String> = [pixel, self.hdr_status()].into_iter().flatten().collect();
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
        if self.view.image().is_none() || !ctx.enabled || self.hdr.is_some() && self.event_hdr(ctx, event) {
            return;
        }
        if self.close_on_escape
            && ctx.focused
            && matches!(event.event, InputEvent::Key { key: Key::Escape, down: true, .. })
        {
            ctx.emit(Action::Custom(PICTURE_CLOSE.to_owned()));
            ctx.consume();
            return;
        }
        self.view.event(ctx, event);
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

    /// Gives the corner text its size from the workbench theme.
    pub fn apply_theme(&mut self, ui: &mut Ui, theme: &crate::theme::Theme) {
        let Some(id) = self.view else {
            return;
        };
        let px = text::SMALL;
        if let Some(view) = ui.get_mut::<PictureView>(id) {
            view.info_px = px;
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

    fn with_view<T>(&self, ui: &mut Ui, change: impl FnOnce(&mut ImageView) -> T) -> Option<T> {
        ui.get_mut::<PictureView>(self.view?).map(|view| change(view.view_mut()))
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
            .is_some_and(|v| v.view().has_checks)
    }

    /// Whether the pixel grid is on (it shows only when zoomed in far enough).
    #[must_use]
    pub fn pixel_grid(&self, ui: &Ui) -> bool {
        self.view
            .and_then(|id| ui.get::<PictureView>(id))
            .is_some_and(|v| v.view().has_grid)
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
