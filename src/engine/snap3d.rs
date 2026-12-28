//! How near a dragged thing has to come to its neighbours before it lands on them, and the ground below it. Plain arithmetic like the
//! handles, so it is tested without a window.

use glam::Vec3;
use horizon_ui::overlay::Span;

/// How near a side has to come to one of a neighbour, in logical pixels, and a pointer to a corner.
pub(super) const NEAR_SIDE: f32 = 7.0;
pub(super) const NEAR_CORNER: f32 = 18.0;
/// Something further away than this in the other directions, in metres, is no neighbour.
pub(super) const REACH: f32 = 2.0;

/// How high the ground is under a box, whose lower half may be in it: the highest place of all the triangles below
/// the middle of the box. Walls are no ground.
pub(super) fn ground_under((low, high): Span, triangles: impl Iterator<Item = [Vec3; 3]>) -> Option<f32> {
    /// What only touches it at a side is beside it.
    const BESIDE: f32 = 0.01;
    /// Steeper than about 75 degrees is a wall.
    const LEVEL: f32 = 0.25;
    let middle = (low + high) * 0.5;
    let half = ((high - low) * 0.5 - BESIDE).max(Vec3::splat(1e-3));
    let level = |[a, b, c]: &[Vec3; 3]| (*b - *a).cross(*c - *a).normalize_or_zero().y.abs() >= LEVEL;
    let top = |triangle: [Vec3; 3]| {
        let mut left = triangle.to_vec();
        // The part of it that is inside, cut off at one side after the other.
        for (way, most) in [
            (Vec3::X, middle.x + half.x),
            (Vec3::NEG_X, half.x - middle.x),
            (Vec3::Z, middle.z + half.z),
            (Vec3::NEG_Z, half.z - middle.z),
            (Vec3::Y, middle.y.max(low.y + 1e-3)),
        ] {
            left = cut_off(&left, way, most);
        }
        left.into_iter().map(|corner| corner.y).reduce(f32::max)
    };
    triangles.filter(level).filter_map(top).reduce(f32::max)
}

/// What of a flat shape is no further along `way` than `most`.
fn cut_off(shape: &[Vec3], way: Vec3, most: f32) -> Vec<Vec3> {
    let mut left = Vec::with_capacity(shape.len() + 1);
    for (number, to) in shape.iter().enumerate() {
        let from = shape[(number + shape.len() - 1) % shape.len()];
        let (before, after) = (from.dot(way) - most, to.dot(way) - most);
        if (before > 0.0) != (after > 0.0) {
            left.push(from.lerp(*to, before / (before - after)));
        }
        if after <= 0.0 {
            left.push(*to);
        }
    }
    left
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ground_is_the_highest_place_below() {
        let flat = |y: f32| [Vec3::new(-50.0, y, -50.0), Vec3::new(-50.0, y, 50.0), Vec3::new(50.0, y, 0.0)];
        let own = (Vec3::new(-0.5, 2.0, -0.5), Vec3::new(0.5, 3.0, 0.5));
        let under = |triangles: &[[Vec3; 3]]| ground_under(own, triangles.iter().copied());
        assert_eq!(under(&[flat(0.0), flat(1.0), flat(4.0)]), Some(1.0), "a ceiling is no ground");
        assert_eq!(under(&[flat(0.0), flat(2.2)]), Some(2.2), "it was a little in the floor");
        let slope = [Vec3::new(-10.0, -5.0, -10.0), Vec3::new(-10.0, -5.0, 10.0), Vec3::new(10.0, 5.0, 0.0)];
        let up = under(&[slope]).unwrap();
        assert!((up - 0.245).abs() < 1e-3, "its edge meets the slope, {up}");
        let wall = [Vec3::new(0.0, 0.0, -5.0), Vec3::new(0.0, 0.0, 5.0), Vec3::new(0.0, 9.0, 0.0)];
        assert_eq!(under(&[wall]), None);
        let beside = [Vec3::new(0.5, 1.0, -5.0), Vec3::new(0.5, 1.0, 5.0), Vec3::new(9.0, 1.0, 0.0)];
        assert_eq!(under(&[beside]), None, "it only touches the side");
    }
}
