//! The popover of an inspector field: a colour picker for a colour, and a curve editor for an
//! easing. A drag in it previews the field, and letting go records one step of undo.

use glam::Vec2;
use horizon_core::{Color, Rect};
use horizon_graphics::Canvas;
use horizon_ui::Paint;

use super::document::{number, unquote};
use super::inspector::Property;
use super::{Hit, Region, label, thumbs};

/// What of the popover is being dragged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Part {
    /// The square of saturation and value.
    Shade,
    Hue,
    Alpha,
    /// A control point of the curve, 0 or 1.
    Point(usize),
}

const SWATCHES: [u32; 8] = [
    0xFFFFFF, 0x222222, 0xE66F67, 0xF2B864, 0x5BBF98, 0x63A7EE, 0x9B7BE8, 0x000000,
];

/// The easings offered, by the name a script uses and their two control points.
const EASINGS: [(&str, [f32; 4]); 5] = [
    ("linear", [0.25, 0.25, 0.75, 0.75]),
    ("ease", [0.25, 0.1, 0.25, 1.0]),
    ("ease_in", [0.42, 0.0, 1.0, 1.0]),
    ("ease_out", [0.0, 0.0, 0.58, 1.0]),
    ("ease_in_out", [0.42, 0.0, 0.58, 1.0]),
];
const EASING_TITLES: [&str; 5] = ["Linear", "Ease", "In", "Out", "In-out"];

enum Kind {
    Color {
        hsva: [f32; 4],
        /// How the file wrote it: with `#`, in quotes.
        hash: bool,
        quoted: bool,
        /// Whether the file gave it an alpha.
        alpha: bool,
    },
    Curve {
        points: [f32; 4],
        /// The field holds the name of an easing, not numbers.
        named: bool,
    },
}

pub(super) struct Popover {
    /// The entity whose field this is.
    pub id: usize,
    pub property: Property,
    kind: Kind,
    /// The readout, made when the value changes.
    text: String,
    /// The field's box, which the popover stands beside.
    anchor: Rect,
    /// Where it was last painted.
    plot: std::cell::Cell<[Rect; 3]>,
}

fn byte(value: f32) -> u32 {
    (value.clamp(0.0, 1.0) * 255.0).round() as u32
}

fn bezier(points: [f32; 4], t: f32) -> Vec2 {
    let u = 1.0 - t;
    let first = Vec2::new(points[0], points[1]);
    let second = Vec2::new(points[2], points[3]);
    first * (3.0 * u * u * t) + second * (3.0 * u * t * t) + Vec2::ONE * (t * t * t)
}

/// The points an easing field holds: four numbers or a name.
pub(super) fn curve_points(raw: &str) -> [f32; 4] {
    let name = unquote(raw);
    if let Some((_, points)) = EASINGS.iter().find(|(known, _)| *known == name) {
        return *points;
    }
    let mut points = EASINGS[0].1;
    let inside = raw
        .split_once(['(', '['])
        .map_or(raw, |(_, rest)| rest)
        .trim_end_matches([')', ']']);
    for (slot, part) in points.iter_mut().zip(inside.split(',')) {
        if let Some(value) = number(part) {
            *slot = value;
        }
    }
    points
}

/// Draws an easing into `area`, `y` from 0 at the bottom to 1 at the top.
pub(super) fn paint_curve(canvas: &mut Canvas, area: Rect, points: [f32; 4], ink: Color) {
    let at = |p: Vec2| Vec2::new(area.x + p.x * area.width, area.bottom() - p.y * area.height);
    let mut from = at(Vec2::ZERO);
    for step in 1..=32 {
        let to = at(bezier(points, step as f32 / 32.0));
        canvas.line(from, to, 1.5, ink);
        from = to;
    }
}

impl Popover {
    pub fn color(id: usize, property: Property, raw: &str, anchor: Rect) -> Self {
        let color = super::prefabs::parse_tint(raw).unwrap_or(Color::WHITE);
        let trimmed = raw.trim();
        let plain = trimmed.trim_matches('"');
        let digits = plain
            .trim_start_matches('#')
            .trim_start_matches("0x")
            .trim_start_matches("0X");
        let mut popover = Self {
            id,
            property,
            kind: Kind::Color {
                hsva: color.to_hsva(),
                hash: plain.starts_with('#'),
                quoted: trimmed.starts_with('"'),
                alpha: digits.len() == 8,
            },
            text: String::new(),
            anchor,
            plot: std::cell::Cell::new([Rect::ZERO; 3]),
        };
        popover.describe();
        popover
    }

    pub fn curve(id: usize, property: Property, raw: &str, anchor: Rect) -> Self {
        let named = raw.trim_start().starts_with('"');
        let mut popover = Self {
            id,
            property,
            kind: Kind::Curve {
                points: curve_points(raw),
                named,
            },
            text: String::new(),
            anchor,
            plot: std::cell::Cell::new([Rect::ZERO; 3]),
        };
        popover.describe();
        popover
    }

    fn describe(&mut self) {
        use std::fmt::Write;
        self.text.clear();
        match &self.kind {
            Kind::Color { hsva, .. } => {
                let color = Color::from_hsva(hsva[0], hsva[1], hsva[2], hsva[3]);
                let _ = write!(
                    self.text,
                    "#{:02X}{:02X}{:02X}  RGBA {} {} {} {}",
                    byte(color.r),
                    byte(color.g),
                    byte(color.b),
                    byte(color.r),
                    byte(color.g),
                    byte(color.b),
                    byte(color.a)
                );
            }
            Kind::Curve { points, .. } => {
                let _ = write!(
                    self.text,
                    "({:.2}, {:.2}, {:.2}, {:.2})",
                    points[0], points[1], points[2], points[3]
                );
            }
        }
    }

    /// The value as the file is to write it.
    pub fn value(&self) -> String {
        match &self.kind {
            Kind::Color {
                hsva,
                hash,
                quoted,
                alpha,
            } => {
                let color = Color::from_hsva(hsva[0], hsva[1], hsva[2], hsva[3]);
                let mut hex = format!(
                    "{}{:02X}{:02X}{:02X}",
                    if *hash { "#" } else { "0x" },
                    byte(color.r),
                    byte(color.g),
                    byte(color.b)
                );
                if *alpha || byte(color.a) != 255 {
                    hex.push_str(&format!("{:02X}", byte(color.a)));
                }
                if *quoted || *hash {
                    format!("\"{hex}\"")
                } else {
                    hex
                }
            }
            Kind::Curve { points, named } => {
                if *named {
                    let name = EASINGS
                        .iter()
                        .find(|(_, known)| known == points)
                        .map_or("linear", |&(name, _)| name);
                    format!("\"{name}\"")
                } else {
                    let round = |value: f32| (value * 100.0).round() / 100.0;
                    format!(
                        "({}, {}, {}, {})",
                        round(points[0]),
                        round(points[1]),
                        round(points[2]),
                        round(points[3])
                    )
                }
            }
        }
    }

    /// Takes a preset: a swatch of the picker or an easing of the curve.
    pub fn preset(&mut self, index: usize) {
        match &mut self.kind {
            Kind::Color { hsva, .. } => {
                if let Some(&packed) = SWATCHES.get(index) {
                    let part = |shift: u32| ((packed >> shift) & 0xFF) as u8;
                    let next = Color::rgb8(part(16), part(8), part(0)).to_hsva();
                    *hsva = [next[0], next[1], next[2], hsva[3]];
                }
            }
            Kind::Curve { points, .. } => {
                if let Some((_, next)) = EASINGS.get(index) {
                    *points = *next;
                }
            }
        }
        self.describe();
    }

    /// Follows the pointer in `part`. Whether the value changed.
    pub fn drag(&mut self, part: Part, point: Vec2) -> bool {
        let [shade, hue, alpha] = self.plot.get();
        let across = |area: Rect| ((point.x - area.x) / area.width.max(1.0)).clamp(0.0, 1.0);
        let changed = match (&mut self.kind, part) {
            (Kind::Color { hsva, .. }, Part::Shade) => {
                hsva[1] = across(shade);
                hsva[2] = ((shade.bottom() - point.y) / shade.height.max(1.0)).clamp(0.0, 1.0);
                true
            }
            (Kind::Color { hsva, .. }, Part::Hue) => {
                hsva[0] = across(hue) * 359.9;
                true
            }
            (Kind::Color { hsva, .. }, Part::Alpha) => {
                hsva[3] = across(alpha);
                true
            }
            (Kind::Curve { points, named }, Part::Point(index)) if !*named && index < 2 => {
                points[index * 2] = across(shade);
                points[index * 2 + 1] =
                    ((shade.bottom() - point.y) / shade.height.max(1.0)).clamp(-0.5, 1.5);
                true
            }
            _ => false,
        };
        if changed {
            self.describe();
        }
        changed
    }

    fn frame(&self, area: Rect) -> Rect {
        let size = match self.kind {
            Kind::Color { .. } => Vec2::new(228.0, 252.0),
            Kind::Curve { .. } => Vec2::new(228.0, 278.0),
        };
        let mut x = self.anchor.x - size.x - 10.0;
        if x < area.x + 8.0 {
            x = (self.anchor.right() + 10.0).min(area.right() - size.x - 8.0);
        }
        let y = (self.anchor.y - 24.0)
            .min(area.bottom() - size.y - 8.0)
            .max(area.y + 8.0);
        Rect::new(x.max(area.x + 8.0).round(), y.round(), size.x, size.y)
    }

    pub fn paint(&self, ctx: &mut Paint<'_>, area: Rect, hits: &mut Vec<Region>) {
        let t = ctx.theme;
        let font = ctx.font;
        let frame = self.frame(area);
        ctx.canvas.rounded_rect(frame, 8.0, t.floating());
        ctx.canvas.stroke_rect(frame, 8.0, 1.0, t.hairline_strong());
        hits.push(Region::new(frame, Hit::PopoverBody, ""));
        let inner = Rect::new(frame.x + 10.0, frame.y + 8.0, frame.width - 20.0, 0.0);
        label(
            ctx.canvas,
            font,
            match self.kind {
                Kind::Color { .. } => "Colour",
                Kind::Curve { .. } => "Curve",
            },
            inner.x,
            inner.y,
            t.text,
        );
        let close = Rect::new(frame.right() - 28.0, frame.y + 5.0, 22.0, 22.0);
        label(
            ctx.canvas,
            font,
            "\u{d7}",
            close.x + 6.0,
            close.y + 3.0,
            t.readable_muted(),
        );
        hits.push(Region::new(close, Hit::PopoverClose, "Close (Escape)"));
        let mut y = inner.y + 24.0;
        match &self.kind {
            Kind::Color { hsva, .. } => {
                let pure = Color::from_hsva(hsva[0], 1.0, 1.0, 1.0);
                let shade = Rect::new(inner.x, y, inner.width, 120.0);
                ctx.canvas.gradient(shade, 0.0, Color::WHITE, pure, true);
                ctx.canvas.gradient(
                    shade,
                    0.0,
                    Color::rgba(0.0, 0.0, 0.0, 0.0),
                    Color::rgba(0.0, 0.0, 0.0, 1.0),
                    false,
                );
                let at = Vec2::new(
                    shade.x + hsva[1] * shade.width,
                    shade.bottom() - hsva[2] * shade.height,
                );
                ctx.canvas.clipped(shade, |canvas| {
                    canvas.stroke_circle(at, 5.0, 2.0, Color::WHITE);
                    canvas.stroke_circle(at, 7.0, 1.0, Color::rgba(0.0, 0.0, 0.0, 0.8));
                });
                hits.push(Region::new(
                    shade,
                    Hit::Popover(Part::Shade),
                    "Saturation and value",
                ));
                y = shade.bottom() + 8.0;
                let hue = Rect::new(inner.x, y, inner.width, 12.0);
                for part in 0..6 {
                    let piece = hue.width / 6.0;
                    let rect = Rect::new(hue.x + part as f32 * piece, hue.y, piece + 0.5, 12.0);
                    ctx.canvas.gradient(
                        rect,
                        0.0,
                        Color::from_hsva(part as f32 * 60.0, 1.0, 1.0, 1.0),
                        Color::from_hsva((part + 1) as f32 * 60.0, 1.0, 1.0, 1.0),
                        true,
                    );
                }
                let x = hue.x + hsva[0] / 360.0 * hue.width;
                ctx.canvas.stroke_rect(
                    Rect::new(x - 3.0, hue.y - 2.0, 6.0, 16.0),
                    2.0,
                    2.0,
                    Color::WHITE,
                );
                hits.push(Region::new(hue, Hit::Popover(Part::Hue), "Hue"));
                y = hue.bottom() + 8.0;
                let alpha = Rect::new(inner.x, y, inner.width, 12.0);
                thumbs::checkerboard(ctx.canvas, t, alpha);
                let solid = Color::from_hsva(hsva[0], hsva[1], hsva[2], 1.0);
                ctx.canvas
                    .gradient(alpha, 0.0, solid.with_alpha(0.0), solid, true);
                let x = alpha.x + hsva[3] * alpha.width;
                ctx.canvas.stroke_rect(
                    Rect::new(x - 3.0, alpha.y - 2.0, 6.0, 16.0),
                    2.0,
                    2.0,
                    Color::WHITE,
                );
                hits.push(Region::new(alpha, Hit::Popover(Part::Alpha), "Opacity"));
                self.plot.set([shade, hue, alpha]);
                y = alpha.bottom() + 9.0;
                for (index, &packed) in SWATCHES.iter().enumerate() {
                    let part = |shift: u32| ((packed >> shift) & 0xFF) as u8;
                    let rect = Rect::new(inner.x + index as f32 * 26.0, y, 22.0, 18.0);
                    ctx.canvas
                        .rounded_rect(rect, 4.0, Color::rgb8(part(16), part(8), part(0)));
                    ctx.canvas.stroke_rect(rect, 4.0, 1.0, t.hairline());
                    hits.push(Region::new(rect, Hit::PopoverPreset(index), "Swatch"));
                }
                y += 26.0;
            }
            Kind::Curve { points, named } => {
                // Room above and below for a curve that overshoots.
                let plot = Rect::new(inner.x + 24.0, y + 24.0, 160.0, 112.0);
                let back = Rect::new(inner.x, y, inner.width, 164.0);
                ctx.canvas.rounded_rect(back, 4.0, t.sunken());
                ctx.canvas.stroke_rect(plot, 0.0, 1.0, t.hairline());
                let at = |x: f32, y: f32| {
                    Vec2::new(plot.x + x * plot.width, plot.bottom() - y * plot.height)
                };
                let canvas = &mut *ctx.canvas;
                canvas.clipped(back, |canvas| {
                    canvas.line(at(0.0, 0.0), at(1.0, 1.0), 1.0, t.hairline());
                    paint_curve(canvas, plot, *points, t.accent);
                    if !*named {
                        for (index, from) in [(0, Vec2::ZERO), (1, Vec2::ONE)] {
                            let handle = at(points[index * 2], points[index * 2 + 1]);
                            canvas.line(at(from.x, from.y), handle, 1.0, t.readable_muted());
                            canvas.circle(handle, 5.0, t.accent);
                        }
                    }
                });
                if !*named {
                    for index in 0..2 {
                        let handle = at(points[index * 2], points[index * 2 + 1]);
                        hits.push(Region::new(
                            Rect::new(handle.x - 9.0, handle.y - 9.0, 18.0, 18.0),
                            Hit::Popover(Part::Point(index)),
                            "Drag to shape the curve",
                        ));
                    }
                }
                self.plot.set([plot, Rect::ZERO, Rect::ZERO]);
                y = back.bottom() + 8.0;
                for (index, title) in EASING_TITLES.iter().enumerate() {
                    let rect = Rect::new(inner.x + index as f32 * 42.0, y, 40.0, 22.0);
                    ctx.canvas.rounded_rect(rect, 4.0, t.raised());
                    let width = font.measure(title, 11.0).x;
                    ctx.canvas.text(
                        font,
                        title,
                        Vec2::new(rect.center().x - width * 0.5, rect.y + 4.0),
                        11.0,
                        t.text,
                    );
                    hits.push(Region::new(
                        rect,
                        Hit::PopoverPreset(index),
                        EASINGS[index].0,
                    ));
                }
                y += 30.0;
            }
        }
        let text = Rect::new(inner.x, y, inner.width, 20.0);
        ctx.canvas.clipped(text, |canvas| {
            label(canvas, font, &self.text, text.x, text.y, t.readable_muted())
        });
        hits.push(Region::new(
            text,
            Hit::PopoverText,
            "Click to type the value; Ctrl+C copies it",
        ));
    }
}
