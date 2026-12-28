//! The eye of the 3D view. Plain arithmetic, so that every movement is tested without a window.

use glam::{Quat, Vec2, Vec3, vec2};
use horizon::render3d::{Camera, Projection3D};

/// Radians for each logical pixel the pointer moves while looking around.
const TURN: f32 = 0.0045;
const FASTER: f32 = 4.0;
/// How quickly it gets to the speed that is asked for, and to a place it was sent to, in 1/s.
const EAGER: f32 = 16.0;
const GLIDE: f32 = 11.0;
/// Straight up and down have no heading.
const STEEPEST: f32 = 1.55;
const SPEEDS: (f32, f32) = (0.05, 500.0);
/// The nearest and farthest the point it turns about can be.
const REACH: (f32, f32) = (0.05, 20_000.0);

/// The keys that fly, while the right button is held.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Flight {
    pub forward: bool,
    pub back: bool,
    pub left: bool,
    pub right: bool,
    pub up: bool,
    pub down: bool,
    pub fast: bool,
}

impl Flight {
    /// To the right, up in the world, and ahead.
    fn way(self) -> Vec3 {
        let axis = |plus: bool, minus: bool| f32::from(u8::from(plus)) - f32::from(u8::from(minus));
        Vec3::new(
            axis(self.right, self.left),
            axis(self.up, self.down),
            axis(self.forward, self.back),
        )
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Eye {
    pub at: Vec3,
    /// To the left, and up, in radians.
    pub turn: Vec2,
    /// Metres a second.
    pub speed: f32,
    /// How far ahead the point is that it pans and zooms by.
    pub reach: f32,
    /// Degrees from the bottom of the picture to its top.
    pub fov: f32,
    /// Seen without perspective.
    pub flat: bool,
    velocity: Vec3,
    /// Where it glides to: the place, and the reach there.
    goal: Option<(Vec3, f32)>,
}

impl Default for Eye {
    fn default() -> Self {
        Self::towards(Vec3::new(6.0, 4.5, 8.0), Vec3::ZERO)
    }
}

/// How whoever looks from an end of an axis is turned: about Y, and up or down. From above and below it isn't quite straight, so that
/// the view still has an upper side.
pub(super) const fn turn_from(axis: usize, is_ahead: bool) -> Vec2 {
    const STEEP: f32 = 1.55;
    match (axis, is_ahead) {
        (0, true) => Vec2::new(std::f32::consts::FRAC_PI_2, 0.0),
        (0, false) => Vec2::new(-std::f32::consts::FRAC_PI_2, 0.0),
        (1, true) => Vec2::new(0.0, -STEEP),
        (1, false) => Vec2::new(0.0, STEEP),
        (_, true) => Vec2::ZERO,
        (_, false) => Vec2::new(std::f32::consts::FRAC_PI_2 * 2.0, 0.0),
    }
}

impl Eye {
    pub fn towards(from: Vec3, to: Vec3) -> Self {
        let d = to - from;
        Self {
            at: from,
            turn: vec2((-d.x).atan2(-d.z), d.y.atan2(d.x.hypot(d.z))),
            speed: 5.0,
            reach: d.length().clamp(REACH.0, REACH.1),
            fov: 60.0,
            flat: false,
            velocity: Vec3::ZERO,
            goal: None,
        }
    }

    pub fn rotation(&self) -> Quat {
        Quat::from_rotation_y(self.turn.x) * Quat::from_rotation_x(self.turn.y)
    }

    pub fn ahead(&self) -> Vec3 {
        self.rotation() * Vec3::NEG_Z
    }

    /// From the middle of the picture to its top, at one metre.
    fn half(&self) -> f32 {
        (self.fov.to_radians() * 0.5).tan()
    }

    /// Without perspective nothing in front of the picture's plane is seen, so it stands far back, and further for a scene
    /// that is seen from further away. The renderer ends 10 km behind the plane, so what is looked at is never more than half of
    /// that away from it.
    fn back(&self) -> Vec3 {
        let away = (self.reach + self.reach.max(1000.0)).min(5000.0);
        self.at + self.ahead() * (self.reach - away)
    }

    pub fn camera(&self) -> Camera {
        let (position, projection) = if self.flat {
            (
                self.back(),
                Projection3D::Orthographic {
                    height: 2.0 * self.half() * self.reach,
                },
            )
        } else {
            (self.at, Projection3D::Perspective { fov: self.fov })
        };
        Camera {
            position,
            rotation: self.rotation(),
            projection,
            near: 0.03,
        }
    }

    /// Where a point of the picture looks from, and the direction. `point` and `size` are of the pane.
    pub fn ray(&self, point: Vec2, size: Vec2) -> (Vec3, Vec3) {
        let to = (point - size * 0.5) * vec2(1.0, -1.0) * 2.0 * self.half() / size.y.max(1.0);
        let turn = self.rotation();
        if self.flat {
            let from = self.at + turn * (to * self.reach).extend(0.0);
            (from + self.back() - self.at, self.ahead())
        } else {
            (self.at, (turn * to.extend(-1.0)).normalize())
        }
    }

    /// Where a place is in a pane of this size. `None` behind the eye.
    pub fn on_screen(&self, place: Vec3, size: Vec2) -> Option<Vec2> {
        let seen = self.rotation().inverse() * (place - self.at);
        let away = if self.flat { self.reach } else { -seen.z };
        (away > 1e-3).then(|| {
            size * 0.5 + vec2(seen.x, -seen.y) * size.y / (2.0 * self.half() * away)
        })
    }

    /// Metres that one logical pixel covers at a place.
    pub fn metres_per_pixel(&self, place: Vec3, size: Vec2) -> f32 {
        let away = if self.flat { self.reach } else { (place - self.at).dot(self.ahead()).max(1e-3) };
        2.0 * self.half() * away / size.y.max(1.0)
    }

    /// The direction in which a place is seen.
    pub fn way_to(&self, place: Vec3) -> Vec3 {
        if self.flat { self.ahead() } else { (place - self.at).normalize_or(self.ahead()) }
    }

    fn stop(&mut self) {
        (self.velocity, self.goal) = (Vec3::ZERO, None);
    }

    pub fn look(&mut self, by: Vec2) {
        self.goal = None;
        self.turn -= by * TURN;
        self.turn.x = self.turn.x.rem_euclid(std::f32::consts::TAU);
        self.turn.y = self.turn.y.clamp(-STEEPEST, STEEPEST);
    }

    /// Turns about a place, which stays where it is in the picture.
    pub fn orbit(&mut self, by: Vec2, about: Vec3) {
        let away = self.rotation().inverse() * (self.at - about);
        self.stop();
        self.look(by * 1.4);
        self.at = about + self.rotation() * away;
        self.reach = away.length().clamp(REACH.0, REACH.1);
    }

    /// The scene follows the pointer, at the distance it turns about.
    pub fn pan(&mut self, by: Vec2, height: f32) {
        self.stop();
        let metres = 2.0 * self.half() * self.reach / height.max(1.0);
        self.at += self.rotation() * Vec3::new(-by.x, by.y, 0.0) * metres;
    }

    /// Goes towards what a point of the picture shows, by a share of the way for each step of the wheel.
    pub fn zoom(&mut self, steps: f32, point: Vec2, size: Vec2) {
        // Steps come faster than the glide ends, and each counts from where the last one leads.
        let (at, reach) = self.goal.unwrap_or((self.at, self.reach));
        let next = (reach * 0.85_f32.powf(steps)).clamp(REACH.0, REACH.1);
        let place = if self.flat {
            // The place under the pointer stays there.
            let side = (point - size * 0.5) * vec2(1.0, -1.0) * 2.0 * self.half() / size.y.max(1.0);
            at + self.rotation() * (side * (reach - next)).extend(0.0)
        } else {
            at + self.ray(point, size).1 * (reach - next)
        };
        self.goal = Some((place, next));
    }

    pub fn change_speed(&mut self, steps: f32) {
        self.speed = (self.speed * 1.2_f32.powf(steps)).clamp(SPEEDS.0, SPEEDS.1);
    }

    /// Goes to where a box fills the picture, looking the same way.
    pub fn frame(&mut self, low: Vec3, high: Vec3, size: Vec2) {
        let radius = ((high - low).length() * 0.5).max(0.05);
        let half = (self.half() * (size.x / size.y.max(1.0)).min(1.0)).atan();
        let away = (radius * 1.15 / half.sin()).clamp(REACH.0, REACH.1);
        self.velocity = Vec3::ZERO;
        self.goal = Some(((low + high) * 0.5 - self.ahead() * away, away));
    }

    /// Looks along an axis at the point it turned about before.
    pub fn look_along(&mut self, turn: Vec2) {
        let about = self.at + self.ahead() * self.reach;
        self.stop();
        self.turn = turn;
        self.at = about - self.ahead() * self.reach;
    }

    /// One frame of flying and gliding. Whether it still moves.
    pub fn step(&mut self, keys: Flight, dt: f32) -> bool {
        let dt = dt.clamp(0.0, 0.1);
        let way = keys.way();
        let mut moves = false;
        if way != Vec3::ZERO || self.velocity != Vec3::ZERO {
            let turn = self.rotation();
            let way = turn * Vec3::new(way.x, 0.0, -way.z) + Vec3::Y * way.y;
            let speed = self.speed * if keys.fast { FASTER } else { 1.0 };
            let wanted = way.normalize_or_zero() * speed;
            self.velocity += (wanted - self.velocity) * (1.0 - (-EAGER * dt).exp());
            if wanted == Vec3::ZERO && self.velocity.length() < self.speed * 0.01 {
                self.velocity = Vec3::ZERO;
            }
            self.at += self.velocity * dt;
            self.goal = None;
            moves = true;
        }
        if let Some((place, reach)) = self.goal {
            let share = 1.0 - (-GLIDE * dt).exp();
            self.at += (place - self.at) * share;
            self.reach += (reach - self.reach) * share;
            if self.at.distance(place) < reach * 0.001 && (self.reach - reach).abs() < reach * 0.001 {
                (self.at, self.reach, self.goal) = (place, reach, None);
            }
            moves = true;
        }
        moves
    }

    /// Is at once where it glides to.
    pub fn arrive(&mut self) {
        if let Some((place, reach)) = self.goal.take() {
            (self.at, self.reach) = (place, reach);
        }
    }

    /// Whether [`step`](Self::step) has something to do without a key.
    pub fn is_moving(&self) -> bool {
        self.goal.is_some() || self.velocity != Vec3::ZERO
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: Vec2 = Vec2::new(800.0, 600.0);

    fn settle(eye: &mut Eye) {
        for _ in 0..600 {
            if !eye.step(Flight::default(), 1.0 / 60.0) {
                return;
            }
        }
        panic!("it never comes to rest");
    }

    #[test]
    fn frame_selection_fits_bounds() {
        for size in [SIZE, Vec2::new(300.0, 900.0)] {
            for flat in [false, true] {
                let mut eye = Eye { flat, ..Eye::default() };
                let (low, high) = (Vec3::new(20.0, 1.0, -7.0), Vec3::new(24.0, 9.0, -6.0));
                eye.frame(low, high, size);
                settle(&mut eye);
                let mut most = 0.0_f32;
                for corner in 0..8 {
                    let at = |axis: usize| if corner >> axis & 1 == 1 { high[axis] } else { low[axis] };
                    let seen = eye.on_screen(Vec3::new(at(0), at(1), at(2)), size).unwrap();
                    let off = ((seen - size * 0.5) / (size * 0.5)).abs();
                    assert!(off.max_element() <= 1.0, "{seen} is outside of {size}");
                    most = most.max(off.max_element());
                }
                assert!(most > 0.35, "it is far too small: {most}");
            }
        }
    }

    #[test]
    fn a_ray_goes_through_the_point_it_was_made_for() {
        for flat in [false, true] {
            let eye = Eye { flat, ..Eye::default() };
            let point = Vec2::new(123.0, 456.0);
            let (from, way) = eye.ray(point, SIZE);
            let far = if flat { 1007.0 } else { 7.0 };
            let seen = eye.on_screen(from + way * far, SIZE).unwrap();
            assert!(seen.distance(point) < 0.05, "{seen}");
        }
    }

    /// The renderer draws up to 10 km behind the plane of such a picture.
    #[test]
    fn without_perspective_what_is_looked_at_is_drawn_from_however_far() {
        for reach in [0.05, 7.0, 900.0, 3000.0, 8000.0, 20_000.0] {
            let eye = Eye { flat: true, reach, ..Eye::default() };
            let place = eye.at + eye.ahead() * reach;
            let behind = (place - eye.camera().position).dot(eye.ahead());
            assert!((1000.0..=5001.0).contains(&behind), "{behind} m from a reach of {reach}");
            // And as much room before it as the scene is wide, or half of all there is.
            assert!(behind >= reach.min(4999.0), "{behind} m from a reach of {reach}");
            let (from, _) = eye.ray(SIZE * 0.5, SIZE);
            assert!(from.distance(eye.camera().position) < 0.1);
        }
    }

    #[test]
    fn orbit_keeps_the_place_it_turns_about_in_the_picture() {
        let mut eye = Eye::default();
        let about = Vec3::new(1.0, 0.5, -0.5);
        let before = eye.on_screen(about, SIZE).unwrap();
        eye.orbit(Vec2::new(80.0, -30.0), about);
        assert!(eye.on_screen(about, SIZE).unwrap().distance(before) < 0.05);
    }

    #[test]
    fn pan_moves_the_scene_with_the_pointer() {
        let mut eye = Eye::default();
        let place = eye.at + eye.ahead() * eye.reach;
        eye.pan(Vec2::new(40.0, 25.0), SIZE.y);
        let seen = eye.on_screen(place, SIZE).unwrap();
        assert!(seen.distance(SIZE * 0.5 + Vec2::new(40.0, 25.0)) < 0.05, "{seen}");
    }

    #[test]
    fn zoom_goes_to_what_is_under_the_pointer() {
        for flat in [false, true] {
            let mut eye = Eye { flat, ..Eye::default() };
            let point = Vec2::new(600.0, 200.0);
            let reach = eye.reach;
            let (from, way) = eye.ray(point, SIZE);
            let place = from + way * (reach + if flat { 1000.0 } else { 0.0 });
            eye.zoom(3.0, point, SIZE);
            settle(&mut eye);
            assert!(eye.reach < reach);
            assert!(eye.on_screen(place, SIZE).unwrap().distance(point) < 0.5);
        }
    }

    #[test]
    fn flying_starts_and_ends_softly() {
        let mut eye = Eye::towards(Vec3::ZERO, Vec3::NEG_Z);
        let ahead = Flight { forward: true, ..Flight::default() };
        eye.step(ahead, 1.0 / 60.0);
        let first = -eye.at.z;
        for _ in 0..60 {
            eye.step(ahead, 1.0 / 60.0);
        }
        let before = -eye.at.z;
        eye.step(ahead, 1.0 / 60.0);
        assert!(first > 0.0 && first < (-eye.at.z - before) * 0.5);
        settle(&mut eye);
        assert!(!eye.is_moving());
    }
}
