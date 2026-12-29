//! Cooks the models of a project behind everything else, so that its scenes open without waiting. It begins when the project opens
//! and when files come or change, and it goes on while the window is minimized. What a scene that is open waits for goes first.

use std::path::Path;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::{Duration, Instant};

use horizon::assets3d::CookService;
use horizon::scene3d::wanted_ahead;

/// For so long files may still be on their way, as when somebody copies a folder into the project.
const SETTLES: Duration = Duration::from_secs(1);
/// How often it looks for what has ended.
const EVERY: Duration = Duration::from_millis(50);
/// How often the status bar gets another number, and how long nothing is told of what was cooked before and is only looked up.
const TOLD_EVERY: Duration = Duration::from_secs(1);
const QUIET_FOR: Duration = Duration::from_secs(3);

/// What is cooked ahead of the project whose models a [`Library3D`](super::library3d::Library3D) has.
pub(super) struct Ahead {
    cooks: Weak<Mutex<CookService>>,
    shared: Arc<Shared>,
}

#[derive(Default)]
struct Shared {
    /// The newest list that somebody asked for, and the newest that the service has.
    asked: AtomicU64,
    given: AtomicU64,
    /// What the status bar says is left.
    told: AtomicUsize,
}

impl Ahead {
    pub fn new(cooks: &Arc<Mutex<CookService>>) -> Self {
        Self { cooks: Arc::downgrade(cooks), shared: Arc::default() }
    }

    /// Cooks what these scenes and prefabs show, those of the first one first, and then the other models. Paths are places in the
    /// project. Whatever an earlier call has left goes on until the new list is there, and what is cooked isn't cooked again.
    pub fn look(&self, root: &Path, documents: Vec<String>, models: Vec<String>) {
        let round = self.shared.asked.fetch_add(1, Ordering::AcqRel) + 1;
        let (cooks, shared, root) = (self.cooks.clone(), self.shared.clone(), root.to_owned());
        let work = move || {
            let is_newest = || shared.asked.load(Ordering::Acquire) == round;
            std::thread::sleep(SETTLES);
            let there_is_a_project = || is_newest() && cooks.strong_count() > 0;
            let Some(list) = there_is_a_project().then(|| wanted_ahead(&root, &documents, &models, &there_is_a_project)).flatten() else { return };
            {
                let Some(cooks) = cooks.upgrade() else { return };
                let mut cooks = cooks.lock().unwrap_or_else(PoisonError::into_inner);
                // Taken under the lock, so that no older list comes after a newer one.
                if shared.given.load(Ordering::Acquire) > round {
                    return;
                }
                shared.given.store(round, Ordering::Release);
                cooks.cook_ahead(list);
            }
            shared.tend(&cooks, round);
        };
        // Without a thread the models are cooked when a scene shows them.
        _ = std::thread::Builder::new().name("cook ahead".into()).spawn(work);
    }

    /// How many are left, for the status bar. 0 while there is nothing to say.
    pub fn left(&self) -> usize {
        self.shared.told.load(Ordering::Relaxed)
    }
}

impl Shared {
    /// Until nothing is left, a newer list is there or the project is closed.
    fn tend(&self, cooks: &Weak<Mutex<CookService>>, round: u64) {
        let began = Instant::now();
        let mut said = None;
        loop {
            std::thread::sleep(EVERY);
            if self.given.load(Ordering::Acquire) != round {
                return;
            }
            let Some(cooks) = cooks.upgrade() else { return };
            let left = cooks.lock().unwrap_or_else(PoisonError::into_inner).tend_ahead().left;
            drop(cooks);
            let may_say = began.elapsed() > QUIET_FOR && said.is_none_or(|at: Instant| at.elapsed() > TOLD_EVERY);
            if left == 0 || may_say {
                said = Some(Instant::now());
                if self.told.swap(left, Ordering::Relaxed) != left {
                    crate::answers::wake();
                }
            }
            if left == 0 {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::EngineWorkspaceView;
    use super::*;
    use horizon::assets3d::{AssetPath, CookState, MeshSource};
    use horizon::core::threading::WorkScheduler;
    use horizon::render3d::nanite::CookOptions;

    #[test]
    fn the_models_of_a_project_are_cooked_before_somebody_opens_a_scene() {
        let root = std::env::temp_dir().join(format!("hex-ahead-{}", std::process::id()));
        std::fs::create_dir_all(root.join("scenes")).unwrap();
        // Another shape in every run, since all projects share one cache.
        let height = 1.0 + f64::from(std::process::id()) / 1e6;
        let model = format!("v 0 0 0\nv 1 0 0\nv 1 {height} 0\nv 0 1 0\nv 0 0 1\nf 1 2 3 4\nf 1 2 5\nf 2 3 5\nf 3 4 5\nf 4 1 5\n");
        std::fs::write(root.join("gate.obj"), &model).unwrap();
        std::fs::write(root.join("bell.obj"), model.replace("v 1 0 0", "v 2 0 0")).unwrap();
        std::fs::write(root.join("scenes/Yard.scene.hor"), "scene 3d\nentity Gate { Mesh3D mesh { asset: \"gate.obj\" } }").unwrap();
        let cooks = Arc::new(Mutex::new(CookService::new(&root, WorkScheduler::new(2)).never_more()));
        let ahead = Ahead::new(&cooks);
        ahead.look(&root, vec!["scenes/Yard.scene.hor".into()], vec!["bell.obj".into(), "gate.obj".into()]);
        let began = Instant::now();
        while cooks.lock().unwrap().stats().meshes_cooked < 2 {
            assert!(began.elapsed() < Duration::from_secs(60), "they are never cooked");
            std::thread::sleep(EVERY);
        }
        let ticket = cooks.lock().unwrap().request(MeshSource::File(AssetPath::new("gate.obj")), CookOptions::default());
        while !matches!(cooks.lock().unwrap().state(ticket), Some(CookState::Ready(_))) {
            assert!(began.elapsed() < Duration::from_secs(60), "the scene never gets it");
            std::thread::sleep(EVERY);
        }
        assert_eq!(cooks.lock().unwrap().stats().meshes_cooked, 2, "it was there");
        assert_eq!(ahead.left(), 0);
        let mut view = EngineWorkspaceView::new();
        view.set_workspace_data(Some(root.clone()), None);
        view.cook_ahead();
        assert!(view.library3d.there().is_none(), "nobody trusts the folder yet");
        view.set_trusted(true);
        assert!(view.library3d.there().is_some());
        _ = std::fs::remove_dir_all(root);
    }
}
