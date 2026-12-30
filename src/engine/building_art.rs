//! Bounds shared by block replacement in the viewport and scene edits.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};

use glam::{Affine3A, Vec3};
use horizon::components3d::{self, AssetPath, BlockMesh3D, Mesh3D, MeshShapes3D, PrototypeBlock3D};
use horizon::render3d::nanite::mesh3d::import::{self, FolderFiles, ImportFiles};
use horizon::scene::{EntityId, World};

use super::block_mesh;
use super::document::{Bounds, Document};
use super::world3d::DocumentWorld3D;

pub(super) struct Catalogue<T> {
    files: Vec<String>,
    entries: HashMap<String, Option<T>>,
    reading: Option<Reading<T>>,
    refresh: bool,
}

struct Reading<T> {
    next: Sender<String>,
    entries: Receiver<(String, Option<T>)>,
}

impl<T> Default for Catalogue<T> {
    fn default() -> Self {
        Self { files: Vec::new(), entries: HashMap::new(), reading: None, refresh: false }
    }
}

impl<T: Send + 'static> Catalogue<T> {
    pub fn start(
        &mut self,
        mut files: Vec<String>,
        read: impl Fn(&str) -> Option<T> + Send + 'static,
    ) -> Result<(), String> {
        files.sort_unstable();
        files.dedup();
        if !self.refresh && self.files == files {
            return Ok(());
        }
        self.entries.retain(|file, _| files.binary_search(file).is_ok());
        let mut remaining: VecDeque<_> = files.iter().filter(|file| !self.entries.contains_key(*file)).cloned().collect();
        self.files = files;
        self.refresh = false;
        self.reading = None;
        if remaining.is_empty() {
            return Ok(());
        }

        let (send, entries) = channel();
        let (next, priority) = channel::<String>();
        let worker = std::thread::Builder::new().name("hex-building-assets".into()).spawn(move || {
            while !remaining.is_empty() {
                let preferred = priority.try_iter().last()
                    .and_then(|file| remaining.iter().position(|known| *known == file));
                let file = preferred.and_then(|at| remaining.remove(at)).or_else(|| remaining.pop_front()).unwrap();
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| read(&file)))
                    .ok().flatten();
                if send.send((file, result)).is_err() {
                    break;
                }
            }
        });
        if let Err(why) = worker {
            self.fail_unread();
            return Err(format!("Can't start reading project assets. {why}"));
        }
        self.reading = Some(Reading { next, entries });
        Ok(())
    }

    pub fn prioritise(&self, file: &str) {
        if let Some(reading) = &self.reading && !self.entries.contains_key(file) {
            let _ = reading.next.send(file.into());
        }
    }

    pub fn poll(&mut self) -> bool {
        let Some(reading) = &self.reading else { return false };
        let mut changed = false;
        loop {
            match reading.entries.try_recv() {
                Ok((file, entry)) => {
                    self.entries.insert(file, entry);
                    changed = true;
                }
                Err(TryRecvError::Empty) => return changed,
                Err(TryRecvError::Disconnected) => break,
            }
        }
        self.reading = None;
        self.fail_unread();
        true
    }

    fn fail_unread(&mut self) {
        for file in &self.files {
            if !self.entries.contains_key(file) {
                self.entries.insert(file.clone(), None);
            }
        }
    }

    pub fn busy(&self) -> bool {
        self.reading.is_some() || self.refresh
    }

    pub fn needs_refresh(&self) -> bool {
        self.refresh
    }

    pub fn files(&self) -> &[String] {
        &self.files
    }

    pub fn entries(&self) -> &HashMap<String, Option<T>> {
        &self.entries
    }

    pub fn get(&self, file: &str) -> Option<&T> {
        self.entries.get(file)?.as_ref()
    }

    pub fn invalidate(&mut self, files: &[String], depends_on: impl Fn(&T, &str) -> bool) {
        self.entries.retain(|name, entry| {
            !files.iter().any(|file| name == file || entry.as_ref().is_some_and(|entry| depends_on(entry, file)))
        });
        self.reading = None;
        self.refresh = true;
    }
}

pub(super) struct MeasuredArt {
    pub bounds: Result<Bounds, String>,
    pub sources: HashSet<String>,
}

impl MeasuredArt {
    pub fn read(root: &Path, file: &str) -> Self {
        let mut sources = HashSet::new();
        let bounds = asset_bounds_using(root, file, None, |path| {
            sources.insert(path.into());
        });
        Self { bounds, sources }
    }
}

pub(super) fn block_bounds(root: &Path, world: &World, id: EntityId) -> Option<Bounds> {
    let entity = world.entity(id)?;
    if let Some(mesh) = entity.enabled_components::<BlockMesh3D>().next()
        && let Ok(mesh) = block_mesh::read(root, mesh.mesh.as_str())
    {
        return bounds(mesh.vertices);
    }
    if let Some(plan) = components3d::floor_plan(world, id)
        && let Ok(building) = plan.build()
    {
        return building.mesh.bounds().map(|(low, high)| [low, high]);
    }
    if entity
        .enabled_components::<PrototypeBlock3D>()
        .next()
        .is_some()
    {
        return components3d::block_tree(world, id)?
            .mesh()
            .ok()?
            .bounds()
            .map(|(low, high)| [low, high]);
    }
    None
}

pub(super) fn bounds(points: impl IntoIterator<Item = Vec3>) -> Option<Bounds> {
    let mut points = points.into_iter();
    let first = points.next()?;
    Some(points.fold([first, first], |[low, high], point| {
        [low.min(point), high.max(point)]
    }))
}

pub(super) fn size_error([low, high]: Bounds, [from, to]: Bounds) -> f32 {
    let size = (high - low).max(Vec3::splat(0.01));
    let art = (to - from).max(Vec3::splat(0.01));
    ((size / art).map(f32::ln)).length()
}

pub(super) fn asset_bounds(
    root: &Path,
    asset: &str,
    cached: Option<&MeshShapes3D>,
) -> Result<Bounds, String> {
    asset_bounds_using(root, asset, cached, |_| {})
}

fn asset_bounds_using(
    root: &Path,
    asset: &str,
    cached: Option<&MeshShapes3D>,
    mut uses: impl FnMut(&str),
) -> Result<Bounds, String> {
    let file = AssetPath::new(asset);
    if file.file().ends_with(".prefab.hor") {
        let reader = FolderFiles::in_project(root, file.file()).map_err(|why| why.to_string())?;
        let path = reader.resolve(file.file()).map_err(|why| why.to_string())?;
        let doc = Document::load_alone(&path)?;
        if !doc.is_3d() {
            return Err("Choose a 3D prefab.".into());
        }
        let mut scene = DocumentWorld3D::new(root);
        scene.read(&doc);
        for include in scene.document_includes(&path) {
            uses(&include);
        }
        let world = &scene.world;
        let origin = doc
            .root_of_prefab()
            .and_then(|index| scene.id_of(index))
            .and_then(|id| world.world_matrix(id));
        let inverse = origin.map_or(Affine3A::IDENTITY, |matrix| matrix.inverse().into());
        let mut corners = Vec::new();
        for (id, entity) in world.iter().filter(|(id, _)| world.hierarchy_enabled(*id)) {
            let Some(place) = world.world_matrix(id) else {
                continue;
            };
            let place = inverse * Affine3A::from(place);
            if let Some(block) = entity.enabled_components::<BlockMesh3D>().next() {
                uses(block.mesh.file());
            }
            if let Some(at) = block_bounds(root, world, id) {
                widen(&mut corners, at, place);
            }
            for mesh in entity
                .enabled_components::<Mesh3D>()
                .filter(|mesh| !mesh.asset.is_empty())
            {
                uses(mesh.asset.file());
                widen(
                    &mut corners,
                    model_bounds(root, &mesh.asset, cached)?,
                    place,
                );
            }
        }
        return bounds(corners).ok_or_else(|| "The prefab has no geometry to fit.".into());
    }
    model_bounds(root, &file, cached)
}

fn widen(points: &mut Vec<Vec3>, [low, high]: Bounds, place: Affine3A) {
    let corners = horizon_ui::overlay::corners_of((low, high));
    points.extend(
        corners
            .into_iter()
            .map(|point| place.transform_point3(point)),
    );
}

fn model_bounds(
    root: &Path,
    asset: &AssetPath,
    cached: Option<&MeshShapes3D>,
) -> Result<Bounds, String> {
    if let Some(bounds) = cached.and_then(|shapes| shapes.bounds(asset)) {
        return Ok(bounds);
    }
    let files = FolderFiles::in_project(root, asset.file()).map_err(|why| why.to_string())?;
    let bytes = files.read(asset.file()).map_err(|why| why.to_string())?;
    let model = match asset.split().1 {
        Some(part) => import::import_part(asset.file(), &bytes, &files, part),
        None => import::import(asset.file(), &bytes, &files),
    }
    .map_err(|why| why.to_string())?;
    let mut places: Vec<Affine3A> = Vec::with_capacity(model.nodes.len());
    let mut corners = Vec::new();
    for node in &model.nodes {
        let parent = node
            .parent
            .and_then(|index| places.get(index))
            .copied()
            .unwrap_or(Affine3A::IDENTITY);
        let place = parent * node.transform;
        places.push(place);
        if let Some((low, high)) = node
            .mesh
            .and_then(|i| model.meshes.get(i))
            .and_then(|mesh| mesh.mesh.bounds())
        {
            widen(&mut corners, [low, high], place);
        }
    }
    bounds(corners).ok_or_else(|| "The model has no geometry to fit.".into())
}


#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    #[test]
    fn a_bad_asset_does_not_stop_the_reader_from_measuring_the_rest() {
        let files = vec!["first.obj".into(), "second.obj".into(), "third.obj".into()];
        let mut entries = Catalogue::default();
        entries.start(files, |file| {
            assert_ne!(file, "second.obj", "a model reader can panic on a broken file");
            Some(file.len())
        }).unwrap();
        let until = Instant::now() + Duration::from_secs(10);
        while entries.busy() {
            entries.poll();
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(entries.get("first.obj").is_some());
        assert_eq!(entries.entries().get("second.obj"), Some(&None));
        assert!(entries.get("third.obj").is_some());
    }

    #[test]
    fn the_asset_index_shows_names_immediately_and_reloads_only_changed_entries() {
        let files = vec!["one.obj".to_owned(), "two.obj".to_owned()];
        let read = Arc::new(Mutex::new(Vec::new()));
        let record = |log: Arc<Mutex<Vec<String>>>| move |file: &str| {
            log.lock().unwrap().push(file.into());
            Some(file.len())
        };
        let mut entries = Catalogue::default();
        let finish = |entries: &mut Catalogue<usize>| {
            let until = Instant::now() + Duration::from_secs(10);
            while entries.busy() {
                entries.poll();
                assert!(Instant::now() < until);
                std::thread::sleep(Duration::from_millis(1));
            }
        };

        entries.start(files.clone(), record(read.clone())).unwrap();
        assert_eq!(entries.files(), files);
        finish(&mut entries);
        assert_eq!(*read.lock().unwrap(), files);
        read.lock().unwrap().clear();

        entries.invalidate(&["two.obj".into()], |_, _| false);
        entries.start(files, record(read.clone())).unwrap();
        assert!(entries.get("one.obj").is_some());
        finish(&mut entries);
        assert_eq!(*read.lock().unwrap(), ["two.obj"]);
    }
}
