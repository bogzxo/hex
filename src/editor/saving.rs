//! Saves that don't hold up the window.
//!
//! A save is written through to the disk before it counts, and a disk that a build keeps busy can take seconds for
//! that. So the bytes go to a thread, together with the text they were made from. The window waits for them only as
//! long as nobody notices, which is enough on an idle disk. After that it goes on, the tab still counts as changed,
//! and [`Editor::take_written`] says when the file is there. What was typed meanwhile stays unsaved.
//!
//! The thread is in [`super::disk`].

use std::path::PathBuf;
use std::time::Instant;

use super::disk::{Disk, NOT_NOTICED, OnTheirWay};
use super::file_io::{EditorError, FileStamp, TextEncoding, paths_equal};
use super::{Editor, ExternalChangeState, LineEnding, TabId};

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

/// The saves of an [`Editor`] that are on their way.
#[derive(Default)]
pub(super) struct Saves {
    waiting: OnTheirWay<Saving>,
    written: Vec<Written>,
}

impl Saves {
    /// The last text of `tab` that is on its way.
    pub fn of(&self, tab: TabId) -> Option<&Saving> {
        self.waiting.iter().rev().find(|saving| saving.tab == tab)
    }
}

impl Editor {
    /// The thread that writes the files, for what else is saved beside the tabs.
    pub(crate) fn disk(&self) -> Disk {
        self.saves.waiting.disk.clone()
    }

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
        while let Some((saving, answer)) = self.saves.waiting.next(until) {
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
        let target = saving.target.clone();
        self.saves.waiting.hand_over(saving, target, bytes, None)?;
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
        self.saves.waiting.disk.hold()
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;
    use std::sync::mpsc::channel;
    use std::time::Duration;

    use horizon::ui::editor::CodeEditor;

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
    fn a_tab_whose_editor_is_in_a_pane_is_not_written_by_any_save() {
        let folder = Folder::new("pane");
        let (mut editor, file) = opened(&folder);
        write(&mut editor, "two\n");
        let id = editor.active_tab().expect("a tab").id();
        let mut pane = CodeEditor::new("");
        assert!(editor.swap_tab_widget(id, &mut pane));
        let other = folder.0.join("b.txt");
        let saves: [(&str, Result<SaveOutcome, EditorError>); 7] = [
            ("save", editor.save_active()),
            ("save aside", editor.save_active_aside(true)),
            ("autosave", editor.save_tab_quietly(0, false)),
            ("save by its place", editor.save_tab(0)),
            ("keep mine", editor.save_tab_force(0)),
            ("save as", editor.save_active_as(&other)),
            ("save all", editor.save_all().pop().expect("it is asked for").1),
        ];
        for (name, saved) in saves {
            assert!(matches!(saved, Err(EditorError::TextIsOut(_))), "{name}: {saved:?}");
        }
        editor.finish_saves();
        assert_eq!(on_disk(&file), "one\n");
        assert!(!other.exists());

        assert!(editor.swap_tab_widget(id, &mut pane));
        editor.save_active().expect("saved");
        assert_eq!(on_disk(&file), "two\n");
    }

    /// What an `.editorconfig` says goes before the settings, and what it doesn't say is as they want it.
    #[test]
    fn an_editorconfig_decides_what_a_save_tidies() {
        let folder = Folder::new("tidied");
        let (mut editor, file) = opened(&folder);
        editor.set_save_transforms(super::super::SaveTransforms { trim_whitespace: true, final_newline: false });
        editor.set_uses_editorconfig(true);
        let says = folder.0.join(".editorconfig");
        let of_file = [
            ("", "a\nb"),
            ("[*.md]\ntrim_trailing_whitespace = false\n", "a\nb"),
            ("[*.txt]\ntrim_trailing_whitespace = false\n", "a \nb"),
            ("[*]\ninsert_final_newline = true\n", "a\nb\n"),
            ("[*]\ntrim_trailing_whitespace = false\ninsert_final_newline = true\n", "a \nb\n"),
            ("[*]\ntrim_trailing_whitespace = unset\n", "a\nb"),
        ];
        for (text, saved) in of_file {
            fs::write(&says, format!("root = true\n{text}")).expect("written");
            write(&mut editor, "a \nb");
            editor.save_active().expect("saved");
            assert_eq!(on_disk(&file), saved, "{text}");
        }
        // A save under another name asks for that name.
        fs::write(&says, "root = true\n[*.md]\ntrim_trailing_whitespace = false\n").expect("written");
        write(&mut editor, "a \nb");
        let other = folder.0.join("b.md");
        editor.save_active_as(&other).expect("saved");
        assert_eq!(on_disk(&other), "a \nb");
        // And none of them has a say when the settings leave them out.
        editor.set_uses_editorconfig(false);
        write(&mut editor, "c \nd");
        editor.save_active().expect("saved");
        assert_eq!(on_disk(&other), "c\nd");
    }

    #[test]
    fn a_file_with_a_text_is_only_emptied_by_somebody() {
        let folder = Folder::new("emptied");
        let (mut editor, file) = opened(&folder);
        editor.active_tab_mut().expect("a tab").widget = CodeEditor::new("");
        for saved in [editor.save_active(), editor.save_active_aside(true), editor.save_tab_quietly(0, false)] {
            assert!(matches!(saved, Err(EditorError::NobodyEmptied(_))), "{saved:?}");
        }
        editor.finish_saves();
        assert_eq!(on_disk(&file), "one\n");

        // Everything deleted by hand is what the file gets.
        let (mut editor, file) = opened(&folder);
        write(&mut editor, "");
        editor.save_active().expect("saved");
        assert_eq!(on_disk(&file), "");
        // Written again, saved and taken back to nothing.
        write(&mut editor, "three\n");
        editor.save_active().expect("saved");
        editor.active_tab_mut().expect("a tab").widget.document_mut().undo();
        editor.save_active().expect("saved");
        assert_eq!(on_disk(&file), "");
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
