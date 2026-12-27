//! The popover of an inspector field: a color picker for a color, and a curve editor for an
//! easing. A drag in it previews the field, and letting go records one step of undo.

use glam::Vec2;
use horizon_core::{Color, Rect};
use horizon_graphics::Canvas;
use horizon_ui::{Paint, Theme};

use super::document::{number, unquote};
use super::inspector::Property;
use super::{Hit, Region, thumbs};
use horizon_ui::look::parts::{self, Face, Variant};
use horizon_ui::look::{Icon, State, control, corner, height, line, space, text};

/// How wide it is, and how high the square of a color, a track below it, a swatch and the ground of a curve are.
const WIDE: f32 = 248.0;
const SHADE: f32 = 132.0;
const TRACK: f32 = 12.0;
const GROUND: f32 = 164.0;
/// How large a curve is on its ground. The rest is for one that overshoots.
const PLOT: Vec2 = Vec2::new(160.0, 112.0);
/// The part of a slider that is held, and how far around a point of a curve it can be pressed.
const GRIP: f32 = 6.0;
const REACH: f32 = 9.0;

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

/// How the file writes a color. It keeps the form it had.
#[derive(Clone, Copy)]
enum Form {
    /// `0x6f6a62`, or the same in quotes.
    Number { is_quoted: bool },
    /// `"#6f6a62"`
    Hash,
    /// `(0.13, 0.25, 0.21)`
    Channels,
}

enum Kind {
    Color {
        hsva: [f32; 4],
        form: Form,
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

pub(super) fn byte(value: f32) -> u32 {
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
                form: match plain.as_bytes().first() {
                    Some(b'(') => Form::Channels,
                    Some(b'#') => Form::Hash,
                    _ => Form::Number { is_quoted: trimmed.starts_with('"') },
                },
                alpha: if plain.starts_with('(') { plain.matches(',').count() == 3 } else { digits.len() == 8 },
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
            Kind::Color { hsva, form, alpha } => {
                let color = Color::from_hsva(hsva[0], hsva[1], hsva[2], hsva[3]);
                let has_alpha = *alpha || byte(color.a) != 255;
                let mut hex = format!("{:02x}{:02x}{:02x}", byte(color.r), byte(color.g), byte(color.b));
                if has_alpha {
                    hex.push_str(&format!("{:02x}", byte(color.a)));
                }
                match form {
                    Form::Number { is_quoted: false } => format!("0x{hex}"),
                    Form::Number { is_quoted: true } => format!("\"0x{hex}\""),
                    Form::Hash => format!("\"#{hex}\""),
                    Form::Channels => {
                        let part = |value: f32| (value * 1000.0).round() / 1000.0;
                        let (r, g, b) = (part(color.r), part(color.g), part(color.b));
                        if has_alpha { format!("({r}, {g}, {b}, {})", part(color.a)) } else { format!("({r}, {g}, {b})") }
                    }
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
        let content = match self.kind {
            Kind::Color { .. } => SHADE + (TRACK + space::GAP) * 2.0 + space::GAP + control::SWATCH,
            Kind::Curve { .. } => GROUND + space::GAP + height::BUTTON,
        };
        let size = Vec2::new(WIDE, height::HEAD + content + space::GAP + height::BUTTON + space::GAP);
        let edge = space::INNER;
        let mut x = self.anchor.x - size.x - space::GAP;
        if x < area.x + edge {
            x = (self.anchor.right() + space::GAP).min(area.right() - size.x - edge);
        }
        let y = (self.anchor.y - space::APART).min(area.bottom() - size.y - edge).max(area.y + edge);
        Rect::new(x.max(area.x + edge).round(), y.round(), size.x, size.y)
    }

    pub fn paint(&self, ctx: &mut Paint<'_>, area: Rect, pointer: Option<Vec2>, hits: &mut Vec<Region>) {
        let (t, font) = (ctx.theme, ctx.font);
        let over = |place: Rect| State::over(pointer.is_some_and(|point| place.contains(point)));
        let frame = self.frame(area);
        parts::plate(ctx.canvas, t, frame);
        hits.push(Region::new(frame, Hit::PopoverBody, ""));

        let inside = Rect::new(frame.x + space::GAP, frame.y, frame.width - space::GAP * 2.0, frame.height);
        let head = Rect::new(inside.x, inside.y, inside.width - height::BUTTON, height::HEAD);
        let title = match self.kind {
            Kind::Color { .. } => "Color",
            Kind::Curve { .. } => "Curve",
        };
        parts::word(ctx.canvas, parts::bold(), head, title, text::NAME, t.ink());
        let edge = (height::HEAD - height::BUTTON) * 0.5;
        let close = Rect::new(frame.right() - height::BUTTON - edge, frame.y + edge, height::BUTTON, height::BUTTON);
        parts::button(ctx.canvas, font, t, close, Face::icon(Icon::CLOSE), Variant::Ghost, over(close));
        hits.push(Region::new(close, Hit::PopoverClose, "Close (Esc)"));

        let rest = Rect::new(inside.x, head.bottom(), inside.width, frame.bottom() - head.bottom());
        let y = match &self.kind {
            Kind::Color { hsva, .. } => self.paint_color(ctx, rest, *hsva, hits),
            Kind::Curve { points, named } => self.paint_easing(ctx, rest, *points, *named, pointer, hits),
        };
        let field = Rect::new(inside.x, y + space::GAP, inside.width, height::BUTTON);
        parts::field(ctx.canvas, t, field, true, over(field));
        let room = Rect::new(field.x + space::INNER, field.y, field.width - space::INNER * 2.0, field.height);
        parts::word(ctx.canvas, font, room, &self.text, text::SIDE, t.ink());
        hits.push(Region::new(field, Hit::PopoverText, "Click to type the value. Ctrl+C copies it"));
    }

    /// The square, the hue, the opacity and the swatches. Answers where they end.
    fn paint_color(&self, ctx: &mut Paint<'_>, area: Rect, hsva: [f32; 4], hits: &mut Vec<Region>) -> f32 {
        let t = ctx.theme;
        let shade = Rect::new(area.x, area.y, area.width, SHADE);
        let pure = Color::from_hsva(hsva[0], 1.0, 1.0, 1.0);
        ctx.canvas.gradient(shade, corner::FIELD, Color::WHITE, pure, true);
        ctx.canvas.gradient(shade, corner::FIELD, Color::TRANSPARENT, Color::BLACK, false);
        let at = Vec2::new(shade.x + hsva[1] * shade.width, shade.bottom() - hsva[2] * shade.height);
        ctx.canvas.clipped(shade, |canvas| {
            canvas.stroke_circle(at, GRIP + line::THIN, line::THIN, t.shade());
            canvas.stroke_circle(at, GRIP, line::MARK, Color::WHITE);
        });
        hits.push(Region::new(shade, Hit::Popover(Part::Shade), "Saturation and value"));

        let hue = Rect::new(area.x, shade.bottom() + space::GAP, area.width, TRACK);
        let piece = hue.width / 6.0;
        for part in 0..6 {
            // They overlap a little, so that no gap shows between them.
            let place = Rect::new(hue.x + part as f32 * piece, hue.y, piece + if part < 5 { line::THIN } else { 0.0 }, hue.height);
            let [from, to] = [part, part + 1].map(|part| Color::from_hsva(part as f32 * 60.0, 1.0, 1.0, 1.0));
            ctx.canvas.gradient(place, 0.0, from, to, true);
        }
        paint_grip(ctx.canvas, t, hue, hsva[0] / 360.0);
        hits.push(Region::new(hue, Hit::Popover(Part::Hue), "Hue"));

        let alpha = Rect::new(area.x, hue.bottom() + space::GAP, area.width, TRACK);
        thumbs::checkerboard(ctx.canvas, t, alpha);
        let solid = Color::from_hsva(hsva[0], hsva[1], hsva[2], 1.0);
        ctx.canvas.gradient(alpha, 0.0, solid.with_alpha(0.0), solid, true);
        paint_grip(ctx.canvas, t, alpha, hsva[3]);
        hits.push(Region::new(alpha, Hit::Popover(Part::Alpha), "Opacity"));
        self.plot.set([shade, hue, alpha]);

        let y = alpha.bottom() + space::GAP;
        let pitch = (area.width - control::SWATCH) / (SWATCHES.len() - 1) as f32;
        for (index, &packed) in SWATCHES.iter().enumerate() {
            let [red, green, blue] = [16, 8, 0].map(|shift| ((packed >> shift) & 0xFF) as u8);
            let place = Rect::new(area.x + index as f32 * pitch, y, control::SWATCH, control::SWATCH);
            ctx.canvas.rounded_rect(place, corner::FIELD, Color::rgb8(red, green, blue));
            ctx.canvas.stroke_rect(place, corner::FIELD, line::THIN, t.line());
            hits.push(Region::new(place, Hit::PopoverPreset(index), format!("#{packed:06X}")));
        }
        y + control::SWATCH
    }

    /// The curve with its two points, and the easings that have a name. Answers where they end.
    fn paint_easing(
        &self,
        ctx: &mut Paint<'_>,
        area: Rect,
        points: [f32; 4],
        named: bool,
        pointer: Option<Vec2>,
        hits: &mut Vec<Region>,
    ) -> f32 {
        let t = ctx.theme;
        let ground = Rect::new(area.x, area.y, area.width, GROUND);
        let plot = Rect::from_min_size(ground.center() - PLOT * 0.5, PLOT);
        ctx.canvas.rounded_rect(ground, corner::FIELD, t.field());
        ctx.canvas.stroke_rect(plot, 0.0, line::THIN, t.line());
        let at = |x: f32, y: f32| Vec2::new(plot.x + x * plot.width, plot.bottom() - y * plot.height);
        let handles = [at(points[0], points[1]), at(points[2], points[3])];
        ctx.canvas.clipped(ground, |canvas| {
            canvas.line(at(0.0, 0.0), at(1.0, 1.0), line::THIN, t.line());
            paint_curve(canvas, plot, points, t.accent);
            if !named {
                for (handle, from) in handles.into_iter().zip([at(0.0, 0.0), at(1.0, 1.0)]) {
                    canvas.line(from, handle, line::THIN, t.quiet());
                    canvas.circle(handle, GRIP, t.accent);
                }
            }
        });
        if !named {
            for (index, handle) in handles.into_iter().enumerate() {
                let place = Rect::from_min_size(handle - Vec2::splat(REACH), Vec2::splat(REACH * 2.0));
                hits.push(Region::new(place, Hit::Popover(Part::Point(index)), "Drag to shape the curve"));
            }
        }
        self.plot.set([plot, Rect::ZERO, Rect::ZERO]);

        let line = Rect::new(area.x, ground.bottom() + space::GAP, area.width, height::BUTTON);
        let chosen = EASINGS.iter().position(|(_, known)| *known == points);
        parts::segments(ctx.canvas, ctx.font, t, line, &EASING_TITLES, chosen, pointer);
        let wide = line.width / EASINGS.len() as f32;
        for (index, (name, _)) in EASINGS.iter().enumerate() {
            let place = Rect::new(line.x + index as f32 * wide, line.y, wide, line.height);
            hits.push(Region::new(place, Hit::PopoverPreset(index), *name));
        }
        line.bottom()
    }
}

/// What is held of a track at `share` of its width.
fn paint_grip(canvas: &mut Canvas, t: &Theme, track: Rect, share: f32) {
    let x = track.x + share.clamp(0.0, 1.0) * track.width;
    let grip = Rect::new(x - GRIP * 0.5, track.y - line::MARK, GRIP, track.height + line::MARK * 2.0);
    canvas.stroke_rect(grip.expand(line::THIN), line::MARK, line::THIN, t.shade());
    canvas.stroke_rect(grip, line::MARK, line::MARK, Color::WHITE);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn popover(raw: &str) -> Popover {
        Popover::color(0, Property::new(Some(0), "color", raw), raw, Rect::ZERO)
    }

    #[test]
    fn a_color_keeps_the_form_it_has_in_the_file() {
        // A river has its color as three numbers. It was shown as white and written back as a number of another kind.
        for raw in ["(0.13, 0.25, 0.21)", "(0.13, 0.25, 0.21, 0.5)", "0x6f6a62", "0x6f6a6280", "\"#6f6a62\"", "\"0x6f6a62\""] {
            assert_eq!(popover(raw).value(), raw);
        }
    }

    #[test]
    fn a_swatch_goes_into_the_file_in_the_same_form() {
        let mut river = popover("(0.13, 0.25, 0.21)");
        river.preset(0);
        assert_eq!(river.value(), "(1, 1, 1)");
    }
}
