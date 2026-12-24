//! A 3D document as a world the engine can draw. The engine's own parser and registry read it, so prefabs,
//! overrides and defaults mean here what they mean in the game. No script runs in it and nothing falls.

use std::collections::{BTreeMap, HashMap};
use std::io::{self, Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::SystemTime;

use glam::Vec3;
use horizon::assets2d::{Assets2D, ComponentSpec, EntitySpec, Registry, SpawnContext, SpawnReport, Transform3DSpec, project_layers};
use horizon::components3d::{DirectionalLight3D, OmniLight3D, SpotLight3D, WorldEnvironment3D};
use horizon::content::{ContentSource, ContentStore, DiskSource};
use horizon::core::Color;
use horizon::scene::{Component, ComponentId, EntityId, Spatial, Transform3D, World};

use super::document::Document;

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
    fn source_id(&self) -> u64 {
        self.disk.source_id()
    }
    fn last_write_time_utc(&self, path: &str) -> Option<SystemTime> {
        self.disk.last_write_time_utc(path)
    }
}

/// An entity as it was last read, to see what an edit changed.
struct Node {
    id: EntityId,
    name: String,
    enabled: bool,
    pose: Option<Transform3DSpec>,
    components: Vec<(ComponentSpec, Option<ComponentId>)>,
    children: Vec<Node>,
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

/// Gives the layers the numbers that the project file at `root` gives them.
fn name_layers(registry: &mut Registry, root: &Path) {
    if let Ok(manifest) = std::fs::read_to_string(root.join("project.hor")) {
        registry.set_layers(project_layers(&manifest));
    }
}

pub(super) struct DocumentWorld3D {
    root: PathBuf,
    source: Arc<Open>,
    assets: Assets2D,
    registry: Registry,
    pub world: World,
    nodes: Vec<Node>,
    revision: u64,
    /// The entity of each one in the document, and back.
    ids: Vec<Option<EntityId>>,
    indices: HashMap<EntityId, usize>,
    /// The entities that stand where the running game has them.
    followed: Vec<EntityId>,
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
        world.add(sky, WorldEnvironment3D::default());
        let mut it = Self {
            root: root.to_path_buf(),
            source,
            assets,
            registry,
            world,
            nodes: vec![],
            revision: 0,
            ids: vec![],
            indices: HashMap::new(),
            followed: vec![],
            sun,
            sky,
            light: Light::Scene,
            #[cfg(test)]
            touched: 0,
            problems: vec![],
            unreadable: None,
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
                for node in self.nodes.drain(..) {
                    self.world.destroy(node.id);
                }
                self.followed.clear();
                self.ids.clear();
                self.indices.clear();
            } else if prefabs.is_empty() {
                return;
            }
        }
        self.revision = 0;
    }

    /// Brings the world to what the document says. Whether anything was done.
    pub fn read(&mut self, document: &Document) -> bool {
        if self.revision == document.revision() {
            return false;
        }
        self.revision = document.revision();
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
        let entities = if document.format.prefab() {
            self.assets.prefab_spec(&path, None).map(|prefab| vec![prefab.root.clone()])
        } else {
            self.assets.scene_spec(&path, None).map(|scene| scene.entities.clone())
        };
        let entities = match entities {
            Ok(entities) => entities,
            // Half of an edit, or a prefab that is missing. What was read last stays on show.
            Err(error) => {
                let why = error.to_string();
                self.unreadable = Some(why.clone());
                self.problems.push(why);
                return false;
            }
        };
        self.unreadable = None;
        let mut edit = Apply {
            world: &mut self.world,
            registry: &self.registry,
            ctx: SpawnContext::new(None),
            report: SpawnReport::default(),
            touched: 0,
        };
        edit.level(None, &mut self.nodes, &entities);
        #[cfg(test)]
        {
            self.touched = edit.touched;
        }
        let failures = edit.report.failures;
        self.problems.extend(failures.into_iter().map(|(entity, what, why)| format!("{entity}, {what}: {why}")));
        self.link(document);
        self.shine();
        true
    }

    /// Finds the entity that each one of the document became. A parent stands before its children there.
    fn link(&mut self, document: &Document) {
        let mut nodes: Vec<Option<&Node>> = Vec::with_capacity(document.entities.len());
        for entity in &document.entities {
            let level = match entity.parent {
                None => Some(&self.nodes),
                Some(parent) => nodes[parent].map(|parent| &parent.children),
            };
            nodes.push(level.and_then(|level| level.iter().find(|node| node.name == entity.name)));
        }
        self.ids.clear();
        self.ids.extend(nodes.iter().map(|node| node.map(|node| node.id)));
        self.indices.clear();
        self.indices.extend(self.ids.iter().enumerate().filter_map(|(at, id)| Some(((*id)?, at))));
    }

    /// Shows what the running game has moved or taken away as the game has it, by the names from the root of the scene
    /// down, and everything else as the document has it. `held` is an entity somebody is dragging, which follows the hand.
    pub fn follow(&mut self, game: &BTreeMap<String, Shown>, held: Option<usize>) {
        let held = held.and_then(|index| self.id_of(index));
        let before = std::mem::take(&mut self.followed);
        let own = |node: &Node| {
            (node.id, node.pose.map_or(Spatial::None, |pose| Spatial::D3(place(&pose))), node.enabled)
        };
        for (path, shown) in game {
            let node = node_at(&self.nodes, path).filter(|node| Some(node.id) != held);
            let Some((id, pose, enabled)) = node.map(own) else { continue };
            self.followed.push(id);
            self.show(id, shown.pose.map_or(pose, Spatial::D3), shown.enabled.unwrap_or(enabled));
        }
        for id in before {
            if !self.followed.contains(&id)
                && let Some((id, pose, enabled)) = node_of(&self.nodes, id).map(own)
            {
                self.show(id, pose, enabled);
            }
        }
    }

    fn show(&mut self, id: EntityId, pose: Spatial, enabled: bool) {
        if self.world.spatial(id) != Some(pose) {
            self.world.set_spatial(id, pose);
        }
        if self.world.entity(id).is_some_and(|entity| entity.enabled != enabled) {
            self.world.set_entity_enabled(id, enabled);
        }
    }

    /// Whether it shows the document as it is now, so that the two count the same way.
    pub fn is_up_to_date(&self, document: &Document) -> bool {
        self.revision == document.revision()
    }

    pub fn id_of(&self, index: usize) -> Option<EntityId> {
        *self.ids.get(index)?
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

    /// Whether nothing of the document stands in the world.
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Whether the scene, prefabs included, has any light of its own. Without one a game is black.
    pub fn has_light(&self) -> bool {
        let there = |id: EntityId| self.is_there(id);
        self.has::<WorldEnvironment3D>(&there)
            || self.has::<DirectionalLight3D>(&there)
            || self.has::<OmniLight3D>(&there)
            || self.has::<SpotLight3D>(&there)
    }

    /// Switches the editor's own light on where it is wanted, or where the scene has none.
    fn shine(&mut self) {
        let there = |id: EntityId| self.is_there(id);
        let sky = self.has::<WorldEnvironment3D>(&there);
        let lit = self.has_light();
        // How the scene is drawn stays its own under any light.
        let own = self.world.query::<WorldEnvironment3D>().find(|(id, _)| there(*id)).map(|(_, own)| own.clone());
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
        if let Some(sky) = self.world.get_mut::<WorldEnvironment3D>(self.sky) {
            *sky = WorldEnvironment3D {
                quality: own.quality,
                ambient_occlusion: own.ambient_occlusion,
                antialiasing: own.antialiasing,
                reflections: own.reflections,
                detail_error: own.detail_error,
                triangle_budget: own.triangle_budget,
                detail_distance: own.detail_distance,
                ..WorldEnvironment3D::default()
            };
        }
        self.world.set_entity_enabled(self.sun, sun);
        self.world.set_entity_enabled(self.sky, sky);
    }

    fn has<T: Component>(&self, there: &impl Fn(EntityId) -> bool) -> bool {
        self.world.query::<T>().any(|(id, _)| there(id))
    }
}

/// The entity that the names in `path` lead to, from the root of the scene down.
fn node_at<'a>(nodes: &'a [Node], path: &str) -> Option<&'a Node> {
    let mut level = nodes;
    let mut found = None;
    for name in path.split('/') {
        let node = level.iter().find(|node| node.name == name)?;
        (found, level) = (Some(node), node.children.as_slice());
    }
    found
}

fn node_of(nodes: &[Node], id: EntityId) -> Option<&Node> {
    nodes.iter().find_map(|node| if node.id == id { Some(node) } else { node_of(&node.children, id) })
}

/// One reading on its way into the world.
struct Apply<'a> {
    world: &'a mut World,
    registry: &'a Registry,
    ctx: SpawnContext<'a>,
    report: SpawnReport,
    touched: usize,
}

impl Apply<'_> {
    /// Makes the entities of a level those that `wanted` has. Names are its keys, as in the document.
    fn level(&mut self, parent: Option<EntityId>, nodes: &mut Vec<Node>, wanted: &[EntitySpec]) {
        let mut old = std::mem::take(nodes);
        for (at, spec) in wanted.iter().enumerate() {
            // Mostly nothing moved, and then it is in the same place.
            let found = if old.first().is_some_and(|node| node.name == spec.name) {
                Some(0)
            } else {
                old.iter().position(|node| node.name == spec.name)
            };
            let mut node = match found {
                Some(found) => old.remove(found),
                None => self.make(parent, spec),
            };
            self.entity(&mut node, spec);
            self.level(Some(node.id), &mut node.children, &spec.children);
            debug_assert_eq!(nodes.len(), at);
            nodes.push(node);
        }
        for gone in old {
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
        Node { id, name: spec.name.clone(), enabled: true, pose: None, components: vec![], children: vec![] }
    }

    fn entity(&mut self, node: &mut Node, spec: &EntitySpec) {
        let mut touched = false;
        if node.pose != spec.transform3d {
            node.pose = spec.transform3d;
            let pose = spec.transform3d.map_or(Spatial::None, |pose| Spatial::D3(place(&pose)));
            self.world.set_spatial(node.id, pose);
            touched = true;
        }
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
                // Changed where it is, so that what is drawn keeps its place. A field that went away needs its
                // default again, and with two of a kind the registry would take the first.
                Some((was, Some(id))) if keeps_fields(&was, wanted) && is_alone(spec, wanted) => {
                    self.registry.update_or_add_component(
                        self.world,
                        node.id,
                        &mut self.ctx,
                        &wanted.type_name,
                        &wanted.properties,
                        &mut self.report,
                    );
                    Some(id)
                }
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

fn place(pose: &Transform3DSpec) -> Transform3D {
    Transform3D {
        position: pose.position.unwrap_or(Vec3::ZERO),
        rotation: Transform3D::rotation_from_euler(pose.rotation.unwrap_or(Vec3::ZERO)),
        scale: pose.scale.unwrap_or(Vec3::ONE),
    }
}

fn keeps_fields(old: &ComponentSpec, new: &ComponentSpec) -> bool {
    old.properties.iter().all(|(key, _)| new.properties.iter().any(|(other, _)| other == key))
}

fn is_alone(spec: &EntitySpec, component: &ComponentSpec) -> bool {
    spec.components.iter().filter(|other| other.type_name == component.type_name).count() == 1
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
                "  entity Block{i} {{\n    at: ({i}, 0.5, 0),\n    PrototypeBlock3D block {{ shape: box, size: (0.8, 1, 0.8), material: \"orange\" }},\n  }},\n"
            );
        }
        text + "}\n"
    }

    fn open(text: String) -> (DocumentWorld3D, Document) {
        let root = std::env::temp_dir();
        let document = Document::parse(root.join("hex-3d-test.scene.hor"), text).unwrap();
        let mut world = DocumentWorld3D::new(&root);
        assert!(world.read(&document));
        assert!(world.problems.is_empty(), "{:?}", world.problems);
        (world, document)
    }

    fn block(world: &DocumentWorld3D, index: usize) -> &PrototypeBlock3D {
        world.world.get(world.id_of(index).unwrap()).unwrap()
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
        world.follow(&game, None);
        assert_eq!([at(&world, 1).x, at(&world, 2).x, at(&world, 3).x], [20.0, 30.0, 2.0]);

        // What somebody drags follows the hand, and an edit of something else takes nobody away from the game.
        document.write_field(2, None, "at", "(5, 0, 0)".into()).unwrap();
        world.read(&document);
        world.follow(&game, Some(2));
        assert_eq!([at(&world, 1).x, at(&world, 2).x], [20.0, 5.0]);

        world.follow(&BTreeMap::new(), None);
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

        document.write_field(8, None, "at", "(7, 3, 0)".into()).unwrap();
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

    #[test]
    fn undo_brings_defaults_back() {
        let (mut world, mut document) = open(room(2));
        assert!(block(&world, 1).collide);
        document.write_field(1, Some(0), "collide", "false".into()).unwrap();
        world.read(&document);
        assert!(!block(&world, 1).collide);
        document.undo();
        world.read(&document);
        assert!(block(&world, 1).collide);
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
        document.add_component(0, "WorldEnvironment3D").unwrap();
        document.write_field(0, Some(1), "quality", "performance".into()).unwrap();
        world.read(&document);
        for light in [Light::Scene, Light::Day, Light::Evening] {
            world.set_light(light);
            let there = world.world.query::<WorldEnvironment3D>().filter(|(id, _)| world.world.hierarchy_enabled(*id));
            assert!(there.map(|(_, sky)| sky.quality).all(|quality| quality == Quality3D::Performance), "{light:?}");
        }
    }

    #[test]
    fn a_broken_text_leaves_the_last_picture() {
        let (mut world, document) = open(room(3));
        let broken = Document::parse(document.path.clone(), "scene 3d\nentity A : prefabs.nowhere {\n}\n".into()).unwrap();
        assert!(!world.read(&broken));
        assert_eq!(world.problems.len(), 1);
        assert_eq!(world.world.query::<PrototypeBlock3D>().count(), 3);

        // The view says so for as long as it is broken, and no longer.
        assert!(!world.read(&broken));
        assert_eq!(world.unreadable.as_ref(), world.problems.first());
        assert!(world.read(&document));
        assert_eq!(world.unreadable, None);
    }
}
