//! Saves that don't hold up the window.
//!
//! A save is written through to the disk before it counts, and a disk that a build keeps busy can take seconds for
//! that. So the bytes go to a thread, together with the text they were made from. The window waits for them only as
//! long as nobody notices, which is enough on an idle disk. After that it goes on, the tab still counts as changed,
//! and [`Editor::take_written`] says when the file is there. What was typed meanwhile stays unsaved.
//!
//! One thread writes everything in the order it was handed over, so the last save of a file is the one that stays.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use super::file_io::{EditorError, FileStamp, TextEncoding, paths_equal, write_atomic};
use super::{Editor, ExternalChangeState, LineEnding, TabId};

/// How long the window waits for a save before it goes on without it.
const NOT_NOTICED: Duration = Duration::from_millis(50);

/// A text on its way to its file.
pub(super) struct Saving {
    pub tab: TabId,
    pub target: PathBuf,
    pub text: String,
    pub on_disk: String,
    pub encoding: TextEncoding,
    pub line_ending: LineEnding,
    pub quiet: bool,
}

/// A save that has ended, see [`Editor::take_written`].
#[derive(Debug)]
pub struct Written {
    pub tab: TabId,
    pub path: PathBuf,
    /// The person did not ask for it, so nothing is said when it went well.
    pub quiet: bool,
    pub result: Result<(), EditorError>,
}

struct Job {
    target: PathBuf,
    bytes: Vec<u8>,
}

type Answer = Result<Option<FileStamp>, EditorError>;

struct Writer {
    jobs: Option<Sender<Job>>,
    answers: Receiver<Answer>,
    thread: Option<JoinHandle<()>>,
}

impl Writer {
    fn start(#[cfg(test)] hold: std::sync::Arc<std::sync::Mutex<()>>) -> std::io::Result<Self> {
        let (jobs, todo) = channel::<Job>();
        let (tell, answers) = channel();
        let thread = std::thread::Builder::new().name("hex-save".to_owned()).spawn(move || {
            for Job { target, bytes } in todo {
                #[cfg(test)]
                let _held = hold.lock();
                let answer = write_atomic(&target, &bytes).map(|()| FileStamp::from_path(&target));
                // Nobody listens any more when Hex closes. The file still has to be written.
                let _ = tell.send(answer);
            }
        })?;
        Ok(Self { jobs: Some(jobs), answers, thread: Some(thread) })
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.jobs = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The saves of an [`Editor`] that are on their way.
#[derive(Default)]
pub(super) struct Saves {
    writer: Option<Writer>,
    /// In the order the writer has them.
    waiting: VecDeque<Saving>,
    written: Vec<Written>,
    /// Held by a test that wants a disk that doesn't answer.
    #[cfg(test)]
    hold: std::sync::Arc<std::sync::Mutex<()>>,
}

impl Saves {
    /// The last text of `tab` that is on its way.
    pub fn of(&self, tab: TabId) -> Option<&Saving> {
        self.waiting.iter().rev().find(|saving| saving.tab == tab)
    }

    fn hand_over(&mut self, saving: Saving, bytes: Vec<u8>) -> Result<(), EditorError> {
        let failed = |target: &Path, source| EditorError::Io { path: target.to_path_buf(), source };
        if self.writer.is_none() {
            #[cfg(test)]
            let started = Writer::start(self.hold.clone());
            #[cfg(not(test))]
            let started = Writer::start();
            self.writer = Some(started.map_err(|source| failed(&saving.target, source))?);
        }
        let job = Job { target: saving.target.clone(), bytes };
        let jobs = self.writer.as_ref().and_then(|writer| writer.jobs.as_ref());
        if jobs.is_none_or(|jobs| jobs.send(job).is_err()) {
            self.writer = None;
            return Err(failed(&saving.target, std::io::ErrorKind::BrokenPipe.into()));
        }
        self.waiting.push_back(saving);
        Ok(())
    }

    /// The next save that has ended. `None` waits for as long as it takes.
    fn next(&mut self, until: Option<Instant>) -> Option<(Saving, Answer)> {
        self.waiting.front()?;
        let answers = &self.writer.as_ref()?.answers;
        let answer = match until {
            None => answers.recv().map_err(|_| RecvTimeoutError::Disconnected),
            Some(until) => answers.recv_timeout(until.saturating_duration_since(Instant::now())),
        };
        let gone = matches!(answer, Err(RecvTimeoutError::Disconnected));
        let answer = match answer {
            Ok(answer) => answer,
            Err(RecvTimeoutError::Timeout) => return None,
            Err(RecvTimeoutError::Disconnected) => {
                let path = self.waiting.front()?.target.clone();
                Err(EditorError::Io { path, source: std::io::ErrorKind::BrokenPipe.into() })
            }
        };
        let saving = self.waiting.pop_front()?;
        // The rest gets the same answer, and the next save a writer of its own.
        if gone && self.waiting.is_empty() {
            self.writer = None;
        }
        Some((saving, answer))
    }
}

impl Editor {
    /// Whether a save is still on its way to the disk.
    pub fn is_writing(&self) -> bool {
        !self.saves.waiting.is_empty()
    }

    /// Whether the text of `tab` is on its way to the disk.
    pub fn is_writing_tab(&self, tab: TabId) -> bool {
        self.saves.of(tab).is_some()
    }

    /// The saves that ended since the last call, except those whose caller was told right away.
    pub fn take_written(&mut self) -> Vec<Written> {
        self.collect_saves(Some(Instant::now()));
        std::mem::take(&mut self.saves.written)
    }

    /// Waits until everything that was saved is on the disk. For what needs the files themselves, as a build does, and
    /// for the end of Hex.
    pub fn finish_saves(&mut self) {
        self.collect_saves(None);
    }

    /// Takes in the saves that have ended, and waits for the others until `until`, without it for all of them.
    fn collect_saves(&mut self, until: Option<Instant>) {
        while let Some((saving, answer)) = self.saves.next(until) {
            let result = answer.map(|stamp| self.settle(&saving, stamp));
            let Saving { tab, target, quiet, .. } = saving;
            self.saves.written.push(Written { tab, path: target, quiet, result });
        }
    }

    /// The file of a tab says what `saving` has. The tab may have gone on since, or be gone.
    fn settle(&mut self, saving: &Saving, stamp: Option<FileStamp>) {
        let Some((index, _)) = self.tab_by_id(saving.tab) else {
            return;
        };
        let tab = &mut self.tabs[index];
        if !tab.path.as_deref().is_some_and(|path| paths_equal(path, &saving.target)) {
            return;
        }
        tab.set_texts(&saving.text, &saving.on_disk);
        tab.saved_encoding = saving.encoding;
        tab.saved_line_ending = saving.line_ending;
        tab.disk_stamp = stamp;
        tab.external_change = ExternalChangeState::Clean;
    }

    /// Hands a save to the writer. `true` when it is on the disk already, `false` when the window goes on without it.
    pub(super) fn write_aside(&mut self, saving: Saving, bytes: Vec<u8>) -> Result<bool, EditorError> {
        let tab = saving.tab;
        self.saves.hand_over(saving, bytes)?;
        self.collect_saves(Some(Instant::now() + NOT_NOTICED));
        if self.is_writing() {
            return Ok(false);
        }
        // It was the last one handed over, so it is the last one that ended.
        match self.saves.written.pop() {
            Some(written) if written.tab == tab => written.result.map(|()| true),
            other => {
                self.saves.written.extend(other);
                Ok(false)
            }
        }
    }

    /// While the lock is held no save reaches the disk.
    #[cfg(test)]
    pub(crate) fn hold_saves(&self) -> std::sync::Arc<std::sync::Mutex<()>> {
        self.saves.hold.clone()
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::editor::SaveOutcome;

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let folder = std::env::temp_dir().join(format!("hex-saving-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&folder);
            fs::create_dir_all(&folder).expect("a temporary folder");
            Self(folder)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn opened(folder: &Folder) -> (Editor, PathBuf) {
        let file = folder.0.join("a.txt");
        fs::write(&file, "one\n").expect("a file");
        let mut editor = Editor::default();
        editor.open(&file).expect("opened");
        (editor, file)
    }

    fn write(editor: &mut Editor, text: &str) {
        editor.active_tab_mut().expect("a tab").widget.document_mut().replace(text);
    }

    fn on_disk(file: &Path) -> String {
        fs::read_to_string(file).expect("the file")
    }

    #[test]
    fn a_save_on_a_disk_that_waits_keeps_the_text_of_its_moment() {
        let folder = Folder::new("moment");
        let (mut editor, file) = opened(&folder);
        let hold = editor.hold_saves();
        let held = hold.lock().expect("the disk");
        write(&mut editor, "two\n");
        let started = Instant::now();
        assert_eq!(editor.save_active_aside(true).expect("handed over"), SaveOutcome::Writing(file.clone()));
        assert!(started.elapsed() < Duration::from_secs(2), "the window waited");
        write(&mut editor, "two and more\n");
        assert_eq!(on_disk(&file), "one\n");
        assert!(editor.take_written().is_empty());
        // The file may be the new one before the answer is here, which is no change from outside.
        assert_eq!(editor.check_tab_external_change(0), None);

        drop(held);
        editor.finish_saves();
        assert_eq!(on_disk(&file), "two\n");
        let written = editor.take_written();
        assert_eq!(written.len(), 1);
        assert!(written[0].result.is_ok());
        let tab = editor.active_tab().expect("a tab");
        assert_eq!(tab.saved_text(), "two\n");
        assert!(tab.is_dirty(), "what came later isn't saved");
        assert_eq!(editor.check_tab_external_change(0), None);
    }

    #[test]
    fn the_last_save_is_the_one_that_stays() {
        let folder = Folder::new("last");
        let (mut editor, file) = opened(&folder);
        let hold = editor.hold_saves();
        let held = hold.lock().expect("the disk");
        write(&mut editor, "two\n");
        editor.save_active_aside(true).expect("handed over");
        editor.save_active_aside(true).expect("nothing new");
        // Back to what the file says now, but no longer will when the first save is through.
        write(&mut editor, "one\n");
        assert_eq!(editor.save_active_aside(true).expect("handed over"), SaveOutcome::Writing(file.clone()));
        drop(held);
        editor.finish_saves();
        assert_eq!(on_disk(&file), "one\n");
        assert!(!editor.active_tab().expect("a tab").is_dirty());
        assert_eq!(editor.take_written().len(), 2, "the same text isn't written twice");
    }

    #[test]
    fn a_save_that_has_to_be_on_the_disk_comes_after_the_one_on_its_way() {
        let folder = Folder::new("order");
        let (mut editor, file) = opened(&folder);
        let hold = editor.hold_saves();
        let (busy, is_busy) = channel();
        let disk = std::thread::spawn(move || {
            let _held = hold.lock().expect("the disk");
            busy.send(()).expect("somebody waits");
            std::thread::sleep(Duration::from_millis(300));
        });
        is_busy.recv().expect("busy");
        write(&mut editor, "two\n");
        editor.save_active_aside(true).expect("handed over");
        write(&mut editor, "three\n");
        assert_eq!(editor.save_active().expect("saved"), SaveOutcome::Saved(file.clone()));
        disk.join().expect("no panic");
        assert_eq!(on_disk(&file), "three\n");
    }

    #[test]
    fn a_save_on_its_way_is_written_when_the_editor_goes() {
        let folder = Folder::new("gone");
        let (mut editor, file) = opened(&folder);
        let hold = editor.hold_saves();
        let held = hold.lock().expect("the disk");
        write(&mut editor, "two\n");
        editor.save_active_aside(true).expect("handed over");
        drop(held);
        drop(editor);
        assert_eq!(on_disk(&file), "two\n");
    }

    #[test]
    fn a_save_that_fails_later_is_said_and_leaves_the_text_unsaved() {
        let folder = Folder::new("fails");
        let (mut editor, file) = opened(&folder);
        let hold = editor.hold_saves();
        let held = hold.lock().expect("the disk");
        write(&mut editor, "two\n");
        editor.save_active_aside(true).expect("handed over");
        // A folder where the file should be can't be written over.
        fs::remove_file(&file).expect("out of the way");
        fs::create_dir(&file).expect("in the way");
        drop(held);
        editor.finish_saves();
        let written = editor.take_written();
        assert!(written[0].result.is_err());
        assert!(editor.active_tab().expect("a tab").is_dirty());
    }
}
