//! What a save changed of a large scene is cooked for the game, so that it doesn't stand still for that when it starts. In a game four cells that are far away are one mesh, up to eight by eight of them, while the viewport has one mesh for each cell.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex};

use glam::{Affine3, Vec2, Vec3, Vec3Swizzles};
use horizon::assets2d::{EntitySpec, SceneSpec};
use horizon::assets3d::CookService;
use horizon::scene3d::streaming::authored::{Key, terrain_grid};
use horizon::terrain::Heights;
use horizon_core::Rect;

use super::parts::{Order, area_of};
use super::super::world3d::place;
use super::{Cells, GROUND, Planned, has, units};

/// The heights of the terrains of a scene by the names of their folders.
pub(in crate::engine) type Grids = HashMap<String, Heights>;

/// A large scene as its file has it.
pub(super) struct Saved {
    planned: Arc<Planned>,
    grids: Grids,
    /// What is still to be cooked of it.
    left: BTreeSet<Key>,
}

impl Saved {
    /// The meshes of the game that aren't what they were, now that the scene is `now`.
    fn changed(&self, now: &Planned, grids: &Grids) -> BTreeSet<Key> {
        let before = &self.planned;
        let mark = |planned: &Planned, key: &Key| planned.cells.get(key).map(|cell| cell.mark);
        let is_other = |key: &&Key| mark(before, key) != mark(now, key);
        let mut cells: BTreeSet<Key> = before.cells.keys().chain(now.cells.keys()).filter(is_other).copied().collect();
        cells.extend(now.sculpted(&self.grids, grids));
        // Something that was moved is missing where it was, so the plan before counts too.
        cells.iter().flat_map(|key| before.plan.proxy_branch(*key).into_iter().chain(now.plan.proxy_branch(*key))).collect()
    }
}

impl Planned {
    /// The cells that have other heights than before.
    pub(super) fn sculpted(&self, before: &Grids, now: &Grids) -> BTreeSet<Key> {
        let grounds = units(&self.scene, &self.plan).filter(|(_, entity)| has(entity, GROUND));
        let places = grounds.filter_map(|(at, entity)| sculpted(at.get(1).map(|_| &self.scene.entities[at[0]]), entity, before, now));
        places.flat_map(|place| self.cells.iter().filter(move |(_, cell)| cell.reach().intersects(place))).map(|(key, _)| *key).collect()
    }
}

/// Where the heights of a terrain are others than before, seen from above. `None` as well where one of the two isn't read yet.
fn sculpted(above: Option<&EntitySpec>, entity: &EntitySpec, before: &Grids, now: &Grids) -> Option<Rect> {
    let ground = entity.components.iter().find(|component| component.type_name == GROUND)?;
    let field = |wanted: &str| ground.properties.iter().find(|(name, _)| name.eq_ignore_ascii_case(wanted)).map(|(_, value)| value);
    let area = terrain_grid(entity, before)?.differs(terrain_grid(entity, now)?);
    if area.is_empty() {
        return None;
    }
    // The corners beside a changed one have another slope.
    let area = area.grown(1);
    let cell = field("cell").and_then(|value| value.as_f64()).unwrap_or(0.5) as f32;
    let matrix = |entity: &EntitySpec| entity.transform3d.as_ref().map(|pose| place(pose).matrix()).unwrap_or(Affine3::IDENTITY);
    let matrix = above.map(matrix).unwrap_or(Affine3::IDENTITY) * matrix(entity);
    let (low, high) = (area.min.as_vec2() * cell, (area.max - 1).as_vec2() * cell);
    let corners = [low, Vec2::new(high.x, low.y), high, Vec2::new(low.x, high.y)].map(|at| matrix.transform_point3(Vec3::new(at.x, 0.0, at.y)).xz());
    let ends = corners.iter().fold((Vec2::INFINITY, Vec2::NEG_INFINITY), |(low, high), at| (low.min(*at), high.max(*at)));
    Some(Rect::from_corners(ends.0, ends.1))
}

impl Cells {
    /// Goes on with what the game needs, after [`tend`](Self::tend). `is_saved` says whether the files have what the scene has.
    pub fn keep_for_game(&mut self, is_saved: bool, eye: Vec2, cooks: &Arc<Mutex<CookService>>) {
        let was_saved = std::mem::replace(&mut self.is_saved, is_saved);
        let is_known = self.due.is_none() && self.at_work.is_none();
        let Some(planned) = self.planned.clone().filter(|planned| planned.plan.streamed) else { return };
        let Some(part) = self.parts.get_mut(&self.path) else { return };
        if let (Some(job), Some(saved)) = (&self.game_job, &mut part.saved) {
            let (cooked, is_over) = job.news();
            for key in cooked.iter().flat_map(|(_, keys)| keys) {
                saved.left.remove(key);
            }
            if is_over {
                // What can't be cooked is left to the game.
                saved.left.clear();
                self.game_job = None;
            }
        }
        if !is_saved || !is_known || !part.is_ground_read {
            return;
        }
        let is_the_same = was_saved && part.saved.as_ref().is_some_and(|saved| Arc::ptr_eq(&saved.planned, &planned));
        if !is_the_same {
            let grids = part.grids.clone();
            let mut left = BTreeSet::new();
            // How the scene was when it was opened isn't cooked, since a game may have done that long ago.
            if let Some(before) = part.saved.take() {
                left = before.changed(&planned, &grids);
                left.extend(before.left);
            }
            if !left.is_empty() {
                self.game_job = None;
            }
            part.saved = Some(Saved { planned, grids, left });
        }
        // What somebody sees goes first.
        if let Some(saved) = part.saved.as_ref().filter(|saved| !saved.left.is_empty() && self.job.is_none() && self.game_job.is_none()) {
            let mut keys: Vec<_> = saved.left.iter().copied().collect();
            let far = |key: &Key| area_of(*key).center().distance_squared(eye);
            keys.sort_by(|one, other| far(one).total_cmp(&far(other)));
            let order = Order { planned: saved.planned.clone(), grids: saved.grids.clone(), keys, cooks: Arc::downgrade(cooks) };
            self.game_job = order.begin();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::time::{Duration, Instant};

    use horizon::core::threading::WorkScheduler;

    use super::super::parts::tests::nobody;
    use super::super::tests::planned;
    use super::*;

    /// Two kilometers of ground, so that every cell has four neighbours that it can be merged with.
    const LAND: &str = "scene 3d
entity Land { Terrain3D ground { size: (2048, 2048), cell: 2, heights: \"terrain/Land\" } }
entity Rock { position: (100, 0, 100), PrototypeBlock3D block {} }
";

    fn saved(scene: &str, grids: Grids) -> Saved {
        Saved { planned: Arc::new(planned(scene, "").0), grids, left: BTreeSet::new() }
    }

    fn flat() -> Grids {
        HashMap::from([("terrain/Land".to_owned(), Heights::new(2.0))])
    }

    fn levels(keys: &BTreeSet<Key>) -> [usize; 4] {
        [0, 1, 2, 3].map(|level| keys.iter().filter(|key| key.level == level).count())
    }

    #[test]
    fn a_save_cooks_what_changed_with_the_meshes_that_it_is_merged_into() {
        let before = saved(LAND, flat());
        let of = |scene: &str, grids: &Grids| levels(&before.changed(&planned(scene, "").0, grids));
        assert_eq!(of(LAND, &flat()), [0; 4]);
        assert_eq!(of(&LAND.replace("block {}", "block { size: (2, 2, 2) }"), &flat()), [1; 4]);
        // Moved into the cell beside it, and to the other side of the land.
        assert_eq!(of(&LAND.replace("(100, 0, 100)", "(140, 0, 100)"), &flat()), [2, 1, 1, 1]);
        assert_eq!(of(&LAND.replace("(100, 0, 100)", "(-100, 0, 100)"), &flat()), [2; 4]);
        // The whole ground is another one.
        assert_eq!(of(&LAND.replace("cell: 2,", "cell: 2, collision: false,"), &flat()), [256, 64, 16, 4]);
        let mut grids = flat();
        grids.get_mut("terrain/Land").unwrap().write(horizon::terrain::Area::new(glam::IVec2::splat(30), glam::IVec2::splat(34)), &[3.0; 16]);
        assert_eq!(of(LAND, &grids), [1; 4], "sculpted around (64, 64)");
        assert_eq!(of(LAND, &Grids::new()), [0; 4], "not read yet");
    }

    #[test]
    fn sculpting_a_layer_rebuilds_the_cells_under_it() {
        use horizon::components3d::{AssetPath, TerrainHeights3D};
        use horizon::scene3d::streaming::authored::height_grids;

        let source = LAND.replace("\"terrain/Land\" } }", "\"terrain/Land\" }, TerrainEditLayer3D crater { heights: \"terrain/Crater\", strength: 0.5 } }");
        let (planned, _) = planned(&source, "");
        let mut files = TerrainHeights3D::default();
        let crater = AssetPath::new("terrain/Crater");
        let mut delta = Heights::new(2.0);
        files.sculpt(&AssetPath::new("terrain/Land"), &Heights::new(2.0), None);
        files.sculpt(&crater, &delta, None);
        let before = height_grids(&planned.scene, &files);
        delta.write(horizon::terrain::Area::new(glam::IVec2::splat(30), glam::IVec2::splat(34)), &[-6.0; 16]);
        files.sculpt(&crater, &delta, None);
        let now = height_grids(&planned.scene, &files);
        assert_eq!(planned.sculpted(&before, &now).len(), 1);
        assert_eq!(levels(&saved(&source, before).changed(&planned, &now)), [1; 4]);
    }

    #[test]
    fn only_a_save_begins_with_that() {
        let cooks = Arc::new(Mutex::new(CookService::new(Path::new("."), WorkScheduler::new(1)).never_more()));
        let mut cells = Cells::default();
        let spec = |scene: &str| Arc::new(SceneSpec::parse(scene).unwrap());
        let (first, second) = (spec(LAND), spec(&LAND.replace("block {}", "block { size: (2, 2, 2) }")));
        let mut until = |cells: &mut Cells, scene: &Arc<SceneSpec>, is_saved: bool, is_it: &dyn Fn(&Cells) -> bool| {
            let began = Instant::now();
            while !is_it(cells) {
                let (news, _) = cells.tick(Path::new("Valley.scene.hor"), Some(scene), nobody);
                cells.tend(news, Vec2::ZERO, vec![], (1, true, &|_| flat()), &cooks);
                cells.keep_for_game(is_saved, Vec2::ZERO, &cooks);
                assert!(began.elapsed() < Duration::from_secs(20), "that never happens");
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        let saved = |cells: &Cells| cells.parts.get(Path::new("Valley.scene.hor")).and_then(|part| part.saved.as_ref().map(|saved| (saved.planned.clone(), saved.left.len())));
        until(&mut cells, &first, true, &|cells| saved(cells).is_some());
        assert_eq!(saved(&cells).unwrap().1, 0, "nothing is cooked for opening it");
        let is_second = |cells: &Cells| cells.planned.as_ref().is_some_and(|planned| Arc::ptr_eq(&planned.scene, &second));
        until(&mut cells, &second, false, &is_second);
        assert!(cells.game_job.is_none() && Arc::ptr_eq(&saved(&cells).unwrap().0.scene, &first), "it isn't saved");
        until(&mut cells, &second, true, &|cells| cells.game_job.is_some());
        assert_eq!(saved(&cells).unwrap().1, 4);
        until(&mut cells, &second, true, &|cells| cells.game_job.is_none());
        assert_eq!(saved(&cells).unwrap().1, 0);
    }
}
