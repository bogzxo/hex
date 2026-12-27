//! What Hex says about the models of the open 3D scene: how far they are, what they hold, and why one of them
//! can't be shown. They are cooked by the same service that the view draws from, so nothing is done twice.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::SystemTime;

use glam::Affine3;
use horizon::assets3d::{AssetPath, CookService, CookState, CookTicket, MeshSource};
use horizon::components3d::Material3D;
use horizon::render3d::GpuLayer;
use horizon::render3d::nanite::mesh3d::import::ImportedMaterial;
use horizon::render3d::nanite::mesh3d::rig::Rig;
use horizon::render3d::nanite::{CollisionMesh, CookOptions};
use horizon_graphics::Image;

use super::document::{Document, field_value, unquote};
use super::model_picture::Shape;

const MESH: &str = "Mesh3D";
/// Above that a file is only prepared for a scene that has the model, and not for its card alone.
const LARGEST: u64 = 32 << 20;

struct Model {
    ticket: CookTicket,
    /// Percent that were said last, `None` once there is nothing more to say.
    waits: Option<u32>,
}

pub(super) struct Models {
    library: Arc<Mutex<CookService>>,
    root: PathBuf,
    models: HashMap<String, Model>,
    /// Which of them each viewport has, by its layer.
    needed: HashMap<GpuLayer, Vec<String>>,
    /// One that no scene here has. It is prepared only for its card.
    shown: Option<(PathBuf, Model)>,
    /// The files whose cards had their turn, and when each was written.
    had: HashMap<PathBuf, Option<SystemTime>>,
    /// The text they were found in.
    revision: Option<u64>,
    /// Pictures of models for their cards, drawn on a thread of their own.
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

fn written(file: &Path) -> Option<SystemTime> {
    std::fs::metadata(file).ok()?.modified().ok()
}

/// How much there is to read for a model. A `.gltf` has its triangles in a file beside it.
fn size_of(file: &Path) -> u64 {
    let size = |file: &Path| std::fs::metadata(file).map_or(0, |about| about.len());
    let beside = file.extension().is_some_and(|end| end.eq_ignore_ascii_case("gltf"));
    size(file) + if beside { size(&file.with_extension("bin")) } else { 0 }
}

/// A count as one reads it: 1.24 M.
fn short(count: u64) -> String {
    match count as f64 {
        n if n >= 1e6 => format!("{:.2} M", n / 1e6),
        n if n >= 1e3 => format!("{:.1} K", n / 1e3),
        _ => count.to_string(),
    }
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
        emissive: from.emissive.to_array().map(shown).into(),
        emissive_strength: from.emissive_strength,
        normal_strength: from.normal_strength,
        occlusion: from.occlusion,
        clearcoat: from.clearcoat,
        clearcoat_roughness: from.clearcoat_roughness,
        opacity: from.opacity,
        ior: from.ior,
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
            shown: None,
            had: HashMap::new(),
            revision: None,
            pictures: channel(),
            drawing: 0,
        }
    }

    /// Prepares the next of these files for its card, once nothing else is under way. The scene comes first, and then the small
    /// files, so that a single large one doesn't leave all others without a picture.
    pub fn show(&mut self, files: &[PathBuf], news: &mut Vec<News>) {
        if self.shown.is_some() || self.models.values().any(|model| model.waits.is_some()) {
            return;
        }
        let mut next = None;
        for file in files {
            if self.had.contains_key(file) {
                continue;
            }
            let size = size_of(file);
            if size > LARGEST {
                self.had.insert(file.clone(), written(file));
                news.push(News::Says(file.clone(), format!("{} MB", size >> 20)));
            } else if next.is_none_or(|(least, _)| size < least) {
                next = Some((size, file));
            }
        }
        let Some((_, file)) = next else { return };
        self.had.insert(file.clone(), written(file));
        let Ok(path) = file.strip_prefix(&self.root) else { return };
        let path = path.to_string_lossy().replace('\\', "/");
        let mut library = self.library.lock().unwrap_or_else(PoisonError::into_inner);
        let ticket = library.request(MeshSource::File(AssetPath::new(&path)), CookOptions::default());
        self.shown = Some((file.clone(), Model { ticket, waits: Some(u32::MAX) }));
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
                self.models.insert(path.clone(), Model { ticket, waits: Some(u32::MAX) });
            }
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
        let shown = self.shown.iter_mut().map(|(_, model)| model);
        for model in self.models.values_mut().chain(shown) {
            model.waits = Some(u32::MAX);
        }
        self.had.retain(|file, then| written(file) == *then);
    }

    /// Whether a model of the scene is still on its way.
    pub fn is_busy(&self) -> bool {
        self.models.values().any(|model| model.waits.is_some())
    }

    /// Takes what is new. Whether something is still on its way.
    pub fn poll(&mut self, news: &mut Vec<News>) -> bool {
        while let Ok((file, picture)) = self.pictures.1.try_recv() {
            self.drawing -= 1;
            news.extend(picture.map(|picture| News::Picture(file, picture)));
        }
        if self.shown.is_none() && self.models.values().all(|model| model.waits.is_none()) {
            return self.drawing > 0;
        }
        let mut ready = Vec::new();
        let mut library = self.library.lock().unwrap_or_else(PoisonError::into_inner);
        // After the one for a card comes the next.
        let mut waits = self.shown.is_some();
        let of_scene = self.models.iter_mut().map(|(path, model)| {
            (self.root.join(AssetPath::new(path).file()), Some(path), model)
        });
        let of_card = self.shown.iter_mut().map(|(file, model)| (file.clone(), None, model));
        for (file, path, model) in of_scene.chain(of_card) {
            let Some(said) = model.waits else { continue };
            let state = library.update(model.ticket).or_else(|| library.state(model.ticket));
            let percent = match state {
                Some(CookState::Ready(cooked)) => {
                    let header = cooked.mesh.header();
                    ready.push((file.clone(), cooked.clone()));
                    // A card has room for no more than that.
                    let count = header.source_triangles;
                    let text = format!("{} triangle{}", short(count), if count == 1 { "" } else { "s" });
                    self.had.insert(file.clone(), written(&file));
                    news.push(News::Says(file, text));
                    model.waits = None;
                    continue;
                }
                Some(CookState::Failed(why)) => {
                    self.had.insert(file.clone(), written(&file));
                    news.push(News::CannotShow(file, why.to_string()));
                    // A file that nothing uses says it only on its card.
                    news.extend(path.map(|path| News::Problem(format!("{path} can't be shown: {why}"))));
                    model.waits = None;
                    continue;
                }
                Some(CookState::Cooking { progress }) => (progress * 100.0) as u32,
                Some(CookState::Waiting) | None => 0,
            };
            waits = true;
            if percent != said {
                model.waits = Some(percent);
                news.push(News::Says(file, format!("Preparing, {percent} %")));
            }
        }
        if let Some((_, model)) = self.shown.take_if(|(_, model)| model.waits.is_none()) {
            library.release(model.ticket);
        }
        drop(library);
        if !ready.is_empty() {
            let (count, send) = (ready.len(), self.pictures.0.clone());
            let draw = move || {
                for (file, cooked) in ready {
                    let mut shape = Shape::default();
                    shape.add_model(Affine3::IDENTITY, &cooked, None);
                    let picture = shape.draw();
                    // Nobody waits for it any more when the project was closed.
                    if send.send((file, picture)).is_err() {
                        return;
                    }
                }
            };
            if std::thread::Builder::new().name("model pictures".into()).spawn(draw).is_ok() {
                self.drawing += count;
            }
        }
        waits || self.drawing > 0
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
