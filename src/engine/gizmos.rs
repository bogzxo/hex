use glam::Vec2;
use horizon_core::{Color, Rect};
use horizon_graphics::Canvas;
use horizon_ui::Theme;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Tool {
    Hand,
    #[default]
    Move,
    Rotate,
    Scale,
    Rect,
    Transform,
}

impl Tool {
    pub const ALL: [(Self, &str, &str); 6] = [
        (Self::Hand, "Q", "Hand / Pan"),
        (Self::Move, "W", "Move"),
        (Self::Rotate, "E", "Rotate"),
        (Self::Scale, "R", "Scale"),
        (Self::Rect, "T", "Rect and pivot"),
        (Self::Transform, "Y", "Transform"),
    ];
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Handle {
    Move,
    X,
    Y,
    Rotate,
    Scale,
    ScaleX,
    ScaleY,
    Edge(Vec2),
    Pivot,
}

pub(super) fn handles(tool: Tool, origin: Vec2, rect: Rect) -> Vec<(Vec2, Handle)> {
    let mut points = Vec::new();
    if matches!(tool, Tool::Move | Tool::Transform) {
        points.extend([
            (origin, Handle::Move),
            (origin + Vec2::new(48.0, 0.0), Handle::X),
            (origin - Vec2::new(0.0, 48.0), Handle::Y),
        ]);
    }
    if matches!(tool, Tool::Scale | Tool::Transform) {
        points.extend([
            (origin + Vec2::new(15.0, -15.0), Handle::Scale),
            (origin + Vec2::new(65.0, 0.0), Handle::ScaleX),
            (origin - Vec2::new(0.0, 65.0), Handle::ScaleY),
        ]);
    }
    if tool == Tool::Rect {
        for y in [-1.0, 0.0, 1.0] {
            for x in [-1.0, 0.0, 1.0] {
                let dir = Vec2::new(x, y);
                if dir != Vec2::ZERO {
                    points.push((rect.center() + dir * rect.size() * 0.5, Handle::Edge(dir)));
                }
            }
        }
        points.push((origin, Handle::Pivot));
    }
    points
}

pub(super) fn pick(tool: Tool, origin: Vec2, rect: Rect, point: Vec2) -> Option<Handle> {
    let hit = handles(tool, origin, rect)
        .into_iter()
        .rev()
        .find_map(|(at, handle)| (at.distance(point) <= 8.0).then_some(handle));
    hit.or_else(|| {
        (matches!(tool, Tool::Rotate | Tool::Transform)
            && (point.distance(origin) - 37.0).abs() < 7.0)
            .then_some(Handle::Rotate)
    })
}

fn square(canvas: &mut Canvas, at: Vec2, ink: Color) {
    canvas.rounded_rect(Rect::new(at.x - 4.0, at.y - 4.0, 8.0, 8.0), 1.0, ink);
}

pub(super) fn paint(canvas: &mut Canvas, theme: &Theme, tool: Tool, origin: Vec2, rect: Rect) {
    if matches!(tool, Tool::Rotate | Tool::Transform) {
        let ring: Vec<_> = (0..48)
            .map(|step| {
                let angle = step as f32 * std::f32::consts::TAU / 48.0;
                origin + Vec2::new(angle.cos(), angle.sin()) * 37.0
            })
            .collect();
        canvas.stroke_polyline(&ring, 2.0, theme.accent, true);
    }
    if tool == Tool::Rect {
        canvas.stroke_rect(rect, 0.0, 1.0, theme.accent);
    }
    for (at, handle) in handles(tool, origin, rect) {
        match handle {
            Handle::X | Handle::Y | Handle::ScaleX | Handle::ScaleY => {
                let ink = if matches!(handle, Handle::X | Handle::ScaleX) {
                    theme.danger
                } else {
                    theme.success
                };
                canvas.line(origin, at, 2.0, ink);
                if matches!(handle, Handle::X | Handle::Y) {
                    let d = (at - origin).normalize() * 8.0;
                    let p = d.perp() * 0.5;
                    canvas.stroke_polyline(&[at - d + p, at, at - d - p], 2.0, ink, false);
                } else {
                    square(canvas, at, ink);
                }
            }
            Handle::Pivot => {
                canvas.line(at - Vec2::X * 7.0, at + Vec2::X * 7.0, 2.0, theme.accent);
                canvas.line(at - Vec2::Y * 7.0, at + Vec2::Y * 7.0, 2.0, theme.accent);
            }
            _ => square(canvas, at, theme.accent),
        }
    }
}
