//! Changes that the tools make to files. Each is made as a whole or not at all.
//!
//! A file with a tab is changed in its tab, as one step of its Undo, and saved if it was saved before. Text that the person
//! hasn't saved stays unsaved. A file without a tab is written to the disk. Either way the chat's turn can take it back.

use std::path::{Path, PathBuf};

use horizon::ui::editor_services::apply_lsp_edits;
use horizon_agent::{Changed, Folders, NewText};
use horizon_text::TextDocument;
use horizon_tooling::{EditRequest, FileChange as OnDisk, LspPosition, LspRange, PositionEncodingKind, TextEdit, WorkspaceEdit};

use super::desk::read_disk;
use super::host::Caller;
use crate::agentic::changed::line_in;
use crate::agentic::model::FileChange;
use crate::agentic::rows;
use crate::app::HexApp;
use crate::app::engine_mode::is_entity_document;
use crate::app::tools::tab_of;
use crate::editor::{EditorError, LoadedFile, Prepared, SaveOutcome, TabId, encode_text, read_document_file, with_line_endings};
use crate::words::joined;

/// Where a new text goes.
enum Place {
    Tab { id: TabId, unsaved: bool },
    /// A scene or prefab with unsaved changes in the Engine workspace, which stays unsaved.
    Scene,
    Disk(Box<LoadedFile>),
    New,
}

impl Place {
    /// Whether the person still has to save the file.
    fn is_unsaved(&self) -> bool {
        matches!(self, Self::Tab { unsaved: true, .. } | Self::Scene)
    }
}

struct Planned {
    path: PathBuf,
    place: Place,
    before: String,
    after: String,
}

/// The bytes of a file with a new text, in the encoding and with the line ends that it has.
fn bytes_with(file: &LoadedFile, text: &str) -> Result<Vec<u8>, EditorError> {
    encode_text(&with_line_endings(text, Some(&file.disk_text), file.line_ending, file.line_ending), file.encoding)
}

/// Writes the new texts beside their files. This is for the thread of a tool: a busy disk takes seconds until it has them, and the
/// window, which only gives them their names then, doesn't stand still for so long. What isn't written here, the window writes.
pub(super) fn written_beside(texts: &[NewText]) -> Vec<Prepared> {
    let files = texts.iter().filter_map(|new| {
        let bytes = match &new.before {
            None => new.text.clone().into_bytes(),
            Some(before) => {
                let file = read_document_file(&new.path).ok()?;
                // With unsaved text the file on the disk stays as it is.
                (*file.text == **before && *before != new.text).then(|| bytes_with(&file, &new.text).ok())??
            }
        };
        Some((new.path.clone(), bytes))
    });
    Prepared::all(files.collect())
}

/// The one edit that makes `after` out of `before`, with columns in bytes.
fn one_edit(before: &str, after: &str) -> TextEdit {
    let same = |a: &mut dyn Iterator<Item = char>, b: &mut dyn Iterator<Item = char>| a.zip(b).take_while(|(a, b)| a == b).map(|(a, _)| a.len_utf8()).sum::<usize>();
    let front = same(&mut before.chars(), &mut after.chars());
    let back = same(&mut before[front..].chars().rev(), &mut after[front..].chars().rev());
    let place = |at: usize| {
        let line = before[..at].matches('\n').count();
        let start = before[..at].rfind('\n').map_or(0, |line| line + 1);
        LspPosition::new(u32::try_from(line).unwrap_or(u32::MAX), u32::try_from(at - start).unwrap_or(u32::MAX))
    };
    TextEdit { range: LspRange::new(place(front), place(before.len() - back)), new_text: after[front..after.len() - back].to_owned() }
}

/// The lines that changed and enough around them that the new ones are there only once, so that the change can be taken back
/// after others.
pub(in crate::app) fn what_changed(before: &str, after: &str) -> (String, String) {
    let (old, new): (Vec<&str>, Vec<&str>) = (before.split_inclusive('\n').collect(), after.split_inclusive('\n').collect());
    let mut front = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let mut back = old[front..].iter().rev().zip(new[front..].iter().rev()).take_while(|(a, b)| a == b).count();
    loop {
        let (was, is) = (old[front..old.len() - back].concat(), new[front..new.len() - back].concat());
        let is_clear = !was.is_empty() && !is.is_empty() && !was.contains(&is) && after.matches(is.as_str()).count() == 1;
        if is_clear || (front == 0 && back == 0) {
            return (was, is);
        }
        front = front.saturating_sub(1);
        back = back.saturating_sub(1);
    }
}

/// Characters of what others have changed that an agent hears. It can read the rest.
const MOST_NEWS: usize = 6_000;

impl HexApp {
    /// An agent has changed a file with a tool of its own program.
    pub(in crate::app) fn agent_tools_wrote(&self, path: &Path, who: u64, new: &str) {
        if let Some(host) = &self.agent_tools.host {
            let path = horizon_agent::place::real(path).unwrap_or_else(|| path.to_path_buf());
            host.touched().wrote(&path, Caller { chat: Some(who), call: 0 }, None, new);
        }
    }

    /// What other agents have changed in a file since the one that calls has seen it. It knows it after that.
    pub(super) fn agent_meanwhile(&mut self, path: &Path, who: Caller) -> Option<String> {
        let me = self.agentic_caller(who)?;
        let host = self.agent_tools.host.as_ref()?;
        let news = host.touched().news(path, me, |who| self.agentic_caller(who), |id| self.agentic_is_at_work(id));
        if news.is_empty() {
            return None;
        }
        let mut names: Vec<String> = Vec::new();
        for one in &news {
            let name = self.agentic_state.fleet.chat(one.by).map_or_else(|| "Another agent".to_owned(), |chat| format!("\u{201c}{}\u{201d}", rows::named(chat)));
            if !names.contains(&name) {
                names.push(name);
            }
        }
        let mut says = format!("{} changed {} in the meantime.", joined(&names, "and"), host.folders().show(path));
        for one in &news {
            let is_left_out = one.new.trim().is_empty() || says.len() + one.new.len() > MOST_NEWS;
            let line = one.line.map(|line| format!(" in line {line}")).unwrap_or_default();
            if is_left_out {
                says.push_str(&format!("\nSomething was taken out or is too long to stand here{line}, so read the file again."));
            } else {
                says.push_str(&format!("\nNow there is{line}:\n{}", one.new.trim_end()));
            }
        }
        host.touched().seen(path, who);
        Some(says)
    }

    /// The agent that calls, if it runs in the program of its chat and that is known already.
    fn agent_tools_by(&self, who: Caller) -> Option<u64> {
        self.agentic_state.calls.get(&who.chat?)?.who(who.call).filter(|by| Some(*by) != who.chat)
    }

    /// Gives files new texts for a tool.
    pub(super) fn agent_write(&mut self, texts: Vec<NewText>, who: Caller) -> Result<Changed, String> {
        self.documents_follow_typing();
        let folders = self.agent_tools.host.as_ref().map(|host| host.folders()).unwrap_or_default();
        let mut plan = Vec::with_capacity(texts.len());
        for new in texts {
            let planned = self.agent_plan(new, |path| folders.show(path));
            self.mount_active_editor();
            plan.push(planned?);
        }
        plan.retain(|it| matches!(it.place, Place::New) || it.before != it.after);
        // The turn has to see each file as it was.
        if let Some(journal) = who.chat.and_then(|chat| self.agentic_state.honest.journals.get_mut(&chat)) {
            for it in &plan {
                let before = (!matches!(it.place, Place::New)).then_some(it.before.as_str());
                journal.changes(&it.path, before, Some(&it.after), it.place.is_unsaved());
            }
        }
        for it in plan.iter().filter(|it| !it.place.is_unsaved()) {
            let before = (!matches!(it.place, Place::New)).then_some(it.before.as_str());
            self.agentic_tool_changes(&it.path, who.chat, before, Some(&it.after));
        }
        // The Engine workspace takes the new text of a scene as a part of the step of this request.
        if let Some(request) = self.agent_tools.host.as_ref().map(|host| host.request_of(who.chat)) {
            for it in plan.iter().filter(|it| is_entity_document(&it.path)) {
                self.engine_asked_for(&it.path, &it.after, request);
            }
        }
        for at in 0..plan.len() {
            if let Err(why) = self.agent_make(&plan[at], false) {
                for done in plan[..at].iter().rev() {
                    let _ = self.agent_make(done, true);
                }
                self.mount_active_editor();
                if let Some(journal) = who.chat.and_then(|chat| self.agentic_state.honest.journals.get_mut(&chat)) {
                    for it in &plan {
                        let before = (!matches!(it.place, Place::New)).then_some(it.before.as_str());
                        journal.changes(&it.path, Some(&it.after), before, it.place.is_unsaved());
                    }
                }
                for it in plan.iter().filter(|it| !it.place.is_unsaved()) {
                    let before = (!matches!(it.place, Place::New)).then_some(it.before.as_str());
                    self.agentic_tool_changes(&it.path, who.chat, Some(&it.after), before);
                }
                return Err(format!("{}: {why} Nothing was changed.", folders.show(&plan[at].path)));
            }
        }
        self.tabs_dirty = true;
        self.mount_active_editor();
        let mut changed = Changed::default();
        let by = self.agent_tools_by(who);
        for it in &plan {
            if it.place.is_unsaved() {
                changed.not_saved.push(it.path.clone());
            } else if let Some(chat) = who.chat.and_then(|chat| self.agentic_state.fleet.chat_mut(chat)) {
                let (old, new) = what_changed(&it.before, &it.after);
                let tool = if matches!(it.place, Place::New) { "Write" } else { "Edit" };
                let line = line_in(&it.after, &new);
                chat.changes.push(FileChange { path: folders.show(&it.path), tool: tool.to_owned(), old, new, line, by, call: who.call, ..FileChange::default() });
                self.agentic_state.dirty = true;
            }
            if let Some(host) = &self.agent_tools.host {
                let (_, new) = what_changed(&it.before, &it.after);
                host.touched().wrote(&it.path, who, line_in(&it.after, &new), &new);
            }
            changed.files.push(it.path.clone());
        }
        Ok(changed)
    }

    /// Deletes a file for a tool, into Hex's own trash. The chat's turn can bring it back as well.
    pub(super) fn agent_delete(&mut self, path: &Path, before: &str, who: Caller) -> Result<(), String> {
        self.documents_follow_typing();
        let shown = self.agent_tools.host.as_ref().map(|host| host.folders()).unwrap_or_default().show(path);
        if self.agent_unsaved_text(path).is_some() {
            return Err(format!("The person has unsaved text in {shown}. Nothing was changed."));
        }
        if read_disk(path)? != before {
            return Err(format!("{shown} was changed in the meantime. Read it again. Nothing was changed."));
        }
        if let Some(journal) = who.chat.and_then(|chat| self.agentic_state.honest.journals.get_mut(&chat)) {
            journal.changes(path, Some(before), None, false);
        }
        self.agentic_tool_changes(path, who.chat, Some(before), None);
        self.tools_delete_on_disk(path).map_err(|refusal| format!("{refusal} Nothing was changed."))?;
        self.agentic_file_saved(path, None);
        let by = self.agent_tools_by(who);
        if let Some(chat) = who.chat.and_then(|chat| self.agentic_state.fleet.chat_mut(chat)) {
            chat.changes.push(FileChange { path: shown, tool: "Delete".to_owned(), old: before.to_owned(), by, call: who.call, ..FileChange::default() });
            self.agentic_state.dirty = true;
        }
        Ok(())
    }

    /// Where a text goes, once it is certain that the file still has the one the change was made from.
    fn agent_plan(&mut self, new: NewText, show: impl Fn(&Path) -> String) -> Result<Planned, String> {
        let NewText { path, before, text } = new;
        let in_scene = self.engine_unsaved_text(&path);
        let in_tab = self.with_editor(|editor| {
            let tab = tab_of(editor, &path)?;
            Some((tab.id(), tab.is_dirty(), tab.document().text()))
        });
        let (place, now) = match in_tab {
            _ if in_scene.is_some() => (Place::Scene, in_scene),
            Some((id, true, now)) => (Place::Tab { id, unsaved: true }, Some(now)),
            Some((id, false, shown)) if path.exists() => {
                let now = read_disk(&path)?;
                if now != shown {
                    // Another program wrote it, and the tab would have followed in a moment.
                    let read = self.with_editor(|editor| editor.tab_by_id(id).map(|(at, _)| at).map(|at| editor.reload_tab(at)));
                    read.unwrap_or(Ok(())).map_err(|why| why.to_string())?;
                }
                (Place::Tab { id, unsaved: false }, Some(now))
            }
            _ if path.exists() => {
                let file = read_document_file(&path).map_err(|why| why.to_string())?;
                let now = file.text.to_string();
                (Place::Disk(Box::new(file)), Some(now))
            }
            _ => (Place::New, None),
        };
        if now != before {
            return Err(format!("{} was changed in the meantime. Read it again. Nothing was changed.", show(&path)));
        }
        Ok(Planned { path, place, before: now.unwrap_or_default(), after: text })
    }

    /// Gives files new texts for the person, all of them or none. What comes back gives them their old ones.
    pub(in crate::app) fn write_all(&mut self, texts: Vec<NewText>) -> Result<Vec<NewText>, String> {
        self.documents_follow_typing();
        let folders = Folders::new(self.workspace_folders());
        let mut plan = Vec::with_capacity(texts.len());
        for new in texts {
            let planned = self.agent_plan(new, |path| folders.show(path));
            self.mount_active_editor();
            plan.push(planned?);
        }
        for at in 0..plan.len() {
            if let Err(why) = self.agent_make(&plan[at], false) {
                for done in plan[..at].iter().rev() {
                    let _ = self.agent_make(done, true);
                }
                self.mount_active_editor();
                return Err(format!("{}: {why} Nothing was changed.", folders.show(&plan[at].path)));
            }
        }
        self.tabs_dirty = true;
        self.mount_active_editor();
        Ok(plan.into_iter().map(|it| NewText { path: it.path, before: Some(it.after), text: it.before }).collect())
    }

    /// Gives one file its new text, or its old one `back`.
    fn agent_make(&mut self, it: &Planned, back: bool) -> Result<(), String> {
        let (from, to) = if back { (&it.after, &it.before) } else { (&it.before, &it.after) };
        match &it.place {
            Place::Tab { id, unsaved } => {
                let edit = one_edit(from, to);
                let lines = self.with_editor(|editor| {
                    let tab = editor.tab_by_id_mut(*id).ok_or("the tab was closed.")?;
                    if !apply_lsp_edits(tab.document_mut(), &[edit], PositionEncodingKind::Utf8) {
                        return Err("it can't be written into.");
                    }
                    Ok(tab.document().lines().to_vec())
                })?;
                self.mount_active_editor();
                if self.documents_is_mounted(*id) {
                    self.documents_follow_typing();
                } else {
                    self.tools_on_document_edited(&it.path, lines);
                }
                self.tools.lsp.flush_document(&it.path);
                if *unsaved {
                    return Ok(());
                }
                let saved = self.with_editor(|editor| {
                    let at = editor.tab_by_id(*id).map(|(at, _)| at)?;
                    Some(editor.save_tab_quietly(at, true))
                });
                self.mount_active_editor();
                match saved {
                    Some(Ok(SaveOutcome::Saved(_) | SaveOutcome::Unchanged(_) | SaveOutcome::Writing(_))) => self.after_path_saved(&it.path),
                    Some(Err(why)) => {
                        self.agent_undo_in_tab(*id, &it.path);
                        return Err(why.to_string());
                    }
                    _ => {
                        self.agent_undo_in_tab(*id, &it.path);
                        return Err("it can't be saved.".to_owned());
                    }
                }
            }
            Place::Scene => self.engine_change_unsaved(&it.path, from, to)?,
            Place::Disk(file) => {
                let bytes = bytes_with(file, to).map_err(|why| why.to_string())?;
                Prepared::put(&mut self.editor.ready, &it.path, &bytes).map_err(|why| why.to_string())?;
                self.agent_written(&it.path, to, OnDisk::Changed);
            }
            Place::New if back => {
                std::fs::remove_file(&it.path).map_err(|why| why.to_string())?;
                self.agent_written(&it.path, to, OnDisk::Deleted);
            }
            Place::New => {
                if let Some(folder) = it.path.parent() {
                    std::fs::create_dir_all(folder).map_err(|why| why.to_string())?;
                }
                Prepared::put(&mut self.editor.ready, &it.path, to.as_bytes()).map_err(|why| why.to_string())?;
                self.agent_written(&it.path, to, OnDisk::Created);
            }
        }
        Ok(())
    }

    /// Takes the last step in a tab back whose file couldn't be saved.
    fn agent_undo_in_tab(&mut self, id: TabId, path: &Path) {
        let lines = self.with_editor(|editor| {
            let tab = editor.tab_by_id_mut(id)?;
            tab.document_mut().undo();
            Some(tab.document().lines().to_vec())
        });
        self.mount_active_editor();
        if let Some(lines) = lines {
            self.tools_on_document_edited(path, lines);
        }
    }

    /// Tells everyone about a file without a tab that was written.
    fn agent_written(&mut self, path: &Path, text: &str, how: OnDisk) {
        let now = self.now_ms();
        self.agent_wrote_behind(path, text);
        self.tools.on_files_changed(&[(path.to_path_buf(), how)], now);
        if how != OnDisk::Deleted {
            self.after_path_saved(path);
        }
    }

    /// Tells the language server immediately about sidecar asset files created by an agent tool before diagnostics run.
    pub(super) fn agent_files_created(&mut self, files: Vec<PathBuf>) {
        if files.is_empty() {
            return;
        }
        let now = self.now_ms();
        let changes: Vec<_> = files.into_iter().map(|path| (path, OnDisk::Created)).collect();
        self.tools.on_files_changed(&changes, now);
    }

    /// Tells the language server when temporary sidecar asset files are removed after a failed or canceled edit.
    pub(super) fn agent_files_deleted(&mut self, files: Vec<PathBuf>) {
        if files.is_empty() {
            return;
        }
        let now = self.now_ms();
        let changes: Vec<_> = files.into_iter().map(|path| (path, OnDisk::Deleted)).collect();
        self.tools.on_files_changed(&changes, now);
    }

    /// The texts that a language server wants files to have.
    pub(super) fn agent_texts_of(&mut self, edit: &WorkspaceEdit, encoding: PositionEncodingKind) -> Result<Vec<NewText>, String> {
        let folders = self.agent_tools.host.as_ref().map(|host| host.folders()).unwrap_or_default();
        self.texts_with(edit, encoding, &folders)
    }

    /// The same for files in `folders`.
    pub(in crate::app) fn texts_with(&mut self, edit: &WorkspaceEdit, encoding: PositionEncodingKind, folders: &Folders) -> Result<Vec<NewText>, String> {
        if edit.invalid {
            return Err("The language server sent a malformed edit. Nothing was changed.".to_owned());
        }
        self.tools_edit_is_current(edit).map_err(|refusal| format!("{refusal} Nothing was changed."))?;
        let mut texts = Vec::with_capacity(edit.edits.len());
        for (path, edits) in &edit.edits {
            // It may reach into a library, whose files belong to somebody else.
            let path = folders.resolve_to_write(path).map_err(|why| format!("{why} Nothing was changed."))?;
            let before = match self.agent_unsaved_text(&path) {
                Some(text) => text,
                None => read_disk(&path)?,
            };
            let mut document = TextDocument::from_text(&before);
            if !apply_lsp_edits(&mut document, edits, encoding) {
                return Err(format!("The language server's edit doesn't fit the text of {}. Nothing was changed.", folders.show(&path)));
            }
            texts.push(NewText { path, before: Some(before), text: document.text() });
        }
        Ok(texts)
    }

    /// Makes the change that a language server wants, for a tool.
    pub(super) fn agent_make_edit(&mut self, edit: &WorkspaceEdit, encoding: PositionEncodingKind, who: Caller) -> Result<Changed, String> {
        let texts = self.agent_texts_of(edit, encoding)?;
        if edit.operations.is_empty() {
            return self.agent_write(texts, who);
        }
        // Files are made, renamed or deleted as well, which only goes the way that also takes them back.
        let unsaved: Vec<PathBuf> = texts.iter().filter(|it| self.agent_unsaved_text(&it.path).is_some()).map(|it| it.path.clone()).collect();
        if let Some(journal) = who.chat.and_then(|chat| self.agentic_state.honest.journals.get_mut(&chat)) {
            for it in &texts {
                journal.changes(&it.path, it.before.as_deref(), Some(&it.text), unsaved.contains(&it.path));
            }
        }
        let edited = self.tools_apply_workspace_edit(edit, encoding).map_err(|refusal| format!("{refusal} Nothing was changed."))?;
        for path in texts.iter().map(|it| &it.path).filter(|path| !unsaved.contains(path)) {
            let saved = self.with_editor(|editor| {
                let id = tab_of(editor, path)?.id();
                let at = editor.tab_by_id(id)?.0;
                editor.save_tab_quietly(at, true).ok()
            });
            self.mount_active_editor();
            if saved.is_some() {
                self.after_path_saved(path);
            }
        }
        let files = texts.into_iter().map(|it| it.path).collect();
        self.tools_say_edited(format!("An agent changed {}", edited.extent()), edited);
        Ok(Changed { files, not_saved: unsaved, ..Changed::default() })
    }

    /// An edit that a language server asks for while a tool runs one of its commands. `false` when no tool does.
    pub(in crate::app) fn agent_takes_asked_edit(&mut self, asked: &EditRequest, encoding: PositionEncodingKind) -> Option<Result<(), String>> {
        let who = self.agent_tools.command.as_ref()?.0;
        let made = self.agent_make_edit(&asked.edit, encoding, who);
        Some(made.map(|more| {
            if let Some((_, changed)) = &mut self.agent_tools.command {
                changed.files.extend(more.files);
                changed.not_saved.extend(more.not_saved);
            }
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agentic::undo::revert_edits;

    #[test]
    fn one_edit_makes_the_new_text() {
        for (before, after) in [("a\nb\nc\n", "a\nx\nc\n"), ("", "new\n"), ("é\nb", "é\nbb"), ("aaa", "aa"), ("a\n", ""), ("ö ü", "ö ä ü")] {
            let mut document = TextDocument::from_text(before);
            assert!(apply_lsp_edits(&mut document, &[one_edit(before, after)], PositionEncodingKind::Utf8), "{before:?}");
            assert_eq!(document.text(), after);
        }
    }

    #[test]
    fn what_changed_can_be_taken_back_later() {
        let before = "open();\nx = 1;\nopen();\ny = 2;\nopen();\n";
        for after in [
            before.replace("x = 1;\n", ""),
            before.replace("x = 1;\n", "x = 1;\nopen();\n"),
            before.replace("y = 2", "y = 3"),
            before.replace("open()", "shut()"),
        ] {
            let (old, new) = what_changed(before, &after);
            let later = format!("{after}more();\n");
            assert_eq!(revert_edits(&later, &[(old, new)]), Some(format!("{before}more();\n")), "{after}");
        }
        assert_eq!(what_changed("a\nb\nc\n", "a\nx\nc\n"), ("b\n".to_owned(), "x\n".to_owned()));
    }
}
