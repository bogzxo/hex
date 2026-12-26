//! The small humanoid beside the viewport. It is seen from the front, so its left side is on the right.

use glam::Vec2;
use horizon::motion::{Body, Role, Side};
use horizon_core::Rect;

/// The size that the shapes are drawn in.
pub(super) const SIZE: Vec2 = Vec2::new(240.0, 270.0);

/// A part of it, in `SIZE`.
pub(super) enum Shape {
    Circle(Vec2, f32),
    /// Convex.
    Area([Vec2; 4]),
}

const fn area(points: [[f32; 2]; 4]) -> Shape {
    let [a, b, c, d] = points;
    Shape::Area([Vec2::new(a[0], a[1]), Vec2::new(b[0], b[1]), Vec2::new(c[0], c[1]), Vec2::new(d[0], d[1])])
}

/// Each part as the right side has it.
fn shape(role: Role) -> Option<Shape> {
    Some(match role {
        Role::Head => Shape::Circle(Vec2::new(120.0, 30.0), 20.0),
        Role::Neck(_) => area([[113.0, 50.0], [127.0, 50.0], [127.0, 62.0], [113.0, 62.0]]),
        // The chest, and below it all of the back that is left.
        Role::Spine(0) => area([[99.0, 107.0], [141.0, 107.0], [142.0, 127.0], [98.0, 127.0]]),
        Role::Spine(_) => area([[92.0, 64.0], [148.0, 64.0], [142.0, 104.0], [98.0, 104.0]]),
        Role::Hips => area([[96.0, 130.0], [144.0, 130.0], [148.0, 152.0], [92.0, 152.0]]),
        Role::Clavicle(_) => area([[71.0, 63.0], [90.0, 63.0], [90.0, 74.0], [71.0, 74.0]]),
        Role::UpperArm(_) => area([[66.0, 77.0], [83.0, 78.0], [77.0, 118.0], [61.0, 116.0]]),
        Role::LowerArm(_) => area([[60.0, 120.0], [76.0, 122.0], [69.0, 160.0], [56.0, 157.0]]),
        Role::Hand(_) => Shape::Circle(Vec2::new(60.0, 171.0), 10.0),
        Role::Finger(..) => return None,
        Role::UpperLeg(_) => area([[92.0, 155.0], [118.0, 155.0], [115.0, 201.0], [95.0, 201.0]]),
        Role::LowerLeg(_) => area([[95.0, 204.0], [115.0, 204.0], [112.0, 246.0], [98.0, 246.0]]),
        Role::Foot(_) => area([[91.0, 249.0], [113.0, 249.0], [113.0, 261.0], [91.0, 261.0]]),
        Role::Toes(_) => area([[76.0, 251.0], [88.0, 251.0], [88.0, 261.0], [76.0, 261.0]]),
    })
}

fn is_left(role: Role) -> bool {
    match role {
        Role::Hips | Role::Spine(_) | Role::Neck(_) | Role::Head => false,
        Role::Clavicle(side) | Role::UpperArm(side) | Role::LowerArm(side) | Role::Hand(side) | Role::Finger(side, ..) => side == Side::Left,
        Role::UpperLeg(side) | Role::LowerLeg(side) | Role::Foot(side) | Role::Toes(side) => side == Side::Left,
    }
}

/// What it shows of a body: every part that it has a shape for. The chest stands for the whole spine above the lowest bone, and
/// the neck for all of its bones. `has` says which bones are asked for, such as those with a collider: the highest of them is
/// the one that is shown. Without any it is the highest of the spine and the lowest of the neck.
pub(super) fn parts(body: &Body, has: impl Fn(Role) -> bool) -> Vec<Role> {
    let of = |role: fn(u8) -> Role, first: u8| (first..=255).map(role).take_while(|role| body.get(*role).is_some());
    let last = |role: fn(u8) -> Role, first: u8| of(role, first).filter(|role| has(*role)).last();
    let chest = last(Role::Spine, 1).or_else(|| of(Role::Spine, 1).last()).unwrap_or(Role::Spine(1));
    let neck = last(Role::Neck, 0).unwrap_or(Role::Neck(0));
    let middle = [Role::Hips, Role::Spine(0), chest, neck, Role::Head];
    let sides = [Side::Right, Side::Left].into_iter().flat_map(|side| {
        [
            Role::Clavicle(side),
            Role::UpperArm(side),
            Role::LowerArm(side),
            Role::Hand(side),
            Role::UpperLeg(side),
            Role::LowerLeg(side),
            Role::Foot(side),
            Role::Toes(side),
        ]
    });
    middle.into_iter().chain(sides).collect()
}

/// The shape of a part in `room`, and the box around it that is clicked.
pub(super) fn placed(role: Role, room: Rect) -> Option<(Shape, Rect)> {
    let scale = (room.width / SIZE.x).min(room.height / SIZE.y);
    let from = room.center() - SIZE * scale * 0.5;
    let left = is_left(role);
    let place = |at: Vec2| from + Vec2::new(if left { SIZE.x - at.x } else { at.x }, at.y) * scale;
    Some(match shape(role)? {
        Shape::Circle(at, radius) => {
            let (at, radius) = (place(at), radius * scale);
            (Shape::Circle(at, radius), Rect::from_min_size(at - Vec2::splat(radius), Vec2::splat(radius * 2.0)))
        }
        Shape::Area(points) => {
            let mut points = points.map(place);
            if left {
                // Mirrored, they would go round the other way.
                points.reverse();
            }
            let (low, high) = points.iter().fold((points[0], points[0]), |(low, high), at| (low.min(*at), high.max(*at)));
            (Shape::Area(points), Rect::from_min_size(low, high - low))
        }
    })
}
