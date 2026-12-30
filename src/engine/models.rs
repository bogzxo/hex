//! The models of the open 3D scene: what they hold, and why one of them can't be shown. They are cooked by the same service that
//! the view draws from, so nothing is done twice. One that is too large to be read for its card gets its thumbnail from here.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};

use glam::Affine3;
use horizon::assets3d::thumbnails::{ThumbnailScene, ThumbnailStore, too_large, triangles};
use horizon::assets3d::{AssetPath, CookService, CookState, CookTicket, MeshSource};
use horizon::components3d::{Material3D, MaterialCoat3D, MaterialEmission3D, MaterialGlass3D};
use horizon::render3d::GpuLayer;
use horizon::render3d::nanite::mesh3d::import::ImportedMaterial;
use horizon::render3d::nanite::mesh3d::rig::Rig;
use horizon::render3d::nanite::{CollisionMesh, CookOptions};
use horizon_graphics::Image;

use super::document::{Document, field_value, unquote};
use super::thumbs;

const MESH: &str = "Mesh3D";

struct Model {
    ticket: CookTicket,
    /// Whether it is still on its way.
    waits: bool,
}

pub(super) struct Models {
    library: Arc<Mutex<CookService>>,
    root: PathBuf,
    models: HashMap<String, Model>,
    /// Which of them each viewport has, by its layer.
    needed: HashMap<GpuLayer, Vec<String>>,
    kept: ThumbnailStore,
    /// The text they were found in.
    revision: Option<u64>,
    /// Pictures of models that are too large to be read for their cards alone, drawn on a thread of their own.
    pictures: (Sender<Drawn>, Receiver<Drawn>),
    /// How many of them are still to come.
    drawing: usize,
}

type Drawn = (PathBuf, Option<Image>);

/// Something new about a model.
#[derive(Clone, Debug)]
pub(super) enum News {
    /// For its card among the assets.
    Says(PathBuf, String),
    /// Its card can't show it, and why.
    CannotShow(PathBuf, String),
    /// What it looks like, for its card.
    Picture(PathBuf, Image),
    /// It can't be shown, and why.
    Problem(String),
}

/// The first slot that none of these names is for. An empty one is for the first slot.
fn next_slot(slots: &[String], taken: &[String]) -> Option<usize> {
    let mut free = slots.iter().enumerate().filter(|(at, slot)| !taken.iter().any(|name| if name.is_empty() { *at == 0 } else { name == *slot }));
    free.next().map(|(at, _)| at)
}

/// A material that a model came with, as an entity has it. No field can name its pictures, so it keeps those of the model.
fn own_material(from: &ImportedMaterial) -> Material3D {
    // A model has its colours in linear light and a scene as one mixes them on a screen.
    let shown = |light: f32| {
        let light = light.clamp(0.0, 1.0);
        if light <= 0.003_130_8 { light * 12.92 } else { 1.055 * light.powf(1.0 / 2.4) - 0.055 }
    };
    let [r, g, b, a] = from.base_color.to_array();
    let maps = [from.base_color_map, from.normal_map, from.orm_map, from.emissive_map];
    Material3D {
        base_color: [shown(r), shown(g), shown(b), a].into(),
        metallic: from.metallic,
        roughness: from.roughness,
        normal_strength: from.normal_strength,
        occlusion: from.occlusion,
        emission: MaterialEmission3D { color: from.emissive.to_array().map(shown).into(), strength: from.emissive_strength },
        coat: MaterialCoat3D { strength: from.clearcoat, roughness: from.clearcoat_roughness },
        glass: MaterialGlass3D { opacity: from.opacity, ior: from.ior },
        alpha_cutout: from.alpha_cutout,
        two_sided: from.two_sided,
        translucency: from.translucency,
        unlit: from.unlit,
        uv_scale: from.uv_scale,
        model_maps: maps.iter().any(Option::is_some),
        ..Material3D::default()
    }
}

impl Models {
    pub fn new(library: Arc<Mutex<CookService>>, root: &Path) -> Self {
        Self {
            library,
            root: root.to_owned(),
            models: HashMap::new(),
            needed: HashMap::new(),
            kept: thumbs::kept(),
            revision: None,
            pictures: channel(),
            drawing: 0,
        }
    }

    /// Finds the models a document names, for the viewport on this layer. Costs nothing while the text is the same.
    pub fn read(&mut self, layer: GpuLayer, document: &Document) {
        if self.revision.replace(document.revision()) == Some(document.revision()) {
            return;
        }
        let mut named = HashSet::new();
        let meshes = document.entities.iter().flat_map(|node| &node.components).filter(|part| part.kind == MESH);
        let paths = meshes.filter_map(|mesh| field_value(&mesh.fields, &document.source, &["asset"]).map(unquote));
        let paths = paths.filter(|path| !path.is_empty() && named.insert(path.to_string()));
        let paths = paths.map(|path| path.to_string()).collect();
        self.need(layer, paths);
    }

    /// These are the models that the viewport on this layer has from now on. A model is cooked once however many have it, and
    /// is let go when none has it any more.
    pub fn need(&mut self, layer: GpuLayer, paths: Vec<String>) {
        self.needed.insert(layer, paths);
        let mut library = self.library.lock().unwrap_or_else(PoisonError::into_inner);
        let needed = self.needed.values().flatten().collect::<HashSet<_>>();
        self.models.retain(|path, model| {
            let stays = needed.contains(path);
            if !stays {
                library.release(model.ticket);
            }
            stays
        });
        for path in &self.needed[&layer] {
            if !self.models.contains_key(path) {
                let ticket = library.request(MeshSource::File(AssetPath::new(path)), CookOptions::default());
                self.models.insert(path.clone(), Model { ticket, waits: true });
            }
        }
    }

    /// The viewport or panel on this layer has no models any more.
    pub fn let_go(&mut self, layer: GpuLayer) {
        if self.needed.get(&layer).is_some_and(|paths| !paths.is_empty()) {
            self.need(layer, vec![]);
        }
    }

    /// The material that a model came with on the first of its slots that `taken`, the names of those with one of their own, leaves
    /// over, as an entity has it. An empty name there is that of the first slot. `None` until the model is cooked, and `Some(None)` where
    /// each slot has one.
    pub fn material(&self, asset: &str, taken: &[String]) -> Option<Option<Material3D>> {
        let library = self.library.lock().unwrap_or_else(PoisonError::into_inner);
        let CookState::Ready(cooked) = library.state(self.models.get(asset)?.ticket)? else { return None };
        let of = |slot: usize| {
            let own = cooked.materials.get(slot).and_then(Option::as_ref).map(own_material);
            Material3D { slot: cooked.slots[slot].clone(), ..own.unwrap_or_default() }
        };
        Some(next_slot(&cooked.slots, taken).map(of))
    }

    /// The mesh of a model that physics uses, once it is there.
    pub fn mesh(&self, asset: &str) -> Option<Arc<CollisionMesh>> {
        let library = self.library.lock().unwrap_or_else(PoisonError::into_inner);
        let CookState::Ready(cooked) = library.state(self.models.get(asset)?.ticket)? else { return None };
        Some(cooked.collision.clone())
    }

    /// Triangles of a model as its file has them, all of its parts together.
    pub fn triangles(&self, asset: &str) -> Option<u64> {
        let library = self.library.lock().unwrap_or_else(PoisonError::into_inner);
        let CookState::Ready(cooked) = library.state(self.models.get(asset)?.ticket)? else { return None };
        Some(cooked.mesh.header().source_triangles)
    }

    /// Why a model can't be shown.
    pub fn fault(&self, asset: &str) -> Option<String> {
        let library = self.library.lock().unwrap_or_else(PoisonError::into_inner);
        let CookState::Failed(why) = library.state(self.models.get(asset)?.ticket)? else { return None };
        Some(format!("Can't read {asset}: {why}"))
    }

    /// The bones and the clips of a model, once it is there. `None` for one without bones.
    pub fn rig(&self, asset: &str) -> Option<Arc<Rig>> {
        let library = self.library.lock().unwrap_or_else(PoisonError::into_inner);
        let CookState::Ready(cooked) = library.state(self.models.get(asset)?.ticket)? else { return None };
        cooked.mesh.rig().cloned()
    }

    /// These files of the project are others now, or any of them if there are none. What came from them is cooked again.
    pub fn changed(&mut self, files: &[PathBuf]) {
        let mut library = self.library.lock().unwrap_or_else(PoisonError::into_inner);
        let path = |file: &PathBuf| Some(AssetPath::new(&file.strip_prefix(&self.root).ok()?.to_str()?.replace('\\', "/")));
        // One that can't be named could be anything.
        match files.iter().map(path).collect::<Option<Vec<_>>>() {
            Some(paths) if !paths.is_empty() => paths.iter().for_each(|path| library.changed(path)),
            _ => library.changed(&AssetPath::default()),
        }
        self.models.values_mut().for_each(|model| model.waits = true);
    }

    /// Whether a model of the scene is still on its way.
    pub fn is_busy(&self) -> bool {
        self.models.values().any(|model| model.waits)
    }

    /// Takes what is new. Whether something is still on its way.
    pub fn poll(&mut self, news: &mut Vec<News>) -> bool {
        while let Ok((file, picture)) = self.pictures.1.try_recv() {
            self.drawing -= 1;
            news.extend(picture.map(|picture| News::Picture(file, picture)));
        }
        if !self.is_busy() {
            return self.drawing > 0;
        }
        let mut ready = Vec::new();
        let library = self.library.lock().unwrap_or_else(PoisonError::into_inner);
        for (path, model) in self.models.iter_mut().filter(|(_, model)| model.waits) {
            let file = self.root.join(AssetPath::new(path).file());
            match library.update(model.ticket).or_else(|| library.state(model.ticket)) {
                Some(CookState::Ready(cooked)) => {
                    if too_large(&file).is_some() {
                        let says = triangles(cooked.mesh.header().source_triangles);
                        news.push(News::Says(file.clone(), says.clone()));
                        ready.push((file, says, cooked.clone()));
                    }
                }
                Some(CookState::Failed(why)) => {
                    news.push(News::CannotShow(file, why.to_string()));
                    news.push(News::Problem(format!("No preview for {path}: {why}")));
                }
                _ => continue,
            }
            model.waits = false;
        }
        drop(library);
        if !ready.is_empty() {
            let (count, send, kept) = (ready.len(), self.pictures.0.clone(), self.kept.clone());
            let draw = move || {
                for (file, says, cooked) in ready {
                    let mut scene = ThumbnailScene::new(thumbs::LARGE);
                    scene.add_model(Affine3::IDENTITY, &cooked, None);
                    let picture = scene.draw();
                    if let Some(picture) = &picture {
                        kept.keep(&file, vec![file.clone(), file.with_extension("bin")], &says, picture);
                    }
                    // Nobody waits for it any more when the project was closed.
                    if send.send((file, picture)).is_err() {
                        return;
                    }
                }
            };
            if std::thread::Builder::new().name("model thumbnails".into()).spawn(draw).is_ok() {
                self.drawing += count;
            }
        }
        self.is_busy() || self.drawing > 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_material_that_is_added_is_for_the_next_slot_of_the_model() {
        let slots = ["Bark", "Leaves", "Twigs"].map(String::from);
        let next = |taken: &[&str]| next_slot(&slots, &taken.iter().map(|name| (*name).to_owned()).collect::<Vec<_>>());
        assert_eq!(next(&[]), Some(0));
        assert_eq!(next(&["Bark"]), Some(1));
        assert_eq!(next(&[""]), Some(1), "one without a name is for the first");
        assert_eq!(next(&["Leaves", ""]), Some(2));
        assert_eq!(next(&["Twigs", "Leaves", "Bark"]), None);
    }

    #[test]
    fn a_model_is_let_go_when_no_viewport_has_it_any_more() {
        let library = Arc::new(Mutex::new(CookService::new(".", horizon::core::threading::WorkScheduler::new(2))));
        let mut models = Models::new(library, Path::new("."));
        let (scene, rig) = (GpuLayer(1), GpuLayer(2));
        let of = |paths: &[&str]| paths.iter().map(|path| (*path).to_owned()).collect::<Vec<_>>();
        let has = |models: &Models| {
            let mut paths = models.models.keys().cloned().collect::<Vec<_>>();
            paths.sort();
            paths
        };
        models.need(scene, of(&["a.obj", "b.obj"]));
        let ticket = models.models["b.obj"].ticket;
        models.need(rig, of(&["b.obj", "c.obj"]));
        assert_eq!(models.models["b.obj"].ticket, ticket, "it is cooked twice");
        models.need(scene, of(&["a.obj"]));
        assert_eq!(has(&models), ["a.obj", "b.obj", "c.obj"]);
        models.need(rig, vec![]);
        assert_eq!(has(&models), ["a.obj"]);
    }

    #[test]
    fn a_leaf_that_is_taken_over_says_how_much_light_comes_through() {
        let leaf = ImportedMaterial { translucency: 0.6, two_sided: true, base_color_map: Some(0), ..Default::default() };
        let own = Material3D { slot: "Leaves".into(), ..own_material(&leaf) };
        let text = crate::engine::schema3d::changed("Material3D", own);
        let of = |field: &str| text.iter().find(|(name, _)| name == field).map(|(_, value)| value.as_str());
        assert_eq!((of("slot"), of("translucency"), of("two_sided"), of("model_maps")), (Some("\"Leaves\""), Some("0.6"), Some("true"), Some("true")));
        assert_eq!(own_material(&ImportedMaterial::default()).translucency, 0.0);
    }
}
