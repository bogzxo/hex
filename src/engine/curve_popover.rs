//! The popover of a field that holds an easing: its curve with two points, and the ones that have a name. A drag in it previews the
//! field, and letting go records one step of undo.

use glam::Vec2;
use horizon_core::{Color, Rect};
use horizon_graphics::Canvas;
use horizon_ui::Paint;

use super::document::{number, unquote};
use super::inspector::Property;
use super::{Hit, Region};
use horizon_ui::look::parts::{self, Face, Variant};
use horizon_ui::look::{Icon, State, corner, height, line, space, text};

/// How wide it is, and how high the ground of a curve is.
const WIDE: f32 = 248.0;
const GROUND: f32 = 164.0;
/// How large a curve is on its ground. The rest is for one that overshoots.
const PLOT: Vec2 = Vec2::new(160.0, 112.0);
/// How large a point of a curve is, and how far around it it can be pressed.
const GRIP: f32 = 6.0;
const REACH: f32 = 9.0;

/// The easings offered, by the name a script uses and their two control points.
const EASINGS: [(&str, [f32; 4]); 5] = [
    ("linear", [0.25, 0.25, 0.75, 0.75]),
    ("ease", [0.25, 0.1, 0.25, 1.0]),
    ("ease_in", [0.42, 0.0, 1.0, 1.0]),
    ("ease_out", [0.0, 0.0, 0.58, 1.0]),
    ("ease_in_out", [0.42, 0.0, 0.58, 1.0]),
];
const EASING_TITLES: [&str; 5] = ["Linear", "Ease", "In", "Out", "In-out"];

pub(super) struct Popover {
    /// The entity whose field this is.
    pub id: usize,
    pub property: Property,
    points: [f32; 4],
    /// The field holds the name of an easing, not numbers.
    named: bool,
    /// The readout, made when the value changes.
    text: String,
    /// The field's box, which the popover stands beside.
    anchor: Rect,
    /// Where the curve was last painted.
    plot: std::cell::Cell<Rect>,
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
    pub fn curve(id: usize, property: Property, raw: &str, anchor: Rect) -> Self {
        let named = raw.trim_start().starts_with('"');
        let mut popover =
            Self { id, property, points: curve_points(raw), named, text: String::new(), anchor, plot: std::cell::Cell::new(Rect::ZERO) };
        popover.describe();
        popover
    }

    fn describe(&mut self) {
        let [a, b, c, d] = self.points;
        self.text = format!("({a:.2}, {b:.2}, {c:.2}, {d:.2})");
    }

    /// The value as the file is to write it.
    pub fn value(&self) -> String {
        if self.named {
            let name = EASINGS.iter().find(|(_, known)| *known == self.points).map_or("linear", |&(name, _)| name);
            return format!("\"{name}\"");
        }
        let [a, b, c, d] = self.points.map(|value| (value * 100.0).round() / 100.0);
        format!("({a}, {b}, {c}, {d})")
    }

    /// Takes one of the easings that have a name.
    pub fn preset(&mut self, index: usize) {
        if let Some((_, next)) = EASINGS.get(index) {
            self.points = *next;
        }
        self.describe();
    }

    /// Follows the pointer with one of the two points. Whether the value changed.
    pub fn drag(&mut self, which: usize, point: Vec2) -> bool {
        if self.named || which > 1 {
            return false;
        }
        let plot = self.plot.get();
        self.points[which * 2] = ((point.x - plot.x) / plot.width.max(1.0)).clamp(0.0, 1.0);
        self.points[which * 2 + 1] = ((plot.bottom() - point.y) / plot.height.max(1.0)).clamp(-0.5, 1.5);
        self.describe();
        true
    }

    fn frame(&self, area: Rect) -> Rect {
        let content = GROUND + space::GAP + height::BUTTON;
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
        parts::word(ctx.canvas, parts::bold(), head, "Curve", text::NAME, t.ink());
        let edge = (height::HEAD - height::BUTTON) * 0.5;
        let close = Rect::new(frame.right() - height::BUTTON - edge, frame.y + edge, height::BUTTON, height::BUTTON);
        parts::button(ctx.canvas, font, t, close, Face::icon(Icon::CLOSE), Variant::Ghost, over(close));
        hits.push(Region::new(close, Hit::PopoverClose, "Close (Esc)"));

        let rest = Rect::new(inside.x, head.bottom(), inside.width, frame.bottom() - head.bottom());
        let y = self.paint_easing(ctx, rest, self.points, self.named, pointer, hits);
        let field = Rect::new(inside.x, y + space::GAP, inside.width, height::BUTTON);
        parts::field(ctx.canvas, t, field, true, over(field));
        let room = Rect::new(field.x + space::INNER, field.y, field.width - space::INNER * 2.0, field.height);
        parts::word(ctx.canvas, font, room, &self.text, text::SIDE, t.ink());
        hits.push(Region::new(field, Hit::PopoverText, "Click to type the value. Ctrl+C copies it"));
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
                hits.push(Region::new(place, Hit::Popover(index), "Drag to shape the curve"));
            }
        }
        self.plot.set(plot);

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
