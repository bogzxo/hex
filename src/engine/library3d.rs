//! The models of the open project. They are cooked once for everything in Hex that shows them or asks about them: the
//! scene editor, every other 3D viewport, and the cards among the assets.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use horizon::Frame;
use horizon::assets3d::CookService;
use horizon::components3d::{AssetPath, Growths3D, LookFiles3D};
use horizon::core::diagnostics::SlowRender;
use horizon::core::threading::WorkScheduler;
use horizon::graphics::OwnLayer;
use horizon::scene::World;
use horizon::scene_view::{LOADING, SceneView, Steering, wake};
use horizon::scene3d::Meshes3D;

use super::ahead::Ahead;
use super::models::Models;

pub(super) struct Library3D {
    /// The folder of the project, which its files come from.
    pub root: PathBuf,
    cooks: Arc<Mutex<CookService>>,
    /// What a [`SceneView`](horizon::scene_view::SceneView) draws its meshes from.
    pub meshes: Meshes3D,
    /// The layer of the scene in the viewport. All scenes of the project are drawn on this one, so that the one before is seen
    /// until the next is there.
    pub scene: OwnLayer,
    pub models: RefCell<Models>,
    /// What keeps the models that somebody is about to scatter, which nothing in the scene has yet.
    pub scattered: OwnLayer,
    /// What is cooked before a scene needs it.
    pub ahead: Ahead,
}

/// Brings growth in a viewport up to date with its cooked models before extraction.
pub(super) fn show_growth(world: &mut World, frame: &mut Frame) {
    if !world.resources.contains::<Growths3D>() {
        return;
    }
    if Growths3D::grow(world) {
        wake(frame, 0.0);
    } else if world.resources.get::<Growths3D>().is_some_and(Growths3D::is_growing)
        || world.resources.get::<LookFiles3D>().is_some_and(LookFiles3D::awaits_growth)
    {
        wake(frame, LOADING);
    }
}

/// Holds the models of the open project for everything in one window that shows them. Empty until something does.
#[derive(Clone, Default)]
pub(crate) struct Shelf(Rc<RefCell<Option<Rc<Library3D>>>>);

impl Shelf {
    /// The models of the project in this folder. They are made when the first one asks, and those of another project go.
    pub(super) fn library(&self, root: &Path) -> Rc<Library3D> {
        let mut held = self.0.borrow_mut();
        if let Some(library) = held.as_ref().filter(|library| library.root == root) {
            return library.clone();
        }
        held.insert(Library3D::new(root)).clone()
    }

    /// Those that are there already.
    pub(super) fn there(&self) -> Option<Rc<Library3D>> {
        self.0.borrow().clone()
    }
}

impl Library3D {
    pub fn new(root: &Path) -> Rc<Self> {
        // Two for the files, and what the machine has to spare for the meshes.
        let workers = std::thread::available_parallelism().map_or(4, |count| (count.get() / 2).clamp(2, 6));
        // Somebody works beside it, also while a scene loads.
        let cooks = Arc::new(Mutex::new(CookService::new(root, WorkScheduler::new(workers)).never_more()));
        Rc::new(Self {
            root: root.to_owned(),
            meshes: Meshes3D::shared(cooks.clone()),
            scene: OwnLayer::new(),
            scattered: OwnLayer::new(),
            models: RefCell::new(Models::new(cooks.clone(), root)),
            ahead: Ahead::new(&cooks),
            cooks,
        })
    }

    /// What cooks the models of the project.
    pub fn cooks(&self) -> &Arc<Mutex<CookService>> {
        &self.cooks
    }

    /// Invalidates the looked-up paint without putting the scene's models back into a waiting state.
    pub fn growth_files_changed(&self, files: &[PathBuf]) {
        if let Ok(mut cooks) = self.cooks.lock() {
            let resolved = self.root.canonicalize().ok();
            for file in files {
                let relative = file.strip_prefix(&self.root).ok()
                    .or_else(|| file.strip_prefix(resolved.as_ref()?).ok());
                if let Some(path) = relative.and_then(Path::to_str) {
                    cooks.changed(&AssetPath::new(&path.replace('\\', "/")));
                }
            }
        }
    }

    /// The viewport of a scene that somebody edits.
    pub fn viewport(&self) -> SceneView {
        SceneView::on_layer(&self.meshes, self.scene.clone()).with_steering(Steering::EDIT)
    }

    /// Gives a world what it needs from the models that are cooked: shapes for its colliders, bones and clips for its
    /// figures. What was cooked again is given again. Costs nothing while there is nothing new, so it can go before each
    /// tick of a world.
    pub fn provide(&self, world: &mut World) {
        let _slow = SlowRender::scope("the models of a scene", "give to its world");
        if let Ok(mut cooks) = self.cooks.lock() {
            cooks.provide_collisions(world);
        }
    }
}
