//! What of a large scene is loaded in the viewport. Somebody chooses that on the map in the dock. The other cells are shown as proxies.
//! Each is one mesh for all that is in a cell, or far from the camera for all that is in up to eight by eight of them, as in a game.
//! They are cooked again when something in their cells changes.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::Duration;

use glam::{Vec2, Vec3Swizzles};
use horizon::assets2d::{EntitySpec, SceneSpec};
use horizon::assets3d::{AssetPath, CookService, MeshSource};
use horizon::scene3d::streaming::authored::{Key, Proxies, cook_cells_with_grids, show_proxies};
use horizon::scene3d::{MeshLibrary3D, MeshState3D, ReadyMesh3D};
use horizon_core::Rect;
use horizon_ui::region_map::Region;
use horizon_ui::theme::Tone;

use super::super::world3d::{DocumentWorld3D, LoadedPart, in_area};
use super::for_game::{Grids, Saved};
use super::{Cell, Cells, Planned, has, is_split, models, units};
use crate::words::counted;

/// The side of the smallest cell in meters.
const CELL: f32 = 128.0;
/// Larger proxies are for what is further away than so many times their side. That is the measure of the engine.
const SIDES_AWAY: f32 = 2.5;
/// The proxies are chosen again when the camera has moved so many meters.
const MOVES: f32 = 64.0;
/// So many proxies are cooked before the first of them are shown.
const AT_ONCE: usize = 8;
/// How often it looks whether a model is there.
const LOOKS: Duration = Duration::from_millis(15);

/// What somebody wants to be loaded.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::engine) enum PartWish {
    AroundCamera,
    All,
    /// What is in this rectangle, seen from above, in meters.
    Inside(Rect),
    /// Loads a region of the map, or takes it out.
    Turn(usize),
}

/// What is loaded of a large scene.
#[derive(Default)]
pub(super) struct Part {
    loaded: HashSet<Key>,
    /// The rectangle that was drawn for it.
    outline: Option<Rect>,
    cover: Cover,
    proxies: Proxies,
    /// The mark that the cells of each proxy had when it was cooked.
    cooked: HashMap<Key, u64>,
    /// The heights as they were seen last, with the number that they had, and whether all files of them were read.
    pub grids: Grids,
    seen: Option<u64>,
    pub is_ground_read: bool,
    /// How often somebody sculpted in a cell.
    sculpted: HashMap<Key, u64>,
    /// The scene as its file has it, for the game.
    pub saved: Option<Saved>,
}

/// The proxies that belong where nothing is loaded.
#[derive(Default)]
struct Cover {
    keys: BTreeSet<Key>,
    /// The loaded cells, and all larger ones with a loaded one in them.
    taken: HashSet<Key>,
    eye: Vec2,
}

/// The map as the dock shows it.
#[derive(Clone, Default)]
pub(in crate::engine) struct CellMap {
    pub regions: Rc<[Region]>,
    pub outline: Option<Rect>,
    pub loaded: usize,
    pub all: usize,
    /// How many proxies are still to be cooked.
    pub left: usize,
}

/// Proxies that a thread cooks. It stops when this goes.
pub(super) struct Job {
    told: Receiver<(Proxies, Vec<Key>)>,
    /// What the viewport is still waiting for, with the mark that the cells of each had.
    wanted: Vec<(Key, u64)>,
    stops: Arc<AtomicBool>,
}

impl Job {
    /// What was cooked since the last time, and whether that was all.
    pub fn news(&self) -> (Vec<(Proxies, Vec<Key>)>, bool) {
        let mut cooked = vec![];
        loop {
            match self.told.try_recv() {
                Ok(news) => cooked.push(news),
                Err(why) => return (cooked, why == TryRecvError::Disconnected),
            }
        }
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        self.stops.store(true, Ordering::Relaxed);
    }
}

impl Cell {
    fn area(&self) -> Rect {
        area_of(self.info.key)
    }

    /// Where the things in it are, some of which reach out of it.
    pub(super) fn reach(&self) -> Rect {
        Rect::from_corners(self.info.min, self.info.max)
    }
}

pub(super) fn area_of(key: Key) -> Rect {
    let side = CELL * (1 << key.level) as f32;
    Rect::new(key.x as f32 * CELL, key.z as f32 * CELL, side, side)
}

/// The smallest cells in one.
fn leaves(key: Key) -> impl Iterator<Item = Key> {
    let side = 1 << key.level;
    (0..side).flat_map(move |z| (0..side).map(move |x| Key { x: key.x + x, z: key.z + z, level: 0 }))
}

/// The four that a larger one is made of.
fn quarters(key: Key) -> impl Iterator<Item = Key> {
    let (level, side) = (key.level - 1, 1 << (key.level - 1));
    [(0, 0), (side, 0), (0, side), (side, side)].into_iter().map(move |(x, z)| Key { x: key.x + x, z: key.z + z, level })
}

/// Whether an area is nearer to `at` than `distance`.
fn is_near(area: Rect, at: Vec2, distance: f32) -> bool {
    at.distance(at.clamp(area.min(), area.max())) <= distance
}

impl Planned {
    /// The cells that a game would load for somebody there.
    fn around(&self, at: Vec2) -> HashSet<Key> {
        self.cells.iter().filter(|(_, cell)| is_near(cell.reach(), at, self.plan.distance)).map(|(key, _)| *key).collect()
    }

    fn inside(&self, is_in: impl Fn(Rect) -> bool) -> HashSet<Key> {
        self.cells.iter().filter(|(_, cell)| is_in(cell.area())).map(|(key, _)| *key).collect()
    }

    /// Where somebody begins: at the first camera of the scene, or in its middle.
    fn begins(&self) -> Vec2 {
        let camera = self.scene.entities.iter().find(|entity| has(entity, "Camera3D"));
        if let Some(at) = camera.and_then(|camera| camera.transform3d?.position) {
            return at.xz();
        }
        let whole = self.cells.values().map(Cell::area).reduce(Rect::union);
        whole.map_or(Vec2::ZERO, Rect::center)
    }

    /// The cells of the entities at the root of the scene with these names.
    fn cells_of(&self, names: &[String]) -> Vec<Key> {
        let is_of = |cell: &Cell| cell.roots.iter().any(|at| names.contains(&self.scene.entities[at[0]].name));
        self.cells.iter().filter(|(_, cell)| is_of(cell)).map(|(key, _)| *key).collect()
    }

    /// The scene without what is only in cells that aren't loaded.
    fn part(&self, loaded: &HashSet<Key>) -> LoadedPart {
        let name = |at: &[usize]| {
            let root = &self.scene.entities[at[0]];
            at.get(1).map_or_else(|| root.name.clone(), |inner| in_area(&root.name, &root.children[*inner].name))
        };
        let open = self.cells.iter().filter(|(key, _)| !loaded.contains(key)).flat_map(|(_, cell)| &cell.roots);
        let grounds = units(&self.scene, &self.plan).filter(|(at, _)| is_split(&self.plan, at));
        let sections = |at: &[usize]| self.cells.keys().filter(|key| loaded.contains(key)).flat_map(|key| self.plan.sections(at, *key)).collect();
        LoadedPart { left_out: open.map(|at| name(at)).collect(), grounds: grounds.map(|(at, _)| (name(&at), sections(&at))).collect() }
    }

    fn entity<'s>(scene: &'s SceneSpec, at: &[usize]) -> &'s EntitySpec {
        at[1..].iter().fold(&scene.entities[at[0]], |entity, at| &entity.children[*at])
    }
}

impl Part {
    /// Chooses the proxies for somebody there. Returns whether others are wanted than before.
    fn choose(&mut self, planned: &Planned, eye: Vec2) -> bool {
        let loaded = self.loaded.iter().filter_map(|key| planned.cells.get(key));
        let taken: HashSet<Key> = loaded.flat_map(|cell| cell.branch.iter().copied()).collect();
        let is_far = |key: Key| !is_near(area_of(key), eye, planned.plan.distance.max(area_of(key).width * SIDES_AWAY));
        let largest = |cell: &Cell| cell.branch.iter().rev().copied().find(|key| key.level == 0 || !taken.contains(key) && is_far(*key));
        let keys = planned.cells.iter().filter(|(key, _)| !self.loaded.contains(key)).filter_map(|(_, cell)| largest(cell)).collect();
        let is_other = self.cover.keys != keys;
        self.cover = Cover { keys, taken, eye };
        is_other
    }

    /// The chosen proxies that are missing or older than what is in their cells.
    fn stale(&self, planned: &Planned) -> Vec<(Key, u64)> {
        let marked = self.cover.keys.iter().map(|key| (*key, self.mark(planned, *key)));
        marked.filter(|(key, mark)| self.cooked.get(key) != Some(mark)).collect()
    }

    /// Another one with each change of what is in the cells of this proxy, the heights of their terrain too.
    fn mark(&self, planned: &Planned, key: Key) -> u64 {
        let sculpted = |cell: &Key| self.sculpted.get(cell).copied().unwrap_or_default();
        let marks = leaves(key).filter_map(|cell| Some(planned.cells.get(&cell)?.mark.wrapping_add(sculpted(&cell))));
        marks.fold(0, |all: u64, mark| all.wrapping_mul(31).wrapping_add(mark))
    }

    /// The proxies to show. Where a chosen one isn't cooked yet, those stay that were there before, larger or smaller ones.
    fn shown(&self, planned: &Planned) -> HashSet<Key> {
        let mut shown = HashSet::new();
        for root in planned.cells.values().filter_map(|cell| cell.branch.last()).collect::<BTreeSet<_>>() {
            self.place(*root, false, &mut shown);
        }
        shown
    }

    fn place(&self, key: Key, is_below: bool, shown: &mut HashSet<Key>) {
        let is_chosen = self.cover.keys.contains(&key);
        let is_there = self.cooked.contains_key(&key) && !self.cover.taken.contains(&key);
        if is_there && (is_chosen || is_below || !self.is_covered(key)) {
            shown.insert(key);
        } else if key.level > 0 {
            quarters(key).for_each(|quarter| self.place(quarter, is_below || is_chosen, shown));
        }
    }

    /// Whether all proxies that are chosen for this area are there.
    fn is_covered(&self, key: Key) -> bool {
        if self.cover.keys.contains(&key) {
            return self.cooked.contains_key(&key);
        }
        key.level == 0 || quarters(key).all(|quarter| self.is_covered(quarter))
    }

    fn map(&self, planned: &Planned) -> CellMap {
        // With whether there is an older one.
        let stale = self.stale(planned);
        let cells = stale.iter().flat_map(|(key, _)| leaves(*key).map(move |cell| (cell, key)));
        let waits: HashMap<Key, bool> = cells.map(|(cell, key)| (cell, self.cooked.contains_key(key))).collect();
        let region = |(key, cell): (&Key, &Cell)| {
            let is_loaded = self.loaded.contains(key);
            let (tone, state) = match (is_loaded, waits.get(key)) {
                (true, _) => (Tone::Neutral, "loaded"),
                (false, None) => (Tone::Neutral, "not loaded, proxy shown"),
                (false, Some(false)) => (Tone::Info, "not loaded, no proxy yet"),
                (false, Some(true)) => (Tone::Warning, "not loaded, proxy out of date"),
            };
            let count = counted(cell.info.count, "object");
            Region {
                area: cell.area(),
                is_on: is_loaded,
                tone,
                says: format!("Cell {}, {}, {count}, {state}", key.x, key.z),
            }
        };
        CellMap {
            regions: planned.cells.iter().map(region).collect(),
            outline: self.outline,
            loaded: planned.cells.keys().filter(|key| self.loaded.contains(key)).count(),
            all: planned.cells.len(),
            left: stale.len(),
        }
    }
}

impl Cells {
    fn part(&mut self) -> Option<(&Arc<Planned>, &mut Part)> {
        let planned = self.planned.as_ref().filter(|planned| planned.plan.streamed)?;
        Some((planned, self.parts.get_mut(&self.path)?))
    }

    /// Loads another part of the scene. `eye` is where the camera is, seen from above.
    pub fn load(&mut self, wish: PartWish, eye: Vec2) {
        let Some((planned, part)) = self.part() else { return };
        part.outline = None;
        match wish {
            PartWish::AroundCamera => part.loaded = planned.around(eye),
            PartWish::All => part.loaded = planned.inside(|_| true),
            PartWish::Inside(drawn) => {
                part.loaded = planned.inside(|area| area.intersects(drawn));
                part.outline = Some(drawn);
            }
            PartWish::Turn(at) => {
                if let Some(key) = planned.cells.keys().nth(at)
                    && !part.loaded.remove(key)
                {
                    part.loaded.insert(*key);
                }
            }
        }
        self.is_other_part = true;
    }

    /// Goes on with what is loaded after [`tick`](Self::tick), which said whether there are `news`. `chosen` are the names of the
    /// entities at the root of the scene that somebody works on, whose cells are loaded. The heights of the terrains come with a number
    /// that is another one after each change, and with whether all of them are read.
    pub fn tend(
        &mut self,
        news: bool,
        eye: Vec2,
        chosen: Vec<String>,
        (version, is_ground_read, grids): (u64, bool, &dyn Fn(&SceneSpec) -> Grids),
        cooks: &Arc<Mutex<CookService>>,
    ) {
        let is_other_choice = self.chosen != chosen;
        self.chosen = chosen;
        let Some(planned) = self.planned.clone().filter(|planned| planned.plan.streamed) else {
            self.is_other_part |= news;
            return;
        };
        let part = self.parts.entry(self.path.clone()).or_insert_with(|| Part { loaded: planned.around(planned.begins()), ..Part::default() });
        self.is_other_part |= news;
        if news || is_other_choice {
            for key in planned.cells_of(&self.chosen) {
                self.is_other_part |= part.loaded.insert(key);
            }
        }
        part.is_ground_read = is_ground_read;
        if news || part.seen != Some(version) {
            let grids = grids(&planned.scene);
            // Whoever sculpts sees what is done there.
            for key in planned.sculpted(&part.grids, &grids) {
                *part.sculpted.entry(key).or_default() += 1;
                self.is_other_part |= part.loaded.insert(key);
            }
            (part.grids, part.seen) = (grids, Some(version));
        }
        if (news || self.is_other_part || part.cover.eye.distance(eye) > MOVES) && part.choose(&planned, eye) {
            self.is_other_part = true;
            if self.job.as_ref().is_some_and(|job| !job.wanted.iter().any(|(key, _)| part.cover.keys.contains(key))) {
                self.job = None;
            }
        }
        if let Some(job) = &mut self.job {
            let (cooked, is_over) = job.news();
            for (proxies, keys) in cooked {
                part.proxies.take(proxies);
                let (there, wanted) = std::mem::take(&mut job.wanted).into_iter().partition(|(key, _)| keys.contains(key));
                job.wanted = wanted;
                part.cooked.extend::<Vec<_>>(there);
                self.is_other_part = true;
            }
            if is_over {
                // One that can't be cooked isn't tried again until something in it changes.
                part.cooked.extend(job.wanted.drain(..));
                self.job = None;
            }
        }
        // Nothing is cooked while somebody drags something.
        if is_ground_read && self.job.is_none() && self.due.is_none() && self.at_work.is_none() {
            let mut stale = part.stale(&planned);
            if !stale.is_empty() {
                let far = |key: &Key| area_of(*key).center().distance_squared(eye);
                stale.sort_by(|(one, _), (other, _)| far(one).total_cmp(&far(other)));
                let keys = stale.iter().map(|(key, _)| *key).collect();
                self.job = Order { planned, grids: part.grids.clone(), keys, cooks: Arc::downgrade(cooks) }.begin();
                if let Some(job) = &mut self.job {
                    job.wanted = stale;
                }
            }
        }
    }

    /// Whether a thread cooks proxies that somebody will see.
    pub fn is_cooking(&self) -> bool {
        self.job.is_some()
    }

    /// Whether [`show`](Self::show) has anything to do.
    pub fn is_other_part(&self) -> bool {
        self.is_other_part
    }

    /// Lets the view have what is loaded and the proxies of the rest. Returns the map, if the scene is a large one.
    pub fn show(&mut self, scene: &mut DocumentWorld3D) -> Option<CellMap> {
        let is_known = self.planned.is_some() || self.at_work.is_none() && self.due.is_none();
        self.is_other_part = !is_known;
        let Some((planned, part)) = self.part() else {
            if is_known {
                scene.load_part(LoadedPart::default());
                horizon::components3d::limit_path_sections(&mut scene.world, None);
                show_proxies(&mut scene.world, &Proxies::default(), &[]);
            }
            return None;
        };
        scene.load_part(planned.part(&part.loaded));
        let areas = part.loaded.iter().map(|key| {
            let area = area_of(*key);
            [Vec2::new(area.x, area.y), Vec2::new(area.right(), area.bottom())]
        }).collect();
        horizon::components3d::limit_path_sections(&mut scene.world, (!planned.cells.is_empty()).then_some(areas));
        let shown = part.shown(planned);
        show_proxies(&mut scene.world, &part.proxies, &shown.iter().copied().collect::<Vec<_>>());
        // The others are read again when they are wanted.
        let is_kept = |key: &Key| shown.contains(key) || part.cover.keys.contains(key);
        part.proxies.keep(|key| is_kept(&key));
        part.cooked.retain(|key, _| is_kept(key));
        Some(part.map(planned))
    }
}

/// Proxies that somebody wants of a scene, in this order.
pub(super) struct Order {
    pub planned: Arc<Planned>,
    pub grids: Grids,
    pub keys: Vec<Key>,
    pub cooks: Weak<Mutex<CookService>>,
}

impl Order {
    /// Without a thread nothing stands where a cell isn't loaded, and a game cooks for itself.
    pub fn begin(self) -> Option<Job> {
        let (tell, told) = channel();
        let stops = Arc::new(AtomicBool::new(false));
        let job = Job { told, wanted: vec![], stops: stops.clone() };
        let work = move || {
            self.cook(&|| !stops.load(Ordering::Relaxed), &tell);
            drop(tell);
            crate::answers::wake();
        };
        std::thread::Builder::new().name("proxies of cells".into()).spawn(work).ok().map(|_| job)
    }

    fn cook(&self, goes_on: &dyn Fn() -> bool, tell: &Sender<(Proxies, Vec<Key>)>) {
        let planned = &self.planned;
        let mut ready: HashMap<String, ReadyMesh3D> = HashMap::new();
        let mut failed = HashSet::new();
        for keys in self.keys.chunks(AT_ONCE) {
            let mut missing = BTreeMap::new();
            for at in keys.iter().flat_map(|key| leaves(*key)).filter_map(|key| planned.cells.get(&key)).flat_map(|cell| &cell.roots) {
                models(Planned::entity(&planned.scene, at), &mut |path| {
                    if !ready.contains_key(path) && !failed.contains(path) {
                        missing.insert(path.to_owned(), None);
                    }
                });
            }
            while !missing.is_empty() {
                let Some(cooks) = self.cooks.upgrade() else { return };
                let mut cooks = cooks.lock().unwrap_or_else(PoisonError::into_inner);
                let library: &mut dyn MeshLibrary3D = &mut *cooks;
                let stops = !goes_on();
                missing.retain(|path, ticket| {
                    let ticket = *ticket.get_or_insert_with(|| library.request(MeshSource::File(AssetPath::new(path)), None));
                    match library.state(ticket) {
                        MeshState3D::Waiting if !stops => return true,
                        MeshState3D::Waiting => {}
                        MeshState3D::Ready(mesh) => drop(ready.insert(path.clone(), mesh)),
                        // The scene says that already where it is loaded. The proxy goes without it.
                        MeshState3D::Failed(_) => drop(failed.insert(path.clone())),
                    }
                    library.release(ticket);
                    false
                });
                drop(cooks);
                if stops {
                    return;
                }
                if !missing.is_empty() {
                    std::thread::sleep(LOOKS);
                }
            }
            let proxies = cook_cells_with_grids(&planned.scene, &planned.plan, keys, &self.grids, goes_on, &ready);
            if !goes_on() || tell.send((proxies, keys.to_vec())).is_err() {
                return;
            }
            crate::answers::wake();
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use std::path::PathBuf;
    use std::time::Instant;

    use horizon::core::threading::WorkScheduler;

    use super::super::super::document::Document;
    use super::super::tests::{SCENE, planned};
    use super::*;

    /// A project without scripts.
    pub fn nobody() -> (PathBuf, Vec<PathBuf>) {
        (".".into(), vec![])
    }

    fn names(names: &[&str]) -> HashSet<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn only_what_is_in_cells_can_be_left_out() {
        let (planned, _) = planned(SCENE, "");
        assert_eq!(planned.part(&HashSet::new()).left_out, names(&["Tower", "Rock"]));
        let near = planned.around(Vec2::new(900.0, 0.0));
        assert_eq!(planned.part(&near).left_out, names(&["Rock"]));
        assert_eq!(planned.cells_of(&["Rock".into(), "Crate".into()]).len(), 1);
        // What is in an area goes into cells by itself.
        let area = SCENE.replace("entity Tower {", "entity Harbor { position: (100, 0, 0), Area3D area {}, entity Tower {");
        let (area, _) = super::super::tests::planned(&area.replace("light {} } }", "light {} } } }"), "");
        assert_eq!(area.part(&HashSet::new()).left_out, names(&["Harbor/Tower", "Rock"]));
        assert_eq!(area.part(&area.around(Vec2::new(1000.0, 0.0))).left_out, names(&["Rock"]));
    }

    #[test]
    fn loading_cells_limits_sections_of_an_always_loaded_path() {
        let source = format!("{SCENE}entity Wire {{ loading: always, Path3D path {{ points: [(-900, 4, 0), (900, 4, 0)] }}, Tube3D cable {{ collision: false }} }}\n");
        let (planned, document) = planned(&source, "");
        let index = document.entities.iter().position(|node| node.name == "Wire").unwrap();
        let path = document.path.clone();
        let near_tower = planned.cells_of(&["Tower".into()]).into_iter().collect();
        let mut cells = Cells {
            planned: Some(Arc::new(planned)),
            path: path.clone(),
            parts: HashMap::from([(path, Part { loaded: near_tower, ..Part::default() })]),
            ..Cells::default()
        };
        let mut scene = DocumentWorld3D::new(Path::new("."));
        assert!(cells.show(&mut scene).is_some());
        scene.read(&document);
        horizon::components3d::show_path_geometry(&mut scene.world);
        let wire = scene.id_of(index).unwrap();
        let near = scene.world.children_of(wire).unwrap().len();
        assert!(near > 0);
        horizon::components3d::limit_path_sections(&mut scene.world, None);
        horizon::components3d::show_path_geometry(&mut scene.world);
        assert!(scene.world.children_of(wire).unwrap().len() > near);
    }

    #[test]
    fn a_terrain_is_drawn_in_the_loaded_cells() {
        let source = format!("{SCENE}entity Land {{ Terrain3D ground {{ size: (2048, 2048), cell: 2, heights: \"terrain/Valley\" }} }}\n");
        let (planned, _) = planned(&source, "");
        let sections = |loaded: &HashSet<Key>| planned.part(loaded).grounds["Land"].clone();
        let all: HashSet<Key> = planned.cells.keys().copied().collect();
        let near = planned.around(Vec2::new(900.0, 0.0));
        let (some, rest) = (sections(&near), sections(&all.difference(&near).copied().collect()));
        assert!(!some.is_empty() && some.len() < rest.len());
        assert!(some.iter().all(|area| !rest.contains(area)));
        assert_eq!(some.len() + rest.len(), sections(&all).len());
        // Its entity is there anyway, so that it can be chosen and sculpted.
        assert_eq!(sections(&HashSet::new()), []);
        assert!(!planned.part(&HashSet::new()).left_out.contains("Land"));
        // Not before that is known, since all of it would be cooked.
        let document = Document::parse("Valley.scene.hor".into(), source.replace(", heights: \"terrain/Valley\"", "")).unwrap();
        let mut scene = DocumentWorld3D::new(Path::new("."));
        scene.wait_for_part();
        scene.read(&document);
        let index = document.entities.iter().position(|entity| entity.name == "Land").unwrap();
        assert!(scene.id_of(index).is_none());
        scene.load_part(LoadedPart::default());
        scene.read(&document);
        assert!(scene.id_of(index).is_some());
        // Without a file of heights it isn't split, so it comes and goes like everything else.
        let (planned, _) = super::super::tests::planned(&document.source, "");
        assert!(planned.part(&HashSet::new()).left_out.contains("Land"));
        let whole = planned.part(&planned.cells.keys().copied().collect());
        assert!(whole.left_out.is_empty() && whole.grounds.is_empty());
    }

    #[test]
    fn what_is_far_away_is_shown_in_larger_pieces() {
        let source = "scene 3d\nentity Land { Terrain3D ground { size: (4096, 4096), cell: 2, heights: \"terrain/Land\" } }\n";
        let (planned, _) = planned(source, "");
        let eye = Vec2::new(-1500.0, -1500.0);
        let mut part = Part { loaded: planned.around(eye), ..Part::default() };
        let is_whole = |part: &Part, shown: &HashSet<Key>| {
            let mut cells: Vec<Key> = shown.iter().flat_map(|key| leaves(*key)).chain(part.loaded.iter().copied()).collect();
            let count = cells.len();
            cells.sort();
            cells.dedup();
            count == cells.len() && count == planned.cells.len()
        };
        assert!(part.choose(&planned, eye));
        assert!(!part.choose(&planned, eye));
        assert!(is_whole(&part, &part.cover.keys.iter().copied().collect()));
        assert!(part.cover.keys.len() < 200, "{} instead of {}", part.cover.keys.len(), planned.cells.len());
        assert!((0..4).all(|level| part.cover.keys.iter().any(|key| key.level == level)));
        assert!(part.shown(&planned).is_empty());
        part.cooked.extend(part.stale(&planned));
        assert!(is_whole(&part, &part.shown(&planned)));
        // On the way nothing goes before what comes in its place is there.
        let eye = Vec2::new(1500.0, 1500.0);
        part.choose(&planned, eye);
        assert!(!part.stale(&planned).is_empty());
        assert!(is_whole(&part, &part.shown(&planned)));
        part.cooked.extend(part.stale(&planned));
        let shown = part.shown(&planned);
        assert!(is_whole(&part, &shown) && shown.iter().all(|key| part.cover.keys.contains(key)));
    }

    #[test]
    fn a_proxy_is_out_of_date_when_something_in_its_cell_changed() {
        let (before, _) = planned(SCENE, "");
        let mut part = Part::default();
        part.choose(&before, Vec2::ZERO);
        assert_eq!(part.stale(&before).len(), 2);
        part.cooked.extend(part.stale(&before));
        assert!(part.stale(&before).is_empty());
        let (after, _) = planned(&SCENE.replace("OmniLight3D light {}", "OmniLight3D light { range: 4 }"), "");
        part.choose(&after, Vec2::ZERO);
        let map = part.map(&after);
        assert_eq!((map.loaded, map.all, map.left), (0, 2, 1));
        let warned: Vec<_> = map.regions.iter().filter(|region| region.tone == Tone::Warning).map(|region| &*region.says).collect();
        assert_eq!(warned, ["Cell 7, 0, 2 objects, not loaded, proxy out of date"]);
    }

    #[test]
    fn a_large_scene_is_loaded_in_parts() {
        let source = SCENE.replace("entity Crate", "entity Eye { position: (900, 2, 9), Camera3D camera {} }\nentity Crate");
        let document = Document::parse("Valley.scene.hor".into(), source).unwrap();
        let cooks = Arc::new(Mutex::new(CookService::new(Path::new("."), WorkScheduler::new(1)).never_more()));
        let mut scene = DocumentWorld3D::new(Path::new("."));
        scene.wait_for_part();
        scene.read(&document);
        let is_there = |scene: &DocumentWorld3D, name: &str| {
            let index = document.entities.iter().position(|entity| entity.name == name).unwrap();
            scene.id_of(index).is_some()
        };
        assert_eq!(["Eye", "Tower", "Rock"].map(|name| is_there(&scene, name)), [true, false, false], "nobody knows yet what is wanted");
        let spec = scene.spec.clone().unwrap();
        let mut cells = Cells::default();
        let until = |cells: &mut Cells, scene: &mut DocumentWorld3D, chosen: &[&str], is_it: &dyn Fn(&CellMap) -> bool| {
            let began = Instant::now();
            loop {
                let (news, _) = cells.tick(&document.path, Some(&spec), nobody);
                cells.tend(news, Vec2::ZERO, chosen.iter().map(|name| (*name).to_owned()).collect(), (0, true, &|_| Grids::new()), &cooks);
                if cells.is_other_part() && cells.show(scene).is_some_and(|map| is_it(&map)) {
                    return scene.read(&document);
                }
                assert!(began.elapsed() < Duration::from_secs(20), "no such map");
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        assert!(until(&mut cells, &mut scene, &[], &|map| map.left == 0));
        assert_eq!(["Eye", "Tower", "Rock", "Crate"].map(|name| is_there(&scene, name)), [true, true, false, true]);
        // Whoever is chosen is loaded.
        assert!(until(&mut cells, &mut scene, &["Rock"], &|map| map.loaded == 2));
        assert!(is_there(&scene, "Rock"));
        cells.load(PartWish::Inside(Rect::new(-1000.0, -50.0, 200.0, 100.0)), Vec2::ZERO);
        assert!(until(&mut cells, &mut scene, &["Rock"], &|map| map.loaded == 1 && map.outline.is_some()));
        assert_eq!(["Tower", "Rock"].map(|name| is_there(&scene, name)), [false, true]);
        cells.load(PartWish::All, Vec2::ZERO);
        assert!(until(&mut cells, &mut scene, &["Rock"], &|map| map.loaded == map.all));
    }
}
