use glam::{Affine2, Mat2, Vec2};
use horizon_core::{Color, Rect};
use horizon_graphics::Canvas;
use horizon_ui::Theme;

use super::document::{self, Transform};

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

/// A handle on its way from one point of the screen to another.
pub(super) struct Pull<'a> {
    pub handle: Handle,
    /// The entity as it was when the handle was taken.
    pub initial: &'a Transform,
    /// From its parent's space to the scene. It can be inverted.
    pub parent: Affine2,
    pub from: Vec2,
    pub to: Vec2,
    /// Where the entity was on the screen.
    pub center: Vec2,
    pub zoom: f32,
    /// Turn by 15 degrees at a time.
    pub steps: bool,
}

impl Pull<'_> {
    /// The pose the entity gets. `adjust` puts a point of the scene on the grid or beside other things.
    pub fn pose(&self, adjust: impl FnOnce(Vec2) -> Vec2) -> Transform {
        // The screen has Y down, a scene has it up.
        const UP: Vec2 = Vec2::new(1.0, -1.0);
        let Self { initial, .. } = *self;
        let mut t = *initial;
        let inverse = self.parent.inverse();
        let world = self.parent.transform_point2(initial.position);
        let moved = (self.to - self.from) * UP / self.zoom;
        let turn = Mat2::from_angle(initial.rotation.to_radians());
        // In the space of the entity itself, whose size and origin it is about.
        let own = turn.transpose() * inverse.transform_vector2(moved) / initial.scale;
        match self.handle {
            Handle::Move => t.position = inverse.transform_point2(adjust(world + moved)),
            Handle::X => {
                let wanted = adjust(world + Vec2::new(moved.x, 0.0));
                t.position = inverse.transform_point2(Vec2::new(wanted.x, world.y));
            }
            Handle::Y => {
                let wanted = adjust(world + Vec2::new(0.0, moved.y));
                t.position = inverse.transform_point2(Vec2::new(world.x, wanted.y));
            }
            Handle::Rotate => {
                let (a, b) = (self.from - self.center, self.to - self.center);
                t.rotation = initial.rotation - a.perp_dot(b).atan2(a.dot(b)).to_degrees();
                if self.steps {
                    t.rotation = (t.rotation / 15.0).round() * 15.0;
                }
            }
            Handle::Scale | Handle::ScaleX | Handle::ScaleY => {
                let d = (self.to - self.from) * UP / 60.0;
                let factor = match self.handle {
                    Handle::ScaleX => Vec2::new(1.0 + d.x, 1.0),
                    Handle::ScaleY => Vec2::new(1.0, 1.0 + d.y),
                    _ => Vec2::splat(1.0 + (d.x + d.y) * 0.5),
                };
                t.scale = initial.scale * factor.max(Vec2::splat(0.025));
            }
            Handle::Edge(dir) => {
                let dir = dir * UP;
                // The edge itself lands on the grid. One that lies across the grid has nothing to land on.
                let lies = self.parent.matrix2 * turn;
                let own = if (lies.x_axis.x * lies.x_axis.y).abs() < 1e-4 * lies.x_axis.length_squared() {
                    let part = (dir + Vec2::ONE) * 0.5 - initial.pivot;
                    let edge = initial.position + turn * (part * initial.size * initial.scale);
                    let edge = self.parent.transform_point2(edge);
                    turn.transpose() * inverse.transform_vector2(adjust(edge + moved) - edge) / initial.scale
                } else {
                    own
                };
                t.size = (initial.size + own * dir).max(Vec2::ONE);
                let shift = (t.size - initial.size) * (dir + initial.pivot * 2.0 - Vec2::ONE) * 0.5;
                t.position += turn * (shift * initial.scale);
            }
            Handle::Pivot => {
                // A file has names for nine points, so it goes from one to the next.
                t.pivot = document::origin_near(initial.pivot + own / initial.size).1;
                t.position += turn * ((t.pivot - initial.pivot) * initial.size * initial.scale);
            }
        }
        t
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    const ZOOM: f32 = 2.0;

    /// Where the view shows a point of the scene.
    fn on_screen(world: Vec2) -> Vec2 {
        Vec2::new(400.0, 300.0) + world * Vec2::new(ZOOM, -ZOOM)
    }

    /// A turned entity under a turned and shifted parent.
    fn scene() -> (Affine2, Transform) {
        let parent = Affine2::from_angle_translation(20f32.to_radians(), Vec2::new(30.0, -12.0));
        let initial = Transform {
            position: Vec2::new(50.0, 40.0),
            size: Vec2::new(64.0, 32.0),
            rotation: 35.0,
            scale: Vec2::new(1.5, 2.0),
            pivot: Vec2::new(0.5, 0.0),
        };
        (parent, initial)
    }

    fn pull(handle: Handle, parent: Affine2, initial: &Transform, from: Vec2, to: Vec2) -> Transform {
        let center = on_screen(parent.transform_point2(initial.position));
        Pull { handle, initial, parent, from, to, center, zoom: ZOOM, steps: false }.pose(|at| at)
    }

    /// The point of the entity that lies at `part` of its size, 0 at the lower left and 1 at the upper right.
    fn point(parent: Affine2, t: &Transform, part: Vec2) -> Vec2 {
        on_screen((parent * t.affine()).transform_point2((part - t.pivot) * t.size))
    }

    fn near(a: Vec2, b: Vec2) {
        assert!(a.distance(b) < 0.01, "{a} is not {b}");
    }

    /// The view shows Y up, and an entity once went down when it was pulled up.
    #[test]
    fn what_is_moved_stays_under_the_pointer() {
        let (parent, initial) = scene();
        let from = on_screen(parent.transform_point2(initial.position));
        for by in [Vec2::new(0.0, -50.0), Vec2::new(70.0, 0.0), Vec2::new(-20.0, 33.0)] {
            let after = |handle| on_screen(parent.transform_point2(pull(handle, parent, &initial, from, from + by).position));
            near(after(Handle::Move), from + by);
            near(after(Handle::X), from + Vec2::new(by.x, 0.0));
            near(after(Handle::Y), from + Vec2::new(0.0, by.y));
        }
    }

    /// A file has degrees, counted against the clock.
    #[test]
    fn what_is_turned_follows_the_pointer() {
        let (_, initial) = scene();
        let center = on_screen(initial.position);
        // From the right of it to above it is a quarter against the clock.
        let t = pull(Handle::Rotate, Affine2::IDENTITY, &initial, center + Vec2::X * 40.0, center - Vec2::Y * 40.0);
        assert!((t.rotation - 125.0).abs() < 1e-3, "{}", t.rotation);
        let corner = |t: &Transform| (point(Affine2::IDENTITY, t, Vec2::ONE) - center).normalize();
        let before = corner(&initial);
        near(corner(&t), Vec2::new(before.y, -before.x));

        let steps = Pull {
            handle: Handle::Rotate,
            initial: &initial,
            parent: Affine2::IDENTITY,
            from: center + Vec2::X * 40.0,
            to: center + Vec2::new(40.0, -3.0),
            center,
            zoom: ZOOM,
            steps: true,
        };
        assert_eq!(steps.pose(|at| at).rotation, 45.0);
    }

    #[test]
    fn an_edge_follows_the_pointer_and_the_one_across_stays() {
        let (parent, initial) = scene();
        // An edge is named by where it is on the screen.
        for (dir, part) in [
            (Vec2::new(0.0, -1.0), Vec2::new(0.5, 1.0)),
            (Vec2::new(0.0, 1.0), Vec2::new(0.5, 0.0)),
            (Vec2::new(1.0, 0.0), Vec2::new(1.0, 0.5)),
            (Vec2::new(-1.0, -1.0), Vec2::new(0.0, 1.0)),
        ] {
            let from = point(parent, &initial, part);
            // Away from the middle, so that it grows.
            let to = from + (from - point(parent, &initial, Vec2::splat(0.5))) * 0.25;
            let t = pull(Handle::Edge(dir), parent, &initial, from, to);
            assert!(t.size.cmpge(initial.size - 0.01).all() && t.size != initial.size, "{dir} {}", t.size);
            near(point(parent, &t, part), to);
            near(point(parent, &t, Vec2::ONE - part), point(parent, &initial, Vec2::ONE - part));
        }
    }

    #[test]
    fn a_pulled_edge_lands_on_the_grid() {
        let grid = |at: Vec2| (at / 8.0).round() * 8.0;
        let parent = Affine2::from_translation(Vec2::new(3.0, 1.0));
        for turn in [0.0, 90.0] {
            let initial = Transform {
                position: Vec2::new(10.0, 10.0),
                size: Vec2::new(16.0, 16.0),
                rotation: turn,
                scale: Vec2::ONE,
                pivot: Vec2::splat(0.5),
            };
            let from = point(parent, &initial, Vec2::new(1.0, 0.5));
            let out = Vec2::from_angle(turn.to_radians()) * Vec2::new(1.0, -1.0);
            let center = on_screen(parent.transform_point2(initial.position));
            let to = from + out * 21.0;
            let handle = Handle::Edge(Vec2::X);
            let t = Pull { handle, initial: &initial, parent, from, to, center, zoom: ZOOM, steps: false }.pose(grid);
            let along = (point(parent, &t, Vec2::new(1.0, 0.5)) - on_screen(Vec2::ZERO)) / ZOOM * out;
            let along = along.x + along.y;
            assert!((along / 8.0 - (along / 8.0).round()).abs() < 1e-3, "{turn}: {along}");
            assert_eq!(t.size.y, 16.0);
            near(point(parent, &t, Vec2::new(0.0, 0.5)), point(parent, &initial, Vec2::new(0.0, 0.5)));
        }
    }

    #[test]
    fn scaling_grows_away_from_the_entity() {
        let (parent, initial) = scene();
        for (handle, by, grows) in [
            (Handle::Scale, Vec2::new(30.0, -30.0), Vec2::new(1.5, 1.5)),
            (Handle::ScaleX, Vec2::new(30.0, 9.0), Vec2::new(1.5, 1.0)),
            (Handle::ScaleY, Vec2::new(9.0, -30.0), Vec2::new(1.0, 1.5)),
        ] {
            let t = pull(handle, parent, &initial, Vec2::ZERO, by);
            assert!((t.scale / initial.scale).abs_diff_eq(grows, 1e-4), "{handle:?} {}", t.scale);
        }
    }

    #[test]
    fn the_origin_goes_to_the_pointer_and_the_picture_stays() {
        let (parent, initial) = scene();
        let from = point(parent, &initial, initial.pivot);
        let t = pull(Handle::Pivot, parent, &initial, from, point(parent, &initial, Vec2::ONE));
        assert_eq!(t.pivot, Vec2::ONE);
        for part in [Vec2::ZERO, Vec2::ONE] {
            near(point(parent, &t, part), point(parent, &initial, part));
        }
    }
}
