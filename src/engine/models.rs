//! What Hex says about the models of the open 3D scene: how far they are, what they hold, and why one of them
//! can't be shown. They are cooked by the same service that the view draws from, so nothing is done twice.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};

use horizon::assets3d::{AssetPath, CookService, CookState, CookTicket, MeshSource};
use horizon::components3d::Material3D;
use horizon::render3d::nanite::{CollisionMesh, CookOptions};
use horizon_graphics::Image;

use super::document::{Document, field_value, unquote};
use super::model_picture;

const MESH: &str = "NaniteMesh3D";

struct Model {
    ticket: CookTicket,
    /// Percent that were said last, `None` once there is nothing more to say.
    waits: Option<u32>,
}

pub(super) struct Models {
    library: Arc<Mutex<CookService>>,
    root: PathBuf,
    models: HashMap<String, Model>,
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
        Self { library, root: root.to_owned(), models: HashMap::new(), revision: None, pictures: channel(), drawing: 0 }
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

    /// Some file of the project is another one now. What came from it is cooked again.
    pub fn changed(&mut self) {
        let mut library = self.library.lock().unwrap_or_else(PoisonError::into_inner);
        library.changed(&AssetPath::default());
        for model in self.models.values_mut() {
            model.waits = Some(u32::MAX);
        }
    }

    /// Takes what is new. Whether something is still on its way.
    pub fn poll(&mut self, news: &mut Vec<News>) -> bool {
        while let Ok((file, picture)) = self.pictures.1.try_recv() {
            self.drawing -= 1;
            news.extend(picture.map(|picture| News::Picture(file, picture)));
        }
        if self.models.values().all(|model| model.waits.is_none()) {
            return self.drawing > 0;
        }
        let mut ready = Vec::new();
        let library = self.library.lock().unwrap_or_else(PoisonError::into_inner);
        let mut waits = false;
        for (path, model) in &mut self.models {
            let Some(said) = model.waits else { continue };
            let file = self.root.join(AssetPath::new(path).file());
            let state = library.update(model.ticket).or_else(|| library.state(model.ticket));
            let percent = match state {
                Some(CookState::Ready(cooked)) => {
                    let header = cooked.mesh.header();
                    ready.push((file.clone(), cooked.collision.clone(), model_picture::color_of(&cooked.materials)));
                    news.push(News::Says(
                        file,
                        format!(
                            "{} tris, {} clusters, {:.1} MB",
                            short(header.source_triangles),
                            short(header.cluster_count.into()),
                            header.file_bytes as f64 / 1e6
                        ),
                    ));
                    model.waits = None;
                    continue;
                }
                Some(CookState::Failed(why)) => {
                    news.push(News::Says(file, "Can't be shown".into()));
                    news.push(News::Problem(format!("{path} can't be shown: {why}")));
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
        drop(library);
        if !ready.is_empty() {
            let (count, send) = (ready.len(), self.pictures.0.clone());
            let draw = move || {
                for (file, mesh, color) in ready {
                    let picture = model_picture::draw_colored(&mesh.positions, &mesh.indices, |_| color);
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
