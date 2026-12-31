//! Answers about places of a 3D scene that needn't be on show: how high it is somewhere, what a ray meets, what is near.
//! Nothing is drawn for it.

mod survey;
mod touch;
mod walk;

use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime};

use glam::{Affine3A, Vec2, Vec3};
use horizon::components3d::{AssetPath, BlockCsg3D, GroundMasks3D, KNEE, Landscape3D, Mesh3D, PrototypeBlock3D, Scatter3D, ScatterCollision3D, Terrain3D, TerrainHeights3D, TerrainHole3D};
use horizon::scatter::Cut;
use horizon::scene::{EntityId, World};
use horizon::scene_view::join;
use horizon_ui::overlay::{Span, corners_of};

use super::super::breaking;
use super::super::document::{Document, stem_of};
use super::super::library3d::Library3D;
use super::super::sculpt3d::Lies;
use super::super::snap3d;
use super::Viewport3D;
use super::ground::{LEVEL, crosses, enters, meets, normal_of};
use super::scatter::{Strewn, Things};

pub(in crate::engine) use survey::{Field, Growth, Land, Placed, Thing, Water, Way};
pub(in crate::engine) use touch::{Body, held_together, near_pairs};
pub(in crate::engine) use walk::{OnFoot, Reached};

/// How long models that nobody has cooked yet are waited for. The larger trees take a minute on a PC that has other work, but only once.
const PATIENCE: Duration = Duration::from_secs(120);
/// Two floors that are nearer to each other are the same one, in metres.
const SAME: f32 = 0.02;

/// Something that can be stood on or hit.
struct Solid {
    id: EntityId,
    span: Span,
    /// Whether something can stand on it.
    carries: bool,
    triangles: OnceCell<Vec<[Vec3; 3]>>,
}

/// A place that is level enough to stand on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::engine) struct Level {
    pub height: f32,
    /// The entity of the document that it belongs to.
    pub on: Option<usize>,
}

/// What a ray meets.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::engine) struct Hit {
    pub at: Vec3,
    pub normal: Vec3,
    pub away: f32,
    pub on: Option<usize>,
}

/// No ground of a landscape is higher or lower than this, in metres. All that shapes its mountains adds up to about 1300 m.
const HIGHEST: f32 = 2000.0;
/// A ray of up to 40 km over a landscape is walked in steps of 2 m, a longer one in longer steps.
const MOST_STEPS: f32 = 20_000.0;

/// Procedural ground of a `Landscape3D`, sampled directly without waiting for biome models.
struct StreamedGround {
    id: EntityId,
    on: Option<usize>,
    half: f32,
    world: horizon::scene3d::streaming::World,
}

impl StreamedGround {
    fn contains(&self, p: Vec2) -> bool {
        p.x.abs() <= self.half && p.y.abs() <= self.half
    }

    fn height(&self, p: Vec2) -> Option<f32> {
        self.contains(p).then(|| self.world.height(p))
    }

    fn touch(&self, from: Vec3, along: Vec3, most: f32) -> Option<Hit> {
        if most <= 0.0 || along.length_squared() < 1e-10 {
            return None;
        }
        // Only the part of the ray that crosses the landscape is walked, in a number of steps that has an end.
        let reach = Vec3::new(self.half, HIGHEST, self.half);
        let (near, far) = crosses(from, along, (-reach, reach))?;
        let far = far.min(most);
        if near > far {
            return None;
        }
        let (start, length) = (from + along * near, far - near);
        let steps = (length / (length / 16.0).clamp(0.25, 2.0)).ceil().clamp(1.0, MOST_STEPS);
        let above = |way: f32| {
            let at = start + along * way;
            at.y > self.world.height(Vec2::new(at.x, at.z))
        };
        let mut was_above = above(0.0);
        for step in 1..=steps as u32 {
            let way = |step: u32| length * (step as f32 / steps);
            let is_above = above(way(step));
            if was_above && !is_above {
                let (mut lo, mut hi) = (way(step - 1), way(step));
                for _ in 0..16 {
                    let middle = 0.5 * (lo + hi);
                    if above(middle) { lo = middle } else { hi = middle }
                }
                let at = start + along * hi;
                let eps = 0.25;
                let hx = self.world.height(Vec2::new(at.x + eps, at.z)) - self.world.height(Vec2::new(at.x - eps, at.z));
                let hz = self.world.height(Vec2::new(at.x, at.z + eps)) - self.world.height(Vec2::new(at.x, at.z - eps));
                let normal = Vec3::new(-hx / (2.0 * eps), 1.0, -hz / (2.0 * eps)).normalize();
                return Some(Hit { at, normal, away: near + hi, on: self.on });
            }
            was_above = is_above;
        }
        None
    }
}

/// A scene with everything that places are measured by.
pub(in crate::engine) struct Measurer {
    view: Viewport3D,
    solids: Vec<Solid>,
    lands: Vec<(Option<usize>, Lies)>,
    landscape: Option<StreamedGround>,
    /// The files of its models with when they were written, so that it is known when one is another.
    files: Vec<(PathBuf, Option<SystemTime>)>,
    /// What isn't there and so isn't counted.
    pub missing: Vec<String>,
}

/// What came of a recipe.
pub(in crate::engine) struct Strewed {
    strewn: Strewn,
    recipe: Scatter3D,
    /// What else is below the group, changed or added by somebody.
    kept: usize,
}

impl Strewed {
    /// All of it in a few sentences: what is there, what was left out and why, and which of them have colliders.
    pub fn says(&self, name: &str) -> String {
        let (answer, recipe) = (&self.strewn.answer, &self.recipe);
        let mut many = vec![0_usize; recipe.models.len()];
        for one in &answer.placed {
            many[one.thing] += 1;
        }
        let each: Vec<String> = recipe.models.iter().zip(&many).map(|(model, many)| format!("{} {many}", stem_of(model))).collect();
        let asked = answer.placed.len() + answer.left_out.len();
        let mut said = format!("placed {} of {asked} below {name}: {}, on {} m².", answer.placed.len(), each.join(", "), answer.area.round());
        if !answer.left_out.is_empty() {
            let reasons: Vec<String> = self.strewn.reasons().into_iter().map(|(many, why)| format!("{many} {why}")).collect();
            said += &format!(" Left out {}: {}.", answer.left_out.len(), reasons.join(", "));
        }
        said += &match (recipe.collision, self.strewn.solid(recipe)) {
            (_, 0) => " None has a Collider3D.".to_owned(),
            (ScatterCollision3D::Auto, solid) => format!(" {solid} have a Collider3D, because they are higher than {KNEE} m."),
            (_, solid) => format!(" {solid} have a Collider3D."),
        };
        if self.kept > 0 {
            said += &format!(" {} others below it stayed as they were, since they were changed or added by hand.", self.kept);
        }
        said
    }
}

fn written(path: &PathBuf) -> Option<SystemTime> {
    std::fs::metadata(path).ok()?.modified().ok()
}

fn pending_terrain_heights(world: &World) -> Vec<String> {
    world.iter().filter_map(|(id, entity)| {
        let terrain = entity.enabled_components::<Terrain3D>().next()?;
        terrain.area().filter(|_| !Terrain3D::has_heights_of(world, id))?;
        Some(terrain.heights.as_str().to_owned())
    }).collect()
}

impl Measurer {
    /// Lets the chosen things fall together and puts each one where it came to rest.
    pub fn drop_all(&self, document: &mut Document, chosen: &[usize], goes_on: &dyn Fn() -> bool) -> Result<Vec<usize>, String> {
        let rested = self.view.drop_all(document, chosen, goes_on)?;
        document.set_places(&rested.places, false)?;
        Ok(rested.lost)
    }

    /// Reads a scene and waits for its models and terrains, as long as `goes_on` says so.
    pub fn new(library: Rc<Library3D>, document: &Document, goes_on: &dyn Fn() -> bool) -> Self {
        let mut view = Viewport3D::new(library, &document.path);
        view.read_now(document);
        document.masks.show(&mut view.scene.world);
        document.lands.show(&mut view.scene.world);
        let missing = view.wait_for_shapes(true, goes_on);
        let world = &view.scene.world;
        let assets: HashSet<&str> = world.query::<Mesh3D>().map(|(_, mesh)| mesh.asset.as_str()).collect();
        let files: Vec<PathBuf> = assets.into_iter().map(|asset| view.library.root.join(AssetPath::new(asset).file())).collect();
        let files = files.into_iter().map(|file| (file.clone(), written(&file))).collect();
        let lands = if world.resources.get::<TerrainHeights3D>().is_some() {
            let shown = world.query::<Terrain3D>().filter(|(id, _)| world.hierarchy_enabled(*id));
            shown.filter_map(|(id, terrain)| Some((view.scene.index_of(id), Lies::of(world, id, terrain, world.world_matrix(id)?)?))).collect()
        } else {
            vec![]
        };
        let landscape = world
            .query::<Landscape3D>()
            .find(|(id, _)| world.hierarchy_enabled(*id))
            .map(|(id, land)| StreamedGround {
                id,
                on: view.scene.index_of(id),
                half: land.cells() as f32 * 64.0,
                world: horizon::scene3d::streaming::World::new(land.cells(), land.seed),
            });
        let mut boxes = HashMap::new();
        let ids = view.solids();
        let solids = ids.into_iter().filter_map(|id| Some(Solid { id, span: view.quick_box(id, &mut boxes)?, carries: view.carries(id), triangles: OnceCell::new() })).collect();
        Self { view, solids, lands, landscape, files, missing }
    }

    /// Lets the world check report failed cooks even for sections that have no collider.
    pub fn prepare_path_diagnostics(&self, goes_on: &dyn Fn() -> bool) -> bool {
        let end = Instant::now() + PATIENCE;
        while goes_on() {
            let Ok(mut cooks) = self.view.library.cooks().lock() else { return false };
            if !cooks.prepare_path_cooks(&self.view.scene.world) {
                return true;
            }
            drop(cooks);
            if Instant::now() >= end {
                return false;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    }

    /// Whether the files of its models are still the ones that were read.
    pub fn is_fresh(&self) -> bool {
        self.files.iter().all(|(file, when)| written(file) == *when)
    }

    /// Places the things of a group anew by its recipe, writes them into the document and reads the scene with them. What was
    /// known of its places before isn't true any more then.
    pub fn strew(&mut self, document: &mut Document, group: usize, goes_on: &dyn Fn() -> bool) -> Result<Strewed, String> {
        let view = &mut self.view;
        let library = Rc::clone(&view.library);
        let recipe = view.scene.id_of(group).and_then(|id| view.scene.world.get::<Scatter3D>(id)).cloned();
        let mut recipe = recipe.ok_or("it has no Scatter3D")?;
        if recipe.models.is_empty() {
            return Err("it has no models".to_owned());
        }
        let shape = view.shape(document, Vec3::from(document.world3(group).translation), &recipe)?;
        let mut things = Things::default();
        let end = Instant::now() + PATIENCE;
        loop {
            let waits = things.ask(&library, document, &recipe)?;
            if waits.is_empty() {
                break;
            }
            if !goes_on() {
                return Err("Stopped".to_owned());
            }
            library.models.borrow_mut().need(library.scattered.get(), things.assets());
            library.models.borrow_mut().poll(&mut vec![]);
            if !library.models.borrow().is_busy() {
                // What came with this last look is there now.
                let waits = things.ask(&library, document, &recipe)?;
                if waits.is_empty() {
                    break;
                }
                return Err(format!("{} can't be read", waits.join(", ")));
            }
            if Instant::now() >= end {
                return Err(format!("{} is still being prepared, which happens once for each model. Try again in a minute", waits.join(", ")));
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let own = document.placed_by(group, &recipe);
        let kept = document.children_of(group).count() - own.len();
        let around = view.surroundings(document, &shape, &view.families(&own));
        let strewn = view.strew(document, &shape, &recipe, &things, &around)?;
        document.put_strewn(group, &mut recipe, &strewn.answer.placed, &strewn.heights)?;
        view.read_now(document);
        // The next group keeps clear of these, so the scene holds their models now.
        view.wait_for_shapes(true, goes_on);
        Ok(Strewed { strewn, recipe, kept })
    }

    /// Cuts something that breaks, simulates it and writes its files, see [`carry_out`](breaking::carry_out).
    pub fn break_up(&mut self, document: &mut Document, index: usize, order: &breaking::Order, goes_on: &dyn Fn() -> bool) -> Result<(String, Vec<PathBuf>), String> {
        self.view.read_now(document);
        let library = Rc::clone(&self.view.library);
        breaking::carry_out(&library, &mut self.view.scene, document, index, order, goes_on)
    }

    pub fn apply_cuts(&mut self, document: &mut Document, index: usize, goes_on: &dyn Fn() -> bool) -> Result<super::super::cutting::Applied, String> {
        self.view.read_now(document);
        let height = |_: &Document, x, y, z| self.cut_height(index, x, y, z);
        super::super::cutting::apply(&self.view.library.root, &self.view.scene, document, index, height, goes_on)
    }

    pub fn apply_ruin(&mut self, document: &mut Document, index: usize, kinds: &str, goes_on: &dyn Fn() -> bool) -> Result<super::super::ruining::AppliedRuin, String> {
        self.view.read_now(document);
        let height = |_: &Document, x, y, z| self.cut_height(index, x, y, z);
        super::super::ruining::apply(&self.view.library.root, &self.view.scene, document, index, kinds, height, goes_on)
    }

    pub(super) fn cut_height(&self, index: usize, x: f32, y: f32, z: f32) -> Option<f32> {
        self.levels(Vec3::new(x, y, z), Some(index)).into_iter().find(|level| level.height <= y).map(|level| level.height)
    }

    fn triangles<'a>(&'a self, solid: &'a Solid) -> &'a [[Vec3; 3]] {
        solid.triangles.get_or_init(|| self.view.triangles(solid.id, Vec3::ZERO))
    }

    /// The entity of the document that something in its world belongs to.
    pub fn index_of(&self, id: EntityId) -> Option<usize> {
        self.view.scene.index_of(id)
    }

    /// The edges of a lake, with the land to their left.
    pub fn shore(&self, index: usize) -> Option<Vec<Vec<Cut>>> {
        self.view.shore_of(index)
    }

    fn family(&self, index: usize) -> HashSet<EntityId> {
        self.view.scene.family(index).into_iter().collect()
    }

    /// Where one could stand above and below a place, the highest first.
    pub fn levels(&self, at: Vec3, without: Option<usize>) -> Vec<Level> {
        let without = without.map(|index| self.family(index)).unwrap_or_default();
        self.levels_but(at, &without)
    }

    fn levels_but(&self, at: Vec3, without: &HashSet<EntityId>) -> Vec<Level> {
        let world = &self.view.scene.world;
        let lands = self.lands.iter().filter_map(|(on, land)| Some(Level { height: land.at(world, at)?.y, on: *on }));
        let mut levels: Vec<Level> = lands.collect();
        if let Some(land) = &self.landscape
            && !without.contains(&land.id)
            && let Some(height) = land.height(Vec2::new(at.x, at.z))
        {
            levels.push(Level { height, on: land.on });
        }
        for solid in self.solids.iter().filter(|solid| solid.carries && !without.contains(&solid.id)) {
            let (low, high) = solid.span;
            if at.x < low.x || at.x > high.x || at.z < low.z || at.z > high.z {
                continue;
            }
            let from = at.with_y(high.y + 1.0);
            let on = self.view.scene.index_of(solid.id);
            let flat = self.triangles(solid).iter().filter(|triangle| normal_of(triangle).y.abs() >= LEVEL);
            levels.extend(flat.filter_map(|triangle| Some(Level { height: from.y - meets(from, Vec3::NEG_Y, triangle)?, on })));
        }
        levels.sort_by(|a, b| b.height.total_cmp(&a.height));
        levels.dedup_by(|below, above| above.on == below.on && above.height - below.height < SAME);
        levels
    }

    /// What is met first on the way from one place to another.
    pub fn ray(&self, from: Vec3, to: Vec3) -> Option<Hit> {
        let (along, most) = ((to - from).normalize_or_zero(), from.distance(to));
        let world = &self.view.scene.world;
        let lands = self.lands.iter().filter_map(|(on, land)| {
            let at = land.touch(world, (from, along), most)?;
            Some(Hit { at, normal: Vec3::Y, away: at.distance(from), on: *on })
        });
        let landscape = self.landscape.as_ref().and_then(|land| land.touch(from, along, most));
        let mut first = lands.chain(landscape).min_by(|a, b| a.away.total_cmp(&b.away));
        let mut solids: Vec<_> = self.solids.iter().filter_map(|solid| Some((enters(from, along, solid.span)?, solid))).collect();
        solids.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (begins, solid) in solids {
            let nearest = first.map_or(most, |hit| hit.away);
            if begins > nearest {
                break;
            }
            for triangle in self.triangles(solid) {
                let nearest = first.map_or(most, |hit| hit.away);
                if let Some(away) = meets(from, along, triangle).filter(|away| *away < nearest) {
                    let normal = normal_of(triangle);
                    // Seen from where the ray comes, whichever way the triangle is drawn.
                    let normal = if normal.dot(along) > 0.0 { -normal } else { normal };
                    first = Some(Hit { at: from + along * away, normal, away, on: self.view.scene.index_of(solid.id) });
                }
            }
        }
        first
    }

    /// The box of an entity with everything in it, as it stands in the world. `None` for one that has no size.
    pub fn span(&self, index: usize) -> Option<Span> {
        let world = &self.view.scene.world;
        let own = self.view.scene.id_of(index);
        // What is cut out of a block adds nothing to it, unless somebody asks for the cut itself.
        let is_cut = |id: EntityId| world.get::<PrototypeBlock3D>(id).is_some_and(|block| block.csg == BlockCsg3D::Subtract);
        let family = self.view.scene.family(index).into_iter().filter(|id| Some(*id) == own || !is_cut(*id));
        join(family.filter_map(|id| self.view.exact_box(id)))
    }

    /// How far entities are from a place, those that are within `radius`, the nearest first.
    pub fn near(&self, document: &Document, at: Vec3, radius: f32) -> Vec<(usize, f32)> {
        let mut spans: HashMap<usize, Span> = HashMap::new();
        for solid in &self.solids {
            let Some(index) = self.view.scene.index_of(solid.id) else { continue };
            let span = spans.entry(index).or_insert(solid.span);
            *span = (span.0.min(solid.span.0), span.1.max(solid.span.1));
        }
        // What only holds others together is nowhere itself.
        let things = (0..document.entities.len()).filter(|index| !document.entities[*index].components.is_empty() || document.entities[*index].base.is_some());
        let away = |index: usize| match spans.get(&index) {
            Some((low, high)) => at.clamp(*low, *high).distance(at),
            None => Vec3::from(document.world3(index).translation).distance(at),
        };
        let mut found: Vec<(usize, f32)> = things.map(|index| (index, away(index))).filter(|(_, away)| *away <= radius).collect();
        found.sort_by(|a, b| a.1.total_cmp(&b.1));
        found
    }

    /// How far each of these goes up or down so that it stands on the ground: on the terrain at its place, or on the entities that
    /// are named beside it. In a scene without a terrain there it is what lies below, or above if nothing does, since somebody gave
    /// it a height by guess. That is never one of `placed`, which came together with it: reeds don't stand on reeds.
    pub fn set_down(&self, document: &Document, chosen: &[(usize, Vec<usize>)], placed: &[usize]) -> Result<Vec<(usize, f32)>, String> {
        struct Own<'a> {
            index: usize,
            on: &'a [usize],
            family: HashSet<EntityId>,
            span: Span,
        }
        let mut waiting: Vec<Own> = Vec::new();
        for (index, on) in chosen {
            let at = Vec3::from(document.world3(*index).translation);
            // A lamp or a mark has no size.
            waiting.push(Own { index: *index, on, family: self.family(*index), span: self.span(*index).unwrap_or((at, at)) });
        }
        waiting.sort_by(|a, b| a.span.0.y.total_cmp(&b.span.0.y));
        let placed: HashSet<EntityId> = placed.iter().flat_map(|index| self.family(*index)).collect();
        let world = &self.view.scene.world;
        let mut moved: Vec<(Own, f32)> = Vec::with_capacity(waiting.len());
        while !waiting.is_empty() {
            // What something stands on goes first, and takes it along.
            let is_carried = |own: &Own| waiting.iter().any(|other| other.index != own.index && own.on.contains(&other.index));
            let own = waiting.remove(waiting.iter().position(|own| !is_carried(own)).unwrap_or(0));
            let (low, high) = own.span;
            let middle = (low + high) * 0.5;
            let named: HashSet<EntityId> = own.on.iter().flat_map(|index| self.family(*index)).collect();
            // A hole takes away the ground that it lies on.
            let is_hole = own.family.iter().any(|id| world.get::<TerrainHole3D>(*id).is_some());
            let height = |land: &Lies| if is_hole { land.uncut(world, middle) } else { land.at(world, middle) };
            let land = self.lands.iter().filter_map(|(_, land)| Some(height(land)?.y)).reduce(f32::max);
            let carries = |solid: &&Solid| {
                let is_ground = if own.on.is_empty() { !placed.contains(&solid.id) } else { named.contains(&solid.id) };
                solid.carries && is_ground && !own.family.contains(&solid.id)
            };
            let surface = || {
                let mut below: Vec<[Vec3; 3]> = Vec::new();
                for solid in self.solids.iter().filter(carries) {
                    let by = moved.iter().find(|(other, _)| other.family.contains(&solid.id)).map_or(Vec3::ZERO, |(_, by)| Vec3::Y * *by);
                    let (from, to) = solid.span;
                    // By guess it can be below what it names.
                    let is_below = !own.on.is_empty() || from.y + by.y <= high.y;
                    if is_below && from.x < high.x + SAME && to.x > low.x - SAME && from.z < high.z + SAME && to.z > low.z - SAME {
                        below.extend(self.triangles(solid).iter().map(|triangle| triangle.map(|corner| corner + by)));
                    }
                }
                let top = below.iter().flatten().map(|corner| corner.y).reduce(f32::max)?;
                let from = if own.on.is_empty() { own.span } else { (low.with_y(top), high.with_y(top + high.y - low.y)) };
                snap3d::ground_under(from, below.into_iter())
            };
            // The lowest thing above has an underside as well, and one stands on its top.
            let above = || {
                let without: HashSet<EntityId> = own.family.union(&placed).copied().collect();
                let levels = self.levels_but(middle, &without);
                let lowest = levels.last()?;
                levels.iter().filter(|level| level.on == lowest.on).map(|level| level.height).reduce(f32::max)
            };
            let ground = if own.on.is_empty() { land.or_else(surface).or_else(above) } else { surface().or(land) };
            let ground = ground.ok_or_else(|| {
                let name = &document.entities[own.index].name;
                format!("No ground above or below {name} at ({}, {}). Name what it stands on in on_ground, also if this call places it.", middle.x, middle.z)
            })?;
            let by = ground - low.y;
            moved.push((own, by));
        }
        Ok(moved.into_iter().map(|(own, by)| (own.index, by)).collect())
    }
}

impl Viewport3D {
    /// Reads a document with everything that was painted and sculpted in it, and waits until its land is there, with `models` also
    /// until they are.
    pub(in crate::engine) fn settle(&mut self, document: &Document, models: bool, goes_on: &dyn Fn() -> bool) {
        self.read_now(document);
        document.masks.show(&mut self.scene.world);
        document.lands.show(&mut self.scene.world);
        self.wait_for_shapes(models, goes_on);
    }

    /// Waits until the heights of all terrains are there, with `models` also until the shapes of all models are. Answers with what
    /// isn't.
    fn wait_for_shapes(&mut self, models: bool, goes_on: &dyn Fn() -> bool) -> Vec<String> {
        let library = Rc::clone(&self.library);
        let mut assets: Vec<String> = self.scene.world.query::<Mesh3D>().map(|(_, mesh)| mesh.asset.as_str().to_owned()).filter(|asset| models && !asset.is_empty()).collect();
        assets.sort();
        assets.dedup();
        library.models.borrow_mut().need(library.scene.get(), assets.clone());
        let end = Instant::now() + PATIENCE;
        loop {
            library.models.borrow_mut().poll(&mut vec![]);
            library.provide(&mut self.scene.world);
            let world = &self.scene.world;
            let flat = pending_terrain_heights(world);
            let is_busy = models && (library.models.borrow().is_busy()
                || library.cooks().lock().is_ok_and(|mut cooks| cooks.building_meshes_pending(world)));
            // What lies on the land is painted in files of their own.
            let masks = world.resources.get::<GroundMasks3D>();
            let is_read = |mask: &AssetPath| mask.as_str().is_empty() || masks.is_some_and(|masks| masks.get(mask).is_some()) || !library.root.join(mask.file()).is_file();
            let is_busy = is_busy || !world.query::<Terrain3D>().all(|(_, terrain)| is_read(&terrain.mask));
            if !is_busy && flat.is_empty() || Instant::now() >= end || !goes_on() {
                let models = library.models.borrow();
                let missing = assets.into_iter().filter(|asset| models.mesh(asset).is_none());
                return missing.chain(flat).collect();
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// The box of a block or a model by the corners of its mesh.
    fn exact_box(&self, id: EntityId) -> Option<Span> {
        let world = &self.scene.world;
        let place = world.world_matrix(id)?;
        match self.solid_kind(id) {
            Some(super::SolidKind::Building { .. }) => {
                let mesh = self.building_mesh(id)?;
                box_around(mesh.positions.iter().map(|at| place.transform_point3(Vec3::from(*at))))
            }
            Some(super::SolidKind::Model(model)) => {
                let mesh = self.library.models.borrow().mesh(model.asset.as_str())?;
                box_around(mesh.positions.iter().map(|at| place.transform_point3(Vec3::from(*at))))
            }
            _ => self.box_of(id),
        }
    }

    /// The same by the box of the model, which is a little larger for one that is turned. Models that are there a thousand times
    /// are gone through once.
    pub(super) fn quick_box(&self, id: EntityId, known: &mut HashMap<String, Option<Span>>) -> Option<Span> {
        let world = &self.scene.world;
        let Some(super::SolidKind::Model(model)) = self.solid_kind(id) else { return self.box_of(id); };
        let asset = model.asset.as_str();
        if !known.contains_key(asset) {
            let mesh = self.library.models.borrow().mesh(asset);
            known.insert(asset.to_owned(), mesh.and_then(|mesh| box_around(mesh.positions.iter().map(|at| Vec3::from(*at)))));
        }
        let place = Affine3A::from(world.world_matrix(id)?);
        box_around(corners_of((*known.get(asset)?)?).into_iter().map(|corner| place.transform_point3(corner)))
    }
}

fn box_around(corners: impl Iterator<Item = Vec3>) -> Option<Span> {
    join(corners.map(|corner| (corner, corner)))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    #[test]
    fn measurement_skips_disabled_terrain_and_waits_for_enabled_layers() {
        use horizon::components3d::TerrainEditLayer3D;
        use horizon::terrain::Heights;

        let mut world = World::new();
        let land = world.spawn("Land");
        let base = AssetPath::new("terrain/base");
        let soil = world.add(land, Terrain3D { heights: base.clone(), ..Default::default() }).unwrap();
        let layer = AssetPath::new("terrain/layer");
        world.add(land, TerrainEditLayer3D { heights: layer.clone(), ..Default::default() });
        world.set_enabled(soil, false);
        assert!(pending_terrain_heights(&world).is_empty());
        world.set_enabled(soil, true);
        world.resources.get_or_default::<TerrainHeights3D>().sculpt(&base, &Heights::default(), None);
        TerrainHeights3D::refresh(&mut world);
        assert_eq!(pending_terrain_heights(&world), ["terrain/base"]);
        world.resources.get_or_default::<TerrainHeights3D>().sculpt(&layer, &Heights::default(), None);
        TerrainHeights3D::refresh(&mut world);
        assert!(pending_terrain_heights(&world).is_empty());
    }

    /// A hall whose floor is 3 m high with a table on it, and beside it nothing but the lamp above.
    const HALL: &str = "scene 3d\nentity Floor {\n    position: (0, 2.5, 0),\n    PrototypeBlock3D block { size: (40, 1, 40) },\n}\n\
        entity Table {\n    position: (0, 3.5, 0),\n    PrototypeBlock3D block { size: (2, 1, 2) },\n}\n\
        entity Roof {\n    position: (0, 9, 0),\n    PrototypeBlock3D block { size: (40, 1, 40) },\n}\n\
        entity Crate {\n    position: (5, 0, 5),\n    PrototypeBlock3D block { size: (1, 1, 1) },\n}\n\
        entity Lamp {\n    position: (0, 7, 0),\n    OmniLight3D bulb {},\n}\n";

    const HOUSE: &str = r#"scene 3d
entity Ground {
    position: (0, -0.5, 0),
    PrototypeBlock3D block { size: (14, 1, 14) },
}
entity House {
    position: (0, 2, 0),
    Path3D outline { points: [(-4, 0, -3), (4, 0, -3), (4, 0, 3), (-4, 0, 3)], closed: true, corners: sharp },
    FloorPlan3D plan { thickness: 0.2, roof: none },
    entity Door { Opening3D door { wall: 0, along: 3, size: (1.5, 2.1) } },
}
entity Crate {
    position: (1, 6, 1),
    PrototypeBlock3D block { size: (1, 1, 1) },
}
"#;

    #[test]
    fn a_crate_can_drop_onto_a_house_floor_and_the_house_can_drop() {
        let root = tempfile::tempdir().unwrap();
        let mut document = Document::parse(root.path().join("Drop.scene.hor"), HOUSE.into()).unwrap();
        let measured = Measurer::new(Library3D::new(root.path()), &document, &|| true);
        assert!(measured.drop_all(&mut document, &[3], &|| true).unwrap().is_empty());
        let crate_y = document.entities[3].place(&document.source).position.y;
        assert!((crate_y - 2.5).abs() < 0.06, "the crate rests on the house floor at {crate_y}");

        let mut document = Document::parse(root.path().join("Drop.scene.hor"), HOUSE.into()).unwrap();
        let measured = Measurer::new(Library3D::new(root.path()), &document, &|| true);
        assert!(measured.drop_all(&mut document, &[1], &|| true).unwrap().is_empty());
        let house_y = document.entities[1].place(&document.source).position.y;
        assert!((house_y - 0.2).abs() < 0.08, "the house rests on the ground at {house_y}");
    }

    #[test]
    fn a_walking_route_crosses_the_door_and_goes_around_the_wall() {
        let root = tempfile::tempdir().unwrap();
        let source = HOUSE.replace("position: (0, 2, 0),", "position: (0, 0, 0),");
        let document = Document::parse(root.path().join("Walk.scene.hor"), source).unwrap();
        let measured = Measurer::new(Library3D::new(root.path()), &document, &|| true);
        assert!(measured.ray(Vec3::new(-1.0, 1.0, -5.0), Vec3::new(-1.0, 1.0, -1.0)).is_none());
        assert!(measured.ray(Vec3::new(2.0, 1.0, -5.0), Vec3::new(2.0, 1.0, -1.0)).is_some());
        let foot = measured.navigation(None, &|| true).unwrap();
        let (route, complete) = foot.route(Vec3::new(2.0, 0.0, -5.0), Vec3::new(2.0, 0.0, 0.0)).unwrap();
        assert!(complete);
        let crosses = route.windows(2).find_map(|pair| {
            let (a, b) = (pair[0], pair[1]);
            (a.z < -3.0 && b.z >= -3.0).then(|| a.lerp(b, (-3.0 - a.z) / (b.z - a.z)).x)
        });
        assert!(crosses.is_some_and(|x| (x + 1.0).abs() < 0.75), "route: {route:?}");
    }

    #[test]
    fn measuring_a_turned_l_plan_uses_the_real_vertices() {
        let root = tempfile::tempdir().unwrap();
        let document = Document::parse(root.path().join("Turned.scene.hor"), r#"scene 3d
entity House {
    rotation: (0, 45, 0),
    Path3D outline { points: [(0, 0, 0), (8, 0, 0), (8, 0, 3), (4, 0, 3), (4, 0, 8), (0, 0, 8)], closed: true, corners: sharp },
    FloorPlan3D plan { thickness: 0.2, roof: none },
}
"#.into()).unwrap();
        let measured = Measurer::new(Library3D::new(root.path()), &document, &|| true);
        let (low, high) = measured.span(0).expect("the house was cooked");
        let width = high.x - low.x;
        assert!((width - 12.4 * std::f32::consts::FRAC_1_SQRT_2).abs() < 0.08, "{width}");
        let id = measured.view.scene.id_of(0).unwrap();
        let (quick_low, quick_high) = measured.view.box_of(id).unwrap();
        assert!(quick_high.x - quick_low.x > width + 2.0);
    }

    #[test]
    fn an_extruded_block_carries_at_its_new_height_until_it_is_replaced() {
        use crate::engine::document::{Art, Fit, With};
        use horizon::blockout3d::BlockSpec;
        use horizon::build3d::PolygonMesh;

        let root = tempfile::tempdir().unwrap();
        let mut mesh = PolygonMesh::from_triangles(&BlockSpec::default().mesh()).unwrap();
        let top = (0..mesh.faces.len()).find(|&i| mesh.face_normal(i).is_some_and(|n| n.y > 0.99)).unwrap();
        mesh.extrude(top, 2.0).unwrap();
        std::fs::write(root.path().join("Tall.block.json"), serde_json::to_vec(&mesh).unwrap()).unwrap();
        std::fs::write(root.path().join("Art.obj"), "v 0 0 0\nv 0.2 0 0\nv 0 0 0.2\nf 1 3 2\n").unwrap();
        let source = r#"scene 3d
entity Block {
    PrototypeBlock3D original { enabled: false },
    BlockMesh3D edited { mesh: "Tall.block.json" },
}
"#;
        let mut document = Document::parse(root.path().join("Block.scene.hor"), source.into()).unwrap();
        let library = Library3D::new(root.path());
        let before = Measurer::new(Rc::clone(&library), &document, &|| true);
        let hit = before.ray(Vec3::Y * 5.0, Vec3::ZERO).unwrap();
        assert!((hit.away - 2.5).abs() < 0.02, "the extruded top is at 2.5 m: {hit:?}");
        document.swap_all(&[0], With::Art(Art {
            file: "Art.obj", prefab: false, fit: Fit::None, bounds: None, targets: &[None],
        })).unwrap();
        let after = Measurer::new(library, &document, &|| true);
        let id = after.view.scene.id_of(0).unwrap();
        assert!(!after.view.carries(id));
        assert!(after.view.triangles(id, Vec3::ZERO).is_empty());
    }

    fn hall() -> (Document, Measurer) {
        let document = Document::parse("Hall.scene.hor".into(), HALL.into()).expect("a scene");
        let measurer = Measurer::new(Library3D::new(Path::new(".")), &document, &|| true);
        (document, measurer)
    }

    #[test]
    fn heights_and_rays_say_what_they_are_of() {
        let (_, hall) = hall();
        let heights = |x: f32, z: f32| hall.levels(Vec3::new(x, 0.0, z), None).into_iter().map(|level| (level.height, level.on)).collect::<Vec<_>>();
        // Two of them are at the same height, and which comes first doesn't matter.
        let mut found: Vec<(i32, Option<usize>)> = heights(0.0, 0.0).into_iter().map(|(height, on)| ((height * 100.0).round() as i32, on)).collect();
        found.sort_unstable();
        assert_eq!(found, [(200, Some(0)), (300, Some(0)), (300, Some(1)), (400, Some(1)), (850, Some(2)), (950, Some(2))]);
        assert!(heights(50.0, 0.0).is_empty());
        let hit = hall.ray(Vec3::new(0.0, 7.0, 0.0), Vec3::new(0.0, 0.0, 0.0)).expect("the table");
        assert!(hit.on == Some(1) && (hit.away - 3.0).abs() < 1e-3 && hit.normal.y > 0.9, "{hit:?}");
        assert!(hall.ray(Vec3::new(3.0, 5.0, 0.0), Vec3::new(10.0, 5.0, 0.0)).is_none(), "nothing is between");
    }

    #[test]
    fn what_stands_nowhere_is_put_on_the_floor() {
        let (document, hall) = hall();
        // The crate is below the floor, where nothing carries it, so it goes up onto it.
        let moved = hall.set_down(&document, &[(3, vec![])], &[3]).expect("a floor");
        assert!((moved[0].1 - 3.5).abs() < 1e-3, "{moved:?}");
        let moved = hall.set_down(&document, &[(4, vec![])], &[4]).expect("the table");
        assert!((moved[0].1 + 3.0).abs() < 1e-3, "{moved:?}");
        let near = hall.near(&document, Vec3::new(0.0, 6.5, 0.0), 3.0);
        assert_eq!(near.iter().map(|(index, _)| *index).collect::<Vec<_>>(), [4, 2, 1]);
        let (low, high) = hall.span(1).expect("a size");
        assert_eq!(high - low, Vec3::new(2.0, 1.0, 2.0));
        assert!(hall.span(4).is_none() && hall.missing.is_empty());
    }
    /// Reeds that came in one call stood on each other, and a camp on its own trees.
    #[test]
    fn what_comes_together_stands_beside_each_other_unless_it_names_the_other() {
        const PILE: &str = "scene 3d\nentity Floor {\n    PrototypeBlock3D block { size: (40, 1, 40) },\n}\n\
            entity Low {\n    position: (0, 4, 0),\n    PrototypeBlock3D block { size: (2, 1, 2) },\n}\n\
            entity High {\n    position: (0.5, 6, 0),\n    PrototypeBlock3D block { size: (1, 1, 1) },\n}\n";
        let document = Document::parse("Pile.scene.hor".into(), PILE.into()).expect("a scene");
        let measurer = Measurer::new(Library3D::new(Path::new(".")), &document, &|| true);
        let lifts = |chosen: &[(usize, Vec<usize>)]| {
            let mut moved = measurer.set_down(&document, chosen, &[1, 2]).expect("a floor");
            moved.sort_by_key(|(index, _)| *index);
            moved.into_iter().map(|(_, by)| (by * 100.0).round() / 100.0).collect::<Vec<_>>()
        };
        assert_eq!(lifts(&[(1, vec![]), (2, vec![])]), [-3.0, -5.0], "both stand on the floor");
        assert_eq!(lifts(&[(2, vec![1]), (1, vec![])]), [-3.0, -4.0], "the upper one stands on the lower one, which has come down first");
        assert_eq!(lifts(&[(2, vec![1])]), [-1.0]);
        assert!(measurer.set_down(&document, &[(1, vec![])], &[0, 1, 2]).unwrap_err().contains("Name what it stands on"));
    }

    #[test]
    fn landscape_ground_answers_levels_and_rays_for_scene_measure() {
        const VALLEY: &str = "scene 3d\nentity Valley {\n    Landscape3D land { size: 1024, seed: 7 },\n}\n";
        let document = Document::parse("Valley.scene.hor".into(), VALLEY.into()).expect("a scene");
        let measurer = Measurer::new(Library3D::new(Path::new(".")), &document, &|| true);
        let expected = horizon::scene3d::streaming::World::new(8, 7).height(Vec2::new(40.0, -25.0));

        let levels = measurer.levels(Vec3::new(40.0, 0.0, -25.0), None);
        assert_eq!(levels.len(), 1);
        assert_eq!(levels[0].on, Some(0));
        assert!((levels[0].height - expected).abs() < 1e-4, "expected {expected}, got {:?}", levels[0]);
        assert!(measurer.levels(Vec3::new(1000.0, 0.0, 0.0), None).is_empty(), "outside the 1024 m landscape");

        let hit = measurer.ray(Vec3::new(40.0, expected + 30.0, -25.0), Vec3::new(40.0, expected - 10.0, -25.0)).expect("landscape ray hit");
        assert_eq!(hit.on, Some(0));
        assert!((hit.at.y - expected).abs() < 0.01, "{hit:?}");
        assert!(hit.normal.y > 0.0);

        // An agent may give any coordinates. Such a ray ends as well, and one from outside still meets the ground.
        let began = Instant::now();
        assert!(measurer.ray(Vec3::new(2000.0, 5.0, 0.0), Vec3::new(1e9, 5.0, 0.0)).is_none());
        let deep = measurer.ray(Vec3::new(40.0, 1e9, -25.0), Vec3::new(40.0, -1e9, -25.0)).expect("ground below a place far up");
        assert!((deep.at.y - expected).abs() < 0.1, "{deep:?}");
        let edge = horizon::scene3d::streaming::World::new(8, 7).height(Vec2::new(500.0, 0.0));
        let enters = measurer.ray(Vec3::new(1500.0, edge + 3000.0, 0.0), Vec3::new(499.0, edge - 3.0, 0.0)).expect("ground of the landscape");
        assert!(enters.at.x <= 512.0 && enters.away > 900.0, "{enters:?}");
        assert!(began.elapsed() < Duration::from_secs(5), "{:?}", began.elapsed());
    }
}
