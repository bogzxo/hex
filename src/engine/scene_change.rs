//! A model edit on its way back to the scene that requested it.

use std::path::{Path, PathBuf};
use std::time::Instant;

use horizon_agent::Cancel;

use super::EngineWorkspaceView;
use super::document::{Document, FileChange};
use super::file_editor::ProjectTask;
use super::viewport3d::Viewport3D;

pub(super) enum SceneChange {
    Shape(Option<Vec<String>>),
    Cut(Vec<String>),
    Ruin(Vec<String>),
    Growth,
}

impl SceneChange {
    fn finished(self, view: &mut Viewport3D, result: &Result<(), String>, note: Option<&str>) {
        match self {
            Self::Shape(open) => view.shape_write_finished(open, result),
            Self::Cut(of) => view.cut_write_finished(&of, result, note),
            Self::Ruin(of) => view.ruin_write_finished(&of, result),
            Self::Growth => {}
        }
    }

    fn discarded(&self, view: &mut Viewport3D) {
        match self {
            Self::Shape(_) => view.shape_write_discarded(),
            Self::Cut(of) => view.cut_write_discarded(of),
            Self::Ruin(of) => view.ruin_write_discarded(of),
            Self::Growth => {}
        }
    }
}

/// A worker can leave behind a file that is only needed if its edit is accepted.
#[derive(Default)]
pub(super) struct SceneFiles {
    pub(super) keep: Option<Box<dyn FnOnce() + Send>>,
    pub(super) note: Option<String>,
    pub(super) changes: Vec<FileChange>,
}

pub(super) struct ShapeSave {
    pub(super) path: PathBuf,
    revision: u64,
    cancel: Cancel,
    change: SceneChange,
    task: ProjectTask<Result<(String, SceneFiles), String>>,
    pub(super) save_scene: bool,
    discarded: bool,
}

impl EngineWorkspaceView {
    pub(super) fn start_scene_change(
        &mut self,
        change: SceneChange,
        work: impl FnOnce(&Path, &mut Document, &Cancel) -> Result<SceneFiles, String> + Send + 'static,
    ) -> bool {
        let (Some(root), Some(document)) = (&self.project, &self.document) else { return false };
        if self.saves.shape_save.is_some() {
            self.result(Err("A scene change is still being saved.".into()));
            return false;
        }
        let path = document.path.clone();
        let revision = document.revision();
        let snapshot = (root.clone(), path.clone(), document.source.clone());
        let cancel = Cancel::default();
        let worker_cancel = cancel.clone();
        #[cfg(test)]
        let hold = self.saves.hold_shape_change.take();
        let mut task = ProjectTask::default();
        match task.start_with(snapshot, move |(root, path, source)| {
            #[cfg(test)]
            if let Some(gate) = hold {
                let (lock, ready) = &*gate;
                let mut held = lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                while *held {
                    held = ready.wait(held).unwrap_or_else(std::sync::PoisonError::into_inner);
                }
            }
            let mut draft = Document::parse(path, source)?;
            let files = work(&root, &mut draft, &worker_cancel)?;
            Ok((draft.source, files))
        }) {
            Ok(()) => {
                self.saves.shape_failure.take_if(|(file, _)| *file == path);
                self.saves.shape_save = Some(ShapeSave {
                    path, revision, cancel, change, task, save_scene: false, discarded: false,
                });
                true
            }
            Err((_, why)) => {
                self.result(Err(why));
                false
            }
        }
    }

    pub(super) fn cut_saving(&self) -> bool {
        self.saves.shape_save.as_ref().is_some_and(|save| {
            matches!(save.change, SceneChange::Cut(_))
                && !save.discarded
                && self.document.as_ref().is_some_and(|doc| doc.path == save.path)
        })
    }

    pub(super) fn ruin_saving(&self) -> bool {
        self.saves.shape_save.as_ref().is_some_and(|save| {
            matches!(save.change, SceneChange::Ruin(_))
                && !save.discarded
                && self.document.as_ref().is_some_and(|doc| doc.path == save.path)
        })
    }

    pub(super) fn shape_saving_path(&self) -> Option<PathBuf> {
        self.saves.shape_save.as_ref().filter(|save| !save.discarded || save.save_scene).map(|save| save.path.clone())
    }

    pub(super) fn growth_preset_saving(&self) -> bool {
        self.saves.shape_save.as_ref().is_some_and(|save| matches!(save.change, SceneChange::Growth))
    }

    pub(super) fn take_shape_change(&mut self, until: Option<Instant>) -> Option<(PathBuf, bool, Result<(), String>)> {
        let result = self.saves.shape_save.as_mut()?.task.finish(until)?;
        let save = self.saves.shape_save.take().unwrap();
        if save.discarded {
            return save.save_scene.then_some((save.path, true, Ok(())));
        }
        let shown = self.document.as_ref().is_some_and(|doc| doc.path == save.path);
        let document = if shown { self.document.as_mut() } else { self.open_documents.get_mut(&save.path) };
        let mut note = None;
        let result = result.and_then(|written| written).and_then(|(source, files)| {
            let changed = match save.change {
                SceneChange::Shape(_) => "The scene changed while the shape was saving. Apply the edit again.",
                SceneChange::Cut(_) => "The scene changed while the cut was being applied. Try again.",
                SceneChange::Ruin(_) => "The scene changed while the ruin was being applied. Try again.",
                SceneChange::Growth => "The scene changed while the growth preset was being saved. Try again.",
            };
            let document = document.filter(|doc| (!shown || !self.running) && doc.revision() == save.revision)
                .ok_or(changed)?;
            if files.changes.is_empty() {
                document.change_text(source)?;
            } else {
                let before = document.source.clone();
                document.change_text(source)?;
                document.add_file_changes(&before, files.changes);
                self.names.forget();
            }
            if let Some(keep) = files.keep {
                keep();
            }
            note = files.note;
            Ok(())
        });
        let floor = if result.is_ok()
            && shown
            && let SceneChange::Shape(Some(target)) = &save.change
            && let Some((name, parent)) = target.split_last()
            && let (Some(document), Some(selected)) = (&self.document, self.selected())
            && super::pipeline::path(document, selected).as_slice() == parent
        {
            document.children_of(selected).find(|&child| document.entities[child].name == *name)
        } else {
            None
        };
        if let Some(index) = floor {
            self.choose(vec![index]);
        }
        if let Some(view) = self.view3d.get_mut().as_mut().filter(|view| view.scene_path() == save.path) {
            save.change.finished(view, &result, note.as_deref());
        }
        if let Some(note) = note {
            self.push_console(note, false);
        }
        Some((save.path, save.save_scene, result))
    }

    pub(super) fn discard_shape_change(&mut self, path: &Path) {
        self.stop_scene_change(path, false);
    }

    pub(super) fn stop_cut(&mut self) -> bool {
        if !self.cut_saving() {
            return false;
        }
        let path = self.document.as_ref().unwrap().path.clone();
        self.stop_scene_change(&path, true);
        true
    }

    pub(super) fn stop_ruin(&mut self) -> bool {
        if !self.ruin_saving() {
            return false;
        }
        let path = self.document.as_ref().unwrap().path.clone();
        self.stop_scene_change(&path, true);
        true
    }

    fn stop_scene_change(&mut self, path: &Path, keep_save: bool) {
        if let Some(save) = self.saves.shape_save.as_mut().filter(|save| save.path == path) {
            save.cancel.stop();
            save.discarded = true;
            save.save_scene &= keep_save;
            if let Some(view) = self.view3d.get_mut().as_mut().filter(|view| view.scene_path() == path) {
                save.change.discarded(view);
            }
        }
    }

    #[cfg(test)]
    pub(super) fn hold_next_scene_change(&mut self) -> HoldSceneChange {
        let gate = std::sync::Arc::new((std::sync::Mutex::new(true), std::sync::Condvar::new()));
        self.saves.hold_shape_change = Some(gate.clone());
        HoldSceneChange { gate }
    }

    #[cfg(test)]
    pub(super) fn wait_scene_change_ready(&self) {
        if let Some(save) = &self.saves.shape_save {
            save.task.wait_ready();
        }
    }
}

#[cfg(test)]
pub(super) struct HoldSceneChange {
    gate: std::sync::Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>,
}

#[cfg(test)]
impl HoldSceneChange {
    pub(super) fn release(self) {
        drop(self);
    }
}

#[cfg(test)]
impl Drop for HoldSceneChange {
    fn drop(&mut self) {
        let (lock, ready) = &*self.gate;
        *lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = false;
        ready.notify_all();
    }
}
