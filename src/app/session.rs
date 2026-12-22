//! Application session lifecycle integration for [`super::HexApp`].
//!
//! Wires [`crate::settings::SessionController`] cleanly to startup/CLI precedence,
//! workspace switching, dock & active-tab restoration, incremental dirty-buffer backups
//! (including the currently mounted editor widget), and clean shutdown saves.
//!
//! All disk access uses caller-supplied paths under a separate Rust-only data folder
//! (`HexRust` / `hex-rust`) so C# Hex user data is never overwritten. Existing C# files
//! may only be read as optional legacy sources. Constructing [`SessionState::default`]
//! performs zero disk I/O and reads no environment variables.

use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use horizon_terminal::sessions::Session as TerminalSession;
use horizon_ui::settings::{DiskStorage, SettingsStorage};

use horizon::ui::lists::TabStripView;

use crate::bridge::{BottomTab, SidebarView};
use crate::dock::{BOTTOM_ID, SIDEBAR_ID};
use crate::editor::TabId;
use crate::settings::{
    AuxiliaryWindowSnapshot, BackupRetarget, CredentialStore, LEGACY_FILE, LEGACY_KEYS_FILE,
    SessionController, SessionPaths, SessionSaveReport, SettingsPanel, StartupReport,
    TERMINAL_SESSIONS_FILE, WindowBounds,
};
use crate::workspace::ExplorerPanel;

/// Per-instance session state stored as `session_state` on [`super::HexApp`].
///
/// Default construction is completely inert (no env reads, no filesystem access).
pub(super) struct SessionState {
    pub(super) controller: SessionController,
    pub(super) storage: Option<Rc<dyn SettingsStorage>>,
    pub(super) backups_root: Option<PathBuf>,
    /// The main window as last said ([`super::HexApp::session_on_window_changed`]) or restored.
    pub(super) window_bounds: Option<WindowBounds>,
    /// Floating editor windows of the last run, for the host to open again (taken once).
    pub(super) restored_auxiliary_windows: Vec<AuxiliaryWindowSnapshot>,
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
}

impl Default for SessionState {
    fn default() -> Self {
        Self {
            controller: SessionController::new(),
            storage: None,
            backups_root: None,
            window_bounds: None,
            restored_auxiliary_windows: Vec::new(),
            resolved_ui_scale: None,
            last_solution: None,
            initialized: false,
            shutting_down: false,
            terminal_file: None,
            terminal_written: None,
            terminal_dirty: false,
            terminal_seen_tabs: false,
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
///    - Windows: `%LOCALAPPDATA%/HexRust`
///    - macOS: `$HOME/Library/Application Support/HexRust`
///    - Linux/Unix: `$XDG_DATA_HOME/hex-rust` or `$HOME/.local/share/hex-rust`
///
/// Returns `None` if no suitable base directory variable is set.
pub(super) fn rust_hex_data_dir() -> Option<PathBuf> {
    if let Ok(explicit) = std::env::var("HEX_RUST_DATA_DIR") {
        let trimmed = explicit.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed));
        }
    }
    if let Ok(hex_home) = std::env::var("HEX_HOME") {
        let trimmed = hex_home.trim();
        if !trimmed.is_empty() {
            let root = PathBuf::from(trimmed);
            let data = root.join("data");
            return Some(if data.is_dir() { data } else { root });
        }
    }
    // Tests start the whole app, so without this they would write into the user's own folder.
    if cfg!(test) {
        let name = format!("hex-test-data-{}", std::process::id());
        return Some(std::env::temp_dir().join(name));
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
        && (dir.join("settings").is_dir() || dir.join("data").is_dir())
    {
        return Some(dir.join("data"));
    }
    #[cfg(target_os = "windows")]
    {
        if let Ok(local) = std::env::var("LOCALAPPDATA")
            && !local.trim().is_empty()
        {
            return Some(PathBuf::from(local).join("HexRust"));
        }
        None
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(home) = std::env::var("HOME")
            && !home.trim().is_empty()
        {
            return Some(
                PathBuf::from(home)
                    .join("Library")
                    .join("Application Support")
                    .join("HexRust"),
            );
        }
        None
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        if let Ok(xdg) = std::env::var("XDG_DATA_HOME")
            && !xdg.trim().is_empty()
        {
            return Some(PathBuf::from(xdg).join("hex-rust"));
        }
        if let Ok(home) = std::env::var("HOME")
            && !home.trim().is_empty()
        {
            return Some(PathBuf::from(home).join(".local/share/hex-rust"));
        }
        None
    }
}

/// Public data root directory for `main.rs` (`BoundsStore`) so window bounds stay unified
/// under the same `HEX_HOME` / portable / `%LOCALAPPDATA%\HexRust\` root.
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

/// Aligned `breakpoints/<hash>.json` path under the data root.
#[allow(dead_code)]
pub(crate) fn breakpoints_file(hash: &str) -> Option<PathBuf> {
    Some(
        rust_hex_data_dir()?
            .join("breakpoints")
            .join(format!("{hash}.json")),
    )
}

/// Enumerates `.hor` crash-recovery backup files strictly inside an explicit owned folder.
/// Never walks subdirectories or follows arbitrary external paths.
fn read_owned_backups(backups_dir: &Path) -> Vec<(PathBuf, String)> {
    let Ok(read_dir) = std::fs::read_dir(backups_dir) else {
        return Vec::new();
    };
    let mut entries = Vec::new();
    for item in read_dir.flatten() {
        let path = item.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let is_hor = path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("hor"));
        if !is_hor {
            continue;
        }
        if let Ok(text) = std::fs::read_to_string(&path) {
            entries.push((path, text));
        }
    }
    entries
}

/// Confines backup deletion strictly to direct `.hor` files inside `backups_root`.
/// Refuses symlinks, traversal paths (`..`), non-`.hor` files, and anything outside the root.
fn remove_owned_backup(backups_root: Option<&Path>, path: &Path) -> io::Result<()> {
    let Some(root) = backups_root else {
        return Ok(());
    };
    let is_hor = path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("hor"));
    if !is_hor {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "refusing to delete non-backup file",
        ));
    }
    if path.file_name().is_none() || path.parent() != Some(root) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "refusing to delete backup outside owned folder",
        ));
    }
    let meta = std::fs::symlink_metadata(path)?;
    if !meta.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "refusing to delete non-regular backup path",
        ));
    }
    let canon_root = std::fs::canonicalize(root)?;
    let canon_path = std::fs::canonicalize(path)?;
    if canon_path.parent() != Some(canon_root.as_path()) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "refusing to delete backup escaping owned folder",
        ));
    }
    std::fs::remove_file(canon_path)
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
        let backups_root = paths.backups_folder.clone();
        // `--fresh`: no backups, tabs, workspace or last file of before (C# `HexLaunch.Fresh`).
        let fresh = self.options.fresh;
        let backup_entries = if fresh {
            Vec::new()
        } else {
            read_owned_backups(&backups_root)
        };

        // Asked before anything is written: did an earlier run of Hex leave something here?
        let existing_user = [
            Some(&paths.settings_file),
            Some(&paths.session_file),
            Some(&paths.keys_file),
            Some(&paths.recent_file),
            paths.legacy_settings_file.as_ref(),
        ]
        .into_iter()
        .flatten()
        .any(|file| file.exists());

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

        // Keep mounted editor authoritative: unmount before restoring tabs & backups.
        self.unmount_active_editor();
        let report: StartupReport = {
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
                &backup_entries,
                follows_system,
            )
        };
        let actions = self.editor.take_actions();
        self.queue.extend(actions);
        self.guidance_load(&root, existing_user);

        self.session_state.storage = Some(Rc::clone(&storage));
        self.session_state.terminal_file = Some(root.join(TERMINAL_SESSIONS_FILE));
        self.session_state.backups_root = Some(backups_root);
        self.session_state.window_bounds = report.window_bounds;
        self.session_state.restored_auxiliary_windows = report.auxiliary_windows.clone();
        self.session_state.resolved_ui_scale = Some(report.ui_scale);
        self.session_state.last_solution = report.resolved_solution.clone();
        self.session_state.controller = controller;

        // Wire real storage, explicit paths, and credential store into the mounted SettingsPanel.
        let settings_id = self.settings_panel;
        let user_path = Some(paths.settings_file);
        let keys_path = Some(paths.keys_file);
        self.with_sidebar_ui(|pane_ui| {
            if let Some(panel) = settings_id.and_then(|id| pane_ui.get_mut::<SettingsPanel>(id)) {
                panel.configure_persistence(
                    Rc::clone(&storage),
                    user_path,
                    keys_path,
                    credential_store.clone(),
                );
            }
        });

        // Restored recents. The UI scale (CLI `--scale` > session scale > setting) and every other
        // live setting are applied by `preferences_startup` below.
        self.recent_files = self.session_state.controller.recent_files().clone();
        self.welcome
            .set_recent_files(&mut self.ui, &self.recent_files, &self.theme);

        // Apply restored shell/dock visibility from settings + dock.
        // A `--fresh` launch (or starting with no workspace folder and no open files) always
        // starts clean with both panels collapsed so Welcome fills the frame like C#.
        if fresh || (report.resolved_workspace.is_none() && cli_files.is_empty()) {
            self.sidebar_visible = false;
            self.bottom_visible = false;
            self.dock.set_tool_panel_visible(SIDEBAR_ID, false);
            self.dock.set_tool_panel_visible(BOTTOM_ID, false);
        } else {
            let s = self.settings.borrow();
            self.sidebar_visible = !s.side_bar_hidden;
            self.bottom_visible = !s.panel_hidden;
        }
        // The side bar view and the bottom panel tab the last run ended on (the Settings page is a
        // place to visit, never to start on).
        if let Some(view) = report.sidebar_view
            && view != SidebarView::Settings
        {
            self.sidebar_view = view;
        }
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
        if !fresh {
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
                .is_some_and(|count| count == 0)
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

        // Pictures of the last run open as picture tabs (they are no text for the editor to read),
        // then the tab that was active is put back, unless files named on the command line stay in
        // front.
        for path in &report.placeholders {
            if !self.previews_open_picture(path) {
                self.log_output(format!(
                    "[session] picture '{}' was not reopened",
                    path.display()
                ));
            }
        }
        if self.options.files.is_empty()
            && let Some(active) = report.active_path.as_deref()
        {
            self.session_reselect(active, &report.placeholders);
        }
        self.tabs_dirty = true;
        self.layout_dirty = true;

        // Theme, scale, editor options, key layer, excludes, git: everything the settings say.
        self.preferences_startup();

        // Surface concise non-secret startup notices.
        if !report.restored_backups.is_empty() {
            self.set_status(
                format!(
                    "Recovered unsaved edits: {}",
                    report.restored_backups.join(", ")
                ),
                false,
            );
        } else if !report.skipped_documents.is_empty() {
            self.set_status(
                format!(
                    "Skipped {} missing file(s) from previous session",
                    report.skipped_documents.len()
                ),
                false,
            );
        }
        for warning in report.warnings {
            self.log_output(format!("[session] {warning}"));
        }
    }

    /// Shows `tab` in the bottom panel's tab strip and view without opening or hiding the panel
    /// (what `ShowBottomTab` does, which also forces the panel open).
    fn session_select_bottom_tab(&mut self, tab: BottomTab) {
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
            self.previews_open_picture(active);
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

    /// The floating editor windows of the last run, once: the host opens each again.
    #[allow(
        dead_code,
        reason = "a hook for the shell, the previews and the window host to call"
    )]
    pub(super) fn session_take_restored_auxiliary_windows(
        &mut self,
    ) -> Vec<AuxiliaryWindowSnapshot> {
        std::mem::take(&mut self.session_state.restored_auxiliary_windows)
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

    /// Call when a floating editor window opens, moves, resizes or closes: all of them now.
    #[allow(
        dead_code,
        reason = "a hook for the shell, the previews and the window host to call"
    )]
    pub(super) fn session_set_auxiliary_windows(&mut self, windows: Vec<AuxiliaryWindowSnapshot>) {
        self.session_state.controller.set_auxiliary_windows(windows);
        self.session_state.controller.mark_dirty();
    }

    /// Attaches the restored workspace folder into Explorer, VCS, Tools, and Terminal
    /// (called from `session_startup`, avoiding duplicate workspace settings loads).
    fn apply_restored_workspace(&mut self, folder: PathBuf) {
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
        self.vcs.borrow_mut().attach_workspace(roots);
        self.tools.set_workspace_roots(primary, extra);
        self.terminal_sync_workspace();
        let settings_id = self.settings_panel;
        self.with_sidebar_ui(|pane_ui| {
            if let Some(panel) = settings_id.and_then(|id| pane_ui.get_mut::<SettingsPanel>(id)) {
                panel.sync_from_model();
            }
        });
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
            if let Some(msg) = err {
                self.set_status(msg, true);
            }
        }
        let settings_id = self.settings_panel;
        self.with_sidebar_ui(|pane_ui| {
            if let Some(panel) = settings_id.and_then(|id| pane_ui.get_mut::<SettingsPanel>(id)) {
                panel.sync_from_model();
            }
        });
        self.session_state.controller.mark_dirty();
        // The workspace's `.hex/settings.hor` may override anything: apply it now, not at the poll.
        self.preferences_refresh();
    }

    /// Call after a document is opened so recents and session dirty state stay current.
    pub(super) fn session_on_file_opened(&mut self, path: &Path) {
        if let Some(root) = self.session_state.backups_root.as_deref()
            && path.starts_with(root)
        {
            return;
        }
        self.session_state
            .controller
            .remember_file(path.to_path_buf(), None);
        self.recent_files = self.session_state.controller.recent_files().clone();
    }

    /// Call immediately after a document is saved so its owned backup is dropped.
    pub(super) fn session_on_document_saved(&mut self, path: Option<&Path>, name: &str) {
        let root = self.session_state.backups_root.clone();
        self.session_state
            .controller
            .drop_saved_backup(path, name, &|target| {
                remove_owned_backup(root.as_deref(), target)
            });
        self.session_state.controller.mark_dirty();
    }

    /// Call after a document is closed and its changes were saved or explicitly discarded.
    pub(super) fn session_on_document_closed(&mut self, path: Option<&Path>, name: &str) {
        let root = self.session_state.backups_root.clone();
        self.session_state
            .controller
            .drop_saved_backup(path, name, &|target| {
                remove_owned_backup(root.as_deref(), target)
            });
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
        let root = self.session_state.backups_root.clone();
        // Keep the mounted widget authoritative: its text lives in the slot until swapped back.
        self.unmount_active_editor();
        let outcome = self.session_state.controller.retarget_backup(
            &self.editor,
            old_path,
            new_path,
            &|target| remove_owned_backup(root.as_deref(), target),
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
                self.log_output(format!("[session] terminal sessions not read: {err}"));
                return;
            }
        };
        let Some(session) = TerminalSession::read(&text) else {
            self.log_output("[session] terminal sessions file did not read; ignored".to_owned());
            return;
        };
        // `restore_sessions` and the folder rules are the user's, applied before the dock decides.
        let terminal_settings = self.settings.borrow().terminal.clone();
        let restored = self
            .terminal_with(|term| {
                term.apply_settings(&terminal_settings);
                if !term.options().restore_sessions || term.tab_count() > 0 {
                    return false;
                }
                term.restore_session(&session, &|folder| Path::new(folder).is_dir(), true)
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
        if !force && !self.session_state.terminal_dirty {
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
            Err(err) => self.log_output(format!("[session] terminal sessions not saved: {err}")),
        }
    }

    /// Incremental tick hook: only unmounts/remounts the active editor when a backup or
    /// session save interval actually expires, guaranteeing active dirty edits are captured.
    pub(super) fn session_tick(&mut self, dt: f32) {
        if !self.session_state.initialized || self.session_state.shutting_down {
            return;
        }
        if self.session_state.terminal_dirty {
            self.session_save_terminal(false);
        }
        if !self.session_state.controller.advance_timers(dt) {
            return;
        }
        // The terminal reports changes itself; the periodic save is the safety net.
        self.session_save_terminal(true);
        let snapshot = self.snapshot();
        let bounds = self.session_state.window_bounds;
        let ui_scale = self.session_state.resolved_ui_scale;
        let solution = self.session_state.last_solution.clone();
        let root = self.session_state.backups_root.clone();

        self.unmount_active_editor();
        {
            let settings = self.settings.borrow();
            self.session_state.controller.tick(
                0.0,
                &settings,
                &self.editor,
                &self.dock,
                &snapshot,
                bounds,
                ui_scale,
                solution.as_deref(),
                &|target| remove_owned_backup(root.as_deref(), target),
            );
        }
        self.mount_active_editor();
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

        let snapshot = self.snapshot();
        let bounds = self.session_state.window_bounds;
        let ui_scale = self.session_state.resolved_ui_scale;
        let solution = self.session_state.last_solution.clone();
        let root = self.session_state.backups_root.clone();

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
                &|target| remove_owned_backup(root.as_deref(), target),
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
