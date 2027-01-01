//! A 3D document as a world the engine can draw. The engine's own parser and registry read it, so prefabs,
//! overrides and defaults mean here what they mean in the game. No script runs in it and nothing falls.

use std::any::TypeId;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{self, Cursor, Read};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use glam::Vec3;
use horizon::assets2d::{Assets2D, ComponentNames, ComponentSpec, EntitySpec, Registry, SceneAssets, SceneSpec, SpawnContext, SpawnReport, Transform3DSpec, project_layers};
use horizon::components3d::{
    Camera3D, DirectionalLight3D, Environment3D, EnvironmentVolume3D, FieldSet3D, FogVolume3D, Landscape3D, LightProbeVolume3D, Material3D,
    Mesh3D, NavMesh3D, OmniLight3D, PrototypeBlock3D, ReflectionProbe3D, SpotLight3D, Terrain3D, TerrainHole3D, TerrainLayer3D,
};
use horizon::content::{ContentSource, ContentStore, DiskSource};
use horizon::core::Color;
use horizon::core::diagnostics::SlowRender;
use horizon::nature::Weather;
use horizon::scene_view::LOADING;
use horizon::render3d::trial;
use horizon::scene3d::Meshes3D;
use horizon::scene3d::streaming::authored::show_sections;
use horizon::scene3d::streaming::landscape;
use horizon::terrain::Area;
use horizon::scene::{Component, ComponentId, EntityId, Spatial, Transform3D, World};

use super::cells::{AREA, GROUND, can_open, has};
use super::document::Document;
use crate::bridge::{DiagnosticItem, Severity};

/// The files of the project, with the text of the open document in place of what is on the disk.
struct Open {
    disk: DiskSource,
    /// The path as the source resolves it, and the text.
    text: Mutex<(String, Arc<str>)>,
}

impl Open {
    fn text_of(&self, path: &str) -> Option<Arc<str>> {
        let held = self.text.lock().unwrap_or_else(PoisonError::into_inner);
        (!held.0.is_empty() && self.disk.resolve_path(path) == held.0).then(|| held.1.clone())
    }
}

impl ContentSource for Open {
    fn open_read(&self, path: &str) -> io::Result<Box<dyn Read + Send>> {
        match self.text_of(path) {
            Some(text) => Ok(Box::new(Cursor::new(text.as_bytes().to_vec()))),
            None => self.disk.open_read(path),
        }
    }
    fn exists(&self, path: &str) -> bool {
        self.text_of(path).is_some() || self.disk.exists(path)
    }
    fn dir_exists(&self, path: &str) -> bool {
        self.disk.dir_exists(path)
    }
    fn enumerate_files(&self, directory: &str, pattern: &str, recursive: bool) -> Vec<String> {
        self.disk.enumerate_files(directory, pattern, recursive)
    }
    fn enumerate_dirs(&self, directory: &str) -> Vec<String> {
        self.disk.enumerate_dirs(directory)
    }
    fn resolve_path(&self, path: &str) -> String {
        self.disk.resolve_path(path)
    }
    fn disk_path(&self, path: &str) -> Option<PathBuf> {
        self.disk.disk_path(path)
    }
    fn source_id(&self) -> u64 {
        self.disk.source_id()
    }
    fn last_write_time_utc(&self, path: &str) -> Option<SystemTime> {
        self.disk.last_write_time_utc(path)
    }
}

/// A landscape is made again this long after the last change, not at every step of a slider.
const LAND_RESTS: Duration = Duration::from_millis(300);

/// Scenes that are larger than this on an axis are loaded in cells.
const LARGE: f32 = 1024.0;

/// An entity as it was last read, to see what an edit changed.
struct Node {
    id: EntityId,
    name: String,
    enabled: bool,
    /// Its tags, those of its prefab too.
    tags: Vec<String>,
    pose: Option<Transform3DSpec>,
    components: Vec<(ComponentSpec, Option<ComponentId>)>,
    children: Vec<Node>,
}

/// An entity of the scene as its files have it, for who shows what has no look of its own.
pub(super) struct Seen<'a> {
    pub id: EntityId,
    pub name: &'a str,
    node: &'a Node,
}

impl<'a> Seen<'a> {
    /// The kinds of its components, those of scripts too.
    pub fn kinds(&self) -> impl Iterator<Item = &'a str> + use<'a> {
        self.node.components.iter().map(|(spec, _)| &*spec.type_name)
    }

    /// What is written in the component of this kind, its prefab's fields included.
    pub fn fields(&self, kind: &str) -> Option<&'a ComponentSpec> {
        self.node.components.iter().map(|(spec, _)| spec).find(|spec| spec.type_name == kind)
    }

    pub fn is_leaf(&self) -> bool {
        self.node.children.is_empty()
    }

    pub fn tags(&self) -> &'a [String] {
        &self.node.tags
    }
}

/// Every node by the names from the root of the scene down, and how the document has it.
#[derive(Default)]
struct Paths {
    ids: HashMap<String, EntityId>,
    own: HashMap<EntityId, (Spatial, bool)>,
}

impl Paths {
    fn add(&mut self, before: &str, nodes: &[Node]) {
        for node in nodes {
            let path = format!("{before}{}", node.name);
            let pose = node.pose.map_or(Spatial::None, |pose| Spatial::D3(place(&pose)));
            self.own.insert(node.id, (pose, node.enabled));
            if !node.children.is_empty() {
                self.add(&format!("{path}/"), &node.children);
            }
            self.ids.entry(path).or_insert(node.id);
        }
    }
}

/// How the running game has something of the scene. What it doesn't say is as in the document.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Shown {
    pub pose: Option<Transform3D>,
    /// Off as well once the game has taken it away.
    pub enabled: Option<bool>,
}

/// The light to work in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Light {
    /// The scene's own. What has none gets the day's.
    #[default]
    Scene,
    Day,
    Evening,
}

/// What the environment of an entity is while it shows a preset.
pub(super) struct Own {
    id: EntityId,
    environment: Environment3D,
    weather: Weather,
}

/// Gives the layers the numbers that the project file at `root` gives them.
fn name_layers(registry: &mut Registry, root: &Path) {
    if let Ok(manifest) = std::fs::read_to_string(root.join("project.hor")) {
        registry.set_layers(project_layers(&manifest));
    }
}

struct Isolation {
    paths: Vec<Vec<String>>,
    entities: Vec<EntityId>,
    components: Vec<ComponentId>,
    counts: (usize, usize),
    hidden: Rc<HashSet<usize>>,
}

/// What the editor still needs to see a selection in context.
fn isolation_context(kind: TypeId) -> bool {
    [
        TypeId::of::<Camera3D>(), TypeId::of::<DirectionalLight3D>(), TypeId::of::<OmniLight3D>(), TypeId::of::<SpotLight3D>(),
        TypeId::of::<Environment3D>(), TypeId::of::<EnvironmentVolume3D>(), TypeId::of::<ReflectionProbe3D>(), TypeId::of::<LightProbeVolume3D>(),
        TypeId::of::<Landscape3D>(), TypeId::of::<Terrain3D>(), TypeId::of::<TerrainLayer3D>(), TypeId::of::<TerrainHole3D>(), TypeId::of::<Weather>(),
        TypeId::of::<NavMesh3D>(), TypeId::of::<FogVolume3D>(),
    ].contains(&kind)
}

pub(super) struct DocumentWorld3D {
    root: PathBuf,
    source: Arc<Open>,
    assets: Assets2D,
    registry: Registry,
    pub world: World,
    isolation: Option<Isolation>,
    /// When to look whether the scene has another landscape now.
    land_due: Option<Instant>,
    pub(super) landscape_edits: Option<horizon::scene3d::streaming::edits::Edits>,
    /// The sun and the sky have the daylight of a landscape.
    has_daylight: bool,
    /// What the document says, with its prefabs filled in, for who asks more of it than a world tells.
    pub spec: Option<Arc<SceneSpec>>,
    part: Arc<LoadedPart>,
    /// A large scene is only begun until somebody says what of it is left out.
    waits_for_part: bool,
    /// Another part of the scene is wanted than the one that is in the world.
    is_other_part: bool,
    nodes: Vec<Node>,
    /// The same by path, once a game asks for one, until the next reading.
    paths: Option<Paths>,
    revision: u64,
    /// The entity of each one in the document, and back.
    ids: Vec<Option<EntityId>>,
    indices: HashMap<EntityId, usize>,
    /// The entities that stand where the running game has them.
    followed: HashSet<EntityId>,
    /// Those that a drag has moved without a word in the document. The next reading puts them where that has them.
    loose: HashSet<EntityId>,
    sun: EntityId,
    sky: EntityId,
    light: Light,
    /// Entities that the last edit touched.
    #[cfg(test)]
    pub touched: usize,
    /// What could not be read, for the console.
    pub problems: Vec<String>,
    /// Why the whole document can't be read, as long as that is so. The world is what it was before.
    pub unreadable: Option<String>,
    /// Why some prefabs can't be read, as long as that is so. What uses them stands there without them.
    pub without: Vec<String>,
}

impl DocumentWorld3D {
    /// `root` is the folder that the document's references start from.
    pub fn new(root: &Path) -> Self {
        let source = Arc::new(Open {
            disk: DiskSource::with_root(root),
            text: Mutex::new((String::new(), "".into())),
        });
        let assets = Assets2D::new(Arc::new(ContentStore::new(source.clone())));
        let mut registry = Registry::standard();
        name_layers(&mut registry, root);
        let mut world = World::new();
        // Made first, because the first sun and the first sky are those that count.
        let mut place = |name: &str| {
            let id = world.spawn(name);
            world.set_spatial(id, Spatial::D3(Transform3D::default()));
            id
        };
        let (sun, sky) = (place("editor sun"), place("editor sky"));
        world.add(sun, DirectionalLight3D::default());
        world.add(sky, Environment3D::default());
        let mut it = Self {
            root: root.to_path_buf(),
            source,
            assets,
            registry,
            world,
            isolation: None,
            land_due: None,
            landscape_edits: None,
            has_daylight: false,
            spec: None,
            part: Arc::default(),
            waits_for_part: false,
            is_other_part: false,
            nodes: vec![],
            paths: None,
            revision: 0,
            ids: vec![],
            indices: HashMap::new(),
            followed: HashSet::new(),
            loose: HashSet::new(),
            sun,
            sky,
            light: Light::Scene,
            #[cfg(test)]
            touched: 0,
            problems: vec![],
            unreadable: None,
            without: vec![],
        };
        it.shine();
        it
    }

    /// The document is read again with these prefabs as they are now, and with the project's layers if those changed.
    pub fn files_changed(&mut self, prefabs: &[PathBuf], layers: bool) {
        for path in prefabs {
            self.assets.invalidate(&self.source.resolve_path(&path.to_string_lossy()));
        }
        if layers {
            let before = self.registry.layers().to_vec();
            name_layers(&mut self.registry, &self.root);
            if before != self.registry.layers() {
                // What stands there has the numbers of the old layers.
                self.take_all_away();
            } else if prefabs.is_empty() {
                return;
            }
        }
        self.revision = 0;
    }

    fn take_all_away(&mut self) {
        for node in self.nodes.drain(..) {
            self.world.destroy(node.id);
        }
        self.followed.clear();
        self.ids.clear();
        self.indices.clear();
    }

    /// Places an editor preview in the view's world without editing its document.
    pub(super) fn preview_prefab(&mut self, file: &str) -> Result<EntityId, String> {
        let prefab = self.assets.prefab_spec(file, None).map_err(|why| why.to_string())?;
        let (id, report) = prefab.instantiate(&mut self.world, None, &self.registry, &Default::default());
        if !report.is_clean() {
            self.world.destroy(id);
            let error = report.failures.first().map_or("Some prefab components could not be loaded", |(_, _, why)| why.as_str());
            return Err(error.to_owned());
        }
        horizon::components3d::prepare_buildings(&mut self.world);
        Ok(id)
    }

    /// Has only this part of the scene in the world. Somebody chooses that for a large scene, see [`Self::wait_for_part`].
    pub fn load_part(&mut self, part: LoadedPart) {
        let was_waiting = std::mem::take(&mut self.waits_for_part);
        if was_waiting || *self.part != part {
            self.part = Arc::new(part);
            self.is_other_part = true;
        }
    }

    /// Somebody will say what of this scene is left out, and until then a large one has only its light and its cameras.
    pub fn wait_for_part(&mut self) {
        self.waits_for_part |= self.spec.is_none();
    }

    pub(super) fn document_includes(&self, path: &Path) -> Vec<String> {
        let root = self.source.disk.root();
        self.assets.document_dependencies(&path.to_string_lossy()).into_iter().filter_map(|file| {
            Path::new(&file).strip_prefix(&root).ok().map(|path| path.to_string_lossy().replace('\\', "/"))
        }).collect()
    }

    /// Brings the world to what the document says. Whether anything was done.
    pub fn read(&mut self, document: &Document) -> bool {
        if self.revision == document.revision() {
            return std::mem::take(&mut self.is_other_part) && self.show_part(document);
        }
        let _slow = SlowRender::scope("the world of a scene", "follow its text");
        self.revision = document.revision();
        self.paths = None;
        let path = self.source.resolve_path(&document.path.to_string_lossy());
        let stale = {
            let mut held = self.source.text.lock().unwrap_or_else(PoisonError::into_inner);
            let before = std::mem::replace(&mut *held, (path.clone(), document.source.as_str().into()));
            before.0
        };
        if !stale.is_empty() && stale != path {
            self.assets.invalidate(&stale);
        }
        self.assets.invalidate(&path);
        let resolved = {
            let _slow = SlowRender::scope("scene assets and prefabs", "resolve");
            self.assets.entities_there_are(&path)
        };
        let entities = match resolved {
            Ok((entities, mut without)) => {
                // Inside of the project everybody knows where that is.
                let root = format!("{}/", self.root.to_string_lossy().replace('\\', "/"));
                without.iter_mut().for_each(|why| *why = why.replace('\\', "/").replace(&root, ""));
                // Said once, not after each edit of the scene.
                let news = without.iter().filter(|why| !self.without.contains(why));
                self.problems.extend(news.cloned());
                self.without = without;
                entities
            }
            // Half of an edit. What was read last stays on show.
            Err(error) => {
                let why = error.to_string();
                self.unreadable = Some(why.clone());
                self.problems.push(why);
                return false;
            }
        };
        self.unreadable = None;
        self.waits_for_part &= is_large(&entities);
        self.spec = Some(Arc::new(SceneSpec { name: String::new(), scene_type: "Scene3D".to_owned(), properties: vec![], entities }));
        self.show_part(document)
    }

    /// Brings the world to what was read last, without what is left out.
    fn show_part(&mut self, document: &Document) -> bool {
        let paths = self.clear_isolation();
        let shown = self.show_world_part(document);
        if let Some(paths) = paths {
            self.isolate(document, paths);
        }
        shown
    }

    fn show_world_part(&mut self, document: &Document) -> bool {
        let Some(spec) = self.spec.clone() else { return false };
        self.is_other_part = false;
        self.paths = None;
        let is_in = |spec: &&EntitySpec| {
            if self.waits_for_part { is_wide(spec) } else { !self.part.left_out.contains(&spec.name) }
        };
        let mut edit = Apply {
            world: &mut self.world,
            registry: &self.registry,
            loose: std::mem::take(&mut self.loose),
            left_out: &self.part.left_out,
            ctx: SpawnContext::new(None),
            report: SpawnReport::default(),
            touched: 0,
        };
        {
            let _slow = SlowRender::scope("resolved scene entities", "apply to the world");
            edit.level(None, &mut self.nodes, &mut spec.entities.iter().filter(is_in));
        }
        let _slow = SlowRender::scope("scene parts, links and lighting", "refresh");
        let part = self.part.clone();
        cut_grounds(edit.world, &self.nodes, &part);
        horizon::components3d::prepare_buildings(edit.world);
        #[cfg(test)]
        {
            self.touched = edit.touched;
        }
        let failures = edit.report.failures;
        self.problems.extend(failures.into_iter().map(|(entity, what, why)| format!("{entity}, {what}: {why}")));
        let had_landscape = landscape::is_started(&self.world);
        if landscape::wanted(&self.world).is_some() {
            self.land_due = Some(Instant::now() + if had_landscape { LAND_RESTS } else { Duration::ZERO });
        } else {
            self.land_due = None;
            self.landscape_edits = None;
            landscape::stop(&mut self.world);
            // Its daylight goes with it.
            if std::mem::take(&mut self.has_daylight) {
                self.take_all_away();
                return self.show_part(document);
            }
        }
        self.link(document);
        self.shine();
        true
    }

    /// Shows the landscape of the scene as the engine does, and goes on with one that is loading. Call it before the world is
    /// drawn. The answer is in how many seconds that has to be again.
    pub fn show_landscape(&mut self, meshes: &Meshes3D, document: &Document) -> Option<f32> {
        self.load_landscape(meshes, document, true)
    }

    /// Reads the same landscape for an agent without changing renderer settings in the editor.
    pub(super) fn load_landscape(&mut self, meshes: &Meshes3D, document: &Document, draws: bool) -> Option<f32> {
        let now = Instant::now();
        if self.land_due.is_some_and(|due| due <= now) {
            self.land_due = None;
            let path = self.source.text.lock().unwrap_or_else(PoisonError::into_inner).0.clone();
            let scope = SceneAssets::new(&self.assets, &path);
            let edits = landscape::wanted(&self.world).filter(|landscape| !landscape.edits.is_empty()).map(|landscape| {
                let path = landscape.edits.as_str();
                document.landscapes.get(path).cloned().map_or_else(|| {
                    horizon::scene3d::streaming::edits::Edits::open_shared(scope.assets().store(), path)
                        .map_err(|why| format!("Can't read landscape edits in {path}: {why}"))
                }, Ok)
            }).transpose();
            self.landscape_edits = edits.as_ref().ok().cloned().flatten();
            match edits.and_then(|edits| landscape::start_with_edits(&mut self.world, &self.registry, &scope, edits.as_ref())) {
                Ok(_) => self.light_landscape(),
                Err(why) => {
                    landscape::stop(&mut self.world);
                    self.problems.push(why);
                }
            }
            if let Some(warning) = landscape::take_warning(&mut self.world) {
                self.problems.push(warning);
            }
        }
        // The models of a landscape are cooked for it, so this comes before anybody asks for them.
        if draws {
            trial::landscape(landscape::is_started(&self.world));
        }
        landscape::provide(&mut self.world, meshes);
        let loads = landscape::waits(&self.world).then_some(LOADING);
        loads.or(self.land_due.map(|due| due.saturating_duration_since(now).as_secs_f32()))
    }

    /// Whether the landscape of the scene isn't there yet.
    pub fn waits_for_landscape(&self) -> bool {
        self.land_due.is_some() || landscape::waits(&self.world)
    }

    /// Gives a landscape the daylight that it has in the game, as far as the scene doesn't say another.
    fn light_landscape(&mut self) {
        if let Some(spec) = self.spec.as_ref().filter(|_| landscape::is_started(&self.world)) {
            Environment3D::streamed_scene_daylight(&mut self.world, spec);
            self.has_daylight = true;
        }
    }

    /// What of the document at `path` can't be read, as the list of problems has it.
    pub fn faults(&self, path: &Path) -> Vec<DiagnosticItem> {
        let own = self.unreadable.iter().map(|why| (why, true));
        let whys = own.chain(self.without.iter().map(|why| (why, false)));
        whys.map(|(why, own)| {
            let (file, line, column, message) = match placed(why) {
                Some((Some(file), line, column, message)) if !own => (self.root.join(file), line - 1, column - 1, message),
                Some((_, line, column, message)) => (path.to_owned(), line - 1, column - 1, message),
                None => (path.to_owned(), 0, 0, &**why),
            };
            DiagnosticItem { path: file, line, column, length: 0, message: message.to_owned(), severity: Severity::Error, source: String::new() }
        }).chain(self.world.query::<horizon::components3d::FloorPlan3D>().flat_map(|(id, _)| {
            let plan_fault = horizon::components3d::invalid_plan(&self.world, id);
            let openings = horizon::components3d::invalid_openings(&self.world, id);
            plan_fault.into_iter().map(move |fault| (id, fault.to_owned())).chain(openings).map(|(entity, fault)| {
                let name = self.world.entity(entity).map_or("Floor plan", |entity| entity.name.as_str());
                DiagnosticItem { path: path.to_owned(), line: 0, column: 0, length: 0, message: format!("{name}, {fault}"),
                    severity: Severity::Warning, source: "Floor plan".into() }
            })
        })).collect()
    }

    /// Finds the entity that each one of the document became. A parent stands before its children there.
    fn link(&mut self, document: &Document) {
        // A level may have thousands, so none of them is searched. The first of a name counts.
        let by_name = |level: &'_ [Node]| -> HashMap<_, _> {
            level.iter().enumerate().rev().map(|(at, node)| (node.name.clone(), at)).collect()
        };
        let roots = by_name(&self.nodes);
        let mut below: HashMap<usize, HashMap<String, usize>> = HashMap::new();
        let mut nodes: Vec<Option<&Node>> = Vec::with_capacity(document.entities.len());
        for entity in &document.entities {
            nodes.push(match entity.parent {
                None => roots.get(&entity.name).map(|at| &self.nodes[*at]),
                Some(parent) => nodes[parent].and_then(|above| {
                    let level = below.entry(parent).or_insert_with(|| by_name(&above.children));
                    level.get(&entity.name).map(|at| &above.children[*at])
                }),
            });
        }
        self.ids.clear();
        self.ids.extend(nodes.iter().map(|node| node.map(|node| node.id)));
        self.indices.clear();
        self.indices.extend(self.ids.iter().enumerate().filter_map(|(at, id)| Some(((*id)?, at))));
    }

    /// Shows what the running game has moved or taken away as the game has it, by the names from the root of the scene
    /// down, and everything else as the document has it. The dragged entities in `held` follow the hand.
    pub fn follow(&mut self, game: &BTreeMap<String, Shown>, held: &[usize]) {
        let held: HashSet<_> = held.iter().filter_map(|index| self.id_of(*index)).collect();
        let before = std::mem::take(&mut self.followed);
        if game.is_empty() && before.is_empty() {
            return;
        }
        let paths = self.paths.take().unwrap_or_else(|| {
            let mut paths = Paths::default();
            paths.add("", &self.nodes);
            paths
        });
        for (path, shown) in game {
            let Some(id) = paths.ids.get(path).copied().filter(|id| !held.contains(id)) else { continue };
            let (pose, enabled) = paths.own[&id];
            self.followed.insert(id);
            self.show(id, shown.pose.map_or(pose, Spatial::D3), shown.enabled.unwrap_or(enabled));
        }
        for id in before {
            if !held.contains(&id) && !self.followed.contains(&id)
                && let Some((pose, enabled)) = paths.own.get(&id).copied()
            {
                self.show(id, pose, enabled);
            }
        }
        self.paths = Some(paths);
    }

    fn show(&mut self, id: EntityId, pose: Spatial, enabled: bool) {
        if self.world.spatial(id) != Some(pose) {
            self.world.set_spatial(id, pose);
        }
        if self.world.entity(id).is_some_and(|entity| entity.enabled != enabled) {
            self.world.set_entity_enabled(id, enabled);
        }
    }

    /// Shows entities of the document at other places, seen from their parents, while they are dragged. The text of a
    /// large scene isn't written and read again for every step of the pointer then.
    pub fn show_at(&mut self, places: impl IntoIterator<Item = (usize, Transform3D)>) {
        for (index, pose) in places {
            if let Some(id) = self.id_of(index) {
                self.loose.insert(id);
                self.world.set_spatial(id, Spatial::D3(pose));
            }
        }
    }

    /// Reads the document again the next time, also when it is still the same.
    pub fn read_again(&mut self) {
        self.revision = 0;
    }

    /// Whether it shows the document as it is now, so that the two count the same way.
    pub fn is_up_to_date(&self, document: &Document) -> bool {
        self.revision == document.revision()
    }

    pub fn id_of(&self, index: usize) -> Option<EntityId> {
        *self.ids.get(index)?
    }

    /// The components in the world of those that an entity of the document has, in the same order. `None` for one that isn't there, such as
    /// a script, or as long as the world doesn't show the document as it is now.
    pub fn components_of(&self, document: &Document, index: usize) -> Vec<Option<ComponentId>> {
        fn find(nodes: &[Node], id: EntityId) -> Option<&Node> {
            nodes.iter().find_map(|node| if node.id == id { Some(node) } else { find(&node.children, id) })
        }
        let node = self.id_of(index).filter(|_| self.is_up_to_date(document)).and_then(|id| find(&self.nodes, id));
        let known = |name: &str| node?.components.iter().find(|(spec, _)| spec.name == name)?.1;
        document.entities[index].components.iter().map(|component| known(&component.name)).collect()
    }

    /// Lets the environment of an entity look like a preset. The document knows nothing of that, so whoever does it gives back
    /// what the environment was, see [`Self::take_off`].
    pub fn put_on(&mut self, index: usize, preset: &FieldSet3D) -> Option<Own> {
        let id = self.id_of(index)?;
        let environment = self.world.get::<Environment3D>(id)?.clone();
        // One that isn't there yet is one without wind and clouds.
        let own = Own { id, environment, weather: self.world.get::<Weather>(id).cloned().unwrap_or_default() };
        for (field, value) in &preset.fields {
            // The engine's reader has looked at all of them.
            _ = self.registry.set_property(&mut self.world, id, "Horizon.Rendering.Environment3D", field, value);
        }
        Some(own)
    }

    pub fn take_off(&mut self, own: Own) {
        if let Some(now) = self.world.get_mut::<Environment3D>(own.id) {
            *now = own.environment;
        }
        if let Some(now) = self.world.get_mut::<Weather>(own.id) {
            *now = own.weather;
        }
    }

    /// Whether it stands in the document itself, and doesn't come from a prefab.
    pub fn is_of_the_document(&self, id: EntityId) -> bool {
        self.indices.contains_key(&id)
    }

    /// Which entity of the document this is, or is a part of: what comes from a prefab stands for its instance.
    pub fn index_of(&self, mut id: EntityId) -> Option<usize> {
        loop {
            if let Some(index) = self.indices.get(&id) {
                return Some(*index);
            }
            id = self.world.parent_of(id)??;
        }
    }

    /// An entity of the document and everything below it, prefabs included.
    pub fn family(&self, index: usize) -> Vec<EntityId> {
        let mut family: Vec<_> = self.id_of(index).into_iter().collect();
        let mut at = 0;
        while let Some(id) = family.get(at).copied() {
            family.extend_from_slice(self.world.children_of(id).unwrap_or_default());
            at += 1;
        }
        family
    }

    /// Leaves only these entities and their children active in the editor's world.
    pub fn isolate(&mut self, document: &Document, paths: Vec<Vec<String>>) {
        self.clear_isolation();
        horizon::components3d::prepare_buildings(&mut self.world);
        horizon::components3d::show_buildings(&mut self.world);
        let numbered = super::pipeline::numbered_paths(document);
        let wanted: HashSet<_> = paths.iter().collect();
        let mut kept_paths = Vec::new();
        let mut kept = HashSet::new();
        for (index, path) in numbered.into_iter().enumerate().filter(|(_, path)| wanted.contains(path)) {
            let family = self.family(index);
            if !family.is_empty() {
                kept_paths.push(path);
                kept.extend(family);
            }
        }
        if kept.is_empty() {
            return;
        }
        let mut ids = Vec::new();
        self.each(&mut |node| ids.push(node.id));
        let context: HashSet<_> = ids.iter().copied().filter(|id| {
            self.world.entity(*id).is_some_and(|entity| entity.component_infos().any(|info| info.enabled && isolation_context(info.type_id)))
        }).collect();
        let mut parents = HashSet::new();
        for id in kept.union(&context) {
            let mut above = self.world.parent_of(*id).flatten();
            while let Some(id) = above.filter(|id| !kept.contains(id) && parents.insert(*id)) {
                above = self.world.parent_of(id).flatten();
            }
        }
        let hidden = ids.iter().filter(|id| !kept.contains(id) && !context.contains(id)).filter_map(|id| self.indices.get(id).copied()).collect();
        let mut entities = Vec::new();
        let mut components = Vec::new();
        for id in ids.into_iter().filter(|id| !kept.contains(id)) {
            if parents.contains(&id) || context.contains(&id) {
                if let Some(entity) = self.world.entity(id) {
                    // Painted terrain can use the block or mesh on its own entity as its receiving surface.
                    let has_terrain = entity.enabled_components::<Terrain3D>().next().is_some();
                    use horizon::components3d::{BlockMesh3D, FloorPlan3D, Path3D, building_section};
                    let building = building_section(&self.world, id);
                    let plan_data = [TypeId::of::<BlockMesh3D>(), TypeId::of::<FloorPlan3D>(), TypeId::of::<Path3D>()];
                    let is_plan_data = |kind| building.is_some() && plan_data.contains(&kind);
                    let is_surface = |info: &horizon::scene::ComponentInfo| {
                        has_terrain && (building == Some(info.id)
                            || [TypeId::of::<Mesh3D>(), TypeId::of::<PrototypeBlock3D>(), TypeId::of::<Material3D>()].contains(&info.type_id))
                    };
                    components.extend(entity.component_infos()
                        .filter(|info| info.enabled && !isolation_context(info.type_id) && !is_plan_data(info.type_id) && !is_surface(info))
                        .map(|info| info.id));
                }
            } else if self.world.parent_of(id).flatten().is_none_or(|parent| kept.contains(&parent) || parents.contains(&parent) || context.contains(&parent))
                && self.world.entity(id).is_some_and(|entity| entity.enabled)
            {
                // Switching off the root of an excluded subtree hides its children too.
                entities.push(id);
            }
        }
        for &id in &components {
            self.world.set_enabled(id, false);
        }
        for &id in &entities {
            self.world.set_entity_enabled(id, false);
        }
        if landscape::wanted(&self.world).is_none() {
            self.land_due = None;
            if landscape::is_started(&self.world) {
                landscape::stop(&mut self.world);
            }
        }
        let counts = (kept.iter().filter(|id| self.indices.contains_key(*id)).count(), document.entities.len());
        self.isolation = Some(Isolation { paths: kept_paths, entities, components, counts, hidden: Rc::new(hidden) });
    }

    pub fn isolation_counts(&self) -> Option<(usize, usize)> {
        self.isolation.as_ref().map(|isolation| isolation.counts)
    }

    pub fn isolated_out(&self) -> Option<&Rc<HashSet<usize>>> {
        self.isolation.as_ref().map(|isolation| &isolation.hidden)
    }

    pub fn clear_isolation(&mut self) -> Option<Vec<Vec<String>>> {
        let isolation = self.isolation.take()?;
        for id in isolation.components {
            self.world.set_enabled(id, true);
        }
        for id in isolation.entities {
            self.world.set_entity_enabled(id, true);
        }
        if !landscape::is_started(&self.world) && landscape::wanted(&self.world).is_some() {
            self.land_due = Some(Instant::now());
        }
        Some(isolation.paths)
    }

    pub fn light(&self) -> Light {
        self.light
    }

    pub fn set_light(&mut self, light: Light) {
        self.light = light;
        self.shine();
    }

    /// Whether an entity is one of the scene, and not the editor's own light, and not switched off.
    fn is_there(&self, id: EntityId) -> bool {
        ![self.sun, self.sky].contains(&id) && self.world.hierarchy_enabled(id)
    }

    /// Every entity in the order of the document, what comes from prefabs with them.
    pub fn each<'a>(&'a self, see: &mut dyn FnMut(Seen<'a>)) {
        fn level<'a>(nodes: &'a [Node], see: &mut dyn FnMut(Seen<'a>)) {
            for node in nodes {
                see(Seen { id: node.id, name: &node.name, node });
                level(&node.children, see);
            }
        }
        level(&self.nodes, see);
    }

    /// Whether nothing of the document stands in the world.
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Whether the scene, prefabs included, has any light of its own. Without one a game is black.
    pub fn has_light(&self) -> bool {
        let there = |id: EntityId| self.is_there(id);
        self.has::<Environment3D>(&there)
            || self.has::<DirectionalLight3D>(&there)
            || self.has::<OmniLight3D>(&there)
            || self.has::<SpotLight3D>(&there)
    }

    /// Switches the editor's own light on where it is wanted, or where the scene has none.
    fn shine(&mut self) {
        let there = |id: EntityId| self.is_there(id);
        let sky = self.has::<Environment3D>(&there);
        let lit = self.has_light();
        // How the scene is drawn stays its own under any light.
        let own = self.world.query::<Environment3D>().find(|(id, _)| there(*id)).map(|(_, own)| own.clone());
        let own = own.unwrap_or_default();
        let (sun, sky) = match self.light {
            Light::Scene => (!lit, !sky),
            _ => (true, true),
        };
        let evening = self.light == Light::Evening;
        let (tilt, color, illuminance) = if evening {
            (-7.0, Color::rgb8(255, 176, 112), 9_000.0)
        } else {
            (-48.0, Color::rgb8(255, 244, 228), 90_000.0)
        };
        let pose = Transform3D {
            rotation: Transform3D::rotation_from_euler(Vec3::new(tilt, 38.0, 0.0)),
            ..Transform3D::default()
        };
        self.world.set_spatial(self.sun, Spatial::D3(pose));
        if let Some(light) = self.world.get_mut::<DirectionalLight3D>(self.sun) {
            (light.color, light.illuminance) = (color, illuminance);
        }
        if let Some(sky) = self.world.get_mut::<Environment3D>(self.sky) {
            *sky = Environment3D {
                quality: own.quality,
                shadows: own.shadows,
                textures: own.textures,
                foliage: own.foliage,
                foliage_amount: own.foliage_amount,
                upscaling: own.upscaling,
                ray_reconstruction: own.ray_reconstruction,
                dlss_model: own.dlss_model,
                ray_model: own.ray_model,
                nis_sharpness: own.nis_sharpness,
                dynamic_vibrance: own.dynamic_vibrance,
                saturation_boost: own.saturation_boost,
                ambient_occlusion: own.ambient_occlusion,
                contact_shadows: own.contact_shadows,
                ray_shadows: own.ray_shadows,
                ray_local_shadows: own.ray_local_shadows,
                ray_occlusion: own.ray_occlusion,
                ray_reflections: own.ray_reflections,
                rtxgi: own.rtxgi,
                ray_distance: own.ray_distance,
                ray_geometry_mib: own.ray_geometry_mib,
                ray_cache_mib: own.ray_cache_mib,
                ray_history: own.ray_history,
                ray_scene_scale: own.ray_scene_scale,
                antialiasing: own.antialiasing,
                reflections: own.reflections,
                lod_error: own.lod_error,
                triangle_budget: own.triangle_budget,
                lod_distance: own.lod_distance,
                ..Environment3D::default()
            };
        }
        self.world.set_entity_enabled(self.sun, sun);
        self.world.set_entity_enabled(self.sky, sky);
        self.light_landscape();
    }

    fn has<T: Component>(&self, there: &impl Fn(EntityId) -> bool) -> bool {
        self.world.query::<T>().any(|(id, _)| there(id))
    }
}

/// One reading on its way into the world.
struct Apply<'a> {
    world: &'a mut World,
    registry: &'a Registry,
    loose: HashSet<EntityId>,
    left_out: &'a HashSet<String>,
    ctx: SpawnContext<'a>,
    report: SpawnReport,
    touched: usize,
}

impl Apply<'_> {
    /// Makes the entities of a level those that `wanted` has. Names are its keys, as in the document.
    fn level(&mut self, parent: Option<EntityId>, nodes: &mut Vec<Node>, wanted: &mut dyn Iterator<Item = &EntitySpec>) {
        let mut old: Vec<Option<Node>> = std::mem::take(nodes).into_iter().map(Some).collect();
        nodes.reserve(wanted.size_hint().0);
        // Mostly nothing moved, and then the next one is the one that is looked for. Where that isn't so, all of them are put
        // down by name, the first of a name last.
        let mut next = 0;
        let mut names: Option<HashMap<String, Vec<usize>>> = None;
        for (at, spec) in wanted.enumerate() {
            let is_it = |node: &Option<Node>| node.as_ref().is_some_and(|node| node.name == spec.name);
            let found = if old.get(next).is_some_and(is_it) {
                Some(next)
            } else if old.is_empty() {
                None
            } else {
                let names = names.get_or_insert_with(|| {
                    let mut names: HashMap<String, Vec<usize>> = HashMap::new();
                    for (at, node) in old.iter().enumerate().rev() {
                        if let Some(node) = node {
                            names.entry(node.name.clone()).or_default().push(at);
                        }
                    }
                    names
                });
                let places = names.get_mut(&spec.name);
                places.and_then(|places| std::iter::from_fn(|| places.pop()).find(|at| old[*at].is_some()))
            };
            if let Some(found) = found {
                next = found + 1;
            }
            let mut node = match found.and_then(|found| old[found].take()) {
                Some(node) => node,
                None => self.make(parent, spec),
            };
            self.entity(&mut node, spec);
            let left_out = if parent.is_none() && !self.left_out.is_empty() && can_open(spec) { Some(self.left_out) } else { None };
            let is_in = |inner: &&EntitySpec| left_out.is_none_or(|names| !names.contains(&in_area(&spec.name, &inner.name)));
            self.level(Some(node.id), &mut node.children, &mut spec.children.iter().filter(is_in));
            debug_assert_eq!(nodes.len(), at);
            nodes.push(node);
        }
        for gone in old.into_iter().flatten() {
            self.touched += 1;
            self.world.destroy(gone.id);
        }
    }

    fn make(&mut self, parent: Option<EntityId>, spec: &EntitySpec) -> Node {
        let id = match parent {
            Some(parent) => self.world.spawn_child(parent, spec.name.clone()),
            None => Ok(self.world.spawn(spec.name.clone())),
        };
        let id = id.unwrap_or_else(|_| self.world.spawn(spec.name.clone()));
        self.world.set_spatial(id, Spatial::None);
        Node { id, name: spec.name.clone(), enabled: true, tags: vec![], pose: None, components: vec![], children: vec![] }
    }

    fn entity(&mut self, node: &mut Node, spec: &EntitySpec) {
        let mut touched = false;
        if node.pose != spec.transform3d || !self.loose.is_empty() && self.loose.contains(&node.id) {
            node.pose = spec.transform3d;
            let pose = spec.transform3d.map_or(Spatial::None, |pose| Spatial::D3(place(&pose)));
            self.world.set_spatial(node.id, pose);
            touched = true;
        }
        node.tags.clone_from(&spec.tags);
        if node.enabled != spec.enabled {
            node.enabled = spec.enabled;
            self.world.set_entity_enabled(node.id, spec.enabled);
            touched = true;
        }
        if !node.components.iter().map(|(old, _)| old).eq(&spec.components) {
            self.components(node, spec);
            touched = true;
        }
        self.touched += usize::from(touched);
    }

    fn components(&mut self, node: &mut Node, spec: &EntitySpec) {
        let mut old = std::mem::take(&mut node.components);
        for wanted in &spec.components {
            let same = |(old, _): &(ComponentSpec, _)| old.name == wanted.name && old.type_name == wanted.type_name;
            let was = old.iter().position(same).map(|at| old.remove(at));
            let id = match was {
                Some((was, id)) if was == *wanted => id,
                // Changed where it is, so that what is drawn keeps its place and plants stay where they stand.
                Some((was, Some(id))) if self.change(id, wanted, !keeps_fields(&was, wanted)) => Some(id),
                was => {
                    if let Some((_, Some(id))) = was {
                        self.world.remove(id);
                    }
                    self.add(node.id, wanted)
                }
            };
            node.components.push((wanted.clone(), id));
        }
        for (_, id) in old {
            if let Some(id) = id {
                self.world.remove(id);
            }
        }
        self.names(node);
    }

    /// The layers of a ground go by the names that they have in the document, so a road finds the one that it is painted with.
    fn names(&mut self, node: &Node) {
        let is_layer = |spec: &ComponentSpec| spec.type_name.rsplit('.').next() == Some("TerrainLayer3D");
        let known = self.world.get::<ComponentNames>(node.id);
        if known.is_none() && !node.components.iter().any(|(spec, _)| is_layer(spec)) {
            return;
        }
        // In the order of the world, where one that was made anew comes last.
        let ids = self.world.entity(node.id).into_iter().flat_map(|entity| entity.component_ids());
        let layers = ids.filter_map(|id| node.components.iter().find(|(spec, own)| *own == Some(id) && is_layer(spec)));
        let entries: Vec<_> = layers.map(|(spec, _)| (spec.name.clone(), spec.type_name.clone())).collect();
        if known.is_some_and(|known| known.entries == entries) {
            return;
        }
        match self.world.get_mut::<ComponentNames>(node.id) {
            Some(known) => known.entries = entries,
            None => {
                self.world.add(node.id, ComponentNames { entries });
            }
        }
    }

    /// Gives a component what is written now. A field that went away needs its default again, and then it is `anew`.
    fn change(&mut self, id: ComponentId, wanted: &ComponentSpec, anew: bool) -> bool {
        let (kind, fields) = (&wanted.type_name, &wanted.properties);
        self.registry.update_component(self.world, id, &mut self.ctx, kind, fields, anew, &mut self.report)
    }

    /// `None` for what the engine doesn't know, such as a script, which has no part in this world.
    fn add(&mut self, entity: EntityId, spec: &ComponentSpec) -> Option<ComponentId> {
        if !self.registry.is_registered(&spec.type_name) {
            return None;
        }
        let count = |world: &World| world.entity(entity).map_or(0, |entity| entity.component_ids().count());
        let before = count(self.world);
        self.registry.add_component(
            self.world,
            entity,
            &mut self.ctx,
            &spec.type_name,
            &spec.properties,
            &mut self.report,
        );
        if count(self.world) == before {
            return None;
        }
        self.world.entity(entity)?.component_ids().last()
    }
}

/// What of a large scene is in the world. Entities go by their names at the root of the scene, or [in an area](in_area).
#[derive(Debug, Default, PartialEq)]
pub(super) struct LoadedPart {
    /// The entities that aren't in the world, since somebody works on another part of the scene.
    pub left_out: HashSet<String>,
    /// What is drawn of each terrain. One that isn't here is drawn as a whole.
    pub grounds: HashMap<String, Vec<Area>>,
}

/// Has only the loaded sections of every terrain drawn. Its entity and its heights are there as a whole, so that it can be sculpted.
fn cut_grounds(world: &mut World, nodes: &[Node], part: &LoadedPart) {
    let is = |node: &Node, kind: &str| node.components.iter().any(|(spec, _)| spec.type_name == kind);
    for node in nodes {
        if is(node, GROUND) {
            show_sections(world, node.id, part.grounds.get(&node.name).cloned());
        }
        if is(node, AREA) {
            for inner in node.children.iter().filter(|inner| is(inner, GROUND)) {
                show_sections(world, inner.id, part.grounds.get(&in_area(&node.name, &inner.name)).cloned());
            }
        }
    }
}

/// How something in the area of an entity is called in a [`LoadedPart`].
pub(super) fn in_area(area: &str, name: &str) -> String {
    format!("{area}/{name}")
}

/// Whether a scene may be one that is loaded in cells. The engine says that for certain, and takes longer.
fn is_large(entities: &[EntitySpec]) -> bool {
    let place = |entity: &EntitySpec| entity.transform3d?.position;
    let places = entities.iter().flat_map(|entity| {
        let at = place(entity);
        let inner = entity.children.iter().filter(|_| can_open(entity)).filter_map(place);
        inner.map(move |inner| at.unwrap_or_default() + inner).chain(at)
    });
    let ends = places.fold([Vec3::INFINITY, Vec3::NEG_INFINITY], |[low, high], place| [low.min(place), high.max(place)]);
    let size = ends[1] - ends[0];
    size.x > LARGE || size.z > LARGE
}

/// Whether an entity is about all of the scene and not about a place in it. A terrain and an area lie in many places, of which only
/// some are loaded.
fn is_wide(entity: &EntitySpec) -> bool {
    if has(entity, GROUND) || can_open(entity) {
        return false;
    }
    entity.transform3d.is_none() || ["DirectionalLight3D", "Environment3D", "Camera3D"].iter().any(|kind| has(entity, kind))
}

pub(super) fn place(pose: &Transform3DSpec) -> Transform3D {
    Transform3D {
        position: pose.position.unwrap_or(Vec3::ZERO),
        rotation: Transform3D::rotation_from_euler(pose.rotation.unwrap_or(Vec3::ZERO)),
        scale: pose.scale.unwrap_or(Vec3::ONE),
    }
}

fn keeps_fields(old: &ComponentSpec, new: &ComponentSpec) -> bool {
    old.properties.iter().all(|(key, _)| new.properties.iter().any(|(other, _)| other == key))
}

/// The parts of `'a.scene.hor' is not a usable scene: 3:5: what is wrong`, the line and column counted from 1. Of several
/// files the one named last before the place is meant.
fn placed(why: &str) -> Option<(Option<&str>, usize, usize, &str)> {
    let mut end = 0;
    for word in why.split_inclusive(' ') {
        let start = end;
        end += word.len();
        let place = word.strip_suffix(": ").and_then(|place| place.split_once(':'));
        let Some((Ok(line), Ok(column))) = place.map(|(line, column)| (line.parse(), column.parse())) else { continue };
        if line == 0 || column == 0 {
            continue;
        }
        let file = why[..start].rsplit('\'').find(|part| part.ends_with(".hor"));
        return Some((file, line, column, &why[end..]));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use horizon::components3d::{PrototypeBlock3D, Quality3D};
    use horizon::render3d::nanite::gpu::INSTANCE_VISIBLE;
    use horizon::scene3d::{Extractor3D, ViewRequest3D};

    fn room(blocks: usize) -> String {
        let mut text = String::from("scene 3d\nentity Hall {\n");
        for i in 0..blocks {
            text += &format!(
                "  entity Block{i} {{\n    position: ({i}, 0.5, 0),\n    PrototypeBlock3D block {{ shape: box, size: (0.8, 1, 0.8), material: \"orange\" }},\n  }},\n"
            );
        }
        text + "}\n"
    }

    fn open(text: String) -> (DocumentWorld3D, Document) {
        let root = std::env::temp_dir();
        let document = Document::parse(root.join("hex-3d-test.scene.hor"), text).unwrap();
        let mut world = DocumentWorld3D::new(&root);
        assert!(world.read(&document), "{:?}", world.problems);
        assert!(world.problems.is_empty(), "{:?}", world.problems);
        (world, document)
    }

    fn block(world: &DocumentWorld3D, index: usize) -> &PrototypeBlock3D {
        world.world.get(world.id_of(index).unwrap()).unwrap()
    }

    #[test]
    fn isolating_a_child_keeps_its_pose_and_ends_when_it_is_deleted() {
        let text = "scene 3d\nentity Parent {\n    position: (3, 2, 1),\n    PrototypeBlock3D block {},\n    entity Child {\n        PrototypeBlock3D block {},\n    }\n}\nentity Other {\n    PrototypeBlock3D block {},\n}\n";
        let (mut world, mut document) = open(text.to_owned());
        let parent = world.id_of(0).unwrap();
        let child = world.id_of(1).unwrap();
        let other = world.id_of(2).unwrap();
        let pose = world.world.world_matrix(child).unwrap();
        let shown = |world: &DocumentWorld3D| world.world.entity(parent).unwrap().enabled_components::<PrototypeBlock3D>().count();
        world.isolate(&document, vec![vec!["Parent".to_owned(), "Child".to_owned()]]);
        assert_eq!(world.isolation_counts(), Some((1, 3)));
        assert_eq!(shown(&world), 0);
        assert_eq!(world.world.world_matrix(child), Some(pose));
        assert!(world.world.hierarchy_enabled(child) && !world.world.hierarchy_enabled(other));
        assert_eq!(document.source, text);

        document.delete_all(&[1]).unwrap();
        assert!(world.read(&document));
        assert_eq!(world.isolation_counts(), None);
        assert_eq!(shown(&world), 1);
        assert!(world.world.hierarchy_enabled(other));
    }

    #[test]
    fn isolate_keeps_scene_lighting_terrain_and_the_selected_sibling() {
        let text = "scene 3d\n\
            entity HiddenBlock { PrototypeBlock3D block {} }\n\
            entity SelectedBlock { PrototypeBlock3D block {} }\n\
            entity Other { PrototypeBlock3D block {} }\n\
            entity Sun { DirectionalLight3D light {} }\n\
            entity Sky { Environment3D sky {} }\n\
            entity Camera { Camera3D camera {} }\n\
            entity Land { Terrain3D ground { size: (32, 32) }, PrototypeBlock3D floor { size: (32, 1, 32) }, Material3D trim { slot: \"Edge\" } }\n\
            entity PlanGround { Terrain3D ground {}, Path3D outline { points: [(0, 0, 0), (4, 0, 0), (4, 0, 4), (0, 0, 4)], closed: true, corners: sharp }, FloorPlan3D plan {} }\n\
            entity ShapeGround { Terrain3D ground {}, BlockMesh3D shape { mesh: \"Ground.block.json\" } }\n";
        let (mut world, mut document) = open(text.to_owned());
        let paths = super::super::pipeline::numbered_paths(&document);
        world.isolate(&document, vec![paths[1].clone(), paths[2].clone()]);
        let enabled = |world: &DocumentWorld3D, index| world.world.hierarchy_enabled(world.id_of(index).unwrap());
        assert!(!enabled(&world, 0) && enabled(&world, 1));
        assert!((3..9).all(|id| enabled(&world, id)));
        let land = world.world.entity(world.id_of(6).unwrap()).unwrap();
        assert!(land.enabled_components::<Terrain3D>().next().is_some());
        assert!(land.enabled_components::<PrototypeBlock3D>().next().is_some(), "painted terrain needs its receiving surface");
        assert!(land.enabled_components::<Material3D>().any(|material| material.slot == "Edge"), "other ground slots keep their materials");
        for index in [7, 8] {
            let id = world.id_of(index).unwrap();
            let surface = horizon::components3d::building_section(&world.world, id).unwrap();
            assert!(world.world.entity(id).unwrap().component_infos().any(|info| info.id == surface && info.enabled));
        }
        document.delete_all(&[2]).unwrap();
        assert!(world.read(&document));
        assert_eq!(world.isolation_counts(), Some((1, 8)));
        assert!(enabled(&world, 1) && !enabled(&world, 0));
    }

    #[test]
    fn an_isolated_window_keeps_its_model_without_drawing_its_house() {
        use horizon::components3d::{FloorPlan3D, building_section, show_buildings};
        let text = r#"scene 3d
entity House {
    Path3D outline { points: [(0, 0, 0), (6, 0, 0), (6, 0, 5), (0, 0, 5)], closed: true, corners: sharp },
    FloorPlan3D plan {},
    entity Window { Opening3D window { wall: 0, along: 2, size: (1.2, 1), sill: 1, model: "Window.obj" } },
}
"#;
        let (mut scene, document) = open(text.into());
        let (house, window) = (scene.id_of(0).unwrap(), scene.id_of(1).unwrap());
        show_buildings(&mut scene.world);
        let model = *scene.world.children_of(window).unwrap().first().expect("the window has a model before isolation");
        let part = building_section(&scene.world, house).unwrap();
        scene.isolate(&document, vec![vec!["House".into(), "Window".into()]]);
        show_buildings(&mut scene.world);
        assert_eq!(scene.world.children_of(window).unwrap(), &[model]);
        let shown = |scene: &DocumentWorld3D| {
            scene.world.entity(house).unwrap().component_infos()
                .find(|info| info.id == part).unwrap().enabled
        };
        assert!(scene.world.hierarchy_enabled(model));
        assert!(scene.world.entity(house).unwrap().enabled_components::<FloorPlan3D>().next().is_some());
        assert!(!shown(&scene));
        scene.clear_isolation();
        show_buildings(&mut scene.world);
        assert!(shown(&scene));
        assert!(scene.world.hierarchy_enabled(model));
    }

    /// Without them a road isn't painted, since it says which layer by its name.
    #[test]
    fn the_layers_of_a_terrain_have_their_names() {
        let ground = "scene 3d\nentity Land {\n    Terrain3D ground { size: (32, 32) },\n    TerrainLayer3D grass {},\n    TerrainLayer3D earth { paint: red },\n}\n";
        let (mut world, mut document) = open(ground.to_owned());
        let names = |world: &DocumentWorld3D| {
            let names = world.world.get::<ComponentNames>(world.id_of(0).unwrap()).unwrap();
            names.entries.iter().map(|(name, _)| name.clone()).collect::<Vec<_>>()
        };
        assert_eq!(names(&world), ["grass", "earth"]);
        document.preview_parts(0, &["TerrainLayer3D rock { paint: green }".to_owned()]).unwrap();
        world.read(&document);
        assert_eq!(names(&world), ["grass", "earth", "rock"]);
    }

    #[test]
    fn it_follows_the_running_game_and_goes_back_when_that_is_over() {
        let (mut world, mut document) = open(room(3));
        let at = |world: &DocumentWorld3D, index: usize| {
            world.world.world_matrix(world.id_of(index).unwrap()).unwrap().translation
        };
        let pose = |x: f32| {
            let pose = Transform3D { position: Vec3::new(x, 0.0, 0.0), ..Transform3D::default() };
            Shown { pose: Some(pose), enabled: None }
        };
        let game = BTreeMap::from([
            ("Hall/Block0".to_owned(), pose(20.0)),
            ("Hall/Block1".to_owned(), pose(30.0)),
            // Of the game's own making.
            ("Hall/Spark".to_owned(), pose(40.0)),
        ]);
        world.follow(&game, &[]);
        assert_eq!([at(&world, 1).x, at(&world, 2).x, at(&world, 3).x], [20.0, 30.0, 2.0]);

        // What somebody drags follows the hand, and an edit of something else takes nobody away from the game.
        document.write_field(2, None, "position", "(5, 0, 0)".into()).unwrap();
        world.read(&document);
        world.follow(&game, &[2]);
        assert_eq!([at(&world, 1).x, at(&world, 2).x], [20.0, 5.0]);

        world.follow(&BTreeMap::new(), &[]);
        assert_eq!([at(&world, 1).x, at(&world, 2).x, at(&world, 3).x], [0.0, 5.0, 2.0]);
    }

    #[test]
    fn document_edit_updates_one_instance() {
        let (mut world, mut document) = open(room(50));
        let mut extractor = Extractor3D::default();
        let views = [ViewRequest3D { camera: Some(Default::default()), ..Default::default() }];
        let first = extractor.extract(&world.world, 1.0, &views);
        let count = first.instances.len();
        drop(extractor.extract(&world.world, 1.0, &views));
        let before = world.id_of(8);

        document.write_field(8, None, "position", "(7, 3, 0)".into()).unwrap();
        assert!(world.read(&document));
        assert_eq!((world.touched, world.id_of(8)), (1, before));
        let id = before.unwrap();
        assert_eq!(world.world.world_matrix(id).unwrap().translation.y, 3.0);
        let next = extractor.extract(&world.world, 1.0, &views);
        assert_eq!(next.instances.len(), count);
        assert!(next.instances.iter().all(|i| i.flags & INSTANCE_VISIBLE == 0), "nothing is cooked without a library");

        document.write_field(8, Some(0), "size", "(2, 2, 2)".into()).unwrap();
        world.read(&document);
        assert_eq!((world.touched, world.id_of(8)), (1, before));
        assert_eq!(block(&world, 8).size, Vec3::splat(2.0));
        assert!(!world.read(&document), "the same text has nothing to do");
    }

    /// By their names, however they were moved, and with thousands beside each other too.
    #[test]
    fn a_landscape_follows_the_scene_and_takes_its_daylight_along() {
        let root = std::env::temp_dir().join(format!("hex-landscape-{}", std::process::id()));
        std::fs::create_dir_all(root.join("prefabs")).unwrap();
        let tree = "Mesh3D mesh { asset: \"models/tree.glb\" }";
        let forest = format!("prefab 3d\nentity Forest {{\n    entity Ground {{ Terrain3D ground {{}} }},\n    entity Wood {{ TreeStand3D stand {{}}, entity Tree {{ {tree} }} }},\n}}\n");
        std::fs::write(root.join("prefabs/forest.prefab.hor"), forest).unwrap();
        std::fs::create_dir_all(root.join("landscape/Valley")).unwrap();
        std::fs::write(root.join("landscape/Valley/0_0.paint"), b"old files are never opened").unwrap();
        let sky = "entity Sky { Environment3D sky {}, DirectionalLight3D sun {} }\n";
        let land = |seed: u32| format!("entity Land {{ Landscape3D land {{ biome: \"prefabs/forest.prefab.hor\", size: 256, seed: {seed}, edits: \"landscape/Valley\" }} }}\n");
        let path = root.join("Valley.scene.hor");
        let document = |text: String| Document::parse(path.clone(), format!("scene 3d\n{sky}{text}")).unwrap();
        let cooks = horizon::assets3d::CookService::new(&root, horizon::core::threading::WorkScheduler::new(1));
        let meshes = Meshes3D::shared(Arc::new(Mutex::new(cooks)));
        let templates = |world: &DocumentWorld3D| world.world.iter().map(|(id, _)| id).filter(|id| landscape::is_template(&world.world, *id)).collect::<Vec<_>>();
        let daylight = |world: &DocumentWorld3D| world.world.query::<DirectionalLight3D>().find(|(id, _)| world.is_of_the_document(*id)).unwrap().1.clone();

        let mut world = DocumentWorld3D::new(&root);
        let mut shown = document(land(1));
        assert!(world.read(&shown));
        assert!(world.waits_for_landscape());
        assert!(world.show_landscape(&meshes, &shown).is_some());
        assert_eq!(templates(&world).len(), 3, "a tree, the canopy and the ground");
        assert_eq!(world.problems, ["Landscape edits in landscape/Valley/0_0.paint use an older format and are not loaded."]);
        assert_ne!(daylight(&world), DirectionalLight3D::default());

        // Another seed is waited for, as somebody may still be at the slider.
        let first = templates(&world);
        shown = document(land(2));
        assert!(world.read(&shown));
        world.show_landscape(&meshes, &shown);
        assert!(!templates(&world).iter().any(|id| !first.contains(id)));
        std::thread::sleep(LAND_RESTS);
        world.show_landscape(&meshes, &shown);
        assert!(!templates(&world).iter().any(|id| first.contains(id)));

        shown = document(String::new());
        assert!(world.read(&shown));
        assert_eq!((world.show_landscape(&meshes, &shown), templates(&world).len()), (None, 0));
        assert_eq!(daylight(&world), DirectionalLight3D::default());

        shown = document(land(3).replace("forest.prefab", "gone.prefab"));
        assert!(world.read(&shown));
        world.show_landscape(&meshes, &shown);
        assert!(world.problems.iter().any(|why| why.contains("gone.prefab.hor")), "{:?}", world.problems);
        assert!(!world.waits_for_landscape());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_level_in_another_order_has_the_same_entities() {
        let scene = |order: &mut dyn Iterator<Item = usize>| {
            let blocks: String = order.map(|i| format!("  entity Block{i} {{ position: ({i}, 0, 0) }},\n")).collect();
            format!("scene 3d\nentity Hall {{\n{blocks}}}\n")
        };
        let (mut world, document) = open(scene(&mut (0..7200)));
        let ids: HashMap<String, EntityId> = (document.entities.iter().enumerate())
            .map(|(at, entity)| (entity.name.clone(), world.id_of(at).unwrap()))
            .collect();
        // Backwards, without one, and with one that is new.
        let path = document.path.clone();
        let text = scene(&mut (3..7201).rev().chain([1, 0]));
        let document = Document::parse(path, text).unwrap();
        assert!(world.read(&document));
        for (at, entity) in document.entities.iter().enumerate() {
            let now = world.id_of(at).unwrap();
            assert_eq!(world.world.entity(now).unwrap().name, entity.name);
            assert_eq!(ids.get(&entity.name).copied(), (entity.name != "Block7200").then_some(now));
        }
        assert!(world.world.entity(ids["Block2"]).is_none());
        assert_eq!(world.touched, 2);
    }

    /// Each value at both ends of its slider: in the viewport, after Undo and Redo, in a saved file that is opened again, and after Reset.
    #[test]
    fn every_value_of_hair_is_undone_reset_and_saved() {
        use horizon::components3d::{Hair3D, field_measure};
        let folder = std::env::temp_dir().join(format!("hex-hair-values-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("Salon.scene.hor");
        let (mut world, mut document) = open("scene 3d\nentity Hero {\n    Hair3D hair { groom: \"models/figure.groom\" },\n}\n".into());
        let hair = |world: &DocumentWorld3D| world.world.query::<Hair3D>().next().unwrap().1.clone();
        let usual = hair(&world);
        let fields = super::super::schema3d::fields("Hair3D").unwrap();
        let mut ends = vec![("color", "0x102030".to_owned()), ("tip_color", "0xffeedd".to_owned())];
        for field in fields.iter() {
            if let Some((Some(both), _)) = field_measure("Hair3D", &field.name) {
                ends.extend(both.map(|end| (&*field.name, end.to_string())));
            }
        }
        assert_eq!(ends.len(), 2 + 2 * (11 + 5 * 2), "{ends:?}");
        for (field, end) in ends {
            let is_usual = fields.iter().any(|known| known.name == field && end.parse::<f32>().is_ok_and(|end| known.value.parse() == Ok(end)));
            document.write_field(0, Some(0), field, end.clone()).unwrap();
            world.read(&document);
            let now = hair(&world);
            assert_eq!(now == usual, is_usual, "{field}: {end}");
            std::fs::write(&file, &document.source).unwrap();
            let mut opened = DocumentWorld3D::new(&folder);
            opened.read(&Document::parse(file.clone(), std::fs::read_to_string(&file).unwrap()).unwrap());
            assert!(opened.problems.is_empty(), "{:?}", opened.problems);
            assert_eq!(hair(&opened), now, "{field}: {end}");
            document.undo();
            world.read(&document);
            assert_eq!(hair(&world), usual, "{field}: {end}");
            document.redo();
            world.read(&document);
            assert_eq!(hair(&world), now, "{field}: {end}");
            document.reset_field(0, Some(0), field).unwrap();
            world.read(&document);
            assert_eq!(hair(&world), usual, "{field}: {end}");
        }
        std::fs::remove_file(file).unwrap();
        std::fs::remove_dir(folder).unwrap();
    }

    #[test]
    fn undo_brings_defaults_back() {
        let (mut world, mut document) = open(room(2));
        assert!(block(&world, 1).collision);
        document.write_field(1, Some(0), "collision", "false".into()).unwrap();
        world.read(&document);
        assert!(!block(&world, 1).collision);
        document.undo();
        world.read(&document);
        assert!(block(&world, 1).collision);
        document.delete(2).unwrap();
        world.read(&document);
        assert_eq!(document.entities.len(), 2);
        assert_eq!(world.world.query::<PrototypeBlock3D>().count(), 1);
    }

    #[test]
    fn a_scene_without_light_gets_the_editors() {
        let suns = |world: &DocumentWorld3D| {
            let suns = world.world.query::<DirectionalLight3D>();
            suns.filter(|(id, _)| world.world.hierarchy_enabled(*id)).count()
        };
        let (mut world, mut document) = open(room(1));
        assert_eq!(suns(&world), 1);
        assert!(!world.has_light(), "the editor's own doesn't count");
        document.add_component(0, "DirectionalLight3D").unwrap();
        world.read(&document);
        assert!(world.has_light());
        assert_eq!(world.world.entity(world.sun).map(|sun| sun.enabled), Some(false));
        assert_eq!(suns(&world), 1);
        world.set_light(Light::Evening);
        assert_eq!(world.world.entity(world.sun).map(|sun| sun.enabled), Some(true));

        // Under each light it is drawn as finely as in the game.
        document.add_component(0, "Environment3D").unwrap();
        document.write_field(0, Some(1), "quality", "performance".into()).unwrap();
        world.read(&document);
        for light in [Light::Scene, Light::Day, Light::Evening] {
            world.set_light(light);
            let there = world.world.query::<Environment3D>().filter(|(id, _)| world.world.hierarchy_enabled(*id));
            assert!(there.map(|(_, sky)| sky.quality).all(|quality| quality == Quality3D::Performance), "{light:?}");
        }
    }

    #[test]
    fn a_broken_text_leaves_the_last_picture() {
        let (mut world, document) = open(room(3));
        let broken = Document::parse(document.path.clone(), "scene 3d\nentity A { size: (1, 2, 3) }\n".into()).unwrap();
        assert!(!world.read(&broken));
        assert_eq!(world.problems.len(), 1);
        assert_eq!(world.world.query::<PrototypeBlock3D>().count(), 3);

        // The view says so for as long as it is broken, and no longer.
        assert!(!world.read(&broken));
        assert_eq!(world.unreadable.as_ref(), world.problems.first());
        // The list of problems has it at its line, which is counted from 0 there.
        let [fault] = &*world.faults(&document.path) else { panic!("{:?}", world.unreadable) };
        assert_eq!((&fault.path, fault.line), (&document.path, 1), "{fault:?}");
        assert!(!fault.message.contains(".hor"), "{fault:?}");
        assert!(world.read(&document));
        assert_eq!(world.unreadable, None);
        assert_eq!(world.faults(&document.path), []);
    }

    #[test]
    fn a_broken_prefab_only_takes_away_what_uses_it() {
        let root = std::env::temp_dir().join(format!("hex-3d-prefab-{}", std::process::id()));
        std::fs::create_dir_all(root.join("prefabs")).unwrap();
        let file = root.join("prefabs/lamp.prefab.hor");
        std::fs::write(&file, "prefab 3d\nentity Lamp {\n  OmniLight3D light { range: }\n}\n").unwrap();
        let text = room(3) + "entity Light : prefabs.lamp {\n  position: (0, 2, 0),\n}\n";
        let document = Document::parse(root.join("room.scene.hor"), text).unwrap();
        let mut world = DocumentWorld3D::new(&root);
        assert!(world.read(&document));
        assert_eq!(world.world.query::<PrototypeBlock3D>().count(), 3);
        assert_eq!((world.unreadable.as_ref(), world.without.len()), (None, 1));
        let why = &world.without[0];
        assert!(why.contains("'prefabs/lamp.prefab.hor'") && why.contains("3:"), "{why}");
        let [fault] = &*world.faults(&document.path) else { panic!("{why}") };
        assert_eq!((&fault.path, fault.line), (&file, 2), "{fault:?}");

        // It is told once, and stands in the view until the prefab is right again.
        assert_eq!(world.problems, world.without);
        world.problems.clear();
        world.revision = 0;
        assert!(world.read(&document));
        assert!(world.problems.is_empty() && world.without.len() == 1, "{:?}", world.problems);
        std::fs::write(&file, "prefab 3d\nentity Lamp {\n  OmniLight3D light { range: 4 }\n}\n").unwrap();
        world.files_changed(&[file], false);
        assert!(world.read(&document));
        assert!(world.without.is_empty() && world.problems.is_empty(), "{:?}", world.problems);
        assert_eq!(world.world.query::<OmniLight3D>().count(), 1);
        std::fs::remove_dir_all(root).unwrap();
    }
}
