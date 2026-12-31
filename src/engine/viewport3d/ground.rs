//! Where something new stands: on what is in the middle of the viewport, the terrain, a block or a model. It is read from
//! the scene itself and not asked from the renderer, so it is known at once and adding something stays one step of undo.

use std::collections::HashSet;

use glam::{Vec2, Vec3};
use horizon::components3d::{Terrain3D, TerrainHeights3D};
use horizon::scene::EntityId;
use horizon_core::Rect;
use horizon_ui::overlay::{Span, plane_meets};

use super::super::EngineWorkspaceView;
use super::super::document::Document;
use super::super::path3d;
use super::super::sculpt3d::Lies;
use super::{ABOVE_GROUND, Viewport3D};

/// What is further away than this in the middle of the viewport is no place for something new, in metres, as long as the
/// camera is near the ground. See [`Viewport3D::reach`].
pub(super) const FAR: f32 = 100.0;
/// From high up it is this many times the height, so everything is meant that one looks down on by more than 14 degrees.
const NOT_FAR: f32 = 4.0;
/// So many places along each side of a terrain are looked at for the one that is nearest to the middle of the viewport.
const TRIED: u32 = 24;
/// The cosine of how far from the middle of the viewport a place is still in it.
const IN_VIEW: f32 = 0.7;
/// So far before the camera stands what finds nothing there.
pub(super) const AHEAD: f32 = 10.0;
/// Steeper than about 75 degrees is a wall, and nothing stands on it.
pub(super) const LEVEL: f32 = 0.25;
/// How much higher or lower it may be half a metre further, where the grid would have it. More than that is an edge.
const STEP: f32 = 0.5;

/// A place for something new.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in super::super) struct Spot {
    pub at: Vec3,
    pub on: On,
}

/// What is below a [`Spot`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in super::super) enum On {
    /// Nothing, or only the grid of an empty scene.
    Grid,
    /// A block or a model.
    Thing,
    Terrain,
}

/// The blocks that came one after the other while the camera stood still. They go beside each other, and not on top of the
/// one that is in the middle of the viewport since the first of them.
#[derive(Default)]
pub(super) struct Row {
    seen_from: (Vec3, Vec3),
    names: Vec<String>,
}

/// How far along a ray it meets a triangle, from either side of it.
pub(super) fn meets(from: Vec3, along: Vec3, [a, b, c]: &[Vec3; 3]) -> Option<f32> {
    let (ab, ac) = (*b - *a, *c - *a);
    let across = along.cross(ac);
    let faces = ab.dot(across);
    if faces.abs() < 1e-12 {
        return None;
    }
    let way = (from - *a) / faces;
    let u = way.dot(across);
    let over = way.cross(ab);
    let v = along.dot(over);
    let away = ac.dot(over);
    // A little more than the triangle, or a ray would slip through between two of them.
    const EDGE: f32 = 1e-5;
    (u >= -EDGE && v >= -EDGE && u + v <= 1.0 + EDGE && away >= 0.0).then_some(away)
}

/// How far along a ray it comes into a box. 0 from inside of it.
pub(super) fn enters(from: Vec3, along: Vec3, span: Span) -> Option<f32> {
    crosses(from, along, span).map(|(near, _)| near)
}

/// Where along a ray it comes into a box and where it leaves it.
pub(super) fn crosses(from: Vec3, along: Vec3, (low, high): Span) -> Option<(f32, f32)> {
    let (mut near, mut far) = (0.0_f32, f32::MAX);
    for axis in 0..3 {
        if along[axis].abs() < 1e-9 {
            if from[axis] < low[axis] - 1e-3 || from[axis] > high[axis] + 1e-3 {
                return None;
            }
            continue;
        }
        let (one, other) = ((low[axis] - 1e-3 - from[axis]) / along[axis], (high[axis] + 1e-3 - from[axis]) / along[axis]);
        (near, far) = (near.max(one.min(other)), far.min(one.max(other)));
    }
    (near <= far).then_some((near, far))
}

pub(super) fn normal_of([a, b, c]: &[Vec3; 3]) -> Vec3 {
    (*b - *a).cross(*c - *a).normalize_or_zero()
}

/// Half a metre is as fine as one wants to see in the text. How high it is stays as it is.
fn on_the_grid(at: Vec3) -> Vec3 {
    let half = |value: f32| (value * 2.0).round() * 0.5;
    Vec3::new(half(at.x), at.y, half(at.z))
}

fn tidy(at: Vec3) -> Vec3 {
    (at * 1000.0).round() / 1000.0
}

impl Viewport3D {
    /// The terrains of the scene whose heights are read.
    pub(super) fn lands(&self) -> Vec<Lies> {
        let world = &self.scene.world;
        if world.resources.get::<TerrainHeights3D>().is_none() {
            return vec![];
        }
        let shown = world.query::<Terrain3D>().filter(|(id, _)| world.hierarchy_enabled(*id));
        shown.filter_map(|(id, terrain)| Lies::of(world, id, terrain, world.world_matrix(id)?)).collect()
    }

    /// What a ray meets first within `far` metres, with the normal there. What is in `without` doesn't count.
    fn touched(&self, (from, along): (Vec3, Vec3), far: f32, without: &HashSet<EntityId>) -> Option<(Vec3, Vec3, On)> {
        let along = along.normalize_or_zero();
        let lands = self.lands().into_iter().filter_map(|land| land.touch(&self.scene.world, (from, along), far));
        let land = lands.map(|place| place.distance(from)).min_by(f32::total_cmp);
        let mut first = land.map(|away| (away, Vec3::Y, On::Terrain));
        let solids = self.solids().into_iter().filter(|id| !without.contains(id));
        let mut solids: Vec<_> = solids.filter_map(|id| Some((enters(from, along, self.box_of(id)?)?, id))).collect();
        solids.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (begins, id) in solids {
            if begins > first.map_or(far, |(away, ..)| away) {
                break;
            }
            for triangle in self.triangles(id, Vec3::ZERO) {
                let nearer = |away: &f32| *away < first.map_or(far, |(first, ..)| first);
                if let Some(away) = meets(from, along, &triangle).filter(nearer) {
                    first = Some((away, normal_of(&triangle), On::Thing));
                }
            }
        }
        first.map(|(away, normal, on)| (from + along * away, normal, on))
    }

    /// How high everything is that lies above or below a place and isn't a wall.
    fn levels(&self, at: Vec3, without: &HashSet<EntityId>) -> Vec<(f32, On)> {
        let lands = self.lands().into_iter().filter_map(|land| land.at(&self.scene.world, at));
        let mut levels: Vec<_> = lands.map(|place| (place.y, On::Terrain)).collect();
        for id in self.solids().into_iter().filter(|id| !without.contains(id)) {
            let Some((low, high)) = self.box_of(id) else { continue };
            if at.x < low.x || at.x > high.x || at.z < low.z || at.z > high.z {
                continue;
            }
            let from = at.with_y(high.y + 1.0);
            let triangles = self.triangles(id, Vec3::ZERO).into_iter().filter(|triangle| normal_of(triangle).y.abs() >= LEVEL);
            levels.extend(triangles.filter_map(|triangle| Some((from.y - meets(from, Vec3::NEG_Y, &triangle)?, On::Thing))));
        }
        levels
    }

    /// What is under a point of the window.
    pub(in super::super) fn place_under(&self, point: Vec2, area: Rect, without: &HashSet<EntityId>) -> Option<Vec3> {
        let ray = self.stage.camera.ray(point - area.min(), area.size());
        let far = self.reach(ray.0, without);
        let grid = || plane_meets(ray, Vec3::ZERO, Vec3::Y).filter(|place| place.distance(ray.0) < far);
        self.touched(ray, far, without).map(|(place, ..)| place).or_else(grid)
    }

    /// The nearest thing below a place and how high it is there.
    pub(super) fn ground_below(&self, at: Vec3, without: &HashSet<EntityId>) -> Option<(f32, On)> {
        let below = self.levels(at, without).into_iter().filter(|(height, _)| *height <= at.y + 1e-3);
        below.max_by(|a, b| a.0.total_cmp(&b.0))
    }

    /// The height at a place that is nearest to its own.
    pub(super) fn ground_near(&self, at: Vec3, without: &HashSet<EntityId>) -> Option<f32> {
        let heights = self.levels(at, without).into_iter().map(|(height, _)| height);
        heights.min_by(|a, b| (a - at.y).abs().total_cmp(&(b - at.y).abs()))
    }

    /// How high it is at a place, on the same kind of thing as `spot` and as near to its height as there is one.
    pub(super) fn height_beside(&self, spot: Spot, at: Vec3, without: &HashSet<EntityId>) -> Option<f32> {
        let levels = self.levels(at.with_y(spot.at.y), without).into_iter().filter(|(_, on)| *on == spot.on);
        levels.map(|(height, _)| height).min_by(|a, b| (a - spot.at.y).abs().total_cmp(&(b - spot.at.y).abs()))
    }

    /// A place in the air goes down to what is below it, at most by `deep` metres.
    pub(super) fn put_down(&self, place: Vec3, deep: f32, without: &HashSet<EntityId>) -> Spot {
        let at = on_the_grid(place);
        let below = self.levels(at, without).into_iter().filter(|(height, _)| (0.0..=deep).contains(&(place.y - height)));
        if let Some((height, on)) = below.max_by(|a, b| a.0.total_cmp(&b.0)) {
            return Spot { at: tidy(at.with_y(height)), on };
        }
        // Who stands on the grid and looks straight on wants it there too, and not in the air before the eyes.
        let height = if (0.0..=deep).contains(&place.y) { 0.0 } else { (place.y * 2.0).round() * 0.5 };
        Spot { at: at.with_y(height), on: On::Grid }
    }

    /// How far away something may be in the middle of the viewport to be meant. Who stands on the ground and looks at the
    /// hills wants what is new before them. Who looks down on a whole terrain wants it down there.
    fn reach(&self, eye: Vec3, without: &HashSet<EntityId>) -> f32 {
        let below = self.levels(eye, without).into_iter().map(|(height, _)| height).filter(|height| *height <= eye.y);
        // Beside a terrain it counts how high it lies.
        let beside = || self.lands().iter().map(|land| land.reaches().0.y).reduce(f32::max);
        let ground = below.reduce(f32::max).or_else(beside).unwrap_or(0.0);
        ((eye.y - ground) * NOT_FAR).max(FAR)
    }

    /// The place on a terrain that is nearest to the middle of the viewport, if there is one in the viewport.
    fn on_land_in_view(&self, eye: Vec3, ahead: Vec3) -> Option<Vec3> {
        let step = |n: u32| (n as f32 + 0.5) / TRIED as f32;
        let places = self.lands().into_iter().flat_map(|land| {
            let (low, high) = land.reaches();
            let all = (0..TRIED * TRIED).map(|n| low + (high - low) * Vec3::new(step(n % TRIED), 0.0, step(n / TRIED)));
            land.below(&self.scene.world, all)
        });
        let seen = places.map(|place| (place, (place - eye).normalize_or_zero().dot(ahead))).filter(|(_, near)| *near > IN_VIEW);
        seen.max_by(|a, b| a.1.total_cmp(&b.1)).map(|(place, _)| place)
    }

    /// Where something new is put: on what is in the middle of the viewport, or on the grid there, or on the terrain
    /// beside it, or else before the camera. Before a wall and below a ceiling it is the floor.
    pub(super) fn free_place(&self, without: &HashSet<EntityId>) -> Spot {
        let (eye, ahead) = (self.stage.camera.position, self.stage.camera.ahead());
        let far = self.reach(eye, without);
        match self.touched((eye, ahead), far, without) {
            Some((place, normal, _)) if normal.y.abs() < LEVEL || ahead.y > 0.0 => {
                self.put_down(place - ahead * (place.distance(eye) * 0.5).min(0.5), far, without)
            }
            Some((place, _, on)) => {
                let spot = Spot { at: place, on };
                let even = on_the_grid(place);
                let height = self.height_beside(spot, even, without).filter(|height| (height - place.y).abs() < STEP);
                Spot { at: tidy(height.map_or(place, |height| even.with_y(height))), on }
            }
            None => {
                let grid = plane_meets((eye, ahead), Vec3::ZERO, Vec3::Y).map(|place| (place, place.distance(eye)));
                if let Some((place, _)) = grid.filter(|(_, away)| *away < FAR) {
                    return Spot { at: on_the_grid(place).with_y(0.0), on: On::Grid };
                }
                let before = self.put_down(eye + ahead * AHEAD, AHEAD, without);
                // It would hang in the air there. Below it, or anywhere in the viewport, there may be something to stand on.
                if before.on != On::Grid || before.at.y == 0.0 {
                    return before;
                }
                if let Some(place) = self.on_land_in_view(eye, ahead) {
                    let even = on_the_grid(place);
                    let spot = Spot { at: place, on: On::Terrain };
                    return Spot { at: tidy(self.height_beside(spot, even, without).map_or(place, |height| even.with_y(height))), ..spot };
                }
                let below = self.put_down(eye + ahead * AHEAD, far, without);
                match grid.filter(|(_, away)| *away < far) {
                    _ if below.on != On::Grid => below,
                    Some((place, _)) => Spot { at: on_the_grid(place).with_y(0.0), on: On::Grid },
                    None => before,
                }
            }
        }
    }
}

impl Viewport3D {
    /// What belongs to the row of blocks that the next one goes on with. It ends when the camera moves.
    pub(super) fn row(&mut self, document: &Document) -> HashSet<EntityId> {
        let seen_from = (self.stage.camera.position, self.stage.camera.ahead());
        if self.row.seen_from != seen_from {
            self.row = Row { seen_from, names: vec![] };
        }
        let top = document.place_for(None);
        let nodes = document.entities.iter().enumerate();
        let of_it = nodes.filter(|(_, node)| node.parent == top && self.row.names.contains(&node.name));
        let of_it: Vec<_> = of_it.map(|(index, _)| index).collect();
        self.families(&of_it)
    }

    pub(super) fn go_on_with_row(&mut self, name: &str) {
        self.row.names.push(name.to_owned());
    }

    /// How far a new block that would go from `low` to `high` moves aside, see [`Self::beside`], and up or down to what
    /// it stands on there.
    pub(super) fn aside(&self, spot: Spot, (low, high): Span, row: &HashSet<EntityId>) -> Vec3 {
        let aside = self.beside(low, high);
        if aside == Vec3::ZERO {
            return aside;
        }
        let there = spot.at + aside;
        // Beside a ramp on the terrain there is only the terrain. It stands on that, if it isn't far above or below.
        let anything = || {
            let levels = self.levels(there, row).into_iter().map(|(height, _)| height - spot.at.y);
            let near = levels.filter(|by| spot.on != On::Grid && by.abs() <= AHEAD);
            Some(spot.at.y + near.min_by(|a, b| a.abs().total_cmp(&b.abs()))?)
        };
        let height = self.height_beside(spot, there, row).or_else(anything);
        aside.with_y(height.map_or(0.0, |height| height - spot.at.y))
    }
}

impl EngineWorkspaceView {
    /// Where something new is put, see [`Viewport3D::free_place`]. For a block the ones that came before it since the
    /// camera moved don't count.
    pub(in super::super) fn new_spot(&mut self, is_block: bool) -> Spot {
        let nowhere = Spot { at: Vec3::ZERO, on: On::Grid };
        let (Some(document), Some(view)) = (&self.document, self.view3d.get_mut()) else { return nowhere };
        if !view.scene.is_up_to_date(document) {
            view.scene.read(document);
        }
        let row = if is_block { view.row(document) } else { HashSet::new() };
        view.free_place(&row)
    }

    /// Lays the path of something new on what it stands on, with all its points. A path that is longer than the block below
    /// its middle lies on the terrain as a whole, if there is one. On an empty grid it stays as it is.
    pub(super) fn lay_path(&mut self, index: usize, spot: Spot) {
        let (Some(document), Some(view)) = (&mut self.document, self.view3d.get_mut()) else { return };
        if spot.on == On::Grid {
            return;
        }
        let none = HashSet::new();
        let places: Vec<_> = path3d::Path::of(document, index).map_or(vec![], |path| path.places().collect());
        let below_all = |on: On| places.iter().all(|at| view.height_beside(Spot { on, ..spot }, *at, &none).is_some());
        let on = if !below_all(spot.on) && below_all(On::Terrain) { On::Terrain } else { spot.on };
        let height = |at: Vec3| Some(view.height_beside(Spot { on, ..spot }, at, &none)? + ABOVE_GROUND);
        // It belongs to what was added, so one undo takes back both.
        let result = path3d::lay(document, index, height);
        self.result(result);
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use glam::{IVec2, Quat};
    use horizon::components3d::{GroundPart3D, PrototypeBlock3D, TerrainLayer3D};
    use horizon::terrain::{Area, Heights};

    use super::super::super::blockout;
    use horizon::scene_view::ViewCamera;
    use super::super::{BLOCK, Landing, Viewport3D};
    use super::*;

    /// A hall whose floor is 3 m high, with a table on it that is a metre high.
    const HALL: &str = "scene 3d\nentity Floor {\n    position: (0, 2.5, 0),\n    PrototypeBlock3D block { size: (40, 1, 40) },\n}\n\
        entity Table {\n    position: (0, 3.5, 0),\n    PrototypeBlock3D block { size: (2, 1, 2) },\n}\n";

    fn looking(source: &str, from: Vec3, to: Vec3) -> EngineWorkspaceView {
        let mut view = EngineWorkspaceView::new();
        view.document = Some(Document::parse("Test.scene.hor".into(), source.into()).unwrap());
        let library = view.library_3d(Path::new("."));
        *view.view3d.get_mut() = Some(Box::new(Viewport3D::new(library, Path::new("Test.scene.hor"))));
        look(&mut view, from, to);
        view
    }

    fn look(view: &mut EngineWorkspaceView, from: Vec3, to: Vec3) {
        view.view3d.get_mut().as_mut().unwrap().stage.camera = ViewCamera::towards(from, to);
    }

    /// The lowest and the highest place of the blocks of what is chosen.
    fn span(view: &mut EngineWorkspaceView) -> (Vec3, Vec3) {
        let index = view.selected().expect("what was added is chosen");
        let (document, seen) = (view.document.as_ref().unwrap(), view.view3d.get_mut().as_mut().unwrap());
        seen.scene.read(document);
        super::super::join(seen.scene.family(index).into_iter().filter_map(|id| seen.box_of(id))).expect("a block")
    }

    fn stands(view: &EngineWorkspaceView) -> Vec3 {
        view.document.as_ref().unwrap().world3(view.selected().unwrap()).translation.into()
    }

    #[test]
    fn what_is_added_stands_on_what_is_in_the_middle_of_the_viewport() {
        let shapes = blockout::SHAPES.iter().filter(|(name, ..)| *name != "Cut").map(|(name, ..)| format!("Block: {name}"));
        let seeds = blockout::SEEDS.iter().map(|seed| format!("Blockout: {}", seed.name));
        for entry in shapes.chain(seeds) {
            let mut view = looking(HALL, Vec3::new(12.0, 11.0, 8.0), Vec3::new(12.0, 3.0, 0.0));
            assert!(view.create_blocks(&entry), "{entry}");
            let (low, high) = span(&mut view);
            assert!((low.y - 3.0).abs() < 2e-3 && high.y > 3.1, "{entry} goes from {low} to {high}");
        }
        // What has no lower edge stands there itself, and a lamp hangs above it.
        for (kind, above) in [(None, 0.0), (Some("AudioSource3D"), 0.0), (Some(BLOCK), 0.5), (Some("OmniLight3D"), 2.5), (Some("Water3D"), 0.2)] {
            let mut view = looking(HALL, Vec3::new(12.0, 11.0, 8.0), Vec3::new(12.0, 3.0, 0.0));
            view.create_3d(None, kind, None, None);
            assert!(stands(&view).distance(Vec3::new(12.0, 3.0 + above, 0.0)) < 2e-3, "{kind:?} {}", stands(&view));
        }
    }

    #[test]
    fn on_top_of_a_table_and_on_the_floor_before_it() {
        let mut view = looking(HALL, Vec3::new(0.0, 9.0, 1.0), Vec3::new(0.0, 4.0, 0.0));
        assert!(view.create_blocks("Block: Box"));
        assert_eq!(stands(&view), Vec3::new(0.0, 4.5, 0.0), "on the table");

        // Its side is a wall.
        let mut view = looking(HALL, Vec3::new(0.0, 3.5, 9.0), Vec3::new(0.0, 3.5, 0.0));
        view.create_3d(None, None, None, None);
        assert_eq!(stands(&view), Vec3::new(0.0, 3.0, 1.5), "before the table");
    }

    #[test]
    fn the_camera_decides_where_there_is_nothing() {
        let sky = Vec3::new(0.0, 60.0, 10.0);
        let mut view = looking("scene 3d\n", Vec3::new(0.0, 40.0, 30.0), sky);
        let ahead = (sky - Vec3::new(0.0, 40.0, 30.0)).normalize() * 10.0;
        view.create_3d(None, None, None, None);
        let at = stands(&view) - Vec3::new(0.0, 40.0, 30.0);
        assert!(at.distance(ahead) < 0.5, "10 m before the camera and not {at}");

        // Who stands on a floor and looks at a wall far away means neither the wall nor what is before it.
        let wall = "scene 3d\nentity Floor {\n    position: (0, -0.5, 0),\n    PrototypeBlock3D block { size: (800, 1, 800) },\n}\n\
            entity Wall {\n    position: (0, 50, -300),\n    PrototypeBlock3D block { size: (800, 100, 1) },\n}\n";
        let mut view = looking(wall, Vec3::new(0.0, 2.0, 0.0), Vec3::new(0.0, 2.5, -300.0));
        view.create_3d(None, None, None, None);
        assert!(stands(&view).distance(Vec3::new(0.0, 0.0, -10.0)) < 0.5, "{}", stands(&view));
    }

    /// From an overview the ground is further away than 100 m, and it is meant all the same.
    #[test]
    fn from_an_overview_it_stands_on_what_is_down_there() {
        let mut view = looking(HALL, Vec3::new(0.0, 130.0, 1.0), Vec3::new(0.0, 3.0, 0.0));
        view.create_3d(None, None, None, None);
        assert_eq!(stands(&view).y, 4.0, "on the table");

        let mut view = looking("scene 3d\n", Vec3::new(0.0, 170.0, 5.0), Vec3::ZERO);
        view.create_3d(None, None, None, None);
        assert_eq!(stands(&view).y, 0.0, "on the grid");

        // In the middle of the terrain, past its edge, over it at the sky, and from beside it.
        let views = [
            (Vec3::new(0.0, 120.0, 110.0), Vec3::ZERO),
            (Vec3::new(0.0, 140.0, 90.0), Vec3::new(0.0, 0.0, -120.0)),
            (Vec3::new(10.0, 60.0, 0.0), Vec3::new(10.0, 61.0, -30.0)),
            (Vec3::new(-190.0, 70.0, 0.0), Vec3::new(0.0, 60.0, 0.0)),
        ];
        for (from, to) in views {
            for entry in ["Block: Box", "Water: Lake", "OmniLight3D"] {
                let mut view = looking("scene 3d\n", Vec3::new(0.0, 10.0, 8.0), Vec3::new(0.0, 2.0, 0.0));
                assert!(view.create_blocks("Terrain: Small Terrain, 128 m"));
                let area = Area::new(IVec2::splat(-128), IVec2::splat(129));
                let mut land = Heights::new(0.5);
                land.write(area, &vec![2.0; area.count()]);
                raise(&mut view, &land);
                look(&mut view, from, to);
                view.select(None);
                if !view.create_blocks(entry) {
                    view.create_3d(None, Some(entry), None, None);
                }
                let at = stands(&view);
                assert!((2.0..=4.5).contains(&at.y) && at.x.abs() <= 64.0 && at.z.abs() <= 64.0, "{entry} at {at} seen from {from}");
            }
        }
    }

    /// Several of them, one after the other, are a row. Who looks at another place in between wants the next one there.
    #[test]
    fn a_row_of_blocks_ends_when_the_camera_moves() {
        let mut view = looking(HALL, Vec3::new(12.0, 11.0, 8.0), Vec3::new(12.0, 3.0, 0.0));
        let mut places = vec![];
        for _ in 0..3 {
            assert!(view.create_blocks("Block: Box"));
            places.push(stands(&view));
        }
        assert!(places.iter().all(|at| at.y == 3.5) && places[0] != places[1] && places[1] != places[2], "{places:?}");
        look(&mut view, places[0] + Vec3::new(0.0, 5.0, 1.0), places[0] + Vec3::Y * 0.5);
        assert!(view.create_blocks("Block: Box"));
        assert_eq!(stands(&view), places[0] + Vec3::Y, "on top of the first one");
    }

    /// Gives the terrain of the scene these heights.
    fn raise(view: &mut EngineWorkspaceView, heights: &Heights) {
        let (document, seen) = (view.document.as_ref().unwrap(), view.view3d.get_mut().as_mut().unwrap());
        seen.scene.read(document);
        let path = seen.scene.world.query::<Terrain3D>().next().unwrap().1.heights.clone();
        seen.scene.world.resources.get_or_default::<TerrainHeights3D>().sculpt(&path, heights, None);
    }

    /// With their textures, and rock comes by itself where it gets steep.
    #[test]
    fn a_new_terrain_has_grass_a_path_rock_and_forest_floor() {
        let mut view = looking("scene 3d\n", Vec3::new(0.0, 10.0, 8.0), Vec3::new(0.0, 2.0, 0.0));
        let document = view.document.as_mut().unwrap();
        let parts = crate::engine::sculpt3d::components(document, Path::new(""), "Terrain", 128.0, true);
        document.create_group("Terrain", Vec3::ZERO, parts).unwrap();
        let (document, seen) = (view.document.as_ref().unwrap(), view.view3d.get_mut().as_mut().unwrap());
        seen.scene.read(document);
        let layers: Vec<_> = seen.scene.world.query::<TerrainLayer3D>().map(|(_, layer)| layer.clone()).collect();
        let parts = [GroundPart3D::Base, GroundPart3D::Red, GroundPart3D::Green, GroundPart3D::Blue];
        assert_eq!(layers.iter().map(|layer| layer.paint).collect::<Vec<_>>(), parts, "{}", document.source);
        assert_eq!(layers.iter().map(|layer| layer.slope_min).collect::<Vec<_>>(), [0.0, 0.0, 36.0, 0.0]);
        for (layer, name) in layers.iter().zip(["grass", "earth_path", "rock_steep", "forest_floor"]) {
            let maps = [&layer.base_color_map, &layer.normal_map, &layer.orm_map, &layer.height_map].map(|map| map.as_str().to_owned());
            assert_eq!(maps, ["color", "normal", "orm", "height"].map(|map| format!("textures/grounds/{name}_{map}.jpg")));
        }
    }

    #[test]
    fn beside_a_ramp_on_the_terrain_a_block_stands_on_the_terrain() {
        let mut view = looking("scene 3d\n", Vec3::new(0.0, 10.0, 8.0), Vec3::new(0.0, 2.0, 0.0));
        assert!(view.create_blocks("Terrain: Small Terrain, 128 m"));
        let area = Area::new(IVec2::splat(-128), IVec2::splat(129));
        let mut land = Heights::new(0.5);
        land.write(area, &vec![2.0; area.count()]);
        raise(&mut view, &land);
        view.select(None);
        assert!(view.create_blocks("Block: Wedge"));
        assert_eq!(span(&mut view).0.y, 2.0);

        // The middle of its slope is half a metre above the terrain, and there is no room for a pillar on it.
        let ramp = stands(&view);
        look(&mut view, ramp + Vec3::new(0.0, 6.0, 6.0), ramp);
        view.select(None);
        assert!(view.create_blocks("Block: Pillar"));
        let (low, _) = span(&mut view);
        assert!((low.y - 2.0).abs() < 2e-3 && low.x > ramp.x, "{low} beside {ramp}");
    }

    #[test]
    fn a_river_lies_on_the_terrain_with_all_its_points() {
        let mut view = looking("scene 3d\n", Vec3::new(20.0, 60.0, 30.0), Vec3::new(20.0, 30.0, 0.0));
        assert!(view.create_blocks("Terrain: Small Terrain, 128 m"));
        // It rises to one side, and a little to the other one. A new terrain has its heights half a metre apart.
        let area = Area::new(IVec2::splat(-128), IVec2::splat(129));
        let mut hill = Heights::new(0.5);
        let heights: Vec<f32> = (0..area.count()).map(|n| 20.0 + (n % 257) as f32 * 0.125 + (n / 257) as f32 * 0.03125).collect();
        hill.write(area, &heights);
        raise(&mut view, &hill);
        let on_it = |at: Vec3| hill.height_at(Vec2::new(at.x, at.z));
        // Where the terrain is chosen, as it is right after it was added, new things stand on it as well.
        view.create_3d(view.selected(), Some("OmniLight3D"), None, None);
        let lamp = stands(&view);
        assert!((lamp.y - on_it(lamp) - 2.5).abs() < 0.01 && lamp.y > 25.0, "{lamp}");

        for river in ["Water: Brook", "River3D", "Path3D"] {
            let before = view.document.as_ref().unwrap().source.clone();
            view.select(None);
            if !view.create_blocks(river) {
                view.create_3d(None, Some(river), None, None);
            }
            let index = view.selected().unwrap();
            let document = view.document.as_mut().unwrap();
            let path = path3d::Path::of(document, index).unwrap();
            let points: Vec<_> = path.places().collect();
            assert!(points.len() > 1, "{river}");
            for at in &points {
                assert!((at.y - on_it(*at) - ABOVE_GROUND).abs() < 0.02, "{river} has a point at {at} over {}", on_it(*at));
            }
            document.undo();
            assert_eq!(document.source, before, "one step back takes all of it away");
        }
    }

    #[test]
    fn a_brook_over_a_block_that_is_shorter_lies_on_the_terrain() {
        let mut view = looking("scene 3d\n", Vec3::new(0.0, 10.0, 8.0), Vec3::new(0.0, 2.0, 0.0));
        assert!(view.create_blocks("Terrain: Small Terrain, 128 m"));
        let area = Area::new(IVec2::splat(-128), IVec2::splat(129));
        let mut land = Heights::new(0.5);
        land.write(area, &vec![2.0; area.count()]);
        raise(&mut view, &land);
        view.select(None);
        assert!(view.create_blocks("Block: Box"));
        let block = stands(&view);
        look(&mut view, block + Vec3::new(0.0, 6.0, 1.0), block);
        for path in ["Water: Brook", "River3D", "Path3D"] {
            view.select(None);
            if !view.create_blocks(path) {
                view.create_3d(None, Some(path), None, None);
            }
            let index = view.selected().unwrap();
            let points: Vec<_> = path3d::Path::of(view.document.as_ref().unwrap(), index).unwrap().places().collect();
            assert!(points.iter().all(|at| (at.y - 2.0 - ABOVE_GROUND).abs() < 0.02), "{path} goes over {points:?}");
        }
    }

    /// The origin of a block is in its middle, and so is that of a prefab made of it.
    #[test]
    fn a_prefab_stands_by_its_lower_edge() {
        let root = std::env::temp_dir().join(format!("hex-prefab-lands-{}", std::process::id()));
        std::fs::create_dir_all(root.join("prefabs")).unwrap();
        std::fs::write(root.join("project.hor"), "project {\n  name: \"Mine\",\n  namespace: Mine.Game,\n  layers: [world],\n}\n").unwrap();
        let crate_text = "prefab 3d\nentity Crate {\n    PrototypeBlock3D block { size: (2, 2, 2) },\n    entity Lid { position: (0, 1.5, 0), PrototypeBlock3D block { size: (1, 1, 1) } },\n}\n";
        std::fs::write(root.join("prefabs/crate.prefab.hor"), crate_text).unwrap();
        let path = root.join("Hall.scene.hor");
        std::fs::write(&path, HALL).unwrap();
        let mut view = EngineWorkspaceView::new();
        view.set_workspace_data(Some(root.clone()), None);
        view.load(path.clone());
        let library = view.library_3d(&root);
        *view.view3d.get_mut() = Some(Box::new(Viewport3D::new(library, &path)));
        look(&mut view, Vec3::new(12.0, 11.0, 8.0), Vec3::new(12.0, 3.0, 0.0));
        view.spawn_3d(&root.join("prefabs/crate.prefab.hor"), None, None);
        let index = view.selected().unwrap();
        let (document, seen) = (view.document.as_mut().unwrap(), view.view3d.get_mut().as_mut().unwrap());
        seen.scene.read(document);
        assert!(seen.scene.problems.is_empty(), "{:?}", seen.scene.problems);
        assert_eq!(seen.scene.world.query::<PrototypeBlock3D>().count(), 4);
        let (landed, place) = seen.landed(document).expect("it goes up");
        assert_eq!((landed, place.position), (index, Vec3::new(12.0, 4.0, 0.0)));
        // On a wall that looks along x it stands out from it.
        seen.landing = Some(Landing::of(document, index, Quat::from_rotation_arc(Vec3::Y, Vec3::X)));
        let (_, place) = seen.landed(document).unwrap();
        assert!(place.position.distance(Vec3::new(13.0, 3.0, 0.0)) < 2e-3, "{}", place.position);
        let _ = std::fs::remove_dir_all(&root);
    }
}
