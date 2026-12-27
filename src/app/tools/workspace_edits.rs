//! What a language server wants changed across files: a rename, a code action, or an edit that the server asks for by
//! itself. Also the questions of servers, which wait on a card until somebody answers.
//!
//! An edit is carried out whole or not at all. A file that isn't open gets a tab behind the one in front and keeps its
//! new text there until it is saved, so that nothing on the disk changes unseen. Files are made, renamed and deleted the
//! way the file tree does it: only inside of the open folders, never over another file, and into Hex's own trash.

use std::io;
use std::path::{Component, Path, PathBuf};

use horizon::ui::editor_services::apply_lsp_edits;
use horizon_tooling::lsp_features::WorkspaceStep;
use horizon_tooling::{EditRequest, PositionEncodingKind, Question, ResourceOperation, TextEdit, WorkspaceEdit, path_from_uri};

use super::sessions::IntelligenceRefusal;
use crate::app::HexApp;
use crate::app::shell::{NoticeAction, NoticeSeverity};
use crate::bridge::AppAction;
use crate::editor::{Editor, EditorTab, TabId};
use crate::tools::lifecycle::lies_in;
use crate::tools::lsp::Asker;
use crate::workspace::{ExplorerPanel, UndoEntry, Workspace, paths_same};
use crate::words::counted;

/// A step of an edit that was carried out, with what it takes to go back.
#[derive(Debug, Clone)]
enum Step {
    Text {
        tab: TabId,
        /// Of the text after the step. With any other one somebody has gone on writing.
        version: u64,
        /// The tab was opened for this.
        opened: bool,
    },
    OnDisk(UndoEntry),
}

/// What an edit of a server changed.
#[derive(Debug, Clone, Default)]
pub(in crate::app) struct Edited {
    steps: Vec<Step>,
    places: usize,
}

impl Edited {
    /// How many files have a new text.
    pub(in crate::app) fn files(&self) -> usize {
        self.steps.iter().filter(|step| matches!(step, Step::Text { .. })).count()
    }

    /// How many of them were opened for it.
    fn opened(&self) -> usize {
        self.steps.iter().filter(|step| matches!(step, Step::Text { opened: true, .. })).count()
    }

    /// How many files were made, renamed or deleted.
    fn on_disk(&self) -> usize {
        self.steps.len() - self.files()
    }

    /// `3 places in 2 files`.
    pub(in crate::app) fn extent(&self) -> String {
        format!("{} in {}", counted(self.places, "place"), counted(self.files(), "file"))
    }
}

/// A question of a server, on a card with the server's answers as buttons.
#[derive(Debug)]
pub(in crate::app) struct Asked {
    number: u64,
    text: String,
    token: u64,
    answers: Vec<String>,
    asker: Asker,
}

fn unusable(why: impl Into<String>) -> IntelligenceRefusal {
    IntelligenceRefusal::Unusable(why.into())
}

/// Nothing comes back from the trash of Windows by itself, so this is Hex's own.
fn delete_into_own_trash(files: &mut Workspace, path: &Path) -> io::Result<()> {
    let system = files.system_trash();
    files.set_system_trash(false);
    let done = files.delete_to_trash(path);
    files.set_system_trash(system);
    done.map(drop)
}

fn name_of(path: &Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |name| name.to_string_lossy().into_owned())
}

/// The tab with the text of `path`.
pub(in crate::app) fn tab_of<'a>(editor: &'a Editor, path: &Path) -> Option<&'a EditorTab> {
    let is_it = |tab: &&EditorTab| !tab.is_diff() && !tab.is_placeholder() && tab.path().is_some_and(|it| paths_same(it, path));
    editor.tabs().iter().find(is_it)
}

impl HexApp {
    // -- edits ------------------------------------------------------------------------

    /// Carries out `edit`, whose columns are counted in `encoding`. When a step can't be done, the ones before it are
    /// taken back.
    pub(in crate::app) fn tools_apply_workspace_edit(
        &mut self,
        edit: &WorkspaceEdit,
        encoding: PositionEncodingKind,
    ) -> Result<Edited, IntelligenceRefusal> {
        if edit.invalid {
            return Err(unusable("the server sent a malformed edit"));
        }
        self.tools_edit_is_current(edit)?;
        let texts = edit.edits.keys().map(|path| WorkspaceStep::Text(path.clone()));
        let steps = if edit.order.is_empty() { texts.collect() } else { edit.order.clone() };
        let mut edited = Edited::default();
        for step in &steps {
            let done = match step {
                WorkspaceStep::Text(path) => {
                    let edits = edit.edits.get(path).map_or(&[][..], Vec::as_slice);
                    edited.places += edits.len();
                    self.tools_edit_text(Path::new(path), edits, encoding)
                }
                WorkspaceStep::Resource { index, ignore } => match edit.operations.get(*index) {
                    Some(operation) => self.tools_change_on_disk(operation, *ignore),
                    None => Err(unusable("the server sent a malformed edit")),
                },
            };
            match done {
                Ok(step) => edited.steps.extend(step),
                Err(refusal) => {
                    self.tools_take_back(&edited.steps);
                    return Err(refusal);
                }
            }
        }
        self.tabs_dirty = true;
        self.mount_active_editor();
        self.tools_tell_of_edited(&edited.steps);
        Ok(edited)
    }

    /// Whether the server wrote `edit` for the texts as they are now.
    pub(in crate::app) fn tools_edit_is_current(&mut self, edit: &WorkspaceEdit) -> Result<(), IntelligenceRefusal> {
        // Also of what was typed in this frame.
        self.documents_follow_typing();
        for (path, revision) in &edit.versions {
            let known = self.tools.lsp.document_version_of(Path::new(path));
            if known.is_some_and(|known| known != *revision) {
                return Err(IntelligenceRefusal::Stale);
            }
        }
        let renamed = edit.operations.iter().filter_map(|operation| match operation {
            ResourceOperation::Rename { old_uri, .. } => path_from_uri(old_uri),
            _ => None,
        });
        for path in edit.edits.keys().cloned().chain(renamed) {
            let path = Path::new(&path);
            if self.tools.lsp.has_edits_to_send(path) {
                return Err(IntelligenceRefusal::Stale);
            }
            let is_unsaved = self.with_editor(|editor| tab_of(editor, path).is_some_and(EditorTab::is_dirty));
            if is_unsaved && self.tools.lsp.document_server_key(path).is_none() {
                let name = name_of(path);
                return Err(unusable(format!("{name} has changes that the server doesn't know, save it first")));
            }
        }
        self.mount_active_editor();
        Ok(())
    }

    /// Makes `edits` in one file, all or none of them, as one step of its Undo.
    fn tools_edit_text(
        &mut self,
        path: &Path,
        edits: &[TextEdit],
        encoding: PositionEncodingKind,
    ) -> Result<Option<Step>, IntelligenceRefusal> {
        if edits.is_empty() {
            return Ok(None);
        }
        self.with_editor(|editor| {
            let there = tab_of(editor, path).map(EditorTab::id);
            let opened = there.is_none();
            let tab = there
                .or_else(|| editor.open_background(path))
                .ok_or_else(|| unusable(format!("{} can't be opened as text", name_of(path))))?;
            let text = editor.tab_by_id_mut(tab).filter(|tab| !tab.is_diff() && !tab.is_placeholder());
            let version = text.and_then(|text| {
                let fits = apply_lsp_edits(text.document_mut(), edits, encoding);
                fits.then(|| text.document().version())
            });
            let Some(version) = version else {
                if opened && let Some((index, _)) = editor.tab_by_id(tab) {
                    editor.close_tab(index);
                }
                return Err(unusable(format!("it doesn't fit the text of {}", name_of(path))));
            };
            Ok(Some(Step::Text { tab, version, opened }))
        })
    }

    /// Makes, renames or deletes a file. `ignore` is the server's word that it's fine when there is nothing to do.
    fn tools_change_on_disk(
        &mut self,
        operation: &ResourceOperation,
        ignore: bool,
    ) -> Result<Option<Step>, IntelligenceRefusal> {
        let folders = self.workspace_folders();
        let place = |uri: &str| {
            let path = path_from_uri(uri).map(PathBuf::from);
            let is_plain = |path: &PathBuf| !path.components().any(|part| part == Component::ParentDir);
            path.filter(is_plain)
                .filter(|path| folders.iter().any(|open| lies_in(path, open)))
                .ok_or_else(|| unusable(format!("{uri} isn't in an open folder")))
        };
        let is_there = |path: &Path| path.symlink_metadata().is_ok();
        let taken = |path: &Path| unusable(format!("there is already a {}", name_of(path)));
        match operation {
            ResourceOperation::Create { uri, .. } => {
                let path = place(uri)?;
                if is_there(&path) {
                    return if ignore { Ok(None) } else { Err(taken(&path)) };
                }
                self.tools_on_disk(|files| files.create_file(&path).map(drop))
            }
            ResourceOperation::Rename { old_uri, new_uri, .. } => {
                let (from, to) = (place(old_uri)?, place(new_uri)?);
                if is_there(&to) && !paths_same(&from, &to) {
                    return if ignore { Ok(None) } else { Err(taken(&to)) };
                }
                self.tools_on_disk(|files| files.move_to(&from, &to).map(drop))
            }
            ResourceOperation::Delete { uri, recursive } => {
                let path = place(uri)?;
                if !is_there(&path) {
                    return if ignore { Ok(None) } else { Err(unusable(format!("there is no {}", name_of(&path)))) };
                }
                if path.is_dir() && !recursive && path.read_dir().is_ok_and(|mut inside| inside.next().is_some()) {
                    return Err(unusable(format!("the folder {} isn't empty", name_of(&path))));
                }
                let is_unsaved = |tab: &&EditorTab| tab.is_dirty() && tab.path().is_some_and(|it| lies_in(it, &path));
                let unsaved = self.with_editor(|editor| editor.tabs().iter().find(is_unsaved).map(|tab| tab.name().to_owned()));
                if let Some(name) = unsaved {
                    return Err(unusable(format!("it deletes {name}, which has changes that aren't saved")));
                }
                self.tools_on_disk(|files| delete_into_own_trash(files, &path))
            }
        }
    }

    /// A change that the file tree makes, with all that follows from it for tabs, servers and breakpoints.
    fn tools_on_disk(
        &mut self,
        change: impl FnOnce(&mut Workspace) -> io::Result<()>,
    ) -> Result<Option<Step>, IntelligenceRefusal> {
        let tree = self.explorer_panel;
        let done = self.with_sidebar_ui(|ui| {
            let tree = ui.get_mut::<ExplorerPanel>(tree?)?;
            let done = change(tree.workspace_mut()).map(|()| tree.workspace().undo_stack().last().cloned());
            Some((done, tree.take_events()))
        });
        let Some((done, events)) = done.flatten() else {
            return Err(unusable("no folder is open"));
        };
        self.tools_state.intelligence.is_changing_files = true;
        self.workspace_handle_events(events);
        self.tools_state.intelligence.is_changing_files = false;
        done.map(|entry| entry.map(Step::OnDisk)).map_err(|error| unusable(error.to_string()))
    }

    /// Gives a file or folder another name or place, without asking the servers what else that changes.
    pub(in crate::app) fn tools_move_on_disk(&mut self, from: &Path, to: &Path) -> Result<(), IntelligenceRefusal> {
        self.tools_on_disk(|files| files.move_to(from, to).map(drop)).map(drop)
    }

    /// Puts a file into Hex's own trash, from where Undo of the file tree brings it back.
    pub(in crate::app) fn tools_delete_on_disk(&mut self, path: &Path) -> Result<(), IntelligenceRefusal> {
        self.tools_on_disk(|files| delete_into_own_trash(files, path)).map(drop)
    }

    /// Goes back over `steps`, the last one first. A text that somebody went on writing stays as it is.
    fn tools_take_back(&mut self, steps: &[Step]) {
        let mut closed = Vec::new();
        for step in steps.iter().rev() {
            match step {
                Step::Text { tab, version, opened } => self.with_editor(|editor| {
                    let front = editor.active_tab().map(EditorTab::id);
                    let Some(text) = editor.tab_by_id_mut(*tab).filter(|text| text.document().version() == *version) else {
                        return;
                    };
                    text.document_mut().undo();
                    let path = text.path().map(Path::to_path_buf);
                    if *opened
                        && !text.is_dirty()
                        && front != Some(*tab)
                        && let Some((index, _)) = editor.tab_by_id(*tab)
                    {
                        editor.close_tab(index);
                        closed.extend(path);
                    }
                }),
                Step::OnDisk(entry) => {
                    let _ = self.tools_on_disk(|files| {
                        if files.undo_stack().last() == Some(entry) {
                            files.undo_last_action()?;
                        }
                        Ok(())
                    });
                }
            }
        }
        for path in closed {
            self.tools_on_document_closed(&path);
        }
        self.tabs_dirty = true;
        self.mount_active_editor();
        self.tools_tell_of_edited(steps);
    }

    /// Tells the language servers of the new texts. An editor in the window tells of its own by itself.
    fn tools_tell_of_edited(&mut self, steps: &[Step]) {
        for step in steps {
            let Step::Text { tab, .. } = step else { continue };
            if self.documents_is_mounted(*tab) {
                continue;
            }
            let text = self.editor.tab_by_id(*tab).and_then(|(_, tab)| {
                Some((tab.path()?.to_path_buf(), tab.document().lines().to_vec()))
            });
            let Some((path, lines)) = text else { continue };
            if self.tools.lsp.document_server_key(&path).is_some() {
                self.tools_on_document_edited(&path, lines);
            } else {
                self.tools_on_document_opened(&path);
            }
        }
    }

    /// Says what was `done`. What nobody sees from where they are comes on a card that takes it back.
    pub(in crate::app) fn tools_say_edited(&mut self, done: String, edited: Edited) {
        let (opened, on_disk) = (edited.opened(), edited.on_disk());
        if opened + on_disk == 0 {
            self.set_status(done, false);
            return;
        }
        let mut text = format!("{done}.");
        if on_disk > 0 {
            let were = if on_disk == 1 { "was" } else { "were" };
            text += &format!(" {} {were} created, renamed or deleted.", counted(on_disk, "file"));
        }
        let mut buttons = vec![NoticeAction::new("Undo", AppAction::UndoWorkspaceEdit)];
        if opened > 0 {
            text += if opened == 1 { " 1 file was opened for it and isn't saved yet." } else { "" };
            if opened > 1 {
                text += &format!(" {opened} files were opened for it and aren't saved yet.");
            }
            buttons.push(NoticeAction::new("Save All", AppAction::SaveAll));
        }
        self.tools_state.intelligence.last_edit = Some(edited);
        self.shell_notify(NoticeSeverity::Info, text, buttons);
    }

    /// Takes the last edit across files back as a whole, or says why it can't be.
    pub(in crate::app) fn tools_undo_workspace_edit(&mut self) {
        let Some(edited) = self.tools_state.intelligence.last_edit.take() else {
            self.set_status("There is no change across files to undo.", false);
            return;
        };
        let written = self.with_editor(|editor| {
            edited.steps.iter().any(|step| match step {
                Step::Text { tab, version, .. } => {
                    editor.tab_by_id(*tab).is_none_or(|(_, tab)| tab.document().version() != *version)
                }
                Step::OnDisk(_) => false,
            })
        });
        let entries: Vec<&UndoEntry> = edited
            .steps
            .iter()
            .filter_map(|step| if let Step::OnDisk(entry) = step { Some(entry) } else { None })
            .collect();
        let tree = self.explorer_panel;
        let is_last = self.with_sidebar_ui(|ui| {
            let done = ui.get::<ExplorerPanel>(tree?)?.workspace().undo_stack();
            let from = done.len().checked_sub(entries.len())?;
            Some(done[from..].iter().eq(entries.iter().copied()))
        });
        self.mount_active_editor();
        if written || !(entries.is_empty() || is_last.flatten() == Some(true)) {
            let why = "Some of these files were changed or closed since. Undo in each of them takes its part back.";
            self.set_status(why, true);
            return;
        }
        self.tools_take_back(&edited.steps);
        self.set_status(format!("Undone, {}", edited.extent()), false);
    }

    /// Makes the edit that a server asked for and tells it how that went.
    pub(super) fn tools_make_asked_edit(&mut self, asked: &EditRequest, server: &str, asker: &Asker) {
        if let Some(made) = self.agent_takes_asked_edit(asked, asker.position_encoding()) {
            asker.answer_edit(asked.token, made.is_ok(), made.err().as_deref());
            return;
        }
        match self.tools_apply_workspace_edit(&asked.edit, asker.position_encoding()) {
            Ok(edited) => {
                asker.answer_edit(asked.token, true, None);
                if !edited.steps.is_empty() {
                    let who = asked.label.as_deref().filter(|label| !label.is_empty()).unwrap_or(server);
                    self.tools_say_edited(format!("{who} changed {}", edited.extent()), edited);
                }
            }
            Err(refusal) => {
                asker.answer_edit(asked.token, false, Some(&refusal.to_string()));
                let what = asked.label.as_deref().filter(|label| !label.is_empty()).unwrap_or("Edit");
                self.set_status(format!("{what} from {server}: {refusal}"), true);
            }
        }
    }

    // -- questions --------------------------------------------------------------------

    /// Puts a question of a server on a card that stays until it is answered or closed.
    pub(super) fn tools_ask(&mut self, question: Question, server: &str, asker: Asker) {
        let severity = if question.warning { NoticeSeverity::Warning } else { NoticeSeverity::Info };
        let text = format!("{server}: {}", question.message);
        if question.actions.is_empty() {
            asker.answer_question(question.token, None);
            self.shell_notify(severity, text, Vec::new());
            return;
        }
        let state = &mut self.tools_state.intelligence;
        state.asked_so_far += 1;
        let number = state.asked_so_far;
        let answer = |answer| AppAction::AnswerServer { question: number, answer };
        let buttons = question.actions.iter().enumerate().map(|(index, title)| NoticeAction::new(title, answer(Some(index))));
        let buttons = buttons.collect();
        let (token, answers) = (question.token, question.actions);
        state.asked.push(Asked { number, text: text.clone(), token, answers, asker });
        self.shell_ask(severity, text, buttons, Some(answer(None)));
    }

    /// Gives the server the answer of that number, `None` when its card was closed without one.
    pub(in crate::app) fn tools_answer(&mut self, question: u64, answer: Option<usize>) {
        let asked = &mut self.tools_state.intelligence.asked;
        let Some(index) = asked.iter().position(|it| it.number == question) else {
            return;
        };
        let asked = asked.remove(index);
        let answer = answer.and_then(|index| asked.answers.get(index));
        asked.asker.answer_question(asked.token, answer.map(String::as_str));
    }

    /// Takes the questions of servers that have ended off the window.
    pub(super) fn tools_forget_ended_askers(&mut self) {
        let asked = &mut self.tools_state.intelligence.asked;
        if asked.iter().all(|it| it.asker.is_there()) {
            return;
        }
        let (stay, gone): (Vec<_>, Vec<_>) = std::mem::take(asked).into_iter().partition(|it| it.asker.is_there());
        *asked = stay;
        let gone: Vec<String> = gone.into_iter().map(|it| it.text).collect();
        self.shell_take_back(&gone);
    }
}
