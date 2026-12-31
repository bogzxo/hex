//! Scenes and prefabs on their way to the disk, on the same thread as the tabs of the editor.
//!
//! The file gets the text of the moment it was saved in. What is changed while a busy disk takes its time stays
//! unsaved, and the document says so until the file has its text.

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use glam::Vec2;
use horizon::assets3d::CookState;
use horizon::components3d::{AssetPath, GroundPaint};
use horizon::scene3d::streaming::edits::{Edits, Refreshed, SaveConflict};
use horizon::terrain::Heights;

use super::EngineWorkspaceView;
use super::asked::Lent;
use super::assets_dock::Category;
use super::document::{self, Document, FileChange, Parts, next_revision};
use super::beside::{Beside, Files, noted, without_notes};
use super::growth_paint::{GrowthConflict, GrowthPaint, GrowthStamp, disk_stamp, paint_file};
use super::lands::{self, Land};
use super::listing::Stamp;
use super::landscape_brush::RecoveryCopy;
use super::masks::Mask;
use super::scene_change::ShapeSave;
use crate::editor::{Disk, EditorError, NOT_NOTICED, OnTheirWay, write_atomic};

/// The text of a document on its way to its file.
pub(super) struct Save {
    path: PathBuf,
    text: String,
    /// It is the text of an open document, not one that a command wrote into a prefab that isn't shown.
    open: bool,
    /// The person was told that it takes its time, so its end is said as well.
    said: bool,
    has_landscape: bool,
    reply: Option<mpsc::Sender<Result<(), String>>>,
}

pub(crate) type SaveAnswer = mpsc::Receiver<Result<(), String>>;

/// What the person has to hear of a save.
#[derive(Debug, PartialEq)]
pub(crate) enum SaveNews {
    Waits(PathBuf),
    Saved(PathBuf),
    /// Why the changes are still unsaved, as a sentence.
    Failed(String),
    /// Another program wrote or deleted the file, and here are changes that it doesn't have. Until somebody decides,
    /// neither is thrown away.
    Changed(PathBuf),
    LandscapeChanged(PathBuf, SaveConflict, bool),
    LandscapeRecovered(String),
    GrowthChanged(PathBuf, GrowthConflict, String, bool),
    GrowthReloaded(String),
    /// Somebody deleted the file, and what is open here has nothing that it didn't have.
    Gone(PathBuf),
    /// Why a file that was to be opened isn't, as a sentence.
    Unread(String),
    /// What was said of a file that is written or open by now, so it isn't true any more.
    Settled(Vec<String>),
}

/// What went wrong with the file at `path`, as a sentence.
fn why_not_saved(path: &Path, error: &EditorError) -> String {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    match error {
        EditorError::NotWritable { source, .. } | EditorError::Io { source, .. }
            if matches!(source.kind(), std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::ReadOnlyFilesystem) =>
        {
            format!("Can't save {name}: write-protected or in use by another program ({source})")
        }
        EditorError::Io { source, .. } => format!("Can't save {name}: {source}"),
        other => format!("Can't save {name}: {other}"),
    }
}

/// Why a document that was lent isn't taken back.
pub(crate) const CHANGED_MEANWHILE: &str = "it was changed in the meantime.";
pub(crate) const LANDSCAPE_PAINTING: &str = "The landscape is being painted right now. Try again.";

/// Why nothing is saved while a preview runs that isn't kept.
const KEEP_OR_STOP: &str = "Stop the preview or use Keep Changes before saving";

/// Gives the file at `path` this text. A step that made a file has nothing before it, so with no text the file goes again.
fn put(path: &Path, text: &str) -> Result<(), EditorError> {
    if !text.is_empty() {
        return write_atomic(path, text.as_bytes());
    }
    match std::fs::remove_file(path) {
        Err(source) if source.kind() != std::io::ErrorKind::NotFound => {
            Err(EditorError::Io { path: path.to_owned(), source })
        }
        _ => Ok(()),
    }
}

#[derive(Default)]
pub(super) struct Saves {
    waiting: OnTheirWay<Save>,
    looking_at_landscape: OnTheirWay<LandscapeDiskWork>,
    landscape_look_again: bool,
    editor_waiting: HashSet<PathBuf>,
    news: Vec<SaveNews>,
    /// What was said of each file that couldn't be written or read.
    trouble: HashMap<PathBuf, Vec<String>>,
    /// Whether it was said that a preview has to be kept or stopped before a save.
    waits_for_preview: bool,
    pub(super) shape_save: Option<ShapeSave>,
    pub(super) shape_failure: Option<(PathBuf, String)>,
    #[cfg(test)]
    pub(super) hold_shape_change: Option<std::sync::Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>>,
    /// The pictures of grounds and the heights of terrains, which have threads of their own.
    masks: Files<Mask>,
    lands: Files<Land>,
    growth: Files<GrowthPaint>,
    landscape_copies: Files<RecoveryCopy>,
    /// The text each file got last from here. Who has the same file open as text knows by it whose change it was.
    written: HashMap<PathBuf, String>,
    /// The text that an agent has just given a file, and the request it did that for.
    asked: HashMap<PathBuf, (String, u64)>,
}

struct LandscapeDiskWork {
    scene: PathBuf,
    discarded: Option<String>,
    refresh: Option<std::sync::mpsc::Receiver<Refreshed>>,
    finish_save: bool,
}

fn landscape_conflict(error: &EditorError) -> Option<&SaveConflict> {
    match error {
        EditorError::Io { source, .. } => source.get_ref()?.downcast_ref(),
        _ => None,
    }
}

impl Saves {
    /// The request of an agent that a file got this text for. Line ends don't count.
    pub fn request_of(&mut self, path: &Path, text: &str) -> Option<u64> {
        let key = self.asked.keys().find(|asked| super::same_file(asked, path))?.clone();
        let (given, request) = self.asked.remove(&key)?;
        given.lines().eq(text.lines()).then_some(request)
    }

    /// The file at `path` has a text of another program, and its document has unsaved changes.
    pub fn changed(&mut self, path: PathBuf) {
        self.news.push(SaveNews::Changed(path));
    }

    pub(super) fn ask_growth_change(&mut self, document: &Document, file: Option<&str>, finish_save: bool) -> bool {
        let conflict = match file {
            Some(file) => document.growth.conflict(file),
            None => document.growth.first_conflict(&document.source),
        };
        self.offer_growth_change(document, conflict, finish_save)
    }

    pub(super) fn ask_growth_stroke(&mut self, document: &Document, file: &str, from: Option<GrowthStamp>) -> bool {
        self.offer_growth_change(document, document.growth.conflict_at(file, from), false)
    }

    fn offer_growth_change(&mut self, document: &Document, conflict: Option<GrowthConflict>, finish_save: bool) -> bool {
        let Some(conflict) = conflict else { return false };
        let models = document.growth_models(&conflict.name).collect::<Vec<_>>().join(", ");
        let models = if models.is_empty() { conflict.name.clone() } else { models };
        self.news.push(SaveNews::GrowthChanged(document.path.clone(), conflict, models, finish_save));
        true
    }

    /// The file at `path` was deleted, and its document has no unsaved changes.
    pub fn gone(&mut self, path: PathBuf) {
        self.news.push(SaveNews::Gone(path));
    }

    /// The file at `path` can't be opened.
    pub fn unread(&mut self, path: &Path, why: String) {
        self.trouble.entry(path.to_owned()).or_default().push(why.clone());
        self.news.push(SaveNews::Unread(why));
    }

    /// The file at `path` is written or open now.
    pub fn settled(&mut self, path: &Path) {
        if let Some(said) = self.trouble.remove(path) {
            self.news.push(SaveNews::Settled(said));
        }
    }

    /// Why the document at `path` isn't saved, as a sentence.
    fn not_saved(&mut self, path: &Path, error: &EditorError) -> String {
        let why = why_not_saved(path, error);
        self.trouble.entry(path.to_owned()).or_default().push(why.clone());
        why
    }

    pub fn is_writing(&self, path: &Path) -> bool {
        self.waiting.iter().any(|save| save.path == path)
    }

    fn is_busy(&self) -> bool {
        !self.waiting.is_empty() || !self.looking_at_landscape.is_empty() || self.masks.is_writing() || self.lands.is_writing() || self.growth.is_writing()
    }

    /// Hands over what was painted and sculpted in `document`.
    fn save_strokes(&mut self, document: &Document) -> Vec<Edits> {
        document.unsaved_masks().for_each(|(_, mask)| self.masks.save(mask));
        document.unsaved_lands().for_each(|(_, land)| self.lands.save(land));
        document.unsaved_growth().for_each(|(_, paint)| self.growth.save(paint));
        document.unsaved_landscapes().map(|(_, landscape)| landscape.clone()).collect()
    }

    fn landscape_job(landscapes: Vec<Edits>) -> Option<Box<dyn FnOnce() -> std::io::Result<()> + Send>> {
        if landscapes.is_empty() {
            return None;
        }
        let saves = landscapes.iter().map(Edits::prepare_save).collect::<Vec<_>>();
        Some(Box::new(move || {
            for save in saves {
                save.write(&[])?;
            }
            Ok(())
        }))
    }

    /// Writes a file that is gone once more, with what is open here.
    fn write_again(&mut self, document: &Document) -> Result<(), String> {
        if self.ask_growth_change(document, None, true) {
            return Err("Resolve the changes to the growth file before saving.".into());
        }
        let landscape = Self::landscape_job(self.save_strokes(document));
        let (path, text) = (document.path.clone(), document.source.clone());
        self.written.insert(path.clone(), text.clone());
        let save = Save { path: path.clone(), text: text.clone(), open: true, said: true, has_landscape: landscape.is_some(), reply: None };
        let handed_over = self.waiting.hand_over_with(save, path, Some(text.into_bytes()), None, landscape);
        handed_over.map_err(|error| self.not_saved(&document.path, &error))
    }

    /// Hands over `document` if its file won't have its text anyway.
    pub fn hand_over(&mut self, document: &Document, open: bool) -> Result<(), String> {
        self.hand_over_reporting(document, open, None)
    }

    fn hand_over_reporting(&mut self, document: &Document, open: bool, reply: Option<mpsc::Sender<Result<(), String>>>) -> Result<(), String> {
        if self.ask_growth_change(document, None, true) {
            return Err("Resolve the changes to the growth file before saving.".into());
        }
        let landscape = Self::landscape_job(self.save_strokes(document));
        let before: Vec<&Save> = self.waiting.iter().filter(|save| save.open && save.path == document.path).collect();
        let same_text = before.last().map_or(document.saved(), |save| save.text.as_str()) == document.source;
        if same_text && landscape.is_none() {
            if let Some(reply) = reply {
                let _ = reply.send(Ok(()));
            }
            return Ok(());
        }
        // One of the saves before it can fail, then the file has the text it had.
        let known = [document.saved()].into_iter().chain(before.iter().map(|save| save.text.as_str()));
        let known = known.map(str::to_owned).collect();
        let save = Save { path: document.path.clone(), text: document.source.clone(), open, said: false, has_landscape: landscape.is_some(), reply };
        let bytes = (!same_text).then(|| document.source.clone().into_bytes());
        self.written.insert(document.path.clone(), document.source.clone());
        let handed_over = self.waiting.hand_over_with(save, document.path.clone(), bytes, Some(known), landscape);
        handed_over.map_err(|error| self.not_saved(&document.path, &error))
    }
}

impl EngineWorkspaceView {
    /// Scenes are written by the thread that writes the tabs, so a file that is open as both keeps its order.
    pub(crate) fn write_with(&mut self, disk: Disk) {
        self.saves.looking_at_landscape.disk = disk.clone();
        self.saves.waiting.disk = disk;
    }

    fn landscape_changes(&self) -> Vec<(PathBuf, Edits)> {
        let open = self.document.iter().chain(self.open_documents.values());
        let mut stores = Vec::new();
        for document in open {
            for edits in document.landscapes.values() {
                if !stores.iter().any(|(_, old)| edits.same_store(old)) {
                    stores.push((document.path.clone(), edits.clone()));
                }
            }
        }
        if let Some(document) = &self.document
            && let Some(view) = self.view3d.borrow().as_ref()
            && let Some(edits) = view.scene.landscape_edits.as_ref()
            && !stores.iter().any(|(_, old)| edits.same_store(old))
        {
            stores.push((document.path.clone(), edits.clone()));
        }
        stores
    }

    pub(crate) fn landscape_folders(&self) -> Vec<PathBuf> {
        self.landscape_changes().into_iter().filter_map(|(_, edits)| edits.disk_directory()).collect()
    }

    pub(crate) fn look_at_landscape_files(&mut self) {
        if !self.saves.looking_at_landscape.is_empty() {
            self.saves.landscape_look_again = true;
            return;
        }
        for (path, edits) in self.landscape_changes() {
            let (reply, refresh) = std::sync::mpsc::channel();
            let before = move || {
                let _ = reply.send(edits.refresh()?);
                Ok(())
            };
            let job = LandscapeDiskWork { scene: path.clone(), discarded: None, refresh: Some(refresh), finish_save: false };
            if let Err(error) = self.saves.looking_at_landscape.hand_over_with(job, path.clone(), None, None, Some(Box::new(before))) {
                self.saves.news.push(SaveNews::Unread(error.to_string()));
            }
        }
    }

    pub(crate) fn answer_landscape_changed(&mut self, path: &Path, conflict: SaveConflict, overwrite: bool, finish_save: bool) {
        let Some((_, edits)) = self.landscape_changes().into_iter().find(|(_, edits)| edits.directory() == conflict.directory) else { return };
        let discarded = (!overwrite).then_some(conflict.directory);
        let saving = overwrite.then(|| edits.prepare_save());
        let work = move || {
            if let Some(save) = saving {
                save.write(&conflict.cells).map(|_| ())
            } else {
                edits.reload_replacing(&conflict.cells)
            }
        };
        let job = LandscapeDiskWork { scene: path.to_owned(), discarded, refresh: None, finish_save: overwrite && finish_save };
        if let Err(error) = self.saves.looking_at_landscape.hand_over_with(job, path.to_owned(), None, None, Some(Box::new(work))) {
            self.saves.news.push(SaveNews::Failed(why_not_saved(path, &error)));
        }
    }

    /// Takes in the saves that have ended and waits for the others until `until`, without it for all of them. The
    /// errors are returned, not said.
    pub(super) fn collect_saves(&mut self, until: Option<Instant>) -> (bool, Vec<String>) {
        let (mut any, mut errors) = (false, Vec::new());
        if let Some(result) = self.collect_shape_save(until) {
            any = true;
            if let Err(error) = result {
                self.saves.news.push(SaveNews::Failed(error.clone()));
                errors.push(error);
            }
        }
        for result in self.editors.finished_saves(until) {
            any = true;
            match result {
                Ok(path) => {
                    self.names.forget();
                    self.saves.news.push(SaveNews::Saved(path));
                }
                Err(error) => {
                    self.saves.news.push(SaveNews::Failed(error.clone()));
                    errors.push(error);
                }
            }
        }
        while let Some((job, result)) = self.saves.looking_at_landscape.next(until) {
            if let Err(error) = result {
                if let Some(conflict) = landscape_conflict(&error) {
                    self.saves.news.push(SaveNews::LandscapeChanged(job.scene, conflict.clone(), job.finish_save));
                } else if job.refresh.is_some() {
                    self.saves.news.push(SaveNews::Unread(error.to_string()));
                } else {
                    self.saves.news.push(SaveNews::Failed(why_not_saved(&job.scene, &error)));
                }
            } else if let Some(report) = job.refresh.and_then(|refresh| refresh.try_recv().ok()) {
                any |= report.changed;
                self.saves.news.extend(report.unread.into_iter().map(SaveNews::Unread));
                self.saves.news.extend(report.recovered.into_iter().map(SaveNews::LandscapeRecovered));
                if let Some(conflict) = report.conflict {
                    self.saves.news.push(SaveNews::LandscapeChanged(job.scene, conflict, false));
                }
            } else if let Some(directory) = job.discarded {
                any = true;
                for document in self.document.iter_mut().chain(self.open_documents.values_mut()) {
                    document.forget_landscape_history(&directory);
                }
            } else if job.finish_save {
                any = true;
                let (saves, document) = self.kept(&job.scene);
                if let Some(document) = document && let Err(why) = saves.hand_over(document, true) {
                    errors.push(why.clone());
                    self.saves.news.push(SaveNews::Failed(why));
                }
            }
        }
        if self.saves.looking_at_landscape.is_empty() && std::mem::take(&mut self.saves.landscape_look_again) {
            self.look_at_landscape_files();
        }
        while let Some((save, answer)) = self.saves.waiting.next(until) {
            any = true;
            if let Err(error) = answer {
                let why = self.saves.not_saved(&save.path, &error);
                if let Some(reply) = save.reply {
                    let _ = reply.send(Err(why.clone()));
                }
                let news = if let Some(conflict) = landscape_conflict(&error) {
                    SaveNews::LandscapeChanged(save.path, conflict.clone(), true)
                } else {
                    match error {
                        EditorError::Changed(path) if save.open => SaveNews::Changed(path),
                        _ => SaveNews::Failed(why.clone()),
                    }
                };
                self.saves.news.push(news);
                errors.push(why);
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
            self.saves.settled(&save.path);
            if let Some(reply) = save.reply {
                let _ = reply.send(Ok(()));
            }
            if save.said {
                self.saves.news.push(SaveNews::Saved(save.path));
            }
        }
        for written in self.saves.masks.ended(until.is_none()) {
            any = true;
            if let Err(error) = written.result {
                self.saves.news.push(SaveNews::Failed(error.clone()));
                errors.push(error);
                continue;
            }
            let current = self.document.iter_mut().chain(&mut self.play_document);
            for document in current.chain(self.open_documents.values_mut()) {
                document.masks.now_on_disk(&written);
            }
        }
        for written in self.saves.lands.ended(until.is_none()) {
            any = true;
            if let Err(error) = written.result {
                self.saves.news.push(SaveNews::Failed(error.clone()));
                errors.push(error);
                continue;
            }
            let current = self.document.iter_mut().chain(&mut self.play_document);
            for document in current.chain(self.open_documents.values_mut()) {
                document.lands.now_on_disk(&written);
            }
        }
        for written in self.saves.growth.ended(until.is_none()) {
            any = true;
            if let Err(error) = &written.result {
                let docs = self.document.iter().chain(&self.play_document).chain(self.open_documents.values());
                let mut asked = false;
                for document in docs {
                    if let Some((name, _)) = document.unsaved_growth().find(|(_, paint)| paint.file() == written.file.as_path()) {
                        asked |= self.saves.ask_growth_change(document, Some(name), true);
                    }
                }
                if !asked {
                    self.saves.news.push(SaveNews::Failed(error.clone()));
                }
                errors.push(error.clone());
                continue;
            }
            let current = self.document.iter_mut().chain(&mut self.play_document);
            for document in current.chain(self.open_documents.values_mut()) {
                document.growth.now_on_disk(&written);
            }
            self.growth_files_changed(std::slice::from_ref(&written.file));
        }
        (any, errors)
    }

    /// Says how a save went that began with `handed_over`, waiting no longer than nobody notices or, for who needs the
    /// file, until it is there. Whether nothing failed so far.
    pub(super) fn end_save(&mut self, handed_over: Result<(), String>, wait: bool) -> bool {
        let window_wait = if self.saves.waiting.iter().any(|save| save.has_landscape) { Duration::ZERO } else { NOT_NOTICED };
        self.end_save_by(handed_over, (!wait).then(|| Instant::now() + window_wait))
    }

    fn end_save_by(&mut self, handed_over: Result<(), String>, until: Option<Instant>) -> bool {
        let (_, mut errors) = self.collect_saves(until);
        if let Err(error) = handed_over {
            self.saves.news.push(SaveNews::Failed(error.clone()));
            errors.push(error);
        }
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
        if self.previews_only() {
            return false;
        }
        if wait && let Some(path) = self.shape_saving_path() {
            self.saves.shape_save.as_mut().unwrap().save_scene = true;
            if let Err(error) = self.before_scene_save(&path, true) {
                return self.end_save(Err(error), true);
            }
        }
        if let Some(saved) = self.editors.save() {
            return self.end_editors(saved, wait);
        }
        self.look_at_landscape_files();
        if let Some(path) = self.document.as_ref().map(|doc| doc.path.clone())
            && let Err(error) = self.before_scene_save(&path, wait)
        {
            return self.end_save(Err(error), wait);
        }
        if !wait && self.saves.shape_save.as_ref().is_some_and(|save| {
            save.save_scene && self.document.as_ref().is_some_and(|doc| doc.path == save.path)
        }) {
            return true;
        }
        let handed_over = self.document.as_ref().map_or(Ok(()), |document| {
            // Who saves a scene without changes wants its file. With changes it is asked first.
            let again = !document.dirty() && !self.saves.is_writing(&document.path);
            if again && matches!(document.path.try_exists(), Ok(false)) {
                self.saves.write_again(document)
            } else {
                self.saves.hand_over(document, true)
            }
        });
        self.end_save(handed_over, wait)
    }

    /// Asks about the files of editors that another program changed as well. None of them is written before somebody decides.
    fn ask_for_editors(&mut self) -> Result<(), String> {
        let mut result = Ok(());
        for file in self.editors.questions() {
            result = Err(why_not_saved(&file, &EditorError::Changed(file.clone())));
            self.saves.changed(file);
        }
        result
    }

    fn report_editor_writes(&mut self) {
        if self.editors.saves_pending() {
            let waiting: HashSet<_> = self.editors.saving_files().collect();
            self.saves.news.extend(waiting.difference(&self.saves.editor_waiting).cloned().map(SaveNews::Waits));
            self.saves.editor_waiting = waiting;
        } else {
            self.saves.editor_waiting.clear();
        }
    }

    /// The same as [`end_save`](Self::end_save) after something was done with the editors of files.
    fn end_editors(&mut self, done: Result<(), String>, wait: bool) -> bool {
        let fine = if !wait && self.editors.saves_pending() {
            self.end_save_by(done, Some(Instant::now()))
        } else {
            self.end_save(done, wait)
        };
        self.report_editor_writes();
        self.ask_for_editors().is_ok() && fine
    }

    /// Saves the shown document. Whether its file has it now, for who reads the file next.
    pub(crate) fn save(&mut self) -> bool {
        self.save_document(true)
    }

    /// Saves the shown document without holding up the window. `false` when it failed right away.
    pub(crate) fn save_aside(&mut self) -> bool {
        self.is_behind = true;
        self.save_document(false)
    }

    /// Saves one of the open files, whichever is shown. Whether its file has all of it now.
    pub(super) fn save_open_file(&mut self, path: &Path) -> bool {
        if let Err(error) = self.before_scene_save(path, true) {
            return self.end_save(Err(error), true);
        }
        if let Some(saved) = self.editors.save_one(path) {
            self.end_editors(saved, true);
        } else {
            self.look_at_landscape_files();
            let shown = if self.is_preview() { &self.play_document } else { &self.document };
            let mut open = shown.iter().chain(self.open_documents.values());
            let handed_over = open.find(|document| document.path == path).map_or(Ok(()), |document| self.saves.hand_over(document, true));
            self.end_save(handed_over, true);
        }
        !self.is_unsaved(path)
    }

    /// Whether what is shown belongs to a preview that isn't kept.
    pub(super) fn is_preview(&self) -> bool {
        self.running && !self.play_keep
    }

    /// Whether what is shown belongs to a preview that isn't kept, which is no scene to save. Says so.
    fn previews_only(&mut self) -> bool {
        let previews = self.is_preview();
        if previews {
            self.end_save(Err(KEEP_OR_STOP.into()), false);
            self.saves.waits_for_preview = true;
        }
        previews
    }

    /// The document at `path` that its file belongs to, which isn't the shown one while a preview runs that isn't kept.
    fn kept(&mut self, path: &Path) -> (&mut Saves, Option<&mut Document>) {
        let shown = if self.running && !self.play_keep { &mut self.play_document } else { &mut self.document };
        let mut all = shown.iter_mut().chain(self.open_documents.values_mut());
        (&mut self.saves, all.find(|document| document.path == path))
    }

    /// Writes what is open here over the text another program gave the file. A third text that comes in between stays,
    /// and is asked about again.
    pub(crate) fn keep_mine(&mut self, path: &Path) -> bool {
        self.is_behind = true;
        if let Some(kept) = self.editors.of_file(path).map(|editor| editor.keep_mine(path)) {
            return self.end_editors(kept, false);
        }
        let _ = self.finish_saves();
        let (saves, document) = self.kept(path);
        let Some(document) = document else { return false };
        let handed_over = match std::fs::read_to_string(path) {
            Ok(text) => {
                document.now_on_disk(&text);
                saves.hand_over(document, true)
            }
            Err(source) if source.kind() == std::io::ErrorKind::NotFound => saves.write_again(document),
            Err(source) => Err(why_not_saved(path, &EditorError::Io { path: path.to_owned(), source })),
        };
        self.end_save(handed_over, false)
    }

    /// Shows what another program wrote into the file. One step back brings the changes made here again.
    pub(crate) fn take_other(&mut self, path: &Path) -> bool {
        self.is_behind = true;
        if let Some(taken) = self.editors.of_file(path).map(|editor| editor.take_other(path)) {
            return self.end_editors(taken, false);
        }
        let _ = self.finish_saves();
        let read = std::fs::read_to_string(path);
        let read = read.map_err(|source| why_not_saved(path, &EditorError::Io { path: path.to_owned(), source }));
        let taken = read.and_then(|text| {
            if let Some(document) = self.kept(path).1 {
                document.take_file(text.clone())?;
                document.discard_landscape_strokes();
            }
            // The preview goes along with the scene it was started from.
            match self.document.as_mut().filter(|document| document.path == path) {
                Some(document) => {
                    if document.source != text {
                        document.take_file(text)?;
                        document.discard_landscape_strokes();
                    }
                    Ok(())
                }
                None => Ok(()),
            }
        });
        self.forget_pictures();
        self.end_save(taken, false)
    }

    pub(crate) fn answer_growth_changed(&mut self, scene: &Path, conflict: GrowthConflict, overwrite: bool, finish_save: bool) {
        let (saves, document) = self.kept(scene);
        let Some(document) = document else { return };
        let Some(path) = document.growth.answer(&conflict, overwrite) else {
            saves.ask_growth_change(document, Some(&conflict.name), finish_save);
            return;
        };
        if overwrite {
            if finish_save {
                let offered = saves.hand_over(document, true);
                self.end_save(offered, false);
            } else if let Some(file) = document.growth.unsaved_file(&conflict.name) {
                saves.growth.save(file);
            }
        } else {
            document.drop_growth_steps(std::slice::from_ref(&conflict.name));
            saves.news.push(SaveNews::GrowthReloaded(format!("Reloaded {}. Unsaved growth strokes were discarded.", conflict.name)));
            self.growth_files_changed(&[path]);
            self.is_behind = true;
        }
    }

    /// Once the new paint has been read, earlier strokes can no longer describe this file.
    pub(super) fn refresh_growth_history(&mut self) -> bool {
        let Some(library) = self.library3d.there() else { return false };
        let mut waiting = false;
        let mut ready = |name: &str, path: &Path| {
            if !super::same_file(&library.root.join(name), path) {
                return false;
            }
            let cooks = library.cooks().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            match cooks.growth_update(&AssetPath::new(name)) {
                Some(CookState::Ready(_) | CookState::Failed(_)) => true,
                Some(CookState::Waiting | CookState::Cooking { .. }) => {
                    waiting = true;
                    false
                }
                None => false,
            }
        };
        let docs = self.document.iter_mut().chain(&mut self.play_document).chain(&mut self.live);
        let files: BTreeSet<String> = docs.chain(self.open_documents.values_mut())
            .flat_map(|document| document.forget_reloaded_growth(&mut ready)).collect();
        if !files.is_empty() {
            let files = files.into_iter().collect::<Vec<_>>().join(", ");
            self.saves.news.push(SaveNews::GrowthReloaded(format!("Removed older strokes from Undo and Redo after {files} changed on disk.")));
        }
        waiting
    }

    pub(super) fn discard_landscape_for(&mut self, path: &Path) {
        let owned = self.document.iter().chain(self.open_documents.values()).any(|document| {
            document.path == path && document.landscapes.values().any(|edits| edits.owner().as_deref() == Some(path))
        });
        if owned {
            let _ = self.finish_saves();
            if let Some(document) = self.kept(path).1 {
                document.discard_landscape_strokes();
            }
        }
    }

    pub(crate) fn discard_all_landscapes(&mut self) {
        let _ = self.finish_saves();
        for document in self.document.iter_mut().chain(self.open_documents.values_mut()) {
            document.discard_landscape_strokes();
        }
    }

    pub(super) fn save_landscape_owner(&mut self, owner: &Path) {
        let (saves, document) = self.kept(owner);
        let offered = document.ok_or_else(|| "Open the scene with the unsaved landscape edits first.".to_owned())
            .and_then(|document| saves.hand_over(document, true));
        self.end_save(offered, false);
    }

    /// Writes the document at `path` into another file and goes on with it there. The old file keeps what it has.
    pub(crate) fn save_as(&mut self, path: &Path, target: &Path) -> bool {
        self.is_behind = true;
        if self.previews_only() {
            return false;
        }
        if self.editors.of_file(path).is_some() {
            let result = self.write_editor_as(path, target);
            return self.end_editors(result, false);
        }
        let _ = self.finish_saves();
        let named = with_ending(target, path);
        if super::same_file(&named, path) {
            return self.keep_mine(path);
        }
        let result = self.write_as(path, named, target);
        self.end_save(result, false)
    }

    /// The same for the editor whose changes go to `path`. It can't go on in another file, since a rig belongs to the model
    /// beside it, so it goes on with what its own file has.
    fn write_editor_as(&mut self, path: &Path, chosen: &Path) -> Result<(), String> {
        let named = |path: &Path| path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let own = named(path);
        let ending = own.split_once('.').map_or("", |(_, ending)| ending);
        let mut name = named(chosen);
        if !name.ends_with(&format!(".{ending}")) {
            name = format!("{}.{ending}", name.strip_suffix(".hor").unwrap_or(&name));
        }
        let target = chosen.with_file_name(&name);
        let same = super::same_file(&target, path);
        // Whether to write over it was asked for the name that was chosen, not for the one it got here.
        if !same && target != chosen && target.exists() {
            return Err(format!("{name} already exists. Choose another name."));
        }
        if !same && self.is_unsaved(&target) {
            return Err(format!("{name} is open. Choose another name."));
        }
        let editor = self.editors.of_file(path).ok_or("Nothing to save")?;
        if same {
            return editor.keep_mine(path);
        }
        editor.save_as(path, &target)?;
        if !editor.saves_pending() {
            self.saves.news.push(SaveNews::Saved(target));
        }
        Ok(())
    }

    fn write_as(&mut self, path: &Path, target: PathBuf, chosen: &Path) -> Result<(), String> {
        let name = target.file_name().unwrap_or_default().to_string_lossy().into_owned();
        // Whether to write over it was asked for the name that was chosen, not for the one it got here.
        if target != chosen && target.exists() {
            return Err(format!("{name} already exists. Choose another name."));
        }
        let shown = self.document.as_ref().is_some_and(|document| document.path == path);
        let is_target = |document: &&Document| super::same_file(&document.path, &target);
        if self.document.iter().filter(|_| !shown).chain(self.open_documents.values().filter(|open| open.dirty())).any(|open| is_target(&open)) {
            return Err(format!("{name} is open. Choose another name."));
        }
        let mut document = self.kept(path).1.ok_or("Nothing to save")?.clone();
        let root = self.project.clone().or(self.root.clone()).unwrap_or_default();
        document.go_to_path(target.clone(), &root)?;
        let landscape = Saves::landscape_job(self.saves.save_strokes(&document));
        let text = document.source.clone();
        let save = Save { path: target.clone(), text: text.clone(), open: false, said: false, has_landscape: landscape.is_some(), reply: None };
        let handed_over = self.saves.waiting.hand_over_with(save, target.clone(), Some(text.clone().into_bytes()), None, landscape);
        handed_over.map_err(|error| why_not_saved(&target, &error))?;
        for written in self.saves.masks.ended(true) {
            written.result.as_ref().map_err(String::clone)?;
            document.masks.now_on_disk(&written);
        }
        for written in self.saves.lands.ended(true) {
            written.result.as_ref().map_err(String::clone)?;
            document.lands.now_on_disk(&written);
        }
        for written in self.saves.growth.ended(true) {
            written.result.as_ref().map_err(String::clone)?;
            document.growth.now_on_disk(&written);
            self.growth_files_changed(std::slice::from_ref(&written.file));
        }
        while let Some((_, answer)) = self.saves.waiting.next(None) {
            answer.map_err(|error| why_not_saved(&target, &error))?;
        }
        document.now_on_disk(&text);
        self.saves.written.insert(target.clone(), text);
        if let Some(previous) = self.kept(path).1 {
            previous.discard_landscape_strokes();
        }
        self.open_documents.retain(|open, _| open != path && !super::same_file(open, &target));
        if shown {
            self.project = super::prefabs::base_dir(self.root.as_deref(), &target);
            self.document = Some(document);
        } else {
            self.open_documents.insert(target.clone(), document);
        }
        self.forget_pictures();
        self.refresh_files();
        self.saves.news.push(SaveNews::Saved(target));
        Ok(())
    }

    /// Whether the shown document was found on the disk as it is now, after which its end is noticed.
    #[cfg(test)]
    pub(crate) fn knows_the_file(&mut self) -> bool {
        let Some(document) = &self.document else { return false };
        self.files_seen.1.get(&document.path).is_some_and(|seen| seen.0.is_some() && seen.0 == super::modified(&document.path))
    }

    /// The file of the shown document, for who asks for another name.
    pub(crate) fn shown_path(&self) -> Option<PathBuf> {
        self.document.as_ref().map(|document| document.path.clone())
    }

    /// Whether the document at `path` has changes that aren't in its file.
    pub(crate) fn is_unsaved(&self, path: &Path) -> bool {
        self.unsaved_open_documents().any(|document| document.path == path)
            || self.editors.is_unsaved(path)
            || self.shape_saving_path().as_deref() == Some(path)
    }

    /// Whether one of the editors that aren't a scene has changes that would go into this file.
    pub(crate) fn editor_has_changes_for(&self, file: &Path) -> bool {
        self.editors.is_unsaved(file)
    }

    /// Hands every unsaved document to the disk. How many are saved and still writing, if no write failed right away.
    pub(crate) fn save_all_aside(&mut self) -> Option<(usize, usize)> {
        let mut files: HashSet<_> = self.editors.changed_files().chain(self.editors.saving_files()).collect();
        let pending = self.shape_saving_path();
        if let Some(path) = &pending {
            self.saves.shape_save.as_mut().unwrap().save_scene = true;
            self.saves.news.push(SaveNews::Waits(path.clone()));
            files.insert(path.clone());
        }
        let shown = if self.running && !self.play_keep { &self.play_document } else { &self.document };
        let mut result = self.editors.save_all();
        for document in shown.iter().chain(self.open_documents.values())
            .filter(|document| document.dirty() && pending.as_ref() != Some(&document.path))
        {
            files.insert(document.path.clone());
            result = result.and(self.saves.hand_over(document, true));
        }
        if !files.is_empty() && !self.end_editors(result, false) {
            return None;
        }
        let pending = self.shape_saving_path();
        let writing = files.iter()
            .filter(|path| self.saves.is_writing(path) || self.saves.editor_waiting.contains(*path) || pending.as_ref() == Some(*path))
            .count();
        Some((files.len() - writing, writing))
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

    /// Writes `to` into the file of a prefab that has `from` now, and waits until it is there. With an error the file is
    /// as it was. What was painted in the shown scene and stands in `to` is written before.
    pub(super) fn write_prefab(&mut self, path: &Path, from: &str, to: &str) -> Result<(), String> {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        if self.saves.is_writing(path) {
            self.end_save(Ok(()), true);
        }
        let mut open = self.document.iter().chain(&self.play_document).chain(self.open_documents.values());
        if open.any(|document| document.dirty() && super::same_file(&document.path, path)) {
            return Err(format!("{name} has unsaved changes. Save it first."));
        }
        let mut prefab = Document::load(path).map_err(|why| format!("Can't read {name}: {why}"))?;
        if prefab.source != from {
            return Err(format!("{name} was changed in the meantime"));
        }
        prefab.change_text(to.to_owned())?;
        self.save_strokes_of(to)?;
        self.saves.hand_over(&prefab, false)?;
        let (_, errors) = self.collect_saves(None);
        Parts::forget_known();
        let is_written = std::fs::read_to_string(path).is_ok_and(|text| text == to);
        self.ended_with(errors, (!is_written).then_some(&*name))
    }

    /// Writes the texts of several files that belong to one step, or none of them. With `forth` each gets what it has
    /// after the step, else what it had before. A file that has something else by now, or unsaved changes here, stops it.
    pub(super) fn write_files(&mut self, changes: &[FileChange], forth: bool) -> Result<(), String> {
        let _ = self.finish_saves();
        let texts = |change: &FileChange| {
            if forth { (change.before.clone(), change.after.clone()) } else { (change.after.clone(), change.before.clone()) }
        };
        for change in changes {
            self.is_free(&change.path)?;
            let name = change.path.file_name().unwrap_or_default().to_string_lossy();
            let now = match std::fs::read_to_string(&change.path) {
                Err(why) if why.kind() == std::io::ErrorKind::NotFound && texts(change).0.is_empty() => String::new(),
                now => now.map_err(|why| format!("Can't read {name}: {why}"))?,
            };
            if now != texts(change).0 {
                return Err(format!("{name} was changed in the meantime"));
            }
        }
        for (at, change) in changes.iter().enumerate() {
            let (_, to) = texts(change);
            let Err(error) = put(&change.path, &to) else { continue };
            let mut why = why_not_saved(&change.path, &error);
            for done in &changes[..at] {
                if let Err(error) = put(&done.path, &texts(done).0) {
                    why = format!("{why} {}", why_not_saved(&done.path, &error));
                }
            }
            return Err(why);
        }
        Parts::forget_known();
        for change in changes {
            let (_, to) = texts(change);
            self.script_saved(&change.path, &to);
            self.saves.written.insert(change.path.clone(), to);
        }
        Ok(())
    }

    /// Whether a file can be written without anything being lost that is open here or as a tab.
    pub(super) fn is_free(&self, path: &Path) -> Result<(), String> {
        let mut open = self.document.iter().chain(&self.play_document).chain(self.open_documents.values());
        let is_held = open.any(|document| document.dirty() && super::same_file(&document.path, path))
            || self.unsaved_tabs.iter().any(|tab| super::same_file(tab, path));
        if !is_held {
            return Ok(());
        }
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        Err(format!("{name} has unsaved changes. Save it first."))
    }

    /// Saves what was painted and sculpted in the shown scene and stands in `prefab`, the text of one that is written next. Once
    /// only the prefab names such a picture, the scene can't know any more that it isn't saved.
    fn save_strokes_of(&mut self, prefab: &str) -> Result<(), String> {
        let mut painted = vec![];
        if let Some(document) = &self.document {
            if document.unsaved_growth().any(|(name, _)| prefab.contains(name) && self.saves.ask_growth_change(document, Some(name), false)) {
                return Err("Resolve the changes to the growth file before saving.".into());
            }
            let landscapes = document.unsaved_landscapes().filter(|(path, _)| prefab.contains(&document::quoted(path)))
                .map(|(_, edits)| edits.clone()).collect();
            if let Some(work) = Saves::landscape_job(landscapes) {
                let path = document.path.clone();
                let save = Save { path: path.clone(), text: document.source.clone(), open: false, said: false, has_landscape: true, reply: None };
                self.saves.waiting.hand_over_with(save, path.clone(), None, None, Some(work)).map_err(|why| why_not_saved(&path, &why))?;
                let (_, errors) = self.collect_saves(None);
                if let Some(error) = errors.into_iter().next() { return Err(error); }
            }
        }
        for (path, land) in self.document.iter().flat_map(Document::unsaved_lands) {
            if prefab.contains(path) {
                self.saves.lands.save(land);
                painted.push(path.to_owned());
            }
        }
        for (path, mask) in self.document.iter().flat_map(Document::unsaved_masks) {
            if prefab.contains(path) {
                self.saves.masks.save(mask);
                painted.push(path.to_owned());
            }
        }
        for (path, paint) in self.document.iter().flat_map(Document::unsaved_growth) {
            if prefab.contains(path) {
                self.saves.growth.save(paint);
                painted.push(path.to_owned());
            }
        }
        if painted.is_empty() {
            return Ok(());
        }
        let (_, errors) = self.collect_saves(None);
        let masks = self.document.iter().flat_map(Document::unsaved_masks).map(|(path, _)| path);
        let lands = self.document.iter().flat_map(Document::unsaved_lands).map(|(path, _)| path);
        let growth = self.document.iter().flat_map(Document::unsaved_growth).map(|(path, _)| path);
        let unsaved: Vec<_> = masks.chain(lands).chain(growth).collect();
        painted.retain(|path| unsaved.contains(&path.as_str()));
        let failed = painted.first().map(|path| path.rsplit('/').next().unwrap_or(path));
        self.ended_with(errors, failed)
    }

    /// Hands the error of the file that is called `failed` to who asked for it. The others go to the console.
    fn ended_with(&mut self, mut errors: Vec<String>, failed: Option<&str>) -> Result<(), String> {
        let why = failed.map(|name| {
            let own = errors.iter().position(|why| why.contains(name));
            own.map_or_else(|| format!("{name} isn't saved"), |at| errors.remove(at))
        });
        self.saves.news.retain(|news| !matches!(news, SaveNews::Failed(said) if Some(said) == why.as_ref()));
        for error in errors {
            self.push_console(error, true);
        }
        why.map_or(Ok(()), Err)
    }

    /// Writes every document [`unsaved_documents`](Self::unsaved_documents) names and waits for the disk.
    pub(crate) fn save_unsaved_documents(&mut self) -> Result<(), String> {
        let shape = self.collect_shape_save(None).transpose().map(drop);
        let shape_error = self.saves.shape_failure.take().map(|(_, error)| error);
        shape?;
        if let Some(error) = shape_error { return Err(error) }
        let shown = if self.running && !self.play_keep { &self.play_document } else { &self.document };
        let mut result = self.editors.save_all();
        for document in shown.iter().chain(self.open_documents.values()) {
            result = result.and(self.saves.hand_over(document, true));
        }
        let (_, errors) = self.collect_saves(None);
        // Whoever closes Hex has to decide before as well.
        let result = result.and(self.ask_for_editors());
        // Who asked for it says what failed. A question stays one.
        self.saves.news.retain(|news| !matches!(news, SaveNews::Failed(_)));
        result.and(errors.into_iter().next().map_or(Ok(()), Err))
    }

    /// The documents that aren't saved, with a number that is another one after each change, and the largest number of
    /// all, which costs nothing to ask for in every frame.
    pub(crate) fn unsaved_texts(&self) -> impl Iterator<Item = (&Path, u64, Cow<'_, str>)> {
        self.unsaved_open_documents().map(|document| {
            let (path, source) = (&*document.path, &*document.source);
            let mut notes = self.saves.masks.notes(document.unsaved_masks());
            notes += &self.saves.lands.notes(document.unsaved_lands());
            notes += &self.saves.growth.notes(document.unsaved_growth());
            let lands = document.landscape_copies();
            notes += &self.saves.landscape_copies.notes(lands.iter().map(|(path, copy)| (*path, copy)));
            if notes.is_empty() {
                return (path, document.revision(), source.into());
            }
            let line = if source.ends_with('\n') { "" } else { "\n" };
            let state = document.revision().max(self.saves.masks.copied).max(self.saves.lands.copied).max(self.saves.growth.copied)
                .max(self.saves.landscape_copies.copied);
            (path, state, format!("{source}{line}{notes}").into())
        })
    }

    /// The text of an open document whose file has another one.
    pub(crate) fn unsaved_text(&self, path: &Path) -> Option<String> {
        self.unsaved_open_documents().find(|document| super::same_file(&document.path, path)).map(|document| document.source.clone())
    }

    /// An agent gives a scene this text for a request. Its document takes it as a part of the step of that request.
    pub(crate) fn asked_for(&mut self, path: &Path, text: &str, request: u64) {
        self.saves.asked.insert(path.to_owned(), (text.to_owned(), request));
    }

    /// Gives an open document with unsaved changes the text `to`, as one step of undo. It stays unsaved.
    pub(crate) fn change_unsaved(&mut self, path: &Path, from: &str, to: String) -> Result<(), String> {
        self.is_behind = true;
        if self.is_preview() {
            return Err("a preview is running. Stop the preview or keep its changes first.".into());
        }
        if self.drag.is_some() || self.edit.is_some() {
            return Err("the user is editing it. Try again in a moment.".into());
        }
        let shown = self.document.as_ref().is_some_and(|document| super::same_file(&document.path, path));
        let chosen = if shown { self.chosen_paths() } else { Vec::new() };
        let mut all = self.document.iter_mut().chain(self.open_documents.values_mut());
        let document = all.find(|document| super::same_file(&document.path, path)).ok_or("it was closed.")?;
        if document.source != from {
            return Err("it was changed in the meantime. Read it again.".into());
        }
        document.works_for(self.saves.request_of(path, &to));
        let changed = document.change_text(to);
        document.works_for(None);
        changed?;
        if shown {
            self.has_other_text(&chosen);
        }
        Ok(())
    }

    /// What was written into the files of open documents just now belongs to them.
    pub(super) fn reads_files_now(&mut self) {
        self.files_seen.0 = None;
        self.is_behind |= self.follow_files();
    }

    /// An open document with all of its steps and strokes, to be changed outside of the window.
    pub(crate) fn lend(&mut self, path: &Path) -> Option<Lent> {
        self.reads_files_now();
        let shown = if self.is_preview() { &self.play_document } else { &self.document };
        let mut open = shown.iter().chain(self.open_documents.values());
        open.find(|document| super::same_file(&document.path, path)).map(|document| Lent::of(document.clone()))
    }

    pub(crate) fn is_brush_painting(&self) -> bool {
        self.view3d.borrow().as_ref().is_some_and(|view| view.brush.is_painting())
    }

    /// Takes back a document that was lent, or one that nobody had open. It is saved if it was saved before.
    pub(crate) fn take_lent(&mut self, mut lent: Lent) -> Result<Option<SaveAnswer>, String> {
        self.is_behind = true;
        let landscape = lent.has_landscape_stroke();
        if landscape && self.is_brush_painting() {
            return Err(LANDSCAPE_PAINTING.into());
        }
        if self.is_preview() {
            return Err("a preview is running. Stop the preview or keep its changes first.".into());
        }
        if self.drag.is_some() || self.edit.is_some() {
            return Err("the user is editing it. Try again in a moment.".into());
        }
        let (path, was_saved) = (lent.document.path.clone(), lent.was_saved);
        if landscape && self.shape_saving_path().as_ref() == Some(&path) {
            return Err(CHANGED_MEANWHILE.into());
        }
        let shown = self.document.as_ref().is_some_and(|document| document.path == path);
        let chosen = if shown { self.chosen_paths() } else { Vec::new() };
        let mut text_changed = false;
        match self.document.iter_mut().chain(self.open_documents.values_mut()).find(|document| document.path == path) {
            Some(document) if document.state() != lent.state => return Err(CHANGED_MEANWHILE.into()),
            Some(document) => {
                lent.apply_landscape(true)?;
                text_changed = document.source != lent.document.source;
                *document = lent.document;
                document.works_for(None);
            }
            None => {
                lent.apply_landscape(false)?;
                lent.document.works_for(None);
                self.open_documents.insert(path.clone(), lent.document);
            }
        }
        if shown && (!landscape || text_changed) {
            self.has_other_text(&chosen);
        }
        if was_saved && landscape {
            self.look_at_landscape_files();
            let (reply, answer) = mpsc::channel();
            let (saves, document) = self.kept(&path);
            let document = document.expect("the scene that took back the stroke");
            let offered = saves.hand_over_reporting(document, true, Some(reply));
            if !self.end_save(offered, false) {
                return Err("It was painted, but saving failed. See the Console of the Engine workspace for details.".into());
            }
            return Ok(Some(answer));
        }
        if was_saved && !self.save_open_file(&path) {
            return Err("it was changed, but saving failed. See the Console of the Engine workspace for details.".into());
        }
        Ok(None)
    }

    fn unsaved_open_documents(&self) -> impl Iterator<Item = &Document> {
        let shown = if self.running && !self.play_keep { &self.play_document } else { &self.document };
        shown.iter().chain(self.open_documents.values()).filter(|document| document.dirty())
    }

    /// Copies what was painted and sculpted and isn't saved, for a Hex after a crash. Whether another copy is due.
    pub(crate) fn copy_strokes(&mut self) -> bool {
        let Some(root) = self.project.clone() else { return false };
        let (mut masks, mut lands) = (std::mem::take(&mut self.saves.masks), std::mem::take(&mut self.saves.lands));
        let mut more = masks.copy(&root, self.unsaved_open_documents().flat_map(Document::unsaved_masks));
        more |= lands.copy(&root, self.unsaved_open_documents().flat_map(Document::unsaved_lands));
        (self.saves.masks, self.saves.lands) = (masks, lands);
        let mut growth = std::mem::take(&mut self.saves.growth);
        more |= growth.copy(&root, self.unsaved_open_documents().flat_map(Document::unsaved_growth));
        self.saves.growth = growth;
        let mut copies = std::mem::take(&mut self.saves.landscape_copies);
        let lands: Vec<_> = self.unsaved_open_documents().flat_map(Document::landscape_copies).collect();
        more |= copies.copy(&root, lands.iter().map(|(path, copy)| (*path, copy)));
        drop(lands);
        self.saves.landscape_copies = copies;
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
        let (text, notes) = without_notes(text, &[Mask::NOTE, Land::NOTE, GrowthPaint::NOTE, RecoveryCopy::NOTE]);
        if *document.source == *text && notes.is_empty() {
            return Ok(false);
        }
        if *document.source != *text {
            document.take_back(text)?;
        }
        for (directory, copy) in noted::<RecoveryCopy>(notes) {
            use horizon::content::{ContentStore, DiskSource};
            use std::sync::Arc;

            let root = super::prefabs::base_dir(self.root.as_deref(), path).ok_or("No project for the landscape recovery")?;
            let recover = || -> Result<(Edits, PathBuf), String> {
                let copies = root.join(RecoveryCopy::COPIES).canonicalize().map_err(|why| why.to_string())?;
                let copy = copy.canonicalize().map_err(|why| why.to_string())?;
                if !copy.starts_with(&copies) || copy == copies {
                    return Err("The landscape recovery copy is outside the project.".to_owned());
                }
                let store = ContentStore::new(Arc::new(DiskSource::with_root(&root)));
                let edits = Edits::open_shared(&store, &directory).map_err(|why| why.to_string())?;
                edits.recover_unsaved(&copy, path).map_err(|why| why.to_string())?;
                Ok((edits, copy))
            };
            match recover() {
                Ok((edits, copy)) => {
                    if let Some(folder) = edits.disk_directory() {
                        self.saves.landscape_copies.take_up(folder, copy);
                    }
                    document.recover_landscape_field(&directory);
                    document.landscapes.insert(directory, edits);
                }
                Err(why) => self.push_console(format!("Can't recover the unsaved landscape edits in {directory}: {why}"), true),
            }
        }
        for (mask, copy) in noted::<Mask>(notes) {
            let read = std::fs::read(&copy).map_err(|error| error.to_string());
            match read.and_then(|bytes| GroundPaint::read(&bytes, Vec2::ONE)) {
                Ok(paint) => {
                    let file = self.project.as_deref().unwrap_or(Path::new("")).join(&mask);
                    self.saves.masks.take_up(file.clone(), copy);
                    document.masks.open(&mask, file, paint, next_revision(), true);
                }
                Err(error) => {
                    self.push_console(format!("Can't recover the unsaved painting in {mask}: {error}"), true);
                }
            }
        }
        for (land, copy) in noted::<Land>(notes) {
            let folder = self.project.as_deref().unwrap_or(Path::new("")).join(&land);
            let mut on_disk = Heights::default();
            let read = lands::read_over(&mut on_disk, &folder).and_then(|()| {
                let mut heights = on_disk.clone();
                lands::read_over(&mut heights, &copy).map(|()| heights)
            });
            match read {
                Ok(heights) => {
                    self.saves.lands.take_up(folder.clone(), copy);
                    document.lands.open(&land, folder, on_disk, Some(heights), next_revision());
                }
                Err(error) => {
                    self.push_console(format!("Can't recover the unsaved terrain edits in {land}: {error}"), true);
                }
            }
        }
        if self.document.as_ref().is_some_and(|shown| shown.path == path) {
            self.document = None;
        }
        for (name, copy) in noted::<GrowthPaint>(notes) {
            let root = self.project.as_deref().unwrap_or(Path::new(""));
            let restore = || {
                let file = paint_file(root, &name)?;
                let bytes = std::fs::read(&copy).map_err(|error| error.to_string())?;
                let paint = horizon::components3d::GrowthFile3D::read(&bytes)?;
                Ok::<_, String>((file, paint))
            };
            match restore() {
                Ok((file, paint)) => {
                    self.saves.growth.take_up(file.clone(), copy);
                    let from = disk_stamp(&file);
                    document.growth.change(&name, file, paint.into(), next_revision(), from);
                }
                Err(error) => self.push_console(format!("Can't recover the unsaved growth in {name}: {error}"), true),
            }
        }
        self.open_documents.insert(path.to_owned(), document);
        self.load(path.to_owned());
        Ok(true)
    }

    fn before_scene_save(&mut self, path: &Path, wait: bool) -> Result<(), String> {
        if self.shape_saving_path().as_deref() == Some(path) {
            if wait {
                let result = self.collect_shape_save(None).transpose().map(|_| ());
                self.saves.shape_failure.take_if(|(file, _)| file == path);
                return result;
            } else {
                self.saves.shape_save.as_mut().unwrap().save_scene = true;
                self.saves.news.push(SaveNews::Waits(path.to_owned()));
            }
        }
        self.saves.shape_failure.take_if(|(file, _)| file == path);
        Ok(())
    }

    fn collect_shape_save(&mut self, until: Option<Instant>) -> Option<Result<(), String>> {
        let (path, save_scene, result) = self.take_shape_change(until)?;
        let result = result.and_then(|()| {
            if save_scene {
                let current = self.document.as_ref().filter(|doc| doc.path == path);
                if let Some(document) = current.or_else(|| self.open_documents.get(&path)) {
                    self.saves.hand_over(document, true)?;
                    if let Some(waiting) = self.saves.waiting.last_mut().filter(|save| save.path == path) {
                        waiting.said = true;
                    }
                }
            }
            Ok(())
        });
        if let Err(error) = &result {
            self.saves.shape_failure = Some((path, error.clone()));
        } else {
            self.saves.shape_failure.take_if(|(file, _)| *file == path);
        }
        Some(result)
    }

    pub(super) fn finish_shape_change(&mut self) -> bool {
        let Some(result) = self.collect_shape_save(Some(Instant::now())) else { return false };
        if let Err(error) = &result {
            self.saves.news.push(SaveNews::Failed(error.clone()));
        }
        self.result(result);
        true
    }

    /// Waits for what is on its way, before Hex asks about what isn't saved.
    pub(crate) fn finish_saves(&mut self) -> Result<(), String> {
        if !self.saves.is_busy() && !self.editors.saves_pending()
            && self.saves.shape_save.is_none() && self.saves.shape_failure.is_none()
        {
            return Ok(());
        }
        let (any, errors) = self.collect_saves(None);
        if any {
            self.result(Ok(()));
            for error in &errors {
                self.push_console(error.clone(), true);
            }
        }
        self.report_editor_writes();
        let questioned = self.ask_for_editors();
        let shape_error = self.saves.shape_failure.take().map(|(_, error)| error);
        errors.into_iter().next().or(shape_error).map_or(questioned, Err)
    }

    /// Every frame: takes in what a busy disk has written by now. What there is to say, and whether it is still busy.
    pub(crate) fn saves_tick(&mut self) -> (Vec<SaveNews>, bool) {
        if self.saves.is_busy() || self.editors.saves_pending() || self.saves.shape_save.is_some() {
            let (any, errors) = self.collect_saves(Some(Instant::now()));
            if any {
                self.result(Ok(()));
                for error in errors {
                    self.push_console(error, true);
                }
            }
        }
        let reading_growth = self.refresh_growth_history();
        self.report_editor_writes();
        // What an editor heard of its file meanwhile.
        let _ = self.ask_for_editors();
        if self.saves.waits_for_preview && !self.is_preview() {
            self.saves.waits_for_preview = false;
            self.saves.news.push(SaveNews::Settled(vec![KEEP_OR_STOP.to_owned()]));
        }
        let busy = reading_growth || self.saves.is_busy() || self.editors.saves_pending() || self.saves.shape_save.is_some();
        (std::mem::take(&mut self.saves.news), busy)
    }
}

/// `target` with the ending of a scene or a prefab, as `like` has it.
fn with_ending(target: &Path, like: &Path) -> PathBuf {
    if Category::path(target) == Category::path(like) {
        return target.to_owned();
    }
    let name = target.file_name().unwrap_or_default().to_string_lossy();
    let stem = name.strip_suffix(".hor").unwrap_or(&name);
    let stem = stem.strip_suffix(".scene").or(stem.strip_suffix(".prefab")).unwrap_or(stem);
    let ending = if Category::path(like) == Some(Category::Prefabs) { "prefab.hor" } else { "scene.hor" };
    target.with_file_name(format!("{stem}.{ending}"))
}

#[cfg(test)]
impl EngineWorkspaceView {
    /// Moves the first thing of `scene`, which is shown from then on.
    pub(crate) fn move_first(&mut self, scene: &Path, at: &str) {
        self.load(scene.to_owned());
        let document = self.document.as_mut().expect("a scene");
        document.write_field(0, None, "position", at.to_owned()).expect("moved");
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::Duration;

    use super::super::document::field_value;
    use super::super::inspector::Property;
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
        format!("scene 3d\nentity A {{\n    position: ({x}, 0, 0),\n}}\n")
    }

    fn put(view: &mut EngineWorkspaceView, x: u32) {
        let document = view.document.as_mut().expect("a scene");
        document.write_field(0, None, "position", format!("({x}, 0, 0)")).expect("moved");
    }

    fn a_growth_conflict(name: &str) -> (Project, EngineWorkspaceView, PathBuf, PathBuf) {
        use crate::engine::document::Stroke;
        use crate::engine::growth_paint::{GrownStroke, empty};

        let project = Project::new(name);
        let scene = project.write("Wall.scene.hor", "scene 3d\nentity Wall { position: (1, 0, 0), Growth3D moss { painted: \"wall.growth#moss\" } }\n");
        let sidecar = project.0.join("wall.growth");
        fs::write(&sidecar, empty(0.125).bytes()).unwrap();
        let mut view = project.opened(&scene);
        put(&mut view, 2);
        let document = view.document.as_mut().unwrap();
        let epoch = document.growth.change("wall.growth", sidecar.clone(), empty(0.25), next_revision(), disk_stamp(&sidecar));
        let stroke = GrownStroke { path: "wall.growth".into(), kind: "moss".into(), patch: Default::default(), epoch };
        document.finish_stroke(document.source.clone(), Stroke::Grown(stroke.into()));
        fs::write(&sidecar, empty(0.375).bytes()).unwrap();
        view.growth_files_changed(std::slice::from_ref(&sidecar));
        (project, view, scene, sidecar)
    }

    fn growth_question(view: &mut EngineWorkspaceView) -> (PathBuf, GrowthConflict, bool) {
        view.saves_tick().0.into_iter().find_map(|news| match news {
            SaveNews::GrowthChanged(path, conflict, model, saving) => {
                assert_eq!(model, "Wall");
                Some((path, conflict, saving))
            }
            _ => None,
        }).expect("the growth conflict is offered")
    }

    #[test]
    fn a_dismissed_growth_conflict_asks_again_on_undo_and_save() {
        use crate::engine::growth_paint::empty;

        let (_project, mut view, scene, sidecar) = a_growth_conflict("growth-again");
        let before = fs::read_to_string(&scene).unwrap();
        assert!(!growth_question(&mut view).2);
        view.history(false);
        assert!(!growth_question(&mut view).2);
        assert!(!view.save_aside());
        let (path, conflict, saving) = growth_question(&mut view);
        assert!(saving);
        assert_eq!(path, scene);
        assert_eq!(fs::read_to_string(&scene).unwrap(), before, "the scene has not been written");
        assert_eq!(fs::read(&sidecar).unwrap(), empty(0.375).bytes());

        view.answer_growth_changed(&path, conflict, true, saving);
        view.finish_saves().unwrap();
        assert_eq!(fs::read(sidecar).unwrap(), empty(0.25).bytes());
        assert_eq!(fs::read_to_string(scene).unwrap(), view.document.as_ref().unwrap().source);
    }

    #[test]
    fn growth_reload_discards_only_the_brush_steps_and_preserves_unsaved_scene_edits() {
        use crate::engine::growth_paint::empty;

        let (_project, mut view, scene, sidecar) = a_growth_conflict("growth-reload");
        let before = fs::read_to_string(&scene).unwrap();
        let edited = view.document.as_ref().unwrap().source.clone();
        let (scene, conflict, saving) = growth_question(&mut view);
        view.answer_growth_changed(&scene, conflict, false, saving);
        let document = view.document.as_ref().unwrap();
        assert_eq!(document.source, edited);
        assert!(document.dirty());
        assert!(document.growth.get("wall.growth").is_none());
        view.history(false);
        assert_eq!(view.document.as_ref().unwrap().source, before);
        assert_eq!(fs::read(sidecar).unwrap(), empty(0.375).bytes());
        assert_eq!(fs::read_to_string(scene).unwrap(), before);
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
    fn a_landscape_look_with_no_changes_leaves_the_editor_alone() {
        use horizon::content::{ContentStore, DiskSource};
        use std::sync::Arc;

        let project = Project::new("landscape-unchanged");
        let path = project.write("Main.scene.hor", "scene 3d\nentity Land { Landscape3D land { edits: \"landscape/Main\" } }\n");
        let mut view = project.opened(&path);
        let store = ContentStore::new(Arc::new(DiskSource::with_root(&project.0)));
        let edits = Edits::open_shared(&store, "landscape/Main").unwrap();
        view.document.as_mut().unwrap().landscapes.insert("landscape/Main".to_owned(), edits);
        let state = view.texts_state();
        view.look_at_landscape_files();
        assert_eq!(view.collect_saves(None), (false, vec![]), "no invalidation or repaint is asked for");
        assert_eq!(view.texts_state(), state);
        assert_eq!(view.saves_tick(), (vec![], false));
    }

    #[test]
    fn discarding_landscapes_while_a_save_is_pending_drops_only_the_newer_paint() {
        use horizon::content::{ContentStore, DiskSource};
        use horizon::scene3d::streaming::edits::{Paint, Record, Stroke};
        use std::sync::{Arc, Barrier, mpsc};

        let project = Project::new("landscape-discard");
        let directory = "landscape/Main";
        let path = project.write("Main.scene.hor", "scene 3d\nentity Land { Landscape3D land { edits: \"landscape/Main\" } }\n");
        let mut view = project.opened(&path);
        let store = ContentStore::new(Arc::new(DiskSource::with_root(&project.0)));
        let edits = Edits::open_shared(&store, directory).unwrap();
        view.document.as_mut().unwrap().landscapes.insert(directory.to_owned(), edits.clone());
        let paint = |grass| Stroke(vec![Record::Paint { vertex: [4, 4], value: Paint { grass: Some(grass), ..Paint::default() } }]);
        let disk = view.saves.waiting.disk.hold();
        let ready = Barrier::new(2);
        std::thread::scope(|threads| {
            let (discarding, discard) = mpsc::channel();
            let (returned, done) = mpsc::channel();
            let ready = &ready;
            threads.spawn(move || {
                let _held = disk.lock().unwrap();
                ready.wait();
                discard.recv().unwrap();
                let _ = done.recv_timeout(Duration::from_millis(200));
            });
            ready.wait();
            edits.apply_from(&path, paint(50), None).unwrap();
            assert!(view.save_aside());
            assert!(view.saves.is_writing(&path));
            edits.apply_from(&path, paint(85), None).unwrap();
            discarding.send(()).unwrap();
            view.discard_all_landscapes();
            let _ = returned.send(());
        });
        view.finish_saves().unwrap();

        assert_eq!(edits.paint([4, 4]).grass, Some(50));
        assert!(edits.owner().is_none());
        assert!(!view.document.as_ref().unwrap().dirty());
        assert_eq!(Edits::open(&store, directory).unwrap().paint([4, 4]).grass, Some(50));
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
        let _ = view.finish_saves();
        assert!(matches!(view.saves_tick(), (news, false) if matches!(news.last(), Some(SaveNews::Saved(_)))));
        assert_eq!(on_disk(), scene(1), "the save that came last");
        let document = view.document.as_ref().expect("a scene");
        assert_eq!((document.saved(), &document.source), (scene(1).as_str(), &scene(4)));
        assert_eq!(view.unsaved_documents(), ["Main.scene.hor"]);
        assert!(view.save());
        assert_eq!(on_disk(), scene(4));
        assert!(view.unsaved_documents().is_empty());
    }

    /// Who has only painted or sculpted since would otherwise read that the last save was hours ago.
    #[test]
    fn the_time_of_a_save_is_that_of_the_newest_file_of_the_scene() {
        let project = Project::new("newest");
        let path = project.write("Main.scene.hor", &scene(1));
        let picture = project.write("Ground.png", "");
        let land = project.0.join("land");
        fs::create_dir(&land).expect("a folder");
        let hours_ago = |file: &Path, hours: u64| {
            let time = std::time::SystemTime::now() - Duration::from_secs(hours * 3600);
            fs::File::options().write(true).open(file).and_then(|file| file.set_modified(time)).expect("older");
            super::super::modified(file)
        };
        let (text, paint) = (hours_ago(&path, 3), hours_ago(&picture, 2));
        assert!(text.is_some() && text < paint);

        let mut view = project.opened(&path);
        view.files_seen.0 = None;
        view.follow_files();
        assert_eq!(view.last_written(&path), text);
        let document = view.document.as_mut().expect("a scene");
        document.masks.open("Ground.png", picture, GroundPaint::new([4, 4], Vec2::ONE), 1, false);
        document.lands.open("land", land.clone(), Default::default(), None, 1);
        assert_eq!(view.last_written(&path), text, "the scene names neither of them");
        let mut name = |named: &str| {
            view.document.as_mut().expect("a scene").source = format!("{}// {named}\n", scene(1));
            view.last_written(&path)
        };
        assert_eq!(name("\"Ground.png\""), paint);
        // The folder is new, as after a save that has left flat ground without a file.
        assert_eq!(name("\"Ground.png\" \"land\""), super::super::modified(&land));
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
        let post = project.write("Post.prefab.hor", "prefab 3d\nentity Post {\n    position: (0, 0, 0),\n}\n");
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
        for (field, value) in [("tags", "[one]"), ("layer", "two")] {
            view.change_prefab(&post, |_, prefab| prefab.write_field(0, None, field, value.into())).expect("changed");
        }
        let _ = view.finish_saves();
        disk.join().expect("no panic");
        let text = fs::read_to_string(&post).expect("the prefab");
        assert!(text.contains("one") && text.contains("two"), "{text}");
    }

    const LAMP: &str = "prefab 2d

entity Lamp {
    Light2D glow {
        range: 30,
    },
    Collider2D body {},
    entity Arm {
        position: (3, 4),
        Sprite2D hand {},
    },
}
";

    const LAMPS: &str = "scene 2d

entity One: prefabs.lamp {
    position: (5, 5),
    name: \"Left\",
    locked: true,
    rotation: 30deg,
    glow.range: 80,
    remove body,
    Hitbox2D body {
        damage: 2,
    },
    Sprite2D look {
        asset: \"a.png\",
    },
    entity Arm {
        position: (1, 0),
    },
    entity Ring {},
}

entity Two: prefabs.lamp {
    position: (9, 9),
    glow.range: 50,
}
";

    /// What is left of the first lamp when its changes are in the prefab.
    fn left_of(scene: &str) -> String {
        let (start, end) = (scene.find("    rotation").expect("a turn"), scene.find("}\n\nentity Two").expect("the other"));
        format!("{}{}", &scene[..start], &scene[end..])
    }

    fn lamps(name: &str) -> (Project, PathBuf, EngineWorkspaceView) {
        let project = Project::new(name);
        fs::create_dir_all(project.0.join("prefabs")).expect("a folder");
        let prefab = project.write("prefabs/lamp.prefab.hor", LAMP);
        let scene = project.write("Main.scene.hor", LAMPS);
        let view = project.opened(&scene);
        (project, prefab, view)
    }

    fn text(view: &EngineWorkspaceView) -> &str {
        &view.document.as_ref().expect("a scene").source
    }

    #[test]
    fn what_a_copy_changes_goes_into_its_prefab_and_undo_brings_both_back() {
        let (_project, path, mut view) = lamps("apply");
        let prefab = || fs::read_to_string(&path).expect("the prefab");
        view.apply_changes(0, None).expect("applied");
        assert_eq!(text(&view), left_of(LAMPS), "the place, the name and the lock stay, and so does the other copy");
        let applied = prefab();
        for there in ["range: 80", "rotation: 30deg", "Hitbox2D body", "damage: 2", "\"a.png\"", "position: (1, 0)", "Sprite2D hand", "entity Ring"] {
            assert_eq!(applied.matches(there).count(), 1, "{there} in {applied}");
        }
        for gone in ["range: 30", "Collider2D", "(3, 4)", "(5, 5)", "Left", "locked", "remove"] {
            assert!(!applied.contains(gone), "{gone} in {applied}");
        }
        assert_eq!(view.document.as_ref().expect("a scene").entities.iter().filter(|node| node.parent.is_none()).count(), 2);

        view.history(false);
        assert_eq!((text(&view), &*prefab()), (LAMPS, LAMP));
        view.history(true);
        assert_eq!((text(&view), prefab()), (&*left_of(LAMPS), applied));

        // Somebody goes on with the prefab. Their work stays, and the copy has its values again.
        let other = LAMP.replace("30", "31");
        fs::write(&path, &other).expect("written");
        view.history(false);
        assert_eq!((text(&view), prefab()), (LAMPS, other.clone()));
        view.history(true);
        assert_eq!((text(&view), prefab()), (LAMPS, other), "the values would be lost");
    }

    /// The copy's own things in the place of the prefab's are the prefab's from then on, and nothing says any more that
    /// they were removed.
    #[test]
    fn what_a_copy_has_instead_of_something_leaves_it_too() {
        let arm = "    entity Arm {\n        position: (1, 0),\n";
        for (name, own, gone) in [
            ("whole", format!("    remove Arm,\n{arm}"), true),
            ("inside", format!("{arm}        remove hand,\n        entity hand {{\n            position: (7, 7),\n        }},\n"), false),
        ] {
            let (_project, path, mut view) = lamps(&format!("apply-instead-{name}"));
            let source = LAMPS.replace(arm, &own);
            assert_ne!(source, LAMPS);
            view.document.as_mut().expect("a scene").change_text(source.clone()).expect("it can be read");
            view.apply_changes(0, None).expect("applied");
            assert_eq!(text(&view), left_of(&source));
            let applied = fs::read_to_string(&path).expect("the prefab");
            assert!(applied.contains("position: (1, 0)") && !applied.contains("Sprite2D hand"), "{applied}");
            assert_eq!(applied.contains("position: (7, 7)"), !gone, "{applied}");
        }
    }

    /// The picture has its file before only the prefab names it.
    #[test]
    fn what_was_painted_on_a_copy_is_saved_when_it_goes_into_the_prefab() {
        use horizon::components3d::GroundPaint;
        let project = Project::new("apply-painted");
        fs::create_dir_all(project.0.join("prefabs")).expect("a folder");
        let floor = "prefab 3d\n\nentity Floor {\n    position: (0, 0, 0),\n}\n";
        let prefab = project.write("prefabs/floor.prefab.hor", floor);
        let mask = "paint/Main_Yard.png";
        let source = format!("scene 3d\n\nentity Yard: prefabs.floor {{\n    position: (1, 0, 0),\n    Terrain3D ground {{\n        size: (4, 4),\n        mask: \"{mask}\",\n    }},\n}}\n");
        let scene = project.write("Main.scene.hor", &source);
        let mut view = project.opened(&scene);
        let file = project.0.join(mask);
        let metres = glam::Vec2::splat(4.0);
        let mut paint = GroundPaint::new([4, 4], metres);
        paint.put(horizon::components3d::PixelRect { x0: 1, y0: 1, x1: 2, y1: 2 }, &[[9, 200, 3, 1]]);
        let document = view.document.as_mut().expect("a scene");
        document.masks.open(mask, file.clone(), paint.clone(), super::super::document::next_revision(), true);
        assert!(document.dirty());

        // No folder can be made where a file is, so the picture has no place, and nothing else changes.
        fs::write(project.0.join("paint"), "in the way").expect("written");
        let why = view.apply_changes(0, None).expect_err("the picture would be lost");
        assert!(why.contains("Main_Yard.png"), "{why}");
        assert_eq!((text(&view), &*fs::read_to_string(&prefab).expect("the prefab")), (&*source, floor));
        assert!(view.document.as_ref().is_some_and(Document::dirty));

        fs::remove_file(project.0.join("paint")).expect("gone");
        view.apply_changes(0, None).expect("applied");
        assert!(!text(&view).contains(mask) && fs::read_to_string(&prefab).expect("the prefab").contains(mask));
        let there = GroundPaint::read(&fs::read(&file).expect("the picture"), metres).expect("a picture");
        assert_eq!(there.png(), paint.png());
    }

    /// What stood in the way of a save is gone with the preview, and so is what was said about it.
    #[test]
    fn a_save_that_waits_for_the_end_of_a_preview_is_taken_back_with_it() {
        let (_project, _path, mut view) = lamps("save-preview");
        (view.running, view.play_keep) = (true, false);
        assert!(!view.save());
        let says = |news: &[SaveNews]| news.iter().any(|news| matches!(news, SaveNews::Failed(why) if why == KEEP_OR_STOP));
        let goes = |news: &[SaveNews]| {
            news.iter().any(|news| matches!(news, SaveNews::Settled(said) if said.iter().any(|said| said == KEEP_OR_STOP)))
        };
        let news = view.saves_tick().0;
        assert!(says(&news) && !goes(&news));
        assert!(!goes(&view.saves_tick().0), "it still runs");
        view.running = false;
        assert!(goes(&view.saves_tick().0));
        assert!(!goes(&view.saves_tick().0), "once is enough");
    }

    /// Stopping such a preview takes its steps away, and with them the one that could bring the prefab back.
    #[test]
    fn nothing_is_applied_from_a_preview_that_isnt_kept() {
        let (_project, path, mut view) = lamps("apply-preview");
        (view.running, view.play_keep) = (true, false);
        assert!(view.apply_changes(0, None).is_err());
        assert_eq!((text(&view), &*fs::read_to_string(&path).expect("the prefab")), (LAMPS, LAMP));
    }

    #[test]
    fn a_copy_keeps_its_values_when_the_prefab_cannot_be_written() {
        let (project, path, mut view) = lamps("not-applied");
        let same = |view: &EngineWorkspaceView, prefab: &str| {
            assert_eq!((text(view), &*fs::read_to_string(&path).expect("the prefab")), (LAMPS, prefab));
            assert_eq!(view.document.as_ref().map(Document::dirty), Some(false));
        };
        view.move_first(&path, "(0, 1)");
        view.load(project.0.join("Main.scene.hor"));
        let why = view.apply_changes(0, None).expect_err("it has changes that aren't saved");
        assert!(why.contains("lamp.prefab.hor"), "{why}");
        same(&view, LAMP);

        // Another program is faster than the disk.
        let mut view = project.opened(&project.0.join("Main.scene.hor"));
        let newer = LAMP.replace("30", "31");
        assert!(view.write_prefab(&path, &newer, LAMP).is_err());
        same(&view, LAMP);

        // One that would hold a copy of itself.
        let inside = LAMPS.replace("entity Ring {}", "entity Ring: prefabs.lamp {}");
        let scene = project.write("Inside.scene.hor", &inside);
        view.load(scene);
        assert!(view.apply_changes(0, None).is_err());
        assert_eq!((text(&view), &*fs::read_to_string(&path).expect("the prefab")), (&*inside, LAMP));
    }

    #[test]
    fn a_copy_of_a_prefab_with_prefabs_in_it_changes_only_its_own() {
        let project = Project::new("apply-inner");
        fs::create_dir_all(project.0.join("prefabs")).expect("a folder");
        let inner = project.write("prefabs/lamp.prefab.hor", LAMP);
        let outer = "prefab 2d\n\nentity Post: prefabs.lamp {\n    glow.range: 40,\n    entity Second: prefabs.lamp {\n        position: (2, 2),\n    },\n}\n";
        let path = project.write("prefabs/post.prefab.hor", outer);
        let place = "scene 2d\n\nentity One: prefabs.post {\n    position: (5, 5),\n";
        let source = format!("{place}    glow.range: 80,\n    remove body,\n    Second.glow.range: 7,\n    entity Second {{\n        remove body,\n    }},\n}}\n");
        let scene = project.write("Main.scene.hor", &source);
        let mut view = project.opened(&scene);

        view.apply_changes(0, None).expect("applied");
        assert_eq!(text(&view), format!("{place}}}\n"));
        assert_eq!(fs::read_to_string(&inner).expect("the lamp"), LAMP, "the lamps elsewhere stay as they are");
        let applied = Document::load(&path).expect("the prefab can be read");
        let fields = |id: usize| applied.entities[id].fields.iter().map(|field| (&*field.name, field_value(&applied.entities[id].fields, &applied.source, &[&field.name]).expect("a value"))).collect::<Vec<_>>();
        assert_eq!(fields(0), [("glow.range", "80")], "{}", applied.source);
        assert_eq!(fields(1), [("position", "(2, 2)"), ("glow.range", "7")], "{}", applied.source);
        assert!([0, 1].iter().all(|id| applied.entities[*id].removed_names().eq(["body"])), "{}", applied.source);

        view.history(false);
        assert_eq!((text(&view), &*fs::read_to_string(&path).expect("the prefab")), (&*source, outer));
    }

    #[test]
    fn a_single_field_goes_into_the_prefab_too() {
        let (_project, path, mut view) = lamps("apply-field");
        let radius = Property::new(None, "glow.range", "80");
        view.apply_changes(0, Some(&radius)).expect("applied");
        assert_eq!(text(&view), LAMPS.replace("    glow.range: 80,\n", ""));
        assert_eq!(fs::read_to_string(&path).expect("the prefab"), LAMP.replace("30", "80"));
        view.history(false);
        assert_eq!((text(&view), &*fs::read_to_string(&path).expect("the prefab")), (LAMPS, LAMP));
    }
}
