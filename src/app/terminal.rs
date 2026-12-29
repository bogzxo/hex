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
//! - `terminal_run_command(id)` for the palette, `terminal_find()`,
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
const KEYS_STARTER: &str = "// Overrides for the terminal's shortcuts: command name and key, written like Ctrl+Shift+T,\n// \"\" for none.\n\nlet keys = {\n    find: \"Ctrl+F\",\n};\n";

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Instant;

use glam::Vec2;
use horizon::prelude::*;
use horizon::ui::commands::Choice;
use horizon::ui::controls::Toolbar;
use horizon::ui::look::space;
use horizon::ui::palette::{CommandPalette, PaletteRow};
use horizon::ui::terminal_tabs::{TerminalEvent, TerminalTabId, TerminalTabs, same_path};
use horizon::ui::{Action, Widget as _, WidgetId};
use horizon_terminal::commands::TerminalCommands;
use horizon_terminal::intellisense::is_on_another_machine;
use horizon_terminal::line_syntax::{ShellKind, shell_kind_of};
use horizon_terminal::problems::links::TerminalLink;
use horizon_terminal::split_tree::SplitOrientation;

use super::ask::Question;
use super::navigation::list_place;
use super::panels::route_terminal_event;
use super::previews::{open_external_url, validate_external};
use super::shell::ClipboardFor;
use crate::bridge::{AppAction, BottomTab};
use crate::dock::BOTTOM_ID;
use crate::menus::{TerminalState as TerminalInFront, of_terminal};
use super::shell::keys_with_own;
use horizon_ui::theme::Tone;
use crate::app::tools::Waits;
use crate::search::normalize_path_key;
use crate::settings::keys_shown;
use crate::testing::format_duration;
use crate::tools::output::{OutputChannelId, OutputStream};
use crate::tools::addresses::{Addresses, is_local};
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
    ("terminal.focus_left", "Terminal: Focus Left Pane"),
    ("terminal.focus_right", "Terminal: Focus Right Pane"),
    ("terminal.focus_up", "Terminal: Focus Pane Above"),
    ("terminal.focus_down", "Terminal: Focus Pane Below"),
    ("terminal.zoom_in", "Terminal: Increase Font Size"),
    ("terminal.zoom_out", "Terminal: Decrease Font Size"),
    ("terminal.zoom_reset", "Terminal: Reset Font Size"),
    ("terminal.previous_command", "Terminal: Go to Previous Command"),
    ("terminal.next_command", "Terminal: Go to Next Command"),
    ("terminal.select_output", "Terminal: Select Output of Last Command"),
    ("terminal.copy_output", "Terminal: Copy Output of Last Command"),
    ("terminal.rerun", "Terminal: Rerun Last Command"),
    ("terminal.rerun_on_save", "Terminal: Run Last Command on Save"),
    ("terminal.first_error", "Terminal: Go to First Error of Last Command"),
    ("terminal.ask_agent", "Terminal: Ask Agent About Last Error"),
    ("terminal.history_search", "Terminal: Run Recent Command..."),
    ("terminal.scroll_top", "Terminal: Scroll to Top"),
    ("terminal.scroll_bottom", "Terminal: Scroll to Bottom"),
];

/// The commands of Hex that keep their keys while the keyboard is in the terminal. They come back as
/// [`TerminalEvent::CommandTriggered`].
const HEX_COMMANDS: &[(&str, &str, &str)] = &[
    ("hex_panel", "Toggle Panel", "Ctrl+J"),
    ("hex_terminal", "Toggle Terminal", ""),
    ("hex_next_part", "Focus Next Part", "F6"),
    ("hex_previous_part", "Focus Previous Part", "Shift+F6"),
    ("hex_terminal_focus", "Focus Terminal", "Ctrl+`"),
    ("hex_new_terminal", "New Terminal", "Ctrl+Shift+`"),
    ("hex_run", "Run", "F5"),
    ("hex_stop", "Stop Debugging", "Shift+F5"),
    ("hex_palette", "Command Palette", "F1"),
    ("hex_run_to_terminal", "Run in Terminal", ""),
];

const NO_COMMAND: &str = "No previous command, or shell integration isn't active";

/// The name of the button that asks an agent about a command that failed.
const ASK_AGENT: &str = "ask_agent_to_fix";

fn register_hex_commands(commands: &mut TerminalCommands) {
    for &(name, title, key) in HEX_COMMANDS {
        commands.register(name, title, || {}, key, None);
    }
}

/// Largest clipboard payload a terminal (OSC 52 / copy) may hand to the OS clipboard.
const MAX_CLIPBOARD_BYTES: usize = 1 << 20;
/// Lines of captured task output echoed to the Output panel after a failed task.
const FAILED_TASK_TAIL_LINES: usize = 40;

/// A command as one list row (control characters become spaces).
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
    /// Put a command that ran before on the prompt; entries are the lines in list order.
    History(Vec<String>),
    /// Name a branch or a tag of a repository.
    Git(PathBuf, NameFor),
    /// The address of a repository to copy.
    Clone,
    /// The arguments of the program with this configuration, and what starts once they are known.
    Arguments(String, Option<Waits>),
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
    began: Instant,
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
    /// How the last one went that ended, in a few words, and how many have ended.
    pub(super) last_task: Option<(String, Tone)>,
    pub(super) tasks_ended: usize,
    /// Font size to return to at zoom 0.
    base_font_px: Option<f32>,
    /// Links are only opened by an explicit click; remembers the last refused one for the status line.
    last_refused_url: Option<String>,
    /// Plugins of the terminal, which Hex doesn't load any more, were looked for (once a start).
    looked_for_plugins: bool,
    /// The folders that are open, for the terminal to know which files are the user's.
    own_folders: Rc<RefCell<Vec<PathBuf>>>,
    /// Where the programs that Hex started in tabs say that they can be reached, the newest program last.
    addresses: Rc<RefCell<Vec<(TerminalTabId, Addresses)>>>,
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

    /// A program begins in `tab`, whose addresses are looked for from now on.
    pub(super) fn addresses_of_new(&self, tab: TerminalTabId) {
        self.forget_addresses(tab);
        self.addresses.borrow_mut().push((tab, Addresses::default()));
    }

    fn forget_addresses(&self, tab: TerminalTabId) {
        self.addresses.borrow_mut().retain(|(of, _)| *of != tab);
    }

    pub(super) fn addresses(&self) -> Vec<String> {
        self.addresses.borrow().iter().rev().flat_map(|(_, found)| found.all()).cloned().collect()
    }
}

impl super::HexApp {
    /* ---------------------------------------------------------------------------------------- */
    /* Plumbing                                                                                 */
    /* ---------------------------------------------------------------------------------------- */

    /// Runs `f` against the mounted terminal dock, `None` before the UI is built.
    pub(super) fn terminal_with<R>(&mut self, f: impl FnOnce(&mut TerminalTabs) -> R) -> Option<R> {
        let id = self.terminal_panel?;
        self.with_bottom_ui(|ui| ui.get_mut::<TerminalTabs>(id).map(f))
            .flatten()
    }

    /// Only looks at the terminals, which draws nothing again.
    pub(super) fn terminal_read<R>(&self, f: impl FnOnce(&TerminalTabs) -> R) -> Option<R> {
        self.read_bottom_ui(|ui| self.terminal_panel.and_then(|id| ui.get::<TerminalTabs>(id)).map(f)).flatten()
    }

    /// The buttons of the terminal in the head of the panel, while the terminal is what it shows. In the Terminal workspace they
    /// are in the row of the tabs.
    pub(super) fn terminal_show_tools(&mut self) {
        let is_shown = self.bottom_visible && self.bottom_tab == BottomTab::Terminal && !self.dusk_active();
        let (Some(bar), Some(strip)) = (self.bottom_tools, self.bottom_tabs) else {
            return;
        };
        let tools = if is_shown { self.terminal_read(TerminalTabs::tools).unwrap_or_default() } else { Vec::new() };
        let is_the_same = |ui: &horizon_ui::Ui| ui.get::<Toolbar>(bar).is_none_or(|bar| bar.tools() == tools);
        if self.read_bottom_ui(is_the_same).unwrap_or(true) {
            return;
        }
        let bar_width = Toolbar::new(tools.clone()).measure(&horizon_graphics::Font::ui(), Vec2::MAX).x;
        self.with_bottom_ui(|ui| {
            if let Some(bar) = ui.get_mut::<Toolbar>(bar) {
                bar.set_tools(tools);
            }
            if let Some(style) = ui.style_mut(strip) {
                style.margin.right = super::PANEL_BUTTONS_W + bar_width;
            }
        });
        self.layout_dirty = true;
        self.ui.request_redraw();
    }

    /// One of these buttons was pressed.
    pub(super) fn terminal_press_tool(&mut self, tool: &str) {
        let place = self.bottom_tools.and_then(|bar| self.read_bottom_ui(|ui| ui.bounds(bar)).flatten()).unwrap_or_default();
        self.terminal_with(|term| term.press_tool(tool, vec2(place.right(), place.bottom() + space::HAIR)));
        // The press took the keyboard from the terminal.
        self.terminal_take_keyboard();
    }

    /// One-time wiring right after `build_ui` mounts the terminal: the settings, which were read before there was a
    /// terminal, file lookups for links and compiler diagnostics. Side-effect free (no shell, no probe).
    pub(super) fn terminal_after_build(&mut self) {
        let settings = self.settings.borrow().terminal.clone();
        self.preferences_apply_terminal(&settings, true, false);
        let folder = self.terminal_user_folder();
        let own = Rc::clone(&self.terminal_state.own_folders);
        let (began, has_the_window) = (Instant::now(), self.dusk_active());
        let addresses = Rc::clone(&self.terminal_state.addresses);
        self.terminal_with(|term| {
            register_hex_commands(term.commands_mut());
            Self::dusk_dress_tabs(term, has_the_window);
            term.set_time(move || began.elapsed().as_secs_f64(), crate::words::time_of_day);
            #[cfg(not(target_arch = "wasm32"))]
            term.set_find_program(crate::tools::catalog::locate_on_path);
            term.set_shell_folder(folder);
            term.set_on_line(move |tab, line| {
                if let Some((_, found)) = addresses.borrow_mut().iter_mut().find(|(of, _)| *of == tab) {
                    found.read_line(line);
                }
            });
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
        self.tools_hide_values();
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
            let guide = AppAction::RunCommand(super::help::EXTENSIONS_GUIDE.to_owned());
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
        self.tools_hide_values();
        self.bottom_tab = BottomTab::Terminal;
        self.bottom_visible = true;
        self.dock.set_tool_panel_visible(BOTTOM_ID, true);
        self.bottom_mark_tab(BottomTab::Terminal);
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
        // In the workspace of the terminal there is nothing it could make room for.
        if self.terminal_visible() && !self.dusk_active() {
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
            self.set_status("No shells found", true);
            return;
        }
        let (ids, labels): (Vec<String>, Vec<String>) = listed.into_iter().unzip();
        self.terminal_open_prompt(PromptRequest {
            purpose: PromptPurpose::Shell(ids),
            title: "Select Shell".to_owned(),
            message: "Select a shell for the new terminal".to_owned(),
            kind: PromptKind::Choice { items: labels },
        });
    }

    /// Moves keyboard focus between the editor and the terminal (`hex_terminal_focus`).
    pub(super) fn terminal_toggle_focus(&mut self) {
        if self.terminal_visible() && self.terminal_is_focused() && !self.dusk_active() {
            self.focus_editor_slot();
        } else {
            self.terminal_show();
        }
    }

    /// Closes every terminal tab and its PTY (call on exit; `Terminal` also does this on drop).
    pub(super) fn terminal_shutdown(&mut self) {
        self.terminal_with(TerminalTabs::close_all_tabs);
        self.terminal_state.seen_panes.clear();
    }

    /// Types `text` into the active terminal (e.g. a dropped path); `true` when it was delivered.
    pub(super) fn terminal_type_text(&mut self, text: &str) -> bool {
        self.terminal_with(|term| term.type_text(text))
            .unwrap_or(false)
    }

    fn terminal_visible(&self) -> bool {
        self.bottom_visible && self.bottom_tab == BottomTab::Terminal && !self.tools_state.panel_ids.shows_values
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
                    "Nothing inserted: the shell has exited or the path contains unsafe characters",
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
        self.terminal_with(TerminalTabs::begin_find);
    }

    /// Runs the selected text in a shell, or the line with the caret when nothing is selected. The keyboard stays in the
    /// code, for the next lines.
    fn terminal_run_selection(&mut self) {
        let text = self.with_mounted_editor(|code| {
            let selected = code.document().selected_text_of_every();
            if selected.is_empty() { code.document().line_at(code.caret_position().line).to_owned() } else { selected }
        });
        let Some(text) = text.filter(|text| !text.trim().is_empty()) else {
            self.set_status("Nothing to run", false);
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
            self.set_status("No terminal open", false);
            return true;
        }
        self.terminal_show();
        if name == "rerun_on_save" {
            self.terminal_toggle_on_save();
            return true;
        }
        if name == "ask_agent" {
            self.terminal_ask_about_last();
            return true;
        }
        if name == "paste" {
            if let Some(tab) = self.terminal_with(|term| term.active_tab_id()).flatten() {
                self.shell_ask_clipboard(ClipboardFor::Terminal(tab));
            }
            return true;
        }
        if !self.terminal_run_named(name) {
            let said = match name {
                "copy" => "No selection in the terminal",
                "find_next" | "find_previous" => "No matches in the terminal",
                "next_tab" | "previous_tab" => "No other terminal",
                "previous_command" | "next_command" | "select_output" | "copy_output" | "rerun" => NO_COMMAND,
                "focus_left" | "focus_right" | "focus_up" | "focus_down" => "No terminal pane in that direction",
                "first_error" => "No error with a file location in the output of the last command",
                _ => "Not available in the current state of the terminal",
            };
            self.set_status(said, false);
        }
        true
    }

    /// The last command runs again at every save, or no longer.
    fn terminal_toggle_on_save(&mut self) {
        let outcome = self.terminal_with(|term| {
            let tab = term.active_tab_id()?;
            let before = term.on_save_in(tab).map(str::to_owned);
            let is_on = term.toggle_on_save(tab)?;
            let command = if is_on { term.on_save_in(tab).map(str::to_owned) } else { before };
            Some((is_on, one_line(&command.unwrap_or_default())))
        });
        match outcome.flatten() {
            Some((true, command)) => self.set_status(format!("{command} now runs on every save"), false),
            Some((false, command)) => self.set_status(format!("{command} no longer runs on save"), false),
            None => self.set_status(NO_COMMAND, false),
        }
    }

    /// An agent is asked what the last command failed with, as with the button below it.
    fn terminal_ask_about_last(&mut self) {
        if !self.terminal_has_agents() {
            self.set_status("Agents are disabled", false);
            return;
        }
        let has_failed = self.terminal_menu_state().has_failed;
        match self.terminal_read(TerminalTabs::active_tab_id).flatten() {
            Some(tab) if has_failed => self.terminal_block_action(tab, ASK_AGENT),
            _ => self.set_status("The last command in this terminal didn't fail", false),
        }
    }

    /// What the menus say about the terminal in front.
    pub(super) fn terminal_menu_state(&self) -> TerminalInFront {
        let of_tab = |term: &TerminalTabs| {
            let Some(tab) = term.active_tab() else { return TerminalInFront::default() };
            let pane = tab.active_pane();
            TerminalInFront {
                is_open: true,
                has_selection: pane.is_some_and(|pane| pane.has_selection()),
                panes: tab.pane_count(),
                has_failed: pane.and_then(|pane| pane.last_run()).is_some_and(|block| block.failed()),
                runs_on_save: term.on_save_in(tab.id).is_some(),
                is_dropped_down: false,
            }
        };
        let state = self.terminal_read(of_tab).unwrap_or_default();
        TerminalInFront { is_dropped_down: self.dusk_quake_open(), ..state }
    }

    /// The keys that the terminal has for the commands of the menus, by the ids that they have there.
    pub(super) fn terminal_menu_keys(&self) -> HashMap<String, String> {
        let key = |term: &TerminalTabs, id: &str| match id {
            "terminal.paste" => "Ctrl+Shift+V".to_owned(),
            "terminal.split" => term.key_of("split_right").to_owned(),
            "terminal.new" => term.key_of("new_tab").to_owned(),
            id => term.key_of(id.trim_start_matches("terminal.")).to_owned(),
        };
        let ids = TERMINAL_COMMANDS.iter().map(|&(id, _)| id).chain(["terminal.new", "terminal.split"]);
        let keys = self.terminal_read(|term| ids.map(|id| (id.to_owned(), key(term, id))).filter(|(_, key)| !key.is_empty()).collect::<Vec<_>>());
        keys.unwrap_or_default().into_iter().map(|(id, key)| (id, keys_shown(&key))).collect()
    }

    fn terminal_open_menu(&mut self, at: Vec2, of_tab: bool) {
        let (keys, own) = (self.shell_menu_keys(), self.terminal_menu_keys());
        let pane = (!of_tab).then(|| self.terminal_menu_state());
        let menu = of_terminal(pane, self.terminal_has_agents(), &|action| keys_with_own(&own, action, &keys));
        self.shell_open_terminal_menu_at(at, menu);
    }

    /// Runs a terminal command by its name (`next_tab`, `previous_command`, `rename_tab`, ...),
    /// for menu items and palette entries.
    pub(super) fn terminal_run_named(&mut self, name: &str) -> bool {
        self.terminal_with(|term| term.run_command(name))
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
        self.tools_refresh_launch_summary();
        match self
            .tools
            .plan_own_or_detected_task(&group, active.as_deref(), self.tools_state.project_summary.as_ref(), cfg!(windows))
        {
            Ok(Some(plan)) => self.terminal_run_task_plan(plan),
            Ok(None) => {
                self.set_status(
                    format!("No {} task in this folder", group.as_str()),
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
            shell_kind_of(&profile) == ShellKind::PowerShell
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
                format!("Task '{name}': folder {} doesn't exist", folder.display()),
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
            let question = Question::careful(
                format!("run {name} {}", plan.command_line),
                format!("Run {name} from an untrusted folder?"),
                format!("Folder: {}. Only run commands you understand.", folder.display()),
                ["Run", "Don't Run"],
            )
            .with_code(plan.command_line.trim());
            let (planned, by) = (plan.clone(), runner.clone());
            let again = move |app: &mut Self| {
                app.terminal_start_task_plan(planned.clone(), by.clone(), false);
            };
            if self.from_the_beginning(again, |app| app.answer_to(question)).is_none() {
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
        // A task that says `python` or `pytest` means those of its folder.
        let environment = self.tools.python_for(&folder).variables();
        let launched = self.terminal_with(move |term| {
            launch_task(term, &task_key, task_name, &folder_text, &chain, runner, environment)
        });
        let Some((tab, panes, command, result)) = launched else {
            self.set_status("No terminal available", true);
            return false;
        };
        self.terminal_state.note_tab(tab, panes);

        match result {
            Ok(()) => {
                self.terminal_state.addresses_of_new(tab);
                self.terminal_problems.clear();
                self.diagnostics_dirty = true;
                self.tools.tasks.record_start(key.clone());
                self.terminal_state
                    .running_tasks
                    .insert(key, TaskRun { name: name.clone(), began: Instant::now() });
                self.tools.output.set_active_channel(OutputChannelId::Tasks);
                self.terminal_log(
                    format!("Running task '{name}' in {}: {command}", folder.display()),
                    OutputStream::System,
                    false,
                );
                self.set_status(format!("Running task '{name}'..."), false);
                true
            }
            Err(message) => {
                self.terminal_log(
                    format!("Can't start the task '{name}': {message}"),
                    OutputStream::Stderr,
                    true,
                );
                self.set_status(format!("Can't start the task '{name}': {message}"), true);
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
            self.set_status("No task running", false);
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
        self.python_look_again();
        self.terminal_state.tasks_ended += 1;
        self.terminal_state.last_task = Some(match (&run, code) {
            (Some(run), 0) => (format!("done in {}", format_duration(run.began.elapsed())), Tone::Neutral),
            (None, 0) => ("done".to_owned(), Tone::Neutral),
            (_, -1) => ("cancelled".to_owned(), Tone::Neutral),
            _ => ("failed".to_owned(), Tone::Danger),
        });
        let name = run.map(|r| r.name);
        let (line, is_error) = match (&name, code) {
            (Some(n), 0) => (format!("Task '{n}' finished"), false),
            (Some(n), -1) => (
                format!("Task '{n}' was canceled or terminated"),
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
            .terminal_with(TerminalTabs::take_events)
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
        self.terminal_state.prompt.is_some() || self.nav_picker_open() || self.dawn_picker_open()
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
                TerminalEvent::TaskFinished { tab, key, code, output } => {
                    self.terminal_state.forget_addresses(tab);
                    self.terminal_task_finished(key, code, output);
                }
                TerminalEvent::ClipboardWrite(text) => {
                    if text.len() <= MAX_CLIPBOARD_BYTES {
                        self.terminal_state.pending_clipboard.push(text);
                    } else {
                        self.set_status(
                            "Clipboard write from the terminal rejected: too large",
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
                        message: "Leave empty for an automatic name".to_owned(),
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
                    self.terminal_state.forget_addresses(tab);
                }
                TerminalEvent::MenuRequested { at, of_tab } => self.terminal_open_menu(at, of_tab),
                TerminalEvent::RenamePaneRequested { tab, current } => {
                    self.terminal_open_prompt(PromptRequest {
                        purpose: PromptPurpose::RenamePane(tab),
                        title: "Rename Pane".to_owned(),
                        message: "Leave empty for an automatic name".to_owned(),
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
                            message: "Select a terminal command".to_owned(),
                            kind: PromptKind::Choice { items: labels },
                        });
                    }
                }
                TerminalEvent::HistorySearchRequested { lines } => {
                    if lines.is_empty() {
                        self.set_status("No command history in the open terminals", false);
                    } else {
                        let items = lines.iter().map(|l| one_line(l)).collect();
                        self.terminal_open_prompt(PromptRequest {
                            purpose: PromptPurpose::History(lines),
                            title: "Recent Commands".to_owned(),
                            message: "Select a command to insert at the prompt".to_owned(),
                            kind: PromptKind::Choice { items },
                        });
                    }
                }
                TerminalEvent::OpenKeysRequested => {
                    if let Some(path) = self.terminal_user_keys_file() {
                        routed.push(AppAction::OpenFile(path));
                    } else {
                        self.set_status("No folder available for the terminal's keys.hor", true);
                    }
                }
                TerminalEvent::NewRequested => self.terminal_new_tab(None),
                TerminalEvent::SplitRequested => self.terminal_split(SplitOrientation::Horizontal),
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
                        self.set_status(format!("{} not found", path.display()), true);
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
            ASK_AGENT => {
                let report = self
                    .terminal_with(|term| term.failure_report(tab, row))
                    .flatten();
                match report {
                    Some(report) => self.agentic_ask(report),
                    None => self.set_status("The command is no longer in the terminal", true),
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

    /// A file of the workspace was written: the commands that run at every save are typed again.
    pub(super) fn terminal_rerun_on_save(&mut self, path: &Path) {
        if !self
            .workspace_folders()
            .iter()
            .any(|folder| path.starts_with(folder))
        {
            return;
        }
        let Some((typed, waiting)) = self.terminal_with(TerminalTabs::run_on_save) else {
            return;
        };
        if typed == 0 && waiting > 0 {
            self.set_status("The command that runs on save waits for an empty prompt in its terminal", false);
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
            "hex_palette" => routed.push(AppAction::ToggleCommandPalette),
            "hex_run_to_terminal" => {
                self.terminal_run_group(TaskGroup::Run);
            }
            _ => {}
        }
    }

    /// Resolves a clicked file link to an editor location (relative paths are resolved against
    /// the terminal's folder, then the workspace root). Only existing files open.
    pub(super) fn terminal_file_link_action(&mut self, link: &TerminalLink) -> Option<AppAction> {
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
        const SHOWN: usize = 60;
        let lines: Vec<&str> = text.trim_end().lines().collect();
        let mut shown: Vec<String> = lines.iter().take(SHOWN).map(|line| one_line(line)).collect();
        if lines.len() > SHOWN {
            shown.push(format!("and {} more", lines.len() - SHOWN));
        }
        let heading = format!("Paste {} lines into the terminal?", lines.len());
        let question = Question::careful("lines to paste", heading, "The shell executes each line immediately.", ["Paste", "Don't Paste"]);
        let text = text.to_owned();
        self.ask_if(question.with_code(shown.join("\n")), move |app| {
            app.terminal_with(|term| term.paste_in(tab, &text, true));
        });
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
                self.set_status(format!("Link blocked: {reason}"), true);
                return;
            }
        };
        // What runs on this machine was started by the person, and the click says which one is meant.
        if is_local(&url) {
            self.address_open(&url);
            return;
        }
        let question = Question::new("a link", "Open this link in your browser?", "The link was printed by a program in the terminal.", ["Open", "Cancel"]);
        let target = target.to_owned();
        self.ask(question.with_code(url.clone()), move |app, answer| {
            if answer != Some(0) {
                app.terminal_state.last_refused_url = Some(url);
                return;
            }
            match open_external_url(&url) {
                Ok(()) => app.set_status(format!("Opened {target}"), false),
                Err(reason) => {
                    app.terminal_state.last_refused_url = Some(target);
                    app.set_status(format!("Link blocked: {reason}"), true);
                }
            }
        });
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
            message: "Repository URL, or owner/name for GitHub".to_owned(),
            kind: PromptKind::Text { initial: typed },
        });
    }

    /// Asks for the arguments of a program. `line` stands there already.
    pub(super) fn terminal_ask_for_arguments(&mut self, id: String, name: &str, line: String, then: Option<Waits>) {
        let does = if then.is_some() { "Enter starts the program, also without arguments" } else { "Leave empty for no arguments" };
        self.terminal_open_prompt(PromptRequest {
            purpose: PromptPurpose::Arguments(id, then),
            title: format!("Arguments for {name}"),
            message: does.to_owned(),
            kind: PromptKind::Text { initial: line },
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
        let list = match request.kind {
            PromptKind::Text { initial } => {
                let mut line = CommandPalette::of_a_host(request.title.as_str()).that_takes_text();
                line.set_rows(vec![PaletteRow::head(request.title)]);
                line.set_foot([("Enter", "done"), ("Escape", "cancel")], request.message);
                line.set_query(initial.replace(['\r', '\n'], " "));
                line
            }
            PromptKind::Choice { items } => {
                let rows = items.into_iter().enumerate().map(|(at, name)| Choice::new(at.to_string(), name));
                let mut list = CommandPalette::new(rows.collect());
                list.set_hint(request.message);
                list.set_answers(false);
                list
            }
        };
        let place = list_place(self.shell_frame_insets().top, self.ui.viewport());
        let previous_focus = self.ui.focused();
        let id = self.ui.add(list);
        self.ui.set_style(id, place);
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
        self.ui.dismiss(overlay.widget);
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
            PromptPurpose::Arguments(id, then) => {
                if let Some(typed) = answer {
                    self.tools_arguments_typed(id, &typed, then);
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
#[derive(Debug, Clone)]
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
    term: &mut TerminalTabs,
    key: &str,
    name: String,
    folder: &str,
    chain: &[HexTask],
    runner: Runner,
    environment: Vec<(String, Option<String>)>,
) -> (TerminalTabId, usize, String, Result<(), String>) {
    let usual = term.usual_profile().filter(|_| !matches!(runner, Runner::System));
    let profile = usual.cloned().unwrap_or_else(default_task_shell);
    // Re-join the dependency chain for the shell that will actually parse it.
    let command = match &runner {
        Runner::Program(run) => run.call.line(cfg!(windows)),
        _ => chain_command_line(chain, shell_kind_of(&profile) == ShellKind::PowerShell),
    };
    let tab = term.task_tab(key, name, folder, None);
    let panes = term.tab(tab).map_or(1, |t| t.pane_count());
    term.clear_problems();
    let result = match runner {
        Runner::Program(ProgramRun { call, environment }) => {
            let config = horizon_terminal::host::TerminalProcessConfig {
                command: call.program,
                args: call.arguments,
                cwd: Some(PathBuf::from(folder)),
                env: environment,
                ..Default::default()
            };
            term.run_process_in_tab(tab, Some(key.to_owned()), config, Some(&profile))
        }
        _ => {
            let (program, args) = horizon_ui::terminal_tabs::build_task_command(&profile, &command);
            let config = horizon_terminal::host::TerminalProcessConfig {
                command: program,
                args,
                cwd: Some(PathBuf::from(folder)),
                env: environment,
                ..Default::default()
            };
            term.run_process_in_tab(tab, Some(key.to_owned()), config, Some(&profile))
        }
    };
    let result = result.map_err(|err| err.to_string());
    if result.is_ok() {
        term.select_tab(tab);
    }
    (tab, panes, command, result)
}

#[cfg(target_arch = "wasm32")]
fn launch_task(
    _term: &mut TerminalTabs,
    _key: &str,
    _name: String,
    _folder: &str,
    _chain: &[HexTask],
    _runner: Runner,
    _environment: Vec<(String, Option<String>)>,
) -> (TerminalTabId, usize, String, Result<(), String>) {
    (
        TerminalTabId(0),
        0,
        String::new(),
        Err("tasks require a native terminal".to_owned()),
    )
}

/// Starts the shell of `tab` again in the tab's folder.
#[cfg(not(target_arch = "wasm32"))]
fn restart_in_tab(term: &mut TerminalTabs, tab: TerminalTabId) -> Option<Result<(), String>> {
    term.select_tab(tab);
    let profile = term.profile_of(tab).or_else(|| term.usual_profile()).cloned()?;
    let cwd = term.tab(tab).and_then(|t| t.active_cwd());
    Some(
        term.start_shell_in_tab(tab, &profile, cwd.as_deref())
            .map_err(|err| format!("Can't restart the shell: {err}")),
    )
}

#[cfg(target_arch = "wasm32")]
fn restart_in_tab(_term: &mut TerminalTabs, _tab: TerminalTabId) -> Option<Result<(), String>> {
    None
}

/// Starts `profile` (or the usual one) in tab `id`'s active pane.
#[cfg(not(target_arch = "wasm32"))]
fn start_in_tab(
    term: &mut TerminalTabs,
    id: TerminalTabId,
    profile: Option<horizon_terminal::profiles::TerminalProfile>,
    cwd: Option<String>,
) -> Result<(), String> {
    let Some(profile) = profile.or_else(|| term.usual_profile().cloned()) else {
        return Err("No shell profile available".to_owned());
    };
    term.start_shell_in_tab(id, &profile, cwd.as_deref())
        .map_err(|err| format!("Can't start {}: {err}", profile.name))
}

#[cfg(target_arch = "wasm32")]
fn start_in_tab(
    _term: &mut TerminalTabs,
    _id: TerminalTabId,
    _profile: Option<horizon_terminal::profiles::TerminalProfile>,
    _cwd: Option<String>,
) -> Result<(), String> {
    Err("Native shells aren't available in the browser".to_owned())
}

/// Starts a shell in the active pane unless one is attached.
#[cfg(not(target_arch = "wasm32"))]
fn start_active(
    term: &mut TerminalTabs,
    profile: Option<horizon_terminal::profiles::TerminalProfile>,
    cwd: Option<String>,
) -> Result<(), String> {
    term.ensure_shell_in_active_pane(profile.as_ref(), cwd.as_deref())
        .map(|_| ())
        .map_err(|err| format!("Can't start the shell: {err}"))
}

#[cfg(target_arch = "wasm32")]
fn start_active(
    _term: &mut TerminalTabs,
    _profile: Option<horizon_terminal::profiles::TerminalProfile>,
    _cwd: Option<String>,
) -> Result<(), String> {
    Err("Native shells aren't available in the browser".to_owned())
}

/* ------------------------------------------------------------------------------------------- */
/* Opening links                                                                                */
/* ------------------------------------------------------------------------------------------- */

/// What a program in a terminal prints may only lead to the web, never to the mail program.
fn validate_url(target: &str) -> Result<&str, &'static str> {
    let url = validate_external(target)?;
    if url.to_ascii_lowercase().starts_with("mailto:") { Err("only http and https links are allowed") } else { Ok(url) }
}

#[cfg(test)]
mod tests {
    use horizon_input::{Key, MouseButton, Phase};

    use crate::app::pointer_tests::pointer;
    use crate::app::shortcut_tests::{app, with_a_file};
    use crate::app::tab_tests::tap;
    use horizon_ui::terminal_tabs::TerminalEvent;
    use crate::menus::{TerminalState, of_terminal};

    #[test]
    fn a_link_in_the_terminal_leads_to_the_web_only() {
        assert_eq!(super::validate_url(" https://example.com/a?b=c "), Ok("https://example.com/a?b=c"));
        for refused in ["mailto:a@example.com", "MailTo:a@example.com", "file:///C:/a.exe", "https://example.com/a b", "https://example.com/\"", ""] {
            assert!(super::validate_url(refused).is_err(), "{refused:?}");
        }
    }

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
            let (menu, actions) = of_terminal(pane, true, &|_| None).into_parts();
            let rows: Vec<_> = menu.items.iter().filter(|row| !row.label.is_empty()).map(|row| (row.label.clone(), row.enabled)).collect();
            assert_eq!(rows.len(), actions.len(), "each does something");
            rows
        };
        let of_pane = rows(Some(TerminalState { panes: 2, ..TerminalState::default() }));
        assert_eq!(of_pane[0], ("Copy".to_owned(), false));
        assert!(of_pane.contains(&("Close Pane".to_owned(), true)));
        let alone = rows(Some(TerminalState { has_selection: true, panes: 1, ..TerminalState::default() }));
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
