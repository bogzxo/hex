//! Hex's integrated terminal dock, ported from C# `DawnScene.Terminal.cs`,
//! `DawnScene.TerminalProblems.cs`, `DawnScene.TaskTerminal.cs`, `TaskTerminalLaunch.cs`,
//! and `HexTerminalStatus.cs` onto Horizon's real `horizon_terminal` and
//! `horizon_ui::terminal_widget` components.
//!
//! # Integration notes for `src/app.rs` / `src/bridge.rs`
//! - `Terminal::new()` and `Terminal::default()` are cheap and side-effect-free: no shell
//!   process is launched, no `wsl.exe` probe runs, and no settings/history files are read.
//! - Register the module at crate root (`pub mod terminal;`) and place `Terminal` directly
//!   in the bottom dock widget tree (it implements `horizon_ui::Widget`).
//! - Call `terminal.take_events()` each frame/tick to handle [`TerminalEvent`]s (problems,
//!   clipboard writes, file links, OSC 1717 host requests, session dirty, task completions,
//!   and Hex shell commands triggered via shortcuts).
//! - Optionally forward `Action::Custom(s)` strings starting with `"terminal."` to
//!   `terminal.handle_action(s)` so OSC 8 links, block buttons, and bells turn into typed
//!   [`TerminalEvent`]s.
//! - Native shell spawning only happens when the host explicitly passes `spawn_on_open = true`
//!   in [`TerminalOptions`] or calls `terminal.start_shell_in_tab(id, profile, cwd)`.

mod hooks;
#[cfg(not(target_arch = "wasm32"))]
mod integration;
mod keys;
mod summary;
mod tab;
mod tasks;

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use glam::Vec2;
use horizon_core::{Color, Rect};
use horizon_graphics::{Canvas, Font, TextOptions};
use horizon_input::{Event, InputEvent, Key, Modifiers, MouseButton, Phase};
use horizon_terminal::commands::{KeyPress, TerminalCommands};
use horizon_terminal::history::HistoryStore;
use horizon_terminal::output_rules::OutputHighlighter;
use horizon_terminal::problems::ProblemReader;
use horizon_terminal::profiles::{
    Platform, Probes, ProfileCache, ProfileSet, TerminalProfile, WslAnswer, wsl_profile,
};
#[cfg(not(target_arch = "wasm32"))]
use horizon_terminal::profiles::machine::WslPrefetch;
use horizon_terminal::sessions::{Session, SessionPane};
use horizon_terminal::settings::TerminalSettings;
use horizon_terminal::split_tree::{NodeId, SplitDirection, SplitOrientation};
use horizon_ui::terminal_widget::{
    ACTION_BELL, ACTION_BLOCK_PREFIX, ACTION_EXIT, ACTION_LINK_PREFIX, ACTION_PANES,
    ACTION_PANES_CLOSED, ACTION_REQUEST_PREFIX, ACTION_TITLE, Closed, FeatureSettings,
    TerminalPalette, TerminalSplits, TerminalWidget,
};
use horizon_ui::theme::{Theme, towards};
use horizon_ui::{Action, Cursor, EventCtx, Paint, Widget};

pub use hooks::{
    TerminalBellMode, TerminalEvent, TerminalOptions, TerminalStartIn, TerminalStatusSnapshot,
    TerminalStatusTexts,
};
pub use tab::{TerminalTab, TerminalTabId, title_says_nothing};
pub use tasks::{
    PROCESS_EXIT, PendingTask, TASK_SHELL_STARTUP_SECS, TaskRoute, TaskWatch, TerminalProblem, WaitingText,
    build_task_command, choose_task_route, code_after, code_of, is_task_running,
    missing_marks_reason, same_path, shell_kind_of,
};

use summary::{BlockSummary, Finished, STRIP_H, StripButton, Summaries};

/// The most of a command's output handed to an agent, in bytes from its end.
const MOST_REPORT_BYTES: usize = 6000;

/// The block action that asks an agent to fix a failed command.
pub const ASK_AGENT_ACTION: &str = "ask_agent_to_fix";

/// Height of the integrated terminal tab strip in logical pixels.
pub(crate) const TAB_BAR_HEIGHT: f32 = 28.0;
const TAB_BAR_FONT_SIZE: f32 = 12.0;
const TAB_PAD_X: f32 = 10.0;
const TAB_CLOSE_W: f32 = 18.0;
const SESSION_DEBOUNCE_SECS: f32 = 3.0;
/// Two presses on the same tab this close together (seconds) rename it.
const TAB_DOUBLE_CLICK_SECS: f64 = 0.4;
/// Lines of history offered by `history_search`.
const HISTORY_SEARCH_LINES: usize = 500;

/// File-existence lookup callback used for resolving compiler diagnostics and clickable links.
pub type FileExistsFn = Rc<dyn Fn(&str) -> bool>;

#[derive(Clone, Debug)]
struct TabButton {
    rect: Rect,
    kind: TabButtonKind,
}

/// A tab being dragged along the strip to a new place.
#[derive(Clone, Copy, Debug)]
struct TabDrag {
    tab: TerminalTabId,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TabButtonKind {
    SelectTab(TerminalTabId),
    CloseTab(TerminalTabId),
    NewTab,
    SplitRight,
    ClearActive,
    ToggleFind,
    ToggleZoom,
    ReturnLive,
}

/// What is written at the prompt of a shell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PromptLine {
    Empty,
    Begun,
    /// The shell isn't at its prompt, or never says so.
    Unknown,
}

fn line_at(pane: &TerminalWidget) -> PromptLine {
    let Some(emulator) = pane.emulator() else {
        return PromptLine::Unknown;
    };
    let (terminal, tracker) = (emulator.terminal(), emulator.tracker());
    match tracker.input(terminal).filter(|_| tracker.at_prompt()) {
        Some(start) if start == (terminal.scrollback_len() + terminal.cursor_y(), terminal.cursor_x()) => {
            PromptLine::Empty
        }
        Some(_) => PromptLine::Begun,
        None => PromptLine::Unknown,
    }
}

/// Whether the shell has not printed anything yet.
fn is_silent(pane: &TerminalWidget) -> bool {
    pane.emulator().is_some_and(|emulator| {
        let terminal = emulator.terminal();
        !emulator.tracker().marks_seen()
            && (terminal.scrollback_len(), terminal.cursor_y(), terminal.cursor_x()) == (0, 0, 0)
    })
}

fn paste_and_run(pane: &mut TerminalWidget, text: &str) {
    pane.paste(text);
    pane.type_text("\r");
}

/// Hex's integrated terminal dock: tabs, split panes, profiles, sessions, problems, tasks,
/// shortcuts, clipboard/clear actions, and clean PTY teardown.
pub struct Terminal {
    options: TerminalOptions,
    texts: TerminalStatusTexts,
    profiles: ProfileSet,
    profile_cache: ProfileCache,
    commands: TerminalCommands,
    history: HistoryStore,
    tabs: Vec<TerminalTab>,
    active_tab: Option<TerminalTabId>,
    next_tab_id: u64,

    palette: Option<TerminalPalette>,
    font: Font,
    font_size: f32,
    animations_enabled: bool,

    workspace_root: Option<String>,
    active_file_dir: Option<String>,
    file_exists: Option<FileExistsFn>,
    /// Where the terminal keeps what it gives the shells, `None` for shells that start as they are.
    shell_folder: Option<PathBuf>,
    /// The shells of this machine were looked for, and which WSL distributions there are isn't known yet.
    waits_for_wsl: bool,

    events: Rc<RefCell<Vec<TerminalEvent>>>,
    problems: Rc<RefCell<Vec<TerminalProblem>>>,
    pending_exits: Rc<RefCell<Vec<(TerminalTabId, Option<i32>)>>>,
    pending_tasks: Vec<PendingTask>,
    waiting_texts: Vec<WaitingText>,
    task_watches: Vec<TaskWatch>,
    /// What failed and watched commands came to.
    blocks: Summaries,

    last_session_shape: u64,
    session_dirty_timer: f32,
    last_pointer: Vec2,
    last_buttons: RefCell<Vec<TabButton>>,
    /// Where the dock was last laid out (window space), for hit-testing a file drop.
    last_bounds: Cell<Rect>,
    tab_drag: Option<TabDrag>,
    last_tab_click: Option<(TerminalTabId, f64)>,
    /// `keys.hor` files layered over Hex's defaults, the user's last.
    keys_files: Vec<PathBuf>,
    #[cfg(not(target_arch = "wasm32"))]
    wsl_prefetch: Option<WslPrefetch>,
}

impl Default for Terminal {
    fn default() -> Self {
        Self::new()
    }
}

impl Terminal {
    /// Creates an empty, side-effect-free terminal dock with Hex's standard commands registered.
    #[must_use]
    pub fn new() -> Self {
        Self::with_options(TerminalOptions::default())
    }

    /// Creates a terminal dock configured with `options` without launching shells or reading disk.
    #[must_use]
    pub fn with_options(options: TerminalOptions) -> Self {
        let mut commands = TerminalCommands::new();
        keys::register_terminal_commands(&mut commands);
        register_hex_commands(&mut commands);
        let key_problems = load_key_layers(&mut commands, &[]);
        let history_limit = options.history_limit.max(10);
        let font_size = options.font_size.clamp(6.0, 96.0);
        let animations_enabled = options.animations;
        let events: Vec<TerminalEvent> = key_problems
            .into_iter()
            .map(|text| TerminalEvent::StatusMessage { text, error: true })
            .collect();
        Self {
            options,
            texts: TerminalStatusTexts::default(),
            profiles: ProfileSet::new(),
            profile_cache: ProfileCache::default(),
            commands,
            history: HistoryStore::deferred(None, history_limit),
            tabs: Vec::new(),
            active_tab: None,
            next_tab_id: 1,
            palette: None,
            font: Font::mono(),
            font_size,
            animations_enabled,
            workspace_root: None,
            active_file_dir: None,
            file_exists: None,
            shell_folder: None,
            waits_for_wsl: false,
            blocks: Summaries::default(),
            events: Rc::new(RefCell::new(events)),
            problems: Rc::new(RefCell::new(Vec::new())),
            pending_exits: Rc::new(RefCell::new(Vec::new())),
            pending_tasks: Vec::new(),
            waiting_texts: Vec::new(),
            task_watches: Vec::new(),
            last_session_shape: 0,
            session_dirty_timer: -1.0,
            last_pointer: Vec2::ZERO,
            last_buttons: RefCell::new(Vec::new()),
            last_bounds: Cell::new(Rect::ZERO),
            tab_drag: None,
            last_tab_click: None,
            keys_files: Vec::new(),
            #[cfg(not(target_arch = "wasm32"))]
            wsl_prefetch: None,
        }
    }

    /* Configuration & Host Hooks */

    #[must_use]
    pub fn options(&self) -> &TerminalOptions {
        &self.options
    }

    pub fn set_texts(&mut self, texts: TerminalStatusTexts) {
        self.texts = texts;
        for tab in &mut self.tabs {
            for id in tab.splits.panes() {
                if let Some(pane) = tab.splits.pane_mut(id) {
                    apply_texts_to_pane(pane, &self.texts);
                }
            }
        }
    }

    pub fn set_workspace_root(&mut self, root: Option<String>) {
        self.workspace_root = root.filter(|s| !s.is_empty());
    }

    pub fn set_active_file_dir(&mut self, dir: Option<String>) {
        self.active_file_dir = dir.filter(|s| !s.is_empty());
    }

    /// Supplies a host file-existence check used when resolving compiler problems and file links.
    pub fn set_file_exists(&mut self, exists: impl Fn(&str) -> bool + 'static) {
        let shared: FileExistsFn = Rc::new(exists);
        for tab in &mut self.tabs {
            for id in tab.splits.panes() {
                if let Some(pane) = tab.splits.pane_mut(id) {
                    let check = Rc::clone(&shared);
                    pane.set_link_file_exists(move |path| check(path));
                }
            }
        }
        self.file_exists = Some(shared);
    }

    /// The folder of the terminal's own files. The scripts that the shells are started with are written into it.
    pub fn set_shell_folder(&mut self, folder: Option<PathBuf>) {
        self.shell_folder = folder;
    }

    /// Configures the history file lazily (does not touch disk until `ensure_loaded()` or `save()`).
    pub fn set_history_path(&mut self, path: Option<std::path::PathBuf>) {
        self.history = HistoryStore::deferred(path, self.options.history_limit.max(10));
    }

    /// Mutable access to the lazy [`HistoryStore`].
    pub fn history_mut(&mut self) -> &mut HistoryStore {
        &mut self.history
    }

    /// Shared command registry holding Hex's terminal commands and shortcut overrides.
    #[must_use]
    pub fn commands(&self) -> &TerminalCommands {
        &self.commands
    }

    pub fn commands_mut(&mut self) -> &mut TerminalCommands {
        &mut self.commands
    }

    /// Sets the `keys.hor` files layered over Hex's default keys (C# `KeysFiles`: the program's,
    /// then the user's) and reads them again.
    /// A file that is not there is skipped; one that does not read is said as a status message.
    pub fn set_keys_files(&mut self, files: Vec<PathBuf>) {
        self.keys_files = files;
        self.reload_keys();
    }

    /// The `keys.hor` files layered over the default keys.
    #[must_use]
    pub fn keys_files(&self) -> &[PathBuf] {
        &self.keys_files
    }

    /// Reads the default keys and every keys file again (after the user edited `keys.hor`).
    pub fn reload_keys(&mut self) {
        let problems = load_key_layers(&mut self.commands, &self.keys_files);
        for text in problems {
            self.events
                .borrow_mut()
                .push(TerminalEvent::StatusMessage { text, error: true });
        }
    }

    /// The key a terminal command is on, written like `Ctrl+Shift+T`, `""` for none.
    #[must_use]
    pub fn key_of(&self, name: &str) -> &str {
        self.commands.key_of(name)
    }

    /// Applies Horizon's shared [`TerminalSettings`] to dock options and every live pane.
    pub fn apply_settings(&mut self, settings: &TerminalSettings) {
        self.options.apply_settings(settings);
        self.animations_enabled = self.options.animations;
        self.profiles
            .set_default(self.options.default_profile.as_deref());
        self.history.set_limit(self.options.history_limit.max(10));
        for tab in &mut self.tabs {
            tab.splits.set_animated(self.animations_enabled);
            for id in tab.splits.panes() {
                if let Some(pane) = tab.splits.pane_mut(id) {
                    apply_options_to_pane(pane, &self.options);
                    #[cfg(not(target_arch = "wasm32"))]
                    if pane.shell_help().is_some()
                        && let Some(profile) = pane.profile_id().and_then(|id| self.profiles.profile_called(id))
                    {
                        integration::help(pane, profile, &self.options, self.shell_folder.as_deref());
                    }
                }
            }
        }
    }

    /// Sets an explicit terminal palette across all open panes.
    pub fn set_palette(&mut self, palette: TerminalPalette) {
        self.palette = Some(palette);
        for tab in &mut self.tabs {
            for id in tab.splits.panes() {
                if let Some(pane) = tab.splits.pane_mut(id) {
                    pane.set_palette(Some(palette));
                }
            }
        }
    }

    /// Derives and applies the terminal palette from Hex's UI [`Theme`].
    pub fn set_theme(&mut self, theme: &Theme) {
        self.set_palette(TerminalPalette::from_theme(theme));
    }

    /// Sets the terminal monospace font across all open panes.
    pub fn set_font(&mut self, font: Font) {
        self.font = font;
        for tab in &mut self.tabs {
            for id in tab.splits.panes() {
                if let Some(pane) = tab.splits.pane_mut(id) {
                    pane.set_font(self.font.clone());
                }
            }
        }
    }

    /// Sets terminal font size in logical pixels across all open panes.
    pub fn set_font_size(&mut self, px: f32) {
        if !px.is_finite() || px <= 0.0 {
            return;
        }
        let px = px.clamp(6.0, 96.0);
        self.font_size = px;
        self.options.font_size = px;
        for tab in &mut self.tabs {
            for id in tab.splits.panes() {
                if let Some(pane) = tab.splits.pane_mut(id) {
                    pane.set_font_size(px);
                }
            }
        }
    }

    /// Drains all typed events produced by the terminal dock since the last call.
    pub fn take_events(&mut self) -> Vec<TerminalEvent> {
        std::mem::take(&mut *self.events.borrow_mut())
    }

    /// Maps an `Action::Custom` string from Horizon's `Ui` action loop into a [`TerminalEvent`]
    /// and performs dock-local side effects (e.g. closing tabs on `ACTION_PANES_CLOSED`).
    pub fn handle_action(&mut self, action: &str) -> Option<TerminalEvent> {
        let active = self.active_tab;
        if let Some(target) = action.strip_prefix(ACTION_LINK_PREFIX) {
            return Some(TerminalEvent::LinkRequested {
                target: target.to_owned(),
            });
        }
        if let Some(payload) = action.strip_prefix(ACTION_REQUEST_PREFIX) {
            let tab = active?;
            return Some(TerminalEvent::HostRequest {
                tab,
                payload: payload.to_owned(),
            });
        }
        if let Some(rest) = action.strip_prefix(ACTION_BLOCK_PREFIX) {
            let tab = active?;
            return Some(TerminalEvent::BlockAction {
                tab,
                action: rest.to_owned(),
            });
        }
        match action {
            ACTION_BELL => active.map(|tab| TerminalEvent::Bell { tab }),
            ACTION_TITLE => {
                let tab = self.active_tab?;
                let title = self.tab(tab)?.title();
                Some(TerminalEvent::TitleChanged { tab, title })
            }
            ACTION_PANES => {
                self.mark_session_dirty();
                None
            }
            ACTION_PANES_CLOSED => {
                let id = self.active_tab?;
                self.close_tab(id);
                None
            }
            ACTION_EXIT => {
                self.process_pending_exits();
                None
            }
            _ => None,
        }
    }

    /* Profiles */

    #[must_use]
    pub fn profiles(&self) -> &ProfileSet {
        &self.profiles
    }

    pub fn profiles_mut(&mut self) -> &mut ProfileSet {
        &mut self.profiles
    }

    /// Selects the default shell profile by id or name.
    pub fn set_default_profile(&mut self, id: Option<&str>) {
        self.options.default_profile = id.filter(|s| !s.is_empty()).map(str::to_owned);
        self.profiles
            .set_default(self.options.default_profile.as_deref());
    }

    #[must_use]
    pub fn usual_profile(&self) -> Option<&TerminalProfile> {
        self.profiles.usual()
    }

    #[must_use]
    pub fn profile_called(&self, name: &str) -> Option<&TerminalProfile> {
        self.profiles.profile_called(name)
    }

    /// Discovers shell profiles using caller-supplied probes (never spawns a shell or reads env).
    pub fn discover_profiles_with(
        &mut self,
        platform: Platform,
        probes: &Probes<'_>,
        wsl: &WslAnswer,
    ) -> usize {
        let found = self.profile_cache.discover(platform, probes, wsl);
        self.profiles.merge_discovered(found, self.options.with_wsl)
    }

    /// Explicitly discovers installed native shells on this machine (no shell is launched).
    /// When `query_wsl` is `true` on Windows, starts a bounded background `wsl.exe -l -q`.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn discover_machine_profiles(&mut self, query_wsl: bool) -> usize {
        if query_wsl && self.options.with_wsl && self.wsl_prefetch.is_none() {
            self.wsl_prefetch = Some(WslPrefetch::start());
        }
        // Looked at first, or an answer that comes in between would never be asked for again.
        let is_answered = |asked: &WslPrefetch| matches!(asked.answer(), WslAnswer::Answered(_));
        self.waits_for_wsl = cfg!(windows) && self.options.with_wsl && !self.wsl_prefetch.as_ref().is_some_and(is_answered);
        let found = horizon_terminal::profiles::machine::discover(
            &mut self.profile_cache,
            self.wsl_prefetch.as_ref(),
        );
        let added = self.profiles.merge_discovered(found, self.options.with_wsl);
        // The usual shell may be a distribution, and the first terminal doesn't wait for the answer.
        let usual = self.options.default_profile.as_deref().and_then(|id| id.strip_prefix("wsl:"));
        match usual.filter(|_| self.waits_for_wsl) {
            Some(distribution) => added + self.profiles.merge_discovered([wsl_profile(distribution)], true),
            None => added,
        }
    }

    /// Whether [`discover_machine_profiles`](Self::discover_machine_profiles) may find more shells than there are now.
    #[must_use]
    pub fn wants_profiles(&self) -> bool {
        self.profiles.is_empty() || self.waits_for_wsl
    }

    /// The profile of the shell that the active pane of `tab` has or had.
    #[must_use]
    pub fn profile_of(&self, tab: TerminalTabId) -> Option<&TerminalProfile> {
        self.profiles.profile_called(self.tab(tab)?.active_pane()?.profile_id()?)
    }

    /* Working Directory */

    /// Resolves where a new terminal should start based on `start_in` (`"workspace"` vs `"file"`).
    #[must_use]
    pub fn resolve_cwd(
        &self,
        workspace_root: Option<&str>,
        active_file_dir: Option<&str>,
    ) -> Option<String> {
        let root = workspace_root
            .filter(|s| !s.is_empty())
            .or(self.workspace_root.as_deref());
        let file = active_file_dir
            .filter(|s| !s.is_empty())
            .or(self.active_file_dir.as_deref());
        match self.options.start_in {
            TerminalStartIn::File => file.or(root).map(str::to_owned),
            TerminalStartIn::Workspace => root.or(file).map(str::to_owned),
        }
    }

    #[must_use]
    pub fn active_cwd(&self) -> Option<String> {
        self.active_tab().and_then(TerminalTab::active_cwd)
    }

    /* Tabs & Sessions */

    #[must_use]
    pub fn tabs(&self) -> &[TerminalTab] {
        &self.tabs
    }

    #[must_use]
    pub fn tab_count(&self) -> usize {
        self.tabs.len()
    }

    #[must_use]
    pub fn active_tab_id(&self) -> Option<TerminalTabId> {
        self.active_tab
    }

    #[must_use]
    pub fn active_tab_index(&self) -> Option<usize> {
        let active = self.active_tab?;
        self.tabs.iter().position(|t| t.id == active)
    }

    #[must_use]
    pub fn active_tab(&self) -> Option<&TerminalTab> {
        let active = self.active_tab?;
        self.tabs.iter().find(|t| t.id == active)
    }

    pub fn active_tab_mut(&mut self) -> Option<&mut TerminalTab> {
        let active = self.active_tab?;
        self.tabs.iter_mut().find(|t| t.id == active)
    }

    #[must_use]
    pub fn tab(&self, id: TerminalTabId) -> Option<&TerminalTab> {
        self.tabs.iter().find(|t| t.id == id)
    }

    pub fn tab_mut(&mut self, id: TerminalTabId) -> Option<&mut TerminalTab> {
        self.tabs.iter_mut().find(|t| t.id == id)
    }

    #[must_use]
    pub fn active_pane(&self) -> Option<&TerminalWidget> {
        self.active_tab().and_then(TerminalTab::active_pane)
    }

    pub fn active_pane_mut(&mut self) -> Option<&mut TerminalWidget> {
        self.active_tab_mut().and_then(TerminalTab::active_pane_mut)
    }

    /// Opens a new terminal tab with `profile` (or usual profile) and `cwd`.
    /// Only spawns a live OS shell when `options.spawn_on_open` is `true`.
    pub fn open_tab(
        &mut self,
        profile: Option<&TerminalProfile>,
        cwd: Option<&str>,
        background: bool,
    ) -> TerminalTabId {
        let id = TerminalTabId(self.next_tab_id);
        self.next_tab_id += 1;
        let chosen = profile.cloned().or_else(|| self.profiles.usual().cloned());
        let folder = cwd
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .or_else(|| chosen.as_ref().and_then(|p| p.working_directory.clone()));
        let pane = self.build_pane(id, chosen.as_ref(), folder.as_deref());
        let mut splits = TerminalSplits::new(pane);
        splits.set_animated(self.animations_enabled);
        let tab = TerminalTab::new(id, splits, folder);
        self.tabs.push(tab);
        if !background || self.active_tab.is_none() {
            self.active_tab = Some(id);
        }
        self.mark_session_dirty();
        id
    }

    /// Opens a tab using the usual profile and `start_in` folder resolution.
    pub fn open_default_tab(
        &mut self,
        workspace_root: Option<&str>,
        active_file_dir: Option<&str>,
        background: bool,
    ) -> TerminalTabId {
        let cwd = self.resolve_cwd(workspace_root, active_file_dir);
        self.open_tab(None, cwd.as_deref(), background)
    }

    /// Mirrors C# `OpenTerminalsQuietly`: opens a background tab only when no tabs exist.
    pub fn open_tab_quietly(
        &mut self,
        workspace_root: Option<&str>,
        active_file_dir: Option<&str>,
        saved_session: Option<&Session>,
        folder_exists: &dyn Fn(&str) -> bool,
    ) {
        if !self.tabs.is_empty() {
            return;
        }
        if self.options.restore_sessions
            && let Some(session) = saved_session
            && self.restore_session(session, folder_exists, true)
        {
            return;
        }
        self.open_default_tab(workspace_root, active_file_dir, true);
    }

    /// Explicitly starts a native shell PTY inside the active pane of `tab_id`.
    /// Never called implicitly unless `options.spawn_on_open` is `true`.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn start_shell_in_tab(
        &mut self,
        tab_id: TerminalTabId,
        profile: &TerminalProfile,
        cwd: Option<&str>,
    ) -> std::io::Result<()> {
        let config = self.shell_process(profile, cwd)?;
        let pane = self
            .tabs
            .iter_mut()
            .find(|tab| tab.id == tab_id)
            .and_then(TerminalTab::active_pane_mut)
            .ok_or_else(|| {
                std::io::Error::new(std::io::ErrorKind::NotFound, "terminal tab not found")
            })?;
        pane.spawn_process(config)?;
        pane.set_profile(Some(profile), cwd);
        integration::help(pane, profile, &self.options, self.shell_folder.as_deref());
        Ok(())
    }

    /// The program that a shell's profile starts, with the script that has it say its prompts and its commands.
    #[cfg(not(target_arch = "wasm32"))]
    fn shell_process(
        &self,
        profile: &TerminalProfile,
        cwd: Option<&str>,
    ) -> std::io::Result<horizon_terminal::host::TerminalProcessConfig> {
        let folder = self.shell_folder.as_deref();
        if self.options.shell_integration
            && let Some(Err(error)) = folder.map(integration::write_scripts)
        {
            // The shell starts without them.
            let text = format!("The scripts for the shells can't be written: {error}");
            self.events.borrow_mut().push(TerminalEvent::StatusMessage { text, error: true });
        }
        integration::start(profile, cwd, &self.options, folder)
    }

    /// Explicitly launches a task command as a direct child process in `tab_id` using safe
    /// per-shell argv construction (PowerShell `-EncodedCommand`, `cmd /s /c`, WSL, POSIX `-c`).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn run_task_in_tab(
        &mut self,
        tab_id: TerminalTabId,
        key: Option<String>,
        profile: &TerminalProfile,
        folder: &str,
        command: &str,
    ) -> std::io::Result<()> {
        let (program, args) = build_task_command(profile, command);
        let config = horizon_terminal::host::TerminalProcessConfig {
            command: program,
            args,
            cwd: (!folder.is_empty()).then(|| std::path::PathBuf::from(folder)),
            ..Default::default()
        };
        self.run_process_in_tab(tab_id, key, config, Some(profile))
    }

    /// Explicitly launches `config` (argv, environment and working directory exactly as given)
    /// as the direct child process of the active pane of `tab_id` and watches its exit code.
    /// Nothing is re-parsed by a shell unless the caller put a shell in `config`.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn run_process_in_tab(
        &mut self,
        tab_id: TerminalTabId,
        key: Option<String>,
        config: horizon_terminal::host::TerminalProcessConfig,
        profile: Option<&TerminalProfile>,
    ) -> std::io::Result<()> {
        let folder = config
            .cwd
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned())
            .filter(|s| !s.is_empty());
        let pane = self
            .tab_mut(tab_id)
            .and_then(TerminalTab::active_pane_mut)
            .ok_or_else(|| {
                std::io::Error::new(std::io::ErrorKind::NotFound, "terminal tab not found")
            })?;
        pane.spawn_process(config)?;
        pane.set_profile(profile, folder.as_deref());
        if let Some(tab) = self.tab_mut(tab_id) {
            tab.keep_on_exit = true;
        }
        self.task_watches.retain(|w| w.tab != tab_id);
        self.task_watches.push(TaskWatch {
            tab: tab_id,
            key,
            before_finished: PROCESS_EXIT,
        });
        Ok(())
    }

    /// Starts a shell in the active pane of the active tab when no transport is attached yet.
    /// Returns `Ok(true)` when a shell was started and `Ok(false)` when one was already running.
    /// Explicit host action only: never called implicitly.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn ensure_shell_in_active_pane(
        &mut self,
        profile: Option<&TerminalProfile>,
        cwd: Option<&str>,
    ) -> std::io::Result<bool> {
        let Some(tab_id) = self.active_tab else {
            return Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "no terminal tab is open",
            ));
        };
        let attached = self
            .active_pane()
            .is_some_and(TerminalWidget::transport_attached);
        if attached {
            return Ok(false);
        }
        let chosen = profile
            .or_else(|| self.profile_of(tab_id))
            .or_else(|| self.profiles.usual())
            .cloned()
            .ok_or_else(|| {
                std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "no shell profile is available",
                )
            })?;
        let folder = cwd
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .or_else(|| self.tab(tab_id).and_then(TerminalTab::active_cwd))
            .or_else(|| self.resolve_cwd(None, None));
        self.start_shell_in_tab(tab_id, &chosen, folder.as_deref())?;
        Ok(true)
    }

    /// Finds a tab opened for task `key` (see [`Self::task_tab`]).
    #[must_use]
    pub fn tab_for_key(&self, key: &str) -> Option<TerminalTabId> {
        self.tabs
            .iter()
            .find(|t| t.tag.as_deref() == Some(key))
            .map(|t| t.id)
    }

    /// True while a task launched for `key` still has a watch (not yet reported finished).
    #[must_use]
    pub fn task_running(&self, key: &str) -> bool {
        self.task_watches
            .iter()
            .any(|w| w.key.as_deref() == Some(key))
            || self.pending_tasks.iter().any(|t| t.key == key)
    }

    /// Cancels the task launched for `key`: closes its PTY (killing the child process), stops
    /// watching it and reports `TaskFinished` with code `-1`. Returns `false` when `key` is not
    /// running. The tab stays open with a "Task cancelled" line so its output remains readable.
    pub fn cancel_task(&mut self, key: &str) -> bool {
        let Some(tab_id) = self.tab_for_key(key) else {
            return false;
        };
        let watched = self
            .task_watches
            .iter()
            .any(|w| w.tab == tab_id && w.key.as_deref() == Some(key));
        let pending = self.pending_tasks.iter().any(|t| t.tab == tab_id);
        if !watched && !pending {
            return false;
        }
        self.pending_tasks.retain(|t| t.tab != tab_id);
        self.task_watches.retain(|w| w.tab != tab_id);
        let output = self
            .tab(tab_id)
            .and_then(TerminalTab::active_pane)
            .and_then(TerminalWidget::emulator)
            .map(|emu| emu.terminal().all_text())
            .unwrap_or_default();
        if let Some(tab) = self.tab_mut(tab_id) {
            tab.close_all_transports();
            tab.keep_on_exit = true;
            tab.last_exit_code = Some(-1);
            if let Some(pane) = tab.active_pane_mut() {
                pane.feed_str("\r\n\x1b[2mTask cancelled\x1b[0m\r\n");
                pane.set_show_ended(false);
            }
        }
        self.events.borrow_mut().push(TerminalEvent::TaskFinished {
            tab: tab_id,
            key: Some(key.to_owned()),
            code: -1,
            output,
        });
        true
    }

    /// Reuses or opens the dedicated tab for task `key` without spawning anything and without
    /// scheduling a shell command. Mirrors the tab setup of C# `PrepareTerminalTask`.
    pub fn task_tab(
        &mut self,
        key: &str,
        title: impl Into<String>,
        folder: &str,
        profile_name: Option<&str>,
    ) -> TerminalTabId {
        if let Some(id) = self.tab_for_key(key) {
            return id;
        }
        let profile = profile_name
            .filter(|s| !s.is_empty())
            .and_then(|s| self.profiles.profile_called(s))
            .or_else(|| self.profiles.usual())
            .cloned()
            .unwrap_or_else(|| TerminalProfile::new("shell", ""));
        let id = self.open_tab(Some(&profile), Some(folder), false);
        if let Some(tab) = self.tab_mut(id) {
            tab.tag = Some(key.to_owned());
            tab.renamed = Some(title.into());
            tab.keep_on_exit = true;
        }
        id
    }

    pub fn select_tab(&mut self, id: TerminalTabId) -> bool {
        if !self.tabs.iter().any(|t| t.id == id) {
            return false;
        }
        self.active_tab = Some(id);
        if let Some(tab) = self.tab_mut(id) {
            tab.acknowledge_bell();
        }
        self.mark_session_dirty();
        true
    }

    pub fn select_tab_index(&mut self, index: usize) -> bool {
        let Some(id) = self.tabs.get(index).map(|t| t.id) else {
            return false;
        };
        self.select_tab(id)
    }

    pub fn next_tab(&mut self) -> bool {
        let Some(idx) = self.active_tab_index() else {
            return false;
        };
        if self.tabs.len() < 2 {
            return false;
        }
        self.select_tab_index((idx + 1) % self.tabs.len())
    }

    pub fn prev_tab(&mut self) -> bool {
        let Some(idx) = self.active_tab_index() else {
            return false;
        };
        if self.tabs.len() < 2 {
            return false;
        }
        self.select_tab_index((idx + self.tabs.len() - 1) % self.tabs.len())
    }

    pub fn rename_tab(&mut self, id: TerminalTabId, title: Option<String>) -> bool {
        let Some(tab) = self.tab_mut(id) else {
            return false;
        };
        tab.renamed = title.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());
        self.mark_session_dirty();
        true
    }

    /// Moves a tab `delta` places along the strip (negative is left); `false` at the ends.
    pub fn move_tab(&mut self, id: TerminalTabId, delta: isize) -> bool {
        let Some(from) = self.tabs.iter().position(|t| t.id == id) else {
            return false;
        };
        let to = from as isize + delta;
        if delta == 0 || to < 0 || to >= self.tabs.len() as isize {
            return false;
        }
        let tab = self.tabs.remove(from);
        self.tabs.insert(to as usize, tab);
        self.mark_session_dirty();
        true
    }

    /// Names the active pane (empty resets it to automatic), C# `rename_pane`.
    pub fn rename_pane(&mut self, name: Option<String>) -> bool {
        let Some(pane) = self.active_pane_mut() else {
            return false;
        };
        pane.set_pane_name(name.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()));
        self.mark_session_dirty();
        true
    }

    /// Closes a tab, tearing down all transports/PTYs inside it and selecting a neighbor.
    pub fn close_tab(&mut self, id: TerminalTabId) -> bool {
        let Some(pos) = self.tabs.iter().position(|t| t.id == id) else {
            return false;
        };
        let mut removed = self.tabs.remove(pos);
        removed.close_all_transports();
        drop(removed);
        self.pending_tasks.retain(|task| task.tab != id);
        self.waiting_texts.retain(|waiting| waiting.tab != id);
        self.task_watches.retain(|watch| watch.tab != id);
        self.blocks.forget_tab(id);
        if self.active_tab == Some(id) {
            self.active_tab = if self.tabs.is_empty() {
                None
            } else {
                Some(self.tabs[pos.min(self.tabs.len() - 1)].id)
            };
        }
        self.events
            .borrow_mut()
            .push(TerminalEvent::TabClosed { tab: id });
        self.mark_session_dirty();
        true
    }

    pub fn close_active_tab(&mut self) -> bool {
        match self.active_tab {
            Some(id) => self.close_tab(id),
            None => false,
        }
    }

    /// Cleanly tears down and removes all open tabs and PTY processes.
    pub fn close_all_tabs(&mut self) {
        let ids: Vec<TerminalTabId> = self.tabs.iter().map(|t| t.id).collect();
        for id in ids {
            self.close_tab(id);
        }
    }

    /* Splits */

    /// Splits the active tab's focused pane in `orientation`, inheriting its working directory.
    pub fn split_active(&mut self, orientation: SplitOrientation) -> Option<NodeId> {
        let active_id = self.active_tab?;
        let profile = self.profile_of(active_id).or_else(|| self.profiles.usual()).cloned();
        let cwd = self
            .tab(active_id)?
            .active_cwd()
            .or_else(|| self.resolve_cwd(None, None));
        let pane = self.build_pane(active_id, profile.as_ref(), cwd.as_deref());
        let added = self.tab_mut(active_id)?.splits.split(orientation, pane);
        if added.is_some() {
            self.mark_session_dirty();
        }
        added
    }

    /// Closes the active pane, closing the whole tab if it was the last pane.
    pub fn close_active_pane(&mut self) -> Closed {
        let Some(active_id) = self.active_tab else {
            return Closed::Nothing;
        };
        let result = self
            .tab_mut(active_id)
            .map_or(Closed::Nothing, |tab| tab.close_pane(None));
        if result == Closed::Tab {
            self.close_tab(active_id);
        } else if result == Closed::Pane {
            self.mark_session_dirty();
        }
        result
    }

    pub fn focus_pane_direction(&mut self, direction: SplitDirection) -> bool {
        self.active_tab_mut()
            .is_some_and(|tab| tab.focus_neighbour(direction))
    }

    pub fn swap_pane_direction(&mut self, direction: SplitDirection) -> bool {
        let swapped = self
            .active_tab_mut()
            .is_some_and(|tab| tab.swap_neighbour(direction));
        if swapped {
            self.mark_session_dirty();
        }
        swapped
    }

    pub fn toggle_zoom(&mut self) {
        if let Some(tab) = self.active_tab_mut() {
            tab.toggle_zoom();
        }
    }

    /* Session Capture / Restore */

    /// Captures all open tabs and split ratios into a Horizon [`Session`] (no I/O).
    #[must_use]
    pub fn capture_session(&self) -> Session {
        Session::capture(
            self.active_tab_index(),
            self.tabs.iter().map(TerminalTab::session_view),
        )
    }

    /// Restores split trees, profile ids, names, and existing folders from a [`Session`].
    /// Never launches a shell command from untrusted session data.
    pub fn restore_session(
        &mut self,
        session: &Session,
        folder_exists: &dyn Fn(&str) -> bool,
        background: bool,
    ) -> bool {
        // Without the shells of this machine a terminal would forget which one it had.
        #[cfg(not(target_arch = "wasm32"))]
        if self.profiles.is_empty() {
            self.discover_machine_profiles(false);
        }
        let profile_lookup = |id: &str| self.profiles.profile_called(id).map(|p| p.id.clone());
        let Some(plan) = session.restoration(&profile_lookup, folder_exists) else {
            return false;
        };
        let start_len = self.tabs.len();
        for tab_plan in &plan.tabs {
            let id = TerminalTabId(self.next_tab_id);
            self.next_tab_id += 1;
            let mut splits = TerminalSplits::from_plan(
                &tab_plan.tree,
                &self.profiles,
                self.options.initial_cols.max(2),
                self.options.initial_rows.max(1),
            );
            splits.set_animated(self.animations_enabled);
            for pane_id in splits.panes() {
                if let Some(pane) = splits.pane_mut(pane_id) {
                    self.wire_pane(pane, id, None, None);
                }
            }
            let mut tab = TerminalTab::new(id, splits, None);
            tab.renamed = tab_plan.title.clone();
            self.tabs.push(tab);
        }
        if !background || self.active_tab.is_none() {
            let select = (start_len + plan.current).min(self.tabs.len().saturating_sub(1));
            self.active_tab = self.tabs.get(select).map(|t| t.id);
        }
        self.mark_session_dirty();
        true
    }

    /* Input, Clipboard, Clear, Scroll, Find, Blocks, Drops */

    pub fn type_text(&mut self, text: &str) -> bool {
        let Some(pane) = self.active_pane_mut() else {
            return false;
        };
        pane.type_text(text);
        true
    }

    pub fn paste_text(&mut self, text: &str) -> bool {
        let Some(pane) = self.active_pane_mut() else {
            return false;
        };
        pane.paste(text);
        true
    }

    /// Pastes into the pane in front of `tab`. Lines that its shell would run at once are asked about first, unless
    /// `is_agreed`.
    pub fn paste_in(&mut self, tab: TerminalTabId, text: &str, is_agreed: bool) {
        let Some(pane) = self.tab_mut(tab).and_then(TerminalTab::active_pane_mut) else {
            return;
        };
        if is_agreed {
            pane.paste(text);
        } else {
            pane.paste_or_ask(text);
        }
    }

    pub fn copy_selection(&mut self) -> Option<String> {
        let text = self.active_pane()?.selected_text();
        if text.is_empty() {
            return None;
        }
        self.events
            .borrow_mut()
            .push(TerminalEvent::ClipboardWrite(text.clone()));
        Some(text)
    }

    pub fn select_all(&mut self) -> bool {
        let Some(pane) = self.active_pane_mut() else {
            return false;
        };
        pane.select_all();
        true
    }

    pub fn clear_selection(&mut self) -> bool {
        let Some(pane) = self.active_pane_mut() else {
            return false;
        };
        pane.clear_selection();
        true
    }

    /// Clears the active tab's viewport, scrollback, selection, and terminal problems.
    pub fn clear_active(&mut self) -> bool {
        let cleared = self.active_tab_mut().is_some_and(TerminalTab::clear_active);
        if cleared {
            self.clear_problems();
        }
        cleared
    }

    pub fn clear_tab(&mut self, id: TerminalTabId) -> bool {
        self.tab_mut(id).is_some_and(TerminalTab::clear_active)
    }

    pub fn scroll_to_bottom(&mut self) {
        if let Some(pane) = self.active_pane_mut() {
            pane.scroll_to_bottom();
        }
    }

    pub fn scroll_to_top(&mut self) {
        if let Some(pane) = self.active_pane_mut() {
            pane.scroll_to_top();
        }
    }

    pub fn scroll_by(&mut self, rows: isize) {
        if let Some(pane) = self.active_pane_mut() {
            pane.scroll_by(rows);
        }
    }

    pub fn begin_find(&mut self) {
        if let Some(pane) = self.active_pane_mut() {
            pane.begin_find();
        }
    }

    pub fn close_find(&mut self) {
        if let Some(pane) = self.active_pane_mut() {
            pane.close_find();
        }
    }

    pub fn find(&mut self, text: &str) -> usize {
        self.active_pane_mut().map_or(0, |pane| pane.find(text))
    }

    pub fn find_next(&mut self, direction: i32) -> bool {
        self.active_pane_mut()
            .is_some_and(|pane| pane.find_next(direction))
    }

    /// Whether the active pane's find bar is open.
    #[must_use]
    pub fn find_open(&self) -> bool {
        self.active_pane()
            .is_some_and(TerminalWidget::find_bar_open)
    }

    /// The active pane's find: `(query, match count, 1-based index of the match stepped to)`,
    /// `None` while the bar is closed. The widget paints the same numbers as `3/12` on its bar.
    #[must_use]
    pub fn find_state(&self) -> Option<(String, usize, Option<usize>)> {
        let pane = self.active_pane().filter(|p| p.find_bar_open())?;
        let (count, at) = pane.found();
        Some((pane.finding().to_owned(), count, at.map(|i| i + 1)))
    }

    /// Selects the output of the last command the active pane's shell ran (shell integration).
    pub fn select_last_output(&mut self) -> bool {
        let Some(pane) = self.active_pane_mut() else {
            return false;
        };
        match pane.last_run() {
            Some(block) => pane.select_output(&block),
            None => false,
        }
    }

    /// Copies the output of the last command to the clipboard (`ClipboardWrite`).
    pub fn copy_last_output(&mut self) -> bool {
        let Some(pane) = self.active_pane() else {
            return false;
        };
        let Some(block) = pane.last_run() else {
            return false;
        };
        let text = pane.output_of(&block);
        if text.is_empty() {
            return false;
        }
        self.events
            .borrow_mut()
            .push(TerminalEvent::ClipboardWrite(text));
        true
    }

    /// Types the last command at the prompt again and runs it.
    pub fn rerun_last_command(&mut self) -> bool {
        let Some(pane) = self.active_pane_mut() else {
            return false;
        };
        let Some(block) = pane.last_run() else {
            return false;
        };
        let command = pane.command_of(&block);
        if command.trim().is_empty() {
            return false;
        }
        pane.type_text(&format!("{command}\r"));
        true
    }

    /* Failed and watched commands */

    /// Takes in the commands the shells finished since the last call. `true` when one did.
    fn note_finished_commands(&mut self) -> bool {
        let mut any = false;
        for tab in &self.tabs {
            let Some(pane) = tab.active_pane() else {
                continue;
            };
            let Some(emulator) = pane.emulator() else {
                continue;
            };
            let tracker = emulator.tracker();
            if !self.blocks.note_finished(tab.id, tracker.finished()) {
                continue;
            }
            let Some(block) = pane.last_run() else {
                continue;
            };
            let code = block.exit.unwrap_or_else(|| tracker.last_exit());
            let command = pane.command_of(&block);
            let output = if code == 0 {
                String::new()
            } else {
                pane.output_of(&block)
            };
            let folder = tab.active_cwd().or_else(|| self.workspace_root.clone());
            self.blocks.record(&Finished {
                tab: tab.id,
                command: &command,
                code,
                seconds: pane.block_duration(&block).map(|took| took.as_secs_f32()),
                output: &output,
                folder: folder.as_deref(),
            });
            any = true;
        }
        any
    }

    /// Brings a tab with a shell to the front when the one there belongs to a task, which doesn't read what is typed.
    /// `false` when there is none.
    pub fn show_a_shell(&mut self) -> bool {
        if self.active_tab().is_some_and(|tab| tab.tag.is_none()) {
            return true;
        }
        let shell = self.tabs.iter().rev().find(|tab| tab.tag.is_none()).map(|tab| tab.id);
        shell.is_some_and(|id| self.select_tab(id))
    }

    /// Runs `text` in the pane in front, as if somebody had pasted it and pressed Enter. A shell that only just started
    /// gets it with its first prompt. `Err` says why nothing is run.
    pub fn run_text(&mut self, text: &str) -> Result<(), &'static str> {
        let text = text.trim_end_matches(['\r', '\n']);
        let (Some(tab), Some(pane)) = (self.active_tab, self.active_pane_mut()) else {
            return Err("No terminal is open");
        };
        if line_at(pane) == PromptLine::Begun {
            return Err("Something is already written in the terminal. Run it or delete it first");
        }
        if is_silent(pane) {
            self.waiting_texts.push(WaitingText { tab, text: text.to_owned(), waited: 0.0 });
        } else {
            paste_and_run(pane, text);
        }
        Ok(())
    }

    /// Hands on what waited for a shell to start. Whether something still waits.
    fn give_waiting_texts(&mut self, dt: f32) -> bool {
        for mut waiting in std::mem::take(&mut self.waiting_texts) {
            waiting.waited += dt;
            let Some(pane) = self.tab_mut(waiting.tab).and_then(TerminalTab::active_pane_mut) else {
                continue;
            };
            // Not every shell says when it is at its prompt. One that has printed something reads what is typed.
            let is_ready = match line_at(pane) {
                PromptLine::Empty => true,
                // Somebody was faster, and nothing is added to what they write.
                PromptLine::Begun => continue,
                PromptLine::Unknown => waiting.waited >= 1.0 && !is_silent(pane),
            };
            if is_ready || waiting.waited >= TASK_SHELL_STARTUP_SECS {
                paste_and_run(pane, &waiting.text);
            } else {
                self.waiting_texts.push(waiting);
            }
        }
        !self.waiting_texts.is_empty()
    }

    /// Types the command of a summary at its tab's prompt. Only at an empty prompt, so that a
    /// line the user is writing is never added to.
    fn rerun_summary(&mut self, at: usize) -> bool {
        let Some(summary) = self.blocks.get(at) else {
            return false;
        };
        let (tab_id, line) = (summary.tab, format!("{}\r", summary.command));
        let Some(pane) = self
            .tabs
            .iter_mut()
            .find(|tab| tab.id == tab_id)
            .and_then(TerminalTab::active_pane_mut)
        else {
            return false;
        };
        if line_at(pane) != PromptLine::Empty {
            return false;
        }
        pane.type_text(&line);
        if let Some(summary) = self.blocks.get_mut(at) {
            summary.running = true;
        }
        true
    }

    /// A file of the workspace was saved: types the watched commands again. Returns how many
    /// were typed and how many had no empty prompt to go to.
    pub fn rerun_saved_blocks(&mut self) -> (usize, usize) {
        let watched: Vec<usize> = self.blocks.watched().collect();
        let mut typed = 0;
        // One command for each tab: the next one would land in the running one's input
        let mut tabs: Vec<TerminalTabId> = Vec::new();
        for &at in &watched {
            let Some(tab) = self.blocks.get(at).map(|s| s.tab) else {
                continue;
            };
            if !tabs.contains(&tab) && self.rerun_summary(at) {
                tabs.push(tab);
                typed += 1;
            }
        }
        (typed, watched.len() - typed)
    }

    /// The command of the block whose prompt is on `row` of `tab`, or else its last failed
    /// command, with the end of what it wrote, for an agent to read.
    #[must_use]
    pub fn failure_report(&self, tab: TerminalTabId, row: Option<usize>) -> Option<String> {
        let report = |command: &str, output: &str| {
            format!(
                "This command failed:\n\n    {command}\n\nIts output ends with:\n\n```\n{}\n```",
                output.trim_end()
            )
        };
        if row.is_none()
            && let Some((_, summary)) = self.blocks.shown(tab)
            && summary.failed
        {
            return Some(report(&summary.command, &summary.output));
        }
        let pane = self.tab(tab)?.active_pane()?;
        let block = match row {
            Some(row) => pane.blocks().into_iter().find(|b| b.prompt_row == row)?,
            None => pane.last_run().filter(|block| block.failed())?,
        };
        let output = pane.output_of(&block);
        let mut cut = output.len().saturating_sub(MOST_REPORT_BYTES);
        while !output.is_char_boundary(cut) {
            cut += 1;
        }
        Some(report(&pane.command_of(&block), &output[cut..]))
    }

    /// Types the command of the block whose prompt is on `row` of `tab` again.
    pub fn rerun_block(&mut self, tab: TerminalTabId, row: usize) -> bool {
        let Some(pane) = self
            .tabs
            .iter_mut()
            .find(|t| t.id == tab)
            .and_then(TerminalTab::active_pane_mut)
        else {
            return false;
        };
        let Some(block) = pane.blocks().into_iter().find(|b| b.prompt_row == row) else {
            return false;
        };
        let command = pane.command_of(&block);
        if command.is_empty() {
            return false;
        }
        pane.type_text(&format!("{command}\r"));
        true
    }

    /// The line about the active tab's last command, over the top of its output.
    fn shown_summary(&self, content: Rect) -> Option<(usize, &BlockSummary, Rect)> {
        let (at, summary) = self.blocks.shown(self.active_tab?)?;
        let strip = Rect::new(
            content.x,
            content.y,
            content.width,
            STRIP_H.min(content.height),
        );
        Some((at, summary, strip))
    }

    fn press_strip(&mut self, at: usize, button: StripButton) {
        let Some(summary) = self.blocks.get(at) else {
            return;
        };
        let tab = summary.tab;
        match button {
            StripButton::Open => {
                if let Some((path, line, column)) = summary.first.clone() {
                    self.events
                        .borrow_mut()
                        .push(TerminalEvent::BlockOpen { path, line, column });
                }
            }
            StripButton::Rerun => {
                if !self.rerun_summary(at) {
                    self.events.borrow_mut().push(TerminalEvent::StatusMessage {
                        text: "Rerun waits for an empty prompt".to_owned(),
                        error: false,
                    });
                }
            }
            StripButton::AskAgent => {
                self.events.borrow_mut().push(TerminalEvent::BlockAction {
                    tab,
                    action: ASK_AGENT_ACTION.to_owned(),
                });
            }
            StripButton::OnSave => {
                if let Some(summary) = self.blocks.get_mut(at) {
                    summary.rerun_on_save = !summary.rerun_on_save;
                }
            }
            StripButton::Dismiss => {
                if let Some(summary) = self.blocks.get_mut(at) {
                    summary.visible = false;
                    summary.rerun_on_save = false;
                }
            }
        }
    }

    fn paint_strip(&self, ctx: &mut Paint<'_>, content: Rect) {
        let Some((_, summary, strip)) = self.shown_summary(content) else {
            return;
        };
        let tone = if summary.failed {
            ctx.theme.danger
        } else {
            ctx.theme.success
        };
        ctx.canvas.fill_rect(strip, ctx.theme.elevated);
        ctx.canvas
            .fill_rect(Rect::new(strip.x, strip.y, 3.0, strip.height), tone);
        ctx.canvas.fill_rect(
            Rect::new(strip.x, strip.bottom() - 1.0, strip.width, 1.0),
            ctx.theme.border,
        );
        let mut leftmost = strip.right();
        for (button, rect) in summary.buttons(strip) {
            leftmost = leftmost.min(rect.x);
            let on = button == StripButton::OnSave && summary.rerun_on_save;
            let hot = ctx.hovered && rect.contains(self.last_pointer);
            if on {
                ctx.canvas
                    .rounded_rect(rect, 4.0, ctx.theme.accent.with_alpha(0.28));
            } else if hot {
                ctx.canvas.rounded_rect(rect, 4.0, ctx.theme.hover);
            }
            let label = button.label(on);
            let size = ctx.font.measure(label, TAB_BAR_FONT_SIZE);
            ctx.canvas.text(
                ctx.font,
                label,
                Vec2::new(
                    rect.x + (rect.width - size.x) * 0.5,
                    rect.y + (rect.height - size.y) * 0.5,
                ),
                TAB_BAR_FONT_SIZE,
                ctx.theme.text,
            );
        }
        let room = Rect::new(
            strip.x + TAB_PAD_X,
            strip.y,
            (leftmost - strip.x - TAB_PAD_X * 2.0).max(0.0),
            strip.height,
        );
        let size = ctx.font.measure(&summary.headline, TAB_BAR_FONT_SIZE);
        ctx.canvas.clipped(room, |canvas| {
            canvas.text(
                ctx.font,
                &summary.headline,
                Vec2::new(room.x, room.y + (room.height - size.y) * 0.5),
                TAB_BAR_FONT_SIZE,
                ctx.theme.text,
            );
        });
    }

    pub fn jump_to_command(&mut self, direction: i32) -> bool {
        self.active_pane_mut()
            .is_some_and(|pane| pane.jump_to_command(direction))
    }

    pub fn collapse_all_blocks(&mut self) {
        if let Some(pane) = self.active_pane_mut() {
            pane.collapse_all_blocks();
        }
    }

    pub fn expand_all_blocks(&mut self) {
        if let Some(pane) = self.active_pane_mut() {
            pane.expand_all_blocks();
        }
    }

    /// The pane under `point` (window space) as of the last layout: `None` over the tab strip,
    /// outside the dock or before it was ever laid out.
    #[must_use]
    pub fn pane_at(&self, point: Vec2) -> Option<NodeId> {
        let (_, content) = Self::split_rects(self.last_bounds.get());
        if content.is_empty() || !content.contains(point) {
            return None;
        }
        let tab = self.active_tab()?;
        tab.splits
            .panes()
            .into_iter()
            .find(|id| tab.splits.pane_bounds(*id).contains(point))
            .or_else(|| tab.splits.active())
    }

    /// Whether `point` (window space) is over the dock's panes.
    #[must_use]
    pub fn is_over_pane(&self, point: Vec2) -> bool {
        self.pane_at(point).is_some()
    }

    /// Files dropped on the window at `point` (C# `DuskScene.TakeFileDrop`): over a pane their
    /// paths are typed at that shell's prompt quoted the way the shell quotes (never run) and the
    /// pane gets the keyboard. `None` when `point` is not over a pane (the host opens the file);
    /// `Some(typed)` when it was, `typed` saying whether anything reached the shell.
    pub fn handle_file_drop(&mut self, point: Vec2, paths: &[PathBuf]) -> Option<bool> {
        let id = self.pane_at(point)?;
        let tab = self.active_tab_mut()?;
        tab.splits.focus_pane(id);
        let typed = tab
            .splits
            .pane_mut(id)
            .is_some_and(|pane| pane.drop_paths(paths.iter().filter_map(|path| path.to_str())));
        self.clear_drag_hover();
        Some(typed)
    }

    /// While `files` are held over the window at `point` the pane under it says what letting go
    /// would do (a line round it and "Paste 2 paths into PowerShell"); every other pane stops
    /// saying it. `None` or no files clears them all.
    pub fn update_drag_hover(&mut self, point: Option<Vec2>, files: usize) {
        let target = point.filter(|_| files > 0).and_then(|p| self.pane_at(p));
        for tab in &mut self.tabs {
            for id in tab.splits.panes() {
                let hover =
                    (Some(id) == target && self.active_tab == Some(tab.id)).then_some(files);
                if let Some(pane) = tab.splits.pane_mut(id) {
                    pane.set_drag_hover(hover);
                }
            }
        }
    }

    /// Drops every "files held here" hint.
    pub fn clear_drag_hover(&mut self) {
        self.update_drag_hover(None, 0);
    }

    pub fn drop_paths<S: AsRef<str>>(&mut self, paths: impl IntoIterator<Item = S>) -> bool {
        self.active_pane_mut()
            .is_some_and(|pane| pane.drop_paths(paths))
    }

    pub fn drop_path(&mut self, path: &Path) -> bool {
        self.active_pane_mut()
            .is_some_and(|pane| pane.drop_path(path))
    }

    pub fn set_drag_hover(&mut self, files: Option<usize>) {
        if let Some(pane) = self.active_pane_mut() {
            pane.set_drag_hover(files);
        }
    }

    /* Problems */

    #[must_use]
    pub fn problems(&self) -> Vec<TerminalProblem> {
        self.problems.borrow().clone()
    }

    pub fn clear_problems(&mut self) {
        let mut list = self.problems.borrow_mut();
        if list.is_empty() {
            return;
        }
        list.clear();
        drop(list);
        self.events
            .borrow_mut()
            .push(TerminalEvent::ProblemsCleared);
    }

    /// Removes problems referring to `path` (called when a file is saved in the editor).
    pub fn forget_problems_for_path(&mut self, path: &str) {
        let mut list = self.problems.borrow_mut();
        let before = list.len();
        list.retain(|p| !same_path(&p.path, path));
        if list.len() != before {
            drop(list);
            self.events
                .borrow_mut()
                .push(TerminalEvent::ProblemsCleared);
        }
    }

    /* Tasks & Foreground Sampling */

    /// Prepares a task run in an existing or newly created tab, mirroring C# `PrepareTerminalTask`.
    /// Does not spawn any process automatically unless `options.spawn_on_open` is `true`
    /// or the host invokes [`Self::run_task_in_tab`].
    pub fn prepare_task(
        &mut self,
        key: impl Into<String>,
        title: impl Into<String>,
        folder: impl Into<String>,
        command: impl Into<String>,
        profile_name: Option<&str>,
    ) -> TerminalTabId {
        let key = key.into();
        let title = title.into();
        let folder = folder.into();
        let command = command.into();
        let existing = self
            .tabs
            .iter()
            .find(|t| t.tag.as_deref() == Some(key.as_str()))
            .map(|t| t.id);

        let profile = profile_name
            .filter(|s| !s.is_empty())
            .and_then(|s| self.profiles.profile_called(s))
            .or_else(|| self.profiles.usual())
            .cloned()
            .unwrap_or_else(|| TerminalProfile::new("shell", ""));

        let tab_id = if let Some(id) = existing {
            id
        } else {
            self.task_tab(&key, title, &folder, profile_name)
        };

        self.pending_tasks.retain(|t| t.tab != tab_id);
        self.pending_tasks.push(PendingTask {
            tab: tab_id,
            key,
            profile,
            folder,
            command,
            elapsed: 0.0,
            deadline: TASK_SHELL_STARTUP_SECS,
        });
        tab_id
    }

    /// Mirrors C# `TerminalView.SampleForegroundJob` across the active tab's panes.
    #[must_use]
    pub fn sample_foreground_job(&self) -> bool {
        self.active_tab()
            .is_some_and(TerminalTab::foreground_job_running)
    }

    /* Status & Shortcut Matching */

    #[must_use]
    pub fn status(&self) -> TerminalStatusSnapshot {
        let active = self.active_tab();
        let pane = active.and_then(TerminalTab::active_pane);
        let (scrolled_up, alternate_screen, ended_with) = match pane {
            Some(p) => (
                p.scroll_position().0,
                p.source().modes().alternate_screen,
                p.ended_with(),
            ),
            None => (0, false, None),
        };
        let (last_exit, at_prompt) =
            pane.and_then(TerminalWidget::emulator)
                .map_or((None, false), |emu| {
                    let tracker = emu.tracker();
                    (
                        (tracker.finished() > 0).then(|| tracker.last_exit()),
                        tracker.at_prompt(),
                    )
                });
        TerminalStatusSnapshot {
            tab_count: self.tabs.len(),
            active_tab: self.active_tab,
            active_title: active.map_or_else(String::new, TerminalTab::title),
            active_cwd: active.and_then(TerminalTab::active_cwd),
            scrolled_up,
            alternate_screen,
            running_job: active.is_some_and(TerminalTab::foreground_job_running),
            bell_count: self.tabs.iter().map(TerminalTab::total_bells).sum(),
            problem_count: self.problems.borrow().len(),
            ended_with,
            last_exit,
            at_prompt,
        }
    }

    /// Matches a focused terminal key event against Hex's registered terminal commands.
    /// Returns the command name when matched so the shell never receives that chord.
    pub fn match_shortcut(&self, key: Key, mods: Modifiers) -> Option<String> {
        let term_key = to_terminal_key(key)?;
        let term_mods = to_terminal_mods(mods);
        let press = KeyPress::from_input(term_key, term_mods)?;
        if belongs_to_the_program(key, mods) && self.program_has_the_screen() {
            return None;
        }
        let command = self.commands.match_press(press)?;
        Some(command.name().to_owned())
    }

    /// Whether a program such as an editor or a pager has the screen of the pane in front.
    fn program_has_the_screen(&self) -> bool {
        let pane = self.active_tab().and_then(TerminalTab::active_pane);
        pane.is_some_and(|pane| pane.source().modes().alternate_screen)
    }

    /// Every command of the terminal as `(name, "title   key")`, for the command list.
    #[must_use]
    pub fn command_entries(&self) -> Vec<(String, String)> {
        self.commands
            .all()
            .iter()
            .filter(|c| !c.name().starts_with("hex_") && c.name() != "ask_rename")
            .map(|c| {
                let key = c.key();
                let label = if key.is_empty() {
                    c.title().to_owned()
                } else {
                    format!("{}   {key}", c.title())
                };
                (c.name().to_owned(), label)
            })
            .collect()
    }

    /// The history, newest first, for `history_search`.
    pub fn history_lines(&mut self) -> Vec<String> {
        self.history.ensure_loaded();
        self.history
            .lines()
            .iter()
            .rev()
            .take(HISTORY_SEARCH_LINES)
            .cloned()
            .collect()
    }

    /// Runs a terminal command by name (the names of C# `keys.hor` and Hex's own `hex_*` ones).
    /// Dock-local commands run here; the ones that need Hex (a prompt, the palette, settings)
    /// emit a typed [`TerminalEvent`]. `false` when nothing ran.
    pub fn run_command(&mut self, name: &str) -> bool {
        match name {
            "hex_new_terminal" | "new_tab" => {
                self.open_default_tab(None, None, false);
                true
            }
            "new_tab_with" => self.say(TerminalEvent::ChooseShellRequested),
            "close_tab" | "close_whole_tab" => self.close_active_tab(),
            "close_pane" => self.close_active_pane() != Closed::Nothing,
            "split_right" => self.split_active(SplitOrientation::Horizontal).is_some(),
            "split_down" => self.split_active(SplitOrientation::Vertical).is_some(),
            "focus_left" => self.focus_pane_direction(SplitDirection::Left),
            "focus_right" => self.focus_pane_direction(SplitDirection::Right),
            "focus_up" => self.focus_pane_direction(SplitDirection::Up),
            "focus_down" => self.focus_pane_direction(SplitDirection::Down),
            "swap_pane_left" => self.swap_pane_direction(SplitDirection::Left),
            "swap_pane_right" => self.swap_pane_direction(SplitDirection::Right),
            "swap_pane_up" => self.swap_pane_direction(SplitDirection::Up),
            "swap_pane_down" => self.swap_pane_direction(SplitDirection::Down),
            "scroll_top" => {
                self.scroll_to_top();
                true
            }
            "scroll_bottom" => {
                self.scroll_to_bottom();
                true
            }
            "clear" => self.clear_active(),
            "copy" => self.copy_selection().is_some(),
            "select_all" => self.select_all(),
            "find" => {
                self.begin_find();
                true
            }
            "find_next" => self.find_next(1),
            "find_previous" => self.find_next(-1),
            "find_clear" => {
                self.close_find();
                true
            }
            "toggle_zoom" | "zoom_pane" => {
                self.toggle_zoom();
                true
            }
            "next_tab" => self.next_tab(),
            "prev_tab" | "previous_tab" => self.prev_tab(),
            "tab_1" => self.select_tab_index(0),
            "tab_2" => self.select_tab_index(1),
            "tab_3" => self.select_tab_index(2),
            "tab_4" => self.select_tab_index(3),
            "tab_5" => self.select_tab_index(4),
            "move_tab_left" => self.active_tab.is_some_and(|id| self.move_tab(id, -1)),
            "move_tab_right" => self.active_tab.is_some_and(|id| self.move_tab(id, 1)),
            "rename_tab" | "ask_rename" => match self.active_tab() {
                Some(tab) => {
                    let event = TerminalEvent::RenameRequested {
                        tab: tab.id,
                        current: tab.title(),
                    };
                    self.say(event)
                }
                None => false,
            },
            "rename_pane" => match (self.active_tab, self.active_pane()) {
                (Some(tab), Some(pane)) => {
                    let current = pane.pane_name().unwrap_or_default().to_owned();
                    self.say(TerminalEvent::RenamePaneRequested { tab, current })
                }
                _ => false,
            },
            "previous_command" | "jump_previous_command" => self.jump_to_command(-1),
            "next_command" | "jump_next_command" => self.jump_to_command(1),
            "select_output" => self.select_last_output(),
            "copy_output" => self.copy_last_output(),
            "rerun" => self.rerun_last_command(),
            "list_commands" | "keys" => {
                let entries = self.command_entries();
                self.say(TerminalEvent::CommandListRequested { entries })
            }
            "history_search" => {
                let lines = self.history_lines();
                self.say(TerminalEvent::HistorySearchRequested { lines })
            }
            "clear_history" => {
                self.history.clear();
                true
            }
            "zoom_in" => self.say(TerminalEvent::ZoomRequested { steps: 1.0 }),
            "zoom_out" => self.say(TerminalEvent::ZoomRequested { steps: -1.0 }),
            "zoom_reset" => self.say(TerminalEvent::ZoomRequested { steps: 0.0 }),
            "open_keys" => self.say(TerminalEvent::OpenKeysRequested),
            "hex_palette" | "palette" => self.say(TerminalEvent::PaletteRequested),
            "open_settings" => self.say(TerminalEvent::SettingsRequested),
            "history_toggle" | "run_in_split" | "broadcast" => {
                self.say(TerminalEvent::Unavailable {
                    command: name.to_owned(),
                })
            }
            other if self.commands.contains(other) => self.say(TerminalEvent::CommandTriggered {
                name: other.to_owned(),
            }),
            _ => false,
        }
    }

    /// Queues an event for the host and says the command ran.
    fn say(&mut self, event: TerminalEvent) -> bool {
        self.events.borrow_mut().push(event);
        true
    }

    /* Internal Pane Setup & Lifecycle */

    fn build_pane(
        &mut self,
        tab_id: TerminalTabId,
        profile: Option<&TerminalProfile>,
        cwd: Option<&str>,
    ) -> TerminalWidget {
        let mut pane = TerminalWidget::new(
            self.options.initial_cols.max(2),
            self.options.initial_rows.max(1),
        );
        self.wire_pane(&mut pane, tab_id, profile, cwd);

        #[cfg(not(target_arch = "wasm32"))]
        if let Some(prof) = profile
            && self.options.spawn_on_open
        {
            let started = self.shell_process(prof, cwd).and_then(|config| pane.spawn_process(config));
            if let Err(error) = started {
                let message = error.to_string();
                self.events.borrow_mut().push(TerminalEvent::TransportError { tab: tab_id, message });
            }
            integration::help(&mut pane, prof, &self.options, self.shell_folder.as_deref());
        }
        pane
    }

    fn wire_pane(
        &self,
        pane: &mut TerminalWidget,
        tab_id: TerminalTabId,
        profile: Option<&TerminalProfile>,
        cwd: Option<&str>,
    ) {
        if profile.is_some() || cwd.is_some() {
            pane.set_profile(profile, cwd);
        }
        pane.set_font(self.font.clone());
        pane.set_font_size(self.font_size);
        if let Some(palette) = self.palette {
            pane.set_palette(Some(palette));
        }
        apply_options_to_pane(pane, &self.options);
        apply_texts_to_pane(pane, &self.texts);

        let events = Rc::clone(&self.events);
        pane.set_on_title(move |title| {
            events.borrow_mut().push(TerminalEvent::TitleChanged {
                tab: tab_id,
                title: title.to_owned(),
            });
        });

        let events = Rc::clone(&self.events);
        pane.set_on_transport_error(move |message| {
            events.borrow_mut().push(TerminalEvent::TransportError {
                tab: tab_id,
                message: message.to_owned(),
            });
        });

        let exits = Rc::clone(&self.pending_exits);
        pane.set_on_exit(move |code| {
            exits.borrow_mut().push((tab_id, code));
        });

        let events = Rc::clone(&self.events);
        pane.set_on_file_link(move |link| {
            events
                .borrow_mut()
                .push(TerminalEvent::FileLinkRequested(link));
        });

        let events = Rc::clone(&self.events);
        pane.set_on_restart(move || {
            events
                .borrow_mut()
                .push(TerminalEvent::RestartRequested { tab: tab_id });
        });

        let events = Rc::clone(&self.events);
        pane.set_on_right_click_paste(move || {
            events.borrow_mut().push(TerminalEvent::PasteRequested { tab: tab_id });
        });

        let events = Rc::clone(&self.events);
        pane.set_on_menu(move |at| events.borrow_mut().push(TerminalEvent::MenuRequested { at, of_tab: false }));

        let events = Rc::clone(&self.events);
        pane.set_on_paste_of_lines(move |text| {
            events.borrow_mut().push(TerminalEvent::PasteOfLines { tab: tab_id, text: text.to_owned() });
        });

        if let Some(exists) = &self.file_exists {
            let check = Rc::clone(exists);
            pane.set_link_file_exists(move |path| check(path));
        }

        let problems = Rc::clone(&self.problems);
        let events = Rc::clone(&self.events);
        let exists = self.file_exists.clone();
        let fallback_cwd = cwd.map(str::to_owned);
        pane.set_problem_reader(ProblemReader::shipped(), move |raw| {
            let problem = TerminalProblem::from_horizon(raw, fallback_cwd.as_deref());
            if let Some(check) = &exists
                && problem.path.contains(['/', '\\', '.'])
                && !check(&problem.path)
            {
                return;
            }
            let mut list = problems.borrow_mut();
            if list.iter().any(|existing| existing.same_as(&problem)) {
                return;
            }
            list.push(problem.clone());
            drop(list);
            events.borrow_mut().push(TerminalEvent::Problem(problem));
        });
    }

    fn process_pending_exits(&mut self) {
        let exits = std::mem::take(&mut *self.pending_exits.borrow_mut());
        for (tab_id, code) in exits {
            let exit_code = code.unwrap_or(-1);
            let mut keep = false;
            if let Some(pos) = self.task_watches.iter().position(|w| w.tab == tab_id) {
                let watch = self.task_watches.remove(pos);
                let output = self
                    .tab(tab_id)
                    .and_then(TerminalTab::active_pane)
                    .and_then(TerminalWidget::emulator)
                    .map(|emu| emu.terminal().all_text())
                    .unwrap_or_default();
                let banner = self.texts.format_task_ended(exit_code);
                if let Some(tab) = self.tab_mut(tab_id) {
                    tab.keep_on_exit = true;
                    tab.last_exit_code = Some(exit_code);
                    if let Some(pane) = tab.active_pane_mut() {
                        pane.feed_str(&format!("\r\n\x1b[2m{banner}\x1b[0m\r\n"));
                        pane.set_show_ended(false);
                    }
                }
                self.events.borrow_mut().push(TerminalEvent::TaskFinished {
                    tab: tab_id,
                    key: watch.key,
                    code: exit_code,
                    output,
                });
                keep = true;
            } else if let Some(tab) = self.tab_mut(tab_id) {
                tab.last_exit_code = Some(exit_code);
                keep = tab.keep_on_exit;
            }
            if !keep && self.options.close_on_exit && exit_code == 0 {
                self.close_tab(tab_id);
            }
        }
    }

    fn update_tasks(&mut self, dt: f32) {
        let mut ready = Vec::new();
        for (index, task) in self.pending_tasks.iter_mut().enumerate() {
            task.elapsed += dt;
            let Some(tab) = self.tabs.iter().find(|t| t.id == task.tab) else {
                ready.push((index, TaskRoute::Process));
                continue;
            };
            let (marks_seen, at_prompt) = tab
                .active_pane()
                .and_then(TerminalWidget::emulator)
                .map_or((false, false), |emu| {
                    (emu.tracker().marks_seen(), emu.tracker().at_prompt())
                });
            let route = choose_task_route(marks_seen, at_prompt, task.elapsed >= task.deadline);
            if route != TaskRoute::Wait {
                ready.push((index, route));
            }
        }
        for (index, route) in ready.into_iter().rev() {
            let task = self.pending_tasks.remove(index);
            if self.tab(task.tab).is_none() {
                continue;
            }
            match route {
                TaskRoute::Interactive => {
                    let started = self
                        .tab_mut(task.tab)
                        .and_then(TerminalTab::active_pane_mut)
                        .map(|pane| {
                            let before = pane.emulator().map_or(0, |emu| emu.tracker().finished());
                            pane.type_text(&format!("{}\r", task.command));
                            before
                        });
                    if let Some(before) = started {
                        self.task_watches.push(TaskWatch {
                            tab: task.tab,
                            key: Some(task.key),
                            before_finished: before,
                        });
                    }
                }
                TaskRoute::Process => {
                    // No shell produced integration marks in time: run the command as a direct
                    // child process so its exit code is reliable (C# `TaskTerminalLaunch.Process`).
                    // The task was explicitly requested by the host through `prepare_task`.
                    #[cfg(not(target_arch = "wasm32"))]
                    if let Err(error) = self.run_task_in_tab(
                        task.tab,
                        Some(task.key.clone()),
                        &task.profile,
                        &task.folder,
                        &task.command,
                    ) {
                        let message = error.to_string();
                        let mut events = self.events.borrow_mut();
                        events.push(TerminalEvent::TransportError {
                            tab: task.tab,
                            message: message.clone(),
                        });
                        events.push(TerminalEvent::TaskFinished {
                            tab: task.tab,
                            key: Some(task.key),
                            code: -1,
                            output: message,
                        });
                    }
                    #[cfg(target_arch = "wasm32")]
                    self.task_watches.push(TaskWatch {
                        tab: task.tab,
                        key: Some(task.key),
                        before_finished: PROCESS_EXIT,
                    });
                }
                TaskRoute::Wait => {}
            }
        }

        // Check interactive tasks that completed via OSC 133 D + A.
        let mut done = Vec::new();
        for (index, watch) in self.task_watches.iter().enumerate() {
            if watch.before_finished == PROCESS_EXIT {
                continue;
            }
            let Some(tab) = self.tabs.iter().find(|t| t.id == watch.tab) else {
                done.push((index, None));
                continue;
            };
            let Some(emu) = tab.active_pane().and_then(TerminalWidget::emulator) else {
                continue;
            };
            let tracker = emu.tracker();
            if tracker.finished() > watch.before_finished && tracker.at_prompt() {
                let code = tracker.last_exit();
                let blocks = tracker.blocks(emu.terminal());
                let output = horizon_terminal::line_syntax::last_output(emu.terminal(), &blocks);
                done.push((index, Some((watch.tab, watch.key.clone(), code, output))));
            }
        }
        for (index, finished) in done.into_iter().rev() {
            self.task_watches.remove(index);
            if let Some((tab, key, code, output)) = finished {
                self.events.borrow_mut().push(TerminalEvent::TaskFinished {
                    tab,
                    key,
                    code,
                    output,
                });
            }
        }
    }

    fn mark_session_dirty(&mut self) {
        let shape = self.session_shape();
        if shape != self.last_session_shape {
            self.last_session_shape = shape;
            if !self.tabs.is_empty() {
                self.session_dirty_timer = SESSION_DEBOUNCE_SECS;
            }
        }
    }

    fn session_shape(&self) -> u64 {
        let mut hash = self.tabs.len() as u64 * 7919 + self.active_tab_index().unwrap_or(0) as u64;
        for tab in &self.tabs {
            hash = hash.wrapping_mul(31).wrapping_add(tab.pane_count() as u64);
        }
        hash
    }

    /* Geometry & Tab Strip */

    fn new_terminal_button(content: Rect) -> Rect {
        let width = 144.0_f32.min(content.width);
        let height = 28.0_f32.min(content.height);
        Rect::new(
            content.center().x - width * 0.5,
            (content.center().y + 5.0).min(content.bottom() - height),
            width,
            height,
        )
    }

    fn split_rects(bounds: Rect) -> (Rect, Rect) {
        let bar_h = TAB_BAR_HEIGHT.min(bounds.height.max(0.0));
        let bar = Rect::new(bounds.x, bounds.y, bounds.width, bar_h);
        let content = Rect::new(
            bounds.x,
            bounds.y + bar_h,
            bounds.width,
            (bounds.height - bar_h).max(0.0),
        );
        (bar, content)
    }

    fn layout_tab_bar(&self, bar: Rect, font: &Font) -> Vec<TabButton> {
        let mut buttons = Vec::new();
        let mut right = bar.right() - 6.0;

        // Right-aligned toolbar actions
        let actions: &[(&str, TabButtonKind)] = &[
            (&self.texts.zoom_label, TabButtonKind::ToggleZoom),
            (&self.texts.find_label, TabButtonKind::ToggleFind),
            (&self.texts.clear_label, TabButtonKind::ClearActive),
            (&self.texts.split_label, TabButtonKind::SplitRight),
        ];
        for (label, kind) in actions {
            let w = font.measure(label, TAB_BAR_FONT_SIZE).x + 14.0;
            if right - w < bar.x + 80.0 {
                break;
            }
            let rect = Rect::new(right - w, bar.y + 4.0, w, (bar.height - 8.0).max(0.0));
            buttons.push(TabButton { rect, kind: *kind });
            right -= w + 4.0;
        }

        let status = self.status();
        if status.return_live_visible() {
            let label = &self.texts.return_live;
            let w = font.measure(label, TAB_BAR_FONT_SIZE).x + 14.0;
            if right - w > bar.x + 80.0 {
                let rect = Rect::new(right - w, bar.y + 4.0, w, (bar.height - 8.0).max(0.0));
                buttons.push(TabButton {
                    rect,
                    kind: TabButtonKind::ReturnLive,
                });
                right -= w + 6.0;
            }
        }

        // Left-aligned tabs + new tab button
        let mut x = bar.x + 6.0;
        for tab in &self.tabs {
            let title = tab.title();
            let text_w = font.measure(&title, TAB_BAR_FONT_SIZE).x.min(180.0);
            let w = (TAB_PAD_X + text_w + 6.0 + TAB_CLOSE_W).min((right - x).max(0.0));
            if w < 32.0 {
                break;
            }
            let close_rect = Rect::new(
                x + w - TAB_CLOSE_W - 2.0,
                bar.y + 4.0,
                TAB_CLOSE_W,
                (bar.height - 8.0).max(0.0),
            );
            let select_rect = Rect::new(
                x,
                bar.y + 2.0,
                (w - TAB_CLOSE_W - 2.0).max(0.0),
                (bar.height - 4.0).max(0.0),
            );
            buttons.push(TabButton {
                rect: select_rect,
                kind: TabButtonKind::SelectTab(tab.id),
            });
            buttons.push(TabButton {
                rect: close_rect,
                kind: TabButtonKind::CloseTab(tab.id),
            });
            x += w + 4.0;
        }

        let plus_w = 24.0;
        if x + plus_w <= right {
            buttons.push(TabButton {
                rect: Rect::new(x, bar.y + 4.0, plus_w, (bar.height - 8.0).max(0.0)),
                kind: TabButtonKind::NewTab,
            });
        }
        buttons
    }

    /// The button under `point` on the tab strip.
    fn bar_button_at(&self, point: Vec2) -> Option<TabButtonKind> {
        self.last_buttons
            .borrow()
            .iter()
            .find(|b| b.rect.contains(point))
            .map(|b| b.kind)
    }

    /// Mouse on the tab strip (C# `TerminalPanel` tabs): left selects, a second press on the same
    /// tab renames it, dragging a tab along the strip moves it, middle closes, right asks for the
    /// tab menu (rename, split right, kill). Returns `true` when the event was the strip's.
    fn handle_bar_pointer(
        &mut self,
        ctx: &mut EventCtx,
        pointer: &horizon_input::Pointer,
        time: f64,
        bar: Rect,
    ) -> bool {
        let point = pointer.position;
        match pointer.phase {
            Phase::Move => {
                let Some(drag) = self.tab_drag else {
                    return false;
                };
                if let Some(TabButtonKind::SelectTab(over)) = self.bar_button_at(point)
                    && over != drag.tab
                    && let (Some(from), Some(to)) = (
                        self.tabs.iter().position(|t| t.id == drag.tab),
                        self.tabs.iter().position(|t| t.id == over),
                    )
                {
                    self.move_tab(drag.tab, to as isize - from as isize);
                    ctx.redraw();
                }
                ctx.consume();
                true
            }
            Phase::Up | Phase::Cancel => {
                if self.tab_drag.take().is_some() {
                    ctx.release();
                    ctx.consume();
                    ctx.redraw();
                    return true;
                }
                false
            }
            Phase::Down => {
                if !bar.contains(point) {
                    return false;
                }
                let hit = self.bar_button_at(point);
                match (pointer.button, hit) {
                    (MouseButton::Left, Some(kind)) => {
                        if let TabButtonKind::SelectTab(id) = kind {
                            let again = self.last_tab_click.is_some_and(|(tab, at)| {
                                tab == id && time - at < TAB_DOUBLE_CLICK_SECS
                            });
                            self.last_tab_click = Some((id, time));
                            if again {
                                self.last_tab_click = None;
                                self.select_tab(id);
                                if let Some(current) = self.tab(id).map(TerminalTab::title) {
                                    self.say(TerminalEvent::RenameRequested { tab: id, current });
                                }
                            } else {
                                self.handle_bar_click(kind);
                                self.tab_drag = Some(TabDrag { tab: id });
                                ctx.capture();
                            }
                        } else {
                            self.handle_bar_click(kind);
                        }
                        ctx.consume();
                        ctx.redraw();
                        true
                    }
                    (
                        MouseButton::Middle,
                        Some(TabButtonKind::SelectTab(id) | TabButtonKind::CloseTab(id)),
                    ) => {
                        self.close_tab(id);
                        ctx.consume();
                        ctx.redraw();
                        true
                    }
                    (
                        MouseButton::Right,
                        Some(TabButtonKind::SelectTab(id) | TabButtonKind::CloseTab(id)),
                    ) => {
                        self.select_tab(id);
                        self.say(TerminalEvent::MenuRequested { at: point, of_tab: true });
                        ctx.consume();
                        ctx.redraw();
                        true
                    }
                    _ => false,
                }
            }
        }
    }

    fn handle_bar_click(&mut self, kind: TabButtonKind) {
        match kind {
            TabButtonKind::SelectTab(id) => {
                self.select_tab(id);
            }
            TabButtonKind::CloseTab(id) => {
                self.close_tab(id);
            }
            TabButtonKind::NewTab => {
                self.open_default_tab(None, None, false);
            }
            TabButtonKind::SplitRight => {
                self.split_active(SplitOrientation::Horizontal);
            }
            TabButtonKind::ClearActive => {
                self.clear_active();
            }
            TabButtonKind::ToggleFind => {
                let open = self
                    .active_pane()
                    .is_some_and(TerminalWidget::find_bar_open);
                if open {
                    self.close_find();
                } else {
                    self.begin_find();
                }
            }
            TabButtonKind::ToggleZoom => {
                self.toggle_zoom();
            }
            TabButtonKind::ReturnLive => {
                self.scroll_to_bottom();
            }
        }
    }

    fn paint_tab_bar(
        &self,
        canvas: &mut Canvas,
        bar: Rect,
        font: &Font,
        theme: &Theme,
        scale: f32,
    ) {
        let ground = towards(theme.surface, theme.background, 0.35).with_alpha(1.0);
        canvas.fill_rect(bar, ground);
        canvas.fill_rect(
            Rect::new(bar.x, bar.bottom() - 1.0, bar.width, 1.0),
            theme.border,
        );

        let buttons = self.layout_tab_bar(bar, font);
        let line_h = font.line_height(TAB_BAR_FONT_SIZE);

        for button in &buttons {
            let hovered = button.rect.contains(self.last_pointer);
            match button.kind {
                TabButtonKind::SelectTab(id) => {
                    let active = self.active_tab == Some(id);
                    let tab = self.tabs.iter().find(|t| t.id == id);
                    if active {
                        canvas.fill_rect(
                            Rect::new(
                                button.rect.x,
                                button.rect.y,
                                button.rect.width + TAB_CLOSE_W,
                                button.rect.height + 2.0,
                            ),
                            theme.surface,
                        );
                        canvas.fill_rect(
                            Rect::new(
                                button.rect.x,
                                bar.bottom() - 2.0,
                                button.rect.width + TAB_CLOSE_W,
                                2.0,
                            ),
                            theme.accent,
                        );
                    } else if hovered {
                        canvas.rounded_rect(button.rect, 3.0, theme.text.with_alpha(0.08));
                    }
                    if let Some(tab) = tab {
                        let title = tab.title();
                        let layout =
                            font.layout_shared(&title, TAB_BAR_FONT_SIZE, &TextOptions::default());
                        let ink = if active { theme.text } else { theme.muted };
                        let y = button.rect.y + ((button.rect.height - line_h) * 0.5).max(0.0);
                        canvas.draw_text(
                            font,
                            &layout,
                            Vec2::new(button.rect.x + TAB_PAD_X, y),
                            TAB_BAR_FONT_SIZE,
                            scale,
                            ink,
                        );
                        if tab.has_bell {
                            canvas.rounded_rect(
                                Rect::new(
                                    button.rect.x + 3.0,
                                    bar.y + bar.height * 0.5 - 2.0,
                                    4.0,
                                    4.0,
                                ),
                                2.0,
                                theme.accent,
                            );
                        }
                    }
                }
                TabButtonKind::CloseTab(_) => {
                    if hovered {
                        canvas.rounded_rect(button.rect, 3.0, theme.danger.with_alpha(0.25));
                    }
                    let layout = font.layout_shared(
                        &self.texts.close_label,
                        TAB_BAR_FONT_SIZE,
                        &TextOptions::default(),
                    );
                    let w = font.measure(&self.texts.close_label, TAB_BAR_FONT_SIZE).x;
                    let y = button.rect.y + ((button.rect.height - line_h) * 0.5).max(0.0);
                    let x = button.rect.x + ((button.rect.width - w) * 0.5).max(0.0);
                    canvas.draw_text(
                        font,
                        &layout,
                        Vec2::new(x, y),
                        TAB_BAR_FONT_SIZE,
                        scale,
                        if hovered { theme.text } else { theme.muted },
                    );
                }
                TabButtonKind::NewTab
                | TabButtonKind::SplitRight
                | TabButtonKind::ClearActive
                | TabButtonKind::ToggleFind
                | TabButtonKind::ToggleZoom
                | TabButtonKind::ReturnLive => {
                    let (label, accent) = match button.kind {
                        TabButtonKind::NewTab => (self.texts.new_tab_label.as_str(), false),
                        TabButtonKind::SplitRight => (self.texts.split_label.as_str(), false),
                        TabButtonKind::ClearActive => (self.texts.clear_label.as_str(), false),
                        TabButtonKind::ToggleFind => (self.texts.find_label.as_str(), false),
                        TabButtonKind::ToggleZoom => (self.texts.zoom_label.as_str(), false),
                        TabButtonKind::ReturnLive => (self.texts.return_live.as_str(), true),
                        _ => unreachable!(),
                    };
                    let fill = if accent {
                        theme.accent.with_alpha(if hovered { 0.35 } else { 0.2 })
                    } else if hovered {
                        theme.text.with_alpha(0.1)
                    } else {
                        Color::TRANSPARENT
                    };
                    if fill.a > 0.0 {
                        canvas.rounded_rect(button.rect, 3.0, fill);
                    }
                    let layout =
                        font.layout_shared(label, TAB_BAR_FONT_SIZE, &TextOptions::default());
                    let w = font.measure(label, TAB_BAR_FONT_SIZE).x;
                    let x = button.rect.x + ((button.rect.width - w) * 0.5).max(0.0);
                    let y = button.rect.y + ((button.rect.height - line_h) * 0.5).max(0.0);
                    canvas.draw_text(
                        font,
                        &layout,
                        Vec2::new(x, y),
                        TAB_BAR_FONT_SIZE,
                        scale,
                        if accent { theme.accent } else { theme.text },
                    );
                }
            }
        }
        *self.last_buttons.borrow_mut() = buttons;
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        for tab in &mut self.tabs {
            tab.close_all_transports();
        }
    }
}

impl Widget for Terminal {
    fn measure(&self, font: &Font, available: Vec2) -> Vec2 {
        let content = self.active_tab().map_or(Vec2::new(480.0, 200.0), |tab| {
            tab.splits.measure(font, available)
        });
        Vec2::new(content.x, content.y + TAB_BAR_HEIGHT)
    }

    fn focusable(&self) -> bool {
        true
    }

    fn accepts_text(&self) -> bool {
        true
    }

    fn wants_tab(&self) -> bool {
        true
    }

    fn accepts_scroll(&self) -> bool {
        true
    }

    fn cursor(&self, bounds: Rect, point: Vec2) -> Option<Cursor> {
        let (bar, content) = Self::split_rects(bounds);
        if bar.contains(point) {
            let over_btn = self
                .last_buttons
                .borrow()
                .iter()
                .any(|b| b.rect.contains(point));
            return Some(if over_btn {
                Cursor::Pointer
            } else {
                Cursor::Default
            });
        }
        if self.tabs.is_empty() && Self::new_terminal_button(content).contains(point) {
            return Some(Cursor::Pointer);
        }
        if let Some((_, summary, strip)) = self.shown_summary(content)
            && strip.contains(point)
        {
            return Some(if summary.button_at(strip, point).is_some() {
                Cursor::Pointer
            } else {
                Cursor::Default
            });
        }
        self.active_tab()?.splits.cursor(content, point)
    }

    fn tooltip_at(&self, bounds: Rect, point: Vec2) -> Option<String> {
        let (_, content) = Self::split_rects(bounds);
        (self.tabs.is_empty() && Self::new_terminal_button(content).contains(point))
            .then(|| crate::settings::keys_shown("New Terminal (Ctrl+Shift+`)"))
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        if !ctx.enabled {
            return;
        }
        let full_bounds = ctx.bounds;
        self.last_bounds.set(full_bounds);
        let (bar, content) = Self::split_rects(full_bounds);

        if self.tabs.is_empty()
            && let InputEvent::MouseMotion(position) = &event.event
        {
            let button = Self::new_terminal_button(content);
            let changed = button.contains(*position) != button.contains(self.last_pointer);
            self.last_pointer = *position;
            if changed {
                ctx.redraw();
            }
        }
        if let InputEvent::Pointer(pointer) = &event.event {
            self.last_pointer = pointer.position;
            if self.tabs.is_empty()
                && pointer.button == MouseButton::Left
                && pointer.phase == Phase::Down
                && Self::new_terminal_button(content).contains(pointer.position)
            {
                ctx.emit(Action::Custom("terminal.new-tab".to_owned()));
                ctx.consume();
                ctx.redraw();
                return;
            }
            if self.handle_bar_pointer(ctx, pointer, event.time, bar) {
                return;
            }
            // The line over the output takes its own presses, the shell never sees them
            if let Some((at, summary, strip)) = self.shown_summary(content)
                && strip.contains(pointer.position)
                && pointer.phase == Phase::Down
            {
                if pointer.button == MouseButton::Left
                    && let Some(button) = summary.button_at(strip, pointer.position)
                {
                    self.press_strip(at, button);
                }
                ctx.consume();
                ctx.redraw();
                return;
            }
        }

        if let InputEvent::Key {
            key, down: true, ..
        } = event.event
            && ctx.focused
            && let Some(cmd) = self.match_shortcut(key, event.modifiers)
        {
            self.run_command(&cmd);
            ctx.consume();
            ctx.redraw();
            return;
        }

        if let Some(tab) = self.active_tab_mut() {
            ctx.bounds = content;
            tab.splits.event(ctx, event);
            ctx.bounds = full_bounds;
        }
    }

    fn tick(&mut self, ctx: &mut EventCtx, dt: f32) {
        let dt = if dt.is_finite() {
            dt.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let full_bounds = ctx.bounds;
        self.last_bounds.set(full_bounds);
        let (_, content) = Self::split_rects(full_bounds);
        let active_id = self.active_tab;

        for tab in &mut self.tabs {
            ctx.bounds = content;
            tab.splits.tick(ctx, dt);
            ctx.bounds = full_bounds;
            if tab.sync_bell(active_id == Some(tab.id)) {
                self.events
                    .borrow_mut()
                    .push(TerminalEvent::Bell { tab: tab.id });
                ctx.redraw();
            }
        }

        self.process_pending_exits();
        self.update_tasks(dt);
        if self.give_waiting_texts(dt) {
            ctx.redraw();
        }
        if self.note_finished_commands() {
            ctx.redraw();
        }

        if self.session_dirty_timer > 0.0 {
            self.session_dirty_timer -= dt;
            if self.session_dirty_timer <= 0.0 {
                self.session_dirty_timer = -1.0;
                self.events.borrow_mut().push(TerminalEvent::SessionDirty);
            }
        }
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let bounds = ctx.bounds;
        if bounds.is_empty() {
            return;
        }
        self.last_bounds.set(bounds);
        let (bar, content) = Self::split_rects(bounds);
        self.paint_tab_bar(ctx.canvas, bar, ctx.font, ctx.theme, ctx.scale);

        if let Some(tab) = self.active_tab() {
            let mut inner = Paint {
                canvas: &mut *ctx.canvas,
                font: ctx.font,
                theme: ctx.theme,
                bounds: content,
                viewport: ctx.viewport,
                scale: ctx.scale,
                focused: ctx.focused,
                hovered: ctx.hovered,
                pressed: ctx.pressed,
                enabled: ctx.enabled,
            };
            tab.splits.paint(&mut inner);
            self.paint_strip(ctx, content);
        } else {
            ctx.canvas.fill_rect(content, ctx.theme.surface);
            let layout = ctx.font.layout_shared(
                &self.texts.empty_hint,
                TAB_BAR_FONT_SIZE,
                &TextOptions::default(),
            );
            let size = ctx.font.measure(&self.texts.empty_hint, TAB_BAR_FONT_SIZE);
            let button = Self::new_terminal_button(content);
            let at = Vec2::new(
                content.x + ((content.width - size.x) * 0.5).max(8.0),
                (button.y - size.y - 6.0).max(content.y),
            );
            ctx.canvas.draw_text(
                ctx.font,
                &layout,
                at,
                TAB_BAR_FONT_SIZE,
                ctx.scale,
                ctx.theme.muted,
            );

            let hot = ctx.hovered && button.contains(self.last_pointer);
            let fill = if hot {
                ctx.theme.accent
            } else {
                ctx.theme.accent.with_alpha(0.20)
            };
            let ink = if hot {
                ctx.theme.on_accent_for()
            } else {
                ctx.theme.text
            };
            ctx.canvas.rounded_rect(button, ctx.theme.radius(6.0), fill);
            let label = "+ New Terminal";
            let size = ctx.font.measure(label, TAB_BAR_FONT_SIZE);
            ctx.canvas.text(
                ctx.font,
                label,
                button.center() - size * 0.5,
                TAB_BAR_FONT_SIZE,
                ink,
            );
        }
    }
}

/* Helpers */

/// Reads Hex's default keys and then each of `files` (a missing one is skipped) over the
/// commands registered on `commands`; the problems found, for status messages.
fn load_key_layers(commands: &mut TerminalCommands, files: &[PathBuf]) -> Vec<String> {
    let texts: Vec<(String, Option<String>)> = files
        .iter()
        .map(|path| {
            // With its folder, since the terminal and Dusk each have a file of this name.
            let name = path.parent().and_then(|folder| path.strip_prefix(folder.parent()?).ok()).unwrap_or(path);
            (name.display().to_string(), std::fs::read_to_string(path).ok())
        })
        .collect();
    let mac = cfg!(target_os = "macos").then_some(keys::MAC_KEYS_HOR);
    let layers = [
        ("keys.hor", Some(keys::DEFAULT_KEYS_HOR)),
        ("keys.hor", mac),
    ];
    let layers = layers.into_iter().chain(
        texts
            .iter()
            .map(|(label, text)| (label.as_str(), text.as_deref())),
    );
    commands.load_keys_texts(layers);
    commands.take_problems()
}

fn apply_options_to_pane(pane: &mut TerminalWidget, options: &TerminalOptions) {
    pane.apply_features(&FeatureSettings {
        minimap: options.minimap,
        ligatures: options.ligatures,
        split_ligatures_at_cursor: options.split_ligatures_at_cursor,
        smart_blocks: options.smart_blocks,
        shell_quoting: None,
    });
    pane.set_allow_clipboard(options.allow_clipboard_write);
    pane.set_copy_on_select(options.copy_on_select);
    pane.set_right_click_pastes(options.right_click_paste);
    pane.set_asks_before_lines(options.multi_line_paste_warning);
    if pane.output_highlighter_mut().is_some() != options.highlight_output {
        pane.set_output_highlighter(options.highlight_output.then(OutputHighlighter::new));
    }
    pane.set_cursor_glide(if options.animations {
        options.cursor_glide
    } else {
        0.0
    });
    if let Some(emu) = pane.emulator_mut() {
        emu.terminal_mut().set_max_scrollback(options.scrollback);
    }
}

fn apply_texts_to_pane(pane: &mut TerminalWidget, texts: &TerminalStatusTexts) {
    let exited = texts.exited.clone();
    let prefix = texts.exited_code_prefix.clone();
    pane.set_ended_words(move |code| {
        if code == 0 {
            exited.clone()
        } else {
            format!("{prefix} {code}")
        }
    });
    pane.set_restart_hint(texts.restart_hint.clone());
}

fn register_hex_commands(commands: &mut TerminalCommands) {
    // Hex's own commands and `select_all`. The terminal's own commands (`new_tab`, `find`,
    // `previous_command`, ...) are registered by `keys::register_terminal_commands` and get their
    // keys from C# `keys.hor`'s defaults plus any `keys.hor` files (`Terminal::set_keys_files`);
    // `Terminal::run_command` runs them by name.
    commands.register("hex_panel", "Toggle Panel", || {}, "Ctrl+J", None);
    commands.register("hex_terminal", "Toggle Terminal", || {}, "", None);
    commands.register("hex_next_part", "Focus Next Part", || {}, "F6", None);
    commands.register("hex_previous_part", "Focus Previous Part", || {}, "Shift+F6", None);
    commands.register(
        "hex_terminal_focus",
        "Focus Terminal",
        || {},
        "Ctrl+`",
        None,
    );
    commands.register(
        "hex_new_terminal",
        "New Terminal",
        || {},
        "Ctrl+Shift+`",
        None,
    );
    commands.register("hex_run", "Run", || {}, "F5", None);
    commands.register("hex_stop", "Stop Debugging", || {}, "Shift+F5", None);
    commands.register("hex_palette", "Command Palette", || {}, "F1", None);
    commands.register("hex_run_to_terminal", "Run in Terminal", || {}, "", None);
    commands.register("select_all", "Select All", || {}, "", None);
}

/// Whether a full screen program expects a key the terminal has a shortcut on: Control and a letter or
/// an arrow. With Shift or Command, and for changing tabs, the terminal keeps it.
fn belongs_to_the_program(key: Key, held: Modifiers) -> bool {
    held.control && !held.shift && !held.alt && !held.super_key && key != Key::Tab
}

fn to_terminal_mods(mods: Modifiers) -> horizon_terminal::Modifiers {
    let mut out = horizon_terminal::Modifiers::NONE;
    if mods.shift {
        out = out.union(horizon_terminal::Modifiers::SHIFT);
    }
    if mods.alt {
        out = out.union(horizon_terminal::Modifiers::ALT);
    }
    if mods.control {
        out = out.union(horizon_terminal::Modifiers::CONTROL);
    }
    if mods.super_key {
        out = out.union(horizon_terminal::Modifiers::SUPER);
    }
    out
}

fn to_terminal_key(key: Key) -> Option<horizon_terminal::Key> {
    use horizon_terminal::Key as TK;
    Some(match key {
        Key::Up => TK::Up,
        Key::Down => TK::Down,
        Key::Left => TK::Left,
        Key::Right => TK::Right,
        Key::Home => TK::Home,
        Key::End => TK::End,
        Key::PageUp => TK::PageUp,
        Key::PageDown => TK::PageDown,
        Key::Insert => TK::Insert,
        Key::Delete => TK::Delete,
        Key::Backspace => TK::Backspace,
        Key::Tab => TK::Tab,
        Key::Enter | Key::KeypadEnter => TK::Enter,
        Key::Escape => TK::Escape,
        Key::Space => TK::Char(' '),
        Key::Apostrophe => TK::Char('\''),
        Key::Comma => TK::Char(','),
        Key::Minus => TK::Char('-'),
        Key::Period => TK::Char('.'),
        Key::Slash => TK::Char('/'),
        Key::Semicolon => TK::Char(';'),
        Key::Equal => TK::Char('='),
        Key::LeftBracket => TK::Char('['),
        Key::BackSlash => TK::Char('\\'),
        Key::RightBracket => TK::Char(']'),
        Key::GraveAccent => TK::Char('`'),
        Key::Number0 => TK::Char('0'),
        Key::Number1 => TK::Char('1'),
        Key::Number2 => TK::Char('2'),
        Key::Number3 => TK::Char('3'),
        Key::Number4 => TK::Char('4'),
        Key::Number5 => TK::Char('5'),
        Key::Number6 => TK::Char('6'),
        Key::Number7 => TK::Char('7'),
        Key::Number8 => TK::Char('8'),
        Key::Number9 => TK::Char('9'),
        Key::A => TK::Char('a'),
        Key::B => TK::Char('b'),
        Key::C => TK::Char('c'),
        Key::D => TK::Char('d'),
        Key::E => TK::Char('e'),
        Key::F => TK::Char('f'),
        Key::G => TK::Char('g'),
        Key::H => TK::Char('h'),
        Key::I => TK::Char('i'),
        Key::J => TK::Char('j'),
        Key::K => TK::Char('k'),
        Key::L => TK::Char('l'),
        Key::M => TK::Char('m'),
        Key::N => TK::Char('n'),
        Key::O => TK::Char('o'),
        Key::P => TK::Char('p'),
        Key::Q => TK::Char('q'),
        Key::R => TK::Char('r'),
        Key::S => TK::Char('s'),
        Key::T => TK::Char('t'),
        Key::U => TK::Char('u'),
        Key::V => TK::Char('v'),
        Key::W => TK::Char('w'),
        Key::X => TK::Char('x'),
        Key::Y => TK::Char('y'),
        Key::Z => TK::Char('z'),
        Key::F1 => TK::F(1),
        Key::F2 => TK::F(2),
        Key::F3 => TK::F(3),
        Key::F4 => TK::F(4),
        Key::F5 => TK::F(5),
        Key::F6 => TK::F(6),
        Key::F7 => TK::F(7),
        Key::F8 => TK::F(8),
        Key::F9 => TK::F(9),
        Key::F10 => TK::F(10),
        Key::F11 => TK::F(11),
        Key::F12 => TK::F(12),
        Key::F13 => TK::F(13),
        Key::F14 => TK::F(14),
        Key::F15 => TK::F(15),
        Key::F16 => TK::F(16),
        Key::F17 => TK::F(17),
        Key::F18 => TK::F(18),
        Key::F19 => TK::F(19),
        Key::F20 => TK::F(20),
        Key::F21 => TK::F(21),
        Key::F22 => TK::F(22),
        Key::F23 => TK::F(23),
        Key::F24 => TK::F(24),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROMPT: &str = "\u{1b}]133;A\u{7}$ \u{1b}]133;B\u{7}";

    fn prints(terminal: &mut Terminal, text: &str) {
        terminal.active_pane_mut().expect("a pane").feed_str(text);
    }

    /// What the shell was given since the last call.
    fn given(terminal: &mut Terminal) -> String {
        String::from_utf8(terminal.active_pane_mut().expect("a pane").take_input()).expect("text")
    }

    #[test]
    fn a_text_is_run_at_an_empty_prompt_and_waits_for_a_shell_that_starts() {
        let mut terminal = Terminal::new();
        assert!(terminal.run_text("one").is_err(), "no terminal is open");
        terminal.open_default_tab(None, None, false);
        assert_eq!(terminal.run_text("one\ntwo\n"), Ok(()));
        assert!(terminal.give_waiting_texts(0.1));
        assert_eq!(given(&mut terminal), "");
        prints(&mut terminal, PROMPT);
        assert!(!terminal.give_waiting_texts(0.1));
        assert_eq!(given(&mut terminal), "one\rtwo\r");

        // Nothing is added to a line that somebody is writing.
        prints(&mut terminal, "ls");
        assert!(terminal.run_text("three").is_err());
        assert_eq!(given(&mut terminal), "");
        // A program that reads lines gets them, such as Python.
        prints(&mut terminal, "\r\n\u{1b}]133;C\u{7}>>> ");
        assert_eq!(terminal.run_text("three"), Ok(()));
        assert_eq!(given(&mut terminal), "three\r");
    }

    /// Which distributions there are is asked on the side, and the answer comes after the first terminal is open.
    #[cfg(windows)]
    #[test]
    fn wsl_distributions_are_there_once_wsl_has_answered() {
        let (tell, asked) = std::sync::mpsc::channel::<()>();
        let mut terminal = Terminal::new();
        terminal.wsl_prefetch = Some(WslPrefetch::start_with(move || {
            asked.recv().ok()?;
            Some("One\r\nTwo\r\n".encode_utf16().flat_map(u16::to_le_bytes).collect())
        }));
        terminal.set_default_profile(Some("wsl:Two"));
        terminal.discover_machine_profiles(true);
        assert_eq!(terminal.usual_profile().map(|usual| usual.command.as_str()), Some("wsl.exe -d Two"));
        assert!(terminal.profile_called("wsl:One").is_none() && terminal.wants_profiles());

        tell.send(()).expect("it asks");
        let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while terminal.wants_profiles() {
            assert!(std::time::Instant::now() < end, "the answer never arrives");
            terminal.discover_machine_profiles(true);
        }
        let ids: Vec<_> = terminal.profiles().profiles().iter().map(|profile| profile.id.as_str()).collect();
        assert_eq!(ids.iter().filter(|id| id.starts_with("wsl:")).count(), 2, "{ids:?}");
        assert!(terminal.profile_called("cmd").is_some());
    }

    #[test]
    fn a_shell_without_marks_gets_the_text_once_it_has_printed_something() {
        let mut terminal = Terminal::new();
        terminal.open_default_tab(None, None, false);
        assert_eq!(terminal.run_text("one"), Ok(()));
        prints(&mut terminal, "C:\\>");
        assert!(terminal.give_waiting_texts(0.5));
        assert!(!terminal.give_waiting_texts(0.6));
        assert_eq!(given(&mut terminal), "one\r");
        // One that never prints anything gets it in the end.
        terminal.open_default_tab(None, None, false);
        assert_eq!(terminal.run_text("two"), Ok(()));
        assert!(!terminal.give_waiting_texts(TASK_SHELL_STARTUP_SECS));
        assert_eq!(given(&mut terminal), "two\r");
    }

    #[test]
    fn lines_are_pasted_once_somebody_has_agreed() {
        let mut terminal = Terminal::new();
        let tab = terminal.open_default_tab(None, None, false);
        terminal.paste_in(tab, "one\ntwo", false);
        assert_eq!(given(&mut terminal), "");
        let asked = terminal.take_events();
        let asked = asked.iter().any(|event| matches!(event, TerminalEvent::PasteOfLines { text, .. } if text == "one\ntwo"));
        assert!(asked);
        terminal.paste_in(tab, "one\ntwo", true);
        assert_eq!(given(&mut terminal), "one\rtwo");
    }

    #[test]
    fn a_text_is_not_given_to_a_task() {
        let mut terminal = Terminal::new();
        assert!(!terminal.show_a_shell());
        terminal.prepare_task("build", "Build", "", "cargo build", None);
        assert!(!terminal.show_a_shell());
        let shell = terminal.open_default_tab(None, None, true);
        assert!(terminal.show_a_shell());
        assert_eq!(terminal.active_tab_id(), Some(shell));
    }
}
