//! The path one entity took through a Play session, the path of the run before it, and where the
//! movement tunables of the entity would send it. Both paths live in fixed buffers of 4 KiB, so
//! recording and drawing them never allocates.

use glam::Vec2;
use horizon_core::Color;
use horizon_graphics::Canvas;

/// The most poses one path keeps; the oldest leaves first.
pub(super) const SAMPLES: usize = 256;
/// The points of a predicted arc.
pub(super) const ARC: usize = 48;
/// How finely a path is rounded between two poses.
const SUBDIVISIONS: usize = 4;
/// Every how many poses a ghost figure of the sprite stands.
pub(super) const KEYFRAME: usize = 24;
/// The gravity of a game that names none, in pixels per second squared.
const GRAVITY: f32 = 980.0;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Pose {
    pub tick: u32,
    pub position: Vec2,
    pub rotation: f32,
}

pub(super) struct Trail {
    poses: Box<[Pose; SAMPLES]>,
    start: usize,
    len: usize,
}

impl Default for Trail {
    fn default() -> Self {
        Self {
            poses: Box::new([Pose::default(); SAMPLES]),
            start: 0,
            len: 0,
        }
    }
}

impl Trail {
    pub fn len(&self) -> usize {
        self.len
    }

    /// The pose at `index`, the oldest first.
    pub fn pose(&self, index: usize) -> Option<Pose> {
        (index < self.len).then(|| self.poses[(self.start + index) % SAMPLES])
    }

    fn newest(&self) -> Option<Pose> {
        self.len.checked_sub(1).and_then(|last| self.pose(last))
    }

    pub fn clear(&mut self) {
        self.start = 0;
        self.len = 0;
    }

    /// Adds a pose. One that did not move only brings the newest up to date, so that standing
    /// still does not push the path out of the buffer.
    pub fn push(&mut self, pose: Pose) {
        if let Some(newest) = self.newest()
            && newest.position.distance_squared(pose.position) < 0.25
        {
            self.poses[(self.start + self.len - 1) % SAMPLES] = pose;
            return;
        }
        if self.len == SAMPLES {
            self.start = (self.start + 1) % SAMPLES;
            self.len -= 1;
        }
        self.poses[(self.start + self.len) % SAMPLES] = pose;
        self.len += 1;
    }

    fn truncate_after(&mut self, tick: u32) {
        while self.newest().is_some_and(|pose| pose.tick > tick) {
            self.len -= 1;
        }
    }

    fn copy_from(&mut self, other: &Self) {
        self.poses.copy_from_slice(other.poses.as_slice());
        self.start = other.start;
        self.len = other.len;
    }

    /// Draws the path as a rounded curve. `screen` leads from the world to the screen.
    pub fn paint(
        &self,
        canvas: &mut Canvas,
        screen: impl Fn(Vec2) -> Vec2,
        width: f32,
        ink: Color,
    ) {
        if self.len < 2 {
            return;
        }
        let at = |index: isize| {
            let index = index.clamp(0, self.len as isize - 1) as usize;
            screen(self.pose(index).unwrap_or_default().position)
        };
        let mut from = at(0);
        for segment in 0..self.len as isize - 1 {
            let (a, b, c, d) = (
                at(segment - 1),
                at(segment),
                at(segment + 1),
                at(segment + 2),
            );
            // A jump across the level, as a respawn makes, is not rounded or joined.
            if b.distance_squared(c) > 400.0 * 400.0 {
                from = c;
                continue;
            }
            for step in 1..=SUBDIVISIONS {
                let t = step as f32 / SUBDIVISIONS as f32;
                // Catmull-Rom through the four poses.
                let to = 0.5
                    * (2.0 * b
                        + (c - a) * t
                        + (2.0 * a - 5.0 * b + 4.0 * c - d) * t * t
                        + (3.0 * b - a - 3.0 * c + d) * t * t * t);
                canvas.line(from, to, width, ink);
                from = to;
            }
        }
    }
}

/// The paths of the entity that is followed: this run and the run before.
#[derive(Default)]
pub(super) struct Trails {
    pub live: Trail,
    pub ghost: Trail,
    /// The name of the entity the paths are of.
    entity: String,
}

impl Trails {
    /// Follows `name`; the paths of another entity are dropped.
    pub fn follow(&mut self, name: &str) {
        if self.entity != name {
            name.clone_into(&mut self.entity);
            self.live.clear();
            self.ghost.clear();
        }
    }

    pub fn entity(&self) -> &str {
        &self.entity
    }

    /// A new run: what was live becomes the ghost.
    pub fn begin_run(&mut self) {
        if self.live.len() > 1 {
            std::mem::swap(&mut self.live, &mut self.ghost);
        }
        self.live.clear();
    }

    /// The game went back to `tick`: what was run stays as the ghost, and the live path goes on
    /// from there.
    pub fn rewind(&mut self, tick: u64) {
        let tick = u32::try_from(tick).unwrap_or(u32::MAX);
        if self.live.newest().is_some_and(|pose| pose.tick > tick) {
            // Dragging further back must not shorten the ghost of the run.
            if self.ghost.newest().map_or(0, |pose| pose.tick)
                < self.live.newest().map_or(0, |pose| pose.tick)
                || self.ghost.len() < 2
            {
                self.ghost.copy_from(&self.live);
            }
            self.live.truncate_after(tick);
        }
    }

    /// The colour of the run before.
    pub fn ghost_ink() -> Color {
        Color::rgba8(150, 205, 222, 150)
    }
}

/// The numbers of an entity that shape a jump.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Tunables {
    pub jump: Option<f32>,
    pub gravity: Option<f32>,
    pub speed: Option<f32>,
}

impl Tunables {
    /// Takes a field as a scene or a script writes it. A later one wins.
    pub fn take(&mut self, name: &str, raw: &str) {
        let name = name.rsplit('.').next().unwrap_or(name);
        let Ok(value) = raw.trim().parse::<f32>() else {
            return;
        };
        if !value.is_finite() {
            return;
        }
        let is = |names: &[&str]| names.iter().any(|known| name.eq_ignore_ascii_case(known));
        if is(&[
            "jump_speed",
            "jump_velocity",
            "jump_force",
            "jump_power",
            "jump_strength",
            "jumpspeed",
            "jumpforce",
        ]) {
            self.jump = Some(value);
        } else if is(&["gravity", "gravity_scale"]) {
            self.gravity = Some(value);
        } else if is(&[
            "speed",
            "move_speed",
            "run_speed",
            "walk_speed",
            "max_speed",
            "movespeed",
        ]) {
            self.speed = Some(value);
        }
    }

    /// Whether these can bend an arc.
    pub fn jumps(&self) -> bool {
        self.jump.is_some_and(|jump| jump != 0.0)
    }

    /// Where a jump from `origin` goes, in the Y-up world, by plain kinematics.
    pub fn arc(&self, origin: Vec2) -> [Vec2; ARC] {
        let up = self.jump.unwrap_or(0.0).abs();
        let gravity = self.gravity.map_or(GRAVITY, |value| {
            // A small number is a scale of the usual gravity.
            if value.abs() <= 10.0 {
                value.abs() * GRAVITY
            } else {
                value.abs()
            }
        });
        let gravity = gravity.max(1.0);
        let across = self.speed.map_or(120.0, f32::abs);
        // Up and back down to where it started.
        let flight = (2.0 * up / gravity).clamp(0.05, 6.0);
        std::array::from_fn(|i| {
            let t = flight * i as f32 / (ARC - 1) as f32;
            origin + Vec2::new(across * t, up * t - 0.5 * gravity * t * t)
        })
    }
}
