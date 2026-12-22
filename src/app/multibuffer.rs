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

use std::path::{Path, PathBuf};

use super::HexApp;
use crate::bridge::{AppAction, CommandDescriptor};
use crate::editor::TabId;
use crate::multibuffer::{Disk, Multibuffer, SaveOutcome};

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
    /// The problem the last edit had, said once.
    complaint: Option<String>,
}

impl HexApp {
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
                "Edit: Open Search Results in Multibuffer",
            ),
            command("multibuffer.save_all", "Multibuffer: Save All"),
            command(
                "multibuffer.open_source",
                "Multibuffer: Open the Source of This Line",
            ),
            command("multibuffer.close", "Multibuffer: Close"),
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
            "multibuffer.save_all" => self.multibuffer_save_all(),
            "multibuffer.open_source" => self.multibuffer_open_source(),
            "multibuffer.close" => self.multibuffer_close(),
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
        self.multibuffer_close();
        let root = self.primary_root();
        let buffers: Vec<(PathBuf, String)> = self.with_editor(|ed| {
            ed.tabs()
                .iter()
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
        let tab = self.with_editor(|ed| {
            let id = ed.new_file();
            if let Some(tab) = ed.tab_by_id_mut(id) {
                tab.document_mut().set_text(text.clone());
                tab.set_display_name(format!("Multibuffer: {title}"));
            }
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
        let text = self.with_editor(|ed| ed.tab_by_id(tab).map(|(_, t)| t.document().text()));
        let Some(text) = text else {
            // The tab was closed: the multibuffer is over, unsaved excerpt edits with it (the
            // tab's own close prompt asked about them).
            self.multibuffer_state.open = None;
            return;
        };
        let Some(open) = self.multibuffer_state.open.as_mut() else {
            return;
        };
        if open.taken == text {
            return;
        }
        match open.buffer.apply_edited_text(&text) {
            Ok(_) => {
                open.taken = text;
                open.complaint = None;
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

    /// Saves every edited file: files on the disk are written unless somebody else changed them
    /// since (those are named and left alone), and the files open in the editor have the edit put
    /// in their buffers, for the editor to save.
    pub(super) fn multibuffer_save_all(&mut self) {
        self.multibuffer_sync();
        let Some(open) = self.multibuffer_state.open.as_mut() else {
            return;
        };
        let reports = open.buffer.save_all(&mut Disk);
        let mut saved = 0;
        let mut into_buffers = Vec::new();
        let mut external = Vec::new();
        let mut failed = Vec::new();
        for (index, report) in reports.iter().enumerate() {
            match &report.outcome {
                SaveOutcome::Saved => saved += 1,
                SaveOutcome::OpenInEditor => {
                    let position = open
                        .buffer
                        .files()
                        .iter()
                        .position(|file| file.path == report.path)
                        .unwrap_or(index);
                    if let Some(text) = open.buffer.file_text(position) {
                        into_buffers.push((report.path.clone(), text));
                    }
                }
                SaveOutcome::ExternallyModified => external.push(report.path.clone()),
                SaveOutcome::Failed(words) => {
                    failed.push(format!("{}: {words}", report.path.display()))
                }
                SaveOutcome::Unchanged => {}
            }
        }
        let (buffers, saved_files) = (into_buffers.len(), saved);
        if !into_buffers.is_empty() {
            self.with_editor(|ed| {
                for (path, text) in &into_buffers {
                    let index = ed
                        .tabs()
                        .iter()
                        .position(|tab| tab.path().is_some_and(|p| same_path(p, path)));
                    if let Some(tab) = index.and_then(|index| ed.tab_mut(index)) {
                        tab.document_mut().set_text(text.clone());
                    }
                }
            });
        }
        if !failed.is_empty() {
            self.set_status(format!("Could not save {}", failed.join("; ")), true);
        } else if !external.is_empty() {
            let names: Vec<String> = external.iter().map(|p| p.display().to_string()).collect();
            self.set_status(
                format!(
                    "Not saved, changed on the disk since the excerpts were made: {}. \
                     Close the multibuffer and search again to see the new contents.",
                    names.join(", ")
                ),
                true,
            );
        } else if saved_files + buffers == 0 {
            self.set_status("The multibuffer has no changes to save.", false);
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
    fn default_state_is_inert() {
        let state = MultibufferState::default();
        assert!(state.open.is_none());
    }
}
