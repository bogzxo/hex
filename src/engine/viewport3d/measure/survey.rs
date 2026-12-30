//! What a scene has as a whole: its land, its waters, the ways through it, and what stands where. Entities of prefabs and of areas count,
//! whether their cell is loaded or not.

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use glam::Vec2;
use horizon::components3d::{Area3D, Path3D, PlantField3D, PlantKind3D, PlantPaint, Shores3D, Survey3D};
use horizon::scene::World;

use super::*;

/// The most places along each side of the land at which it is read for all of it.
const PLACES: f32 = 512.0;
/// The finest step between them, in metres.
const FINE: f32 = 0.5;

/// Something solid, with all that belongs to it.
#[derive(Clone, Debug)]
pub(in crate::engine) struct Thing {
    /// Its path in the scene, `Village/Hut`.
    pub name: String,
    /// The path of what holds it, empty at the root of the scene.
    pub within: String,
    /// The prefab, model or shape that it is.
    pub what: String,
    pub span: Span,
    /// Of its models as their files have them.
    pub triangles: u64,
    /// The solid entities that it is made of.
    pub parts: Vec<EntityId>,
    /// The authored pivot and scale of a still-unedited scatter placement.
    pub scatter_pivot: Option<(Vec3, f32)>,
}

impl Thing {
    /// What it is one of: its name without a number at its end, and the prefab, model or shape. Things that somebody has given
    /// different names aren't alike, even if all of them are boxes.
    pub fn kind(&self) -> String {
        let name = self.name.rsplit('/').next().unwrap_or(&self.name);
        let stem = name.trim_end_matches(|letter: char| letter.is_ascii_digit() || " _-.()".contains(letter));
        let says_the_same = stem.is_empty() || self.what.get(..stem.len()).is_some_and(|begins| begins.eq_ignore_ascii_case(stem));
        match (says_the_same, self.what.is_empty()) {
            (true, false) => self.what.clone(),
            (_, true) => if stem.is_empty() { name } else { stem }.to_owned(),
            (false, false) => format!("{stem}, {}", self.what),
        }
    }

    /// Square metres of its box from above.
    pub fn ground(&self) -> f32 {
        let size = self.span.1 - self.span.0;
        size.x * size.z
    }
}

/// Something with a line through the scene: a river, a road, models, a tube, or a bare path.
#[derive(Clone, Debug)]
pub(in crate::engine) struct Way {
    pub name: String,
    pub kinds: Vec<String>,
    /// Its middle, in places that aren't far from each other.
    pub line: Vec<Vec3>,
    pub width: [f32; 2],
    pub length: f32,
}

/// Still or flowing water.
#[derive(Clone, Debug)]
pub(in crate::engine) struct Water {
    pub name: String,
    pub is_river: bool,
    /// The box around its edge.
    pub span: Span,
    /// The deepest place that was read.
    pub depth: f32,
    /// Square metres.
    pub area: f32,
}

/// Grass and the plants among it.
#[derive(Clone, Debug)]
pub(in crate::engine) struct Field {
    pub name: String,
    pub at: Vec3,
    pub size: Vec3,
    pub blades: Growth,
    pub kinds: Vec<(String, Growth)>,
}

/// How much of a kind of plant there is in a field.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::engine) struct Growth {
    /// From 0 to 1 where nobody has painted.
    pub usual: f32,
    /// Square metres on which somebody has painted some of it.
    pub painted: f32,
}

/// An entity that has a component of some kind.
#[derive(Clone, Debug)]
pub(in crate::engine) struct Placed {
    pub name: String,
    pub at: Vec3,
    pub kinds: Vec<String>,
    pub tags: Vec<String>,
}

/// The land, read at places in rows, with the water over each.
pub(in crate::engine) struct Land {
    pub survey: Survey3D,
    /// Metres of water over each place, 0 where it is dry.
    pub water: Vec<f32>,
}

impl Land {
    /// The part that is under water, from 0 to 1.
    pub fn wet(&self) -> f32 {
        self.water.iter().filter(|depth| **depth > 0.0).count() as f32 / self.survey.spots().iter().flatten().count().max(1) as f32
    }
}

impl Measurer {
    pub(in crate::engine) fn world(&self) -> &World {
        &self.view.scene.world
    }

    /// The box around all of its land and everything solid in it.
    pub fn reaches(&self) -> Option<Span> {
        let world = self.world();
        let lands = self.lands.iter().filter_map(|(_, land)| {
            let ((low, high), (least, most)) = (land.reaches(), land.range(world)?);
            Some((low + Vec3::Y * least, high + Vec3::Y * most))
        });
        join(lands.chain(self.solids.iter().map(|solid| solid.span)))
    }

    /// The names from the root of the scene down to an entity.
    pub fn path_of(&self, id: EntityId) -> String {
        let world = self.world();
        let above = std::iter::successors(Some(id), |id| world.parent_of(*id).flatten());
        let mut names: Vec<&str> = above.filter_map(|id| Some(world.entity(id)?.name.as_str())).collect();
        names.reverse();
        names.join("/")
    }

    /// What an entity belongs to for somebody who looks at the scene: the copy of a prefab as a whole, an entity of the document, or
    /// one of an area.
    fn whole_of(&self, id: EntityId) -> EntityId {
        let world = self.world();
        let mut chain: Vec<EntityId> = std::iter::successors(Some(id), |id| world.parent_of(*id).flatten()).collect();
        chain.reverse();
        let own = chain.iter().rposition(|id| self.view.scene.is_of_the_document(*id)).unwrap_or(0);
        if world.get::<Area3D>(chain[own]).is_none() {
            return chain[own];
        }
        // In an area the first one that is something itself, and not only a folder.
        let is_something = |id: &&EntityId| world.entity(**id).is_some_and(|entity| entity.component_infos().next().is_some());
        chain[own + 1..].iter().find(is_something).copied().unwrap_or(id)
    }

    /// Everything solid, each with the box around all of it.
    pub fn things(&self, document: &Document) -> Vec<Thing> {
        let world = self.world();
        let models = self.view.library.models.borrow();
        let scene = &self.view.scene;
        let scattered: HashSet<_> = world.query::<Scatter3D>().filter_map(|(id, recipe)| {
            Some(document.placed_by(scene.index_of(id)?, recipe))
        }).flatten().filter_map(|index| scene.id_of(index)).collect();
        let mut things: BTreeMap<EntityId, Thing> = BTreeMap::new();
        for solid in &self.solids {
            let whole = self.whole_of(solid.id);
            let mesh = world.get::<Mesh3D>(solid.id).map(|mesh| mesh.asset.as_str());
            let triangles = mesh.and_then(|mesh| models.triangles(mesh)).unwrap_or(0);
            if let Some(thing) = things.get_mut(&whole) {
                thing.span = (thing.span.0.min(solid.span.0), thing.span.1.max(solid.span.1));
                thing.triangles += triangles;
                thing.parts.push(solid.id);
                continue;
            }
            let base = self.view.scene.index_of(whole).filter(|index| self.view.scene.id_of(*index) == Some(whole)).and_then(|index| document.entities[index].base.as_deref());
            let what = match (base, mesh, world.get::<PrototypeBlock3D>(solid.id)) {
                (Some(prefab), ..) => prefab.trim_matches('"').to_owned(),
                (None, Some(model), _) => model.rsplit('/').next().unwrap_or(model).to_owned(),
                (None, None, Some(block)) => shape_name(block),
                (None, None, None) => String::new(),
            };
            let name = self.path_of(whole);
            let within = name.rsplit_once('/').map_or(String::new(), |(within, _)| within.to_owned());
            let scatter_pivot = scattered.contains(&whole).then(|| world.world_matrix(whole)).flatten().map(|place| {
                let (scale, _, pivot) = place.to_scale_rotation_translation();
                (pivot, scale.abs().element_product().cbrt())
            });
            things.insert(whole, Thing { name, within, what, span: solid.span, triangles, parts: vec![solid.id], scatter_pivot });
        }
        things.into_values().collect()
    }

    /// The land between two corners or all of it, at most so many places on each side.
    pub fn land(&self, corners: Option<[Vec2; 2]>, shores: &Shores3D) -> Option<Land> {
        let wide = match corners {
            Some([low, high]) => (high - low).abs().max_element(),
            None => self.reaches().map_or(0.0, |(low, high)| (high - low).with_y(0.0).max_element()),
        };
        let survey = Survey3D::of(self.world(), corners, (wide / PLACES).max(FINE))?;
        let spots = survey.spots().iter().enumerate();
        let has_water = !shores.waters().is_empty();
        let water = spots.map(|(number, spot)| {
            let spot = spot.as_ref().filter(|_| has_water)?;
            let at = survey.place_of(number);
            let water = shores.at(Vec3::new(at.x, spot.height, at.y))?;
            Some(water.surface - water.bed.min(spot.height))
        });
        let water = water.map(|depth| depth.unwrap_or(0.0).max(0.0)).collect();
        Some(Land { survey, water })
    }

    pub fn shores(&self) -> Shores3D {
        Shores3D::of(self.world())
    }

    pub fn waters(&self, shores: &Shores3D) -> Vec<Water> {
        let own = |shore: &horizon::components3d::Shore3D| {
            let edge = shore.lines.iter().flatten();
            let span = join(edge.map(|at| (*at, *at)))?;
            let size = (span.1 - span.0).with_y(0.0);
            let step = (size.max_element() / 100.0).max(0.25);
            let [wide, deep] = [size.x, size.z].map(|side| (side / step).ceil().max(1.0) as u32);
            let (mut wet, mut depth) = (0_u32, 0.0_f32);
            for number in 0..wide * deep {
                let own = Vec3::new((number % wide) as f32 + 0.5, 0.0, (number / wide) as f32 + 0.5) * step;
                if let Some(water) = shores.at(span.0 + own).filter(|water| water.entity == shore.entity) {
                    (wet, depth) = (wet + 1, depth.max(water.surface - water.bed));
                }
            }
            Some(Water { name: self.path_of(shore.entity), is_river: shore.is_river, span, depth, area: wet as f32 * step * step })
        };
        shores.waters().iter().filter_map(own).collect()
    }

    /// Every line through the scene, with the kinds of components beside it.
    pub fn ways(&self) -> Vec<Way> {
        let world = self.world();
        let mut ways = Vec::new();
        self.view.scene.each(&mut |seen| {
            if !world.hierarchy_enabled(seen.id) || !seen.kinds().any(|kind| kind == "Path3D")
                || world.get::<horizon::components3d::FloorPlan3D>(seen.id).is_some() {
                return;
            }
            let Some(line) = Path3D::line(world, seen.id) else { return };
            let widths = line.cuts().iter().map(|cut| cut.half * 2.0);
            let width = widths.fold([f32::MAX, 0.0], |[least, most]: [f32; 2], width| [least.min(width), most.max(width)]);
            ways.push(Way {
                name: self.path_of(seen.id),
                kinds: seen.kinds().map(|kind| kind.rsplit('.').next().unwrap_or(kind).to_owned()).collect(),
                line: line.cuts().iter().map(|cut| cut.at).collect(),
                width,
                length: line.length(),
            });
        });
        ways
    }

    pub fn path_issues(&self, in_area: impl Fn(Vec3) -> bool) -> Vec<String> {
        let world = self.world();
        let mut issues = Vec::new();
        let cooks = self.view.library.cooks().lock().ok();
        self.view.scene.each(&mut |seen| {
            if !world.hierarchy_enabled(seen.id) {
                return;
            }
            let line = Path3D::line(world, seen.id);
            let is_near = line.as_ref().map_or_else(
                || world.world_matrix(seen.id).is_some_and(|place| in_area(place.translation.into())),
                |line| line.places().iter().copied().any(&in_area),
            );
            if !is_near {
                return;
            }
            let name = self.path_of(seen.id);
            issues.extend(horizon::components3d::path_issues(world, seen.id).iter().map(|why| format!("{name}: {why}")));
            if let Some(cooks) = &cooks {
                issues.extend(cooks.path_cook_issues(world, seen.id).into_iter().map(|why| format!("{name}: {why}")));
            }
            let Some(line) = line else { return };
            if horizon::components3d::tight_path_meshes(world, seen.id) {
                issues.push(format!("{name} has a curve too tight for its inside path mesh offset"));
            }
            if world.get::<horizon::components3d::Road3D>(seen.id).is_none() {
                return;
            }
            let road_half = line.cuts().iter().map(|cut| cut.half).fold(f32::INFINITY, f32::min);
            let mut below = false;
            for (id, terrain) in world.query::<Terrain3D>() {
                let Some(place) = world.world_matrix(id).filter(|_| world.hierarchy_enabled(id)) else { continue };
                let frame = terrain.frame(&place);
                let half = terrain.size.abs() * 0.5;
                if !line.cuts().iter().any(|cut| frame.place(cut.at).abs().cmple(half).all()) {
                    continue;
                }
                below = true;
                let scale = place.matrix3.x_axis.length().max(place.matrix3.z_axis.length());
                let cell = terrain.cell * scale;
                if cell > road_half {
                    issues.push(format!("{name} is narrower than two {:.2} m terrain cells on {}", cell, self.path_of(id)));
                }
            }
            if !below {
                issues.push(format!("{name} has no terrain below it"));
            }
        });
        issues
    }

    pub fn fields(&self) -> Vec<Field> {
        let world = self.world();
        let growth = |usual: f32, painted: &str| {
            /// Square metres of one place that is painted.
            const PLACE: f32 = 0.25;
            let paint = if painted.is_empty() { None } else { PlantPaint::read(painted) };
            Growth { usual, painted: paint.map_or(0.0, |paint| paint.touched() as f32 * PLACE) }
        };
        let fields = world.query::<PlantField3D>().filter(|(id, _)| world.hierarchy_enabled(*id));
        let field = |(id, field): (EntityId, &PlantField3D)| {
            let kinds = world.entity(id).into_iter().flat_map(|entity| entity.enabled_components::<PlantKind3D>());
            let kinds = kinds.map(|kind| {
                let asset = kind.asset.as_str();
                (asset.rsplit('/').next().unwrap_or(asset).to_owned(), growth(kind.density * kind.weight, &kind.painted))
            });
            Field {
                name: self.path_of(id),
                at: world.world_matrix(id).map_or(Vec3::ZERO, |place| place.translation),
                size: field.size,
                blades: growth(if field.blades > 0.0 { field.density } else { 0.0 }, &field.painted),
                kinds: kinds.collect(),
            }
        };
        fields.map(field).collect()
    }

    /// Every entity that is on, with what it has and where it is.
    pub fn placed(&self) -> Vec<Placed> {
        let world = self.world();
        let mut all = Vec::new();
        self.view.scene.each(&mut |seen| {
            if !world.hierarchy_enabled(seen.id) {
                return;
            }
            let kinds = seen.kinds().map(|kind| kind.rsplit('.').next().unwrap_or(kind).to_owned());
            let at = world.world_matrix(seen.id).map_or(Vec3::ZERO, |place| place.translation);
            all.push(Placed { name: self.path_of(seen.id), at, kinds: kinds.collect(), tags: seen.tags().to_vec() });
        });
        all
    }

    /// What the document says, with its prefabs and areas filled in.
    pub fn spec(&self) -> Option<Arc<horizon::assets2d::SceneSpec>> {
        self.view.scene.spec.clone()
    }

    /// Each component of a kind that is on, with the path of its entity.
    pub fn all<T: horizon::scene::Component>(&self) -> impl Iterator<Item = (EntityId, &T)> {
        let world = self.world();
        // The light to work in isn't a part of the scene.
        world.query::<T>().filter(|(id, _)| world.hierarchy_enabled(*id) && self.view.scene.index_of(*id).is_some())
    }

    pub fn place_of(&self, id: EntityId) -> Affine3A {
        self.world().world_matrix(id).map_or(Affine3A::IDENTITY, Affine3A::from)
    }

    /// The first component of a kind on an entity.
    pub fn of<T: horizon::scene::Component>(&self, id: EntityId) -> Option<&T> {
        self.world().get(id)
    }
}

/// `hollow_room`, as a scene has it.
fn shape_name(block: &PrototypeBlock3D) -> String {
    let mut name = String::new();
    for letter in format!("{:?}", block.shape).chars() {
        if letter.is_uppercase() && !name.is_empty() {
            name.push('_');
        }
        name.extend(letter.to_lowercase());
    }
    name
}

#[cfg(test)]
mod path_tests {
    use super::*;

    #[test]
    fn the_world_check_reports_a_noncolliding_model_that_cannot_be_bent() {
        let root = tempfile::tempdir().unwrap();
        let document = Document::parse(root.path().join("Road.scene.hor"), r#"scene 3d
entity Road {
    Path3D path {},
    PathMesh3D kerb { fit: bend, model: "missing.obj", collision: false },
}
"#.into()).unwrap();
        let survey = Measurer::new(Library3D::new(root.path()), &document, &|| true);
        assert!(survey.prepare_path_diagnostics(&|| true));
        let issues = survey.path_issues(|_| true).join("\n");
        assert!(issues.contains("missing.obj") && issues.contains("Try Repeat for this model"), "{issues}");
    }

    #[test]
    fn the_world_check_lists_path_geometry_and_terrain_issues() {
        let root = tempfile::tempdir().unwrap();
        let document = Document::parse(root.path().join("Roads.scene.hor"), r#"scene 3d
entity Land { Terrain3D terrain { size: (30, 30), cell: 4 } }
entity Main {
    Path3D path { points: [(-10, 0, 0), (10, 0, 0)] },
    Road3D road { surface: "road.material.hor" },
}
entity Crossing {
    Path3D path { points: [(-10, 0, -1), (10, 0, 1)] },
    Road3D road { surface: "road.material.hor" },
}
entity Away {
    position: (50, 0, 0),
    Path3D path {},
    Road3D road {},
}
entity Tight {
    Path3D path { points: [(20, 0, 20), (22, 0, 20), (22, 0, 22), (20, 0, 22)], closed: true },
    PathMesh3D kerb { fit: bend, side: right, edge_distance: 7, model: "curb.obj" },
}
"#.into()).unwrap();
        let survey = Measurer::new(Library3D::new(root.path()), &document, &|| false);
        let issues = survey.path_issues(|_| true).join("\n");
        for message in [
            "Main: A crossing angle below 20 degrees",
            "Main is narrower than two 4.00 m terrain cells",
            "Away has no terrain below it",
            "Tight has a curve too tight for its inside path mesh offset",
        ] {
            assert!(issues.contains(message), "Missing {message:?} in {issues}");
        }
    }
}
