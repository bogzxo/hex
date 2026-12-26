//! Host integration for `crate::terminal` inside `HexApp`.
//!
//! Solely owns `src/app/terminal.rs`. Uses explicit `crate::` paths and the existing private
//! `HexApp` fields without editing `app.rs`, `panels.rs`, `commands.rs`, or `bridge.rs`.
//!
//! Per-instance state lives in [`TerminalState`] (cheap `Default`, no global state; add
//! `terminal_state: terminal::TerminalState` to `HexApp`).
//!
//! # Hooks for `app.rs`, menus and the palette (all `pub(super)` on `HexApp`)
//! - `terminal_handle_file_drop(point, paths) -> bool`: call for dropped files before opening
//!   the file; `true` means a terminal pane took the path (typed at its prompt, quoted for that
//!   shell). `terminal_file_drag_hover(Some(point), n)` / `(None, 0)` while files are held.
//! - `terminal_run_command(id)` for the palette, `terminal_find()`, `terminal_kill_active()`,
//!   `terminal_run_named("next_tab" | "previous_tab" | "rename_tab" | "previous_command" |
//!   "next_command" | ...)` for menu items and palette entries.
//! - `terminal_file_saved(path)` after a save, for the user's `keys.hor`.
//!
//! # Safety rules this module enforces
//! - No shell, WSL probe or child process exists until the user explicitly shows the terminal,
//!   opens a tab, splits a pane, picks a shell or runs a task (`TerminalState::user_shown`).
//! - A [`TaskPlan`] is only consumed by [`HexApp::terminal_run_pending_task`] /
//!   [`HexApp::terminal_run_task_plan`], which the host calls from an explicit user command.
//!   Plans from an untrusted workspace need a separate modal confirmation each time.
//! - Task commands run as one argv element of the chosen shell (`build_task_command`), with the
//!   task's own working folder; nothing project-supplied runs when a folder is merely opened.

mod old_plugins;

/// What a new `keys.hor` of the terminal begins with.
const KEYS_STARTER: &str = "\
// Keys over the terminal's own: a command by its name and the key it is on
// (\"\" for none), written like Ctrl+Shift+T. Delete or change the line below.

let keys = {
    find: \"Ctrl+F\",
};
";

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use glam::Vec2;
use horizon::layout::Style;
use horizon::prelude::*;
use horizon::ui::lists::TabStripView;
use horizon::ui::platform::{ConfirmAlertRequest, PlatformDialogs};
use horizon::ui::{Action, WidgetId};
use horizon_core::{Color, Rect};
use horizon_graphics::{Font, TextOptions};
use horizon_input::{Event, InputEvent, Key, MouseButton, Phase};
use horizon_terminal::intellisense::is_on_another_machine;
use horizon_terminal::problems::links::TerminalLink;
use horizon_terminal::split_tree::SplitOrientation;
use horizon_ui::{Cursor, EventCtx, Paint, Widget};

use super::panels::route_terminal_event;
use super::shell::ClipboardFor;
use crate::bridge::{AppAction, BottomTab};
use crate::dock::BOTTOM_ID;
use crate::search::normalize_path_key;
use crate::terminal::{
    ASK_AGENT_ACTION, Terminal, TerminalEvent, TerminalTabId, same_path, shell_kind_of,
};
use crate::theme::{TerminalMenu, build_terminal_menu};
use crate::tools::output::{OutputChannelId, OutputStream};
use crate::tools::catalog::locate_on_path;
use crate::tools::launch::ProgramCall;
use crate::tools::tasks::{HexTask, TaskGroup, TaskPlan, TaskTerminal, chain_command_line};
use crate::vcs::NameFor;

/// What the palette offers for the terminal in front, beside opening and splitting one.
pub(super) const TERMINAL_COMMANDS: &[(&str, &str)] = &[
    ("terminal.run_selection", "Terminal: Run Selected Text"),
    ("terminal.copy", "Terminal: Copy Selection"),
    ("terminal.paste", "Terminal: Paste"),
    ("terminal.select_all", "Terminal: Select All"),
    ("terminal.find", "Terminal: Find..."),
    ("terminal.find_next", "Terminal: Find Next"),
    ("terminal.find_previous", "Terminal: Find Previous"),
    ("terminal.clear", "Terminal: Clear"),
    ("terminal.split_down", "Terminal: Split Terminal Down"),
    ("terminal.close_pane", "Terminal: Close Pane"),
    ("terminal.close_tab", "Terminal: Kill Terminal"),
    ("terminal.next_tab", "Terminal: Next Terminal"),
    ("terminal.previous_tab", "Terminal: Previous Terminal"),
    ("terminal.rename_tab", "Terminal: Rename Terminal..."),
    ("terminal.toggle_zoom", "Terminal: Toggle Maximized Pane"),
    ("terminal.previous_command", "Terminal: Go to Previous Command"),
    ("terminal.next_command", "Terminal: Go to Next Command"),
    ("terminal.select_output", "Terminal: Select Output of Last Command"),
    ("terminal.copy_output", "Terminal: Copy Output of Last Command"),
    ("terminal.rerun", "Terminal: Run Last Command Again"),
    ("terminal.history_search", "Terminal: Search History..."),
    ("terminal.scroll_top", "Terminal: Scroll to Top"),
    ("terminal.scroll_bottom", "Terminal: Scroll to Bottom"),
];

/// Largest clipboard payload a terminal (OSC 52 / copy) may hand to the OS clipboard.
const MAX_CLIPBOARD_BYTES: usize = 1 << 20;
/// Longest URL that will be handed to the operating system.
const MAX_URL_LEN: usize = 2048;
/// Lines of captured task output echoed to the Output panel after a failed task.
const FAILED_TASK_TAIL_LINES: usize = 40;

/// A history line as one list row (control characters become spaces).
fn one_line(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

/// What a finished prompt answers.
#[derive(Debug, Clone)]
pub(super) enum PromptPurpose {
    /// Rename a terminal tab (empty text resets to the automatic title).
    Rename(TerminalTabId),
    /// Pick a shell profile; entries are profile ids in list order.
    Shell(Vec<String>),
    /// Rename the active pane of a tab (empty text resets it).
    RenamePane(TerminalTabId),
    /// Run a terminal command picked from the command list; entries are command names.
    Command(Vec<String>),
    /// Put a history line on the prompt; entries are the lines in list order.
    History(Vec<String>),
    /// Name a branch or a tag of a repository.
    Git(PathBuf, NameFor),
    /// The address of a repository to copy.
    Clone,
}

#[derive(Debug, Clone)]
enum PromptKind {
    Text { initial: String },
    Choice { items: Vec<String> },
}

#[derive(Debug, Clone)]
struct PromptRequest {
    purpose: PromptPurpose,
    title: String,
    message: String,
    kind: PromptKind,
}

struct PromptOverlay {
    widget: WidgetId,
    purpose: PromptPurpose,
    previous_focus: Option<WidgetId>,
}

/// A task started from the host and not yet reported finished.
#[derive(Debug, Clone)]
pub(super) struct TaskRun {
    pub(super) name: String,
}

/// Per-instance host state for terminal integration.
#[derive(Default)]
pub(super) struct TerminalState {
    /// The user explicitly showed/created/split a terminal at least once this run, so shells may
    /// start on later tab switches and pane splits. `false` keeps session-restored panels shell-less.
    pub(super) user_shown: bool,
    /// Text queued for the OS clipboard (flushed in [`HexApp::terminal_poll`]).
    pending_clipboard: Vec<String>,
    /// Pane count last seen per tab, to start shells in tabs/panes created by the dock's own buttons.
    seen_panes: HashMap<TerminalTabId, usize>,
    prompt: Option<PromptOverlay>,
    prompt_queue: VecDeque<PromptRequest>,
    /// Tasks started by the host keyed by `HexTask::tab_id()`.
    pub(super) running_tasks: HashMap<String, TaskRun>,
    /// Font size to return to at zoom 0.
    base_font_px: Option<f32>,
    /// Links are only opened by an explicit click; remembers the last refused one for the status line.
    last_refused_url: Option<String>,
    /// Plugins of the terminal, which Hex doesn't load any more, were looked for (once a start).
    looked_for_plugins: bool,
    /// The folders that are open, for the terminal to know which files are the user's.
    own_folders: Rc<RefCell<Vec<PathBuf>>>,
}

/// Whether Hex looks for a file that a program or a session names by itself. Another machine is only asked about what
/// lies in a folder that is open, since it can take long to answer.
pub(super) fn may_look_for(path: &str, own: &[PathBuf]) -> bool {
    let asked = Path::new(path);
    !is_on_another_machine(path)
        || own.iter().any(|folder| normalize_path_key(folder) == normalize_path_key(asked))
        || super::navigation::is_under(asked, own)
}

impl TerminalState {
    /// Tabs created for tasks never get an interactive shell started by the auto-start rule.
    fn note_tab(&mut self, tab: TerminalTabId, panes: usize) {
        self.seen_panes.insert(tab, panes);
    }
}

impl super::HexApp {
    /* ---------------------------------------------------------------------------------------- */
    /* Plumbing                                                                                 */
    /* ---------------------------------------------------------------------------------------- */

    /// Runs `f` against the mounted terminal dock, `None` before the UI is built.
    pub(super) fn terminal_with<R>(&mut self, f: impl FnOnce(&mut Terminal) -> R) -> Option<R> {
        let id = self.terminal_panel?;
        self.with_bottom_ui(|ui| ui.get_mut::<Terminal>(id).map(f))
            .flatten()
    }

    /// One-time wiring right after `build_ui` mounts the terminal: the settings, which were read before there was a
    /// terminal, file lookups for links and compiler diagnostics. Side-effect free (no shell, no probe).
    pub(super) fn terminal_after_build(&mut self) {
        let settings = self.settings.borrow().terminal.clone();
        self.preferences_apply_terminal(&settings, true, false);
        let folder = self.terminal_user_folder();
        let own = Rc::clone(&self.terminal_state.own_folders);
        self.terminal_with(|term| {
            term.set_shell_folder(folder);
            term.set_file_exists(move |path| may_look_for(path, &own.borrow()) && Path::new(path).is_file());
        });
        self.terminal_use_keys();
        // A folder that was opened before the panel existed has not reached it.
        self.terminal_sync_workspace();
    }

    /// Starts a shell when the user picks the Terminal tab with no existing terminal.
    pub(super) fn terminal_open_empty_tab(&mut self) -> bool {
        if !self
            .terminal_with(|term| term.tabs().is_empty())
            .unwrap_or(false)
        {
            return false;
        }
        self.tools_hide_bottom_widgets();
        self.terminal_show();
        true
    }

    /// The folder of the terminal's own user files (`keys.hor`), next to Hex's data.
    fn terminal_user_folder(&self) -> Option<PathBuf> {
        let data = super::session::rust_hex_data_dir();
        #[cfg(test)]
        let data = self.test_data_dir.clone().or(data);
        data.map(|dir| dir.join("terminal"))
    }

    /// `keys.hor` of the user's, made with a starter comment when there is none (`open_keys`).
    fn terminal_user_keys_file(&mut self) -> Option<PathBuf> {
        let folder = self.terminal_user_folder()?;
        let path = folder.join("keys.hor");
        if !path.exists() {
            std::fs::create_dir_all(&folder).ok()?;
            std::fs::write(&path, KEYS_STARTER).ok()?;
        }
        Some(path)
    }

    /// Reads Hex's default keys and the user's `keys.hor` over them. In Dusk the keys that are for
    /// Dusk alone come last. A file that isn't there is skipped.
    pub(super) fn terminal_use_keys(&mut self) {
        let mut files: Vec<PathBuf> =
            self.terminal_user_folder().map(|folder| folder.join("keys.hor")).into_iter().collect();
        if self.dusk_active() {
            files.extend(Self::dusk_keys_file());
        }
        self.terminal_with(|term| {
            if term.keys_files() != files {
                term.set_keys_files(files);
            }
        });
    }

    /// A save wrote `path`: when it is a file of the terminal's keys, they are read again.
    pub(super) fn terminal_file_saved(&mut self, path: &Path) {
        self.terminal_with(|term| {
            if term.keys_files().iter().any(|file| same_path(&file.to_string_lossy(), &path.to_string_lossy())) {
                term.reload_keys();
            }
        });
    }

    /// Says once that plugins of the terminal, which somebody has in their folder, don't run any
    /// more. The folder stays as it is.
    fn terminal_tell_about_plugins(&mut self) {
        if std::mem::replace(&mut self.terminal_state.looked_for_plugins, true) {
            return;
        }
        let news = super::session::rust_hex_data_dir().and_then(|data| old_plugins::news(&data));
        if let Some(news) = news {
            let guide = AppAction::RunCommand(super::hidl_project::EXTENSIONS_GUIDE.to_owned());
            let open = super::shell::NoticeAction::new("Writing an Extension", guide);
            self.shell_notify(super::shell::NoticeSeverity::Warning, news, vec![open]);
        }
    }

    /// Tells the terminal the folder that is open (where a shell starts) — replaces the inline `set_workspace_root` blocks after a folder opens.
    pub(super) fn terminal_sync_workspace(&mut self) {
        let folders = self.workspace_folders();
        let first = folders.first().map(|p| p.to_string_lossy().into_owned());
        self.terminal_state.own_folders.replace(folders);
        self.terminal_with(|term| term.set_workspace_root(first));
    }

    /// Tells the terminal which file the editor shows (where a shell can start).
    pub(super) fn terminal_sync_active_file(&mut self) {
        let dir = self
            .editor
            .active_path()
            .and_then(Path::parent)
            .map(|p| p.to_string_lossy().into_owned());
        self.terminal_with(|term| term.set_active_file_dir(dir));
    }

    /// Discovers installed shells (read-only; the only process is a bounded `wsl.exe -l -q` that Horizon's profile
    /// discovery starts once in the background, and until it has answered each terminal action looks again).
    fn terminal_ensure_profiles(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        self.terminal_with(|term| {
            if term.wants_profiles() {
                term.discover_machine_profiles(true);
            }
        });
    }

    /// Makes the Terminal bottom tab visible and focused (no shell started here).
    pub(super) fn terminal_reveal(&mut self) {
        self.tools_hide_bottom_widgets();
        self.bottom_tab = BottomTab::Terminal;
        self.bottom_visible = true;
        self.dock.set_tool_panel_visible(BOTTOM_ID, true);
        let tabs = self.bottom_tabs;
        self.with_bottom_ui(|pane_ui| {
            if let Some(strip) = tabs.and_then(|id| pane_ui.get_mut::<TabStripView>(id))
                && let Some(pos) = BottomTab::ALL
                    .iter()
                    .position(|t| *t == BottomTab::Terminal)
            {
                strip.strip.set_active(pos);
            }
        });
        self.sync_bottom_visibility();
        self.terminal_take_keyboard();
        self.layout_dirty = true;
    }

    /// Gives the keyboard to the terminal: the bottom pane of the workbench, then the terminal in
    /// it. Without the first the keys keep going to the editor in the centre.
    pub(super) fn terminal_take_keyboard(&mut self) {
        let term = self.terminal_panel;
        self.dock.focus_tool_panel(BOTTOM_ID);
        if let Some(host) = self.workbench_host {
            if let Some(wb) = self.ui.get_mut::<crate::dock::DockWorkbenchHost>(host) {
                wb.focus_pane(BOTTOM_ID);
            }
            self.ui.set_keyboard_focus(Some(host));
        }
        self.with_bottom_ui(|pane_ui| pane_ui.set_keyboard_focus(term));
    }

    fn terminal_is_focused(&mut self) -> bool {
        let term = self.terminal_panel;
        self.with_bottom_ui(|pane_ui| term.is_some() && pane_ui.focused() == term)
            .unwrap_or(false)
    }

    /* ---------------------------------------------------------------------------------------- */
    /* Show / new / split / shell selection (explicit user actions)                             */
    /* ---------------------------------------------------------------------------------------- */

    /// `AppAction::ToggleOrFocusTerminal`: hides the panel when the terminal is already the
    /// visible bottom tab, otherwise shows it and starts a shell if none is running.
    pub(super) fn terminal_toggle_or_focus(&mut self) {
        if self.terminal_visible() {
            self.bottom_visible = false;
            self.dock.set_tool_panel_visible(BOTTOM_ID, false);
            self.sync_bottom_visibility();
            self.focus_editor_slot();
            self.layout_dirty = true;
            return;
        }
        self.terminal_show();
    }

    /// Reveals the terminal, opening a first tab when none exists and starting a shell in the
    /// active pane when it has none yet. This is the explicit "show terminal" action.
    pub(super) fn terminal_show(&mut self) {
        self.terminal_state.user_shown = true;
        self.terminal_ensure_profiles();
        self.terminal_tell_about_plugins();
        self.terminal_sync_active_file();
        self.terminal_reveal();
        let empty = self
            .terminal_with(|term| term.tab_count() == 0)
            .unwrap_or(false);
        if empty {
            self.terminal_new_tab(None);
        } else {
            self.terminal_start_active_shell(None);
        }
    }

    /// `AppAction::NewTerminal` (and the shell picker): opens a tab with `profile` (id or name,
    /// `None` for the usual shell) and starts it in the configured start directory.
    pub(super) fn terminal_new_tab(&mut self, profile: Option<String>) {
        // The shells are looked for by the terminal, so it has to be there.
        self.ensure_bottom_mounted();
        self.terminal_state.user_shown = true;
        self.terminal_ensure_profiles();
        self.terminal_sync_active_file();
        self.terminal_reveal();
        let name = profile.as_deref();
        let outcome = self.terminal_with(|term| {
            let chosen = name.and_then(|n| term.profile_called(n)).cloned();
            let cwd = term.resolve_cwd(None, None);
            let id = term.open_tab(chosen.as_ref(), cwd.as_deref(), false);
            let panes = term.tab(id).map_or(1, |t| t.pane_count());
            let started = start_in_tab(term, id, chosen, cwd);
            (id, panes, started)
        });
        let Some((id, panes, started)) = outcome else {
            return;
        };
        self.terminal_state.note_tab(id, panes);
        if let Err(message) = started {
            self.set_status(message, true);
        }
    }

    /// Splits the active terminal pane and starts a shell in the new pane (opens a first tab
    /// instead when the terminal has none).
    pub(super) fn terminal_split(&mut self, orientation: SplitOrientation) {
        self.terminal_state.user_shown = true;
        self.terminal_ensure_profiles();
        self.terminal_reveal();
        let empty = self
            .terminal_with(|term| term.tab_count() == 0)
            .unwrap_or(true);
        if empty {
            self.terminal_new_tab(None);
            return;
        }
        let outcome = self.terminal_with(|term| {
            let added = term.split_active(orientation).is_some();
            let tab = term.active_tab_id();
            let panes = term.active_tab().map_or(1, |t| t.pane_count());
            let started = if added {
                start_active(term, None, None)
            } else {
                Ok(())
            };
            (tab, panes, started)
        });
        let Some((tab, panes, started)) = outcome else {
            return;
        };
        if let Some(tab) = tab {
            self.terminal_state.note_tab(tab, panes);
        }
        if let Err(message) = started {
            self.set_status(message, true);
        }
    }

    /// Starts a shell in the active pane unless one is already attached.
    fn terminal_start_active_shell(&mut self, profile: Option<&str>) {
        let started = self.terminal_with(|term| {
            let chosen = profile.and_then(|n| term.profile_called(n)).cloned();
            let result = start_active(term, chosen, None);
            let tab = term.active_tab_id();
            let panes = term.active_tab().map_or(1, |t| t.pane_count());
            (tab, panes, result)
        });
        if let Some((tab, panes, result)) = started {
            if let Some(tab) = tab {
                self.terminal_state.note_tab(tab, panes);
            }
            if let Err(message) = result {
                self.set_status(message, true);
            }
        }
    }

    /// Opens a modal list of installed shells; the pick opens a new tab with that shell.
    pub(super) fn terminal_choose_shell(&mut self) {
        self.terminal_state.user_shown = true;
        self.terminal_ensure_profiles();
        let listed = self
            .terminal_with(|term| {
                term.profiles()
                    .menu()
                    .into_iter()
                    .map(|entry| (entry.id, entry.label))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        if listed.is_empty() {
            self.set_status("No shells were found on this machine", true);
            return;
        }
        let (ids, labels): (Vec<String>, Vec<String>) = listed.into_iter().unzip();
        self.terminal_open_prompt(PromptRequest {
            purpose: PromptPurpose::Shell(ids),
            title: "Select Shell".to_owned(),
            message: "Open a new terminal with:".to_owned(),
            kind: PromptKind::Choice { items: labels },
        });
    }

    /// Moves keyboard focus between the editor and the terminal (`hex_terminal_focus`).
    pub(super) fn terminal_toggle_focus(&mut self) {
        if self.terminal_visible() && self.terminal_is_focused() {
            self.focus_editor_slot();
        } else {
            self.terminal_show();
        }
    }

    /// Closes every terminal tab and its PTY (call on exit; `Terminal` also does this on drop).
    pub(super) fn terminal_shutdown(&mut self) {
        self.terminal_with(Terminal::close_all_tabs);
        self.terminal_state.seen_panes.clear();
    }

    /// Types `text` into the active terminal (e.g. a dropped path); `true` when it was delivered.
    pub(super) fn terminal_type_text(&mut self, text: &str) -> bool {
        self.terminal_with(|term| term.type_text(text))
            .unwrap_or(false)
    }

    fn terminal_visible(&self) -> bool {
        self.bottom_visible && self.bottom_tab == BottomTab::Terminal && self.tools_state.panel_ids.in_front.is_none()
    }

    /// Files dropped on the window at `point` (UI space, the same as the terminal's pane
    /// bounds): over a terminal pane their paths are typed at that shell's prompt quoted the way the
    /// shell quotes them (never run) and the pane gets the keyboard, as in C# Dusk's `TakeFileDrop`.
    /// Returns `true` when the drop landed on a pane and was taken (the caller must then not
    /// open the file); `false` leaves it to the caller (open in the editor).
    pub(super) fn terminal_handle_file_drop(&mut self, point: Vec2, paths: &[PathBuf]) -> bool {
        if !self.terminal_visible() {
            return false;
        }
        let outcome = self
            .terminal_with(|term| term.handle_file_drop(point, paths))
            .flatten();
        match outcome {
            None => false,
            Some(true) => {
                self.terminal_state.user_shown = true;
                self.terminal_take_keyboard();
                true
            }
            Some(false) => {
                self.set_status(
                    "Nothing was typed: the shell has ended or the path cannot be typed safely",
                    true,
                );
                true
            }
        }
    }

    /// Files are held over the window at `point` (`files` of them): the terminal pane under it
    /// says what letting go would do. Call with `None` / `0` when the drag leaves or ends.
    pub(super) fn terminal_file_drag_hover(&mut self, point: Option<Vec2>, files: usize) {
        let point = point.filter(|_| self.terminal_visible());
        self.terminal_with(|term| term.update_drag_hover(point, files));
    }

    /// Find in the active terminal pane (`terminal.find`, `Ctrl+F` while it has focus): the
    /// terminal is shown with the find bar open and the keyboard in it. `Escape` closes the bar
    /// and leaves the keyboard in the pane; `Enter`/`F3` and `Shift+Enter`/`Shift+F3` step.
    pub(super) fn terminal_find(&mut self) {
        self.terminal_show();
        self.terminal_with(Terminal::begin_find);
    }

    /// Runs the selected text in a shell, or the line with the caret when nothing is selected. The keyboard stays in the
    /// code, for the next lines.
    fn terminal_run_selection(&mut self) {
        let text = self.with_mounted_editor(|code| {
            let selected = code.document().selected_text_of_every();
            if selected.is_empty() { code.document().line_at(code.caret_position().line).to_owned() } else { selected }
        });
        let Some(text) = text.filter(|text| !text.trim().is_empty()) else {
            self.set_status("There is nothing to run here", false);
            return;
        };
        let only_tasks = self.terminal_with(|term| term.tab_count() > 0 && !term.show_a_shell()).unwrap_or(false);
        if only_tasks {
            self.terminal_new_tab(None);
        } else {
            self.terminal_show();
        }
        if let Some(Err(why)) = self.terminal_with(|term| term.run_text(&text)) {
            self.set_status(why, false);
        }
        self.focus_editor_slot();
    }

    /// Runs an entry of [`TERMINAL_COMMANDS`]. Returns whether `id` was one of them.
    pub(super) fn terminal_run_command(&mut self, id: &str) -> bool {
        if !TERMINAL_COMMANDS.iter().any(|(known, _)| *known == id) {
            return false;
        }
        let name = id.trim_start_matches("terminal.");
        match name {
            "find" => {
                self.terminal_find();
                return true;
            }
            "run_selection" => {
                self.terminal_run_selection();
                return true;
            }
            _ => {}
        }
        if self.terminal_with(|term| term.active_tab().is_none()).unwrap_or(true) {
            self.set_status("No terminal is open", false);
            return true;
        }
        self.terminal_show();
        if name == "paste" {
            if let Some(tab) = self.terminal_with(|term| term.active_tab_id()).flatten() {
                self.shell_ask_clipboard(ClipboardFor::Terminal(tab));
            }
            return true;
        }
        if !self.terminal_run_named(name) {
            let said = match name {
                "copy" => "Nothing is selected in the terminal",
                "find_next" | "find_previous" => "Nothing found in the terminal",
                "next_tab" | "previous_tab" => "There is only this one terminal",
                "previous_command" | "next_command" | "select_output" | "copy_output" | "rerun" => {
                    "No command to go to, or this shell doesn't tell where its commands begin"
                }
                _ => "The terminal can't do that now",
            };
            self.set_status(said, false);
        }
        true
    }

    fn terminal_open_menu(&mut self, at: Vec2, of_tab: bool) {
        let keybindings = std::rc::Rc::clone(&self.keybindings);
        let menu = self.terminal_with(|term| {
            let pane = (!of_tab).then(|| TerminalMenu {
                has_selection: term.active_pane().is_some_and(|pane| pane.has_selection()),
                is_split: term.active_tab().is_some_and(|tab| tab.pane_count() > 1),
            });
            let keybindings = keybindings.borrow();
            build_terminal_menu(pane, &|id| {
                // The terminal has the first word on a key while the keyboard is in it.
                let own = match id {
                    "terminal.paste" => "Ctrl+Shift+V",
                    "terminal.split" => term.key_of("split_right"),
                    "terminal.new" => term.key_of("new_tab"),
                    _ => term.key_of(id.trim_start_matches("terminal.")),
                };
                if own.is_empty() { keybindings.shortcut_of(id).unwrap_or_default().to_owned() } else { own.to_owned() }
            })
        });
        if let Some((model, actions)) = menu {
            self.shell_open_terminal_menu_at(at, model, actions);
        }
    }

    /// Runs a terminal command by its name (`next_tab`, `previous_command`, `rename_tab`, ...),
    /// for menu items and palette entries.
    pub(super) fn terminal_run_named(&mut self, name: &str) -> bool {
        self.terminal_with(|term| term.run_command(name))
            .unwrap_or(false)
    }

    /// Kills the active terminal tab and the shell in it (C# tab menu "Kill").
    pub(super) fn terminal_kill_active(&mut self) -> bool {
        self.terminal_with(Terminal::close_active_tab)
            .unwrap_or(false)
    }

    /* ---------------------------------------------------------------------------------------- */
    /* Tasks                                                                                    */
    /* ---------------------------------------------------------------------------------------- */

    /// Consumes the plan prepared by `tools_run_build_task` (explicit user command) and runs it.
    /// Returns `true` when a task process was started.
    pub(super) fn terminal_run_pending_task(&mut self) -> bool {
        match self.tools_take_pending_task_plan() {
            Some(plan) => self.terminal_run_task_plan(plan),
            None => false,
        }
    }

    /// Resolves the default task of `group` and runs it in the terminal (`hex_run_to_terminal`).
    pub(super) fn terminal_run_group(&mut self, group: TaskGroup) -> bool {
        let active = self.editor.active_path().map(Path::to_path_buf);
        match self
            .tools
            .plan_default_task(&group, active.as_deref(), cfg!(windows))
        {
            Ok(Some(plan)) => self.terminal_run_task_plan(plan),
            Ok(None) => {
                self.set_status(
                    format!("No {} task found in tasks.hor", group.as_str()),
                    false,
                );
                false
            }
            Err(err) => {
                self.set_status(err, true);
                false
            }
        }
    }

    /// Runs `plan` as a direct child process in its own terminal tab: shell-correct argv,
    /// the task's working folder, live output, exit code and problem parsing.
    /// Never called for a folder that was only opened; the caller is an explicit user action.
    pub(super) fn terminal_run_task_plan(&mut self, plan: TaskPlan) -> bool {
        self.terminal_start_task_plan(plan, Runner::Usual, false)
    }

    /// Runs `plan` without asking about workspace trust: for a file of the user's own from outside
    /// the workspace, where pressing Run was the consent (`RunPlan::consented`).
    pub(super) fn terminal_run_consented_plan(&mut self, plan: TaskPlan) -> bool {
        self.terminal_start_task_plan(plan, Runner::Usual, true)
    }

    /// Runs commands that Hex wrote itself. They are quoted for PowerShell on Windows and for `sh` elsewhere, so that
    /// is what reads them, whatever the usual profile is.
    pub(super) fn terminal_run_own_plan(&mut self, plan: TaskPlan, consented: bool) -> bool {
        self.terminal_start_task_plan(plan, Runner::System, consented)
    }

    /// Runs one program in a tab of its own without a shell, so the usual profile doesn't matter. `consented` as for
    /// [`Self::terminal_run_consented_plan`].
    pub(super) fn terminal_run_program(
        &mut self,
        name: String,
        run: ProgramRun,
        folder: PathBuf,
        tab: &str,
        consented: bool,
    ) -> bool {
        let task = HexTask {
            name,
            command: run.call.line(cfg!(windows)),
            folder: String::new(),
            group: TaskGroup::Custom("debug".to_owned()),
            is_default: false,
            depends_on: String::new(),
            terminal: TaskTerminal::default(),
            root: folder.clone(),
        };
        let plan = TaskPlan {
            command_line: task.command.clone(),
            chain: vec![task.clone()],
            root_task: task,
            tab_id: tab.to_owned(),
            working_folder: folder,
        };
        self.terminal_start_task_plan(plan, Runner::Program(run), consented)
    }

    /// Whether tasks run in PowerShell, so a command can be quoted for the shell that reads it.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn terminal_tasks_use_powershell(&mut self) -> bool {
        self.terminal_ensure_profiles();
        self.terminal_with(|term| {
            let profile = term
                .usual_profile()
                .cloned()
                .unwrap_or_else(default_task_shell);
            shell_kind_of(&profile) == "powershell"
        })
        .unwrap_or(cfg!(windows))
    }

    #[cfg(target_arch = "wasm32")]
    pub(super) fn terminal_tasks_use_powershell(&mut self) -> bool {
        false
    }

    fn terminal_start_task_plan(&mut self, plan: TaskPlan, runner: Runner, consented: bool) -> bool {
        let name = plan.root_task.name.clone();
        let key = plan.tab_id.clone();
        let folder = plan.working_folder.clone();

        if plan.command_line.trim().is_empty() {
            self.set_status(format!("Task '{name}' has no command"), true);
            return false;
        }
        if !folder.is_dir() {
            self.set_status(
                format!("Task '{name}': folder {} does not exist", folder.display()),
                true,
            );
            return false;
        }
        let running = self
            .terminal_with(|term| term.task_running(&key))
            .unwrap_or(false);
        if running {
            self.set_status(format!("Task '{name}' is already running"), false);
            return false;
        }

        let trusted = consented || self.tools.is_workspace_trusted();
        if !trusted {
            let request = ConfirmAlertRequest::new(
                "Run task from an untrusted workspace?",
                format!(
                    "Task: {name}\nFolder: {}\nCommand: {}\n\nThis workspace is not trusted. \
                     Only run commands you understand.",
                    folder.display(),
                    plan.command_line.trim()
                ),
            )
            .with_labels("Run Task", "Cancel")
            .critical(true);
            if !PlatformDialogs::confirm_alert(&request) {
                self.set_status(format!("Task '{name}' was not run"), false);
                return false;
            }
        }

        self.terminal_state.user_shown = true;
        self.terminal_ensure_profiles();
        self.terminal_reveal();

        let folder_text = folder.to_string_lossy().into_owned();
        let chain = plan.chain.clone();
        let task_key = key.clone();
        let task_name = name.clone();
        let launched = self.terminal_with(move |term| {
            launch_task(term, &task_key, task_name, &folder_text, &chain, runner)
        });
        let Some((tab, panes, command, result)) = launched else {
            self.set_status("The terminal is not available", true);
            return false;
        };
        self.terminal_state.note_tab(tab, panes);

        match result {
            Ok(()) => {
                self.terminal_problems.clear();
                self.diagnostics_dirty = true;
                self.tools.tasks.record_start(key.clone());
                self.terminal_state
                    .running_tasks
                    .insert(key, TaskRun { name: name.clone() });
                self.tools.output.set_active_channel(OutputChannelId::Tasks);
                self.terminal_log(
                    format!("Running task '{name}' in {}: {command}", folder.display()),
                    OutputStream::System,
                    false,
                );
                self.set_status(format!("Running task '{name}'…"), false);
                true
            }
            Err(message) => {
                self.terminal_log(
                    format!("Task '{name}' could not start: {message}"),
                    OutputStream::Stderr,
                    true,
                );
                self.set_status(format!("Task '{name}' could not start: {message}"), true);
                false
            }
        }
    }

    /// Kills every task started from the host (closes its PTY) and reports it cancelled.
    /// Returns how many tasks were cancelled.
    pub(super) fn terminal_cancel_tasks(&mut self) -> usize {
        let keys: Vec<String> = self.terminal_state.running_tasks.keys().cloned().collect();
        let mut cancelled = 0;
        for key in keys {
            let done = self
                .terminal_with(|term| term.cancel_task(&key))
                .unwrap_or(false);
            if done {
                cancelled += 1;
            } else {
                // The tab or watch is gone: nothing can finish this task any more.
                self.terminal_task_finished(Some(key), -1, String::new());
            }
        }
        if cancelled == 0 && self.terminal_state.running_tasks.is_empty() {
            self.set_status("No task is running", false);
        }
        cancelled
    }

    fn terminal_task_finished(&mut self, key: Option<String>, code: i32, output: String) {
        let run = key
            .as_ref()
            .and_then(|k| self.terminal_state.running_tasks.remove(k));
        if let Some(key) = &key {
            self.tools.tasks.record_exit(key.clone(), code);
        }
        self.tools_task_output_finished(&output, code);
        if key.as_deref() == Some(super::guidance::INSTALL_TAB) {
            self.guidance_install_finished();
        }
        if let Some(key) = &key {
            self.debug_task_finished(key, code);
        }
        let name = run.map(|r| r.name);
        let (line, is_error) = match (&name, code) {
            (Some(n), 0) => (format!("Task '{n}' finished successfully"), false),
            (Some(n), -1) => (
                format!("Task '{n}' was cancelled or ended abnormally"),
                true,
            ),
            (Some(n), c) => (format!("Task '{n}' failed with exit code {c}"), true),
            (None, c) => (format!("Task exited with code {c}"), c != 0),
        };
        self.terminal_log(
            line.clone(),
            if is_error {
                OutputStream::Stderr
            } else {
                OutputStream::System
            },
            is_error,
        );
        if is_error {
            let tail: Vec<&str> = output
                .lines()
                .rev()
                .filter(|l| !l.trim().is_empty())
                .take(FAILED_TASK_TAIL_LINES)
                .collect();
            for text in tail.into_iter().rev() {
                self.terminal_log(text.to_owned(), OutputStream::Stdout, false);
            }
        }
        self.set_status(line, is_error);
        if is_error && !self.terminal_problems.is_empty() {
            self.queue
                .push(AppAction::RevealBottomTab(BottomTab::Problems));
        }
    }

    fn terminal_log(&mut self, text: String, stream: OutputStream, is_error: bool) {
        self.tools
            .output
            .append_line(OutputChannelId::Tasks, text, stream, is_error);
        self.tools_state.output_panel_dirty = true;
    }

    /* ---------------------------------------------------------------------------------------- */
    /* Events                                                                                   */
    /* ---------------------------------------------------------------------------------------- */

    /// Per-frame terminal pump. Call once per `update` after `poll_background_modules`
    /// (it replaces step "5. Terminal events"): drains terminal events, flushes the clipboard,
    /// starts shells for tabs/panes the user created with the dock's own buttons and opens
    /// queued prompts.
    pub(super) fn terminal_poll(&mut self, c: &mut SceneContext<'_>) {
        for text in std::mem::take(&mut self.terminal_state.pending_clipboard) {
            c.commands.copy_text(text);
        }

        let events = self
            .terminal_with(Terminal::take_events)
            .unwrap_or_default();
        if !events.is_empty() {
            self.terminal_route_events(events);
        }

        self.terminal_autostart_shells();
    }

    /// Shows the next question that waited for a list to close. Every frame, whether there is a terminal or not, since git asks for
    /// names in the same card.
    pub(super) fn terminal_next_prompt(&mut self) {
        if !self.terminal_prompt_must_wait()
            && let Some(next) = self.terminal_state.prompt_queue.pop_front()
        {
            self.terminal_open_prompt(next);
        }
    }

    /// Whether another question or a list has the keyboard now. `palette` says it as of the last frame until this one has begun, and
    /// what is chosen from a list often asks something in between.
    fn terminal_prompt_must_wait(&self) -> bool {
        self.terminal_state.prompt.is_some() || self.nav_picker_open() || self.shell_command_palette_open() || self.dawn_picker_open()
    }

    /// After the user explicitly used the terminal, tabs and splits created with the dock's own
    /// `+` / `Split` buttons get a shell as soon as they become active. Panels restored from a
    /// session stay shell-less until the user shows the terminal.
    fn terminal_autostart_shells(&mut self) {
        if !self.terminal_state.user_shown
            || !self.bottom_visible
            || self.bottom_tab != BottomTab::Terminal
        {
            return;
        }
        let active = self
            .terminal_with(|term| term.active_tab().map(|t| (t.id, t.pane_count())))
            .flatten();
        let needs = active.filter(|(tab, panes)| {
            self.terminal_state
                .seen_panes
                .get(tab)
                .is_none_or(|seen| panes > seen)
        });
        if let Some((tab, panes)) = needs {
            self.terminal_state.note_tab(tab, panes);
            self.terminal_ensure_profiles();
            self.terminal_start_active_shell(None);
        }
    }

    /// Routes `Action::Custom("terminal.*")` strings emitted by the terminal widget
    /// (OSC 8 links, smart-block buttons, bell, title, pane close, exit).
    pub(super) fn terminal_handle_actions(&mut self, raw: Vec<String>) {
        let mut events = Vec::new();
        for action in raw {
            if action == "terminal.new-tab" {
                self.terminal_open_empty_tab();
                continue;
            }
            if let Some(Some(event)) = self.terminal_with(|term| term.handle_action(&action)) {
                events.push(event);
            }
        }
        if !events.is_empty() {
            self.terminal_route_events(events);
        }
    }

    /// Turns terminal events into host effects: diagnostics, navigation, prompts, clipboard,
    /// task results, status messages and Hex shell commands.
    pub(super) fn terminal_route_events(&mut self, events: Vec<TerminalEvent>) {
        let mut routed: Vec<AppAction> = Vec::new();
        for event in events {
            match event {
                TerminalEvent::Problem(mut problem) => {
                    let raw = Path::new(&problem.path);
                    if !raw.is_absolute()
                        && let Some(root) = self.primary_root()
                    {
                        let joined = root.join(raw);
                        problem.path = joined.to_string_lossy().into_owned();
                    }
                    route_terminal_event(
                        TerminalEvent::Problem(problem),
                        &mut routed,
                        &mut self.terminal_problems,
                        &mut self.diagnostics_dirty,
                    );
                }
                TerminalEvent::ProblemsCleared | TerminalEvent::StatusMessage { .. } => {
                    route_terminal_event(
                        event,
                        &mut routed,
                        &mut self.terminal_problems,
                        &mut self.diagnostics_dirty,
                    );
                }
                TerminalEvent::FileLinkRequested(link) => {
                    if let Some(action) = self.terminal_file_link_action(&link) {
                        routed.push(action);
                    }
                }
                TerminalEvent::LinkRequested { target } => self.terminal_open_url(&target),
                TerminalEvent::TaskFinished {
                    key, code, output, ..
                } => self.terminal_task_finished(key, code, output),
                TerminalEvent::ClipboardWrite(text) => {
                    if text.len() <= MAX_CLIPBOARD_BYTES {
                        self.terminal_state.pending_clipboard.push(text);
                    } else {
                        self.set_status(
                            "Terminal clipboard write was too large and was dropped",
                            true,
                        );
                    }
                }
                TerminalEvent::PaletteRequested => routed.push(AppAction::ToggleCommandPalette),
                TerminalEvent::SettingsRequested => routed.push(AppAction::OpenSettings),
                TerminalEvent::RenameRequested { tab, current } => {
                    self.terminal_open_prompt(PromptRequest {
                        purpose: PromptPurpose::Rename(tab),
                        title: "Rename Terminal".to_owned(),
                        message: "Tab name (empty for automatic):".to_owned(),
                        kind: PromptKind::Text { initial: current },
                    });
                }
                TerminalEvent::CommandTriggered { name } => {
                    self.terminal_host_command(&name, &mut routed);
                }
                TerminalEvent::TransportError { message, .. } => {
                    self.set_status(format!("Terminal: {message}"), true);
                }
                TerminalEvent::RestartRequested { tab } => self.terminal_restart_shell(tab),
                TerminalEvent::PasteRequested { tab } => self.shell_ask_clipboard(ClipboardFor::Terminal(tab)),
                TerminalEvent::PasteOfLines { tab, text } => self.terminal_ask_about_lines(tab, &text),
                TerminalEvent::ZoomRequested { steps } => self.terminal_zoom(steps),
                TerminalEvent::TabClosed { tab } => {
                    self.terminal_state.seen_panes.remove(&tab);
                }
                TerminalEvent::MenuRequested { at, of_tab } => self.terminal_open_menu(at, of_tab),
                TerminalEvent::RenamePaneRequested { tab, current } => {
                    self.terminal_open_prompt(PromptRequest {
                        purpose: PromptPurpose::RenamePane(tab),
                        title: "Rename Pane".to_owned(),
                        message: "Pane name (empty for automatic):".to_owned(),
                        kind: PromptKind::Text { initial: current },
                    });
                }
                TerminalEvent::ChooseShellRequested => self.terminal_choose_shell(),
                TerminalEvent::CommandListRequested { entries } => {
                    let (names, labels): (Vec<String>, Vec<String>) = entries.into_iter().unzip();
                    if !names.is_empty() {
                        self.terminal_open_prompt(PromptRequest {
                            purpose: PromptPurpose::Command(names),
                            title: "Terminal Commands".to_owned(),
                            message: "Run:".to_owned(),
                            kind: PromptKind::Choice { items: labels },
                        });
                    }
                }
                TerminalEvent::HistorySearchRequested { lines } => {
                    if lines.is_empty() {
                        self.set_status("The terminal history is empty", false);
                    } else {
                        let items = lines.iter().map(|l| one_line(l)).collect();
                        self.terminal_open_prompt(PromptRequest {
                            purpose: PromptPurpose::History(lines),
                            title: "Search History".to_owned(),
                            message: "Put on the prompt:".to_owned(),
                            kind: PromptKind::Choice { items },
                        });
                    }
                }
                TerminalEvent::OpenKeysRequested => {
                    if let Some(path) = self.terminal_user_keys_file() {
                        routed.push(AppAction::OpenFile(path));
                    } else {
                        self.set_status("No folder is available for the terminal's keys.hor", true);
                    }
                }
                TerminalEvent::Unavailable { command } => {
                    self.set_status(
                        format!("Terminal command '{command}' is not available in Hex yet"),
                        false,
                    );
                }
                TerminalEvent::BlockAction { tab, action } => {
                    self.terminal_block_action(tab, &action);
                }
                TerminalEvent::BlockOpen { path, line, column } => {
                    let mut path = PathBuf::from(path);
                    if path.is_relative()
                        && let Some(root) = self.primary_root()
                    {
                        path = root.join(path);
                    }
                    if path.is_file() {
                        routed.push(AppAction::OpenFileAt { path, line, column });
                    } else {
                        self.set_status(format!("{} was not found", path.display()), true);
                    }
                }
                TerminalEvent::SessionDirty => self.session_on_terminal_session_dirty(),
                TerminalEvent::Bell { .. }
                | TerminalEvent::TitleChanged { .. }
                | TerminalEvent::HostRequest { .. } => {}
            }
        }
        self.queue.extend(routed);
    }

    /// A button of a command block: the pane's own ones carry the block's row after a colon.
    fn terminal_block_action(&mut self, tab: TerminalTabId, action: &str) {
        let (name, row) = match action.split_once(':') {
            Some((name, row)) => (name, row.parse().ok()),
            None => (action, None),
        };
        match name {
            ASK_AGENT_ACTION => {
                let report = self
                    .terminal_with(|term| term.failure_report(tab, row))
                    .flatten();
                match report {
                    Some(report) => self.agentic_ask(report),
                    None => self.set_status("That command is no longer in the terminal", true),
                }
            }
            "rerun" => {
                if let Some(row) = row {
                    self.terminal_with(|term| term.rerun_block(tab, row));
                }
            }
            _ => {}
        }
    }

    /// A file of the workspace was written: the commands set to run on save are typed again.
    pub(super) fn terminal_rerun_on_save(&mut self, path: &Path) {
        if !self
            .workspace_folders()
            .iter()
            .any(|folder| path.starts_with(folder))
        {
            return;
        }
        let Some((typed, waiting)) = self.terminal_with(Terminal::rerun_saved_blocks) else {
            return;
        };
        if typed == 0 && waiting > 0 {
            self.set_status("Rerun on save waits for an empty terminal prompt", false);
        }
    }

    /// Maps Hex-owned terminal shortcuts (`register_hex_commands`) onto app actions.
    fn terminal_host_command(&mut self, name: &str, routed: &mut Vec<AppAction>) {
        match name {
            "hex_panel" => routed.push(AppAction::ToggleBottomPanel),
            "hex_terminal" => routed.push(AppAction::ToggleOrFocusTerminal),
            "hex_next_part" => routed.push(AppAction::RunCommand("view.focus_next_part".to_owned())),
            "hex_previous_part" => routed.push(AppAction::RunCommand("view.focus_previous_part".to_owned())),
            "hex_terminal_focus" => self.terminal_toggle_focus(),
            "hex_new_terminal" => routed.push(AppAction::NewTerminal),
            "hex_run" => routed.push(AppAction::RunCommand("debug.continue".to_owned())),
            "hex_stop" => routed.push(AppAction::RunCommand("debug.stop".to_owned())),
            "hex_run_to_terminal" => {
                self.terminal_run_group(TaskGroup::Run);
            }
            _ => {}
        }
    }

    /// Resolves a clicked file link to an editor location (relative paths are resolved against
    /// the terminal's folder, then the workspace root). Only existing files open.
    fn terminal_file_link_action(&mut self, link: &TerminalLink) -> Option<AppAction> {
        let Some(file) = link.file.as_deref() else {
            self.terminal_open_url(&link.target);
            return None;
        };
        let mut path = PathBuf::from(file);
        if !path.is_absolute() {
            // The terminal's folder first (where the command ran), then every workspace folder.
            let mut bases: Vec<PathBuf> = self
                .terminal_with(|term| term.active_cwd())
                .flatten()
                .map(PathBuf::from)
                .into_iter()
                .collect();
            bases.extend(self.workspace_folders());
            let Some(found) = bases
                .iter()
                .map(|base| base.join(&path))
                .find(|p| p.is_file())
            else {
                self.set_status(format!("File not found: {}", path.display()), true);
                return None;
            };
            path = found;
        }
        if !path.is_file() {
            self.set_status(format!("File not found: {}", path.display()), true);
            return None;
        }
        Some(AppAction::OpenFileAt {
            path,
            line: link.line.saturating_sub(1),
            column: link.column.saturating_sub(1),
        })
    }

    /// Opens an `http(s)` link in the system browser after an explicit click.
    /// A shell without bracketed paste runs every line that is pasted at once, before anybody has read it there.
    fn terminal_ask_about_lines(&mut self, tab: TerminalTabId, text: &str) {
        const SHOWN: usize = 5;
        let lines: Vec<&str> = text.trim_end().lines().collect();
        let mut preview: String = lines
            .iter()
            .take(SHOWN)
            .map(|line| one_line(line).chars().take(100).chain(['\n']).collect::<String>())
            .collect();
        if lines.len() > SHOWN {
            preview.push_str(&format!("and {} more\n", lines.len() - SHOWN));
        }
        let request = ConfirmAlertRequest::new(
            format!("Paste {} lines into the terminal?", lines.len()),
            format!("{preview}\nThe shell runs each line at once."),
        )
        .with_labels("Paste", "Cancel");
        if PlatformDialogs::confirm_alert(&request) {
            self.terminal_with(|term| term.paste_in(tab, text, true));
        }
    }

    /// The text of the clipboard, which a right click asked for.
    pub(super) fn terminal_paste(&mut self, tab: TerminalTabId, text: &str) {
        if !text.is_empty() {
            self.terminal_with(|term| term.paste_in(tab, text, false));
        }
    }

    fn terminal_open_url(&mut self, target: &str) {
        // Only plain http(s) reaches the confirmation; the person sees the exact address first.
        let url = match validate_url(target) {
            Ok(url) => url.to_owned(),
            Err(reason) => {
                self.terminal_state.last_refused_url = Some(target.to_owned());
                self.set_status(format!("Link not opened: {reason}"), true);
                return;
            }
        };
        let request = ConfirmAlertRequest::new(
            "Open this link in your browser?",
            format!("{url}\n\nA program in the terminal printed this link."),
        )
        .with_labels("Open", "Cancel");
        if !PlatformDialogs::confirm_alert(&request) {
            self.terminal_state.last_refused_url = Some(url);
            self.set_status("Link not opened", false);
            return;
        }
        match open_external_url(&url) {
            Ok(()) => self.set_status(format!("Opened {target}"), false),
            Err(reason) => {
                self.terminal_state.last_refused_url = Some(target.to_owned());
                self.set_status(format!("Link not opened: {reason}"), true);
            }
        }
    }

    fn terminal_restart_shell(&mut self, tab: TerminalTabId) {
        self.terminal_ensure_profiles();
        let result = self.terminal_with(|term| restart_in_tab(term, tab));
        if let Some(Some(Err(message))) = result {
            self.set_status(message, true);
        }
    }

    /// `steps` of 0 resets, otherwise grows/shrinks by `steps` pixels.
    fn terminal_zoom(&mut self, steps: f32) {
        let base = self.terminal_state.base_font_px;
        let applied = self.terminal_with(|term| {
            let current = term.options().font_size;
            let base = base.unwrap_or(current);
            let next = if steps == 0.0 { base } else { current + steps };
            term.set_font_size(next);
            base
        });
        if let Some(base) = applied {
            self.terminal_state.base_font_px = Some(base);
        }
    }

    /* ---------------------------------------------------------------------------------------- */
    /* Modal prompts                                                                            */
    /* ---------------------------------------------------------------------------------------- */

    #[cfg(test)]
    pub(super) fn terminal_prompt_open(&self) -> bool {
        self.terminal_state.prompt.is_some()
    }

    /// Asks for the address of a repository in the same card. `typed` stands there already.
    pub(super) fn terminal_ask_what_to_clone(&mut self, typed: String) {
        self.terminal_open_prompt(PromptRequest {
            purpose: PromptPurpose::Clone,
            title: "Clone Repository".to_owned(),
            message: "Address, or owner/name for one on GitHub:".to_owned(),
            kind: PromptKind::Text { initial: typed },
        });
    }

    /// Asks for the name of a branch or a tag in the card the terminal has for names.
    pub(super) fn terminal_ask_for_git_name(&mut self, repo: PathBuf, name: NameFor, title: String, message: String, initial: String) {
        self.terminal_open_prompt(PromptRequest {
            purpose: PromptPurpose::Git(repo, name),
            title,
            message,
            kind: PromptKind::Text { initial },
        });
    }

    fn terminal_open_prompt(&mut self, request: PromptRequest) {
        if self.terminal_prompt_must_wait() {
            self.terminal_state.prompt_queue.push_back(request);
            return;
        }
        let widget = PromptWidget::new(&request);
        let screen = self.ui.viewport();
        let size = vec2(
            PromptWidget::WIDTH.min(screen.width.max(320.0)),
            widget.height().min(screen.height.max(160.0)),
        );
        let previous_focus = self.ui.focused();
        let id = self.ui.add(widget);
        self.ui.set_style(
            id,
            Style {
                anchor: Origin::Top,
                pivot: Some(Origin::Top),
                position: vec2(0.0, self.shell_frame_insets().top + 12.0),
                size,
                ..Default::default()
            },
        );
        let z = self.popup_next_z();
        self.ui.set_z(id, z);
        self.ui.set_modal(id, true);
        self.ui.set_keyboard_focus(Some(id));
        self.terminal_state.prompt = Some(PromptOverlay {
            widget: id,
            purpose: request.purpose,
            previous_focus,
        });
    }

    fn terminal_close_prompt(&mut self) -> Option<PromptPurpose> {
        let overlay = self.terminal_state.prompt.take()?;
        self.ui.remove(overlay.widget);
        self.ui.set_keyboard_focus(overlay.previous_focus);
        Some(overlay.purpose)
    }

    /// Handles actions emitted by the prompt overlay. Call at the top of the per-widget loop in
    /// `drain_ui_actions`; returns `true` when the action belonged to the prompt (skip the rest).
    pub(super) fn terminal_handle_ui_action(&mut self, widget: WidgetId, action: &Action) -> bool {
        let Some(overlay) = self.terminal_state.prompt.as_ref() else {
            return false;
        };
        if overlay.widget != widget {
            return false;
        }
        let answer = match action {
            Action::Submitted(payload) => Some(payload.clone()),
            Action::Custom(name) if name == "dismiss" => None,
            _ => return true,
        };
        if let Some(purpose) = self.terminal_close_prompt() {
            self.terminal_finish_prompt(purpose, answer);
        }
        true
    }

    fn terminal_finish_prompt(&mut self, purpose: PromptPurpose, answer: Option<String>) {
        match purpose {
            PromptPurpose::Rename(tab) => {
                if let Some(text) = answer {
                    let title = text.trim();
                    let title = (!title.is_empty()).then(|| title.to_owned());
                    self.terminal_with(|term| term.rename_tab(tab, title));
                }
            }
            PromptPurpose::Git(repo, name) => {
                if let Some(typed) = answer {
                    self.vcs_named(repo, name, &typed);
                }
            }
            PromptPurpose::Clone => {
                if let Some(typed) = answer {
                    self.vcs_clone_from(&typed);
                }
            }
            PromptPurpose::RenamePane(tab) => {
                if let Some(text) = answer {
                    self.terminal_with(|term| {
                        term.select_tab(tab);
                        term.rename_pane(Some(text));
                    });
                }
            }
            PromptPurpose::Command(names) => {
                let picked = answer
                    .and_then(|a| a.parse::<usize>().ok())
                    .and_then(|i| names.get(i).cloned());
                if let Some(name) = picked {
                    self.terminal_with(|term| term.run_command(&name));
                }
            }
            PromptPurpose::History(lines) => {
                let picked = answer
                    .and_then(|a| a.parse::<usize>().ok())
                    .and_then(|i| lines.get(i).cloned());
                if let Some(line) = picked {
                    // On the prompt, not run: Enter is the user's.
                    self.terminal_type_text(&line);
                }
            }
            PromptPurpose::Shell(ids) => {
                let picked = answer
                    .and_then(|a| a.parse::<usize>().ok())
                    .and_then(|i| ids.get(i).cloned());
                if let Some(id) = picked {
                    self.terminal_new_tab(Some(id));
                }
            }
        }
        // The next queued prompt opens from `terminal_poll` once focus has settled.
    }
}

/* ------------------------------------------------------------------------------------------- */
/* Shell start helpers (native only)                                                            */
/* ------------------------------------------------------------------------------------------- */

fn default_task_shell() -> horizon_terminal::profiles::TerminalProfile {
    if cfg!(windows) {
        horizon_terminal::profiles::TerminalProfile::new("PowerShell", "powershell.exe")
    } else {
        horizon_terminal::profiles::TerminalProfile::new("sh", "/bin/sh")
    }
}

/// A program for a tab, with the variables it gets beside those of Hex. It doesn't get those without a value.
#[derive(Debug, Clone)]
pub(super) struct ProgramRun {
    pub call: ProgramCall,
    pub environment: Vec<(String, Option<String>)>,
}

/// What runs the commands of a task.
enum Runner {
    /// The shell of the usual profile, for what a user or a workspace wrote.
    Usual,
    /// PowerShell on Windows, `sh` elsewhere.
    System,
    /// No shell, only this program.
    Program(ProgramRun),
}

/// Opens (or reuses) the task's tab and runs `chain`, or the program of `runner`, as a direct child process in `folder`.
/// Returns `(tab, pane_count, command_line, result)`.
#[cfg(not(target_arch = "wasm32"))]
fn launch_task(
    term: &mut Terminal,
    key: &str,
    name: String,
    folder: &str,
    chain: &[HexTask],
    runner: Runner,
) -> (TerminalTabId, usize, String, Result<(), String>) {
    let usual = term.usual_profile().filter(|_| !matches!(runner, Runner::System));
    let profile = usual.cloned().unwrap_or_else(default_task_shell);
    // Re-join the dependency chain for the shell that will actually parse it.
    let command = match &runner {
        Runner::Program(run) => run.call.line(cfg!(windows)),
        _ => chain_command_line(chain, shell_kind_of(&profile) == "powershell"),
    };
    let tab = term.task_tab(key, name, folder, None);
    let panes = term.tab(tab).map_or(1, |t| t.pane_count());
    term.clear_problems();
    let result = match runner {
        Runner::Program(ProgramRun { call, environment }) => {
            let config = horizon_terminal::host::TerminalProcessConfig {
                command: locate_on_path(&call.program).map_or(call.program, |at| at.to_string_lossy().into_owned()),
                args: call.arguments,
                cwd: Some(PathBuf::from(folder)),
                env: environment,
                ..Default::default()
            };
            term.run_process_in_tab(tab, Some(key.to_owned()), config, Some(&profile))
        }
        _ => term.run_task_in_tab(tab, Some(key.to_owned()), &profile, folder, &command),
    };
    let result = result.map_err(|err| err.to_string());
    if result.is_ok() {
        term.select_tab(tab);
    }
    (tab, panes, command, result)
}

#[cfg(target_arch = "wasm32")]
fn launch_task(
    _term: &mut Terminal,
    _key: &str,
    _name: String,
    _folder: &str,
    _chain: &[HexTask],
    _runner: Runner,
) -> (TerminalTabId, usize, String, Result<(), String>) {
    (
        TerminalTabId(0),
        0,
        String::new(),
        Err("tasks need a native terminal".to_owned()),
    )
}

/// Starts the shell of `tab` again in the tab's folder.
#[cfg(not(target_arch = "wasm32"))]
fn restart_in_tab(term: &mut Terminal, tab: TerminalTabId) -> Option<Result<(), String>> {
    term.select_tab(tab);
    let profile = term.profile_of(tab).or_else(|| term.usual_profile()).cloned()?;
    let cwd = term.tab(tab).and_then(|t| t.active_cwd());
    Some(
        term.start_shell_in_tab(tab, &profile, cwd.as_deref())
            .map_err(|err| format!("Cannot restart shell: {err}")),
    )
}

#[cfg(target_arch = "wasm32")]
fn restart_in_tab(_term: &mut Terminal, _tab: TerminalTabId) -> Option<Result<(), String>> {
    None
}

/// Starts `profile` (or the usual one) in tab `id`'s active pane.
#[cfg(not(target_arch = "wasm32"))]
fn start_in_tab(
    term: &mut Terminal,
    id: TerminalTabId,
    profile: Option<horizon_terminal::profiles::TerminalProfile>,
    cwd: Option<String>,
) -> Result<(), String> {
    let Some(profile) = profile.or_else(|| term.usual_profile().cloned()) else {
        return Err("No shell profile is available".to_owned());
    };
    term.start_shell_in_tab(id, &profile, cwd.as_deref())
        .map_err(|err| format!("Cannot start {}: {err}", profile.name))
}

#[cfg(target_arch = "wasm32")]
fn start_in_tab(
    _term: &mut Terminal,
    _id: TerminalTabId,
    _profile: Option<horizon_terminal::profiles::TerminalProfile>,
    _cwd: Option<String>,
) -> Result<(), String> {
    Err("A native shell is not available in the browser".to_owned())
}

/// Starts a shell in the active pane unless one is attached.
#[cfg(not(target_arch = "wasm32"))]
fn start_active(
    term: &mut Terminal,
    profile: Option<horizon_terminal::profiles::TerminalProfile>,
    cwd: Option<String>,
) -> Result<(), String> {
    term.ensure_shell_in_active_pane(profile.as_ref(), cwd.as_deref())
        .map(|_| ())
        .map_err(|err| format!("Cannot start shell: {err}"))
}

#[cfg(target_arch = "wasm32")]
fn start_active(
    _term: &mut Terminal,
    _profile: Option<horizon_terminal::profiles::TerminalProfile>,
    _cwd: Option<String>,
) -> Result<(), String> {
    Err("A native shell is not available in the browser".to_owned())
}

/* ------------------------------------------------------------------------------------------- */
/* Opening links                                                                                */
/* ------------------------------------------------------------------------------------------- */

/// Only plain `http`/`https` URLs without whitespace, quotes or control characters are handed to
/// the operating system, as a single argv element (no shell parses it).
fn validate_url(target: &str) -> Result<&str, &'static str> {
    let url = target.trim();
    if url.is_empty() || url.len() > MAX_URL_LEN {
        return Err("the link is empty or too long");
    }
    let lower = url.to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        return Err("only http and https links are opened");
    }
    if url
        .chars()
        .any(|c| c.is_control() || c.is_whitespace() || matches!(c, '"' | '<' | '>' | '`' | '^'))
    {
        return Err("the link contains unsafe characters");
    }
    Ok(url)
}

#[cfg(not(target_arch = "wasm32"))]
fn open_external_url(target: &str) -> Result<(), String> {
    use std::process::{Command, Stdio};

    let url = validate_url(target).map_err(str::to_owned)?;
    let mut command = if cfg!(windows) {
        let mut c = Command::new("rundll32.exe");
        c.arg("url.dll,FileProtocolHandler").arg(url);
        c
    } else if cfg!(target_os = "macos") {
        let mut c = Command::new("open");
        c.arg(url);
        c
    } else {
        let mut c = Command::new("xdg-open");
        c.arg(url);
        c
    };
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|err| format!("cannot start the browser: {err}"))?;
    // Reap the launcher without blocking the UI thread.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(target_arch = "wasm32")]
fn open_external_url(target: &str) -> Result<(), String> {
    validate_url(target).map_err(str::to_owned)?;
    Err("links cannot be opened from this build".to_owned())
}

/* ------------------------------------------------------------------------------------------- */
/* Prompt widget                                                                                */
/* ------------------------------------------------------------------------------------------- */

/// Compact modal card: a single-line text field or a list of choices.
///
/// Emits `Action::Submitted(text)` / `Action::Submitted(index)` on Enter (or a click on a row)
/// and `Action::Custom("dismiss")` on Escape.
struct PromptWidget {
    title: String,
    message: String,
    kind: PromptWidgetKind,
}

enum PromptWidgetKind {
    Text {
        text: String,
        /// Byte offset of the caret inside `text` (always on a char boundary).
        caret: usize,
    },
    Choice {
        items: Vec<String>,
        selected: usize,
        scroll: usize,
    },
}

impl PromptWidget {
    const WIDTH: f32 = 520.0;
    const PAD: f32 = 14.0;
    const TITLE_PX: f32 = 14.0;
    const BODY_PX: f32 = 12.5;
    const HINT_PX: f32 = 11.0;
    const ROW_H: f32 = 26.0;
    const FIELD_H: f32 = 30.0;
    const MAX_ROWS: usize = 10;

    fn new(request: &PromptRequest) -> Self {
        let kind = match &request.kind {
            PromptKind::Text { initial } => {
                let text = initial.replace(['\r', '\n'], " ");
                let caret = text.len();
                PromptWidgetKind::Text { text, caret }
            }
            PromptKind::Choice { items } => PromptWidgetKind::Choice {
                items: items.clone(),
                selected: 0,
                scroll: 0,
            },
        };
        Self {
            title: request.title.clone(),
            message: request.message.clone(),
            kind,
        }
    }

    fn header_height(&self) -> f32 {
        let message = if self.message.is_empty() { 0.0 } else { 22.0 };
        Self::PAD + 24.0 + message
    }

    fn rows(&self) -> usize {
        match &self.kind {
            PromptWidgetKind::Choice { items, .. } => items.len().clamp(1, Self::MAX_ROWS),
            PromptWidgetKind::Text { .. } => 0,
        }
    }

    fn height(&self) -> f32 {
        let body = match &self.kind {
            PromptWidgetKind::Text { .. } => Self::FIELD_H + 10.0,
            PromptWidgetKind::Choice { .. } => self.rows() as f32 * Self::ROW_H + 6.0,
        };
        self.header_height() + body + 26.0 + Self::PAD
    }

    fn body_rect(&self, bounds: Rect) -> Rect {
        let top = bounds.y + self.header_height();
        let height = match &self.kind {
            PromptWidgetKind::Text { .. } => Self::FIELD_H,
            PromptWidgetKind::Choice { .. } => self.rows() as f32 * Self::ROW_H,
        };
        Rect::new(
            bounds.x + Self::PAD,
            top,
            (bounds.width - Self::PAD * 2.0).max(0.0),
            height,
        )
    }

    fn submit_payload(&self) -> String {
        match &self.kind {
            PromptWidgetKind::Text { text, .. } => text.clone(),
            PromptWidgetKind::Choice { selected, .. } => selected.to_string(),
        }
    }

    fn move_selection(&mut self, delta: isize, absolute: Option<usize>) {
        let rows = self.rows();
        if let PromptWidgetKind::Choice {
            items,
            selected,
            scroll,
        } = &mut self.kind
        {
            let last = items.len().saturating_sub(1);
            let next = match absolute {
                Some(i) => i.min(last),
                None => (*selected as isize + delta).clamp(0, last as isize) as usize,
            };
            *selected = next;
            if next < *scroll {
                *scroll = next;
            } else if next >= *scroll + rows {
                *scroll = next + 1 - rows;
            }
        }
    }

    fn insert(&mut self, incoming: &str) {
        if let PromptWidgetKind::Text { text, caret } = &mut self.kind {
            let clean: String = incoming
                .chars()
                .map(|c| {
                    if c == '\n' || c == '\r' || c == '\t' {
                        ' '
                    } else {
                        c
                    }
                })
                .filter(|c| !c.is_control())
                .collect();
            if clean.is_empty() {
                return;
            }
            text.insert_str(*caret, &clean);
            *caret += clean.len();
        }
    }

    fn edit_key(&mut self, key: Key) -> bool {
        let PromptWidgetKind::Text { text, caret } = &mut self.kind else {
            return false;
        };
        match key {
            Key::Backspace => {
                if *caret > 0 {
                    let start = prev_boundary(text, *caret);
                    text.replace_range(start..*caret, "");
                    *caret = start;
                }
            }
            Key::Delete => {
                if *caret < text.len() {
                    let end = next_boundary(text, *caret);
                    text.replace_range(*caret..end, "");
                }
            }
            Key::Left => *caret = prev_boundary(text, *caret),
            Key::Right => *caret = next_boundary(text, *caret),
            Key::Home => *caret = 0,
            Key::End => *caret = text.len(),
            _ => return false,
        }
        true
    }
}

fn prev_boundary(text: &str, from: usize) -> usize {
    text[..from]
        .char_indices()
        .next_back()
        .map_or(0, |(i, _)| i)
}

fn next_boundary(text: &str, from: usize) -> usize {
    text[from..]
        .chars()
        .next()
        .map_or(from, |c| from + c.len_utf8())
}

/// Shortens `text` with an ellipsis so it is at most `max_w` wide at `px`.
fn draw_line(ctx: &mut Paint<'_>, text: &str, px: f32, at: Vec2, color: Color) {
    if text.is_empty() {
        return;
    }
    let layout = ctx.font.layout_shared(text, px, &TextOptions::default());
    ctx.canvas
        .draw_text(ctx.font, &layout, at, px, ctx.scale, color);
}

impl Widget for PromptWidget {
    fn measure(&self, _font: &Font, _available: Vec2) -> Vec2 {
        Vec2::new(Self::WIDTH, self.height())
    }

    fn focusable(&self) -> bool {
        true
    }

    fn accepts_text(&self) -> bool {
        matches!(self.kind, PromptWidgetKind::Text { .. })
    }

    fn cursor(&self, bounds: Rect, point: Vec2) -> Option<Cursor> {
        match &self.kind {
            PromptWidgetKind::Text { .. } => self
                .body_rect(bounds)
                .contains(point)
                .then_some(Cursor::Text),
            PromptWidgetKind::Choice { .. } => self
                .body_rect(bounds)
                .contains(point)
                .then_some(Cursor::Pointer),
        }
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        if !ctx.enabled {
            return;
        }
        match &event.event {
            InputEvent::Key {
                key, down: true, ..
            } => {
                match *key {
                    Key::Escape => ctx.emit(Action::Custom("dismiss".to_owned())),
                    Key::Enter | Key::KeypadEnter => {
                        ctx.emit(Action::Submitted(self.submit_payload()));
                    }
                    Key::Up => self.move_selection(-1, None),
                    Key::Down => self.move_selection(1, None),
                    Key::PageUp => self.move_selection(-(Self::MAX_ROWS as isize), None),
                    Key::PageDown => self.move_selection(Self::MAX_ROWS as isize, None),
                    Key::Home if matches!(self.kind, PromptWidgetKind::Choice { .. }) => {
                        self.move_selection(0, Some(0));
                    }
                    Key::End if matches!(self.kind, PromptWidgetKind::Choice { .. }) => {
                        self.move_selection(0, Some(usize::MAX));
                    }
                    other => {
                        self.edit_key(other);
                    }
                }
                ctx.consume();
                ctx.redraw();
            }
            InputEvent::Text(text) | InputEvent::Paste(text) => {
                if matches!(self.kind, PromptWidgetKind::Text { .. }) {
                    let line = text.lines().next().unwrap_or("");
                    self.insert(line);
                    ctx.consume();
                    ctx.redraw();
                }
            }
            InputEvent::Pointer(pointer)
                if pointer.phase == Phase::Down && pointer.button == MouseButton::Left =>
            {
                let body = self.body_rect(ctx.bounds);
                let hit = match &self.kind {
                    PromptWidgetKind::Choice { items, scroll, .. }
                        if body.contains(pointer.position) =>
                    {
                        let row = ((pointer.position.y - body.y) / Self::ROW_H) as usize;
                        let index = *scroll + row;
                        (index < items.len()).then_some(index)
                    }
                    _ => None,
                };
                if let Some(index) = hit {
                    self.move_selection(0, Some(index));
                    ctx.emit(Action::Submitted(self.submit_payload()));
                }
                ctx.consume();
                ctx.redraw();
            }
            _ => {}
        }
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let bounds = ctx.bounds;
        if bounds.is_empty() {
            return;
        }
        let theme = ctx.theme;
        ctx.canvas.rounded_rect(bounds, 6.0, theme.border);
        let inner = Rect::new(
            bounds.x + 1.0,
            bounds.y + 1.0,
            (bounds.width - 2.0).max(0.0),
            (bounds.height - 2.0).max(0.0),
        );
        ctx.canvas.rounded_rect(inner, 5.0, theme.surface);

        let text_w = (bounds.width - Self::PAD * 2.0).max(0.0);
        let title = crate::theme::fit(ctx.font, &self.title, Self::TITLE_PX, text_w);
        draw_line(
            ctx,
            &title,
            Self::TITLE_PX,
            Vec2::new(bounds.x + Self::PAD, bounds.y + Self::PAD),
            theme.text,
        );
        if !self.message.is_empty() {
            let message = crate::theme::fit(ctx.font, &self.message, Self::BODY_PX, text_w);
            draw_line(
                ctx,
                &message,
                Self::BODY_PX,
                Vec2::new(bounds.x + Self::PAD, bounds.y + Self::PAD + 24.0),
                theme.muted,
            );
        }

        let body = self.body_rect(bounds);
        match &self.kind {
            PromptWidgetKind::Text { text, caret } => {
                ctx.canvas.rounded_rect(body, 4.0, theme.border);
                let field = Rect::new(
                    body.x + 1.0,
                    body.y + 1.0,
                    (body.width - 2.0).max(0.0),
                    (body.height - 2.0).max(0.0),
                );
                ctx.canvas.rounded_rect(field, 3.0, theme.background);
                let avail = (field.width - 16.0).max(8.0);
                // Scroll the visible text so the caret stays inside the field.
                let mut start = 0;
                while start < *caret
                    && ctx.font.measure(&text[start..*caret], Self::BODY_PX).x > avail
                {
                    start = next_boundary(text, start);
                }
                let shown = crate::theme::fit(ctx.font, &text[start..], Self::BODY_PX, avail);
                let line_h = ctx.font.line_height(Self::BODY_PX);
                let y = field.y + ((field.height - line_h) * 0.5).max(0.0);
                draw_line(
                    ctx,
                    &shown,
                    Self::BODY_PX,
                    Vec2::new(field.x + 8.0, y),
                    theme.text,
                );
                let caret_x =
                    field.x + 8.0 + ctx.font.measure(&text[start..*caret], Self::BODY_PX).x;
                ctx.canvas.fill_rect(
                    Rect::new(caret_x.min(field.right() - 4.0), y, 1.5, line_h),
                    theme.accent,
                );
            }
            PromptWidgetKind::Choice {
                items,
                selected,
                scroll,
            } => {
                let rows = self.rows();
                for (row, index) in (*scroll..items.len()).take(rows).enumerate() {
                    let rect = Rect::new(
                        body.x,
                        body.y + row as f32 * Self::ROW_H,
                        body.width,
                        Self::ROW_H,
                    );
                    if index == *selected {
                        ctx.canvas
                            .rounded_rect(rect, 3.0, theme.accent.with_alpha(0.28));
                    }
                    let label =
                        crate::theme::fit(ctx.font, &items[index], Self::BODY_PX, rect.width - 16.0);
                    let line_h = ctx.font.line_height(Self::BODY_PX);
                    draw_line(
                        ctx,
                        &label,
                        Self::BODY_PX,
                        Vec2::new(
                            rect.x + 8.0,
                            rect.y + ((rect.height - line_h) * 0.5).max(0.0),
                        ),
                        theme.text,
                    );
                }
            }
        }

        let hint = match self.kind {
            PromptWidgetKind::Text { .. } => "Enter to confirm · Esc to cancel",
            PromptWidgetKind::Choice { .. } => "↑↓ to move · Enter to choose · Esc to cancel",
        };
        draw_line(
            ctx,
            hint,
            Self::HINT_PX,
            Vec2::new(bounds.x + Self::PAD, bounds.bottom() - Self::PAD - 12.0),
            theme.muted,
        );
    }
}

#[cfg(test)]
mod tests {
    use horizon_input::{Key, MouseButton, Phase};

    use crate::app::pointer_tests::pointer;
    use crate::app::shortcut_tests::{app, with_a_file};
    use crate::app::tab_tests::tap;
    use crate::terminal::TerminalEvent;
    use crate::theme::{TerminalMenu, build_terminal_menu};

    #[test]
    fn a_right_click_opens_the_menu_of_the_terminal() {
        let (mut window, folder) = with_a_file("terminal-menu");
        let hex = app(&mut window);
        hex.ensure_bottom_mounted();
        // Without a shell, which the menu doesn't need.
        hex.terminal_with(|term| term.open_tab(None, None, false));
        hex.terminal_reveal();
        window.frame();
        window.frame();
        window.comes_to_rest();
        let hex = app(&mut window);
        let panel = hex.terminal_panel.expect("the terminal");
        hex.terminal_with(|term| {
            let pane = term.active_pane_mut().expect("a pane");
            pane.feed_str("one two");
            pane.select((0, 0), (2, 0));
        });
        let at = hex.with_bottom_ui(|ui| ui.bounds(panel)).flatten().expect("it is on show").center();
        for of_tab in [false, true] {
            if of_tab {
                app(&mut window).terminal_route_events(vec![TerminalEvent::MenuRequested { at, of_tab }]);
            } else {
                pointer(&mut window, Phase::Down, at, MouseButton::Right);
                pointer(&mut window, Phase::Up, at, MouseButton::Right);
            }
            window.frame();
            assert!(app(&mut window).shell_tab_menu_open(), "of a tab {of_tab}");
            tap(&mut window, Key::Escape);
            assert!(!app(&mut window).shell_tab_menu_open());
            assert!(app(&mut window).shell_command_context().terminal_focused, "the keyboard is in the terminal again");
        }
        let chosen = |hex: &mut crate::HexApp| hex.terminal_with(|term| term.active_pane().map(|pane| pane.selected_text())).flatten();
        assert_eq!(chosen(app(&mut window)).as_deref(), Some("one"), "Escape was for the menu, not for the terminal");
        // With the setting a right click copies and pastes, as in the terminal of Windows.
        app(&mut window).terminal_with(|term| term.active_pane_mut().expect("a pane").set_right_click_pastes(true));
        pointer(&mut window, Phase::Down, at, MouseButton::Right);
        assert!(!app(&mut window).shell_tab_menu_open());
        assert_eq!(chosen(app(&mut window)).as_deref(), Some(""), "it was copied");
        drop(window);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn the_menu_of_the_terminal_has_what_can_be_done_there() {
        let rows = |pane| {
            let (menu, actions) = build_terminal_menu(pane, &|_| String::new());
            let rows: Vec<_> = menu.items.iter().filter(|row| !row.label.is_empty()).map(|row| (row.label.clone(), row.enabled)).collect();
            assert_eq!(rows.len(), actions.len(), "each does something");
            rows
        };
        let of_pane = rows(Some(TerminalMenu { has_selection: false, is_split: true }));
        assert_eq!(of_pane[0], ("Copy".to_owned(), false));
        assert!(of_pane.contains(&("Close Pane".to_owned(), true)));
        let alone = rows(Some(TerminalMenu { has_selection: true, is_split: false }));
        assert_eq!((alone[0].1, alone.len()), (true, of_pane.len() - 1));
        assert_eq!(rows(None)[0].0, "New Terminal", "a tab has nothing to copy");
    }

    #[test]
    fn the_keys_of_the_terminal_are_read_again_when_their_file_is_saved() {
        let (mut window, folder) = with_a_file("terminal-keys");
        let keys = folder.join("keys.hor");
        let hex = app(&mut window);
        hex.ensure_bottom_mounted();
        let find = |hex: &mut crate::HexApp| {
            hex.terminal_with(|term| term.key_of("find").to_owned()).expect("a terminal")
        };
        std::fs::write(&keys, "let keys = { find: \"Ctrl+L\" };\n").expect("the keys");
        hex.terminal_with(|term| term.set_keys_files(vec![keys.clone()]));
        assert_eq!(find(hex), "Ctrl+L");
        std::fs::write(&keys, "let keys = { find: \"Ctrl+K\" };\n").expect("the keys");
        hex.terminal_file_saved(&folder.join("project").join("main.rs"));
        assert_eq!(find(hex), "Ctrl+L", "another file was saved");
        hex.terminal_file_saved(&keys);
        assert_eq!(find(hex), "Ctrl+K");
        // Nothing in the file runs, and one that isn't data leaves the usual keys as they are.
        hex.terminal_with(|term| term.set_keys_files(vec![]));
        let usual = find(hex);
        for (file, line) in [("let keys = {\n    find: \"Ctrl\" + \"+J\",\n};\n", 2), ("let keys = { find: 3 };\n\nfunc main() {}\n", 3)] {
            std::fs::write(&keys, file).expect("the keys");
            app(&mut window).terminal_with(|term| term.set_keys_files(vec![keys.clone()]));
            window.frame();
            let hex = app(&mut window);
            assert_eq!(find(hex), usual);
            let said = &hex.status.message;
            assert!(said.contains("keys.hor") && said.contains(&format!("line {line}")), "{said}");
        }
        std::fs::write(&keys, super::KEYS_STARTER).expect("the keys");
        app(&mut window).terminal_with(|term| term.set_keys_files(vec![keys.clone()]));
        assert_eq!(find(app(&mut window)), "Ctrl+F", "what a new file says is taken");
        crate::hidl_project::model::play_tests::is_in_order(&keys);
    }
}
