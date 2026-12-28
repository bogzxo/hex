//! Host integration for `crate::multibuffer` inside `HexApp` (C# `DawnScene.Multibuffer.cs`):
//! the search results opened as one editable document of excerpts, saved back to every file.
//!
//! Solely owns `src/app/multibuffer.rs`. The document is an ordinary editor tab, so the text
//! editor's own undo, find, selection and carets are all there; this file only reads the tab's
//! text back into the model ([`Multibuffer::apply_edited_text`]) a quarter of a second after it
//! changes, and writes files when the user saves. Per-instance state is [`MultibufferState`]
//! (cheap `Default`, nothing is read or started until a multibuffer is opened).
//!
//! # Hooks for `app.rs`, `commands.rs` and the palette (all `pub(super)` on `HexApp`)
//! - `mod multibuffer;` next to the other `mod` lines of `app.rs`, and
//!   `multibuffer_state: multibuffer::MultibufferState` in `HexApp` (+ `Default::default()`).
//! - `all_commands.extend(HexApp::multibuffer_commands());` in `HexApp::new`.
//! - `AppAction::RunCommand(cmd)`: try `self.multibuffer_run_command(&cmd)` first. The Search
//!   panel's "Open in Multibuffer" button queues `search::OPEN_MULTIBUFFER_COMMAND`; the host
//!   answers it with `self.multibuffer_open_search(title, matches)` where `(title, matches)` is
//!   `search_panel.state().multibuffer_request()`.
//! - once per frame in `update`: `self.multibuffer_poll(dt);`
//! - `Ctrl+S` on the multibuffer's tab: `if self.multibuffer_is_active() { self.multibuffer_save_all(); return; }`
//! - the menu rule for `multibuffer.*`: `self.multibuffer_command_available(id)`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use super::HexApp;
use super::ask::{self, Question};
use crate::bridge::{AppAction, CommandDescriptor};
use crate::editor::TabId;
use crate::multibuffer::{Disk, HEADER_MARK, Multibuffer, SaveOutcome};

/// How often the tab's text is compared with what the model was last given (seconds).
const POLL_SECONDS: f32 = 0.25;

/// Per-instance state: the multibuffer open, if any, and the tab that shows it.
#[derive(Default)]
pub(super) struct MultibufferState {
    open: Option<Open>,
    clock: f32,
}

struct Open {
    buffer: Multibuffer,
    tab: TabId,
    /// The text of the tab the model has taken in (or put there).
    taken: String,
    /// Which text that was, so that it is only read when it is another one.
    seen: Option<(u64, u64)>,
    /// The problem the last edit had, said once.
    complaint: Option<String>,
}

impl HexApp {
    /// The tab of the open excerpts.
    pub(super) fn multibuffer_tab(&self) -> Option<TabId> {
        self.multibuffer_state.open.as_ref().map(|open| open.tab)
    }

    /// The commands of the multibuffer for the palette and the keys.
    pub(super) fn multibuffer_commands() -> Vec<CommandDescriptor> {
        let command = |id: &'static str, label: &'static str| CommandDescriptor {
            id,
            label,
            category: "Edit",
            shortcut: "",
            action: AppAction::RunCommand(id.to_owned()),
        };
        vec![
            command(
                "multibuffer.open_search",
                "Edit: Open Search Results as Excerpts",
            ),
            command("multibuffer.save_all", "Excerpts: Save All Files"),
            command(
                "multibuffer.open_source",
                "Excerpts: Open the File of This Line",
            ),
            command("multibuffer.close", "Excerpts: Close"),
        ]
    }

    /// Whether `id` can run now (the menu's and the palette's rule).
    pub(super) fn multibuffer_command_available(&self, id: &str) -> bool {
        match id {
            "multibuffer.open_search" => true,
            "multibuffer.save_all" | "multibuffer.open_source" | "multibuffer.close" => {
                self.multibuffer_state.open.is_some()
            }
            _ => false,
        }
    }

    /// Runs a `multibuffer.*` command. Returns `true` when `id` was one of them.
    pub(super) fn multibuffer_run_command(&mut self, id: &str) -> bool {
        match id {
            // Asked of the palette: the Search panel's list is what it opens (the host gives it).
            "multibuffer.open_search" => {
                self.queue.push(AppAction::RunCommand(
                    crate::search::OPEN_MULTIBUFFER_COMMAND.to_owned(),
                ));
            }
            "multibuffer.save_all" => {
                self.multibuffer_save_all();
            }
            "multibuffer.open_source" => self.multibuffer_open_source(),
            "multibuffer.close" => {
                let again = |app: &mut Self| {
                    app.multibuffer_run_command("multibuffer.close");
                };
                if self.from_the_beginning(again, Self::multibuffer_may_leave) {
                    self.multibuffer_close();
                }
            }
            _ => return false,
        }
        true
    }

    /// Whether the active tab is the multibuffer's.
    pub(super) fn multibuffer_is_active(&self) -> bool {
        let Some(open) = &self.multibuffer_state.open else {
            return false;
        };
        self.editor
            .active_tab()
            .is_some_and(|tab| tab.id() == open.tab)
    }

    /// Opens `matches` (a file and a 0-based line each), titled `title`, as one editable
    /// document; the text of a file open in the editor is the buffer's and not the disk's.
    pub(super) fn multibuffer_open_search(&mut self, title: &str, matches: &[(PathBuf, usize)]) {
        let (named, found) = (title.to_owned(), matches.to_vec());
        if !self.from_the_beginning(move |app| app.multibuffer_open_search(&named, &found), Self::multibuffer_may_leave) {
            return;
        }
        self.multibuffer_close();
        let root = self.primary_root();
        let buffers: Vec<(PathBuf, String)> = self.with_editor(|ed| {
            ed.tabs()
                .iter()
                .filter(|tab| !tab.is_diff())
                .filter_map(|tab| tab.path().map(|p| (p.to_path_buf(), tab.document().text())))
                .collect()
        });
        let buffer = Multibuffer::from_disk(
            title,
            matches,
            |path| relative_display(path, root.as_deref()),
            |path| {
                buffers
                    .iter()
                    .find(|(open, _)| same_path(open, path))
                    .map(|(_, text)| text.clone())
            },
        );
        if buffer.is_empty() {
            self.set_status(
                "Could not load any readable files for those search results.",
                true,
            );
            return;
        }
        let text = buffer.render().text;
        let heading = buffer.heading();
        let files: Vec<PathBuf> = buffer.excerpts().iter().map(|excerpt| buffer.files()[excerpt.file].path.clone()).collect();
        let heads = buffer.heads();
        let tab = self.with_editor(|ed| {
            let id = ed.new_file();
            let mut language = None;
            if let Some(tab) = ed.tab_by_id_mut(id) {
                tab.document_mut().set_text(text.clone());
                tab.set_display_name(format!("Excerpts: {title}"));
                tab.text_is_saved();
                let code = tab.editor_mut();
                code.set_line_heads(HEADER_MARK, heads);
                let known = files.iter().filter_map(|file| code.registry().language_for_file(&file.to_string_lossy(), None));
                language = most_frequent(known.map(|language| language.id));
            }
            ed.set_active_language_id(language.as_deref());
            id
        });
        self.sync_editor_visibility();
        self.mount_active_editor();
        self.focus_editor_slot();
        self.tabs_dirty = true;
        self.layout_dirty = true;
        self.multibuffer_state.open = Some(Open {
            buffer,
            tab,
            taken: text,
            seen: None,
            complaint: None,
        });
        self.set_status(heading, false);
    }

    /// Takes the tab's text into the model when it changed, and forgets a multibuffer whose tab
    /// was closed. Call once per frame; it looks only every [`POLL_SECONDS`].
    pub(super) fn multibuffer_poll(&mut self, dt: f32) {
        if self.multibuffer_state.open.is_none() {
            return;
        }
        if self.multibuffer_is_active() && self.read_active_editor(|_, code| code.has_head_press()) == Some(true) {
            let pressed = self.with_mounted_editor(horizon_ui::editor::CodeEditor::take_head_press).flatten();
            self.multibuffer_open_file(pressed);
            return;
        }
        self.multibuffer_state.clock += dt;
        if self.multibuffer_state.clock < POLL_SECONDS {
            return;
        }
        self.multibuffer_state.clock = 0.0;
        self.multibuffer_sync();
    }

    fn multibuffer_sync(&mut self) {
        let Some(tab) = self.multibuffer_state.open.as_ref().map(|open| open.tab) else {
            return;
        };
        if self.editor.tab_by_id(tab).is_none() {
            // The tab was closed: the multibuffer is over, unsaved excerpt edits with it (the
            // tab's own close prompt asked about them).
            self.multibuffer_state.open = None;
            return;
        }
        let seen = self.multibuffer_state.open.as_ref().and_then(|open| open.seen);
        let read = self.documents_read_text(tab, |document| {
            let key = Some(document.text_key());
            (key != seen).then(|| (document.text(), key))
        });
        let (Some(Some((text, key))), Some(open)) = (read, self.multibuffer_state.open.as_mut()) else {
            return;
        };
        open.seen = key;
        if open.taken == text {
            return;
        }
        match open.buffer.apply_edited_text(&text) {
            Ok(_) => {
                open.taken = text;
                open.complaint = None;
                // Lines that came or went in one excerpt move those after it in the same file.
                let heads = open.buffer.heads();
                self.with_editor(|ed| {
                    if let Some(tab) = ed.tab_by_id_mut(tab) {
                        tab.editor_mut().set_line_heads(HEADER_MARK, heads);
                    }
                });
                self.mount_active_editor();
            }
            Err(error) => {
                let words = error.to_string();
                if open.complaint.as_deref() != Some(words.as_str()) {
                    open.complaint = Some(words.clone());
                    open.taken = text;
                    self.set_status(words, true);
                }
            }
        }
    }

    /// Asks about edits that aren't saved before the excerpts close.
    fn multibuffer_may_leave(&mut self) -> bool {
        self.multibuffer_sync();
        let Some(open) = &self.multibuffer_state.open else {
            return true;
        };
        if !open.buffer.is_dirty() && open.complaint.is_none() {
            return true;
        }
        match self.answer_to(Question::save("excerpts", "Save the changes of the excerpts before they close?", "", "Save")) {
            Some(ask::SAVE) => self.multibuffer_save_all().is_some(),
            answer => answer == Some(ask::DONT_SAVE),
        }
    }

    /// Saves and closes the excerpts if their tab is among those that close, with the open files that they changed. False when
    /// something couldn't be saved.
    pub(super) fn multibuffer_save_to_close(&mut self, tabs: &[TabId]) -> bool {
        if !self.multibuffer_state.open.as_ref().is_some_and(|open| tabs.contains(&open.tab)) {
            return true;
        }
        let Some(changed) = self.multibuffer_save_all() else {
            return false;
        };
        for id in changed {
            let saved = self.with_editor(|ed| {
                let index = ed.tab_by_id(id).map(|(index, _)| index)?;
                Some(ed.save_tab(index))
            });
            if !matches!(saved, Some(Ok(crate::editor::SaveOutcome::Saved(_) | crate::editor::SaveOutcome::Unchanged(_)))) {
                self.set_status("Not everything is saved. The changes of the excerpts are in the tabs of their files.", true);
                return false;
            }
        }
        self.multibuffer_close();
        true
    }

    /// Saves every edited file: files on the disk are written unless somebody else changed them
    /// since (those are named and left alone), and the files open in the editor have the edit put
    /// in their buffers, for the editor to save. The tabs of those, or `None` when an edit is still
    /// only in the excerpts.
    pub(super) fn multibuffer_save_all(&mut self) -> Option<Vec<TabId>> {
        self.multibuffer_sync();
        let open = self.multibuffer_state.open.as_mut()?;
        if let Some(words) = open.complaint.clone() {
            self.set_status(format!("Not saved. {words}"), true);
            return None;
        }
        let reports = open.buffer.save_all(&mut Disk);
        let mut saved_files = 0;
        let mut into_buffers = Vec::new();
        let mut external = Vec::new();
        let mut failed = Vec::new();
        for report in reports {
            match report.outcome {
                SaveOutcome::Saved => saved_files += 1,
                SaveOutcome::OpenInEditor => {
                    let position = open.buffer.files().iter().position(|file| file.path == report.path);
                    if let Some(position) = position
                        && let (Some(base), Some(text)) = (open.buffer.base_text(position), open.buffer.file_text(position))
                    {
                        into_buffers.push((report.path, position, base.to_owned(), text));
                    }
                }
                SaveOutcome::ExternallyModified => external.push(report.path),
                SaveOutcome::Failed(words) => {
                    failed.push(format!("{}: {words}", report.path.display()));
                }
                SaveOutcome::Unchanged => {}
            }
        }
        let mut changed = Vec::new();
        for (path, position, base, text) in into_buffers {
            let put = self.with_editor(|ed| {
                let tab = ed.tabs().iter().find(|tab| !tab.is_diff() && tab.path().is_some_and(|p| same_path(p, &path)));
                // Its tab may be closed by now.
                let id = tab.map(|tab| tab.id()).or_else(|| ed.open_background(&path))?;
                let tab = ed.tab_by_id_mut(id)?;
                // Something else may have been typed there since the excerpts were made.
                if tab.is_diff() || tab.document().text() != base {
                    return None;
                }
                tab.document_mut().replace(&text);
                Some(id)
            });
            match (put, self.multibuffer_state.open.as_mut()) {
                (Some(id), Some(open)) => {
                    open.buffer.mark_saved_by_editor(position, text);
                    changed.push(id);
                }
                _ => external.push(path),
            }
        }
        let buffers = changed.len();
        if !failed.is_empty() {
            self.set_status(format!("Could not save {}", failed.join("; ")), true);
            return None;
        }
        if !external.is_empty() {
            let names: Vec<String> = external.iter().map(|p| p.display().to_string()).collect();
            self.set_status(
                format!(
                    "Not saved, changed since the excerpts were made: {}. \
                     Close the excerpts and search again to see what is in them now.",
                    names.join(", ")
                ),
                true,
            );
            return None;
        }
        if let Some(tab) = self.multibuffer_state.open.as_ref().map(|open| open.tab) {
            self.with_editor(|ed| ed.tab_by_id_mut(tab).map(crate::editor::EditorTab::text_is_saved));
            self.tabs_dirty = true;
        }
        if saved_files + buffers == 0 {
            self.set_status("The excerpts have no changes to save.", false);
        } else {
            self.set_status(
                format!(
                    "Saved {saved_files} {}; {buffers} open {} changed, save {} with Save All.",
                    if saved_files == 1 { "file" } else { "files" },
                    if buffers == 1 { "buffer" } else { "buffers" },
                    if buffers == 1 { "it" } else { "them" },
                ),
                false,
            );
        }
        Some(changed)
    }

    /// Opens the file whose head was pressed, at the first line of its excerpt.
    fn multibuffer_open_file(&mut self, head: Option<usize>) {
        self.multibuffer_sync();
        let place = self.multibuffer_state.open.as_ref().zip(head).and_then(|(open, head)| {
            let excerpt = open.buffer.excerpts().get(head)?;
            Some((open.buffer.files()[excerpt.file].path.clone(), excerpt.start))
        });
        if let Some((path, line)) = place {
            self.queue.push(AppAction::OpenFileAt { path, line, column: 0 });
        }
    }

    /// Opens the file and line of the caret's line in the multibuffer (C# `OnOpenSource`).
    pub(super) fn multibuffer_open_source(&mut self) {
        self.multibuffer_sync();
        let Some(open) = &self.multibuffer_state.open else {
            return;
        };
        let Some(line) = self
            .editor
            .active_tab()
            .filter(|tab| tab.id() == open.tab)
            .map(|tab| tab.caret().line)
        else {
            return;
        };
        if let Some(source) = open.buffer.locate(line) {
            self.queue.push(AppAction::OpenFileAt {
                path: source.path,
                line: source.line,
                column: 0,
            });
        }
    }

    /// Closes the multibuffer's tab and forgets it.
    pub(super) fn multibuffer_close(&mut self) {
        let Some(open) = self.multibuffer_state.open.take() else {
            return;
        };
        let tab = open.tab;
        self.with_editor(|ed| {
            if let Some((index, _)) = ed.tab_by_id(tab) {
                ed.close_tab_force(index);
            }
        });
        self.mount_active_editor();
        self.tabs_dirty = true;
        self.layout_dirty = true;
    }
}

/// What comes most often, the first of those that do.
fn most_frequent(all: impl Iterator<Item = String>) -> Option<String> {
    let mut counts = HashMap::new();
    for (at, one) in all.enumerate() {
        counts.entry(one).or_insert((0_usize, std::cmp::Reverse(at))).0 += 1;
    }
    counts.into_iter().max_by_key(|&(_, count)| count).map(|(one, _)| one)
}

/// `path` relative to the workspace root when it is under it, else as it is.
fn relative_display(path: &Path, root: Option<&Path>) -> String {
    root.and_then(|root| path.strip_prefix(root).ok())
        .unwrap_or(path)
        .display()
        .to_string()
        .replace('\\', "/")
}

/// Whether two paths are the same file (case-insensitive on Windows).
fn same_path(a: &Path, b: &Path) -> bool {
    if cfg!(windows) {
        a.to_string_lossy()
            .eq_ignore_ascii_case(&b.to_string_lossy())
    } else {
        a == b
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headers_name_the_file_relative_to_the_workspace() {
        let root = Path::new("/work");
        assert_eq!(
            relative_display(Path::new("/work/src/a.rs"), Some(root)),
            "src/a.rs"
        );
        assert_eq!(
            relative_display(Path::new("/other/a.rs"), Some(root)),
            "/other/a.rs"
        );
        assert_eq!(relative_display(Path::new("a.rs"), None), "a.rs");
    }

    #[test]
    fn the_colors_are_those_of_the_language_that_most_excerpts_have() {
        let most = |said: &str| most_frequent(said.split_whitespace().map(str::to_owned));
        assert_eq!(most("rust toml rust python python rust").as_deref(), Some("rust"));
        assert_eq!(most("toml rust rust toml").as_deref(), Some("toml"));
        assert_eq!(most(""), None);
    }

    #[test]
    fn the_name_over_an_excerpt_opens_its_file() {
        use crate::app::shortcut_tests::{app, with_a_file};
        let (mut window, folder) = with_a_file("excerpt-head");
        let file = folder.join("project/numbers.py");
        let text: String = (1..=40).map(|line| format!("line_{line} = {line}\n")).collect();
        std::fs::write(&file, text).expect("a file");
        app(&mut window).multibuffer_open_search("line_20", &[(file.clone(), 19)]);
        window.comes_to_rest();
        let hex = app(&mut window);
        let (heads, language) = hex
            .read_active_editor(|tab, code| (code.line_heads().to_vec(), tab.language_id()))
            .expect("the excerpts");
        assert_eq!((heads.len(), heads[0].name.as_str(), heads[0].first), (1, "numbers.py", 17));
        assert_eq!(language, "python");
        assert_eq!(hex.read_active_editor(|tab, code| tab.is_dirty_in(code)), Some(false), "nothing was written yet");
        hex.multibuffer_open_file(Some(0));
        window.comes_to_rest();
        let hex = app(&mut window);
        assert_eq!(hex.editor.active_tab().and_then(|tab| tab.path().map(Path::to_path_buf)), Some(file));
        assert_eq!(hex.read_active_editor(|_, code| code.caret_position().line), Some(16));
    }

    #[test]
    fn default_state_is_inert() {
        let state = MultibufferState::default();
        assert!(state.open.is_none());
    }
}
