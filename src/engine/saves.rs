//! Scenes and prefabs on their way to the disk, on the same thread as the tabs of the editor.
//!
//! The file gets the text of the moment it was saved in. What is changed while a busy disk takes its time stays
//! unsaved, and the document says so until the file has its text.

use std::borrow::Cow;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use glam::Vec2;
use horizon::components3d::GroundPaint;

use super::EngineWorkspaceView;
use super::document::{Document, next_revision};
use super::masks::{MaskFiles, without_notes};
use crate::editor::{Disk, NOT_NOTICED, OnTheirWay};

/// The text of a document on its way to its file.
pub(super) struct Save {
    path: PathBuf,
    text: String,
    /// It is the text of an open document, not one that a command wrote into a prefab that isn't shown.
    open: bool,
    /// The person was told that it takes its time, so its end is said as well.
    said: bool,
}

/// What a busy disk makes worth saying.
pub(crate) enum SaveNews {
    Waits(PathBuf),
    Saved(PathBuf),
    Failed(String),
}

#[derive(Default)]
pub(super) struct Saves {
    waiting: OnTheirWay<Save>,
    news: Vec<SaveNews>,
    /// The pictures of grounds, which have threads of their own.
    masks: MaskFiles,
    /// The text each file got last from here. Who has the same file open as text knows by it whose change it was.
    written: HashMap<PathBuf, String>,
}

impl Saves {
    pub fn is_writing(&self, path: &Path) -> bool {
        self.waiting.iter().any(|save| save.path == path)
    }

    fn is_busy(&self) -> bool {
        !self.waiting.is_empty() || self.masks.is_writing()
    }

    /// Hands over `document` if its file won't have its text anyway.
    pub fn hand_over(&mut self, document: &Document, open: bool) -> Result<(), String> {
        for (_, mask) in document.unsaved_masks() {
            self.masks.save(mask);
        }
        let before: Vec<&Save> = self.waiting.iter().filter(|save| save.open && save.path == document.path).collect();
        if *before.last().map_or(document.saved(), |save| save.text.as_str()) == *document.source {
            return Ok(());
        }
        // One of the saves before it can fail, then the file has the text it had.
        let known = [document.saved()].into_iter().chain(before.iter().map(|save| save.text.as_str()));
        let known = known.map(str::to_owned).collect();
        let save = Save { path: document.path.clone(), text: document.source.clone(), open, said: false };
        let bytes = document.source.clone().into_bytes();
        self.written.insert(document.path.clone(), document.source.clone());
        self.waiting.hand_over(save, document.path.clone(), bytes, Some(known)).map_err(|error| error.to_string())
    }
}

impl EngineWorkspaceView {
    /// Scenes are written by the thread that writes the tabs, so a file that is open as both keeps its order.
    pub(crate) fn write_with(&mut self, disk: Disk) {
        self.saves.waiting.disk = disk;
    }

    /// Takes in the saves that have ended and waits for the others until `until`, without it for all of them. The
    /// errors are returned, not said.
    pub(super) fn collect_saves(&mut self, until: Option<Instant>) -> (bool, Vec<String>) {
        let (mut any, mut errors) = (false, Vec::new());
        while let Some((save, answer)) = self.saves.waiting.next(until) {
            any = true;
            if let Err(error) = answer {
                errors.push(error.to_string());
                if save.said {
                    self.saves.news.push(SaveNews::Failed(error.to_string()));
                }
                continue;
            }
            if save.open {
                    let current = self.document.iter_mut().chain(&mut self.play_document);
                    for document in current.chain(self.open_documents.values_mut()) {
                        if document.path == save.path {
                            document.now_on_disk(&save.text);
                        }
                    }
            }
            if save.said {
                self.saves.news.push(SaveNews::Saved(save.path));
            }
        }
        for written in self.saves.masks.ended(until.is_none()) {
            any = true;
            if let Err(error) = written.result {
                errors.push(error);
                continue;
            }
            let current = self.document.iter_mut().chain(&mut self.play_document);
            for document in current.chain(self.open_documents.values_mut()) {
                document.masks.now_on_disk(&written);
            }
        }
        (any, errors)
    }

    /// Says how a save went that began with `handed_over`, waiting no longer than nobody notices or, for who needs the
    /// file, until it is there. Whether nothing failed so far.
    fn end_save(&mut self, handed_over: Result<(), String>, wait: bool) -> bool {
        let (_, mut errors) = self.collect_saves((!wait).then(|| Instant::now() + NOT_NOTICED));
        errors.extend(handed_over.err());
        let fine = errors.is_empty();
        self.result(Ok(()));
        for error in errors {
            self.push_console(error, true);
        }
        if let Some(save) = self.saves.waiting.last_mut() {
            save.said = true;
            self.saves.news.push(SaveNews::Waits(save.path.clone()));
        }
        fine
    }

    /// Whether the file has `text` from a save of this workspace and not from another program.
    pub(crate) fn has_written(&self, path: &Path, text: &str) -> bool {
        let same = |written: &str| written.lines().eq(text.lines());
        self.saves.written.iter().any(|(file, written)| same(written) && super::same_file(file, path))
    }

    fn save_document(&mut self, wait: bool) -> bool {
        if self.running && !self.play_keep {
            self.push_console("Keep Changes or stop the preview before saving.".into(), true);
            return false;
        }
        let handed_over = self.document.as_ref().map_or(Ok(()), |document| self.saves.hand_over(document, true));
        self.end_save(handed_over, wait)
    }

    /// Saves the shown document. Whether its file has it now, for who reads the file next.
    pub(crate) fn save(&mut self) -> bool {
        self.save_document(true)
    }

    /// Saves the shown document without holding up the window. `false` when it failed right away.
    pub(crate) fn save_aside(&mut self) -> bool {
        self.save_document(false)
    }

    /// Changes the file of a prefab that a command loaded. What was on its way to it has to be there before.
    pub(super) fn change_prefab(
        &mut self,
        path: &Path,
        change: impl FnOnce(&mut Document, &mut Document) -> Result<(), String>,
    ) -> Result<(), String> {
        if self.saves.is_writing(path) {
            self.end_save(Ok(()), true);
        }
        let mut prefab = Document::load(path)?;
        change(self.document.as_mut().ok_or("No scene")?, &mut prefab)?;
        let handed_over = self.saves.hand_over(&prefab, false);
        self.end_save(handed_over, false);
        Ok(())
    }

    /// Writes every document [`unsaved_documents`](Self::unsaved_documents) names and waits for the disk.
    pub(crate) fn save_unsaved_documents(&mut self) -> Result<(), String> {
        let shown = if self.running && !self.play_keep { &self.play_document } else { &self.document };
        let mut result = Ok(());
        for document in shown.iter().chain(self.open_documents.values()) {
            result = result.and(self.saves.hand_over(document, true));
        }
        let (_, errors) = self.collect_saves(None);
        result.and(errors.into_iter().next().map_or(Ok(()), Err))
    }

    /// The documents that aren't saved, with a number that is another one after each change, and the largest number of
    /// all, which costs nothing to ask for in every frame.
    pub(crate) fn unsaved_texts(&self) -> impl Iterator<Item = (&Path, u64, Cow<'_, str>)> {
        self.unsaved_open_documents().map(|document| {
            let (path, source) = (&*document.path, &*document.source);
            let notes = self.saves.masks.notes(document.unsaved_masks());
            if notes.is_empty() {
                return (path, document.revision(), source.into());
            }
            let line = if source.ends_with('\n') { "" } else { "\n" };
            (path, document.revision().max(self.saves.masks.copied), format!("{source}{line}{notes}").into())
        })
    }

    fn unsaved_open_documents(&self) -> impl Iterator<Item = &Document> {
        let shown = if self.running && !self.play_keep { &self.play_document } else { &self.document };
        shown.iter().chain(self.open_documents.values()).filter(|document| document.dirty())
    }

    /// Copies what was painted and isn't saved, for a Hex after a crash. Whether another copy is due.
    pub(crate) fn copy_masks(&mut self) -> bool {
        let Some(root) = self.project.clone() else { return false };
        let mut files = std::mem::take(&mut self.saves.masks);
        let more = files.copy(&root, self.unsaved_open_documents().flat_map(Document::unsaved_masks));
        self.saves.masks = files;
        more
    }

    /// Another number once a document was changed or saved.
    pub(crate) fn texts_state(&self) -> u64 {
        let shown = if self.running && !self.play_keep { &self.play_document } else { &self.document };
        shown.iter().chain(self.open_documents.values()).map(Document::state).max().unwrap_or_default()
    }

    /// Shows a scene with the unsaved text that a Hex before this one had of it. `false` when its file has that text.
    pub(crate) fn take_back(&mut self, path: &Path, text: &str) -> Result<bool, String> {
        let mut document = Document::load(path)?;
        let (text, masks) = without_notes(text);
        if *document.source == *text && masks.is_empty() {
            return Ok(false);
        }
        if *document.source != *text {
            document.take_back(text)?;
        }
        for (mask, copy) in masks {
            let read = std::fs::read(&copy).map_err(|error| error.to_string());
            match read.and_then(|bytes| GroundPaint::read(&bytes, Vec2::ONE)) {
                Ok(paint) => {
                    let file = self.project.as_deref().unwrap_or(Path::new("")).join(&mask);
                    self.saves.masks.take_up(file.clone(), copy);
                    document.masks.open(&mask, file, paint, next_revision(), true);
                }
                Err(error) => {
                    self.push_console(format!("What was painted in {mask} before the end of Hex is lost: {error}"), true);
                }
            }
        }
        if self.document.as_ref().is_some_and(|shown| shown.path == path) {
            self.document = None;
        }
        self.open_documents.insert(path.to_owned(), document);
        self.load(path.to_owned());
        Ok(true)
    }

    /// Waits for what is on its way, before Hex asks about what isn't saved.
    pub(crate) fn finish_saves(&mut self) {
        if self.saves.is_busy() {
            self.end_save(Ok(()), true);
        }
    }

    /// Every frame: takes in what a busy disk has written by now. What there is to say, and whether it is still busy.
    pub(crate) fn saves_tick(&mut self) -> (Vec<SaveNews>, bool) {
        if self.saves.is_busy() {
            let (any, errors) = self.collect_saves(Some(Instant::now()));
            if any {
                self.result(Ok(()));
                for error in errors {
                    self.push_console(error, true);
                }
            }
        }
        (std::mem::take(&mut self.saves.news), self.saves.is_busy())
    }
}

#[cfg(test)]
impl EngineWorkspaceView {
    /// Moves the first thing of `scene`, which is shown from then on.
    pub(crate) fn move_first(&mut self, scene: &Path, at: &str) {
        self.load(scene.to_owned());
        let document = self.document.as_mut().expect("a scene");
        document.write_field(0, None, "at", at.to_owned()).expect("moved");
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::Duration;

    use super::*;

    struct Project(PathBuf);

    impl Project {
        fn new(name: &str) -> Self {
            let root = std::env::temp_dir().join(format!("hex-scene-saves-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&root);
            fs::create_dir_all(&root).expect("a folder");
            Self(root)
        }

        fn write(&self, name: &str, text: &str) -> PathBuf {
            let path = self.0.join(name);
            fs::write(&path, text).expect("written");
            path
        }

        fn opened(&self, path: &Path) -> EngineWorkspaceView {
            let mut view = EngineWorkspaceView::new();
            view.set_workspace_data(Some(self.0.clone()), None);
            view.load(path.to_owned());
            view
        }
    }

    impl Drop for Project {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn scene(x: u32) -> String {
        format!("scene 3d\nentity A {{\n    at: ({x}, 0, 0),\n}}\n")
    }

    fn put(view: &mut EngineWorkspaceView, x: u32) {
        let document = view.document.as_mut().expect("a scene");
        document.write_field(0, None, "at", format!("({x}, 0, 0)")).expect("moved");
    }

    #[test]
    fn a_scene_gets_its_unsaved_text_back() {
        let project = Project::new("back");
        let path = project.write("Main.scene.hor", &scene(1));
        let mut view = project.opened(&path);
        let before = view.texts_state();
        assert_eq!(view.unsaved_texts().count(), 0);
        put(&mut view, 2);
        assert!(view.texts_state() > before);
        let text = view.unsaved_texts().next().expect("not saved").2.into_owned();

        let mut next = project.opened(&path);
        assert_eq!(next.take_back(&path, &text), Ok(true));
        let document = next.document.as_mut().expect("on show");
        assert!(document.dirty() && document.source == scene(2));
        document.undo();
        assert_eq!(document.source, scene(1));
        assert_eq!(next.take_back(&path, &scene(1)), Ok(false));
        assert!(next.take_back(&path, "scene 3d\nentity {").is_err());
        assert_eq!(next.document.as_ref().expect("still there").source, scene(1));
        let before = next.texts_state();
        put(&mut next, 5);
        assert!(next.save());
        assert!(next.texts_state() > before && next.unsaved_texts().count() == 0);
        // Its tab in the editor hears of a new text, and that it was no other program.
        assert!(next.has_written(&path, &scene(5).replace('\n', "\r\n")) && !next.has_written(&path, &scene(6)));
    }

    #[test]
    fn a_scene_on_a_busy_disk_lets_the_window_go_on_and_ends_with_the_last_text() {
        let project = Project::new("busy");
        let path = project.write("Main.scene.hor", &scene(1));
        let mut view = project.opened(&path);
        let on_disk = || fs::read_to_string(&path).expect("the scene");
        let hold = view.saves.waiting.disk.hold();
        let held = hold.lock().expect("the disk");
        put(&mut view, 2);
        let started = Instant::now();
        assert!(view.save_aside());
        put(&mut view, 3);
        assert!(view.save_aside());
        // Back to what the file has now, which it won't have when the two before are through.
        put(&mut view, 1);
        assert!(view.save_aside());
        assert!(view.save_aside(), "nothing new");
        put(&mut view, 4);
        assert!(started.elapsed() < Duration::from_secs(2), "the window waited");
        let (news, busy) = view.saves_tick();
        assert!(busy && matches!(news.last(), Some(SaveNews::Waits(waits)) if *waits == path));
        assert_eq!(on_disk(), scene(1));

        // The file has a text of Hex before Hex heard of it, which is no news from another program.
        drop(held);
        while on_disk() == scene(1) && started.elapsed() < Duration::from_millis(200) {}
        view.files_seen.0 = None;
        assert!(!view.follow_files());
        view.finish_saves();
        assert!(matches!(view.saves_tick(), (news, false) if matches!(news.last(), Some(SaveNews::Saved(_)))));
        assert_eq!(on_disk(), scene(1), "the save that came last");
        let document = view.document.as_ref().expect("a scene");
        assert_eq!((document.saved(), &document.source), (scene(1).as_str(), &scene(4)));
        assert_eq!(view.unsaved_documents(), ["Main.scene.hor"]);
        assert!(view.save());
        assert_eq!(on_disk(), scene(4));
        assert!(view.unsaved_documents().is_empty());
    }

    #[test]
    fn a_scene_that_another_program_wrote_is_not_written_over() {
        let project = Project::new("foreign");
        let path = project.write("Main.scene.hor", &scene(1));
        let mut view = project.opened(&path);
        put(&mut view, 2);
        project.write("Main.scene.hor", &scene(7));
        assert!(!view.save());
        assert_eq!(fs::read_to_string(&path).expect("the scene"), scene(7));
        fs::remove_file(&path).expect("gone");
        assert!(!view.save(), "a file that was moved away doesn't come back under its old name");
        assert!(!path.exists());
        assert_eq!(view.unsaved_documents(), ["Main.scene.hor"]);
    }

    #[test]
    fn a_change_of_a_prefab_comes_after_the_one_that_is_on_its_way() {
        let project = Project::new("prefab");
        let post = project.write("Post.prefab.hor", "prefab 3d\nentity Post {\n    at: (0, 0, 0),\n}\n");
        let path = project.write("Main.scene.hor", &scene(1));
        let mut view = project.opened(&path);
        let hold = view.saves.waiting.disk.hold();
        let (busy, is_busy) = std::sync::mpsc::channel();
        let disk = std::thread::spawn(move || {
            let _held = hold.lock().expect("the disk");
            busy.send(()).expect("somebody waits");
            std::thread::sleep(Duration::from_millis(300));
        });
        is_busy.recv().expect("busy");
        for (field, value) in [("tag", "one"), ("layer", "two")] {
            view.change_prefab(&post, |_, prefab| prefab.write_field(0, None, field, value.into())).expect("changed");
        }
        view.finish_saves();
        disk.join().expect("no panic");
        let text = fs::read_to_string(&post).expect("the prefab");
        assert!(text.contains("one") && text.contains("two"), "{text}");
    }
}
