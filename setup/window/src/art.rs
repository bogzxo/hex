//! The left side of the window. The sun of the mark is the progress. It is below the horizon at first, and at the end it stands as in the mark.

use std::f32::consts::TAU;

use horizon::core::{Color, Rect};
use horizon::glam::{Vec2, vec2};
use horizon::graphics::{Canvas, Font, Vertex2D};
use horizon::input::{Event, InputEvent, MouseButton, Phase};
use horizon::ui::app_icon::AppIcon;
use horizon::ui::look::{parts, text};
use horizon::ui::accessibility::{AccessNode, Role};
use horizon::ui::{Action, Appearance, EventCtx, Paint, TickCtx, Widget};

pub const MARK: &[u8] = include_bytes!("../../../assets/mark/hexrs.ico");
pub const WIDE: f32 = 280.0;
/// How far down the window can be dragged by.
const BAR: f32 = 40.0;
const HORIZON: f32 = 356.0;
const SUN: f32 = 70.0;
/// What is left of the way after a second, for the sun that follows the progress.
const LEFT_AFTER_A_SECOND: f32 = 0.02;
const GROUND: [u8; 3] = [0x15, 0x14, 0x1b];
const ORANGE: Color = Color::rgb8(0xff, 0x9a, 0x5c);
const PALE: Color = Color::rgb8(0xc4, 0xc1, 0xd0);

/// The side with the sun, the name and the version, and the bar by which the window is moved.
pub struct Side {
    pub title: String,
    pub version: String,
    /// Where the sun shall be, from 0 to 1.
    pub goal: f32,
    /// Where a line goes across the page, such as the one above the buttons.
    pub lines: Vec<f32>,
    at: f32,
    mark: AppIcon,
}

impl Side {
    pub fn new(title: &str, version: &str, at: f32) -> Self {
        Self { title: title.into(), version: version.into(), goal: at, lines: Vec::new(), at, mark: AppIcon::new(MARK) }
    }

    /// Puts the sun there at once.
    pub fn set_at(&mut self, at: f32) {
        (self.goal, self.at) = (at, at);
    }
}

fn mix(from: [u8; 3], to: [u8; 3], share: f32) -> Color {
    let one = |at: usize| (f32::from(from[at]) * (1.0 - share) + f32::from(to[at]) * share) / 255.0;
    Color::rgb(one(0), one(1), one(2))
}

fn at(stops: &[(f32, Color)], share: f32) -> Color {
    let after = stops.iter().position(|(stop, _)| *stop >= share).unwrap_or(stops.len() - 1);
    let (Some((from, first)), (to, second)) = (after.checked_sub(1).map(|before| stops[before]), stops[after]) else { return stops[after].1 };
    let share = ((share - from) / (to - from)).clamp(0.0, 1.0);
    let one = |a: f32, b: f32| a + (b - a) * share;
    Color::rgba(one(first.r, second.r), one(first.g, second.g), one(first.b, second.b), one(first.a, second.a))
}

fn point(position: Vec2, color: Color) -> Vertex2D {
    Vertex2D { position: position.to_array(), color: color.to_array(), ..Vertex2D::default() }
}

/// A glow around a point, in rings from stop to stop.
fn glow(canvas: &mut Canvas, middle: Vec2, radius: f32, stops: &[(f32, Color)]) {
    const PARTS: u32 = 72;
    let mut points = Vec::new();
    let mut corners = Vec::new();
    for (ring, (stop, color)) in stops.iter().enumerate() {
        for part in 0..PARTS {
            let angle = TAU * part as f32 / PARTS as f32;
            points.push(point(middle + Vec2::from_angle(angle) * radius * *stop, *color));
            if ring > 0 {
                let (outer, next) = (ring as u32 * PARTS, (part + 1) % PARTS);
                let inner = outer - PARTS;
                corners.extend([inner + part, outer + part, outer + next, inner + part, outer + next, inner + next]);
            }
        }
    }
    canvas.fill_triangles(&points, &corners, Color::WHITE);
}

/// What the sun paints on one line of the water. The light is an ellipse around the point where the sun meets the water.
fn wave(canvas: &mut Canvas, band: Rect, middle: Vec2, reach: Vec2, stops: &[(f32, Color)]) {
    const PARTS: u32 = 40;
    let mut points = Vec::new();
    let mut corners = Vec::new();
    for part in 0..=PARTS {
        let x = band.x + band.width * part as f32 / PARTS as f32;
        for y in [band.y, band.bottom()] {
            let away = ((vec2(x, y) - middle) / reach).length().min(1.0);
            points.push(point(vec2(x, y), at(stops, away)));
        }
        if part > 0 {
            let right = part * 2;
            corners.extend([right - 2, right - 1, right + 1, right - 2, right + 1, right]);
        }
    }
    canvas.fill_triangles(&points, &corners, Color::WHITE);
}

fn dusk(canvas: &mut Canvas, area: Rect, p: f32) {
    let ground = mix(GROUND, GROUND, 0.0);
    canvas.fill_rect(area, ground);
    let sky = Rect::new(area.x, area.y, area.width, HORIZON);
    let stops = [
        (0.0, ground),
        (0.45, mix([0x17, 0x15, 0x1e], [0x27, 0x1a, 0x29], p)),
        (0.8, mix([0x22, 0x18, 0x26], [0x6d, 0x2b, 0x3d], p)),
        (1.0, mix([0x3a, 0x1f, 0x2d], [0xc0, 0x4a, 0x36], p)),
    ];
    for pair in stops.windows(2) {
        let [(from, first), (to, second)] = [pair[0], pair[1]];
        canvas.gradient(Rect::new(sky.x, sky.y + sky.height * from, sky.width, sky.height * (to - from)), 0.0, first, second, false);
    }
    let light = 0.16 + 0.84 * p;
    let middle = vec2(area.x + area.width * 0.5, sky.bottom());
    let shade = |r, g, b, a| Color::rgb8(r, g, b).with_alpha(a);
    canvas.clipped(sky, |canvas| {
        let stops = [
            (0.0, shade(0xff, 0xc8, 0x73, 0.5 * light + 0.2)),
            (0.2, shade(0xf9, 0xa6, 0x5a, 0.6 * light + 0.06)),
            (0.45, shade(0xf0, 0x70, 0x3a, 0.34 * light)),
            (0.72, shade(0xe4, 0x55, 0x2f, 0.11 * light)),
            (1.0, shade(0xe4, 0x55, 0x2f, 0.0)),
        ];
        glow(canvas, middle, 130.0 + 130.0 * p, &stops);
        canvas.circle(middle + vec2(0.0, SUN * (1.0 - p) * 1.03), SUN, Color::rgb8(0xff, 0xf0, 0xcf));
    });
    let stops = [
        (0.0, shade(0xff, 0xd4, 0x8c, light)),
        (0.3, shade(0xf5, 0x8a, 0x45, 0.9 * light)),
        (0.65, shade(0xb8, 0x39, 0x4a, 0.7 * light)),
        (1.0, shade(0x5a, 0x20, 0x36, 0.12 + 0.12 * p)),
    ];
    let mut y = sky.bottom() + 9.0;
    for row in 0..9 {
        let (high, gap) = (15.0 - row as f32 * 0.9, 7.0 + row as f32 * 2.1);
        wave(canvas, Rect::new(area.x, y, area.width, high), middle, vec2(120.0 + 60.0 * p, 215.0), &stops);
        y += high + gap;
    }
}

impl Widget for Side {
    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        available
    }

    fn access_node(&self, bounds: Rect) -> Option<AccessNode> {
        Some(AccessNode::new(Role::Image, format!("HexRS {}", self.version), bounds))
    }

    fn tick(&mut self, ctx: &mut TickCtx, dt: f32) {
        let left = self.goal - self.at;
        if left == 0.0 {
            return;
        }
        // With less motion in the settings of the system the sun stands where it is until the end.
        let stands = Appearance::motion_speed() <= 0.0;
        if stands && self.goal > 0.0 && self.goal < 1.0 {
            return;
        }
        self.at = if stands || left.abs() < 0.001 { self.goal } else { self.goal - left * LEFT_AFTER_A_SECOND.powf(dt.min(0.1)) };
        ctx.redraw();
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let area = Rect::new(ctx.bounds.x, ctx.bounds.y, WIDE, ctx.bounds.height);
        ctx.canvas.fill_rect(ctx.bounds, ctx.theme.panel());
        for y in &self.lines {
            ctx.canvas.fill_rect(Rect::new(area.right(), area.y + y, ctx.bounds.width - WIDE, 1.0), ctx.theme.line());
        }
        dusk(ctx.canvas, area, self.at);
        self.mark.paint(ctx.canvas, Rect::new(area.x + 28.0, area.y + 14.0, 16.0, 16.0), 1.0);
        let font = ctx.font;
        let line = |x: f32, y: f32, high: f32| Rect::new(area.x + x, area.y + y, WIDE - x, high);
        parts::word(ctx.canvas, font, line(53.0, 13.0, 18.0), &self.title, text::SIDE, PALE);
        let end = parts::word(ctx.canvas, font, line(28.0, 60.0, 38.0), "Hex", 34.0, ctx.theme.ink());
        parts::word(ctx.canvas, font, line(end - area.x, 60.0, 38.0), "RS", 34.0, ORANGE);
        parts::word(ctx.canvas, font, line(28.0, 101.0, 20.0), &self.version, text::NAME, PALE);
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        if let InputEvent::Pointer(pointer) = &event.event
            && pointer.phase == Phase::Down
            && pointer.button == MouseButton::Left
            && pointer.position.y < ctx.bounds.y + BAR
        {
            ctx.emit(Action::Custom("window.drag".into()));
            ctx.consume();
        }
    }
}
