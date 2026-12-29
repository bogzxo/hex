//! A scene as somebody sees it who has to find their way in it: the whole of it, a part, a place for something.

mod area;
mod changed;
mod check;
mod map;
mod overview;

use glam::{Quat, Vec3};
use horizon::bridge::drive::Look;

use super::measure::{Known, metres, place, point};
use super::{Scene, last_word};

pub(crate) use area::{Spot, Wish};
pub(crate) use map::Map;

/// How high the eyes of somebody are who stands on the ground, in metres.
const EYES: f32 = 1.65;
/// How much farther than the scene a view of all of it reaches.
const MARGIN: f32 = 1.05;
/// Metres above everything from which it is seen from above.
const ABOVE: f32 = 30.0;

/// A place to look from that hangs on what the scene is like there.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Stand {
    /// Straight down, on the whole scene or on so many metres of it around a place.
    Above { on: Option<[f32; 3]>, metres: Option<f32>, wide: f32 },
    /// From the eyes of a player, who stands at a place of the ground or where the game begins.
    Player { from: Option<Vec<f32>>, to: Option<[f32; 3]> },
}

/// A question about the world of a scene.
#[derive(Debug, Clone)]
pub(crate) enum Whole {
    Overview,
    Area { at: Spot, radius: Option<f32> },
    Find(Box<Wish>),
    Check { at: Option<Spot>, radius: Option<f32> },
    /// What the person has selected, and where they look from and to.
    Selection { selected: Vec<String>, look: Option<[Vec3; 2]> },
}

impl Known {
    /// Answers a question about the scene, with a map where that says more than words.
    pub(super) fn world(&self, asked: &Whole, goes_on: &dyn Fn() -> bool) -> Result<(String, Option<Map>), String> {
        let (text, map) = match asked {
            Whole::Overview => self.overview(),
            Whole::Area { at, radius } => self.area(at, *radius)?,
            Whole::Find(wish) => self.find(wish, goes_on)?,
            Whole::Check { at, radius } => (self.check(at.as_ref().map(|at| (at, *radius)), goes_on)?, None),
            Whole::Selection { selected, look } => (self.selection(selected, *look), None),
        };
        Ok(match map {
            Some(map) => (format!("{text}\n{}", map.says()), Some(map)),
            None => (text, None),
        })
    }

    fn selection(&self, selected: &[String], look: Option<[Vec3; 2]>) -> String {
        /// As many are named each in a line.
        const NAMED: usize = 20;
        let mut lines = Vec::new();
        for name in selected.iter().rev().take(NAMED) {
            let Ok(index) = self.scene.at(name) else { continue };
            let size = self.measurer.span(index).map(|(low, high)| format!(", {} m large, from {} m up", place(high - low), metres(low.y)));
            lines.push(format!("Selected: {name} at {}{}.", place(self.scene.world_of(index)), size.unwrap_or_default()));
        }
        if selected.is_empty() {
            lines.push("Selected: nothing.".to_owned());
        } else if selected.len() > NAMED {
            lines.push(format!("and {} more.", selected.len() - NAMED));
        }
        if let Some([from, to]) = look {
            let ahead = (to - from).normalize_or(Vec3::NEG_Z);
            lines.push(match self.measurer.ray(from, from + ahead * 2_000.0) {
                Some(hit) => {
                    let on = hit.on.map_or_else(|| "something of the scene".to_owned(), |index| self.scene.path_of(index));
                    format!("The person looks from {} at {on}, in the middle of the viewport is {}, {} m away.", place(from), place(hit.at), metres(hit.away))
                }
                None => format!("The person looks from {} in the direction {}, with nothing solid in the middle of the viewport.", place(from), place(ahead)),
            });
        }
        lines.join("\n")
    }

    /// The camera for a stand, and where that is in words.
    pub(super) fn stand(&self, stand: &Stand) -> Result<(Look, String), String> {
        match stand {
            Stand::Above { on, metres: across, wide } => {
                let reach = self.measurer.reaches();
                let (low, high) = reach.unwrap_or((Vec3::splat(-10.0), Vec3::splat(10.0)));
                let size = high - low;
                let height = across.unwrap_or_else(|| (size.z.max(size.x / wide.max(0.01)) * MARGIN).max(2.0)).clamp(0.5, 100_000.0);
                let on = on.map_or((low + high) * 0.5, Vec3::from);
                let from = on.with_y(high.y.max(on.y) + ABOVE);
                let look = Look { from: Some(from.to_array().to_vec()), at: Some(on.with_y(from.y - 1.0).to_array()), height: Some(height), ..Look::default() };
                Ok((look, format!("from above, ({}, {}) in the middle, {} m from left to right and {} m from top to bottom, -Z is up", metres(on.x), metres(on.z), metres(height * wide), metres(height))))
            }
            Stand::Player { from, to } => {
                let start = self.scene.player_start();
                let (at, has_height, turned) = match (from, start) {
                    (Some(from), _) => {
                        let (at, has_height) = point(from)?;
                        (at, has_height, None)
                    }
                    (None, Some(id)) => (self.scene.world_of(id), true, Some(Quat::from_affine3a(&self.scene.document.world3(id)) * Vec3::NEG_Z)),
                    (None, None) => return Err("The scene has no player start. Say where the player stands with from, [x, z] is enough.".to_owned()),
                };
                let levels = self.measurer.levels(at, None);
                // Somebody who stands on a bridge doesn't stand below it.
                let below = levels.iter().find(|level| has_height && level.height <= at.y + 0.5);
                let ground = below.or(levels.first()).ok_or_else(|| format!("There is no ground at ({}, {}).", metres(at.x), metres(at.z)))?.height;
                let eyes = at.with_y(ground + EYES);
                let ahead = turned.unwrap_or(Vec3::NEG_Z).with_y(0.0).normalize_or(Vec3::NEG_Z);
                let to = to.map_or(eyes + ahead * 10.0, Vec3::from);
                let look = Look { from: Some(eyes.to_array().to_vec()), at: Some(to.to_array()), ..Look::default() };
                Ok((look, format!("from the eyes of a player at {}", place(at.with_y(ground)))))
            }
        }
    }
}

impl Scene {
    /// Where the player begins: the marker for it, or else an entity that is one by its name or a tag.
    pub(super) fn player_start(&self) -> Option<usize> {
        let nodes = &self.document.entities;
        let has = |name: &str| nodes.iter().position(|node| node.components.iter().any(|component| last_word(&component.kind) == name));
        let is_player = |word: &str| word.eq_ignore_ascii_case("player");
        has("PlayerStart").or_else(|| nodes.iter().position(|node| is_player(&node.name) || super::tags::of(node, &self.document.source).any(is_player)))
    }
}

#[cfg(test)]
mod tests;
