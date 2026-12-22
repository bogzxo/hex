//! The handles of the 3D view: what they look like in the picture, which one is under the pointer, and what
//! dragging one does. Plain arithmetic, so that every drag is tested without a window.

use glam::{Affine3A, Quat, Vec2, Vec3};
use horizon_graphics::Canvas;
use horizon_ui::Theme;

use super::camera3d::Eye;
use super::document::Place3;
use super::gizmos::Tool;

/// How long an arrow is and how wide a ring, in logical pixels, however far away they are.
const ARROW: f32 = 84.0;
const RING: f32 = 70.0;
/// The square that moves along two axes lies between these shares of an arrow.
const PLANE: (f32, f32) = (0.24, 0.46);
/// How near the pointer has to be.
const NEAR: f32 = 8.0;
/// Thinner than this no block gets, in metres.
pub(super) const THINNEST: f32 = 0.05;
/// The steps of a turn while snapping, in degrees.
const TURN: f32 = 15.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Grip {
    /// Along one axis.
    Move(usize),
    /// Along the two axes that this one is not.
    Plane(usize),
    Turn(usize),
    Scale(usize),
    /// All three axes at once.
    ScaleAll,
    /// A face of a block: its axis, and 1 or -1.
    Face(usize, f32),
}

/// Where the handles stand.
#[derive(Clone, Copy, Debug)]
pub(super) struct Stand {
    pub at: Vec3,
    /// The entity's own axes, which scaling and faces follow.
    pub own: Quat,
    /// The axes that moving and turning follow: the world's, or the entity's.
    pub axes: Quat,
    /// The middle and the half size of a block, in its own space, with the matrix to the world.
    pub block: Option<(Affine3A, Vec3)>,
}

/// One handle in the picture.
struct Shape {
    grip: Grip,
    points: Vec<Vec2>,
    /// A line, or else an area.
    line: bool,
}

pub(super) fn unit(axis: usize) -> Vec3 {
    Vec3::AXES[axis]
}

fn shapes(tool: Tool, eye: &Eye, size: Vec2, stand: &Stand) -> Vec<Shape> {
    let mut shapes = Vec::new();
    let Some(origin) = eye.on_screen(stand.at, size) else { return shapes };
    let metre = eye.metres_per_pixel(stand.at, size);
    let seen = |place: Vec3| eye.on_screen(place, size);
    let mut add = |grip, places: &[Vec3], line| {
        if let Some(points) = places.iter().map(|place| seen(*place)).collect::<Option<Vec<_>>>() {
            shapes.push(Shape { grip, points, line });
        }
    };
    if matches!(tool, Tool::Rotate | Tool::Transform) {
        for axis in 0..3 {
            let way = stand.axes * unit(axis);
            let (a, b) = way.any_orthonormal_pair();
            let ring = (0..=64).map(|step| {
                let (sin, cos) = (step as f32 * std::f32::consts::TAU / 64.0).sin_cos();
                stand.at + (a * cos + b * sin) * RING * metre
            });
            // The half that looks this way, so that the three rings don't tangle.
            let to_eye = -eye.way_to(stand.at);
            let front: Vec<_> = ring.map(|place| (place, (place - stand.at).dot(to_eye) >= -0.02 * RING * metre)).collect();
            let start = front.iter().position(|(_, front)| !front).unwrap_or(0);
            let turned: Vec<_> = (0..64).map(|i| front[(start + i) % 64]).filter(|(_, front)| *front).map(|(place, _)| place).collect();
            add(Grip::Turn(axis), &turned, true);
        }
    }
    if matches!(tool, Tool::Move | Tool::Transform) {
        for axis in 0..3 {
            let (a, b) = (stand.axes * unit((axis + 1) % 3), stand.axes * unit((axis + 2) % 3));
            let corner = |x: f32, y: f32| stand.at + (a * x + b * y) * ARROW * metre;
            let (near, far) = PLANE;
            // Seen from its edge it can't be dragged.
            if (stand.axes * unit(axis)).dot(eye.way_to(stand.at)).abs() > 0.12 {
                add(Grip::Plane(axis), &[corner(near, near), corner(far, near), corner(far, far), corner(near, far)], false);
            }
        }
        for axis in 0..3 {
            add(Grip::Move(axis), &[stand.at, stand.at + stand.axes * unit(axis) * ARROW * metre], true);
        }
    }
    if tool == Tool::Scale {
        for axis in 0..3 {
            add(Grip::Scale(axis), &[stand.at, stand.at + stand.own * unit(axis) * ARROW * metre], true);
        }
        let square = [(-7.0, -7.0), (7.0, -7.0), (7.0, 7.0), (-7.0, 7.0)];
        shapes.push(Shape {
            grip: Grip::ScaleAll,
            points: square.map(|(x, y)| origin + Vec2::new(x, y)).to_vec(),
            line: false,
        });
    }
    if let (Tool::Rect, Some((world, half))) = (tool, stand.block) {
        for axis in 0..3 {
            for side in [-1.0, 1.0] {
                if let Some(at) = seen(world.transform_point3(unit(axis) * half * side)) {
                    let square = [(-5.0, -5.0), (5.0, -5.0), (5.0, 5.0), (-5.0, 5.0)];
                    let points = square.map(|(x, y)| at + Vec2::new(x, y)).to_vec();
                    shapes.push(Shape { grip: Grip::Face(axis, side), points, line: false });
                }
            }
        }
    }
    shapes.retain(|shape| {
        // An arrow that points at the eye has no length to drag it by.
        let short = shape.line && shape.points.len() == 2 && shape.points[0].distance(shape.points[1]) < 12.0;
        shape.points.len() > 1 && !short
    });
    shapes
}

fn to_line(point: Vec2, a: Vec2, b: Vec2) -> f32 {
    let along = b - a;
    let share = ((point - a).dot(along) / along.length_squared().max(1e-6)).clamp(0.0, 1.0);
    point.distance(a + along * share)
}

fn inside(points: &[Vec2], at: Vec2) -> bool {
    let mut side = 0.0_f32;
    (0..points.len()).all(|i| {
        let (a, b) = (points[i], points[(i + 1) % points.len()]);
        let turn = (b - a).perp_dot(at - a);
        let same = side * turn >= 0.0;
        side = if turn == 0.0 { side } else { turn };
        same
    })
}

/// The handle under a point of the pane. Areas come before lines, which start at the same place.
pub(super) fn pick(tool: Tool, eye: &Eye, size: Vec2, stand: &Stand, point: Vec2) -> Option<Grip> {
    let shapes = shapes(tool, eye, size, stand);
    let area = |shape: &&Shape| {
        let middle = shape.points.iter().sum::<Vec2>() / shape.points.len() as f32;
        !shape.line && (inside(&shape.points, point) || middle.distance(point) < NEAR)
    };
    if let Some(shape) = shapes.iter().rev().find(area) {
        return Some(shape.grip);
    }
    let away = |shape: &Shape| {
        // The first pixels of an arrow belong to all three.
        let lines = shape.points.windows(2).map(|pair| to_line(point, pair[0], pair[1]));
        lines.fold(f32::MAX, f32::min)
    };
    let near = shapes.iter().filter(|shape| shape.line).map(|shape| (away(shape), shape.grip));
    near.filter(|(away, _)| *away < NEAR).min_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, grip)| grip)
}

pub(super) fn paint(canvas: &mut Canvas, theme: &Theme, tool: Tool, eye: &Eye, view: horizon_core::Rect, stand: &Stand, hot: Option<Grip>) {
    let ink = |axis: usize| [theme.danger, theme.success, theme.info()][axis];
    if let (Tool::Rect, Some((world, half))) = (tool, stand.block) {
        let corner = |i: usize| {
            let sign = |bit: usize| if i >> bit & 1 == 1 { 1.0 } else { -1.0 };
            eye.on_screen(world.transform_point3(Vec3::new(sign(0), sign(1), sign(2)) * half), view.size())
        };
        for i in 0..8_usize {
            for bit in 0..3 {
                if i >> bit & 1 == 0
                    && let (Some(a), Some(b)) = (corner(i), corner(i | 1 << bit))
                {
                    canvas.line(view.min() + a, view.min() + b, 1.0, theme.accent);
                }
            }
        }
    }
    for shape in shapes(tool, eye, view.size(), stand) {
        let points: Vec<_> = shape.points.iter().map(|point| view.min() + *point).collect();
        let on = hot == Some(shape.grip);
        let wide = if on { 4.0 } else { 2.0 };
        match shape.grip {
            Grip::Plane(axis) => canvas.fill_polygon(&points, ink(axis).with_alpha(if on { 0.85 } else { 0.45 })),
            Grip::Turn(axis) => canvas.stroke_polyline(&points, wide, ink(axis), false),
            Grip::Move(axis) => {
                let (from, tip) = (points[0], points[1]);
                canvas.line(from, tip, wide, ink(axis));
                let ahead = (tip - from).normalize_or_zero();
                let side = ahead.perp() * 5.0;
                canvas.fill_polygon(&[tip + ahead * 8.0, tip - ahead * 5.0 + side, tip - ahead * 5.0 - side], ink(axis));
            }
            Grip::Scale(axis) => {
                canvas.line(points[0], points[1], wide, ink(axis));
                canvas.circle(points[1], 5.0, ink(axis));
            }
            Grip::ScaleAll => canvas.fill_polygon(&points, theme.text),
            Grip::Face(axis, _) => {
                canvas.fill_polygon(&points, theme.text);
                let middle = points.iter().sum::<Vec2>() / points.len() as f32;
                canvas.circle(middle, if on { 5.0 } else { 3.5 }, ink(axis));
            }
        }
    }
}

/// A drag under way: where everything was when it began.
#[derive(Clone, Debug)]
pub(super) struct Pull {
    pub grip: Grip,
    pub stand: Stand,
    /// From where the pointer looked, and to where.
    pub ray: (Vec3, Vec3),
    pub place: Place3,
    pub parent: Affine3A,
    /// The size of the block, for its faces.
    pub size: Vec3,
}

/// What a drag asks for.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Pulled {
    pub place: Place3,
    pub size: Vec3,
    /// What it says beside the pointer.
    pub says: String,
}

/// How far along a line the place is that is nearest to a ray. `None` when they run side by side.
fn along(ray: (Vec3, Vec3), at: Vec3, way: Vec3) -> Option<f32> {
    let (from, to) = ray;
    let slope = way.dot(to);
    let rest = 1.0 - slope * slope;
    let between = at - from;
    (rest > 1e-4).then(|| (slope * between.dot(to) - between.dot(way)) / rest)
}

/// Where a ray meets a plane in front of it.
pub(super) fn meets(ray: (Vec3, Vec3), at: Vec3, normal: Vec3) -> Option<Vec3> {
    let slope = ray.1.dot(normal);
    let away = (at - ray.0).dot(normal) / slope;
    (slope.abs() > 1e-4 && away > 0.0).then(|| ray.0 + ray.1 * away)
}

pub(super) fn snapped(value: f32, step: Option<f32>) -> f32 {
    step.map_or(value, |step| (value / step).round() * step)
}

impl Pull {
    /// What the drag asks for with the pointer at `ray`. `both` moves the opposite face too.
    pub fn to(&self, ray: (Vec3, Vec3), grid: Option<f32>, both: bool) -> Option<Pulled> {
        let Stand { at, own, axes, .. } = self.stand;
        let mut pulled = Pulled { place: self.place, size: self.size, says: String::new() };
        let moved = |way: Vec3| Some(along(ray, at, way)? - along(self.ray, at, way)?);
        // Along the world's axes a thing lands on the grid itself, along others it moves by whole steps of it.
        let straight = axes.abs_diff_eq(Quat::IDENTITY, 1e-5);
        let settle = |by: Vec3, axis: usize| {
            if straight { snapped(at[axis] + by[axis], grid) - at[axis] } else { snapped(by[axis], grid) }
        };
        let inverse = || self.parent.inverse();
        match self.grip {
            Grip::Move(axis) => {
                let by = settle(unit(axis) * moved(axes * unit(axis))?, axis);
                pulled.place.position = inverse().transform_point3(at + axes * unit(axis) * by);
                pulled.says = format!("{by:+.2} m");
            }
            Grip::Plane(normal) => {
                let up = axes * unit(normal);
                let by = axes.inverse() * (meets(ray, at, up)? - meets(self.ray, at, up)?);
                let (a, b) = ((normal + 1) % 3, (normal + 2) % 3);
                let by = unit(a) * settle(by, a) + unit(b) * settle(by, b);
                pulled.place.position = inverse().transform_point3(at + axes * by);
                pulled.says = format!("{:+.2}, {:+.2} m", by[a.min(b)], by[a.max(b)]);
            }
            Grip::Turn(axis) => {
                let way = axes * unit(axis);
                let (from, to) = (meets(self.ray, at, way)? - at, meets(ray, at, way)? - at);
                let angle = way.dot(from.cross(to)).atan2(from.dot(to)).to_degrees();
                let angle = snapped(angle, grid.map(|_| TURN));
                let turn = Quat::from_axis_angle(way, angle.to_radians());
                let (_, above, _) = self.parent.to_scale_rotation_translation();
                pulled.place.rotation = Place3::angles(above.inverse() * turn * above * self.place.turn());
                pulled.says = format!("{angle:.0}°");
            }
            Grip::Scale(axis) => {
                let way = own * unit(axis);
                let (from, to) = (along(self.ray, at, way)?, along(ray, at, way)?);
                let factor = if from.abs() > 1e-4 { (to / from).max(0.01) } else { 1.0 };
                let factor = snapped(factor, grid.map(|_| 0.1)).max(0.01);
                pulled.place.scale[axis] = self.place.scale[axis] * factor;
                pulled.says = format!("× {factor:.2}");
            }
            Grip::ScaleAll => {
                // Up and to the right makes it bigger. A hand's breadth of arrow doubles it.
                let away = at.distance(ray.0).max(1e-3);
                let by = (ray.1 - self.ray.1) * away;
                let right = self.ray.1.cross(Vec3::Y).normalize_or_zero();
                let factor = snapped(((by.dot(right) + by.y) / (away * 0.15)).exp2(), grid.map(|_| 0.1)).max(0.01);
                pulled.place.scale = self.place.scale * factor;
                pulled.says = format!("× {factor:.2}");
            }
            Grip::Face(axis, side) => {
                let (world, half) = self.stand.block?;
                let face = world.transform_point3(unit(axis) * half * side);
                let out = world.transform_vector3(unit(axis) * side);
                // The block may be scaled: a metre of it is then not one of the world.
                let metre = out.length().max(1e-6);
                let way = out / metre;
                let by = (along(ray, face, way)? - along(self.ray, face, way)?) / metre;
                let ends = if both { 2.0 } else { 1.0 };
                let size = snapped(self.size[axis] + by * ends, grid).max(THINNEST);
                let by = (size - self.size[axis]) / ends;
                pulled.size[axis] = size;
                if !both {
                    let shift = unit(axis) * side * by * 0.5;
                    pulled.place.position = self.place.matrix().transform_point3(shift);
                }
                pulled.says = format!("{size:.2} m");
            }
        }
        (pulled.place.position.is_finite() && pulled.place.rotation.is_finite()).then_some(pulled)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: Vec2 = Vec2::new(1280.0, 720.0);

    fn eye() -> Eye {
        Eye::towards(Vec3::new(6.0, 5.0, 8.0), Vec3::ZERO)
    }

    fn pull(grip: Grip, place: Place3, size: Vec3, from: Vec3) -> (Eye, Pull) {
        let eye = eye();
        let own = place.turn();
        let block = Some((place.matrix(), size * 0.5));
        let stand = Stand { at: place.position, own, axes: Quat::IDENTITY, block };
        let ray = eye.ray(eye.on_screen(from, SIZE).unwrap(), SIZE);
        (eye, Pull { grip, stand, ray, place, parent: Affine3A::IDENTITY, size })
    }

    fn drag(eye: &Eye, pull: &Pull, to: Vec3, grid: Option<f32>, both: bool) -> Pulled {
        pull.to(eye.ray(eye.on_screen(to, SIZE).unwrap(), SIZE), grid, both).unwrap()
    }

    #[test]
    fn pushing_a_face_keeps_the_opposite_face() {
        for (axis, side) in (0..3).flat_map(|axis| [(axis, -1.0), (axis, 1.0)]) {
            let place = Place3 {
                position: Vec3::new(0.5, 0.2, -0.4),
                rotation: Vec3::new(10.0, 35.0, -20.0),
                scale: Vec3::new(1.5, 1.0, 0.8),
            };
            let size = Vec3::new(2.0, 1.0, 1.5);
            let face = |place: Place3, size: Vec3, side: f32| {
                place.matrix().transform_point3(unit(axis) * size * 0.5 * side)
            };
            let from = face(place, size, side);
            let (eye, pull) = pull(Grip::Face(axis, side), place, size, from);
            let to = from + place.matrix().transform_vector3(unit(axis) * side).normalize() * 0.7;
            let pulled = drag(&eye, &pull, to, None, false);
            assert!(pulled.size[axis] > size[axis] + 0.3);
            let other = face(pulled.place, pulled.size, -side);
            assert!(other.distance(face(place, size, -side)) < 1e-3, "axis {axis}, side {side}");
            assert!(face(pulled.place, pulled.size, side).distance(to) < 0.02);
            let pulled = drag(&eye, &pull, to, None, true);
            assert_eq!(pulled.place, place);
        }
    }

    #[test]
    fn snapping_lands_on_the_grid() {
        let place = Place3 { position: Vec3::new(0.13, 0.4, 0.0), ..Place3::default() };
        for axis in 0..3 {
            let (eye, pull) = pull(Grip::Move(axis), place, Vec3::ONE, place.position + unit(axis) * 0.5);
            let to = place.position + unit(axis) * 1.71;
            let pulled = drag(&eye, &pull, to, Some(0.25), false).place.position;
            assert!((pulled[axis] / 0.25).fract().abs() < 1e-4, "{pulled}");
            assert_eq!(pulled[(axis + 1) % 3], place.position[(axis + 1) % 3]);
            let free = drag(&eye, &pull, to, None, false).place.position;
            assert!((free[axis] - place.position[axis] - 1.21).abs() < 0.01, "{free}");
        }
    }

    #[test]
    fn turning_and_scaling_follow_the_pointer() {
        let (eye, pull) = pull(Grip::Turn(1), Place3::default(), Vec3::ONE, Vec3::X);
        let turned = drag(&eye, &pull, Vec3::new(0.7, 0.0, -0.72), Some(1.0), false).place.rotation;
        assert!(turned.distance(Vec3::new(0.0, 45.0, 0.0)) < 0.01, "{turned}");
        let (eye, pull) = self::pull(Grip::Scale(0), Place3::default(), Vec3::ONE, Vec3::X * 0.5);
        let scaled = drag(&eye, &pull, Vec3::X, None, false).place.scale;
        assert!(scaled.distance(Vec3::new(2.0, 1.0, 1.0)) < 0.01, "{scaled}");
    }

    #[test]
    fn a_moved_child_stays_under_the_pointer() {
        let parent = Place3 { position: Vec3::X, rotation: Vec3::new(0.0, 90.0, 0.0), scale: Vec3::splat(2.0) }.matrix();
        let place = Place3 { position: Vec3::new(0.0, 0.5, 0.0), ..Place3::default() };
        let world = parent * place.matrix();
        let at: Vec3 = world.translation.into();
        let (eye, mut pull) = pull(Grip::Plane(1), place, Vec3::ONE, at);
        pull.stand.at = at;
        pull.parent = parent;
        let to = at + Vec3::new(0.5, 0.0, 0.75);
        let pulled = drag(&eye, &pull, to, None, false);
        assert!(parent.transform_point3(pulled.place.position).distance(to) < 1e-2);
    }

    #[test]
    fn each_handle_is_found_where_it_is_drawn() {
        let eye = eye();
        let stand = Stand {
            at: Vec3::ZERO,
            own: Quat::IDENTITY,
            axes: Quat::IDENTITY,
            block: Some((Affine3A::IDENTITY, Vec3::ONE)),
        };
        for tool in [Tool::Move, Tool::Rotate, Tool::Scale, Tool::Rect] {
            let shapes = shapes(tool, &eye, SIZE, &stand);
            assert!(shapes.len() >= 3, "{tool:?}");
            for shape in &shapes {
                let at = match shape.points.len() {
                    2 => shape.points[1],
                    _ if shape.line => continue,
                    count => shape.points.iter().sum::<Vec2>() / count as f32,
                };
                assert_eq!(pick(tool, &eye, SIZE, &stand, at), Some(shape.grip));
            }
        }
        assert_eq!(pick(Tool::Move, &eye, SIZE, &stand, Vec2::new(5.0, 5.0)), None);
        assert_eq!(pick(Tool::Hand, &eye, SIZE, &stand, SIZE * 0.5), None);
    }
}
