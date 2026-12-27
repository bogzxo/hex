//! Host integration for `crate::notebooks` inside `HexApp` (C# `DawnScene.Notebooks.cs`): a
//! `.ipynb` open as its text ([`crate::notebooks::percent`]) in an ordinary editor tab, with the
//! cell commands of the Notebook menu, Run Cell / Run All through a Python subprocess, and Save
//! writing the JSON back.
//!
//! Solely owns `src/app/notebooks.rs`. One notebook is open at a time. Per-instance state is
//! [`NotebooksState`] (cheap `Default`; no process starts until a cell is run).
//!
//! # Hooks for `app.rs`, `commands.rs` and the palette (all `pub(super)` on `HexApp`)
//! - `mod notebooks;` next to the other `mod` lines of `app.rs`, and
//!   `notebooks_state: notebooks::NotebooksState` in `HexApp` (+ `Default::default()`).
//! - `all_commands.extend(HexApp::notebooks_commands());` in `HexApp::new`.
//! - `AppAction::RunCommand(cmd)`: try `self.notebooks_run_command(&cmd)` first.
//! - Opening a file: `if self.notebooks_wants(&path) { self.notebooks_open(&path); return; }`.
//! - once per frame in `update`: `self.notebooks_poll(dt);`
//! - `Ctrl+S` while `self.notebooks_is_active()`: `self.notebooks_save();` and stop.
//! - the menu state: `notebook_active: self.notebooks_is_active()`, rule
//!   `self.notebooks_command_available(id)`.

use std::path::{Path, PathBuf};

use horizon::layout::{Fill, Style};
use horizon::prelude::*;
use horizon::ui::platform::{ConfirmAlertRequest, PlatformDialogs, SaveChoice};
use horizon::ui::file_browser::FileDialogRequest;
use horizon::ui::{Ui, WidgetId};
use horizon_text::TextPosition;

use super::HexApp;
use crate::bridge::{AppAction, CommandDescriptor};
use crate::dock::DockWorkbenchHost;
use crate::editor::{TabId, paths_equal, write_atomic};
use crate::notebooks::kernel::{
    Kernel, KernelEvent, PythonCommand, RunQueue, apply_event, event_cell,
};
use crate::notebooks::model::{CellKind, Notebook};
use crate::notebooks::table::{Delimiter, TableDocument};
use crate::notebooks::table_view::TableView;
use crate::notebooks::{file, percent};

/// How often the tab's text and the kernel are looked at (seconds).
const POLL_SECONDS: f32 = 0.15;

/// The command that shows a `.csv` or `.tsv` tab as a grid and back.
const TABLE_TOGGLE: &str = "table.toggle";

/// The `notebook.*` command ids with their palette labels.
const COMMANDS: &[(&str, &str)] = &[
    ("notebook.new", "Notebook: New Notebook"),
    ("notebook.save", "Notebook: Save"),
    ("notebook.run_cell", "Notebook: Run Cell"),
    (
        "notebook.run_and_next",
        "Notebook: Run Cell and Select Next",
    ),
    (
        "notebook.run_and_insert",
        "Notebook: Run Cell and Insert Below",
    ),
    ("notebook.run_all", "Notebook: Run All Cells"),
    ("notebook.run_above", "Notebook: Run All Above"),
    ("notebook.run_below", "Notebook: Run This and All Below"),
    ("notebook.add_code", "Notebook: Add Code Cell Below"),
    ("notebook.add_code_above", "Notebook: Add Code Cell Above"),
    ("notebook.add_markdown", "Notebook: Add Markdown Cell Below"),
    ("notebook.delete_cell", "Notebook: Delete Cell"),
    ("notebook.move_up", "Notebook: Move Cell Up"),
    ("notebook.move_down", "Notebook: Move Cell Down"),
    ("notebook.to_code", "Notebook: Change Cell to Code"),
    ("notebook.to_markdown", "Notebook: Change Cell to Markdown"),
    ("notebook.to_raw", "Notebook: Change Cell to Raw"),
    ("notebook.toggle_output", "Notebook: Toggle Cell Output"),
    ("notebook.copy_output", "Notebook: Copy Cell Output"),
    ("notebook.clear_outputs", "Notebook: Clear Cell Output"),
    ("notebook.clear_all", "Notebook: Clear All Outputs"),
    ("notebook.restart_kernel", "Notebook: Restart Kernel"),
    ("notebook.interrupt_kernel", "Notebook: Interrupt Kernel"),
];

/// Per-instance state: the notebook open, if any, and the kernel that runs its cells.
#[derive(Default)]
pub(super) struct NotebooksState {
    open: Option<Open>,
    kernel: Option<Kernel>,
    queue: RunQueue,
    python: Option<PythonCommand>,
    clock: f32,
    table: Option<TableTab>,
}

struct Open {
    notebook: Notebook,
    tab: TabId,
    path: Option<PathBuf>,
    /// What the file held when it was last read or written here.
    on_disk: Option<Vec<u8>>,
    /// The text the tab last had that the model took in, or put there.
    taken: String,
    rendered: percent::Rendered,
    /// The notebook has changes the file does not.
    dirty: bool,
}

impl HexApp {
    /// The commands of the notebook for the palette.
    pub(super) fn notebooks_commands() -> Vec<CommandDescriptor> {
        let mut all = COMMANDS
            .iter()
            .map(|&(id, label)| CommandDescriptor {
                id,
                label,
                category: "Notebook",
                shortcut: match id {
                    "notebook.run_cell" => "Ctrl+Enter",
                    "notebook.run_and_next" => "Shift+Enter",
                    "notebook.run_and_insert" => "Alt+Enter",
                    _ => "",
                },
                action: AppAction::RunCommand(id.to_owned()),
            })
            .collect::<Vec<_>>();
        all.extend(Self::table_commands());
        all
    }

    /// Whether `path` is a notebook for [`HexApp::notebooks_open`].
    pub(super) fn notebooks_wants(&self, path: &Path) -> bool {
        path.extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("ipynb"))
    }

    /// Whether the active tab is the notebook's.
    pub(super) fn notebooks_is_active(&self) -> bool {
        let Some(open) = &self.notebooks_state.open else {
            return false;
        };
        self.editor
            .active_tab()
            .is_some_and(|tab| tab.id() == open.tab)
    }

    /// Whether `id` can run now (the menu's and the palette's rule).
    pub(super) fn notebooks_command_available(&self, id: &str) -> bool {
        match id {
            TABLE_TOGGLE => {
                self.notebooks_table_available() || self.notebooks_table_covers_editor()
            }
            "notebook.new" => true,
            "notebook.interrupt_kernel" | "notebook.restart_kernel" => {
                self.notebooks_state.kernel.is_some()
            }
            _ => self.notebooks_is_active(),
        }
    }

    /// Runs a `notebook.*` command. Returns `true` when `id` was one of them.
    pub(super) fn notebooks_run_command(&mut self, id: &str) -> bool {
        if id == TABLE_TOGGLE {
            self.notebooks_table_toggle();
            return true;
        }
        let Some(command) = id.strip_prefix("notebook.") else {
            return false;
        };
        if !COMMANDS.iter().any(|(known, _)| *known == id) {
            return false;
        }
        match command {
            "new" => {
                self.notebooks_show(Notebook::empty(), None, None);
                return true;
            }
            "restart_kernel" | "interrupt_kernel" => {
                self.notebooks_stop_kernel(command == "interrupt_kernel");
                return true;
            }
            _ => {}
        }
        if self.notebooks_state.open.is_none() {
            self.set_status("No notebook is open.", true);
            return true;
        }
        self.notebooks_sync();
        match command {
            "save" => {
                self.notebooks_save();
            }
            "run_cell" => self.notebooks_run_cells(CellRange::Current, Follow::Stay),
            "run_and_next" => self.notebooks_run_cells(CellRange::Current, Follow::Next),
            "run_and_insert" => self.notebooks_run_cells(CellRange::Current, Follow::Insert),
            "run_all" => self.notebooks_run_cells(CellRange::All, Follow::Stay),
            "run_above" => self.notebooks_run_cells(CellRange::Above, Follow::Stay),
            "run_below" => self.notebooks_run_cells(CellRange::Below, Follow::Stay),
            "copy_output" => self.notebooks_copy_output(),
            other => self.notebooks_edit(other),
        }
        true
    }

    /// Opens the `.ipynb` at `path` as text in a new tab, or shows the tab it has already.
    pub(super) fn notebooks_open(&mut self, path: &Path) {
        let bytes = std::fs::read(path);
        self.notebooks_sync();
        let shown = self.notebooks_state.open.as_ref().filter(|open| {
            // One without changes is read again if the file has others.
            let same = open.path.as_deref().is_some_and(|open| paths_equal(open, path));
            same && (self.notebooks_unsaved() || bytes.as_ref().ok() == open.on_disk.as_ref())
        });
        if let Some(index) = shown.and_then(|open| self.editor.tab_by_id(open.tab)).map(|(index, _)| index) {
            self.select_tab(index);
            return;
        }
        let read = bytes.map_err(|error| error.to_string()).and_then(|bytes| {
            let json = std::str::from_utf8(&bytes).map_err(|error| error.to_string())?;
            let notebook = file::read(json).map_err(|error| error.to_string())?;
            Ok((notebook, bytes))
        });
        let (notebook, bytes) = match read {
            Ok(read) => read,
            Err(error) => {
                self.set_status(format!("Could not open {}: {error}", path.display()), true);
                return;
            }
        };
        self.notebooks_show(notebook, Some(path.to_path_buf()), Some(bytes));
    }

    fn notebooks_show(&mut self, notebook: Notebook, path: Option<PathBuf>, on_disk: Option<Vec<u8>>) {
        if !self.notebooks_may_leave() {
            return;
        }
        self.notebooks_close();
        let rendered = percent::render(&notebook, true);
        let text = rendered.text.clone();
        let tab_title = path
            .as_ref()
            .and_then(|p| p.file_name())
            .map_or_else(|| "Notebook".to_owned(), |n| n.to_string_lossy().into_owned());
        let tab = self.with_editor(|ed| {
            let id = ed.new_file();
            if let Some(tab) = ed.tab_by_id_mut(id) {
                tab.document_mut().set_text(text.clone());
                tab.set_display_name(tab_title.clone());
                tab.text_is_saved();
            }
            id
        });
        self.sync_editor_visibility();
        self.mount_active_editor();
        self.focus_editor_slot();
        self.tabs_dirty = true;
        self.layout_dirty = true;
        let cells = notebook.cells.len();
        self.notebooks_state.open = Some(Open {
            notebook,
            tab,
            path,
            on_disk,
            taken: text,
            rendered,
            dirty: false,
        });
        self.set_status(
            format!(
                "Notebook with {cells} {}.",
                if cells == 1 { "cell" } else { "cells" }
            ),
            false,
        );
    }

    /// Takes the tab's text into the notebook, feeds the kernel's output into the cells, and
    /// forgets a notebook whose tab was closed. Call once per frame; it looks every
    /// [`POLL_SECONDS`].
    pub(super) fn notebooks_poll(&mut self, dt: f32) {
        self.notebooks_table_tick();
        if self.notebooks_state.open.is_none() && self.notebooks_state.kernel.is_none() {
            return;
        }
        self.notebooks_state.clock += dt;
        if self.notebooks_state.clock < POLL_SECONDS {
            return;
        }
        self.notebooks_state.clock = 0.0;
        self.notebooks_sync();
        self.notebooks_pump_kernel();
    }

    /// Reads the tab's text into the model when it changed; false when the tab is gone.
    fn notebooks_sync(&mut self) -> bool {
        let Some(tab) = self.notebooks_state.open.as_ref().map(|open| open.tab) else {
            return false;
        };
        let text = self.with_editor(|ed| ed.tab_by_id(tab).map(|(_, t)| t.document().text()));
        let Some(text) = text else {
            self.notebooks_state.open = None;
            self.notebooks_stop_kernel(false);
            return false;
        };
        let Some(open) = self.notebooks_state.open.as_mut() else {
            return false;
        };
        if open.taken != text {
            if percent::apply(&mut open.notebook, &text) {
                open.dirty = true;
            }
            open.taken = text;
            open.rendered = percent::render(&open.notebook, true);
        }
        true
    }

    /// Shows the model's text in the tab again (after outputs or cells changed), keeping the
    /// caret on the same cell and line within it.
    fn notebooks_refresh_text(&mut self) {
        let Some(open) = self.notebooks_state.open.as_mut() else {
            return;
        };
        let rendered = percent::render(&open.notebook, true);
        if rendered.text == open.taken {
            open.rendered = rendered;
            return;
        }
        let tab = open.tab;
        let (old, new) = (open.rendered.clone(), rendered.clone());
        open.taken = rendered.text.clone();
        open.rendered = rendered;
        let text = open.taken.clone();
        self.with_editor(|ed| {
            let Some((index, _)) = ed.tab_by_id(tab) else {
                return;
            };
            let Some(tab) = ed.tab_mut(index) else {
                return;
            };
            let caret = tab.caret();
            tab.document_mut().set_text(text);
            let moved = match old.cell_at(caret.line) {
                Some(cell) if cell < new.starts.len() => {
                    let offset = caret.line - old.starts[cell];
                    TextPosition::new(new.starts[cell] + offset, caret.column)
                }
                _ => caret,
            };
            tab.document_mut().set_caret(moved, moved);
        });
    }

    fn notebooks_current_cell(&self) -> Option<usize> {
        let open = self.notebooks_state.open.as_ref()?;
        let line = self
            .editor
            .active_tab()
            .filter(|tab| tab.id() == open.tab)
            .map_or(0, |tab| tab.caret().line);
        open.rendered
            .cell_at(line)
            .or_else(|| (!open.notebook.cells.is_empty()).then_some(0))
    }

    /// Moves the caret to the marker line of cell `index`.
    fn notebooks_goto_cell(&mut self, index: usize) {
        let Some(open) = self.notebooks_state.open.as_ref() else {
            return;
        };
        let (tab, line) = (open.tab, open.rendered.starts.get(index).copied());
        let Some(line) = line else {
            return;
        };
        self.with_editor(|ed| {
            if let Some((i, _)) = ed.tab_by_id(tab)
                && let Some(tab) = ed.tab_mut(i)
            {
                let at = TextPosition::new(line + 1, 0);
                tab.document_mut().set_caret(at, at);
            }
        });
    }

    /// The structural commands: add, delete, move, change kind, fold, clear.
    fn notebooks_edit(&mut self, command: &str) {
        let current = self.notebooks_current_cell();
        let Some(open) = self.notebooks_state.open.as_mut() else {
            return;
        };
        let nb = &mut open.notebook;
        let at = current.unwrap_or(0);
        let mut goto = Some(at);
        let changed = match command {
            "add_code" => {
                goto = Some(nb.add_cell(at, CellKind::Code, true));
                true
            }
            "add_code_above" => {
                goto = Some(nb.add_cell(at, CellKind::Code, false));
                true
            }
            "add_markdown" => {
                goto = Some(nb.add_cell(at, CellKind::Markdown, true));
                true
            }
            "delete_cell" if current.is_some() => {
                goto = Some(nb.delete_cell(at));
                true
            }
            "move_up" => nb
                .move_cell(at, -1)
                .inspect(|to| goto = Some(*to))
                .is_some(),
            "move_down" => nb.move_cell(at, 1).inspect(|to| goto = Some(*to)).is_some(),
            "to_code" => nb.change_kind(at, CellKind::Code),
            "to_markdown" => nb.change_kind(at, CellKind::Markdown),
            "to_raw" => nb.change_kind(at, CellKind::Raw),
            "toggle_output" => match nb.cells.get_mut(at) {
                Some(cell) => {
                    let hidden = cell.outputs_hidden();
                    cell.set_outputs_hidden(!hidden);
                    true
                }
                None => false,
            },
            "clear_outputs" => nb.clear_outputs([at]) > 0,
            "clear_all" => {
                let all = 0..nb.cells.len();
                nb.clear_outputs(all) > 0
            }
            _ => false,
        };
        if changed {
            open.dirty = true;
            self.notebooks_refresh_text();
            if let Some(index) = goto {
                self.notebooks_goto_cell(index);
            }
        }
    }

    fn notebooks_copy_output(&mut self) {
        let Some(open) = &self.notebooks_state.open else {
            return;
        };
        let text = self
            .notebooks_current_cell()
            .and_then(|i| open.notebook.cells.get(i))
            .map(|cell| cell.output_text())
            .unwrap_or_default();
        if text.trim().is_empty() {
            self.set_status("This cell has no output to copy.", false);
        } else {
            self.tools_state.pending_clipboard = Some(text);
            self.set_status("Copied the cell's output.", false);
        }
    }

    /// Whether the notebook has changes its file doesn't have.
    fn notebooks_unsaved(&self) -> bool {
        self.notebooks_state.open.as_ref().is_some_and(|open| {
            open.dirty || self.editor.tab_by_id(open.tab).is_some_and(|(_, tab)| self.documents_is_unsaved(tab))
        })
    }

    /// Asks about unsaved changes before another notebook takes the place of this one.
    fn notebooks_may_leave(&mut self) -> bool {
        self.notebooks_sync();
        if !self.notebooks_unsaved() {
            return true;
        }
        let name = self.notebooks_state.open.as_ref().and_then(|open| self.editor.tab_by_id(open.tab));
        let name = name.map_or("the notebook", |(_, tab)| tab.name());
        let question = format!("Only one notebook is open at a time. Save changes to {name} before it closes?");
        match PlatformDialogs::ask_save_changes("Close Unsaved Notebook", &question) {
            SaveChoice::Save => self.notebooks_save(),
            SaveChoice::Discard => true,
            SaveChoice::Cancel => false,
        }
    }

    /// Saves and closes the notebook if its tab is among those that close. False when it couldn't be saved.
    pub(super) fn notebooks_save_to_close(&mut self, tabs: &[TabId]) -> bool {
        if !self.notebooks_state.open.as_ref().is_some_and(|open| tabs.contains(&open.tab)) {
            return true;
        }
        let saved = self.notebooks_save();
        if saved {
            self.notebooks_close();
        }
        saved
    }

    /// For Save All: whether it could be saved, `None` when there is nothing to save or it has no file yet.
    pub(super) fn notebooks_save_unsaved(&mut self) -> Option<bool> {
        self.notebooks_sync();
        let has_file = self.notebooks_state.open.as_ref().is_some_and(|open| open.path.is_some());
        (has_file && self.notebooks_unsaved()).then(|| self.notebooks_save())
    }

    /// Writes the notebook as `.ipynb`, and asks for a name when it has none. Whether it is in its file now.
    pub(super) fn notebooks_save(&mut self) -> bool {
        self.notebooks_sync();
        let Some(open) = self.notebooks_state.open.as_ref() else {
            return false;
        };
        let Some(path) = open.path.clone() else {
            return self.notebooks_save_as();
        };
        let changed = match std::fs::read(&path) {
            Ok(bytes) => open.on_disk.as_ref() != Some(&bytes),
            Err(error) => error.kind() != std::io::ErrorKind::NotFound,
        };
        if changed {
            let question = format!("Another program changed {} since it was opened. Overwrite it?", path.display());
            let request = ConfirmAlertRequest::new("File Changed on Disk", question).with_labels("Overwrite", "Cancel").critical(true);
            if !PlatformDialogs::confirm_alert(&request) {
                self.set_status(format!("{} is not saved.", path.display()), true);
                return false;
            }
        }
        self.notebooks_write(path)
    }

    /// Asks for a file and saves the notebook there. From then on that is its file.
    pub(super) fn notebooks_save_as(&mut self) -> bool {
        self.notebooks_sync();
        let Some(open) = self.notebooks_state.open.as_ref() else {
            return false;
        };
        let root = self.primary_root();
        let folder = open.path.as_deref().and_then(Path::parent).map(Path::to_path_buf).or(root).unwrap_or_default();
        let name = open.path.as_deref().and_then(Path::file_name);
        let name = name.map_or_else(|| "Notebook.ipynb".into(), |name| name.to_string_lossy().into_owned());
        let request = FileDialogRequest::save("Save Notebook As", folder.to_string_lossy(), name);
        let Some(mut path) = PlatformDialogs::save_file(&request).map(PathBuf::from) else {
            return false;
        };
        if !self.notebooks_wants(&path) {
            path.as_mut_os_string().push(".ipynb");
            // The dialog has only asked about the name without the ending.
            if path.exists() {
                self.set_status(format!("{} is there already. Choose it by its whole name to overwrite it.", path.display()), true);
                return false;
            }
        }
        self.notebooks_write(path)
    }

    fn notebooks_write(&mut self, path: PathBuf) -> bool {
        let Some(open) = self.notebooks_state.open.as_mut() else {
            return false;
        };
        let mut text = file::write(&open.notebook);
        if open.on_disk.as_ref().is_some_and(|bytes| bytes.windows(2).any(|pair| pair == b"\r\n")) {
            text = text.replace('\n', "\r\n");
        }
        if let Err(error) = write_atomic(&path, text.as_bytes()) {
            self.set_status(format!("Could not save {}: {error}", path.display()), true);
            return false;
        }
        let name = path.file_name().map(|name| name.to_string_lossy().into_owned());
        self.set_status(format!("Saved {}.", path.display()), false);
        let Some(open) = self.notebooks_state.open.as_mut() else {
            return false;
        };
        (open.path, open.on_disk, open.dirty) = (Some(path), Some(text.into_bytes()), false);
        let tab = open.tab;
        self.with_editor(|ed| {
            if let Some(tab) = ed.tab_by_id_mut(tab) {
                tab.set_display_name(name.unwrap_or_default());
                tab.text_is_saved();
            }
        });
        self.tabs_dirty = true;
        true
    }

    fn notebooks_close(&mut self) {
        let Some(open) = self.notebooks_state.open.take() else {
            return;
        };
        self.notebooks_stop_kernel(false);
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

    // ── running ──────────────────────────────────────────────────────────────────────────────

    fn notebooks_run_cells(&mut self, range: CellRange, follow: Follow) {
        // Python takes modules from the folder that it runs in.
        let open = self.notebooks_state.open.as_ref();
        let place = open.and_then(|open| open.path.clone()).or_else(|| self.primary_root());
        if let Some(place) = place
            && !self.tools_may_run("The notebook", &place, move |app| app.notebooks_run_cells(range, follow))
        {
            return;
        }
        let current = self.notebooks_current_cell();
        let Some(open) = self.notebooks_state.open.as_mut() else {
            return;
        };
        let count = open.notebook.cells.len();
        let at = current.unwrap_or(0);
        let span = match range {
            CellRange::Current => at..at + 1,
            CellRange::All => 0..count,
            CellRange::Above => 0..at,
            CellRange::Below => at..count,
        };
        let ids: Vec<String> = open
            .notebook
            .code_cells_in(span.start.min(count)..span.end.min(count))
            .into_iter()
            .map(|index| open.notebook.cells[index].id.clone())
            .collect();
        match follow {
            Follow::Stay => {}
            Follow::Next => {
                let next = if at + 1 < count {
                    at + 1
                } else {
                    open.notebook.add_cell(at, CellKind::Code, true)
                };
                open.dirty = true;
                self.notebooks_refresh_text();
                self.notebooks_goto_cell(next);
            }
            Follow::Insert => {
                let next = open.notebook.add_cell(at, CellKind::Code, true);
                open.dirty = true;
                self.notebooks_refresh_text();
                self.notebooks_goto_cell(next);
            }
        }
        if ids.is_empty() {
            self.set_status("No code cell to run.", false);
            return;
        }
        if !self.notebooks_ensure_kernel() {
            return;
        }
        // A cell's earlier outputs go when it runs again.
        if let Some(open) = self.notebooks_state.open.as_mut() {
            for id in &ids {
                if let Some(cell) = open.notebook.cells.iter_mut().find(|c| c.id == *id) {
                    cell.outputs.clear();
                }
            }
            open.dirty = true;
        }
        self.notebooks_state.queue.push_all(ids);
        self.notebooks_refresh_text();
        self.notebooks_send_next();
    }

    /// Starts Python when it is not running. Says why when it cannot.
    fn notebooks_ensure_kernel(&mut self) -> bool {
        if self
            .notebooks_state
            .kernel
            .as_ref()
            .is_some_and(|kernel| !kernel.has_exited())
        {
            return true;
        }
        if self.notebooks_state.python.is_none() {
            self.notebooks_state.python = PythonCommand::discover();
        }
        let Some(python) = self.notebooks_state.python.clone() else {
            self.set_status(
                "No Python found. Install Python 3 and put it on the PATH to run notebook cells.",
                true,
            );
            return false;
        };
        let cwd = self
            .notebooks_state
            .open
            .as_ref()
            .and_then(|open| open.path.as_deref())
            .and_then(Path::parent)
            .map(Path::to_path_buf)
            .or_else(|| self.primary_root());
        match Kernel::start(&python, cwd.as_deref()) {
            Ok(kernel) => {
                self.notebooks_state.kernel = Some(kernel);
                true
            }
            Err(error) => {
                self.set_status(format!("Could not start Python: {error}"), true);
                false
            }
        }
    }

    /// Sends the next queued cell to the kernel.
    fn notebooks_send_next(&mut self) {
        let Some(id) = self.notebooks_state.queue.next() else {
            return;
        };
        let code = self
            .notebooks_state
            .open
            .as_ref()
            .and_then(|open| open.notebook.cells.iter().find(|c| c.id == id))
            .map(|cell| cell.source.clone());
        let sent = match (code, self.notebooks_state.kernel.as_mut()) {
            (Some(code), Some(kernel)) => kernel.execute(&id, &code).map_err(|e| e.to_string()),
            _ => Err("the kernel is not running".to_owned()),
        };
        if let Err(error) = sent {
            self.notebooks_state.queue.clear();
            self.set_status(format!("Could not run the cell: {error}"), true);
        }
    }

    /// Takes what the kernel said into the cells and sends the next queued cell.
    fn notebooks_pump_kernel(&mut self) {
        let Some(kernel) = self.notebooks_state.kernel.as_mut() else {
            return;
        };
        let events = kernel.poll();
        if events.is_empty() {
            return;
        }
        let mut changed = false;
        let mut logs: Vec<String> = Vec::new();
        for event in &events {
            match event {
                KernelEvent::Log(line) => logs.push(format!("[python] {line}")),
                KernelEvent::Exited => {
                    self.notebooks_state.queue.clear();
                    logs.push("[python] the kernel stopped.".to_owned());
                }
                _ => {}
            }
            let Some(id) = event_cell(event) else {
                continue;
            };
            if let Some(open) = self.notebooks_state.open.as_mut()
                && let Some(cell) = open.notebook.cells.iter_mut().find(|c| c.id == id)
            {
                changed |= apply_event(cell, event);
                open.dirty |= changed;
            }
            if let KernelEvent::Error { ename, evalue, .. } = event {
                logs.push(format!("[python] {ename}: {evalue}"));
                self.notebooks_state.queue.finished(id, true);
            } else if matches!(event, KernelEvent::Done { .. }) {
                self.notebooks_state.queue.finished(id, false);
            }
        }
        for line in logs {
            self.log_output(line);
        }
        if changed {
            self.notebooks_refresh_text();
        }
        self.notebooks_send_next();
    }

    /// Stops the kernel; the namespace goes with it (Restart Kernel), and so does the run.
    fn notebooks_stop_kernel(&mut self, interrupt: bool) {
        if let Some(mut kernel) = self.notebooks_state.kernel.take() {
            kernel.stop();
        }
        self.notebooks_state.queue.clear();
        if interrupt {
            self.set_status(
                "Interrupted: the kernel was stopped, so its variables are gone. The next run starts it again.",
                false,
            );
        } else {
            self.set_status(
                "The kernel was stopped. The next run starts it again.",
                false,
            );
        }
    }
}

// ---- Table view for .csv and .tsv tabs (C# `TableView`) -----------------------------------------

/// The grid shown over the editor for a table file's tab.
struct TableTab {
    tab: TabId,
    widget: WidgetId,
    /// The text the grid last wrote into (or read from) the tab.
    taken: String,
    applied: Option<Rect>,
}

fn table_style(r: Rect) -> Style {
    Style {
        anchor: Origin::TopLeft,
        pivot: Some(Origin::TopLeft),
        position: vec2(r.x, r.y),
        size: vec2(r.width.max(0.0), r.height.max(0.0)),
        fill: Fill::None,
        ..Default::default()
    }
}

impl HexApp {
    /// `table.toggle` in the palette.
    pub(super) fn table_commands() -> Vec<CommandDescriptor> {
        vec![CommandDescriptor {
            id: TABLE_TOGGLE,
            label: "Table: Toggle Grid View (CSV / TSV)",
            category: "Table",
            shortcut: "",
            action: AppAction::RunCommand(TABLE_TOGGLE.to_owned()),
        }]
    }

    /// Whether the grid, not the editor, fills the center now. For the host's visibility code
    /// (`documents_layout` may also keep the editor slot hidden while this is true).
    pub(super) fn notebooks_table_covers_editor(&self) -> bool {
        self.editor
            .active_tab()
            .is_some_and(|tab| self.notebooks_table_is_of(tab.id()))
    }

    /// Whether the grid shows the text of `tab`.
    pub(super) fn notebooks_table_is_of(&self, tab: TabId) -> bool {
        self.notebooks_state.table.as_ref().is_some_and(|table| table.tab == tab)
    }

    /// The center widget of the grid, when it shows the text of `tab`.
    pub(super) fn notebooks_table_widget(&self, tab: TabId) -> Option<WidgetId> {
        self.notebooks_state.table.as_ref().filter(|table| table.tab == tab).map(|table| table.widget)
    }

    /// Whether the active tab is a `.csv` or `.tsv` the grid can show.
    pub(super) fn notebooks_table_available(&self) -> bool {
        self.editor
            .active_tab()
            .and_then(|tab| tab.path())
            .and_then(|path| Delimiter::for_path(&path.to_string_lossy()))
            .is_some()
    }

    /// Shows the active table file as a grid, or goes back to its source.
    pub(super) fn notebooks_table_toggle(&mut self) {
        let Some((tab, path)) = self
            .editor
            .active_tab()
            .map(|tab| (tab.id(), tab.path().map(Path::to_path_buf)))
        else {
            self.set_status("Open a .csv or .tsv file to see it as a table.", false);
            return;
        };
        if self
            .notebooks_state
            .table
            .as_ref()
            .is_some_and(|table| table.tab == tab)
        {
            self.notebooks_table_close();
            return;
        }
        let Some(delimiter) = path
            .as_deref()
            .and_then(|path| Delimiter::for_path(&path.to_string_lossy()))
        else {
            self.set_status("The table view shows .csv and .tsv files.", false);
            return;
        };
        self.notebooks_table_close();
        let text = self
            .with_editor(|ed| ed.tab_by_id(tab).map(|(_, t)| t.document().text()))
            .unwrap_or_default();
        let view = TableView::new(TableDocument::parse(&text, delimiter));
        let Some(ui) = self.notebooks_table_ui() else {
            return;
        };
        let widget = ui.add(view);
        ui.set_focus(Some(widget));
        self.notebooks_state.table = Some(TableTab {
            tab,
            widget,
            taken: text,
            applied: None,
        });
        self.notebooks_table_tick();
        self.set_status(
            "Table view: click a column header to sort, click a cell twice to edit, Show Source goes back.",
            false,
        );
    }

    fn notebooks_table_ui(&mut self) -> Option<&mut Ui> {
        let wb_id = self.workbench_host?;
        Some(self.ui.get_mut::<DockWorkbenchHost>(wb_id)?.ensure_center_ui())
    }

    fn notebooks_table_close(&mut self) {
        let Some(table) = self.notebooks_state.table.take() else {
            return;
        };
        if let Some(ui) = self.notebooks_table_ui() {
            ui.remove(table.widget);
        }
        self.sync_editor_visibility();
        self.mount_active_editor();
        self.focus_editor_slot();
        self.layout_dirty = true;
    }

    /// Per frame: places the grid, writes its edits into the tab's text, and drops it with its
    /// tab. Cheap while there is no grid.
    pub(super) fn notebooks_table_tick(&mut self) {
        let Some((tab, widget, applied)) = self
            .notebooks_state
            .table
            .as_ref()
            .map(|table| (table.tab, table.widget, table.applied))
        else {
            return;
        };
        if self.editor.tab_by_id(tab).is_none() {
            if let Some(table) = self.notebooks_state.table.take()
                && let Some(ui) = self.notebooks_table_ui()
            {
                ui.remove(table.widget);
            }
            return;
        }
        let group = [0, 1].into_iter().find(|group| self.editor.shown_in_group(*group) == Some(tab));
        let body = group.map_or(Rect::ZERO, |group| self.documents_text_place(group));
        let Some(ui) = self.notebooks_table_ui() else {
            return;
        };
        let show = body.width > 1.0 && body.height > 1.0;
        if ui.is_visible(widget) != show {
            ui.set_visible(widget, show);
        }
        let mut placed = applied;
        if show && applied != Some(body) {
            ui.set_style(widget, table_style(body));
            placed = Some(body);
        }
        let (changed, source) = ui
            .get_mut::<TableView>(widget)
            .map_or((None, false), |view| {
                (view.take_changed(), view.take_source_request())
            });
        if let Some(table) = self.notebooks_state.table.as_mut() {
            table.applied = placed;
        }
        if let Some(text) = changed {
            let written = text.clone();
            self.with_editor(|ed| {
                if let Some(tab) = ed.tab_by_id_mut(tab) {
                    tab.document_mut().set_text(text);
                }
            });
            if let Some(table) = self.notebooks_state.table.as_mut() {
                table.taken = written;
            }
        }
        if source {
            self.notebooks_table_close();
        }
    }
}

/// Which cells a run command takes.
#[derive(Clone, Copy)]
enum CellRange {
    Current,
    All,
    Above,
    Below,
}

/// Where the caret goes after Run Cell.
#[derive(Clone, Copy)]
enum Follow {
    Stay,
    Next,
    Insert,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::shortcut_tests::{app, with_a_file};

    #[test]
    fn every_command_has_a_label_and_the_notebook_prefix() {
        assert!(
            COMMANDS
                .iter()
                .all(|(id, label)| id.starts_with("notebook.") && !label.is_empty())
        );
        let mut ids: Vec<&str> = COMMANDS.iter().map(|(id, _)| *id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), COMMANDS.len());
    }

    #[test]
    fn a_cell_waits_until_the_folder_of_its_notebook_is_trusted() {
        let (mut window, folder) = with_a_file("trust-notebook");
        let project = folder.join("project");
        let path = project.join("note.ipynb");
        let cell = r#"{"cell_type": "code", "id": "a", "metadata": {}, "execution_count": null, "outputs": [], "source": ["1"]}"#;
        std::fs::write(&path, format!(r#"{{"cells": [{cell}], "metadata": {{}}, "nbformat": 4, "nbformat_minor": 5}}"#)).unwrap();
        let hex = app(&mut window);
        hex.notebooks_open(&path);
        assert!(hex.notebooks_state.open.is_some(), "{:?}", hex.status_info().message);
        hex.notebooks_run_cells(CellRange::All, Follow::Stay);
        assert!(hex.tools_state.after_trust.is_some());
        assert!(hex.notebooks_state.kernel.is_none() && hex.notebooks_state.python.is_none());

        // Without the notebook there is nothing left that could go on.
        hex.notebooks_close();
        assert!(hex.tools_handle_command("debug.trust_workspace_and_run"));
        assert!(hex.tools.policy.trusts(&project) && hex.tools_state.after_trust.is_none());
        assert!(hex.notebooks_state.kernel.is_none());
        drop(window);
        let _ = std::fs::remove_dir_all(folder);
    }

    /// A file that Colab wrote. Its indent and the order of its keys aren't those of Jupyter.
    #[test]
    fn saving_a_notebook_writes_only_what_somebody_changed() {
        let (mut window, folder) = with_a_file("faithful-notebook");
        let path = folder.join("project").join("colab.ipynb");
        let file = "{\r\n  \"nbformat\": 4,\r\n  \"nbformat_minor\": 0,\r\n  \"cells\": [\r\n    {\r\n      \"source\": [\r\n        \"a = 1\"\r\n      ],\r\n      \"cell_type\": \"markdown\",\r\n      \"metadata\": {}\r\n    }\r\n  ],\r\n  \"metadata\": {}\r\n}";
        std::fs::write(&path, file).unwrap();
        let hex = app(&mut window);
        hex.notebooks_open(&path);
        hex.notebooks_poll(1.0);
        assert!(!hex.notebooks_unsaved(), "opening changes nothing");
        assert!(hex.notebooks_save());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), file);

        let tab = hex.notebooks_state.open.as_ref().expect("is open").tab;
        hex.with_editor(|editor| {
            let document = editor.tab_by_id_mut(tab).expect("has its tab").document_mut();
            document.set_text(document.text().replace("a = 1", "a = 2"));
        });
        hex.notebooks_poll(1.0);
        assert!(hex.notebooks_unsaved());
        assert!(hex.notebooks_save());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), file.replace("a = 1", "a = 2"));
        drop(window);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn default_state_is_inert() {
        let state = NotebooksState::default();
        assert!(state.open.is_none() && state.kernel.is_none());
    }
}
