//! The colliders of a ragdoll and how far their joints bend, as they are drawn over the model and clicked.

use std::f32::consts::{PI, TAU};

use glam::{Affine3A, Quat, Vec2, Vec3};
use horizon::components3d::RagdollShape;
use horizon::physics3d::Bend3D;
use horizon_core::{Color, Rect};
use horizon_graphics::Canvas;

use super::super::camera3d::Eye;

/// The points of a round thing.
const ROUND: usize = 32;

/// A capsule in the world.
struct Capsule {
    ends: [Vec3; 2],
    radius: f32,
}

impl Capsule {
    fn of(shape: &RagdollShape, world: &Affine3A) -> Self {
        let scale = world.matrix3.determinant().abs().cbrt();
        Self { ends: shape.ends.map(|end| world.transform_point3(end)), radius: shape.radius * scale }
    }

    /// Its outline in the viewport, which is convex: the circles round both ends, and the lines that touch them.
    fn outline(&self, eye: &Eye, size: Vec2) -> Option<Vec<Vec2>> {
        let circle = |end: Vec3| Some((eye.on_screen(end, size)?, self.radius / eye.metres_per_pixel(end, size)));
        let ((from, wide), (to, narrow)) = (circle(self.ends[0])?, circle(self.ends[1])?);
        let arc = |middle: Vec2, radius: f32, [begin, end]: [f32; 2]| {
            (0..=ROUND / 2).map(move |step| middle + Vec2::from_angle(begin + (end - begin) * step as f32 / (ROUND / 2) as f32) * radius)
        };
        let away = from.distance(to);
        if away <= (wide - narrow).abs() + 1.0e-3 {
            // One hides the other.
            let (middle, radius) = if wide > narrow { (from, wide) } else { (to, narrow) };
            return Some(arc(middle, radius, [0.0, PI]).chain(arc(middle, radius, [PI, TAU]).skip(1).take(ROUND / 2 - 1)).collect());
        }
        let way = (to - from).to_angle();
        let lean = ((wide - narrow) / away).acos();
        Some(arc(to, narrow, [way - lean, way + lean]).chain(arc(from, wide, [way + lean, way + TAU - lean])).collect())
    }

    /// The rings where its two caps begin.
    fn rings(&self) -> [Vec<Vec3>; 2] {
        let (side, other) = (self.ends[1] - self.ends[0]).normalize_or(Vec3::Y).any_orthonormal_pair();
        self.ends.map(|end| {
            let point = |step| {
                let (sin, cos) = (step as f32 * TAU / ROUND as f32).sin_cos();
                end + (side * cos + other * sin) * self.radius
            };
            (0..ROUND).map(point).collect()
        })
    }
}

fn is_inside(outline: &[Vec2], point: Vec2) -> bool {
    let next = outline.iter().cycle().skip(1);
    outline.iter().zip(next).all(|(a, b)| (*b - *a).perp_dot(point - *a) >= 0.0)
}

/// The joints of the colliders under a point of the viewport, the nearest first.
pub(super) fn under(shapes: &[RagdollShape], world: &Affine3A, eye: &Eye, size: Vec2, point: Vec2) -> Vec<u32> {
    let deep = |shape: &RagdollShape| {
        let capsule = Capsule::of(shape, world);
        let is_under = capsule.outline(eye, size).is_some_and(|outline| is_inside(&outline, point));
        let away = capsule.ends.map(|end| (end - eye.at).dot(eye.ahead()));
        is_under.then(|| (shape.joint, (away[0] + away[1]) * 0.5 - capsule.radius))
    };
    let mut found: Vec<(u32, f32)> = shapes.iter().filter_map(deep).collect();
    found.sort_by(|a, b| a.1.total_cmp(&b.1));
    found.into_iter().map(|(joint, _)| joint).collect()
}

/// How far a joint bends, as lines in the space of the model: a fan for a hinge, a cone for a ball joint. The first of them is
/// closed, and an area for a hinge.
pub(super) fn limit(shape: &RagdollShape, joint: Vec3) -> Vec<Vec<Vec3>> {
    let long = shape.height() * 0.6;
    let round = |step: usize| step as f32 / ROUND as f32;
    match shape.limit {
        None => vec![],
        Some(Bend3D::Hinge { axis, from, to }) => {
            // Its own way at rest is 0.
            let along = shape.lean * (shape.ends[1] - joint).reject_from_normalized(axis).normalize_or(axis.any_orthonormal_vector());
            let point = |step: usize| joint + Quat::from_axis_angle(axis, from + (to - from) * round(step)) * along * long;
            vec![std::iter::once(joint).chain((0..=ROUND).map(point)).collect()]
        }
        Some(Bend3D::Ball { along, front, swing, side, .. }) => {
            let front = front.reject_from_normalized(along).normalize_or(along.any_orthonormal_vector());
            let across = along.cross(front);
            let point = |step: usize| {
                let (sin, cos) = (round(step) * TAU).sin_cos();
                // An ellipse of angles, as far as `swing` to the front and `side` to the sides.
                let angle = 1.0 / ((cos / swing.max(1.0e-3)).powi(2) + (sin / side.max(1.0e-3)).powi(2)).sqrt();
                let way = along * angle.cos() + (front * cos + across * sin) * angle.sin();
                joint + shape.lean * way * long
            };
            let ring: Vec<Vec3> = (0..ROUND).map(point).collect();
            let spokes = (0..4).map(|quarter| vec![joint, ring[quarter * ROUND / 4]]);
            std::iter::once(ring.clone()).chain(spokes).collect()
        }
    }
}

/// How a collider is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Look {
    pub ink: Color,
    /// How much of the model its area covers.
    pub fill: f32,
    pub width: f32,
}

pub(super) fn paint(canvas: &mut Canvas, shape: &RagdollShape, world: &Affine3A, eye: &Eye, view: Rect, look: Look) {
    let capsule = Capsule::of(shape, world);
    let Some(mut outline) = capsule.outline(eye, view.size()) else { return };
    outline.iter_mut().for_each(|point| *point += view.min());
    canvas.fill_convex_polygon(&outline, look.ink.with_alpha(look.fill));
    canvas.stroke_polyline(&outline, look.width, look.ink, true);
    for ring in capsule.rings() {
        stroke(canvas, &ring, &Affine3A::IDENTITY, eye, view, 1.0, look.ink.with_alpha(0.45), true);
    }
}

pub(super) fn paint_limit(canvas: &mut Canvas, shape: &RagdollShape, joint: Vec3, world: &Affine3A, eye: &Eye, view: Rect, ink: Color) {
    for (number, line) in limit(shape, joint).iter().enumerate() {
        if number == 0 && matches!(shape.limit, Some(Bend3D::Hinge { .. })) {
            let points: Option<Vec<Vec2>> = line.iter().map(|at| eye.on_screen(world.transform_point3(*at), view.size())).collect();
            let points: Vec<Vec2> = points.unwrap_or_default().into_iter().map(|at| view.min() + at).collect();
            canvas.fill_polygon(&points, ink.with_alpha(0.2));
        }
        stroke(canvas, line, world, eye, view, 1.5, ink, number == 0);
    }
}

/// Draws a line through places, if all of them are ahead of the camera.
#[allow(clippy::too_many_arguments)]
fn stroke(canvas: &mut Canvas, places: &[Vec3], world: &Affine3A, eye: &Eye, view: Rect, width: f32, ink: Color, closed: bool) {
    let points: Option<Vec<Vec2>> = places.iter().map(|at| eye.on_screen(world.transform_point3(*at), view.size())).collect();
    if let Some(points) = points {
        let points: Vec<Vec2> = points.into_iter().map(|at| view.min() + at).collect();
        canvas.stroke_polyline(&points, width, ink, closed);
    }
}
