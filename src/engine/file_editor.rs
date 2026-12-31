//! Editors for files of the project that are no scenes, such as the rig of a model. One of them can be in front in place of
//! the scene, which stays open behind it as it is. Everything that Hex asks of the open document is asked here first: to draw,
//! to go on, to take an event, to save, to undo, and whether something isn't saved.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Instant;

use glam::Vec2;
use horizon::Frame;
use horizon::graphics::Card;
use horizon_core::Rect;
use horizon_input::{Event, InputEvent, Phase};
use horizon_ui::{Cursor, EventCtx, Paint};

use super::library3d::Library3D;
use super::project_names::Index;
use super::rig3d::{Swap, Wearer};
use super::{EngineWorkspaceView, Regions};

/// What happened while saving a project file.
pub(super) enum ProjectSave {
    Written,
    /// The bytes another program left, or None if it removed the file.
    Changed(Option<Vec<u8>>),
}

/// Resolves a project-relative file, checking existing directories and links as well as the file itself.
pub(super) fn project_file(root: &Path, relative: &Path) -> Result<PathBuf, String> {
    let outside = || format!("{} is outside the project. Choose a file in the project.", relative.display());
    if relative.as_os_str().is_empty() || relative.components().any(|part| !matches!(part, Component::Normal(_))) {
        return Err(outside());
    }
    let root = root.canonicalize().map_err(|why| format!("Can't open project {}: {why}", root.display()))?;
    let mut target = root.clone();
    for part in relative.components() {
        target.push(part.as_os_str());
        match std::fs::symlink_metadata(&target) {
            Ok(_) => {
                target = target.canonicalize().map_err(|why| format!("Can't resolve {}: {why}", target.display()))?;
                if !target.starts_with(&root) {
                    return Err(outside());
                }
            }
            Err(why) if why.kind() == ErrorKind::NotFound => {}
            Err(why) => return Err(format!("Can't inspect {}: {why}", target.display())),
        }
    }
    Ok(target)
}

// Separate editor pages can save the same project file. Serialize their version checks and replacements.
static PROJECT_WRITER: Mutex<()> = Mutex::new(());

/// Compares the on-disk file before the durable writer replaces it.
pub(super) fn save_project_file(
    root: &Path,
    relative: &Path,
    bytes: &[u8],
    accepts_disk: impl FnOnce(Option<&[u8]>) -> bool,
) -> Result<ProjectSave, String> {
    let _writer = PROJECT_WRITER.lock().unwrap_or_else(PoisonError::into_inner);
    let target = project_file(root, relative)?;
    let mut on_disk = None;
    let written = crate::editor::write_atomic_if(&target, bytes, |resolved| {
        let checked = project_file(root, relative).map_err(std::io::Error::other)?;
        if resolved != target || checked != target {
            return Err(std::io::Error::other("The destination changed while saving"));
        }
        on_disk = match std::fs::read(resolved) {
            Ok(bytes) => Some(bytes),
            Err(why) if why.kind() == ErrorKind::NotFound => None,
            Err(why) => return Err(why),
        };
        Ok(accepts_disk(on_disk.as_deref()))
    }).map_err(|why| format!("Can't write {}: {}", relative.display(), std::io::Error::from(why)))?;
    Ok(if written { ProjectSave::Written } else { ProjectSave::Changed(on_disk) })
}

/// Checks the version of a project file before removing it, on the same writer lane as replacements.
pub(super) fn remove_project_file(
    root: &Path,
    relative: &Path,
    accepts_disk: impl FnOnce(Option<&[u8]>) -> bool,
) -> Result<ProjectSave, String> {
    let _writer = PROJECT_WRITER.lock().unwrap_or_else(PoisonError::into_inner);
    let target = project_file(root, relative)?;
    let file = relative.display();
    let on_disk = match std::fs::read(&target) {
        Ok(bytes) => Some(bytes),
        Err(why) if why.kind() == ErrorKind::NotFound => None,
        Err(why) => return Err(format!("Can't read {file}: {why}")),
    };
    if !accepts_disk(on_disk.as_deref()) {
        return Ok(ProjectSave::Changed(on_disk));
    }
    if project_file(root, relative)? != target {
        return Err(format!("{file} changed before it could be removed."));
    }
    match std::fs::remove_file(&target) {
        Err(why) if why.kind() != ErrorKind::NotFound => Err(format!("Can't delete {file}: {why}")),
        _ => Ok(ProjectSave::Written),
    }
}

/// Finds the path chosen in the dialog relative to the project, even when the two use different names for the root.
pub(super) fn copy_relative(root: &Path, target: &Path) -> Result<PathBuf, String> {
    let outside = || format!("{} is outside the project. Choose a file in the project.", target.display());
    if target.components().any(|part| part == Component::ParentDir) {
        return Err(outside());
    }
    if !target.is_absolute() {
        return Ok(target.to_owned());
    }
    if let Ok(relative) = target.strip_prefix(root) {
        return Ok(relative.to_owned());
    }
    let canonical_root = root.canonicalize().map_err(|why| format!("Can't open project {}: {why}", root.display()))?;
    for folder in target.ancestors().skip(1) {
        match folder.canonicalize() {
            Ok(canonical_folder) => {
                let relative = canonical_folder.strip_prefix(&canonical_root).map_err(|_| outside())?;
                let tail = target.strip_prefix(folder).map_err(|_| outside())?;
                return Ok(relative.join(tail));
            }
            Err(why) if why.kind() == ErrorKind::NotFound => {}
            Err(why) => return Err(format!("Can't open folder {}: {why}", folder.display())),
        }
    }
    Err(outside())
}

/// Saves a copy to the file chosen in a dialog that already asked whether to replace it.
pub(super) fn save_confirmed_project_copy(root: &Path, target: &Path, bytes: &[u8]) -> Result<(), String> {
    let relative = copy_relative(root, target)?;
    let file = project_file(root, &relative)?;
    let before = match std::fs::read(&file) {
        Ok(bytes) => Some(bytes),
        Err(why) if why.kind() == ErrorKind::NotFound => None,
        Err(why) => return Err(format!("Can't read {}: {why}", relative.display())),
    };
    match save_project_file(root, &relative, bytes, |on_disk| on_disk == before.as_deref())? {
        ProjectSave::Written => Ok(()),
        ProjectSave::Changed(_) => Err(format!("{} changed before it could be saved. Choose the destination again.", relative.display())),
    }
}

/// Accepts line-ending changes from Git in otherwise identical text files.
pub(super) fn same_project_text(one: Option<&[u8]>, other: Option<&[u8]>) -> bool {
    if one == other {
        return true;
    }
    match (one.and_then(|raw| std::str::from_utf8(raw).ok()), other.and_then(|raw| std::str::from_utf8(raw).ok())) {
        (Some(one), Some(other)) => one.lines().eq(other.lines()),
        _ => false,
    }
}

/// A background operation owned by an editor. Closing waits for any started write to finish.
pub(super) struct ProjectTask<T> {
    pending: Option<(JoinHandle<()>, Receiver<T>)>,
    #[cfg(test)]
    done: Option<Arc<(Mutex<bool>, std::sync::Condvar)>>,
}

impl<T> Default for ProjectTask<T> {
    fn default() -> Self {
        Self {
            pending: None,
            #[cfg(test)]
            done: None,
        }
    }
}

impl<T> Drop for ProjectTask<T> {
    fn drop(&mut self) {
        if let Some((thread, _)) = self.pending.take() {
            let _ = thread.join();
        }
    }
}

impl<T: Send + 'static> ProjectTask<T> {
    pub fn is_pending(&self) -> bool { self.pending.is_some() }

    pub fn start_with<S: Send + 'static>(
        &mut self,
        state: S,
        work: impl FnOnce(S) -> T + Send + 'static,
    ) -> Result<(), (S, String)> {
        if self.is_pending() {
            return Err((state, "A save is already in progress.".into()));
        }
        let (send, receive) = channel();
        #[cfg(test)]
        let done = Arc::new((Mutex::new(false), std::sync::Condvar::new()));
        #[cfg(test)]
        let done_for_thread = done.clone();
        let state = Arc::new(Mutex::new(Some(state)));
        let for_thread = state.clone();
        let thread = std::thread::Builder::new().name("hex-project-save".into()).spawn(move || {
            let state = for_thread.lock().unwrap().take().expect("state for the save");
            let _ = send.send(work(state));
            #[cfg(test)]
            {
                let (lock, ready) = &*done_for_thread;
                *lock.lock().unwrap_or_else(PoisonError::into_inner) = true;
                ready.notify_all();
            }
        });
        match thread {
            Ok(thread) => {
                self.pending = Some((thread, receive));
                #[cfg(test)]
                {
                    self.done = Some(done);
                }
                Ok(())
            }
            Err(why) => {
                let state = state.lock().unwrap().take().expect("state of the unstarted save");
                Err((state, format!("Can't start a project save: {why}")))
            }
        }
    }

    #[cfg(test)]
    pub fn wait_ready(&self) {
        if let Some(done) = &self.done {
            let (lock, ready) = &**done;
            let mut finished = lock.lock().unwrap_or_else(PoisonError::into_inner);
            while !*finished {
                finished = ready.wait(finished).unwrap_or_else(PoisonError::into_inner);
            }
        }
    }

    pub fn finish(&mut self, until: Option<Instant>) -> Option<Result<T, String>> {
        let (_, answer) = self.pending.as_ref()?;
        let result = match until {
            Some(until) => answer.recv_timeout(until.saturating_duration_since(Instant::now())),
            None => answer.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        if matches!(result, Err(RecvTimeoutError::Timeout)) {
            return None;
        }
        if let Some((thread, _)) = self.pending.take() {
            let _ = thread.join();
        }
        Some(result.map_err(|_| "The project save stopped before it could finish.".to_owned()))
    }
}

/// Snapshots wait their turn in the UI, where each result can advance the editor's saved version.
pub(super) struct ProjectQueue<S, T> {
    worker: ProjectTask<T>,
    active: Option<S>,
    waiting: VecDeque<S>,
}

impl<S, T> Default for ProjectQueue<S, T> {
    fn default() -> Self {
        Self { worker: ProjectTask::default(), active: None, waiting: VecDeque::new() }
    }
}

impl<S: Clone + PartialEq + Send + 'static, T: Send + 'static> ProjectQueue<S, T> {
    pub fn is_pending(&self) -> bool {
        self.active.is_some() || !self.waiting.is_empty()
    }

    pub fn requests(&self) -> impl Iterator<Item = &S> {
        self.active.iter().chain(&self.waiting)
    }

    pub fn push(&mut self, request: S) {
        if self.waiting.back().or(self.active.as_ref()) != Some(&request) {
            self.waiting.push_back(request);
        }
    }

    pub fn start_next(&mut self, work: impl FnOnce(S) -> T + Send + 'static) -> Result<(), String> {
        if self.active.is_none() {
            if let Some(next) = self.waiting.pop_front() {
                self.worker.start_with(next.clone(), work).map_err(|(_, why)| why)?;
                self.active = Some(next);
            }
        }
        Ok(())
    }

    pub fn finish(&mut self, until: Option<Instant>) -> Option<Result<T, String>> {
        let answer = self.worker.finish(until)?;
        self.active = None;
        Some(answer)
    }

    pub fn keep_waiting(&mut self, keep: impl FnMut(&mut S) -> bool) {
        self.waiting.retain_mut(keep);
    }

    pub fn discard_waiting(&mut self) {
        self.waiting.clear();
    }
}

/// The text to write and the versions that the editor has approved for replacement.
#[derive(Clone, PartialEq)]
pub(super) struct TextWrite {
    pub path: PathBuf,
    pub text: String,
    pub original: Option<Vec<u8>>,
    pub confirmed: Option<Option<Vec<u8>>>,
}

pub(super) struct TextWritten {
    pub path: PathBuf,
    pub text: String,
    pub result: Result<ProjectSave, String>,
}

impl TextWrite {
    pub fn run(self, root: &Path) -> TextWritten {
        let Self { path, text, original, confirmed } = self;
        let result = save_project_file(root, &path, text.as_bytes(), |disk| {
            same_project_text(disk, original.as_deref()) || confirmed.as_ref().is_some_and(|version| same_project_text(disk, version.as_deref()))
        });
        TextWritten { path, text, result }
    }
}

pub(super) enum TextSaveResult {
    Update(Vec<TextWritten>),
    Copy { source: PathBuf, target: PathBuf, text: String, keep_source: bool, result: Result<(), String> },
}

#[derive(Clone, PartialEq)]
enum TextSave {
    Update(Vec<TextWrite>),
    Copy { source: PathBuf, target: PathBuf, text: String, keep_source: bool },
}

#[derive(Default)]
pub(super) struct TextSaves(ProjectQueue<TextSave, TextSaveResult>);

impl TextSaves {
    pub fn is_pending(&self) -> bool { self.0.is_pending() }

    /// Include a file in Save even if Undo took it back to the disk version while a newer write was pending.
    pub fn writing(&self, path: &Path) -> bool {
        self.0.requests().any(|request| match request {
            TextSave::Update(writes) => writes.iter().any(|write| write.path == path),
            TextSave::Copy { .. } => false,
        })
    }

    pub fn writes(&mut self, root: PathBuf, writes: Vec<TextWrite>) -> Result<(), String> {
        if writes.is_empty() {
            return Ok(());
        }
        self.0.push(TextSave::Update(writes));
        self.start_next(root)
    }

    pub fn copy(&mut self, root: PathBuf, source: PathBuf, target: PathBuf, text: String) -> Result<(), String> {
        self.0.push(TextSave::Copy { source, target, text, keep_source: false });
        self.start_next(root)
    }

    fn start_next(&mut self, root: PathBuf) -> Result<(), String> {
        self.0.start_next(move |next| match next {
            TextSave::Update(writes) => TextSaveResult::Update(writes.into_iter().map(|write| write.run(&root)).collect()),
            TextSave::Copy { source, target, text, keep_source } => {
                let result = save_confirmed_project_copy(&root, &target, text.as_bytes());
                TextSaveResult::Copy { source, target, text, keep_source, result }
            }
        })
    }

    pub fn finish(&mut self, until: Option<Instant>) -> Option<Result<TextSaveResult, String>> {
        self.0.finish(until)
    }

    /// Rebase queued writes against what this page just put on disk.
    pub fn resume(&mut self, root: PathBuf, saved: impl Fn(&Path) -> Option<Vec<u8>>) -> Result<(), String> {
        for request in &mut self.0.waiting {
            if let TextSave::Update(writes) = request {
                for write in writes {
                    write.original = saved(&write.path);
                }
            }
        }
        self.start_next(root)
    }

    /// A conflicted update can't supply the next update's baseline. A copy can still be written.
    pub fn keep_copies(&mut self) {
        self.0.keep_waiting(|request| match request {
            TextSave::Copy { keep_source, .. } => {
                *keep_source = true;
                true
            }
            TextSave::Update(_) => false,
        });
    }

    pub fn discard_waiting(&mut self) {
        self.0.discard_waiting();
    }
}

#[cfg(test)]
mod project_save_tests {
    use super::*;

    #[test]
    fn copies_stay_in_the_project() {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let outside_file = outside.path().join("outside.material.hor");
        assert!(save_confirmed_project_copy(root.path(), &outside_file, b"outside").is_err());
        assert!(save_confirmed_project_copy(root.path(), Path::new("../outside.material.hor"), b"outside").is_err());
        assert!(!outside_file.exists());

        let copy = root.path().join("materials/copy.material.hor");
        save_confirmed_project_copy(root.path(), &copy, b"copy").unwrap();
        assert_eq!(std::fs::read(copy).unwrap(), b"copy");
    }

    #[test]
    fn save_as_uses_the_resolved_project_root() {
        let folder = tempfile::tempdir().unwrap();
        let real = folder.path().join("real");
        std::fs::create_dir(&real).unwrap();
        #[cfg(unix)]
        let root = {
            let alias = folder.path().join("alias");
            std::os::unix::fs::symlink(&real, &alias).unwrap();
            alias
        };
        #[cfg(not(unix))]
        let root = real.clone();
        let target = real.canonicalize().unwrap().join("subfolder/brick.material.hor");
        save_confirmed_project_copy(&root, &target, b"mine").unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"mine");
        save_confirmed_project_copy(&root, &target, b"replacement").unwrap();
        assert_eq!(std::fs::read(target).unwrap(), b"replacement");
    }

    #[cfg(unix)]
    #[test]
    fn an_external_link_is_outside_the_project() {
        let root = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(other.path(), root.path().join("external")).unwrap();
        let relative = Path::new("external/brick.material.hor");
        assert!(project_file(root.path(), relative).is_err());
        assert!(save_confirmed_project_copy(root.path(), relative, b"outside").is_err());
        assert!(!other.path().join("brick.material.hor").exists());
    }

    #[test]
    fn text_versions_can_have_different_line_endings() {
        assert!(same_project_text(Some(b"one\ntwo\n"), Some(b"one\r\ntwo\r\n")));
        assert!(!same_project_text(Some(b"one"), Some(b"two")));
        assert!(!same_project_text(None, Some(b"")));
    }

    #[test]
    fn a_save_only_replaces_the_confirmed_contents() {
        let root = tempfile::tempdir().unwrap();
        let relative = Path::new("coat.garment.hor");
        let target = root.path().join(relative);
        std::fs::write(&target, b"other").unwrap();
        let clash = save_project_file(root.path(), relative, b"mine", |disk| disk == Some(&b"original"[..])).unwrap();
        let ProjectSave::Changed(Some(seen)) = clash else { panic!("the external edit was lost") };
        assert_eq!(seen, b"other");

        std::fs::write(&target, b"third").unwrap();
        let repeated = save_project_file(root.path(), relative, b"mine", |disk| disk == Some(seen.as_slice())).unwrap();
        let ProjectSave::Changed(Some(seen)) = repeated else { panic!("a new external edit was lost") };
        assert_eq!(seen, b"third");
        let saved = save_project_file(root.path(), relative, b"mine", |disk| disk == Some(seen.as_slice())).unwrap();
        assert!(matches!(saved, ProjectSave::Written));
        assert_eq!(std::fs::read(&target).unwrap(), b"mine");

        std::fs::remove_file(&target).unwrap();
        let deleted = save_project_file(root.path(), relative, b"again", |disk| disk == Some(&b"mine"[..])).unwrap();
        assert!(matches!(deleted, ProjectSave::Changed(None)) && !target.exists());
    }
}

pub(crate) struct EditorFileDialog {
    pub request: horizon_ui::file_browser::FileDialogRequest,
    pub picked: Box<dyn FnOnce(&Path)>,
}

/// What such an editor has to know. It has the whole room between the toolbar and the assets.
pub(super) trait FileEditor {
    /// The file it is open for.
    fn path(&self) -> &Path;
    /// Whether it has changes that its file doesn't have.
    fn is_unsaved(&self) -> bool;
    /// Whether the front editor already presents a Save action.
    fn has_save_button(&self) -> bool { false }
    fn set_save_shortcut(&mut self, _keys: &str) {}
    /// The files that they go to. One lies beside a model for its rig.
    fn files(&self) -> Vec<PathBuf> {
        vec![self.path().to_owned()]
    }
    /// Whether there are some for this file, one of [`files`](Self::files).
    fn has_changes_for(&self, _file: &Path) -> bool {
        self.is_unsaved()
    }
    /// Writes them or starts a background save. What it [`asks`](Self::asks) about isn't written.
    fn save(&mut self) -> Result<(), String>;
    fn saves_pending(&self) -> bool { false }
    /// Takes completed background saves, waiting until the deadline or without a limit if there isn't one.
    fn finished_saves(&mut self, _until: Option<Instant>) -> Vec<Result<PathBuf, String>> { vec![] }
    /// The files about which somebody has to decide which one counts, since another program wrote or deleted them and there are
    /// changes here that they don't have. It is said once, and again by each try to save.
    fn asks(&mut self) -> Vec<PathBuf> {
        vec![]
    }
    /// Writes what is here over what another program left in the file.
    fn keep_mine(&mut self, _file: &Path) -> Result<(), String> {
        self.save()
    }
    /// Goes on with what the file has now. One step back brings the changes made here again.
    fn take_other(&mut self, _file: &Path) -> Result<(), String> {
        Err("This editor can't open another file".into())
    }
    /// Writes what is here into another file, and goes on with what its own has now.
    fn save_as(&mut self, _file: &Path, _target: &Path) -> Result<(), String> {
        Err("This editor only writes its own file".into())
    }
    fn history(&mut self, redo: bool);
    /// Takes the pending request to open a project file as text.
    fn take_source_request(&mut self) -> Option<PathBuf> {
        None
    }
    /// Whether somebody wants the modules of the installer, said once.
    fn take_modules_request(&mut self) -> bool {
        false
    }
    fn take_file_dialog(&mut self) -> Option<EditorFileDialog> {
        None
    }
    /// What the files of the project name, such as its materials. It is told again with every tick.
    fn learn(&mut self, _names: &Index) {}
    /// The selected entity of the scene behind it, if that has the file of the editor as its model, with every tick. What comes back is
    /// written into that entity.
    fn stands_for(&mut self, _wearer: Option<&Wearer>) -> Option<Swap> {
        None
    }
    /// Whether somebody types in it, so that a letter is none of a shortcut.
    fn accepts_text(&self) -> bool {
        false
    }
    /// Whether Tab goes to its next control.
    fn wants_tab(&self) -> bool {
        false
    }
    /// Whether it needs the height that the files of the project have below it.
    fn hides_dock(&self) -> bool {
        false
    }
    fn cursor(&self) -> Option<Cursor> {
        None
    }
    /// These files of the project were written, came or went, or any of them if there are none.
    fn files_changed(&mut self, files: &[PathBuf]);
    /// Whether the window of Hex has the keyboard. Nothing needs to move behind another one.
    fn window_in_front(&mut self, yes: bool);
    /// Goes on by some seconds while it is in front. Returns what the console says.
    fn tick(&mut self, ctx: &mut EventCtx, dt: f32) -> Vec<String>;
    /// Gets every event that isn't for the toolbar or the assets. No key goes to the scene behind it.
    fn event(&mut self, ctx: &mut EventCtx, event: &Event, area: Rect);
    /// The help for what is at this point of the window, such as a button.
    fn tooltip_at(&self, _area: Rect, _point: Vec2) -> Option<String> {
        None
    }
    /// The active editor may claim a file let go over its own viewport.
    fn drop_file(&mut self, _file: &Path, _point: Vec2, _area: Rect) -> bool {
        false
    }
    fn paint(&mut self, ctx: &mut Paint<'_>, area: Rect);
    /// Puts its world into the frame, after it was painted. `area` is the one it was painted in.
    fn draw(&mut self, area: Rect, card: Option<&Card>, frame: &mut Frame);
}

/// The open ones.
#[derive(Default)]
pub(super) struct FileEditors {
    /// Painting has only a shared hold of the workspace.
    front: RefCell<Option<Box<dyn FileEditor>>>,
    behind: Vec<Box<dyn FileEditor>>,
    area: Cell<Rect>,
    /// Another window has the keyboard.
    is_away: bool,
}

impl FileEditors {
    /// Whether the one in front needs the room of the dock.
    pub fn hide_dock(&self) -> bool {
        self.front.borrow().as_ref().is_some_and(|front| front.hides_dock())
    }

    pub fn is_in_front(&self) -> bool {
        self.front.borrow().is_some()
    }

    pub fn drop_file(&mut self, file: &Path, point: Vec2) -> bool {
        let area = self.area.get();
        self.front.get_mut().as_mut().is_some_and(|front| front.drop_file(file, point, area))
    }

    /// Shows the scene again. The editor stays open with all it has.
    pub fn go_behind(&mut self) {
        self.behind.extend(self.front.take());
    }

    pub fn accepts_text(&self) -> bool {
        self.front.borrow().as_ref().is_some_and(|front| front.accepts_text())
    }

    pub fn wants_tab(&self) -> bool {
        self.front.borrow().as_ref().is_some_and(|front| front.wants_tab())
    }

    pub fn cursor(&self) -> Option<Cursor> {
        self.front.borrow().as_ref()?.cursor()
    }

    /// Brings the editor of a file to the front, and makes one if there is none yet.
    fn show(&mut self, path: &Path, make: impl FnOnce() -> Result<Box<dyn FileEditor>, String>) -> Result<(), String> {
        if self.front.get_mut().as_ref().is_some_and(|front| front.path() == path) {
            return Ok(());
        }
        let next = match self.behind.iter().position(|editor| editor.path() == path) {
            Some(at) => self.behind.remove(at),
            None => make()?,
        };
        self.go_behind();
        *self.front.get_mut() = Some(next);
        Ok(())
    }

    /// Closes the editor of a file with the changes that its file doesn't have.
    pub fn close(&mut self, path: &Path) {
        self.front.get_mut().take_if(|front| front.path() == path);
        self.behind.retain(|editor| editor.path() != path);
    }

    /// Closes all that have nothing to lose.
    pub fn close_saved(&mut self) {
        self.go_behind();
        self.behind.retain(|editor| editor.is_unsaved());
    }

    fn all(&mut self) -> impl Iterator<Item = &mut Box<dyn FileEditor>> {
        self.front.get_mut().iter_mut().chain(&mut self.behind)
    }

    /// The file of the one in front.
    pub fn front_path(&self) -> Option<PathBuf> {
        self.front.borrow().as_ref().map(|front| front.path().to_owned())
    }

    pub fn front_has_save_button(&self) -> bool {
        self.front.borrow().as_ref().is_some_and(|front| front.has_save_button())
    }

    /// The files of all of them, and whether they have changes that aren't saved.
    pub fn open(&self) -> Vec<(PathBuf, bool)> {
        let front = self.front.borrow();
        front.iter().chain(&self.behind).map(|editor| (editor.path().to_owned(), editor.is_unsaved())).collect()
    }

    pub fn is_open(&self, path: &Path) -> bool {
        self.front.borrow().iter().chain(&self.behind).any(|editor| editor.path() == path)
    }

    /// The files with changes that aren't saved.
    pub fn unsaved(&self) -> Vec<PathBuf> {
        let front = self.front.borrow();
        let all = front.iter().chain(&self.behind);
        all.filter(|editor| editor.is_unsaved()).map(|editor| editor.path().to_owned()).collect()
    }

    /// Files in tabs with background writes. The tab path is the fallback for a copy or an Undo while saving.
    pub fn saving_files(&self) -> impl Iterator<Item = PathBuf> {
        let front = self.front.borrow();
        let mut files = Vec::new();
        for editor in front.iter().chain(&self.behind).filter(|editor| editor.saves_pending()) {
            let before = files.len();
            files.extend(editor.files().into_iter().filter(|path| editor.has_changes_for(path)));
            if files.len() == before {
                files.push(editor.path().to_owned());
            }
        }
        files.into_iter()
    }

    pub fn changed_files(&self) -> impl Iterator<Item = PathBuf> {
        let front = self.front.borrow();
        front.iter().chain(&self.behind).filter(|editor| editor.is_unsaved())
            .flat_map(|editor| editor.files().into_iter().filter(|path| editor.has_changes_for(path)))
            .collect::<Vec<_>>().into_iter()
    }

    /// Whether the editor of `path`, or the one whose changes go there, has some that aren't saved.
    pub fn is_unsaved(&self, path: &Path) -> bool {
        let front = self.front.borrow();
        let mut all = front.iter().chain(&self.behind);
        all.any(|editor| {
            let is_its_file = || editor.files().iter().any(|file| file == path) && editor.has_changes_for(path);
            editor.is_unsaved() && (editor.path() == path || is_its_file())
        })
    }

    /// The editor whose changes go to `file`.
    pub fn of_file(&mut self, file: &Path) -> Option<&mut Box<dyn FileEditor>> {
        self.all().find(|editor| editor.files().iter().any(|own| own == file))
    }

    /// The files about which somebody has to be asked now, see [`FileEditor::asks`].
    pub fn questions(&mut self) -> Vec<PathBuf> {
        self.all().flat_map(|editor| editor.asks()).collect()
    }

    pub fn saves_pending(&self) -> bool {
        self.front.borrow().iter().chain(&self.behind).any(|editor| editor.saves_pending())
    }

    pub fn finished_saves(&mut self, until: Option<Instant>) -> Vec<Result<PathBuf, String>> {
        self.all().flat_map(|editor| editor.finished_saves(until)).collect()
    }

    /// Saves the one in front. `None` when the scene is.
    pub fn save(&mut self) -> Option<Result<(), String>> {
        self.front.get_mut().as_mut().map(|front| front.save())
    }

    /// Saves the one of `path`. `None` when there is none.
    pub fn save_one(&mut self, path: &Path) -> Option<Result<(), String>> {
        self.all().find(|editor| editor.path() == path).map(|editor| editor.save())
    }

    /// Saves all that have changes.
    pub fn save_all(&mut self) -> Result<(), String> {
        let unsaved = self.all().filter(|editor| editor.is_unsaved() || editor.saves_pending());
        // One that can't be written doesn't keep the others from it.
        unsaved.fold(Ok(()), |result, editor| result.and(editor.save()))
    }

    /// Takes a step back or forth in the one in front. `false` when the scene is.
    pub fn history(&mut self, redo: bool) -> bool {
        let front = self.front.get_mut().as_mut();
        front.map(|front| front.history(redo)).is_some()
    }

    pub fn files_changed(&mut self, files: &[PathBuf]) {
        self.all().for_each(|editor| editor.files_changed(files));
    }

    /// Whether that is news for one of them.
    pub fn window_in_front(&mut self, yes: bool) -> bool {
        if std::mem::replace(&mut self.is_away, !yes) != yes {
            return false;
        }
        self.all().map(|editor| editor.window_in_front(yes)).count() > 0
    }

    pub fn paint(&self, ctx: &mut Paint<'_>, area: Rect, save_keys: &str) {
        self.area.set(area);
        if let Some(front) = &mut *self.front.borrow_mut() {
            front.set_save_shortcut(save_keys);
            front.paint(ctx, area);
        }
    }

    /// Whether one is in front, which has put its world into the frame then.
    pub fn draw(&self, card: Option<&Card>, frame: &mut Frame) -> bool {
        let mut front = self.front.borrow_mut();
        let Some(front) = &mut *front else { return false };
        let area = self.area.get();
        if area.width >= 1.0 && area.height >= 1.0 {
            front.draw(area, card, frame);
        }
        true
    }
}

impl EngineWorkspaceView {
    pub(crate) fn take_modules_request(&mut self) -> bool {
        self.editors.front.get_mut().as_mut().is_some_and(|front| front.take_modules_request())
    }

    pub(crate) fn take_editor_file_dialog(&mut self) -> Option<EditorFileDialog> {
        self.editors.front.get_mut().as_mut()?.take_file_dialog()
    }

    #[cfg(test)]
    pub(crate) fn hold_project_writer() -> std::sync::MutexGuard<'static, ()> {
        PROJECT_WRITER.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Opens the editor of a file in place of the scene, or brings it back to the front. `make` gets the models of the project.
    #[allow(dead_code)] // for the Rig Editor
    pub(super) fn open_editor(
        &mut self,
        path: &Path,
        make: impl FnOnce(Rc<Library3D>) -> Result<Box<dyn FileEditor>, String>,
    ) {
        if self.running {
            return self.push_console("Stop the preview before switching documents.".into(), true);
        }
        let root = self.project.clone().or_else(|| self.root.clone());
        let library = self.library_3d(root.as_deref().or(path.parent()).unwrap_or(Path::new(".")));
        if let Err(why) = self.editors.show(path, || make(library)) {
            return self.push_console(format!("{}: {why}", path.display()), true);
        }
        (self.popup, self.edit, self.popover) = (None, None, None);
        self.release_3d(false);
    }

    /// The room of the editor in front.
    pub(super) fn room_in_front(layout: &Regions) -> Rect {
        let tree = layout.tree;
        Rect::new(tree.x, tree.y, layout.inspect.right() - tree.x, tree.height)
    }

    pub(super) fn tick_in_front(&mut self, ctx: &mut EventCtx, dt: f32) {
        let mut says = self.tick_models(ctx);
        let wearer = self.wearer();
        let mut swap = None;
        if let Some(front) = self.editors.front.get_mut() {
            // A file index read during a batch can still contain an older version of a later write.
            if !self.names.is_reading() {
                front.learn(&self.names.index);
            }
            swap = front.stands_for(wearer.as_ref().map(|(_, wearer)| wearer));
            says.extend(front.tick(ctx, dt));
        }
        if let Some((swap, (id, _))) = swap.zip(wearer) {
            self.write_wearer(id, &swap);
            ctx.redraw();
        }
        for text in says {
            self.push_console(text, true);
            ctx.redraw();
        }
    }

    /// What the editor in front says to a point of its room. A list lies over it, and has it for itself.
    pub(super) fn tooltip_in_front(&self, bounds: Rect, point: Vec2) -> Option<String> {
        let front = self.editors.front.borrow();
        let front = front.as_ref().filter(|_| self.popup.is_none() && self.edit.is_none())?;
        let area = Self::room_in_front(&self.layout(bounds));
        area.contains(point).then(|| front.tooltip_at(area, point)).flatten()
    }

    /// Gives an event to the editor in front. `false` when it is for the toolbar or the assets, or when the scene is in front.
    pub(super) fn event_in_front(&mut self, ctx: &mut EventCtx, event: &Event, layout: &Regions) -> bool {
        // A list, a search or an asset under the pointer has it first.
        if !self.editors.is_in_front() || self.popup.is_some() || self.edit.is_some() || self.drag.is_some() {
            return false;
        }
        let area = Self::room_in_front(layout);
        let point = match &event.event {
            InputEvent::Pointer(p) => p.position,
            _ => event.mouse,
        };
        let begins = matches!(&event.event, InputEvent::Pointer(p) if p.phase == Phase::Down);
        let is_own = area.contains(point) && self.hit(point).is_none();
        if (begins || matches!(event.event, InputEvent::Scroll(_) | InputEvent::Magnify(_))) && !is_own {
            return false;
        }
        if let Some(front) = self.editors.front.get_mut() {
            front.event(ctx, event, area);
            if let Some(path) = front.take_source_request() {
                self.files_to_open.push((path, None));
            }
        }
        // The cards of the assets want to know where the pointer is, and that the window lost the keyboard.
        let for_all = matches!(event.event, InputEvent::MouseMotion(_) | InputEvent::Focus(_));
        !for_all && !matches!(&event.event, InputEvent::Pointer(p) if p.phase != Phase::Down)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::document::Document;
    use horizon_graphics::Font;
    use horizon_input::{Key, Modifiers, MouseButton};
    use horizon_ui::Widget;

    const BOUNDS: Rect = Rect::new(0.0, 0.0, 1600.0, 900.0);

    /// What an editor was asked, in the order it came.
    type Said = Rc<RefCell<Vec<String>>>;

    struct Notes {
        path: PathBuf,
        said: Said,
        changed: bool,
    }

    impl Notes {
        fn say(&self, text: impl Into<String>) {
            self.said.borrow_mut().push(text.into());
        }
    }

    impl FileEditor for Notes {
        fn path(&self) -> &Path {
            &self.path
        }
        fn is_unsaved(&self) -> bool {
            self.changed
        }
        fn save(&mut self) -> Result<(), String> {
            self.say("save");
            self.changed = false;
            Ok(())
        }
        fn history(&mut self, redo: bool) {
            self.say(if redo { "redo" } else { "undo" });
        }
        fn files_changed(&mut self, files: &[PathBuf]) {
            self.say(format!("{} files", files.len()));
        }
        fn window_in_front(&mut self, yes: bool) {
            self.say(format!("window {yes}"));
        }
        fn tick(&mut self, _: &mut EventCtx, _: f32) -> Vec<String> {
            vec!["a bone is missing".into()]
        }
        fn event(&mut self, _: &mut EventCtx, event: &Event, _: Rect) {
            match &event.event {
                InputEvent::Pointer(p) if p.phase == Phase::Down => {
                    self.changed = true;
                    self.say("press");
                }
                InputEvent::Key { key, down: true, .. } => self.say(format!("{key:?}")),
                _ => {}
            }
        }
        fn tooltip_at(&self, area: Rect, point: Vec2) -> Option<String> {
            (point.x < area.center().x).then(|| "Fits the skeleton".into())
        }
        fn paint(&mut self, _: &mut Paint<'_>, _: Rect) {}
        fn draw(&mut self, area: Rect, _: Option<&Card>, _: &mut Frame) {
            self.say(format!("draw {}", area.width));
        }
    }

    /// The workspace with a scene of one box, which is chosen, and the editor of a model in front.
    fn workspace() -> (EngineWorkspaceView, Said) {
        let mut view = EngineWorkspaceView::new();
        let source = "scene 3d\nentity Box {\n  position: (0, 0, -5)\n}\n";
        view.document = Some(Document::parse("Test.scene.hor".into(), source.into()).unwrap());
        view.select(Some(0));
        let said = Said::default();
        open(&mut view, "fox.glb", &said);
        (view, said)
    }

    fn open(view: &mut EngineWorkspaceView, path: &str, said: &Said) {
        let said = said.clone();
        view.open_editor(Path::new(path), |_| Ok(Box::new(Notes { path: path.into(), said, changed: false })));
    }

    fn send(view: &mut EngineWorkspaceView, event: InputEvent, mouse: Vec2) {
        let mut ctx = EventCtx::new(BOUNDS, BOUNDS, true, true, false, true, Font::default());
        Widget::event(view, &mut ctx, &Event { time: 0.0, event, modifiers: Modifiers::default(), mouse });
    }

    #[test]
    fn the_editor_in_front_has_the_events_and_the_scene_none() {
        let (mut view, said) = workspace();
        let layout = view.layout(BOUNDS);
        assert!(!view.is_3d());
        for place in [layout.tree.center(), layout.view.center(), layout.inspect.center()] {
            send(&mut view, InputEvent::mouse(MouseButton::Left, true, place), place);
            send(&mut view, InputEvent::mouse(MouseButton::Left, false, place), place);
        }
        send(&mut view, InputEvent::key(Key::Delete, true), layout.view.center());
        assert_eq!(*said.borrow(), ["press", "press", "press", "Delete"]);
        assert!(view.document.as_ref().unwrap().entities.len() == 1 && view.selected() == Some(0), "the scene took it too");

        let below = layout.dock.center();
        send(&mut view, InputEvent::mouse(MouseButton::Left, true, below), below);
        assert_eq!(said.borrow().len(), 4, "the assets are for all");
    }

    #[test]
    fn the_editor_in_front_has_tooltips_in_its_room() {
        let (mut view, _) = workspace();
        let layout = view.layout(BOUNDS);
        let room = EngineWorkspaceView::room_in_front(&layout);
        let left = Vec2::new(room.x + 9.0, room.center().y);
        let below = Vec2::new(left.x, layout.dock.center().y);
        let help = |view: &EngineWorkspaceView, at| Widget::tooltip_at(view, BOUNDS, at);
        assert_eq!(help(&view, left).as_deref(), Some("Fits the skeleton"));
        assert_eq!(help(&view, Vec2::new(room.right() - 9.0, left.y)), None);
        assert_eq!(help(&view, below), None, "the assets aren't its own");
        view.editors.go_behind();
        assert_eq!(help(&view, left), None);
    }

    #[test]
    fn what_hex_asks_of_a_document_goes_to_the_one_in_front() {
        let (mut view, said) = workspace();
        let place = view.layout(BOUNDS).view.center();
        send(&mut view, InputEvent::mouse(MouseButton::Left, true, place), place);
        assert_eq!(view.unsaved_documents(), ["fox.glb"]);
        assert!(view.is_unsaved(Path::new("fox.glb")));
        view.close_file("fox.glb".into());
        assert!(view.editors.is_in_front(), "it was closed with changes and nobody was asked");
        view.popup = None;
        view.history(false);
        view.history(true);
        assert!(view.save() && view.unsaved_documents().is_empty());
        view.window_in_front(false);
        view.editors.area.set(Rect::new(0.0, 0.0, 300.0, 200.0));
        view.draw_3d(None, &mut Frame::default());
        assert_eq!(*said.borrow(), ["press", "undo", "redo", "save", "window false", "draw 300"]);
        assert!(view.view3d.get_mut().is_none(), "the scene was drawn behind it");

        let mut ctx = EventCtx::new(BOUNDS, BOUNDS, true, true, false, true, Font::default());
        Widget::tick(&mut view, &mut ctx, 0.1);
        assert!(view.said().iter().any(|line| line.contains("a bone is missing")));
        view.close_file("fox.glb".into());
        assert!(!view.editors.is_open(Path::new("fox.glb")) && view.is_3d());
    }

    #[test]
    fn an_editor_that_is_left_keeps_its_changes() {
        let (mut view, said) = workspace();
        let place = view.layout(BOUNDS).view.center();
        send(&mut view, InputEvent::mouse(MouseButton::Left, true, place), place);
        open(&mut view, "wolf.glb", &said);
        assert!(!view.editors.front.borrow().as_ref().unwrap().is_unsaved());
        open(&mut view, "fox.glb", &said);
        assert!(view.editors.front.borrow().as_ref().unwrap().is_unsaved(), "it was made anew");

        // The scene comes back when it is asked for, although it was open all the time.
        view.focus_document("Test.scene.hor".into(), 0);
        assert!(view.is_3d());
        assert_eq!(view.unsaved_documents(), ["fox.glb"]);
        assert!(view.save_unsaved_documents().is_ok() && view.unsaved_documents().is_empty());
    }

    /// Its scene stood among the open files for as long as Hex ran.
    #[test]
    fn a_project_that_is_closed_takes_along_what_is_saved() {
        let (mut view, said) = workspace();
        let place = view.layout(BOUNDS).view.center();
        send(&mut view, InputEvent::mouse(MouseButton::Left, true, place), place);
        open(&mut view, "wolf.glb", &said);
        let mut cave = Document::parse("Cave.scene.hor".into(), "scene 3d\n".into()).unwrap();
        cave.source.push_str("entity Lamp {\n}\n");
        view.open_documents.insert(cave.path.clone(), cave);
        view.root = Some("game".into());
        view.set_workspace_data(None, None);
        assert!(view.document.is_none() && !view.editors.is_in_front());
        assert_eq!(view.editors.open(), [("fox.glb".into(), true)]);
        assert_eq!(view.open_documents.keys().collect::<Vec<_>>(), [Path::new("Cave.scene.hor")]);
    }
}
