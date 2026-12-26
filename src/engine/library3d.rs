//! The models of the open project. They are cooked once for everything in Hex that shows them or asks about them: the
//! scene editor, every other 3D viewport, and the cards among the assets.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use horizon::assets3d::CookService;
use horizon::core::threading::WorkScheduler;
use horizon::scene::World;
use horizon::scene3d::Meshes3D;

use super::models::Models;

pub(super) struct Library3D {
    /// The folder of the project, which its files come from.
    pub root: PathBuf,
    cooks: Arc<Mutex<CookService>>,
    /// What a [`Stage3D`](super::stage3d::Stage3D) draws its meshes from.
    pub meshes: Meshes3D,
    pub models: RefCell<Models>,
}

impl Library3D {
    pub fn new(root: &Path) -> Rc<Self> {
        // Two for the files, and what the machine has to spare for the meshes.
        let workers = std::thread::available_parallelism().map_or(4, |count| (count.get() / 2).clamp(2, 6));
        let cooks = Arc::new(Mutex::new(CookService::new(root, WorkScheduler::new(workers))));
        Rc::new(Self {
            root: root.to_owned(),
            meshes: Meshes3D::shared(cooks.clone()),
            models: RefCell::new(Models::new(cooks.clone(), root)),
            cooks,
        })
    }

    /// Gives a world what it needs from the models that are cooked: shapes for its colliders, bones and clips for its
    /// figures. What was cooked again is given again. Costs nothing while there is nothing new, so it can go before each
    /// tick of a world.
    pub fn provide(&self, world: &mut World) {
        if let Ok(mut cooks) = self.cooks.lock() {
            cooks.provide_collisions(world);
        }
    }
}
