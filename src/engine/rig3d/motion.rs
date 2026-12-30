//! What moves the figure on the pages of the Character Editor, and the light and the weather it stands in.

use std::rc::Rc;
use std::sync::Arc;

use glam::{Quat, Vec3};
use horizon::components3d::DirectionalLight3D;
use horizon::nature::Weather;
use horizon::render3d::nanite::mesh3d::rig::{Clip, Rig};
use horizon_core::Color;

/// The first entry of the clips: the model as it was made.
const STILL: &str = "Bind Pose";
/// A clip of the face moves fewer joints than this.
const WHOLE_BODY: usize = 12;
/// Metres a second of a gale, which is a wind of 1.
const GALE: f32 = 17.0;

/// How strong the wind is, in metres a second.
pub(super) const WINDS: [(&str, f32); 4] = [("Off", 0.0), ("2 m/s", 2.0), ("6 m/s", 6.0), ("12 m/s", 12.0)];
pub(super) const RAINS: [(&str, f32); 4] = [("Off", 0.0), ("Light", 0.25), ("Moderate", 0.5), ("Heavy", 1.0)];
pub(super) const HEAVY_RAIN: usize = RAINS.len() - 1;

/// Where the light comes from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Light {
    /// From the front and one side, so that folds and seams are seen.
    #[default]
    Front,
    Noon,
    Evening,
    Overcast,
}

pub(super) const LIGHTS: [Light; 4] = [Light::Front, Light::Noon, Light::Evening, Light::Overcast];

impl Light {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Front => "Front",
            Self::Noon => "Noon",
            Self::Evening => "Evening",
            Self::Overcast => "Overcast",
        }
    }

    /// How the sun has to stand for a figure that looks to `front`, and what it is like.
    pub fn sun(self, front: Vec3) -> (Quat, DirectionalLight3D) {
        let side = front.cross(Vec3::Y);
        let (to_sun, color, illuminance) = match self {
            Self::Front | Self::Overcast => (front - side * 0.7 + Vec3::Y * 0.9, Color::WHITE, 90_000.0),
            Self::Noon => (front * 0.45 - side * 0.15 + Vec3::Y * 1.6, Color::WHITE, 100_000.0),
            Self::Evening => (front * 0.8 - side * 1.1 + Vec3::Y * 0.32, Color { r: 1.0, g: 0.72, b: 0.46, a: 1.0 }, 25_000.0),
        };
        let turn = Quat::from_rotation_arc(Vec3::NEG_Z, -to_sun.normalize_or(Vec3::Y));
        (turn, DirectionalLight3D { color, illuminance, ..DirectionalLight3D::default() })
    }
}

/// The clips of the model, which one plays and how far it is.
#[derive(Default)]
pub(super) struct Motion {
    clips: Vec<Arc<Clip>>,
    names: Option<Rc<[String]>>,
    /// The number of the entry, 0 for the pose without a clip.
    chosen: usize,
    seconds: f64,
    pub plays: bool,
    pub light: Light,
    /// Numbers in [`WINDS`] and [`RAINS`].
    pub wind: usize,
    pub rain: usize,
}

impl Motion {
    /// Takes the clips of the model that move all of the body, and begins with a figure that stands there.
    pub fn learn(&mut self, rig: &Rig) {
        let moves_all = |clip: &&Clip| {
            let mut joints: Vec<_> = clip.tracks.iter().map(|(joint, _)| *joint).collect();
            joints.sort_unstable();
            joints.dedup();
            joints.len() >= WHOLE_BODY.min(rig.joints.len()) && clip.seconds > 0.0
        };
        self.clips = rig.clips.iter().filter(moves_all).cloned().map(Arc::new).collect();
        self.names = Some(std::iter::once(STILL.to_owned()).chain(self.clips.iter().map(|clip| clip.name.clone())).collect());
        let stands = self.clips.iter().position(|clip| clip.name.to_lowercase().contains("idle"));
        (self.chosen, self.seconds, self.plays) = (stands.map_or(0, |at| at + 1), 0.0, false);
    }

    pub fn is_known(&self) -> bool {
        self.names.is_some()
    }

    pub fn names(&self) -> Rc<[String]> {
        self.names.clone().unwrap_or_else(|| Rc::new([STILL.to_owned()]))
    }

    pub const fn chosen(&self) -> usize {
        self.chosen
    }

    /// Plays another one from its beginning.
    pub fn choose(&mut self, at: usize) {
        if at <= self.clips.len() {
            (self.chosen, self.seconds, self.plays) = (at, 0.0, at > 0);
        }
    }

    /// The clip and the moment of it, `None` for the pose without one.
    pub fn clip(&self) -> Option<(&Arc<Clip>, f32)> {
        Some((self.clips.get(self.chosen.checked_sub(1)?)?, self.seconds as f32))
    }

    /// How far it is, from 0 to 1.
    pub fn moment(&self) -> f32 {
        self.clip().map_or(0.0, |(clip, seconds)| seconds / clip.seconds)
    }

    /// Stops at a moment of the clip.
    pub fn go_to(&mut self, moment: f32) {
        let whole = self.clip().map(|(clip, _)| clip.seconds);
        if let Some(whole) = whole {
            (self.seconds, self.plays) = (f64::from(moment.clamp(0.0, 1.0) * whole), false);
        }
    }

    pub fn go_on(&mut self, dt: f32) {
        let whole = self.clip().map(|(clip, _)| f64::from(clip.seconds));
        if let Some(whole) = whole.filter(|_| self.plays) {
            self.seconds = (self.seconds + f64::from(dt)).rem_euclid(whole);
        }
    }

    /// Whether something moves without a clip: strands and skirts in the wind.
    pub const fn blows(&self) -> bool {
        self.wind > 0 || self.rain > 0
    }

    /// `None` for a dry day without wind.
    pub fn weather(&self) -> Option<Weather> {
        let is_grey = self.light == Light::Overcast;
        if !self.blows() && !is_grey {
            return None;
        }
        let of = |all: &[(&str, f32)], at: usize| all.get(at).map_or(0.0, |(_, value)| *value);
        let (wind, rain) = (of(&WINDS, self.wind) / GALE, of(&RAINS, self.rain));
        Some(Weather { wind, rain, clouds: if is_grey { 0.95 } else { rain * 0.8 }, ..Weather::default() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_light_comes_from_the_side_that_one_sees() {
        for front in [Vec3::Z, Vec3::X, Vec3::NEG_Z] {
            for light in LIGHTS {
                let (turn, _) = light.sun(front);
                let shines = turn * Vec3::NEG_Z;
                assert!(shines.dot(front) < -0.1 && shines.y < -0.1, "{light:?} {front}: {shines}");
            }
        }
    }

    #[test]
    fn a_clip_goes_round_and_stops_where_it_is_dragged_to() {
        let clip = |name: &str| Arc::new(Clip { name: name.into(), seconds: 2.0, tracks: vec![] });
        let mut motion = Motion { clips: vec![clip("idle"), clip("walk")], ..Motion::default() };
        assert!(motion.clip().is_none() && motion.moment() == 0.0);
        motion.choose(2);
        assert!(motion.plays);
        motion.go_on(2.5);
        assert!((motion.moment() - 0.25).abs() < 1e-5);
        motion.go_to(0.75);
        motion.go_on(1.0);
        assert!((motion.clip().unwrap().1 - 1.5).abs() < 1e-5 && !motion.plays);
        motion.choose(9);
        assert_eq!(motion.chosen(), 2);
        assert!(motion.weather().is_none());
        motion.wind = 2;
        assert!(motion.weather().is_some_and(|weather| weather.wind > 0.3 && weather.rain == 0.0));
    }
}
