//! What a dragged thing lands on besides the grid: the sides and middles of its neighbours, and with V held a corner
//! of its own on a corner of another. Plain arithmetic like the handles, so it is tested without a window.

use glam::{Vec2, Vec3};

use super::camera3d::Eye;

/// The lowest and the highest corner of a box along the world's axes.
pub(super) type Span = (Vec3, Vec3);

/// How near a side has to come to one of a neighbour, in logical pixels, and a pointer to a corner.
pub(super) const NEAR_SIDE: f32 = 7.0;
pub(super) const NEAR_CORNER: f32 = 18.0;
/// Something further away than this in the other directions, in metres, is no neighbour.
const REACH: f32 = 2.0;

/// What is dragged and what stands there, as it was when the drag began.
#[derive(Clone, Debug)]
pub(super) struct Neighbours {
    pub own: Span,
    pub others: Vec<Span>,
}

impl Neighbours {
    /// Those that `own` is near to when it is moved by `by`, looking along `axis`.
    fn near(&self, axis: usize, by: Vec3) -> impl Iterator<Item = (usize, &Span)> {
        let (low, high) = (self.own.0 + by, self.own.1 + by);
        let beside = move |at: usize, other: &Span| at == axis || (other.0[at] < high[at] + REACH && other.1[at] > low[at] - REACH);
        self.others.iter().enumerate().filter(move |(_, other)| (0..3).all(|at| beside(at, other)))
    }

    /// How far it goes along `axis` so that a side or its middle meets one of a neighbour, if that is at most `within`
    /// from `by`, and which neighbour that is.
    pub fn meet(&self, axis: usize, by: Vec3, within: f32) -> Option<(f32, usize)> {
        let (low, high) = (self.own.0[axis] + by[axis], self.own.1[axis] + by[axis]);
        let ways = |(number, (from, to)): (usize, &Span)| {
            let (from, to) = (from[axis], to[axis]);
            let middle = (from + to - low - high) * 0.5;
            [from - high, to - low, from - low, to - high, middle].map(|shift| (shift, number))
        };
        let near = self.near(axis, by).flat_map(ways).filter(|(shift, _)| shift.abs() <= within);
        near.min_by(|a, b| a.0.abs().total_cmp(&b.0.abs())).map(|(shift, number)| (by[axis] + shift, number))
    }

    /// The side of a neighbour across `axis` that is at most `within` from `at`, for a side that is pulled there.
    pub fn side(&self, axis: usize, at: f32, within: f32) -> Option<(f32, usize)> {
        let sides = self.near(axis, Vec3::ZERO).flat_map(|(number, (from, to))| [(from[axis], number), (to[axis], number)]);
        let near = sides.filter(|(side, _)| (side - at).abs() <= within);
        near.min_by(|a, b| (a.0 - at).abs().total_cmp(&(b.0 - at).abs()))
    }
}

/// The corner next to a point of the picture, within `reach` pixels. Of several in the same spot it is the nearest to
/// the eye.
pub(super) fn corner_at(eye: &Eye, size: Vec2, corners: &[Vec3], point: Vec2, reach: f32) -> Option<Vec3> {
    let seen = corners.iter().filter_map(|corner| {
        let away = eye.on_screen(*corner, size)?.distance(point);
        // Two pixels are one spot.
        (away <= reach).then_some(((away * 0.5) as u32, corner.distance_squared(eye.at), *corner))
    });
    seen.min_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1))).map(|(.., corner)| corner)
}

/// The eight corners of a box.
pub(super) fn corners_of((low, high): Span) -> [Vec3; 8] {
    std::array::from_fn(|i| {
        let side = |bit: usize| if i >> bit & 1 == 1 { high[bit] } else { low[bit] };
        Vec3::new(side(0), side(1), side(2))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A box of one metre at 0, and a table of 2 x 1 x 2 metres whose near side is at x = 3.
    fn neighbours() -> Neighbours {
        let own = (Vec3::splat(-0.5), Vec3::splat(0.5));
        Neighbours { own, others: vec![(Vec3::new(3.0, -0.5, -1.0), Vec3::new(5.0, 0.5, 1.0))] }
    }

    #[test]
    fn a_side_meets_the_side_of_a_neighbour() {
        let near = neighbours();
        let along = |by: f32| near.meet(0, Vec3::X * by, 0.1).map(|(to, _)| to);
        assert_eq!(along(2.45), Some(2.5), "against it");
        assert_eq!(along(3.55), Some(3.5), "its side on the table's side");
        assert_eq!(along(4.05), Some(4.0), "middle on middle");
        assert_eq!(along(5.42), Some(5.5), "against the far side");
        assert_eq!(along(2.0), None);
        assert_eq!(near.meet(1, Vec3::new(4.0, 0.93, 0.0), 0.1), Some((1.0, 0)), "on top of it");
    }

    #[test]
    fn what_is_far_away_is_no_neighbour() {
        let near = neighbours();
        assert!(near.meet(0, Vec3::new(2.45, 0.0, 3.0), 0.1).is_some());
        assert_eq!(near.meet(0, Vec3::new(2.45, 0.0, 4.0), 0.1), None);
    }

    #[test]
    fn a_pulled_side_meets_a_side() {
        let near = neighbours();
        assert_eq!(near.side(0, 2.93, 0.1), Some((3.0, 0)));
        assert_eq!(near.side(0, 2.5, 0.1), None);
        assert_eq!(near.side(2, 0.96, 0.1).map(|(at, _)| at), None, "the table is more than two metres away");
    }

    #[test]
    fn the_corner_in_front_is_taken() {
        let eye = Eye::towards(Vec3::Z * 10.0, Vec3::ZERO);
        let size = Vec2::new(800.0, 600.0);
        let corners = [Vec3::new(0.0, 0.0, -5.0), Vec3::ZERO, Vec3::X];
        let at = eye.on_screen(Vec3::ZERO, size).unwrap();
        assert_eq!(corner_at(&eye, size, &corners, at + 3.0, 18.0), Some(Vec3::ZERO));
        assert_eq!(corner_at(&eye, size, &corners, at + 200.0, 18.0), None);
    }
}
