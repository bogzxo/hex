//! What a scene says to whoever scatters things in it: the ground, the water, what stands in the way and how large the models are.
//! The places themselves come from [`horizon::scatter`], so the panel, an agent's tool and a game get the same ones.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use glam::{Affine3A, Vec2, Vec3};
use horizon::components3d::{Mesh3D, PrototypeBlock3D, River3D, Scatter3D, ScatterShape3D, Shores3D, Water3D};
use horizon::nature::{Line, Waters};
use horizon::scatter::{Answer, Cut, Ground, Obstacle, Placed, Shape, Spot, Thing, Why, scatter};
use horizon::scene::{EntityId, World};
use horizon::terrain::Heights;
use horizon_ui::overlay::Span;

use super::super::document::{Document, is_prefab};
use super::super::library3d::Library3D;
use super::super::sculpt3d::Lies;
use super::super::ways::ROAD;
use super::super::world3d::DocumentWorld3D;
use super::super::{path3d, pipeline};
use super::Viewport3D;
use super::ground::{LEVEL, meets, normal_of};

/// Something so wide on both sides that is this many times wider than it is high is a floor, and things lie on it.
const FLOOR: f32 = 6.0;
const FLAT: f32 = 3.0;
/// Up to so many metres above another ground the upper one counts, as a floor that lies on the terrain.
const ON_TOP: f32 = 2.5;
/// Metres to each side between which the slope of a terrain is measured.
const BESIDE: f32 = 0.4;
/// The lowest part of something, as a share of its height and in metres. The crown of a tree isn't in the way of a stone.
const FOOT: (f32, f32) = (0.2, 1.0);

/// What came of it.
pub(in crate::engine) struct Strewn {
    pub answer: Answer,
    /// The names of what can stand in the way, by the number in [`Why::InTheWay`].
    ways: Vec<String>,
    /// How high each of the models is at a scale of 1.
    pub heights: Vec<f32>,
}

impl Strewn {
    /// How many of them have a collider that the recipe gives them.
    pub fn solid(&self, recipe: &Scatter3D) -> usize {
        let is_solid = |one: &&Placed| {
            let is_model = recipe.models.get(one.thing).is_some_and(|model| !is_prefab(model));
            is_model && recipe.collides(self.heights.get(one.thing).copied().unwrap_or(0.0) * one.scale)
        };
        self.answer.placed.iter().filter(is_solid).count()
    }

    /// Why something was left out, as a person reads it.
    pub fn says(&self, why: Why) -> String {
        match why {
            Why::NoGround => "no ground".into(),
            Why::TooSteep => "too steep".into(),
            Why::InWater => "in water".into(),
            Why::Crowded => "no space left".into(),
            Why::InTheWay(which) => format!("{} in the way", self.ways.get(which).map_or("something", String::as_str)),
        }
    }

    /// Each reason with how often it came, the most frequent first.
    pub fn reasons(&self) -> Vec<(usize, String)> {
        let mut times: Vec<(usize, String)> = Vec::new();
        for (_, why) in &self.answer.left_out {
            let says = self.says(*why);
            match times.iter_mut().find(|(_, known)| *known == says) {
                Some((many, _)) => *many += 1,
                None => times.push((1, says)),
            }
        }
        times.sort_by_key(|(many, _)| std::cmp::Reverse(*many));
        times
    }

    /// What was placed and what was left out, in one line.
    pub fn line(&self) -> String {
        let (placed, out) = (self.answer.placed.len(), self.answer.left_out.len());
        if out == 0 {
            return format!("{placed} placed.");
        }
        let reasons: Vec<String> = self.reasons().into_iter().map(|(_, says)| says).collect();
        format!("{placed} placed, {out} left out ({}).", reasons.join(", "))
    }
}

struct Floor {
    span: Span,
    triangles: Vec<[Vec3; 3]>,
}

/// The ground of a scene as it is while things are placed.
struct Grounds {
    lands: Vec<(Lies, Heights)>,
    floors: Vec<Floor>,
    waters: Waters,
}

impl Grounds {
    /// Every ground above and below a place, with the way it faces.
    fn levels(&self, at: Vec3) -> Vec<(f32, Vec3)> {
        let mut levels: Vec<(f32, Vec3)> = Vec::new();
        for (land, heights) in &self.lands {
            let height = |by: Vec3| land.over(heights, at + by).map(|at| at.y);
            let Some(middle) = height(Vec3::ZERO) else { continue };
            let along = |way: Vec3| (height(way * BESIDE).unwrap_or(middle) - height(-way * BESIDE).unwrap_or(middle)) / (2.0 * BESIDE);
            levels.push((middle, Vec3::new(-along(Vec3::X), 1.0, -along(Vec3::Z)).normalize_or(Vec3::Y)));
        }
        for Floor { span: (low, high), triangles } in &self.floors {
            if at.x < low.x || at.x > high.x || at.z < low.z || at.z > high.z {
                continue;
            }
            let from = at.with_y(high.y + 1.0);
            let met = triangles.iter().filter_map(|triangle| Some((from.y - meets(from, Vec3::NEG_Y, triangle)?, normal_of(triangle))));
            let top = met.filter(|(_, normal)| normal.y.abs() >= LEVEL).max_by(|a, b| a.0.total_cmp(&b.0));
            levels.extend(top.map(|(height, normal)| (height, if normal.y < 0.0 { -normal } else { normal })));
        }
        levels
    }
}

impl Ground for Grounds {
    fn at(&self, at: Vec3) -> Option<Spot> {
        let levels = self.levels(at);
        let nearest = levels.iter().map(|(height, _)| *height).min_by(|a, b| (a - at.y).abs().total_cmp(&(b - at.y).abs()))?;
        let upper = levels.into_iter().filter(|(height, _)| *height <= nearest + ON_TOP).max_by(|a, b| a.0.total_cmp(&b.0));
        let (height, normal) = upper?;
        let water = self.waters.surface(at.with_y(height)).map_or(0.0, |level| (level - height).max(0.0));
        Some(Spot { height, normal, water })
    }
}

/// All points of a block or a model in the world. `None` while the model isn't there.
fn points_of(library: &Library3D, world: &World, id: EntityId) -> Option<Vec<Vec3>> {
    let place = Affine3A::from(world.world_matrix(id)?);
    if let Some(block) = world.get::<PrototypeBlock3D>(id) {
        return Some(block.spec().mesh().positions.into_iter().map(|at| place.transform_point3(Vec3::from(at))).collect());
    }
    let mesh = library.models.borrow().mesh(world.get::<Mesh3D>(id)?.asset.as_str())?;
    Some(mesh.positions.iter().map(|at| place.transform_point3(Vec3::from(*at))).collect())
}

/// The world of one of the things alone, a model or a prefab, with its origin at 0.
fn alone(library: &Library3D, document: &Document, model: &str) -> Result<DocumentWorld3D, String> {
    let thing = Document::thing_text("Thing", model, &[], false);
    let one = Document::parse(document.path.clone(), format!("scene 3d\n\n{thing}\n")).map_err(|why| format!("Can't read {model}: {why}"))?;
    let mut world = DocumentWorld3D::new(&library.root);
    world.read(&one);
    Ok(world)
}

/// The models and prefabs of recipes, as whoever places them sees them. They are read once.
#[derive(Default)]
pub(in crate::engine) struct Things(HashMap<String, Read>);

enum Read {
    /// The models that it waits for.
    Waits(Box<DocumentWorld3D>, Vec<String>),
    There(Option<Thing>, Vec<String>),
}

impl Things {
    /// The models that aren't there yet and are needed for a recipe.
    pub fn ask(&mut self, library: &Library3D, document: &Document, recipe: &Scatter3D) -> Result<Vec<String>, String> {
        for model in &recipe.models {
            if !self.0.contains_key(model) {
                let world = alone(library, document, model)?;
                let assets: HashSet<String> = world.world.query::<Mesh3D>().map(|(_, mesh)| mesh.asset.as_str().to_owned()).filter(|asset| !asset.is_empty()).collect();
                self.0.insert(model.clone(), Read::Waits(Box::new(world), assets.into_iter().collect()));
            }
        }
        for read in self.0.values_mut() {
            let Read::Waits(world, assets) = read else { continue };
            if let Some(why) = assets.iter().find_map(|asset| library.models.borrow().fault(asset)) {
                return Err(why);
            }
            if assets.iter().any(|asset| library.models.borrow().mesh(asset).is_none()) {
                continue;
            }
            let world = &world.world;
            let ids = world.query::<Mesh3D>().map(|(id, _)| id).chain(world.query::<PrototypeBlock3D>().map(|(id, _)| id));
            let points: Vec<Vec3> = ids.filter_map(|id| points_of(library, world, id)).flatten().collect();
            *read = Read::There(Thing::of(&points, 1.0), std::mem::take(assets));
        }
        let waits = self.0.values().filter_map(|read| if let Read::Waits(_, assets) = read { Some(assets) } else { None });
        Ok(waits.flatten().cloned().collect())
    }

    /// The models that all of them are made of.
    pub fn assets(&self) -> Vec<String> {
        self.0.values().flat_map(|read| match read {
            Read::Waits(_, assets) | Read::There(_, assets) => assets.clone(),
        }).collect()
    }

    /// With the weights of a recipe. `Err` names what isn't there.
    fn of(&self, recipe: &Scatter3D) -> Result<Vec<Thing>, String> {
        let one = |(number, model): (usize, &String)| match self.0.get(model) {
            Some(Read::There(Some(thing), _)) => Ok(Thing { weight: recipe.weight(number), ..thing.clone() }),
            Some(Read::There(None, _)) => Err(format!("Can't scatter {model}, it has no mesh")),
            _ => Err(format!("{model} is still loading")),
        };
        recipe.models.iter().enumerate().map(one).collect()
    }
}

fn strip(line: &Line) -> Obstacle {
    Obstacle::Strip(line.cuts().iter().map(|cut| Vec3::new(cut.at.x, cut.at.z, cut.half)).collect())
}

/// The box of the lowest part of something.
fn foot(points: &[Vec3]) -> Option<(Span, f32)> {
    let around = |points: &mut dyn Iterator<Item = Vec3>| points.map(|at| (at, at)).reduce(|a: Span, b| (a.0.min(b.0), a.1.max(b.1)));
    let (low, high) = around(&mut points.iter().copied())?;
    let to = low.y + ((high.y - low.y) * FOOT.0).max(FOOT.1);
    Some((around(&mut points.iter().copied().filter(|at| at.y <= to))?, high.y))
}

/// What is there before anything is placed, for a part of the scene.
pub(in crate::engine) struct Surroundings {
    /// Along x and z.
    span: (Vec2, Vec2),
    grounds: Grounds,
    obstacles: Vec<Obstacle>,
    /// The names of the obstacles.
    ways: Vec<String>,
}

/// Metres around a shape in which something can be in the way, and how much more is read at once, so that the shape can grow a little.
const NEAR: f32 = 6.0;
const MORE: f32 = 25.0;

impl Surroundings {
    pub fn covers(&self, shape: &Shape) -> bool {
        shape.bounds().is_none_or(|(low, high)| (low - NEAR).cmpge(self.span.0).all() && (high + NEAR).cmple(self.span.1).all())
    }

    /// The lines around a shape as they lie on the ground.
    pub fn outline(&self, shape: &Shape) -> Vec<Vec<Vec3>> {
        const ABOVE: f32 = 0.05;
        let mut lines = shape.outline();
        for at in lines.iter_mut().flatten() {
            at.y = self.grounds.at(*at).map_or(at.y, |spot| spot.height + spot.water) + ABOVE;
        }
        lines
    }
}

impl Viewport3D {
    /// The entity that a recipe goes along or around.
    fn target(document: &Document, recipe: &Scatter3D) -> Result<usize, String> {
        let path: Vec<String> = recipe.target.split('/').map(str::to_owned).collect();
        document.at_path(&path).ok_or_else(|| if recipe.target.is_empty() { "Select a path, a river or an object".to_owned() } else { format!("Can't find {}", recipe.target) })
    }

    /// Where a recipe has its things, whose group stands at `group`.
    pub(in crate::engine) fn shape(&self, document: &Document, group: Vec3, recipe: &Scatter3D) -> Result<Shape, String> {
        let distance = recipe.distance();
        Ok(match recipe.shape {
            ScatterShape3D::Area => {
                let discs = recipe.area.iter().map(|disc| Vec3::new(disc.x + group.x, disc.y + group.z, disc.z)).collect();
                Shape::Area { discs, height: group.y }
            }
            ScatterShape3D::Along => {
                let target = Self::target(document, recipe)?;
                let line = path3d::Path::of(document, target).and_then(|path| path.line());
                let line = line.ok_or_else(|| format!("Can't scatter along {}, it has no Path3D", recipe.target))?;
                let cuts = line.cuts().iter().map(|cut| Cut { at: cut.at, along: cut.along, half: cut.half, gone: cut.gone }).collect();
                Shape::Along { cuts, side: recipe.side.into(), from_edge: recipe.from_edge, distance }
            }
            ScatterShape3D::Around if recipe.target.is_empty() => Shape::Around { center: group, distance },
            ScatterShape3D::Around => {
                let target = Self::target(document, recipe)?;
                if recipe.from_edge
                    && let Some(lines) = self.shore_of(target)
                {
                    return Ok(Shape::Shore { lines, distance });
                }
                let at = Vec3::from(document.world3(target).translation);
                let boxes = self.scene.family(target).into_iter().filter_map(|id| self.box_of(id));
                let around = boxes.reduce(|a, b| (a.0.min(b.0), a.1.max(b.1))).unwrap_or((at, at));
                let edge = if recipe.from_edge { ((around.1 - around.0) * 0.5).with_y(0.0).max_element() } else { 0.0 };
                Shape::Around { center: ((around.0 + around.1) * 0.5).with_y(around.0.y), distance: distance.map(|metres| metres + edge) }
            }
        })
    }

    /// The edge of a lake where its water meets the ground. `None` for anything else.
    pub(in crate::engine) fn shore_of(&self, index: usize) -> Option<Vec<Vec<Cut>>> {
        let world = &self.scene.world;
        let lakes: HashSet<EntityId> = self.scene.family(index).into_iter().filter(|id| world.get::<Water3D>(*id).is_some()).collect();
        if lakes.is_empty() {
            return None;
        }
        let shores = Shores3D::of(world);
        let lines: Vec<_> = shores.waters().iter().filter(|shore| lakes.contains(&shore.entity)).flat_map(|shore| shore.cuts()).collect();
        (!lines.is_empty()).then_some(lines)
    }

    /// What is there around a shape. What is in `without` isn't, as the things that a recipe has placed before.
    pub(in crate::engine) fn surroundings(&self, document: &Document, shape: &Shape, without: &HashSet<EntityId>) -> Surroundings {
        let span = shape.bounds().map_or((Vec2::ZERO, Vec2::ZERO), |(low, high)| (low - MORE, high + MORE));
        let is_near = |id: EntityId| {
            self.box_of(id).is_none_or(|(low, high)| low.x <= span.1.x && low.z <= span.1.y && high.x >= span.0.x && high.z >= span.0.y)
        };
        let (world, library) = (&self.scene.world, Rc::clone(&self.library));
        let mut grounds = Grounds { lands: vec![], floors: vec![], waters: Waters::default() };
        for land in self.lands() {
            grounds.lands.extend(land.heights(world).map(|heights| (land, heights)));
        }
        let waters = world.query::<Water3D>().map(|(id, _)| id).chain(world.query::<River3D>().map(|(id, _)| id));
        let mut waters: Vec<_> = waters.filter(|id| world.hierarchy_enabled(*id)).collect();
        waters.sort_unstable();
        waters.dedup();
        grounds.waters.settle(world, &waters, None);
        let (mut obstacles, mut ways) = (Vec::new(), Vec::new());
        let name = |index: usize| pipeline::path(document, index).join("/");
        for id in self.solids().into_iter().filter(|id| !without.contains(id) && is_near(*id)) {
            let Some(points) = points_of(&library, world, id) else { continue };
            let Some(((low, high), top)) = foot(&points) else { continue };
            let size = high - low;
            if size.x.min(size.z) >= FLOOR && size.x.min(size.z) > (top - low.y) * FLAT && self.carries(id) {
                grounds.floors.push(Floor { span: (low, high.with_y(top)), triangles: self.triangles(id, Vec3::ZERO) });
                continue;
            }
            let middle = (low + high) * 0.5;
            obstacles.push(Obstacle::Block { at: Vec2::new(middle.x, middle.z), along: Vec2::X, half: Vec2::new(size.x, size.z) * 0.5, heights: [low.y, top] });
            ways.push(self.scene.index_of(id).map_or_else(String::new, name));
        }
        Surroundings { span, grounds, obstacles, ways }
    }

    /// Finds the places of a recipe.
    pub(in crate::engine) fn strew(&self, document: &Document, shape: &Shape, recipe: &Scatter3D, things: &Things, around: &Surroundings) -> Result<Strewn, String> {
        if recipe.models.is_empty() {
            return Err("Add a model or prefab".into());
        }
        let things = things.of(recipe)?;
        let (mut obstacles, mut ways) = (around.obstacles.clone(), around.ways.clone());
        for avoided in &recipe.avoid {
            let path: Vec<String> = avoided.split('/').map(str::to_owned).collect();
            let index = document.at_path(&path).ok_or_else(|| format!("Can't find {avoided}"))?;
            if let Some(line) = path3d::Path::of(document, index).and_then(|path| path.line()) {
                obstacles.push(strip(&line));
            } else if let Some((low, high)) = self.zone_of(document, index) {
                let (middle, half) = ((low + high) * 0.5, (high - low) * 0.5);
                obstacles.push(Obstacle::Block { at: Vec2::new(middle.x, middle.z), along: Vec2::X, half: Vec2::new(half.x, half.z), heights: [low.y, high.y] });
            } else {
                continue;
            }
            ways.push(avoided.clone());
        }
        // A road is kept free without being named, unless somebody wants the things on it.
        let is_on = |path: &str| recipe.target == path && recipe.min_distance < 0.0;
        for index in (0..document.entities.len()).filter(|index| document.entities[*index].component(ROAD).is_some()) {
            let path = pipeline::path(document, index).join("/");
            if let Some(line) = path3d::Path::of(document, index).and_then(|path| path.line()).filter(|_| !is_on(&path)) {
                obstacles.push(strip(&line));
                ways.push(path);
            }
        }
        let heights = things.iter().map(|thing| thing.height).collect();
        Ok(Strewn { answer: scatter(shape, &things, &recipe.recipe(), &obstacles, &around.grounds), ways, heights })
    }

    /// The box of an entity that others keep clear of. A marker has a metre around it.
    fn zone_of(&self, document: &Document, index: usize) -> Option<Span> {
        let boxes = self.scene.family(index).into_iter().filter_map(|id| self.box_of(id));
        let at = Vec3::from(document.world3(index).translation);
        Some(boxes.reduce(|a, b| (a.0.min(b.0), a.1.max(b.1))).unwrap_or((at - Vec3::ONE, at + Vec3::new(1.0, 2.0, 1.0))))
    }
}
