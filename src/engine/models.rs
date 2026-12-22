//! What Hex says about the models of the open 3D scene: how far they are, what they hold, and why one of them
//! can't be shown. They are cooked by the same service that the view draws from, so nothing is done twice.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use horizon::assets3d::{AssetPath, CookService, CookState, CookTicket, MeshSource};
use horizon::render3d::nanite::{CookOptions, MeshAsset};

use super::document::{Document, field_value, unquote};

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
}

/// Something new about a model.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum News {
    /// For its card among the assets.
    Says(PathBuf, String),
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
        Self { library, root: root.to_owned(), models: HashMap::new(), revision: None }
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
        if self.models.values().all(|model| model.waits.is_none()) {
            return false;
        }
        let library = self.library.lock().unwrap_or_else(PoisonError::into_inner);
        let mut waits = false;
        for (path, model) in &mut self.models {
            let Some(said) = model.waits else { continue };
            let file = self.root.join(AssetPath::new(path).file());
            let state = library.update(model.ticket).or_else(|| library.state(model.ticket));
            let percent = match state {
                Some(CookState::Ready(cooked)) => {
                    let header = cooked.mesh.header();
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
        waits
    }
}
