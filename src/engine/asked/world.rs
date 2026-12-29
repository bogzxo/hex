//! A scene as somebody sees it who has to find their way in it: the whole of it, a part, a place for something.

use glam::{Quat, Vec3};
use horizon::bridge::drive::Look;

use super::measure::{Known, metres, place, point};
use super::{Scene, last_word};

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

impl Known {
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
mod tests {
    use std::path::Path;

    use horizon_agent::Cancel;

    use super::super::measure::Measuring;
    use super::*;

    const YARD: &str = "scene 3d\nentity Floor {\n    position: (0, -0.5, 0),\n    PrototypeBlock3D block { size: (40, 1, 20) },\n}\n\
        entity Roof {\n    position: (0, 5, 0),\n    PrototypeBlock3D block { size: (4, 1, 4) },\n}\n";

    fn stand(scene: &str, stand: Stand) -> Result<(Look, String), String> {
        Measuring::default().stand(Path::new("."), Path::new("Yard.scene.hor"), scene.to_owned(), stand, &Cancel::default())
    }

    #[test]
    fn all_of_a_scene_is_in_the_view_from_above() {
        let (look, said) = stand(YARD, Stand::Above { on: None, metres: None, wide: 2.0 }).expect("a floor");
        assert_eq!(look.height, Some(21.0), "{said}");
        assert_eq!(look.from.as_deref(), Some(&[0.0, 35.5, 0.0][..]));
        let (look, said) = stand(YARD, Stand::Above { on: Some([5.0, 0.0, 3.0]), metres: Some(8.0), wide: 2.0 }).expect("a part");
        assert!(look.height == Some(8.0) && said.contains("16 m from left to right"), "{said}");
    }

    #[test]
    fn a_player_looks_from_the_ground_that_they_stand_on() {
        let eyes = |scene: &str, from: Option<Vec<f32>>| stand(scene, Stand::Player { from, to: None }).map(|(look, _)| look.from.expect("a place"));
        assert_eq!(eyes(YARD, Some(vec![10.0, 0.0])), Ok(vec![10.0, 1.65, 0.0]));
        assert_eq!(eyes(YARD, Some(vec![0.0, 0.0, 0.0])), Ok(vec![0.0, 1.65, 0.0]), "below the roof");
        assert!(eyes(YARD, None).expect_err("nobody begins here").contains("no player start"));
        assert!(eyes(YARD, Some(vec![90.0, 0.0])).expect_err("beside the floor").contains("no ground"));
        let begins = format!("{YARD}entity Begin {{\n    position: (3, 0.2, 1),\n    rotation: (0, 90, 0),\n    PlayerStart start {{}},\n}}\n");
        let (look, _) = stand(&begins, Stand::Player { from: None, to: None }).expect("a start");
        assert_eq!(look.from, Some(vec![3.0, 1.65, 1.0]));
        assert!(look.at.is_some_and(|at| (at[0] + 7.0).abs() < 1e-3), "turned to the left: {look:?}");
    }
}
