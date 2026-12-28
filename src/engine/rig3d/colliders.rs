//! The colliders of a ragdoll and how far their joints bend, as they are drawn over the model and clicked.

use std::f32::consts::TAU;

use glam::{Affine3A, Quat, Vec3};
use horizon::components3d::RagdollShape;
use horizon::physics3d::Bend3D;
use horizon_core::Color;
use horizon_ui::overlay::{Form, Shape};

/// The points of a round thing.
const ROUND: usize = 32;

/// What a collider is in the world, where the model stands at `world`.
pub(super) fn form(shape: &RagdollShape, world: &Affine3A) -> Form {
    let scale = world.matrix3.determinant().abs().cbrt();
    Form::Capsule { ends: shape.ends.map(|end| world.transform_point3(end)), radius: shape.radius * scale }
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

/// How far a joint bends, drawn over the model.
pub(super) fn limit_shapes(shape: &RagdollShape, joint: Vec3, world: &Affine3A, ink: Color) -> impl Iterator<Item = Shape> {
    let is_hinge = matches!(shape.limit, Some(Bend3D::Hinge { .. }));
    limit(shape, joint).into_iter().enumerate().map(move |(number, line)| {
        let places = line.into_iter().map(|place| world.transform_point3(place)).collect();
        let drawn = match number {
            0 if is_hinge => Shape::new(Form::Area(places)).filled(ink.with_alpha(0.2)),
            _ => Shape::new(Form::Line { places, is_closed: number == 0 }),
        };
        drawn.lined(1.5, ink)
    })
}
