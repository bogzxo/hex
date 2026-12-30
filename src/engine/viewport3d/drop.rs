//! Lets what is chosen fall. It comes to rest on what is below it and on each other, and stays there.

use glam::{Affine3A, Quat, Vec3};
use horizon::core::diagnostics::SlowRender;
use horizon::physics3d::{Ground3D, Settling};
use horizon::scene::{EntityId, Transform3D};
use horizon_ui::overlay::Span;

use super::super::EngineWorkspaceView;
use super::super::document::{Document, Place3};
use super::{Viewport3D, join, selection, snap3d};

/// Metres around a thing in which it can slide or roll to a rest.
const AROUND: f32 = 10.0;
/// Seconds of one step of the simulation, and the most steps for one frame of the viewport.
const STEP: f32 = 1.0 / 60.0;
const MOST_STEPS: u32 = 4;
/// Metres and degrees that a thing which already lies still may be off by.
const NEAR: f32 = 3e-3;
const TURNED: f32 = 0.2;
/// Degrees by which an angle is off a whole one because of the simulation and not because of the ground.
const WHOLE: f32 = 0.06;
/// Points of a mesh from which on only its outermost ones count.
const MANY: usize = 256;

/// One entity that falls, with what is below it in the tree.
struct Thing {
    index: usize,
    place: Place3,
    parent: Affine3A,
    world: Affine3A,
}

/// Things that are falling now.
pub(super) struct Falling {
    things: Vec<Thing>,
    settling: Settling,
    /// The text it began with. It stops when somebody changes it.
    revision: u64,
    /// Seconds that the simulation still has to go on by.
    behind: f32,
}

/// What came to rest.
pub(in crate::engine) struct Rested {
    /// The new places, only of what isn't where it was.
    pub places: Vec<(usize, Place3)>,
    /// What has nothing below it. It stays where it is.
    pub lost: Vec<usize>,
}

/// Directions that are spread evenly over a sphere.
fn directions(count: usize) -> impl Iterator<Item = Vec3> {
    let turn = std::f32::consts::PI * (3.0 - 5.0_f32.sqrt());
    (0..count).map(move |number| {
        let y = 1.0 - 2.0 * (number as f32 + 0.5) / count as f32;
        let (sin, cos) = (turn * number as f32).sin_cos();
        let round = (1.0 - y * y).sqrt();
        Vec3::new(cos * round, y, sin * round)
    })
}

/// The points that are the furthest out. A hull of a hundred corners falls like one of a million, and is cheaper.
fn outermost(points: &[Vec3]) -> Vec<Vec3> {
    if points.len() <= MANY {
        return points.to_vec();
    }
    let count = if points.len() > 200_000 { 40 } else { 120 };
    let axes = [Vec3::X, Vec3::Y, Vec3::Z].into_iter().flat_map(|axis| [axis, -axis]);
    let mut found: Vec<usize> = (axes.chain(directions(count)))
        .filter_map(|way| {
            let far = points.iter().enumerate().map(|(index, at)| (index, at.dot(way)));
            far.reduce(|best, one| if one.1 > best.1 { one } else { best }).map(|(index, _)| index)
        })
        .collect();
    found.sort_unstable();
    found.dedup();
    found.into_iter().map(|index| points[index]).collect()
}

fn overlap(a: Span, b: Span) -> bool {
    a.0.x <= b.1.x && a.1.x >= b.0.x && a.0.z <= b.1.z && a.1.z >= b.0.z
}

/// The regions that things fall in. Those that overlap become one, so that no ground is there twice.
fn regions(spans: &[Span]) -> Vec<Span> {
    let mut found: Vec<Span> = Vec::new();
    for (low, high) in spans {
        let away = Vec3::new(AROUND, 0.0, AROUND);
        let mut own = (*low - away, *high + away);
        while let Some(at) = found.iter().position(|other| overlap(own, *other)) {
            let other = found.swap_remove(at);
            own = (own.0.min(other.0), own.1.max(other.1));
        }
        found.push(own);
    }
    found
}

fn span_of(points: impl IntoIterator<Item = Vec3>) -> Option<Span> {
    join(points.into_iter().map(|at| (at, at)))
}

/// Whole degrees where only the simulation is to blame that they aren't.
fn whole(angles: Vec3) -> Vec3 {
    angles.map(|angle| {
        let near = angle.round();
        // -180 and 180 are the same, and -0 reads badly.
        if (angle - near).abs() > WHOLE { angle } else if near == -180.0 { 180.0 } else { near + 0.0 }
    })
}

impl Thing {
    /// Where it is in its parent after it was moved `by` that in the world.
    fn moved(&self, by: Affine3A) -> Place3 {
        let (_, above, _) = self.parent.to_scale_rotation_translation();
        let (_, turn, _) = by.to_scale_rotation_translation();
        let position = self.parent.inverse().transform_point3((by * self.world).translation.into());
        let rotation = Place3::angles(above.inverse() * turn * above * self.place.turn());
        Place3 { position, rotation, ..self.place }
    }
}

impl Falling {
    fn shown(&self) -> impl Iterator<Item = (usize, Transform3D)> {
        let moves = self.settling.moves();
        self.things.iter().zip(moves).map(|(thing, by)| {
            let place = thing.moved(by.unwrap_or(Affine3A::IDENTITY));
            (thing.index, Transform3D { position: place.position, rotation: place.turn(), scale: place.scale })
        })
    }

    /// Where an entity is now in the world, if it is one that falls.
    pub fn world_of(&self, index: usize) -> Option<Affine3A> {
        let at = self.things.iter().position(|thing| thing.index == index)?;
        Some(self.settling.moves()[at]? * self.things[at].world)
    }

    fn rested(&self) -> Rested {
        let mut rested = Rested { places: vec![], lost: vec![] };
        for (thing, by) in self.things.iter().zip(self.settling.moves()) {
            let Some(by) = by else {
                rested.lost.push(thing.index);
                continue;
            };
            let (_, turn, _) = by.to_scale_rotation_translation();
            let far = Vec3::from((by * thing.world).translation - thing.world.translation).length();
            if far < NEAR && turn.angle_between(Quat::IDENTITY).to_degrees() < TURNED {
                continue;
            }
            let place = thing.moved(by);
            rested.places.push((thing.index, Place3 { rotation: whole(place.rotation), ..place }));
        }
        rested
    }
}

impl Viewport3D {
    /// The points of a block or a model in the world that its convex hull is made of.
    fn hull_points(&self, id: EntityId) -> Vec<Vec3> {
        let _slow = SlowRender::scope("the model hull", "prepare drop");
        let world = &self.scene.world;
        let mesh = match self.solid_kind(id) {
            Some(super::SolidKind::Model(model)) => self.library.models.borrow().mesh(model.asset.as_str()),
            _ => None,
        };
        match (mesh, world.world_matrix(id)) {
            (Some(mesh), Some(place)) => {
                let points: Vec<_> = mesh.positions.iter().map(|at| Vec3::from(*at)).collect();
                outermost(&points).into_iter().map(|at| place.transform_point3(at)).collect()
            }
            _ => self.corners(id),
        }
    }

    /// The ground in some regions: whatever carries and isn't `without`, and the terrain.
    fn ground_in(&self, regions: &[Span], without: &std::collections::HashSet<EntityId>) -> Vec<[Vec3; 3]> {
        let _slow = SlowRender::scope("the ground", "prepare drop");
        let mut ground = Vec::new();
        for id in self.grounds().into_iter().filter(|id| !without.contains(id)) {
            let Some(own) = self.box_of(id) else { continue };
            let near: Vec<_> = regions.iter().filter(|region| overlap(own, **region) && own.0.y <= region.1.y).collect();
            if near.is_empty() {
                continue;
            }
            let touches = |triangle: &[Vec3; 3]| span_of(*triangle).is_some_and(|own| near.iter().any(|region| overlap(own, **region)));
            let mirrored = self.scene.world.world_matrix(id).is_some_and(|pose| pose.matrix3.determinant() < 0.0);
            let faces = self.triangles(id, Vec3::ZERO).into_iter().filter(touches).map(|[a, b, c]| {
                if mirrored { [a, c, b] } else { [a, b, c] }
            });
            ground.extend(faces);
        }
        let world = &self.scene.world;
        for land in self.lands() {
            let Some(heights) = land.heights(world) else { continue };
            for (low, high) in regions {
                let mut cells = Vec::new();
                land.triangles(world, *low, *high, &mut cells);
                // Things fall through the entrance of a cave.
                ground.extend(cells.into_iter().filter(|[a, b, c]| land.over(&heights, (*a + *b + *c) / 3.0).is_some()));
            }
        }
        ground
    }

    /// Everything that is chosen, ready to fall.
    fn begin_fall(&self, document: &Document, chosen: &[usize]) -> Result<Falling, String> {
        let _slow = SlowRender::scope("the selection", "prepare drop");
        let goes = selection::tops(document, chosen);
        let family = self.families(&goes);
        let solids = self.solids();
        let (mut things, mut parts, mut spans) = (vec![], vec![], vec![]);
        for index in goes {
            let node = &document.entities[index];
            let parent = node.parent.map_or(Affine3A::IDENTITY, |parent| document.world3(parent));
            if parent.matrix3.determinant().abs() < 1e-9 {
                continue;
            }
            let own = self.families(&[index]);
            let solids = || solids.iter().copied().filter(|id| own.contains(id));
            let waits = |id| match self.solid_kind(id) {
                Some(super::SolidKind::Model(model)) => self.library.models.borrow().mesh(model.asset.as_str()).is_none(),
                Some(super::SolidKind::Building { .. }) => self.building_mesh(id).is_none(),
                _ => false,
            };
            if solids().any(waits) {
                return Err(format!("The model of {} is still loading", node.name));
            }
            let corners: Vec<_> = solids().map(|id| self.hull_points(id)).filter(|corners| !corners.is_empty()).collect();
            // A lamp or a mark has nothing that could lie on something.
            let Some(span) = span_of(corners.iter().flatten().copied()) else { continue };
            things.push(Thing { index, place: node.place(&document.source), parent, world: document.world3(index) });
            parts.push(corners);
            spans.push(span);
        }
        if things.is_empty() {
            return Err("Can't drop the selection. It has no block and no model.".to_owned());
        }
        let regions = regions(&spans);
        let mut ground = self.ground_in(&regions, &family);
        // The grid is the ground of an empty scene.
        let lands = self.lands();
        let world = &self.scene.world;
        let on_the_grid = |span: &Span| {
            let (low, high) = *span;
            let probes = [(low + high) * 0.5, low, high, Vec3::new(low.x, low.y, high.z), Vec3::new(high.x, low.y, low.z)];
            span.0.y > -NEAR
                && !lands.iter().any(|land| probes.iter().any(|at| land.uncut(world, *at).is_some()))
                && snap3d::ground_under(*span, ground.iter().copied()).is_none()
        };
        let bare: Vec<Span> = spans.iter().copied().filter(on_the_grid).collect();
        for (low, high) in bare {
            let [a, b, c, d] = [(low.x, low.z), (low.x, high.z), (high.x, high.z), (high.x, low.z)].map(|(x, z)| Vec3::new(x, 0.0, z));
            ground.extend([[a, b, c], [a, c, d]]);
        }
        let settling = Settling::new(&parts, &[Ground3D::from_triangles(&ground)])?;
        Ok(Falling { things, settling, revision: document.revision(), behind: 0.0 })
    }

    /// Lets everything that is chosen fall at once and says where it lies then. `goes_on` is asked before each step.
    pub(in crate::engine) fn drop_all(&self, document: &Document, chosen: &[usize], goes_on: &dyn Fn() -> bool) -> Result<Rested, String> {
        let mut falling = self.begin_fall(document, chosen)?;
        falling.settling.run(goes_on);
        if falling.settling.is_over() { Ok(falling.rested()) } else { Err("Stopped.".to_owned()) }
    }

    pub(super) const fn is_falling(&self) -> bool {
        self.falling.is_some()
    }

    /// Everything is where it was before it fell.
    pub(in crate::engine) fn forget_fall(&mut self) {
        if self.falling.take().is_some() {
            self.scene.read_again();
        }
    }
}

impl EngineWorkspaceView {
    /// Lets everything that is chosen fall in the viewport. The places are written when it lies still.
    pub(super) fn drop_chosen(&mut self) {
        if self.running {
            self.result(Err("Stop Play before dropping the selection.".to_owned()));
            return;
        }
        let chosen = self.chosen();
        let (Some(document), Some(view)) = (&self.document, self.view3d.get_mut()) else { return };
        if view.drags() || view.is_falling() {
            return;
        }
        if !view.scene.is_up_to_date(document) {
            view.scene.read(document);
        }
        // Isolation changes the picture. The hidden floor still carries.
        let isolated = view.scene.clear_isolation();
        let falling = view.begin_fall(document, &chosen);
        if let Some(paths) = isolated {
            view.scene.isolate(document, paths);
        }
        match falling {
            Ok(falling) => view.falling = Some(falling),
            Err(why) => self.result(Err(why)),
        }
    }

    /// Goes on with what falls. Whether the viewport has to be drawn again.
    pub(super) fn follow_fall(&mut self, dt: f32) -> bool {
        let (Some(document), Some(view)) = (&mut self.document, self.view3d.get_mut()) else { return false };
        let drags = view.drags();
        let Some(falling) = &mut view.falling else { return false };
        if falling.revision != document.revision() || drags {
            view.forget_fall();
            return true;
        }
        // One that takes too long goes slower and doesn't hold up the window.
        falling.behind = (falling.behind + dt).min(STEP * MOST_STEPS as f32);
        while falling.behind >= STEP && !falling.settling.is_over() {
            falling.behind -= STEP;
            falling.settling.step();
        }
        if !falling.settling.is_over() {
            let places: Vec<_> = falling.shown().collect();
            view.scene.show_at(places);
            return true;
        }
        let rested = falling.rested();
        view.forget_fall();
        let lost: Vec<_> = rested.lost.iter().map(|index| document.entities[*index].name.clone()).collect();
        let written = if rested.places.is_empty() { Ok(()) } else { document.set_places(&rested.places, true) };
        self.result(written.and_then(|()| if lost.is_empty() { Ok(()) } else { Err(format!("No surface below {}", lost.join(", "))) }));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::script_saved_tests::Shown;
    use super::*;

    const SCENE: &str = "scene 3d

entity Floor {
    position: (0, -0.5, 0),
    PrototypeBlock3D block { size: (30, 1, 30) },
}

entity Low {
    position: (0, 2, 0),
    rotation: (20, 30, 0),
    PrototypeBlock3D block {},
}

entity High {
    position: (0, 6, 0),
    PrototypeBlock3D block {},
    entity Lamp {
        position: (0, 1, 0),
        OmniLight3D light {},
    }
}
";

    fn place(shown: &Shown, name: &str) -> Place3 {
        let document = shown.view().document.as_ref().expect("a document");
        let node = document.entities.iter().find(|node| node.name == name).expect("the entity");
        node.place(&document.source)
    }

    fn fall(shown: &mut Shown) {
        assert!(shown.view_mut().arrange_action("drop"));
        for _ in 0..1500 {
            if !shown.view_mut().follow_fall(STEP) {
                return;
            }
        }
        panic!("it still falls");
    }

    #[test]
    fn what_is_dropped_lies_on_the_floor_after_one_step_of_undo() {
        let mut shown = Shown::new(SCENE);
        shown.look();
        shown.view_mut().choose(vec![1, 2]);
        fall(&mut shown);
        let (low, high) = (place(&shown, "Low"), place(&shown, "High"));
        assert!(low.position.y < 1.0 && high.position.y < 2.0 && low.position.y > 0.4 && high.position.y > 0.4, "{low:?} {high:?}");
        assert_eq!((low.scale, place(&shown, "Lamp").position), (Vec3::ONE, Vec3::Y), "the size and the children stay");
        let rested = shown.source();
        fall(&mut shown);
        assert_eq!(shown.source(), rested, "what lies still stays as it is");
        shown.view_mut().document.as_mut().expect("a document").undo();
        assert_eq!(shown.source(), SCENE);
    }

    #[test]
    fn a_change_of_the_text_ends_the_fall_and_nothing_is_written() {
        let mut shown = Shown::new(SCENE);
        shown.look();
        shown.view_mut().choose(vec![1]);
        shown.view_mut().drop_chosen();
        for _ in 0..10 {
            assert!(shown.view_mut().follow_fall(STEP));
        }
        assert_eq!(shown.source(), SCENE, "nothing is written while it falls");
        shown.view_mut().document.as_mut().expect("a document").rename(2, "Other").expect("a new name");
        let renamed = shown.source();
        assert!(shown.view_mut().follow_fall(STEP));
        assert!(!shown.view_mut().follow_fall(STEP));
        assert_eq!(shown.source(), renamed);
    }

    #[test]
    fn a_mirrored_floor_still_carries_a_dropped_box() {
        let source = SCENE.replace("position: (0, -0.5, 0),", "position: (0, 2.5, 0),\n    scale: (-1, 1, 1),");
        let mut shown = Shown::new(&source);
        shown.look();
        shown.view_mut().choose(vec![2]);
        fall(&mut shown);
        let height = place(&shown, "High").position.y;
        assert!((height - 3.5).abs() < 0.04, "High should rest on the mirrored floor, so its centre is at 3.5 m. Got {height} m.");
    }

    #[test]
    fn play_cancels_a_fall_and_refuses_another_drop() {
        let mut shown = Shown::new(SCENE);
        shown.look();
        shown.view_mut().choose(vec![1]);
        shown.view_mut().drop_chosen();
        assert!(shown.view_mut().follow_fall(STEP));
        shown.view_mut().set_runtime(true, false);
        assert!(!shown.view_mut().follow_fall(STEP));
        shown.view_mut().drop_chosen();
        assert!(!shown.view_mut().follow_fall(STEP));
        shown.view_mut().set_runtime(false, false);
        assert_eq!(shown.source(), SCENE);
    }

    #[test]
    fn an_isolated_box_still_drops_onto_the_hidden_floor() {
        let source = SCENE.replace("position: (0, -0.5, 0),", "position: (0, 2.5, 0),");
        let mut shown = Shown::new(&source);
        shown.look();
        shown.view_mut().choose(vec![2]);
        assert!(shown.view_mut().arrange_action("isolate"));
        fall(&mut shown);
        let height = place(&shown, "High").position.y;
        assert!((height - 3.5).abs() < 0.04, "High fell to {height} m");
    }

    #[test]
    fn a_lamp_alone_cannot_fall() {
        let mut shown = Shown::new(SCENE);
        shown.look();
        shown.view_mut().choose(vec![3]);
        let view = shown.view_mut();
        let (document, view) = (view.document.as_ref().expect("a document"), view.view3d.get_mut().as_ref().expect("a viewport"));
        assert!(view.drop_all(document, &[3], &|| true).is_err());
        let rested = view.drop_all(document, &[1], &|| true).expect("it falls");
        assert!(rested.lost.is_empty() && rested.places.len() == 1);
    }

    #[test]
    fn regions_that_overlap_become_one() {
        let at = |x: f32| (Vec3::new(x, 0.0, 0.0), Vec3::new(x + 1.0, 1.0, 1.0));
        assert_eq!(regions(&[at(0.0), at(100.0), at(15.0)]).len(), 2);
        // The third one joins the first two.
        assert_eq!(regions(&[at(0.0), at(30.0), at(15.0)]).len(), 1);
    }

    #[test]
    fn the_outermost_points_span_the_same_box() {
        let points: Vec<_> = directions(5000).map(|at| at * Vec3::new(1.0, 2.0, 3.0)).collect();
        let few = outermost(&points);
        assert!(few.len() < 130);
        assert_eq!(span_of(few), span_of(points));
    }
}
