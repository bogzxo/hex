//! What Hex says about the models of the open 3D scene: how far they are, what they hold, and why one of them
//! can't be shown. They are cooked by the same service that the view draws from, so nothing is done twice.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::SystemTime;

use horizon::assets3d::{AssetPath, CookService, CookState, CookTicket, MeshSource};
use horizon::components3d::Material3D;
use horizon::render3d::nanite::mesh3d::rig::Rig;
use horizon::render3d::nanite::{CollisionMesh, CookOptions};
use horizon_graphics::Image;

use super::document::{Document, field_value, unquote};
use super::model_picture;

const MESH: &str = "NaniteMesh3D";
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

impl Models {
    pub fn new(library: Arc<Mutex<CookService>>, root: &Path) -> Self {
        Self {
            library,
            root: root.to_owned(),
            models: HashMap::new(),
            shown: None,
            had: HashMap::new(),
            revision: None,
            pictures: channel(),
            drawing: 0,
        }
    }

    /// Prepares the next of these files for its card, once nothing else is under way. The scene comes first.
    pub fn show(&mut self, files: &[PathBuf], news: &mut Vec<News>) {
        if self.shown.is_some() || self.models.values().any(|model| model.waits.is_some()) {
            return;
        }
        for file in files {
            if self.had.contains_key(file) {
                continue;
            }
            self.had.insert(file.clone(), written(file));
            let Ok(path) = file.strip_prefix(&self.root) else { continue };
            let size = size_of(file);
            if size > LARGEST {
                news.push(News::Says(file.clone(), format!("{} MB", size >> 20)));
                continue;
            }
            let path = path.to_string_lossy().replace('\\', "/");
            let mut library = self.library.lock().unwrap_or_else(PoisonError::into_inner);
            let ticket = library.request(MeshSource::File(AssetPath::new(&path)), CookOptions::default());
            self.shown = Some((file.clone(), Model { ticket, waits: Some(u32::MAX) }));
            return;
        }
    }

    /// Finds the models a document names. Costs nothing while the text is the same.
    pub fn read(&mut self, document: &Document) {
        if self.revision.replace(document.revision()) == Some(document.revision()) {
            return;
        }
        let mut before = std::mem::take(&mut self.models);
        let mut library = self.library.lock().unwrap_or_else(PoisonError::into_inner);
        for component in document.entities.iter().flat_map(|node| &node.components).filter(|part| part.kind == MESH) {
            let Some(path) = field_value(&component.fields, &document.source, &["asset"]).map(unquote) else {
                continue;
            };
            if path.is_empty() || self.models.contains_key(&*path) {
                continue;
            }
            let model = before.remove(&*path).unwrap_or_else(|| Model {
                ticket: library.request(MeshSource::File(AssetPath::new(&path)), CookOptions::default()),
                waits: Some(u32::MAX),
            });
            self.models.insert(path.to_string(), model);
        }
        for model in before.into_values() {
            library.release(model.ticket);
        }
    }

    /// The material that the first slot of a model came with, as an entity has it, and whether it has maps of its own,
    /// which no field can name. `None` until the model is cooked, and for one without.
    pub fn material(&self, asset: &str) -> Option<(Material3D, bool)> {
        let library = self.library.lock().unwrap_or_else(PoisonError::into_inner);
        let CookState::Ready(cooked) = library.state(self.models.get(asset)?.ticket)? else { return None };
        let from = cooked.materials.first()?.as_ref()?;
        // A model has its colours in linear light and a scene as one mixes them on a screen.
        let shown = |light: f32| {
            let light = light.clamp(0.0, 1.0);
            if light <= 0.003_130_8 { light * 12.92 } else { 1.055 * light.powf(1.0 / 2.4) - 0.055 }
        };
        let [r, g, b, a] = from.base_color.to_array();
        let material = Material3D {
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
            ..Material3D::default()
        };
        let maps = [from.base_color_map, from.normal_map, from.orm_map, from.emissive_map];
        Some((material, maps.iter().any(Option::is_some)))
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
                    let colors = model_picture::colors_of(&cooked.materials, &cooked.collision);
                    ready.push((file.clone(), cooked.collision.clone(), colors));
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
                    news.push(News::Says(file, "Can't be shown".into()));
                    // Why a file that nothing uses is broken can wait until something does.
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
                news.push(News::Says(file, format!("Preparing {percent} %")));
            }
        }
        if let Some((_, model)) = self.shown.take_if(|(_, model)| model.waits.is_none()) {
            library.release(model.ticket);
        }
        drop(library);
        if !ready.is_empty() {
            let (count, send) = (ready.len(), self.pictures.0.clone());
            let draw = move || {
                for (file, mesh, colors) in ready {
                    let picture = model_picture::draw_colored(&mesh.positions, &mesh.indices, colors);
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
