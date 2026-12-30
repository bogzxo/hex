//! Bounds shared by block replacement in the viewport and scene edits.

use std::collections::HashMap;
use std::path::Path;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use glam::{Affine3A, Vec3};
use horizon::components3d::{self, AssetPath, BlockMesh3D, Mesh3D, MeshShapes3D, PrototypeBlock3D};
use horizon::render3d::nanite::mesh3d::import::{self, FolderFiles, ImportFiles};
use horizon::scene::{EntityId, World};

use super::block_mesh;
use super::document::{Bounds, Document};
use super::world3d::DocumentWorld3D;

pub(super) struct Catalogue<T> {
    files: Option<Vec<String>>,
    entries: HashMap<String, T>,
    reading: Option<Receiver<HashMap<String, T>>>,
}

impl<T> Default for Catalogue<T> {
    fn default() -> Self {
        Self { files: None, entries: HashMap::new(), reading: None }
    }
}

impl<T: Send + 'static> Catalogue<T> {
    pub fn start(
        &mut self,
        files: Vec<String>,
        read: impl FnOnce(Vec<String>) -> HashMap<String, T> + Send + 'static,
    ) -> Result<(), String> {
        if self.files.as_ref() == Some(&files) {
            return Ok(());
        }
        let (send, receive) = channel();
        let names = files.clone();
        std::thread::Builder::new().name("hex-building-assets".into()).spawn(move || {
            let _ = send.send(read(names));
        }).map_err(|why| format!("Can't start reading project assets. {why}"))?;
        self.files = Some(files);
        self.reading = Some(receive);
        Ok(())
    }

    pub fn poll(&mut self) -> bool {
        let Some(reading) = &self.reading else { return false };
        match reading.try_recv() {
            Ok(entries) => self.entries = entries,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => self.files = None,
        }
        self.reading = None;
        true
    }

    pub fn busy(&self) -> bool {
        self.reading.is_some()
    }

    pub fn entries(&self) -> &HashMap<String, T> {
        &self.entries
    }

    pub fn invalidate(&mut self) {
        *self = Self::default();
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
            if let Some(at) = block_bounds(root, world, id) {
                widen(&mut corners, at, place);
            }
            for mesh in entity
                .enabled_components::<Mesh3D>()
                .filter(|mesh| !mesh.asset.is_empty())
            {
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
