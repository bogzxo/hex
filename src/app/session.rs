//! Application session lifecycle integration for [`super::HexApp`].
//!
//! Wires [`crate::settings::SessionController`] cleanly to startup/CLI precedence,
//! workspace switching, dock & active-tab restoration, incremental dirty-buffer backups
//! (including the currently mounted editor widget), and clean shutdown saves.
//!
//! All disk access uses caller-supplied paths under a separate Rust-only data folder
//! (`HexRS` / `hexrs`) so C# Hex user data is never overwritten. Existing C# files
//! may only be read as optional legacy sources. Constructing [`SessionState::default`]
//! performs zero disk I/O and reads no environment variables.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use horizon_terminal::sessions::Session as TerminalSession;
use horizon_ui::settings::{DiskStorage, SettingsStorage};

use horizon::ui::lists::TabStripView;

use super::engine_mode::window::workspace_mut;
use super::shell::{NoticeAction, NoticeSeverity};
use crate::bridge::{AppAction, BottomTab, SidebarView};
use crate::dock::{BOTTOM_ID, SIDEBAR_ID};
use crate::editor::TabId;
use crate::settings::{
    BACKUP_AFTER, BACKUP_AGAIN, BackupRestoreReport, BackupRetarget, CredentialStore, DockSnapshot, EngineWindowPlace, ScenePreview,
    KEYS_FILE, KEYS_FILE_BEFORE, LEGACY_FILE, LEGACY_KEYS_FILE, SessionController, SessionPaths, SessionSaveReport,
    StartupReport, TERMINAL_SESSIONS_FILE, WindowBounds,
};
use crate::workspace::ExplorerPanel;

/// The button on the card about what the start left out. No list has it, there is nothing to open at other times.
pub(super) const OPEN_LEFT_OUT: &str = "session.open_left_out";

/// Per-instance session state stored as `session_state` on [`super::HexApp`].
///
/// Default construction is completely inert (no env reads, no filesystem access).
pub(super) struct SessionState {
    pub(super) controller: SessionController,
    pub(super) storage: Option<Rc<dyn SettingsStorage>>,
    /// The main window as last said ([`super::HexApp::session_on_window_changed`]) or restored.
    pub(super) window_bounds: Option<WindowBounds>,
    pub(super) resolved_ui_scale: Option<f32>,
    pub(super) last_solution: Option<PathBuf>,
    pub(super) initialized: bool,
    pub(super) shutting_down: bool,
    /// `sessions.hor` in the Rust data folder: the terminal's tabs and splits (never a PTY).
    pub(super) terminal_file: Option<PathBuf>,
    /// Text last written to (or read back from) `terminal_file`, so an unchanged session is not
    /// written again.
    terminal_written: Option<String>,
    /// The terminal reported `SessionDirty` since the last write.
    terminal_dirty: bool,
    /// The terminal had tabs at some point this run (an empty session may then be saved).
    terminal_seen_tabs: bool,
    /// The state of the scenes of the Engine workspace that was last looked at, and when its copy is due.
    scenes_copied: (u64, Option<Instant>),
    /// What was open last and wasn't opened, since the start before this one didn't get done.
    left_out: Option<Box<crate::settings::SessionState>>,
    /// The notices about mistakes in Hex's own files, each with its file.
    pub(super) mistakes_said: Vec<(PathBuf, String)>,
}

impl Default for SessionState {
    fn default() -> Self {
        Self {
            controller: SessionController::new(),
            storage: None,
            window_bounds: None,
            resolved_ui_scale: None,
            last_solution: None,
            initialized: false,
            shutting_down: false,
            terminal_file: None,
            terminal_written: None,
            terminal_dirty: false,
            terminal_seen_tabs: false,
            scenes_copied: (0, None),
            left_out: None,
            mistakes_said: Vec::new(),
        }
    }
}

/// Resolves the dedicated Rust Hex app-data directory without touching C# Hex's folder.
///
/// Precedence:
/// 1. `HEX_RUST_DATA_DIR` (explicit override for isolated runs)
/// 2. `HEX_HOME` (portable/custom home root: `<HEX_HOME>/data` when present, else `<HEX_HOME>`)
/// 3. Portable exe-adjacent mode: `<exe_dir>/data` when `<exe_dir>/settings` or `<exe_dir>/data` exists
/// 4. Platform default:
///    - Windows: `%LOCALAPPDATA%/HexRS`
///    - macOS: `$HOME/Library/Application Support/HexRS`
///    - Linux/Unix: `$XDG_DATA_HOME/hexrs` or `$HOME/.local/share/hexrs`
///
/// Returns `None` if no suitable base directory variable is set.
pub(super) fn rust_hex_data_dir() -> Option<PathBuf> {
    if let Ok(explicit) = std::env::var("HEX_RUST_DATA_DIR") {
        let trimmed = explicit.trim();
        if !trimmed.is_empty() {
            return Some(crate::profile::guard(PathBuf::from(trimmed)));
        }
    }
    if let Ok(hex_home) = std::env::var("HEX_HOME") {
        let trimmed = hex_home.trim();
        if !trimmed.is_empty() {
            let root = PathBuf::from(trimmed);
            let data = root.join("data");
            return Some(crate::profile::guard(if data.is_dir() {
                data
            } else {
                root
            }));
        }
    }
    if !crate::profile::in_test_run()
        && let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
        && (dir.join("settings").is_dir() || dir.join("data").is_dir())
    {
        return Some(dir.join("data"));
    }
    crate::profile::user_root()
}

/// Public data root directory for `main.rs` (`BoundsStore`) so window bounds stay unified
/// under the same `HEX_HOME` / portable / `%LOCALAPPDATA%\HexRS\` root.
#[allow(dead_code)] // for `main.rs` BoundsStore wiring
pub(crate) fn data_root_dir() -> Option<PathBuf> {
    rust_hex_data_dir()
}

/// Aligned `hex_recent_commands.txt` path under the data root.
#[allow(dead_code)]
pub(crate) fn recent_commands_file() -> Option<PathBuf> {
    Some(rust_hex_data_dir()?.join("hex_recent_commands.txt"))
}

/// Aligned `local_history/` directory under the data root.
#[allow(dead_code)]
pub(crate) fn local_history_dir() -> Option<PathBuf> {
    Some(rust_hex_data_dir()?.join("local_history"))
}

/// The project a scene is part of, if none of the open `folders` has the scene in it.
fn project_elsewhere(folders: &[PathBuf], scene: &Path) -> Option<PathBuf> {
    let project = scene.ancestors().skip(1).find(|folder| folder.join("project.hor").is_file())?;
    // The same folder can be written in two ways.
    let real = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_owned());
    let place = real(project).join(scene.strip_prefix(project).unwrap_or(scene));
    let is_open = folders.iter().any(|folder| place.starts_with(real(folder)));
    (!is_open).then(|| project.to_owned())
}

impl super::HexApp {
    /// Initializes session persistence once using the dedicated Rust data directory
    /// and optional read-only C# legacy folder, restores state & backups, and applies
    /// CLI options with strict CLI precedence.
    ///
    /// Safe to call once right after `build_ui` creates the workbench widgets.
    pub(super) fn session_startup(
        &mut self,
        data_dir: Option<PathBuf>,
        legacy_dir: Option<&Path>,
        credential_store: Option<Rc<dyn CredentialStore>>,
    ) {
        if self.session_state.initialized {
            return;
        }
        self.session_state.initialized = true;
        if let Some(said) = self.options.notice.take() {
            self.shell_notify(NoticeSeverity::Warning, said, Vec::new());
        }

        // One source of defaults: the registry is seeded from the real command catalog before any
        // override (hand keys, the Visual Studio layer) is applied to it.
        self.preferences_seed_keybindings();

        let Some(root) = data_dir else {
            // No data dir configured: apply CLI arguments directly without touching disk.
            if let Some(folder) = self.options.folder.clone() {
                // Startup leaves the panels as they are; only an open asked for later reveals one.
                self.workspace_open_path(folder);
            }
            let initial_files = self.options.files.clone();
            for file_arg in initial_files {
                self.open_file_at(
                    file_arg.path,
                    file_arg.line.map(|l| l.saturating_sub(1)),
                    file_arg.column.map(|c| c.saturating_sub(1)),
                );
            }
            self.preferences_startup();
            return;
        };

        let mut paths = SessionPaths::under(&root);
        // Legacy C# files are strictly read-only fallback sources when supplied.
        if let Some(legacy) = legacy_dir {
            paths.legacy_settings_file = Some(legacy.join(LEGACY_FILE));
            paths.legacy_keys_file = Some(legacy.join(LEGACY_KEYS_FILE));
        }

        let storage: Rc<dyn SettingsStorage> = Rc::new(DiskStorage);
        // `--fresh`: no backups, tabs, workspace or last file of before (C# `HexLaunch.Fresh`).
        let fresh = self.options.fresh;

        let mut controller = SessionController::new()
            .with_paths(paths.clone())
            .with_storage(Rc::clone(&storage));
        if let Some(store) = credential_store.as_ref() {
            controller = controller.with_credential_store(Rc::clone(store));
        }

        // Convert CLI files (1-based line/column as parsed by `app::args`).
        let cli_files: Vec<(PathBuf, Option<usize>, Option<usize>)> = self
            .options
            .files
            .iter()
            .map(|f| (f.path.clone(), f.line, f.column))
            .collect();
        let fresh_files = if fresh { cli_files.clone() } else { Vec::new() };
        let cli_files = if fresh { Vec::new() } else { cli_files };
        let cli_folder = self.options.folder.clone();
        let cli_scale = self.options.ui_scale;
        let follows_system = cfg!(target_os = "macos") || cfg!(target_os = "windows");

        if let Err(err) = controller.backups_mut().start() {
            self.set_status(crate::settings::no_copy(&[], &err), true);
        }
        controller.claim_session();
        let beside = controller.is_beside();
        let renamed = super::settings_files::name_keys_by_id(storage.as_ref(), &paths);
        // Keep mounted editor authoritative: unmount before restoring tabs & backups.
        self.unmount_active_editor();
        let mut report: StartupReport = {
            let mut settings = self.settings.borrow_mut();
            let mut keybindings = self.keybindings.borrow_mut();
            controller.startup(
                &mut settings,
                &mut keybindings,
                &mut self.editor,
                &mut self.dock,
                cli_folder.as_deref(),
                &cli_files,
                cli_scale,
                !fresh,
                follows_system,
            )
        };
        let actions = self.editor.take_actions();
        self.queue.extend(actions);
        self.guidance_load(&root);

        self.session_state.storage = Some(Rc::clone(&storage));
        self.session_state.terminal_file = Some(root.join(TERMINAL_SESSIONS_FILE));
        self.session_state.window_bounds = report.window_bounds;
        self.session_state.resolved_ui_scale = Some(report.ui_scale);
        self.session_state.last_solution = report.resolved_solution.clone();
        self.session_state.controller = controller;

        // Restored recents. The UI scale (CLI `--scale` > session scale > setting) and every other
        // live setting are applied by `preferences_startup` below.
        self.refresh_welcome_recents();

        // Apply restored shell/dock visibility from settings + dock.
        // A `--fresh` launch (or starting with no workspace folder and no open files) always
        // starts clean with both panels collapsed so Welcome fills the frame like C#.
        if fresh || (report.resolved_workspace.is_none() && cli_files.is_empty()) {
            self.sidebar_visible = false;
            self.bottom_visible = false;
            self.dock.set_tool_panel_visible(SIDEBAR_ID, false);
            self.dock.set_tool_panel_visible(BOTTOM_ID, false);
        } else {
            let panels = report.panels.clone().unwrap_or_else(|| DockSnapshot::from_settings(&self.settings.borrow()));
            self.sidebar_visible = panels.sidebar_visible;
            self.bottom_visible = panels.bottom_visible;
            // The rail and the strip draw from these two, the panels from the dock.
            self.dock
                .set_tool_panel_visible(SIDEBAR_ID, self.sidebar_visible);
            self.dock
                .set_tool_panel_visible(BOTTOM_ID, self.bottom_visible);
        }
        // The side bar view and the bottom panel tab the last run ended on (the Settings page is a
        // place to visit, never to start on).
        if let Some(view) = report.sidebar_view
            && view != SidebarView::Settings
        {
            self.sidebar_view = view;
        }
        self.sections.open_said(&report.open_parts);
        if let Some(tab) = report.bottom_tab {
            self.session_select_bottom_tab(tab);
        }

        // Open resolved workspace folder in Explorer/VCS/Tools/Terminal without double-loading.
        // A fresh start only opens the folder the command line named.
        if let Some(folder) = report
            .resolved_workspace
            .clone()
            .filter(|_| !fresh || cli_folder.is_some())
        {
            self.apply_restored_workspace(folder);
        }

        // Terminal tabs and splits of the last run (skipped on `--fresh` so Welcome starts clean).
        if !fresh && !beside && report.left_out.is_none() && report.failed_starts < 2 {
            self.session_restore_terminal();
        }
        if fresh || (report.resolved_workspace.is_none() && cli_files.is_empty()) {
            self.sidebar_visible = false;
            self.bottom_visible = false;
            self.dock.set_tool_panel_visible(SIDEBAR_ID, false);
            self.dock.set_tool_panel_visible(BOTTOM_ID, false);
        }
        // An empty Terminal pane stays shut until asked for (C# Hex never opens a console that says
        // "No open terminals").
        if self.bottom_visible
            && self.bottom_tab == BottomTab::Terminal
            && self
                .terminal_with(|term| term.tab_count())
                .is_none_or(|count| count == 0)
        {
            self.bottom_visible = false;
            self.dock.set_tool_panel_visible(BOTTOM_ID, false);
        }

        if fresh {
            // Nothing of the last run stays open; the files named on the command line do.
            self.editor.close_all(false);
            self.sidebar_view = SidebarView::Explorer;
            for (path, line, column) in fresh_files {
                self.open_file_at(
                    path,
                    line.map(|l| l.saturating_sub(1)),
                    column.map(|c| c.saturating_sub(1)),
                );
            }
        }

        // Restore active editor mount and refresh workbench chrome.
        self.sync_sidebar_visibility();
        self.sync_bottom_visibility();
        self.sync_editor_visibility();
        self.mount_active_editor();

        self.session_show_tabs(&report);
        self.tabs_dirty = true;
        self.layout_dirty = true;

        // Theme, scale, editor options, key layer, excludes, git: everything the settings say.
        self.preferences_startup();

        // Asked about once a frame is on screen, when there is a window to ask over.
        for (path, line, column) in &report.binary_files {
            let path = path.clone();
            self.ask_once_shown.push(match line {
                Some(line) => AppAction::OpenFileAt {
                    path,
                    line: line.saturating_sub(1),
                    column: column.map_or(0, |column| column.saturating_sub(1)),
                },
                None => AppAction::OpenFile(path),
            });
        }

        // Whoever makes a game goes on in the Engine workspace.
        if report.engine_open && !fresh && self.options.face.is_none() && self.primary_root().is_some() {
            self.queue.push(AppAction::RunCommand("shell.mode.engine".to_owned()));
        }

        let mut backups = report.backups;
        self.session_restore_scenes(&mut backups);
        self.session_bring_waiting_scenes();
        self.session_say_left_out(report.left_out.take());
        // Surface concise non-secret startup notices.
        if !self.session_say_recovered(&backups) && !report.skipped_documents.is_empty() {
            self.set_status(
                format!(
                    "{} of the last session not found",
                    crate::words::counted(report.skipped_documents.len(), "file")
                ),
                false,
            );
        }
        match renamed {
            Ok(true) => {
                let text = format!("Keyboard shortcuts are now stored by command ID. The previous file was kept as {KEYS_FILE_BEFORE}.");
                self.set_status(text, false);
            }
            Ok(false) => {}
            Err(error) => {
                self.set_status(format!("Keyboard shortcuts are inactive because {KEYS_FILE} can't be written: {error}"), true);
            }
        }
        for mistake in report.mistakes {
            self.settings_files_say(&mistake);
        }
        for warning in report.warnings {
            self.log_output(format!("[session] {warning}"));
        }
    }

    /// Pictures of the last run open as picture tabs (they are no text for the editor to read), then the tab that was active
    /// is put back, unless files named on the command line stay in front.
    fn session_show_tabs(&mut self, report: &StartupReport) {
        for path in &report.placeholders {
            if !self.previews_open_picture(path) && !self.database_open(path) {
                self.log_output(format!("[session] image '{}' not reopened", path.display()));
            }
        }
        if self.options.files.is_empty()
            && let Some(active) = report.active_path.as_deref()
        {
            self.session_reselect(active, &report.placeholders);
        }
    }

    /// Says what wasn't opened, with a button that opens it.
    fn session_say_left_out(&mut self, left: Option<Box<crate::settings::SessionState>>) {
        let Some(left) = left.filter(|left| left.last_workspace.is_some() || !left.open_documents.is_empty()) else { return };
        let (without, reason, label) = match &left.last_workspace {
            Some(folder) => {
                let name = folder.file_name().unwrap_or(folder.as_os_str()).to_string_lossy().into_owned();
                // The session keeps its paths with the slashes of every system.
                (name, format!("a file in {}", crate::workspace::full_path(folder).display()), "Open Folder")
            }
            None => ("the previously open files".to_owned(), "one of them".to_owned(), "Open Files"),
        };
        let text = format!("Hex started without {without}. The last start failed before the window was ready, possibly because of {reason}.");
        let open = NoticeAction::new(label, AppAction::RunCommand(OPEN_LEFT_OUT.to_owned()));
        self.shell_ask(NoticeSeverity::Warning, text, vec![open], None);
        self.session_state.left_out = Some(left);
    }

    /// Opens what the start left out, as it was.
    pub(super) fn session_open_left_out(&mut self) {
        let Some(left) = self.session_state.left_out.take() else { return };
        if let Some(folder) = &left.last_workspace
            && !self.workspace_folders().contains(folder)
            && !self.open_folder(folder.clone())
        {
            return;
        }
        self.unmount_active_editor();
        let report = self.session_state.controller.bring_back(&left, &mut self.editor);
        let actions = self.editor.take_actions();
        self.queue.extend(actions);
        self.sync_editor_visibility();
        self.mount_active_editor();
        self.session_show_tabs(&report);
        self.session_restore_terminal();
        self.tabs_dirty = true;
        self.layout_dirty = true;
        if left.engine_open && self.primary_root().is_some() {
            self.queue.push(AppAction::RunCommand("shell.mode.engine".to_owned()));
        }
    }

    /// Gives the Engine workspace its unsaved scenes back. One that can't have its text any more, because the file is
    /// another one by now or gone, gets a tab beside it like any other text. One of a project that isn't open waits for
    /// it: here it would be shown with the prefabs of the wrong game, and Run would play and save it.
    fn session_restore_scenes(&mut self, report: &mut BackupRestoreReport) {
        let folders = self.workspace_folders();
        for entry in std::mem::take(&mut report.scenes) {
            if let Some(project) = entry.path.as_deref().and_then(|path| project_elsewhere(&folders, path)) {
                let project = project.file_name().unwrap_or_default().to_string_lossy().into_owned();
                report.waiting.push(format!("{} of {project}", entry.name));
                self.session_state.controller.backups_mut().set_aside(&entry);
                continue;
            }
            let modified = |path: &Path| std::fs::metadata(path).and_then(|about| about.modified()).ok();
            let path = entry.path.clone().unwrap_or_default();
            let written = modified(&path);
            let as_copied = written.is_some() && written <= modified(&entry.backup_file);
            // Two copies of one scene: the newest is in the workspace by now.
            let is_free = !self.engine_is_unsaved(&path);
            let back = if as_copied && is_free { self.engine_take_back(&path, &entry.text) } else { Err(String::new()) };
            let backups = self.session_state.controller.backups_mut();
            match back {
                Ok(true) => {
                    report.restored.push(format!("{} in the Engine workspace", entry.name));
                    backups.scene_is_back(entry);
                }
                Ok(false) => backups.done_with(&entry),
                Err(_) => {
                    self.unmount_active_editor();
                    let backups = self.session_state.controller.backups_mut();
                    let other = backups.restore_into_editor(vec![entry], &mut self.editor, &|_, _, _| None);
                    self.mount_active_editor();
                    report.restored.extend(other.restored);
                    report.beside.extend(other.beside);
                }
            }
        }
    }

    /// Another folder is open: the scenes that waited for it come back.
    pub(super) fn session_bring_waiting_scenes(&mut self) {
        if self.options.fresh {
            return;
        }
        let folders = self.workspace_folders();
        let is_here = |path: &Path| project_elsewhere(&folders, path).is_none();
        let scenes = self.session_state.controller.backups_mut().take_waiting(&is_here);
        if !scenes.is_empty() {
            let mut report = BackupRestoreReport { scenes, ..Default::default() };
            self.session_restore_scenes(&mut report);
            self.session_say_recovered(&report);
        }
    }

    /// Says what became of the unsaved text of the last run. `false` when there was none.
    fn session_say_recovered(&mut self, report: &BackupRestoreReport) -> bool {
        let mut said = Vec::new();
        if !report.restored.is_empty() {
            said.push(format!(
                "Unsaved changes restored: {}",
                report.restored.join(", ")
            ));
        }
        if !report.beside.is_empty() {
            said.push(format!(
                "Unsaved changes restored in separate tabs, the files have changed on disk: {}",
                report.beside.join(", ")
            ));
        }
        if !report.waiting.is_empty() {
            said.push(format!(
                "Unsaved changes are kept until you open their project: {}",
                report.waiting.join(", ")
            ));
        }
        for file in &report.unreadable {
            said.push(format!(
                "A backup of unsaved changes can't be read. It remains in {}",
                file.display()
            ));
        }
        for (name, file) in &report.not_opened {
            said.push(format!("Hex failed at each of the last starts. The unsaved text of {name} was not opened. It is kept in {}", file.display()));
        }
        // A card and not the status bar, where the next thing Hex says would take its place.
        if !said.is_empty() {
            let severity = if report.unreadable.is_empty() && report.not_opened.is_empty() {
                NoticeSeverity::Warning
            } else {
                NoticeSeverity::Error
            };
            self.shell_notify(severity, said.join(". "), Vec::new());
        }
        !said.is_empty()
    }

    /// Shows `tab` in the bottom panel's tab strip and view without opening or hiding the panel
    /// (what `ShowBottomTab` does, which also forces the panel open).
    pub(super) fn session_select_bottom_tab(&mut self, tab: BottomTab) {
        self.bottom_tab = tab;
        let strip = self.bottom_tabs;
        self.with_bottom_ui(|pane_ui| {
            if let Some(tabs) = strip.and_then(|id| pane_ui.get_mut::<TabStripView>(id))
                && let Some(at) = BottomTab::ALL.iter().position(|t| *t == tab)
            {
                tabs.strip.set_active(at);
            }
        });
    }

    /// Makes the tab of `active` the shown one again: a picture by opening it again (which selects
    /// its tab), any other by its path.
    fn session_reselect(&mut self, active: &Path, pictures: &[PathBuf]) {
        if pictures.iter().any(|p| p == active) {
            let _ = self.previews_open_picture(active) || self.database_open(active);
            return;
        }
        self.unmount_active_editor();
        let id = self
            .editor
            .tabs()
            .iter()
            .find_map(|tab| tab.path().filter(|path| *path == active).map(|_| tab.id()));
        if let Some(id) = id {
            self.editor.select_tab_id(id);
        }
        self.mount_active_editor();
    }

    /// Call when the main window moved, was resized, maximized or restored. Saved with the
    /// session; `bounds` should be the window's normal (not maximized) rectangle with
    /// `maximized` saying whether it was maximized, so restoring maximized still has somewhere to
    /// go back to. Ignored when it is not a real rectangle.
    #[allow(
        dead_code,
        reason = "a hook for the shell, the previews and the window host to call"
    )]
    pub(super) fn session_on_window_changed(&mut self, bounds: WindowBounds) {
        if !bounds.is_valid() || self.session_state.window_bounds == Some(bounds) {
            return;
        }
        self.session_state.window_bounds = Some(bounds);
        self.session_state.controller.mark_dirty();
    }

    /// The window bounds of the last run (or the last said), for the host to create the window
    /// with. `None` for a first run.
    #[allow(
        dead_code,
        reason = "a hook for the shell, the previews and the window host to call"
    )]
    pub(super) fn session_restored_window_bounds(&self) -> Option<WindowBounds> {
        self.session_state.window_bounds
    }

    /// Call when a picture opens or closes in its own tab: `(tab, file)` for each one open now.
    /// Such a tab has no path in the editor, so this is how the session knows to reopen it.
    #[allow(
        dead_code,
        reason = "a hook for the shell, the previews and the window host to call"
    )]
    pub(super) fn session_set_picture_tabs(&mut self, pictures: Vec<(TabId, PathBuf)>) {
        self.session_state.controller.set_picture_tabs(pictures);
        self.session_state.controller.mark_dirty();
    }

    /// Where the window of the Engine workspace was for this project, and whether the workspace was in it.
    pub(super) fn session_engine_window(&self) -> Option<&EngineWindowPlace> {
        self.session_state.controller.engine_window(&self.primary_root()?)
    }

    /// Keeps where that window is now.
    pub(super) fn session_keep_engine_window(&mut self, is_out: bool, bounds: WindowBounds) {
        if let Some(project) = self.primary_root() {
            self.session_state.controller.keep_engine_window(EngineWindowPlace { project, is_out, bounds });
        }
    }

    /// The preview of scenes as it was left in this project. A file without a project has it as other such files have.
    pub(super) fn session_scene_preview(&self) -> Option<&ScenePreview> {
        self.session_state.controller.scene_preview(&self.primary_root().unwrap_or_default())
    }

    pub(super) fn session_keep_scene_preview(&mut self, is_open: bool, size: Option<[f32; 2]>) {
        let project = self.primary_root().unwrap_or_default();
        self.session_state.controller.keep_scene_preview(ScenePreview { project, is_open, size });
    }

    /// Attaches the restored workspace folder into Explorer, VCS, Tools, and Terminal
    /// (called from `session_startup`, avoiding duplicate workspace settings loads).
    fn apply_restored_workspace(&mut self, folder: PathBuf) {
        // The panels of the side bar are built when first shown, and at startup none may be.
        self.ensure_sidebar_page_mounted(SidebarView::Explorer);
        let exp_id = self.explorer_panel;
        let open_res = self.with_sidebar_ui(|pane_ui| {
            let panel = exp_id.and_then(|id| pane_ui.get_mut::<ExplorerPanel>(id))?;
            Some(panel.open(&folder))
        });
        if !matches!(open_res.flatten(), Some(Ok(()))) {
            return;
        }
        let roots = self.workspace_folders();
        let primary = roots.first().cloned();
        let extra = roots.iter().skip(1).cloned().collect();
        self.vcs_attach(roots);
        self.tools.set_workspace_roots(primary, extra);
        self.terminal_sync_workspace();
        self.preferences_refresh_panel();
    }

    /// Call from `open_folder` after Explorer opens `folder` to keep session history
    /// and workspace `.hex/settings.hor` overrides synchronized.
    pub(super) fn session_on_workspace_opened(&mut self, folder: &Path) {
        self.session_state
            .controller
            .remember_folder(folder.to_path_buf());
        if let Some(storage) = self.session_state.storage.clone() {
            let err = self
                .settings
                .borrow_mut()
                .load_workspace(Some(folder), storage.as_ref());
            if let Some(mistake) = err {
                self.settings_files_say(&mistake);
            }
        }
        self.preferences_refresh_panel();
        self.session_state.controller.mark_dirty();
        // The workspace's `.hex/settings.hor` may override anything: apply it now, not at the poll.
        self.preferences_refresh();
        self.project_page_opened(folder);
    }

    /// The first folder of the workspace is another one now, or there is none any more. Its settings count, and those of
    /// the one before don't.
    pub(super) fn session_on_folders_changed(&mut self, first: Option<&Path>) {
        let before = self.settings.borrow().workspace_folder().map(Path::to_path_buf);
        match first {
            Some(first) if before.as_deref() == Some(first) => {}
            Some(first) => self.session_on_workspace_opened(first),
            None if before.is_none() => {}
            None => {
                if let Some(storage) = self.session_state.storage.clone() {
                    self.settings.borrow_mut().load_workspace(None, storage.as_ref());
                }
                self.preferences_refresh_panel();
                self.session_state.controller.mark_dirty();
                self.preferences_refresh();
            }
        }
    }

    /// Call after a document is opened so recents and session dirty state stay current.
    pub(super) fn session_on_file_opened(&mut self, path: &Path) {
        if let Some(paths) = self.session_state.controller.paths()
            && path.starts_with(&paths.backups_folder)
        {
            return;
        }
        self.session_state
            .controller
            .remember_file(path);
    }

    /// Call immediately after a document is saved so its owned backup is dropped.
    ///
    /// When the disk was slow, more may have been typed since. The copy of that stays until the next one is written,
    /// which happens at once, so that it is newer than the file.
    pub(super) fn session_on_document_saved(&mut self, path: Option<&Path>, name: &str) {
        let more = path.is_some_and(|path| {
            self.with_editor(|ed| ed.tabs().iter().any(|tab| tab.path() == Some(path) && !tab.is_diff() && tab.is_dirty()))
        });
        let backups = self.session_state.controller.backups_mut();
        if more {
            backups.copy_again(path, name);
            self.session_keep_copies();
        } else {
            backups.drop_backup(path, name);
        }
        self.session_state.controller.mark_dirty();
    }

    /// Hands the unsaved text of all tabs to the thread that keeps copies, for when the window is about to wait.
    pub(super) fn session_keep_copies(&mut self) {
        if !self.session_state.initialized || self.session_state.shutting_down {
            return;
        }
        self.unmount_active_editor();
        self.session_state.controller.backups_mut().sync_editor(&self.editor);
        self.mount_active_editor();
    }

    /// Call after a document is closed and its changes were saved or explicitly discarded.
    pub(super) fn session_on_document_closed(&mut self, path: Option<&Path>, name: &str) {
        self.session_state
            .controller
            .backups_mut()
            .drop_backup(path, name);
        self.session_state.controller.mark_dirty();
    }

    /// Call from `workspace_handle_rename` right after `Editor::retarget_path(old, new)` returned
    /// `true` (never when the retarget was refused, so a colliding tab keeps its old backup).
    ///
    /// Moves the unsaved-text recovery backup from the old path's key to the new path's key using
    /// the live editor text. The old backup file is deleted only after the new one was written; a
    /// failed write leaves it untouched. Returns a non-secret warning when the old backup had to
    /// be kept.
    pub(super) fn session_on_document_retargeted(
        &mut self,
        old_path: &Path,
        new_path: &Path,
    ) -> Option<String> {
        if !self.session_state.initialized {
            return None;
        }
        // Keep the mounted widget authoritative: its text lives in the slot until swapped back.
        self.unmount_active_editor();
        let outcome = self.session_state.controller.retarget_backup(
            &self.editor,
            old_path,
            new_path,
        );
        self.mount_active_editor();
        match outcome {
            BackupRetarget::Kept(reason) => {
                self.log_output(format!("[session] {reason}"));
                Some(reason)
            }
            BackupRetarget::Moved | BackupRetarget::Dropped | BackupRetarget::Untracked => None,
        }
    }

    /// Call when the terminal reports `TerminalEvent::SessionDirty` (it already waited 3 s since
    /// the last change): the tabs and splits are written on the next tick.
    pub(super) fn session_on_terminal_session_dirty(&mut self) {
        self.session_state.terminal_dirty = true;
    }

    /// Puts the terminal tabs and splits of the last run back (`restore_sessions`, on by default).
    /// Only folders that still exist are used, no shell is started and no command runs: the
    /// restored panes stay empty until the user shows the terminal.
    fn session_restore_terminal(&mut self) {
        let (Some(storage), Some(file)) = (
            self.session_state.storage.clone(),
            self.session_state.terminal_file.clone(),
        ) else {
            return;
        };
        if !storage.exists(&file) {
            return;
        }
        let text = match storage.read(&file) {
            Ok(text) => text,
            Err(err) => {
                self.log_output(format!("[session] can't read the terminal sessions: {err}"));
                return;
            }
        };
        let Some(session) = TerminalSession::read(&text) else {
            self.log_output("[session] terminal session file is invalid and was ignored".to_owned());
            return;
        };
        // `restore_sessions` and the folder rules are the user's, applied before the dock decides.
        let terminal_settings = self.settings.borrow().terminal.clone();
        let own = self.workspace_folders();
        let is_there = |folder: &str| super::terminal::may_look_for(folder, &own) && Path::new(folder).is_dir();
        let restored = self
            .terminal_with(|term| {
                term.apply_settings(&terminal_settings);
                if !term.options().restore_sessions || term.tab_count() > 0 {
                    return false;
                }
                term.restore_session(&session, &is_there, true)
            })
            .unwrap_or(false);
        if restored {
            self.session_state.terminal_seen_tabs = true;
            self.terminal_sync_workspace();
        }
        // Written again only when it changes from what was just read.
        self.session_state.terminal_written = Some(text);
        self.session_state.terminal_dirty = false;
    }

    /// Writes the terminal session when it differs from what is on disk. An empty session is only
    /// written once tabs existed this run, so a run that never used the terminal keeps the old one.
    fn session_save_terminal(&mut self, force: bool) {
        if !force && !self.session_state.terminal_dirty || self.session_state.controller.is_beside() {
            return;
        }
        self.session_state.terminal_dirty = false;
        let (Some(storage), Some(file)) = (
            self.session_state.storage.clone(),
            self.session_state.terminal_file.clone(),
        ) else {
            return;
        };
        let Some((tabs, enabled, text)) = self.terminal_with(|term| {
            (
                term.tab_count(),
                term.options().restore_sessions,
                term.capture_session().write(),
            )
        }) else {
            return;
        };
        if tabs > 0 {
            self.session_state.terminal_seen_tabs = true;
        }
        if !enabled || (tabs == 0 && !self.session_state.terminal_seen_tabs) {
            return;
        }
        if self.session_state.terminal_written.as_deref() == Some(text.as_str()) {
            return;
        }
        match storage.write(&file, &text) {
            Ok(()) => self.session_state.terminal_written = Some(text),
            Err(err) => self.log_output(format!("[session] can't save the terminal sessions: {err}")),
        }
    }

    /// Notes what changed since the last frame. The editors that are in the window say their version
    /// themselves, their tabs hold an empty one meanwhile.
    fn session_watch(&mut self, now: Instant) {
        let shown = [
            self.with_mounted_editor(|code| code.document().version()),
            self.documents_with_split_editor(|code| code.document().version()),
            self.documents_with_shown_diff(|diff| diff.right_editor().document().version()),
        ];
        self.session_state
            .controller
            .watch(&self.editor, shown, now);
    }

    /// Writes what is due: copies of unsaved text and the session. Only then the active editor is
    /// taken out of the window and put back. Says after how long it wants to be asked again, however
    /// still the window is.
    pub(super) fn session_tick(&mut self) -> Option<Duration> {
        if !self.session_state.initialized || self.session_state.shutting_down {
            return None;
        }
        if self.session_state.terminal_dirty {
            self.session_save_terminal(false);
        }
        let now = Instant::now();
        self.session_watch(now);
        if let Some((names, why)) = self.session_state.controller.copies_failed(now) {
            self.set_status(crate::settings::no_copy(&names, &why), true);
        }
        let scenes = self.session_copy_scenes(now);
        let stops = self.stops_tick(now);
        if self.session_state.controller.is_due(now) {
            // The terminal reports changes itself; the periodic save is the safety net.
            self.session_save_terminal(true);
            let snapshot = self.snapshot();
            let bounds = self.session_state.window_bounds;
            let ui_scale = self.session_state.resolved_ui_scale;
            let solution = self.session_state.last_solution.clone();

            self.unmount_active_editor();
            {
                let settings = self.settings.borrow();
                self.session_state.controller.tick(
                    now,
                    &settings,
                    &self.editor,
                    &self.dock,
                    &snapshot,
                    bounds,
                    ui_scale,
                    solution.as_deref(),
                );
            }
            self.mount_active_editor();
        }
        let project = self.session_retry_project_settings();
        let texts = self.session_state.controller.wants_frame_in(now);
        texts.into_iter().chain(scenes).chain(stops).chain(project).min()
    }

    /// Writes the settings of a project again that couldn't be written, for example since another program held the file.
    /// How long until the next try is due.
    fn session_retry_project_settings(&mut self) -> Option<Duration> {
        if self.settings.borrow().pending_workspace_write_count() == 0 {
            return None;
        }
        let storage = self.session_state.storage.clone()?;
        let now = self.now_ms();
        let tried = self.settings.borrow_mut().retry_workspace_writes(storage.as_ref(), now, false);
        if tried.current_saved {
            self.set_status("Folder settings saved", false);
        }
        tried.retry_in_seconds.map(Duration::from_secs_f64)
    }

    /// Copies the unsaved scenes a second after one was changed or saved. How long until the next copy is due.
    fn session_copy_scenes(&mut self, now: Instant) -> Option<Duration> {
        let state = self.engine_texts_state();
        let (seen, due) = &mut self.session_state.scenes_copied;
        if *seen != state {
            *seen = state;
            due.get_or_insert(now + BACKUP_AFTER);
        }
        if self.session_state.controller.backups_mut().has_failed_scene() {
            due.get_or_insert(now + BACKUP_AGAIN);
        }
        let at = (*due)?;
        if at > now {
            return Some(at - now);
        }
        *due = None;
        if let Some(view) = workspace_mut!(self) {
            // One at a time, and the text of the scene names those that are there.
            if view.copy_strokes() {
                *due = Some(now + BACKUP_AFTER);
            }
            self.session_state.controller.backups_mut().sync_scenes(view.unsaved_texts());
        }
        self.session_state.scenes_copied.1.map(|at| at - now)
    }

    /// Clean close/shutdown hook: unmounts the active editor, persists final session state,
    /// dock layout, recents, user settings (secret-protected), workspace overrides, hand
    /// keybindings, and dirty-tab backups. Safe to call once on exit.
    pub(super) fn session_shutdown(&mut self) -> SessionSaveReport {
        if !self.session_state.initialized || self.session_state.shutting_down {
            return SessionSaveReport::default();
        }
        self.session_state.shutting_down = true;
        self.session_save_terminal(true);
        self.vcs_end_clone();
        self.stops_write();

        let snapshot = self.snapshot();
        let bounds = self.session_state.window_bounds;
        let ui_scale = self.session_state.resolved_ui_scale;
        let solution = self.session_state.last_solution.clone();

        self.unmount_active_editor();
        let report = {
            let mut settings = self.settings.borrow_mut();
            let keybindings = self.keybindings.borrow();
            self.session_state.controller.shutdown(
                &mut settings,
                &keybindings,
                &self.editor,
                &self.dock,
                &snapshot,
                bounds,
                ui_scale,
                solution.as_deref(),
            )
        };
        self.mount_active_editor();

        if let Some(warn) = &report.credential_warning {
            self.log_output(format!("[session] {warn}"));
        }
        for err in &report.errors {
            self.log_output(format!("[session] save error: {err}"));
        }
        report
    }
}
