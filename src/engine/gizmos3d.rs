//! The handles of the 3D view: what they look like in the picture, which one is under the pointer, and what
//! dragging one does. Plain arithmetic, so that every drag is tested without a window.

use glam::{Affine3A, Quat, Vec2, Vec3, Vec4};
use horizon_graphics::Canvas;
use horizon_ui::Theme;

use horizon::scene_view::ViewCamera;
use super::document::Place3;
use super::gizmos::Tool;
use super::snap3d::Neighbours;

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
    /// An edge of the opening in a wall, or all of it.
    Hole(Edge),
    /// All of it by one of its corners, which was here.
    Corner(Vec3),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Edge {
    Left,
    Right,
    Bottom,
    Top,
    Middle,
}

/// The opening of a wall as the scene has it: x of its middle, its lower edge above the wall's, width, height.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Hole {
    pub opening: Vec4,
    /// Whether something of the wall may be left below it, as below a window.
    pub sill: bool,
}

impl Hole {
    /// Where the handle of an edge is, in the space of a wall with this half size.
    fn at(self, edge: Edge, half: Vec3) -> Vec3 {
        let [x, y, width, height] = self.opening.to_array();
        let (low, middle) = (y - half.y, y - half.y + height * 0.5);
        match edge {
            Edge::Left => Vec3::new(x - width * 0.5, middle, 0.0),
            Edge::Right => Vec3::new(x + width * 0.5, middle, 0.0),
            Edge::Bottom => Vec3::new(x, low, 0.0),
            Edge::Top => Vec3::new(x, low + height, 0.0),
            Edge::Middle => Vec3::new(x, middle, 0.0),
        }
    }

    /// The opening after an edge was dragged by some metres. It stays in the wall, and wide enough to be one.
    fn pulled(self, edge: Edge, by: Vec2, half: Vec3, grid: Option<f32>) -> Vec4 {
        let [x, y, width, height] = self.opening.to_array();
        let (left, right, low, top) = (x - width * 0.5, x + width * 0.5, y, y + height);
        let (wall, tall) = (half.x, half.y * 2.0);
        // In this order, so that a wall that is too small for it can't be a panic.
        let within = |value: f32, from: f32, to: f32| snapped(value, grid).min(to).max(from);
        let of = |left: f32, right: f32, low: f32, top: f32| Vec4::new((left + right) * 0.5, low, right - left, top - low);
        match edge {
            Edge::Left => of(within(left + by.x, -wall, right - THINNEST), right, low, top),
            Edge::Right => of(left, within(right + by.x, left + THINNEST, wall), low, top),
            Edge::Bottom => of(left, right, within(low + by.y, 0.0, top - THINNEST), top),
            Edge::Top => of(left, right, low, within(top + by.y, low + THINNEST, tall)),
            Edge::Middle => {
                let left = within(left + by.x, -wall, wall - width);
                let low = if self.sill { within(low + by.y, 0.0, tall - height) } else { low };
                of(left, left + width, low, low + height)
            }
        }
    }
}

/// Where the handles stand.
#[derive(Clone, Copy, Debug)]
pub(super) struct Stand {
    /// Where the handles are.
    pub at: Vec3,
    /// Where the entity is. A river has its handles at the water, wherever its points are counted from.
    pub origin: Vec3,
    /// The entity's own axes, which scaling and faces follow.
    pub own: Quat,
    /// The axes that moving and turning follow: the world's, or the entity's.
    pub axes: Quat,
    /// The half size of a block, and the matrix from the space about its middle to the world.
    pub block: Option<(Affine3A, Vec3)>,
    /// Where that middle is, seen from the entity and in halves of the block's size.
    pub middle: Vec3,
    /// The opening of the block, if it is a wall with one.
    pub hole: Option<Hole>,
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

fn shapes(tool: Tool, eye: &ViewCamera, size: Vec2, stand: &Stand) -> Vec<Shape> {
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
        // They come last, so that they win over the faces of the wall that lie behind them.
        if let Some(hole) = stand.hole {
            for edge in [Edge::Middle, Edge::Left, Edge::Right, Edge::Bottom, Edge::Top] {
                if (edge != Edge::Bottom || hole.sill)
                    && let Some(at) = seen(world.transform_point3(hole.at(edge, half)))
                {
                    let points = [(-6.0, 0.0), (0.0, -6.0), (6.0, 0.0), (0.0, 6.0)].map(|(x, y)| at + Vec2::new(x, y));
                    shapes.push(Shape { grip: Grip::Hole(edge), points: points.to_vec(), line: false });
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
pub(super) fn pick(tool: Tool, eye: &ViewCamera, size: Vec2, stand: &Stand, point: Vec2) -> Option<Grip> {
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

pub(super) fn paint(canvas: &mut Canvas, theme: &Theme, tool: Tool, eye: &ViewCamera, view: horizon_core::Rect, stand: &Stand, hot: Option<Grip>) {
    let ink = |axis: usize| [theme.danger, theme.success, theme.info()][axis];
    if let (Tool::Rect, Some((world, half))) = (tool, stand.block) {
        paint_box(canvas, theme, eye, view, (world, half));
        if let Some(Hole { opening, .. }) = stand.hole {
            let corner = |x: f32, y: f32| {
                let at = Vec3::new(opening.x + opening.z * x, opening.y + opening.w * y - half.y, 0.0);
                eye.on_screen(world.transform_point3(at), view.size()).map(|at| view.min() + at)
            };
            let corners = [corner(-0.5, 0.0), corner(0.5, 0.0), corner(0.5, 1.0), corner(-0.5, 1.0)];
            if let [Some(a), Some(b), Some(c), Some(d)] = corners {
                canvas.stroke_polyline(&[a, b, c, d], 1.5, theme.accent, true);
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
            Grip::Hole(_) => canvas.fill_polygon(&points, if on { theme.text } else { theme.accent }),
            // The view draws the corner itself, it is no part of a tool.
            Grip::Corner(_) => {}
        }
    }
}

/// The edges of a box that are ahead of the eye, in the picture. The box is a place and half of its size.
pub(super) fn edges(eye: &ViewCamera, size: Vec2, (world, half): (Affine3A, Vec3)) -> Vec<(Vec2, Vec2)> {
    let corner = |i: usize| {
        let sign = |bit: usize| if i >> bit & 1 == 1 { 1.0 } else { -1.0 };
        eye.on_screen(world.transform_point3(Vec3::new(sign(0), sign(1), sign(2)) * half), size)
    };
    let pairs = (0..8_usize).flat_map(|i| (0..3).filter(move |bit| i >> bit & 1 == 0).map(move |bit| (i, i | 1 << bit)));
    pairs.filter_map(|(a, b)| Some((corner(a)?, corner(b)?))).collect()
}

pub(super) fn paint_box(canvas: &mut Canvas, theme: &Theme, eye: &ViewCamera, view: horizon_core::Rect, block: (Affine3A, Vec3)) {
    for (a, b) in edges(eye, view.size(), block) {
        canvas.line(view.min() + a, view.min() + b, 1.0, theme.accent);
    }
}

/// Where something that is held over the picture would stand: a ring on the surface, and which way is up for it.
pub(super) fn paint_spot(canvas: &mut Canvas, theme: &Theme, eye: &ViewCamera, view: horizon_core::Rect, at: Vec3, turn: Quat) {
    let size = view.size();
    let reach = eye.metres_per_pixel(at, size) * 26.0;
    let seen = |place: Vec3| eye.on_screen(place, size).map(|place| view.min() + place);
    let ring: Option<Vec<_>> = (0..48)
        .map(|step| {
            let (sin, cos) = (step as f32 * std::f32::consts::TAU / 48.0).sin_cos();
            seen(at + turn * Vec3::new(cos, 0.0, sin) * reach)
        })
        .collect();
    if let Some(ring) = ring {
        canvas.fill_polygon(&ring, theme.accent.with_alpha(0.25));
        canvas.stroke_polyline(&ring, 2.0, theme.accent, true);
    }
    if let (Some(from), Some(to)) = (seen(at), seen(at + turn * Vec3::Y * reach * 1.5)) {
        canvas.line(from, to, 2.0, theme.accent);
        canvas.circle(from, 3.0, theme.accent);
    }
}

/// A drag under way: where everything was when it began.
#[derive(Clone, Debug)]
pub(super) struct Pull {
    pub grip: Grip,
    pub stand: Stand,
    /// From where the pointer looked, and to where.
    pub ray: (Vec3, Vec3),
    /// How the eye was turned, and how many metres an arrow was long.
    pub view: Quat,
    pub arrow: f32,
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
    /// The new opening of a wall.
    pub opening: Option<Vec4>,
    /// What it says beside the pointer.
    pub says: String,
    /// The neighbours that it has met, by their numbers.
    pub met: Vec<usize>,
}

/// How many metres an arrow is long that stands at a place.
pub(super) fn arrow(eye: &ViewCamera, size: Vec2, at: Vec3) -> f32 {
    ARROW * eye.metres_per_pixel(at, size)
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
    /// What the drag asks for when all of it has gone by so much.
    pub fn carried(&self, by: Vec3) -> Pulled {
        let position = self.parent.inverse().transform_point3(self.stand.origin + by);
        let says = format!("{:+.2}, {:+.2}, {:+.2} m", by.x, by.y, by.z);
        Pulled { place: Place3 { position, ..self.place }, size: self.size, opening: None, says, met: vec![] }
    }

    /// What the drag asks for with a number that was typed: metres along an axis or of a size, degrees of a turn, or how
    /// many times as large. `None` for a handle that takes more than one number.
    pub fn by(&self, amount: f32, both: bool) -> Option<Pulled> {
        let Stand { at, own, axes, .. } = self.stand;
        // Where the pointer would have to look for it, from the side, so that nothing is rounded on the way.
        let beside = |way: Vec3, place: Vec3| (place + way.any_orthonormal_vector(), -way.any_orthonormal_vector());
        let over = |normal: Vec3, place: Vec3| (place + normal, -normal);
        let (ray, says) = match self.grip {
            Grip::Move(axis) => {
                let way = axes * unit(axis);
                (beside(way, at + way * (along(self.ray, at, way)? + amount)), format!("{amount:+} m"))
            }
            Grip::Turn(axis) => {
                let way = axes * unit(axis);
                let from = meets(self.ray, at, way)? - at;
                (over(way, at + Quat::from_axis_angle(way, amount.to_radians()) * from), format!("{amount}°"))
            }
            Grip::Scale(axis) if amount > 0.0 => {
                let way = own * unit(axis);
                (beside(way, at + way * along(self.ray, at, way)? * amount), format!("× {amount}"))
            }
            Grip::ScaleAll if amount > 0.0 => {
                let (from, to) = self.ray;
                ((from + self.view * Vec3::Y * self.arrow * amount.log2(), to), format!("× {amount}"))
            }
            Grip::Face(axis, side) if amount > 0.0 => {
                let (world, half) = self.stand.block?;
                let face = world.transform_point3(unit(axis) * half * side);
                let out = world.transform_vector3(unit(axis) * side);
                let metre = out.length().max(1e-6);
                let by = (amount - self.size[axis]) / if both { 2.0 } else { 1.0 };
                let way = out / metre;
                (beside(way, face + way * (along(self.ray, face, way)? + by * metre)), format!("{amount} m"))
            }
            Grip::Hole(edge) => {
                let ((world, half), hole) = (self.stand.block?, self.stand.hole?);
                let (wide, high) = (amount - hole.opening.z, amount - hole.opening.w);
                let (by, says) = match edge {
                    Edge::Left => (Vec2::new(-wide, 0.0), format!("{amount} m wide")),
                    Edge::Right => (Vec2::new(wide, 0.0), format!("{amount} m wide")),
                    Edge::Bottom => (Vec2::new(0.0, -high), format!("{amount} m high")),
                    Edge::Top => (Vec2::new(0.0, high), format!("{amount} m high")),
                    Edge::Middle => (Vec2::new(amount, 0.0), format!("{amount:+} m")),
                };
                let face = world.transform_point3(hole.at(edge, half));
                let normal = world.transform_vector3(Vec3::Z).normalize_or_zero();
                let from = meets(self.ray, face, normal)?;
                (over(normal, from + world.transform_vector3(by.extend(0.0))), says)
            }
            _ => return None,
        };
        Some(Pulled { says, ..self.to(ray, None, None, both)? })
    }

    /// What the drag asks for with the pointer at `ray`. `both` moves the opposite face too. Neighbours pull it to
    /// their sides from as many metres as stand beside them, unless the grid has a line that is nearer.
    pub fn to(&self, ray: (Vec3, Vec3), grid: Option<f32>, near: Option<(&Neighbours, f32)>, both: bool) -> Option<Pulled> {
        let Stand { at, origin, own, axes, .. } = self.stand;
        let mut pulled = Pulled { place: self.place, size: self.size, opening: None, says: String::new(), met: vec![] };
        let moved = |way: Vec3| Some(along(ray, at, way)? - along(self.ray, at, way)?);
        // Along the world's axes a thing lands on the grid itself, along others it moves by whole steps of it.
        let straight = axes.abs_diff_eq(Quat::IDENTITY, 1e-5);
        let nearer = |to: f32, stepped: f32, from: f32| grid.is_none() || (to - from).abs() <= (stepped - from).abs();
        let mut met = vec![];
        let mut settle = |by: Vec3, axis: usize| {
            if !straight {
                return snapped(by[axis], grid);
            }
            let stepped = snapped(at[axis] + by[axis], grid) - at[axis];
            let side = near.and_then(|(near, within)| near.meet(axis, by, within));
            match side.filter(|(to, _)| nearer(*to, stepped, by[axis])) {
                Some((to, other)) => {
                    met.push(other);
                    to
                }
                None => stepped,
            }
        };
        let inverse = || self.parent.inverse();
        match self.grip {
            Grip::Move(axis) => {
                let by = settle(unit(axis) * moved(axes * unit(axis))?, axis);
                pulled.place.position = inverse().transform_point3(origin + axes * unit(axis) * by);
                pulled.says = format!("{by:+.2} m");
            }
            Grip::Plane(normal) => {
                let up = axes * unit(normal);
                let by = axes.inverse() * (meets(ray, at, up)? - meets(self.ray, at, up)?);
                let (a, b) = ((normal + 1) % 3, (normal + 2) % 3);
                let by = unit(a) * settle(by, a) + unit(b) * settle(by, b);
                pulled.place.position = inverse().transform_point3(origin + axes * by);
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
                // It turns about its handles.
                if at != origin {
                    pulled.place.position = inverse().transform_point3(at + turn * (origin - at));
                }
                pulled.says = format!("{angle:.0}°");
            }
            Grip::Scale(axis) => {
                let way = own * unit(axis);
                let (from, to) = (along(self.ray, at, way)?, along(ray, at, way)?);
                let factor = if from.abs() > 1e-4 { (to / from).max(0.01) } else { 1.0 };
                let factor = snapped(factor, grid.map(|_| 0.1)).max(0.01);
                pulled.place.scale[axis] = self.place.scale[axis] * factor;
                if at != origin {
                    let away = own.inverse() * (origin - at);
                    let away = own * (away + unit(axis) * away[axis] * (factor - 1.0));
                    pulled.place.position = inverse().transform_point3(at + away);
                }
                pulled.says = format!("× {factor:.2}");
            }
            Grip::ScaleAll => {
                // Up and to the right in the picture makes it bigger, from wherever it is seen. The length of an arrow doubles it.
                let ahead = self.view * Vec3::NEG_Z;
                let by = self.view.inverse() * (meets(ray, at, ahead)? - meets(self.ray, at, ahead)?);
                let factor = snapped(((by.x + by.y) / self.arrow).exp2(), grid.map(|_| 0.1)).max(0.01);
                pulled.place.scale = self.place.scale * factor;
                if at != origin {
                    pulled.place.position = inverse().transform_point3(at + (origin - at) * factor);
                }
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
                let mut size = snapped(self.size[axis] + by * ends, grid);
                // Along an axis of the world it may also reach the side of a neighbour.
                if let Some(across) = (0..3).find(|across| way[*across].abs() > 0.9999)
                    && let Some((near, within)) = near
                    && let Some((side, other)) = near.side(across, face[across] + by * metre * way[across], within)
                {
                    let to = (side - face[across]) / (metre * way[across]);
                    let stepped = (size - self.size[axis]) / ends;
                    if nearer(to, stepped, by) {
                        size = self.size[axis] + to * ends;
                        met.push(other);
                    }
                }
                let size = size.max(THINNEST);
                let grown = (size - self.size[axis]) * 0.5;
                pulled.size[axis] = size;
                // The middle goes along with the face, and the origin keeps its part of the size from it.
                let shift = if both { 0.0 } else { side * grown } - self.stand.middle[axis] * grown;
                if shift != 0.0 {
                    pulled.place.position = self.place.matrix().transform_point3(unit(axis) * shift);
                }
                pulled.says = format!("{size:.2} m");
            }
            Grip::Hole(edge) => {
                let ((world, half), hole) = (self.stand.block?, self.stand.hole?);
                let face = world.transform_point3(hole.at(edge, half));
                let normal = world.transform_vector3(Vec3::Z).normalize_or_zero();
                let by = meets(ray, face, normal)? - meets(self.ray, face, normal)?;
                let by = world.inverse().transform_vector3(by).truncate();
                let opening = hole.pulled(edge, by, half, grid);
                pulled.opening = Some(opening);
                pulled.says = match edge {
                    Edge::Left | Edge::Right => format!("{:.2} m wide", opening.z),
                    Edge::Bottom | Edge::Top => format!("{:.2} m high", opening.w),
                    Edge::Middle => format!("{:+.2}, {:.2} m", opening.x, opening.y),
                };
            }
            // It goes where the corner goes, see `carried`.
            Grip::Corner(_) => return None,
        }
        pulled.met = met;
        (pulled.place.position.is_finite() && pulled.place.rotation.is_finite()).then_some(pulled)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: Vec2 = Vec2::new(1280.0, 720.0);

    fn eye() -> ViewCamera {
        ViewCamera::towards(Vec3::new(6.0, 5.0, 8.0), Vec3::ZERO)
    }

    fn pull(grip: Grip, place: Place3, size: Vec3, from: Vec3) -> (ViewCamera, Pull) {
        let eye = eye();
        let own = place.turn();
        let block = Some((place.matrix(), size * 0.5));
        let stand = Stand { at: place.position, origin: place.position, own, axes: Quat::IDENTITY, block, middle: Vec3::ZERO, hole: None };
        let ray = eye.ray(eye.on_screen(from, SIZE).unwrap(), SIZE);
        let (view, arrow) = (eye.rotation(), arrow(&eye, SIZE, place.position));
        (eye, Pull { grip, stand, ray, view, arrow, place, parent: Affine3A::IDENTITY, size })
    }

    fn drag(eye: &ViewCamera, pull: &Pull, to: Vec3, grid: Option<f32>, both: bool) -> Pulled {
        pull.to(eye.ray(eye.on_screen(to, SIZE).unwrap(), SIZE), grid, None, both).unwrap()
    }

    #[test]
    fn what_has_its_handles_away_from_it_turns_and_grows_about_them() {
        // A river whose points are counted from the middle of the world has them at its water.
        let position = |grip: Grip, amount: f32| {
            let (_, mut pull) = pull(grip, Place3::default(), Vec3::ONE, Vec3::new(3.0, 0.0, 0.0));
            pull.stand.at = Vec3::X * 2.0;
            pull.by(amount, false).unwrap().place.position
        };
        for (grip, amount, wanted) in [
            (Grip::Move(1), 1.5, Vec3::new(0.0, 1.5, 0.0)),
            (Grip::Turn(1), 90.0, Vec3::new(2.0, 0.0, 2.0)),
            (Grip::Scale(0), 2.0, Vec3::new(-2.0, 0.0, 0.0)),
            (Grip::ScaleAll, 2.0, Vec3::new(-2.0, 0.0, 0.0)),
        ] {
            let is = position(grip, amount);
            assert!(is.distance(wanted) < 0.02, "{grip:?} puts it at {is}");
        }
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
    fn a_block_that_stands_on_its_origin_keeps_its_foot() {
        // As stairs have it: the size goes up from the origin and along -Z.
        let middle = Vec3::new(0.0, 1.0, -1.0);
        let (place, size) = (Place3 { position: Vec3::new(0.5, 0.2, -0.4), ..Place3::default() }, Vec3::new(2.0, 1.0, 1.5));
        let face = |place: Place3, size: Vec3, axis: usize, side: f32| {
            place.position + (middle + unit(axis) * side) * size * 0.5
        };
        for (axis, side) in (0..3).flat_map(|axis| [(axis, -1.0), (axis, 1.0)]) {
            let from = face(place, size, axis, side);
            let (eye, mut pull) = pull(Grip::Face(axis, side), place, size, from);
            pull.stand.middle = middle;
            pull.stand.block = Some((Affine3A::from_translation(place.position + middle * size * 0.5), size * 0.5));
            let to = from + unit(axis) * side * 0.7;
            let pulled = drag(&eye, &pull, to, None, false);
            let opposite = face(pulled.place, pulled.size, axis, -side);
            assert!(opposite.distance(face(place, size, axis, -side)) < 1e-3, "axis {axis}, side {side}");
            assert!(face(pulled.place, pulled.size, axis, side).distance(to) < 0.02, "axis {axis}, side {side}");
            // Both faces go the same way from the middle, which stays.
            let pulled = drag(&eye, &pull, to, None, true);
            let kept = pulled.place.position + middle * pulled.size * 0.5;
            assert!(kept.distance(place.position + middle * size * 0.5) < 1e-3, "axis {axis}, side {side}");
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
    fn a_neighbour_pulls_harder_than_a_line_of_the_grid_that_is_further() {
        let own = (Vec3::splat(-0.5), Vec3::splat(0.5));
        let near = Neighbours { own, others: vec![(Vec3::new(2.13, -0.5, -0.5), Vec3::new(3.0, 0.5, 0.5))] };
        let go = |grip, from: Vec3, to: Vec3, grid| {
            let (eye, pull) = pull(grip, Place3::default(), Vec3::ONE, from);
            pull.to(eye.ray(eye.on_screen(to, SIZE).unwrap(), SIZE), grid, Some((&near, 0.1)), false).unwrap()
        };
        let moved = go(Grip::Move(0), Vec3::ZERO, Vec3::X * 1.6, Some(0.25));
        assert!((moved.place.position.x - 1.63).abs() < 1e-3, "{moved:?}");
        assert_eq!(moved.met, [0]);
        let moved = go(Grip::Move(0), Vec3::ZERO, Vec3::X * 0.98, Some(0.25));
        assert!((moved.place.position.x - 1.0).abs() < 1e-4 && moved.met.is_empty(), "{moved:?}");
        // A face that is pulled reaches it too.
        let wider = go(Grip::Face(0, 1.0), Vec3::X * 0.5, Vec3::X * 2.1, None);
        assert!((wider.size.x - 2.63).abs() < 1e-3 && wider.met == [0], "{wider:?}");
        assert!((wider.place.position.x - 0.815).abs() < 1e-3, "{wider:?}");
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
    fn scaling_as_a_whole_follows_the_picture_from_everywhere() {
        let at = Vec3::new(1.5, 0.0, -0.5);
        let place = Place3 { position: at, ..Place3::default() };
        for (from, flat) in [Vec3::new(6.0, 5.0, 8.0), Vec3::new(0.0, 9.0, 0.2)].into_iter().flat_map(|from| [(from, false), (from, true)]) {
            let mut eye = ViewCamera::towards(from, Vec3::ZERO);
            eye.is_orthographic = flat;
            let middle = eye.on_screen(at, SIZE).unwrap();
            let pull = Pull { ray: eye.ray(middle, SIZE), view: eye.rotation(), arrow: arrow(&eye, SIZE, at), ..pull(Grip::ScaleAll, place, Vec3::ONE, at).1 };
            for (by, factor) in [(Vec2::X, 2.0), (-Vec2::Y, 2.0), (-Vec2::X, 0.5), (Vec2::Y, 0.5), (Vec2::new(1.0, 1.0), 1.0)] {
                let scale = pull.to(eye.ray(middle + by * ARROW, SIZE), None, None, false).unwrap().place.scale;
                assert!(scale.abs_diff_eq(Vec3::splat(factor), 0.01), "{by} from {from}, flat {flat}, gives {scale}");
            }
        }
    }

    #[test]
    fn a_typed_number_is_taken_as_it_is() {
        let place = Place3 { position: Vec3::new(1.1, 0.5, 0.0), rotation: Vec3::ZERO, scale: Vec3::ONE };
        let size = Vec3::new(2.0, 1.0, 1.0);
        let of = |grip: Grip, from: Vec3, amount: f32, both: bool| pull(grip, place, size, from).1.by(amount, both).unwrap();
        let near = |a: Vec3, b: Vec3| assert!(a.abs_diff_eq(b, 1e-4), "{a} and {b}");
        let at = place.position;

        let moved = of(Grip::Move(0), at + Vec3::X * 0.7, 2.35, false);
        near(moved.place.position, at + Vec3::X * 2.35);
        assert_eq!(moved.says, "+2.35 m");
        near(of(Grip::Move(1), at + Vec3::Y * 0.7, -0.125, false).place.position, at - Vec3::Y * 0.125);
        near(of(Grip::Turn(1), at + Vec3::X, 37.5, false).place.rotation, Vec3::new(0.0, 37.5, 0.0));
        near(of(Grip::Scale(0), at + Vec3::X * 0.7, 1.5, false).place.scale, Vec3::new(1.5, 1.0, 1.0));
        near(of(Grip::ScaleAll, at, 3.0, false).place.scale, Vec3::splat(3.0));

        // For a face it is the size, and the other face stays unless both go.
        let one = of(Grip::Face(0, 1.0), at + Vec3::X, 3.2, false);
        near(one.size, Vec3::new(3.2, 1.0, 1.0));
        near(one.place.position, at + Vec3::X * 0.6);
        let both = of(Grip::Face(0, 1.0), at + Vec3::X, 3.2, true);
        near(both.size, Vec3::new(3.2, 1.0, 1.0));
        near(both.place.position, at);
        assert!(pull(Grip::Face(0, 1.0), place, size, at + Vec3::X).1.by(-1.0, false).is_none());
        assert!(pull(Grip::Plane(1), place, size, at).1.by(1.0, false).is_none(), "one number is too few");
    }

    #[test]
    fn a_moved_child_stays_under_the_pointer() {
        let parent = Place3 { position: Vec3::X, rotation: Vec3::new(0.0, 90.0, 0.0), scale: Vec3::splat(2.0) }.matrix();
        let place = Place3 { position: Vec3::new(0.0, 0.5, 0.0), ..Place3::default() };
        let world = parent * place.matrix();
        let at: Vec3 = world.translation.into();
        let (eye, mut pull) = pull(Grip::Plane(1), place, Vec3::ONE, at);
        // Its handles stand where it is, as those of all but a river and its like do.
        (pull.stand.at, pull.stand.origin) = (at, at);
        pull.parent = parent;
        let to = at + Vec3::new(0.5, 0.0, 0.75);
        let pulled = drag(&eye, &pull, to, None, false);
        assert!(parent.transform_point3(pulled.place.position).distance(to) < 1e-2);
    }

    #[test]
    fn an_opening_follows_its_handles_and_stays_in_the_wall() {
        let place = Place3 { position: Vec3::new(0.3, 1.5, 0.0), rotation: Vec3::new(0.0, 20.0, 0.0), scale: Vec3::ONE };
        let (size, half) = (Vec3::new(4.0, 3.0, 0.2), Vec3::new(2.0, 1.5, 0.1));
        let hole = Hole { opening: Vec4::new(0.5, 1.0, 1.2, 1.0), sill: true };
        let on = |at: Vec3| place.matrix().transform_point3(at);
        let drag = |edge: Edge, by: Vec3, grid: Option<f32>| {
            let from = on(hole.at(edge, half));
            let (eye, mut pull) = pull(Grip::Hole(edge), place, size, from);
            pull.stand.hole = Some(hole);
            assert_eq!(pick(Tool::Rect, &eye, SIZE, &pull.stand, eye.on_screen(from, SIZE).unwrap()), Some(Grip::Hole(edge)));
            self::drag(&eye, &pull, on(hole.at(edge, half) + by), grid, false).opening.unwrap()
        };
        let near = |a: Vec4, b: Vec4| assert!(a.abs_diff_eq(b, 0.01), "{a} is not {b}");
        near(drag(Edge::Right, Vec3::X * 0.4, None), Vec4::new(0.7, 1.0, 1.6, 1.0));
        near(drag(Edge::Left, Vec3::X * -0.4, None), Vec4::new(0.3, 1.0, 1.6, 1.0));
        near(drag(Edge::Top, Vec3::Y * 0.3, None), Vec4::new(0.5, 1.0, 1.2, 1.3));
        near(drag(Edge::Bottom, Vec3::Y * -0.3, None), Vec4::new(0.5, 0.7, 1.2, 1.3));
        near(drag(Edge::Middle, Vec3::new(-0.5, 0.2, 0.0), None), Vec4::new(0.0, 1.2, 1.2, 1.0));
        // To the end of the wall, and no further.
        near(drag(Edge::Right, Vec3::X * 1.4, None), Vec4::new(0.95, 1.0, 2.1, 1.0));
        near(drag(Edge::Top, Vec3::Y * 1.4, Some(0.25)), Vec4::new(0.5, 1.0, 1.2, 2.0));
        assert!(drag(Edge::Left, Vec3::X * 1.3, None).z >= THINNEST - 1e-4);
    }

    #[test]
    fn each_handle_is_found_where_it_is_drawn() {
        let eye = eye();
        let stand = Stand {
            at: Vec3::ZERO,
            origin: Vec3::ZERO,
            own: Quat::IDENTITY,
            axes: Quat::IDENTITY,
            block: Some((Affine3A::IDENTITY, Vec3::ONE)),
            middle: Vec3::ZERO,
            hole: None,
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
