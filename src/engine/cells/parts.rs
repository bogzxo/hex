//! What of a large scene is loaded in the viewport. Somebody chooses that on the map in the dock. The other cells are shown as a proxy,
//! which is one mesh for all that is in them, and those are cooked again when something in their cell changes.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::Duration;

use glam::{Vec2, Vec3Swizzles};
use horizon::assets2d::{EntitySpec, SceneSpec};
use horizon::assets3d::{AssetPath, CookService, MeshSource};
use horizon::scene3d::streaming::authored::{Key, Proxies, cook_cells_with_models, show_proxies};
use horizon::scene3d::{MeshLibrary3D, MeshState3D, ReadyMesh3D};
use horizon_core::Rect;
use horizon_ui::region_map::Region;
use horizon_ui::theme::Tone;

use super::super::world3d::{DocumentWorld3D, in_area};
use super::{AREA, Cell, Cells, GROUND, Planned, has, models};
use crate::words::counted;

/// The side of the smallest cell in meters.
const CELL: f32 = 128.0;
/// So many cells are cooked before the first of them are shown.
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
    proxies: Proxies,
    /// The mark that each cell had when its proxy was cooked.
    cooked: HashMap<Key, u64>,
}

/// The map as the dock shows it.
#[derive(Clone, Default)]
pub(in crate::engine) struct CellMap {
    pub regions: Rc<[Region]>,
    pub outline: Option<Rect>,
    pub loaded: usize,
    /// Cells with anything in them that can be left out.
    pub all: usize,
    /// How many proxies are still to be cooked.
    pub left: usize,
}

/// Proxies that a thread cooks. It stops when this goes.
pub(super) struct Job {
    told: Receiver<(Proxies, Vec<(Key, u64)>)>,
    wanted: Vec<(Key, u64)>,
    stops: Arc<AtomicBool>,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.stops.store(true, Ordering::Relaxed);
    }
}

impl Cell {
    fn area(&self) -> Rect {
        let (key, side) = (self.info.key, self.info.grid as f32);
        Rect::new(key.x as f32 * CELL, key.z as f32 * CELL, side, side)
    }

    /// Whether it has anything that can be left out.
    fn is_open(&self) -> bool {
        !self.roots.is_empty()
    }
}

/// Whether an area is nearer to `at` than `distance`.
fn is_near(area: Rect, at: Vec2, distance: f32) -> bool {
    at.distance(at.clamp(area.min(), area.max())) <= distance
}

impl Planned {
    /// The cells that a game would load for somebody there.
    fn around(&self, at: Vec2) -> HashSet<Key> {
        self.inside(|area| is_near(area, at, self.plan.distance))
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

    /// The names of what is only in cells that aren't loaded, as [`DocumentWorld3D::leave_out`] takes them.
    fn left_out(&self, loaded: &HashSet<Key>) -> HashSet<String> {
        let name = |at: &[usize]| {
            let root = &self.scene.entities[at[0]];
            at.get(1).map_or_else(|| root.name.clone(), |inner| in_area(&root.name, &root.children[*inner].name))
        };
        let open = self.cells.iter().filter(|(key, _)| !loaded.contains(key)).flat_map(|(_, cell)| &cell.roots);
        open.map(|at| name(at)).collect()
    }

    /// The scene without the terrains, which are loaded as a whole and need no proxy.
    fn without_ground(&self) -> SceneSpec {
        let mut scene = (*self.scene).clone();
        for entity in &mut scene.entities {
            let inner = if has(entity, AREA) { &mut entity.children[..] } else { &mut [] };
            inner.iter_mut().for_each(|inner| inner.components.retain(|component| component.type_name != GROUND));
            entity.components.retain(|component| component.type_name != GROUND);
        }
        scene
    }

    fn entity<'s>(scene: &'s SceneSpec, at: &[usize]) -> &'s EntitySpec {
        at[1..].iter().fold(&scene.entities[at[0]], |entity, at| &entity.children[*at])
    }
}

impl Part {
    /// The cells whose proxies are missing or older than what is in them, without those that are loaded.
    fn stale(&self, planned: &Planned) -> Vec<(Key, u64)> {
        let cells = planned.cells.iter().filter(|(key, cell)| cell.is_open() && !self.loaded.contains(key));
        cells.filter(|(key, cell)| self.cooked.get(key) != Some(&cell.mark)).map(|(key, cell)| (*key, cell.mark)).collect()
    }

    fn map(&self, planned: &Planned) -> CellMap {
        let region = |(key, cell): (&Key, &Cell)| {
            let is_loaded = self.loaded.contains(key);
            let (tone, state) = match (is_loaded, self.cooked.get(key)) {
                _ if !cell.is_open() => (Tone::Neutral, "terrain only"),
                (true, _) => (Tone::Neutral, "loaded"),
                (false, None) => (Tone::Info, "not loaded, no proxy yet"),
                (false, Some(mark)) if *mark != cell.mark => (Tone::Warning, "not loaded, proxy out of date"),
                (false, Some(_)) => (Tone::Neutral, "not loaded, proxy shown"),
            };
            let count = counted(cell.info.count, "object");
            Region {
                area: cell.area(),
                is_on: is_loaded && cell.is_open(),
                tone,
                says: format!("Cell {}, {}, {count}, {state}", key.x, key.z),
            }
        };
        let open = planned.cells.iter().filter(|(_, cell)| cell.is_open());
        CellMap {
            regions: planned.cells.iter().map(region).collect(),
            outline: self.outline,
            loaded: open.clone().filter(|(key, _)| self.loaded.contains(key)).count(),
            all: open.count(),
            left: self.stale(planned).len(),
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
    /// entities at the root of the scene that somebody works on, whose cells are loaded.
    pub fn tend(&mut self, news: bool, eye: Vec2, chosen: Vec<String>, cooks: &Arc<Mutex<CookService>>) {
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
        if let Some(job) = &mut self.job {
            let mut is_over = false;
            loop {
                match job.told.try_recv() {
                    Ok((proxies, cooked)) => {
                        part.proxies.take(proxies);
                        job.wanted.retain(|wanted| !cooked.contains(wanted));
                        part.cooked.extend(cooked);
                        self.is_other_part = true;
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        is_over = true;
                        break;
                    }
                }
            }
            if is_over {
                // One that can't be cooked isn't tried again until something in it changes.
                part.cooked.extend(job.wanted.drain(..));
                self.job = None;
            }
        }
        // Nothing is cooked while somebody drags something.
        if self.job.is_none() && self.due.is_none() && self.at_work.is_none() {
            let mut stale = part.stale(&planned);
            if !stale.is_empty() {
                let far = |key: &Key| planned.cells[key].area().center().distance_squared(eye);
                stale.sort_by(|(one, _), (other, _)| far(one).total_cmp(&far(other)));
                self.job = begin(planned, stale, Arc::downgrade(cooks));
            }
        }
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
                scene.leave_out(&Arc::default());
                show_proxies(&mut scene.world, &Proxies::default(), &[]);
            }
            return None;
        };
        scene.leave_out(&Arc::new(planned.left_out(&part.loaded)));
        let shown = planned.cells.iter().filter(|(key, cell)| cell.is_open() && !part.loaded.contains(key));
        let shown: Vec<_> = shown.map(|(key, _)| *key).filter(|key| part.cooked.contains_key(key)).collect();
        show_proxies(&mut scene.world, &part.proxies, &shown);
        Some(part.map(planned))
    }
}

fn begin(planned: Arc<Planned>, wanted: Vec<(Key, u64)>, cooks: Weak<Mutex<CookService>>) -> Option<Job> {
    let (tell, told) = channel();
    let stops = Arc::new(AtomicBool::new(false));
    let job = Job { told, wanted: wanted.clone(), stops: stops.clone() };
    let work = move || {
        cook(&planned, &wanted, &cooks, &|| !stops.load(Ordering::Relaxed), &tell);
        drop(tell);
        crate::answers::wake();
    };
    // Without a thread nothing stands where a cell isn't loaded.
    std::thread::Builder::new().name("proxies of cells".into()).spawn(work).ok().map(|_| job)
}

fn cook(
    planned: &Planned,
    wanted: &[(Key, u64)],
    cooks: &Weak<Mutex<CookService>>,
    goes_on: &dyn Fn() -> bool,
    tell: &Sender<(Proxies, Vec<(Key, u64)>)>,
) {
    let scene = planned.without_ground();
    let mut ready: HashMap<String, ReadyMesh3D> = HashMap::new();
    let mut failed = HashSet::new();
    for wanted in wanted.chunks(AT_ONCE) {
        let mut missing = BTreeMap::new();
        for at in wanted.iter().flat_map(|(key, _)| &planned.cells[key].roots) {
            models(Planned::entity(&scene, at), &mut |path| {
                if !ready.contains_key(path) && !failed.contains(path) {
                    missing.insert(path.to_owned(), None);
                }
            });
        }
        while !missing.is_empty() {
            let Some(cooks) = cooks.upgrade() else { return };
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
        let keys: Vec<_> = wanted.iter().map(|(key, _)| *key).collect();
        let proxies = cook_cells_with_models(&scene, &planned.plan, &keys, None, goes_on, &ready);
        if !goes_on() || tell.send((proxies, wanted.to_vec())).is_err() {
            return;
        }
        crate::answers::wake();
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use horizon::core::threading::WorkScheduler;

    use super::super::super::document::Document;
    use super::super::tests::{SCENE, planned};
    use super::*;

    fn names(names: &[&str]) -> HashSet<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn only_what_is_in_cells_can_be_left_out() {
        let (planned, _) = planned(SCENE, "");
        assert_eq!(planned.left_out(&HashSet::new()), names(&["Tower", "Rock"]));
        let near = planned.around(Vec2::new(900.0, 0.0));
        assert_eq!(planned.left_out(&near), names(&["Rock"]));
        assert_eq!(planned.cells_of(&["Rock".into(), "Crate".into()]).len(), 1);
        // What is in an area goes into cells by itself.
        let area = SCENE.replace("entity Tower {", "entity Harbor { position: (100, 0, 0), Area3D area {}, entity Tower {");
        let (area, _) = super::super::tests::planned(&area.replace("light {} } }", "light {} } } }"), "");
        assert_eq!(area.left_out(&HashSet::new()), names(&["Harbor/Tower", "Rock"]));
        assert_eq!(area.left_out(&area.around(Vec2::new(1000.0, 0.0))), names(&["Rock"]));
    }

    #[test]
    fn a_proxy_is_out_of_date_when_something_in_its_cell_changed() {
        let (before, _) = planned(SCENE, "");
        let mut part = Part::default();
        assert_eq!(part.stale(&before).len(), 2);
        part.cooked.extend(part.stale(&before));
        assert!(part.stale(&before).is_empty());
        let (after, _) = planned(&SCENE.replace("OmniLight3D light {}", "OmniLight3D light { range: 4 }"), "");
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
                let (news, _) = cells.tick(&document.path, Some(&spec), || (".".into(), vec![]));
                cells.tend(news, Vec2::ZERO, chosen.iter().map(|name| (*name).to_owned()).collect(), &cooks);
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
