//! Floating `QuickLook` preview card (`720x520`) opened from the Explorer with `Space`.
//!
//! Displays a syntax-tinted excerpt for code/text files, dimensions/format metadata for images,
//! or size/encoding summary for binaries. Keyboard controls while open:
//! - `Up` / `Down`: preview the previous/next Explorer row live
//! - `Enter`: open the file in the editor
//! - `Space` / `Escape`: close the preview card

use std::fs;
use std::path::{Path, PathBuf};

use glam::{Vec2, vec2};
use horizon_core::{Color, Rect};
use horizon_graphics::{Canvas, Font, TextOptions};
use horizon_input::{Event, InputEvent, Key, MouseButton, Phase};
use horizon_ui::theme::TextRole;
use horizon_ui::{Action, EventCtx, Paint, Widget};

use super::facts::{format_size, format_size_exact, looks_like_text, parse_image_header};
use crate::words::counted;

/// Default card dimensions requested by the Explorer `QuickLook` spec.
pub const QUICKLOOK_WIDTH: f32 = 720.0;
pub const QUICKLOOK_HEIGHT: f32 = 520.0;

const MAX_READ_BYTES: u64 = 128 * 1024;
const MAX_LINES: usize = 28;
const HEADER_H: f32 = 42.0;
const FOOTER_H: f32 = 28.0;

/// What a `QuickLookView` shows for the inspected file.
#[derive(Clone, Debug)]
pub enum QuickLookContent {
    Text {
        lines: Vec<String>,
        total_lines: Option<usize>,
        encoding: &'static str,
        truncated: bool,
    },
    Image {
        format: String,
        width: u32,
        height: u32,
    },
    Binary {
        summary: String,
    },
    Directory {
        entries: usize,
    },
    Error(String),
}

/// Loads lightweight metadata and preview content for `path` without stalling on huge files.
#[must_use]
pub fn load_quicklook(path: &Path) -> (String, QuickLookContent) {
    let meta = match fs::metadata(path) {
        Ok(m) => m,
        Err(err) => {
            return (
                "Unavailable".to_owned(),
                QuickLookContent::Error(format!("Cannot read file: {err}")),
            );
        }
    };
    if meta.is_dir() {
        let count = fs::read_dir(path)
            .map(|rd| rd.flatten().count())
            .unwrap_or(0);
        return (
            counted(count, "item"),
            QuickLookContent::Directory { entries: count },
        );
    }

    let size_bytes = meta.len();
    let size_label = format_size(size_bytes);
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    let bytes = match fs::File::open(path) {
        Ok(file) => {
            use std::io::Read;
            let mut buf = Vec::new();
            let _ = file.take(MAX_READ_BYTES).read_to_end(&mut buf);
            buf
        }
        Err(err) => {
            return (
                size_label,
                QuickLookContent::Error(format!("Cannot open file: {err}")),
            );
        }
    };

    if matches!(
        ext.as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp" | "tga" | "hdr" | "exr"
    ) && let Some(info) = parse_image_header(&bytes)
    {
        return (
            format!("{size_label} \u{b7} {}\u{d7}{}", info.width, info.height),
            QuickLookContent::Image {
                format: info.format,
                width: info.width,
                height: info.height,
            },
        );
    }

    if looks_like_text(path) {
        let encoding = if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
            "UTF-8 BOM"
        } else {
            "UTF-8"
        };
        let text = String::from_utf8_lossy(&bytes);
        let all_lines: Vec<&str> = text.lines().collect();
        let total = if size_bytes <= MAX_READ_BYTES {
            Some(all_lines.len())
        } else {
            None
        };
        let lines: Vec<String> = all_lines
            .iter()
            .take(MAX_LINES)
            .map(|l| l.replace('\t', "    "))
            .collect();
        let truncated = all_lines.len() > MAX_LINES || size_bytes > MAX_READ_BYTES;
        let subtitle = match total {
            Some(n) => format!("{size_label} \u{b7} {} \u{b7} {encoding}", counted(n, "line")),
            None => format!("{size_label} \u{b7} {encoding} (excerpt)"),
        };
        return (
            subtitle,
            QuickLookContent::Text {
                lines,
                total_lines: total,
                encoding,
                truncated,
            },
        );
    }

    let summary = format!(
        "Binary file ({}) \u{b7} {}",
        format_size_exact(size_bytes),
        if ext.is_empty() { "no extension" } else { &ext }
    );
    (size_label, QuickLookContent::Binary { summary })
}

/// Floating `QuickLook` preview card widget.
pub struct QuickLookView {
    path: Option<PathBuf>,
    subtitle: String,
    content: QuickLookContent,
}

impl QuickLookView {
    #[must_use]
    pub fn new() -> Self {
        Self {
            path: None,
            subtitle: String::new(),
            content: QuickLookContent::Binary {
                summary: String::new(),
            },
        }
    }

    pub fn show_path(&mut self, path: PathBuf) {
        let (subtitle, content) = load_quicklook(&path);
        self.path = Some(path);
        self.subtitle = subtitle;
        self.content = content;
    }

    #[must_use]
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }
}

impl Default for QuickLookView {
    fn default() -> Self {
        Self::new()
    }
}

impl Widget for QuickLookView {
    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        Vec2::new(
            QUICKLOOK_WIDTH.min(available.x.max(240.0)),
            QUICKLOOK_HEIGHT.min(available.y.max(180.0)),
        )
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let bounds = ctx.bounds;
        let theme = ctx.theme;
        let font = ctx.font;
        let title_px = theme.text_size(13.0, TextRole::Body);
        let body_px = theme.text_size(12.0, TextRole::Body);
        let caption_px = theme.text_size(11.0, TextRole::Caption);

        ctx.canvas.rounded_rect(bounds, 8.0, theme.surface);
        ctx.canvas.stroke_rect(bounds, 8.0, 1.0, theme.border);

        let name = self
            .path
            .as_deref()
            .and_then(Path::file_name)
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "QuickLook".to_owned());

        // Header
        draw_text_mid(
            ctx.canvas,
            font,
            &name,
            bounds.x + 14.0,
            bounds.y + 15.0,
            title_px,
            theme.text,
        );
        draw_text_mid(
            ctx.canvas,
            font,
            &self.subtitle,
            bounds.x + 14.0,
            bounds.y + 31.0,
            caption_px,
            theme.muted,
        );
        ctx.canvas.line(
            vec2(bounds.x, bounds.y + HEADER_H),
            vec2(bounds.right(), bounds.y + HEADER_H),
            1.0,
            theme.border.with_alpha(0.6),
        );

        let body = Rect::new(
            bounds.x + 12.0,
            bounds.y + HEADER_H + 8.0,
            (bounds.width - 24.0).max(0.0),
            (bounds.height - HEADER_H - FOOTER_H - 16.0).max(0.0),
        );
        ctx.canvas.clipped(body, |c| match &self.content {
            QuickLookContent::Text {
                lines, truncated, ..
            } => {
                let line_h = (body_px * 1.38).max(15.0);
                let mut y = body.y + 8.0;
                for (i, line) in lines.iter().enumerate() {
                    if y + line_h > body.bottom() {
                        break;
                    }
                    let num = format!("{:>3}", i + 1);
                    draw_text_mid(
                        c,
                        font,
                        &num,
                        body.x,
                        y,
                        caption_px,
                        theme.muted.with_alpha(0.65),
                    );
                    let tint = syntax_tint(line, theme.text, theme.muted);
                    draw_text_mid(c, font, line, body.x + 34.0, y, body_px, tint);
                    y += line_h;
                }
                if *truncated && y + 10.0 <= body.bottom() {
                    draw_text_mid(
                        c,
                        font,
                        "\u{2026} (press Enter to open the full file)",
                        body.x + 34.0,
                        y,
                        caption_px,
                        theme.muted,
                    );
                }
            }
            QuickLookContent::Image {
                format,
                width,
                height,
            } => {
                let label = format!("{format} image \u{b7} {width} \u{d7} {height} px");
                draw_text_mid(
                    c,
                    font,
                    &label,
                    body.x + 8.0,
                    body.center().y - 8.0,
                    title_px,
                    theme.text,
                );
                draw_text_mid(
                    c,
                    font,
                    "Press Enter to open in the Image Viewer",
                    body.x + 8.0,
                    body.center().y + 14.0,
                    caption_px,
                    theme.muted,
                );
            }
            QuickLookContent::Binary { summary } => {
                draw_text_mid(
                    c,
                    font,
                    summary,
                    body.x + 8.0,
                    body.center().y,
                    title_px,
                    theme.text,
                );
            }
            QuickLookContent::Directory { entries } => {
                draw_text_mid(
                    c,
                    font,
                    &format!("Folder with {}", counted(*entries, "item")),
                    body.x + 8.0,
                    body.center().y,
                    title_px,
                    theme.text,
                );
            }
            QuickLookContent::Error(err) => {
                draw_text_mid(
                    c,
                    font,
                    err,
                    body.x + 8.0,
                    body.center().y,
                    title_px,
                    Color::rgb(0.95, 0.45, 0.42),
                );
            }
        });

        // Footer
        let fy = bounds.bottom() - FOOTER_H;
        ctx.canvas.line(
            vec2(bounds.x, fy),
            vec2(bounds.right(), fy),
            1.0,
            theme.border.with_alpha(0.6),
        );
        draw_text_mid(
            ctx.canvas,
            font,
            "Up/Down: prev/next   Enter: open in editor   Space/Esc: close",
            bounds.x + 14.0,
            fy + FOOTER_H * 0.5,
            caption_px,
            theme.muted,
        );
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        match event.event {
            InputEvent::Key {
                key,
                down: true,
                repeat: false,
            } => {
                let cmd = match key {
                    Key::Escape | Key::Space => "quicklook:close",
                    Key::Enter | Key::KeypadEnter => "quicklook:open",
                    Key::Up => "quicklook:prev",
                    Key::Down => "quicklook:next",
                    _ => return,
                };
                ctx.consume();
                ctx.emit(Action::Custom(cmd.to_owned()));
            }
            InputEvent::Pointer(p)
                if p.button == MouseButton::Left
                    && p.phase == Phase::Down
                    && !ctx.bounds.contains(p.position) =>
            {
                ctx.emit(Action::Custom("quicklook:close".to_owned()));
            }
            _ => {}
        }
    }
}

fn syntax_tint(line: &str, text: Color, muted: Color) -> Color {
    let t = line.trim_start();
    if t.starts_with("//") || t.starts_with('#') || t.starts_with("/*") || t.starts_with('*') {
        muted
    } else if t.starts_with("pub ")
        || t.starts_with("fn ")
        || t.starts_with("struct ")
        || t.starts_with("enum ")
        || t.starts_with("impl ")
        || t.starts_with("use ")
        || t.starts_with("class ")
        || t.starts_with("def ")
        || t.starts_with("let ")
        || t.starts_with("const ")
    {
        Color::rgb(0.62, 0.78, 0.98)
    } else if t.contains('"') {
        Color::rgb(0.76, 0.88, 0.62)
    } else {
        text
    }
}

fn draw_text_mid(
    canvas: &mut Canvas,
    font: &Font,
    text: &str,
    x: f32,
    cy: f32,
    px: f32,
    color: Color,
) {
    let layout = font.layout_shared(text, px, &TextOptions::default());
    canvas.draw_text(
        font,
        &layout,
        vec2(x, cy - layout.size.y * 0.5),
        px,
        1.0,
        color,
    );
}
