//! Host integration for `crate::workspace` (`Workspace` & `ExplorerPanel`) inside `HexApp`.
//!
//! Solely owns `src/app/workspace.rs`. Uses explicit `crate::` paths and existing private
//! `HexApp` fields without editing `app.rs`, `panels.rs`, `commands.rs`, or `bridge.rs`.
//!
//! Per-instance state lives in [`WorkspaceState`] (cheap `Default`, no global state).
//! Keeps the mounted editor authoritative via `self.with_editor` / `self.mount_active_editor`,
//! preserves unsaved editor buffers on external edits/deletes/renames, avoids duplicating
//! `open_folder` or launch logic, and never launches external processes unasked.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use horizon::ui::file_browser::FileDialogRequest;
use horizon::ui::panels::TitleBar;
use horizon_core::Origin;
use horizon_layout::Style;
use horizon_tooling::FileChange;

use crate::bridge::{AppAction, BottomTab, SidebarView};
use crate::editor::{Editor, ExternalChangeKind};
use crate::search::{OpenText, SearchPanel, normalize_path_key};
use horizon_ui::Ui;
use horizon_ui::terminal_tabs::TerminalTabs;
use crate::workspace::disk::{DiskWatch, Shown};
use crate::workspace::{
    ExplorerFolderRequest, ExplorerPanel, QUICKLOOK_HEIGHT, QUICKLOOK_WIDTH, QuickLookView, TreeRow,
    WORKSPACE_EXTENSION, WorkspaceEvent,
};
use crate::words::counted;
use crate::workspace::quicklook::{ABOVE, BELOW, CLOSE, OPEN};

/// Per-instance host state for workspace integration.
/// Add `workspace_state: WorkspaceState` to `HexApp` and initialize with `WorkspaceState::default()`.
#[derive(Debug, Default)]
pub(super) struct WorkspaceState {
    /// Cached list of dirty open file paths last pushed to `ExplorerPanel::set_unsaved_files`.
    pub(super) last_dirty_paths: Vec<PathBuf>,
    /// Last active file path revealed in the explorer to avoid redundant tree expansion.
    /// The tree has not shown the file in front yet; it does as soon as it is on screen.
    pub(super) tree_behind: bool,
    /// Last solution file (`.sln`/`.slnx`) synced to `Tools`.
    pub(super) last_solution_path: Option<PathBuf>,
    /// Dirty tabs whose backing file/folder was renamed or moved on disk.
    /// Old/new path pairs `Editor::retarget_path` could not apply (collision). Tabs stay open at the old path.
    pub(super) pending_retargets: Vec<(PathBuf, PathBuf)>,
    /// Dirty tabs with pending external disk modifications or deletions.
    pub(super) conflicted_files: Vec<PathBuf>,
    /// Coalesced flag requesting an async re-scan in `SearchPanel` when an active query exists.
    pub(super) search_refresh_pending: bool,
    /// Last `(repo_root, status_serial)` pushed to the explorer, so unchanged `GitStatus` maps are
    /// never cloned again on idle ticks.
    pub(super) last_git_serial: Option<(PathBuf, u64)>,
    /// Floating QuickLook preview modal widget (`Space` in Explorer).
    pub(super) quicklook_widget: Option<horizon::ui::WidgetId>,
    /// What had the keyboard when it opened.
    before_quicklook: Option<horizon::ui::WidgetId>,
    pub(super) quicklook_open: bool,
    /// Wakes the window when another program changes what it shows, and what it was told to watch.
    disk: Option<DiskWatch>,
    watched_rows: Option<Arc<Vec<TreeRow>>>,
    watched_files: Vec<PathBuf>,
}

/// Puts a card in the middle of the window, smaller than `size` where that has no room but never below `least`.
pub(super) fn in_the_middle(ui: &mut horizon::ui::Ui, id: horizon::ui::WidgetId, window: horizon_core::Rect, size: glam::Vec2, least: glam::Vec2) {
    let size = size.min((window.size() - glam::Vec2::splat(40.0)).max(least));
    let place = Style {
        anchor: Origin::TopLeft,
        position: (window.min() + (window.size() - size) * 0.5).round(),
        size,
        ..Style::default()
    };
    if ui.style(id) != Some(&place) {
        ui.set_style(id, place);
    }
}

impl super::HexApp {
    /// Opens or closes the floating `QuickLook` preview card for the selected Explorer row.
    #[allow(dead_code)] // for `explorer.quicklook` command routing in `app.rs`
    pub(super) fn workspace_toggle_quicklook(&mut self) {
        if self.workspace_state.quicklook_open {
            self.workspace_quicklook_close();
            return;
        }
        let exp_id = self.explorer_panel;
        let path = self
            .with_sidebar_ui(|pane_ui| {
                exp_id
                    .and_then(|id| pane_ui.get::<ExplorerPanel>(id))
                    .and_then(|panel| panel.selected_file_path())
            })
            .flatten();
        let Some(path) = path else {
            return;
        };
        let widget = match self.workspace_state.quicklook_widget {
            Some(id) => id,
            None => {
                let id = self.ui.add(QuickLookView::default());
                self.workspace_state.quicklook_widget = Some(id);
                id
            }
        };
        let code = self.theme.code_font_face();
        if let Some(view) = self.ui.get_mut::<QuickLookView>(widget) {
            view.set_code_font(&code);
            view.show_path(path);
        }
        let z = self.popup_next_z();
        self.ui.set_z(widget, z);
        self.ui.set_visible(widget, true);
        self.workspace_state.quicklook_open = true;
        // The keys are for it until it closes.
        self.workspace_state.before_quicklook = self.ui.focused();
        self.ui.set_modal(widget, true);
        self.ui.set_keyboard_focus(Some(widget));
        self.layout_dirty = true;
        self.ui.request_redraw();
    }

    #[allow(dead_code)]
    pub(super) fn workspace_quicklook_visible(&self) -> bool {
        self.workspace_state.quicklook_open
    }

    #[allow(dead_code)]
    pub(super) fn workspace_quicklook_layout(&mut self, viewport: horizon_core::Rect) {
        if !self.workspace_state.quicklook_open {
            return;
        }
        let Some(id) = self.workspace_state.quicklook_widget else {
            return;
        };
        let size = glam::vec2(QUICKLOOK_WIDTH, QUICKLOOK_HEIGHT);
        in_the_middle(&mut self.ui, id, viewport, size, glam::vec2(240.0, 180.0));
    }

    #[allow(dead_code)]
    pub(super) fn workspace_quicklook_close(&mut self) {
        self.workspace_state.quicklook_open = false;
        if let Some(id) = self.workspace_state.quicklook_widget {
            self.ui.set_visible(id, false);
            self.ui.set_modal(id, false);
        }
        if let Some(before) = self.workspace_state.before_quicklook.take() {
            self.ui.set_keyboard_focus(Some(before));
        }
        self.ui.request_redraw();
    }

    #[allow(dead_code)]
    pub(super) fn workspace_handle_quicklook_action(
        &mut self,
        widget: horizon::ui::WidgetId,
        action: &horizon::ui::Action,
    ) -> bool {
        if self.workspace_state.quicklook_widget != Some(widget) {
            return false;
        }
        let horizon::ui::Action::Custom(cmd) = action else {
            return false;
        };
        match cmd.as_str() {
            CLOSE => self.workspace_quicklook_close(),
            OPEN => {
                let target = self
                    .ui
                    .get::<QuickLookView>(widget)
                    .and_then(|v| v.path().map(Path::to_path_buf));
                self.workspace_quicklook_close();
                if let Some(path) = target {
                    self.queue.push(AppAction::OpenFile(path));
                }
            }
            ABOVE | BELOW => {
                let delta = if cmd == ABOVE { -1 } else { 1 };
                let exp_id = self.explorer_panel;
                let next = self
                    .with_sidebar_ui(|pane_ui| {
                        exp_id
                            .and_then(|id| pane_ui.get_mut::<ExplorerPanel>(id))
                            .and_then(|p| p.step_selection(delta))
                    })
                    .flatten();
                if let Some(path) = next
                    && let Some(view) = self.ui.get_mut::<QuickLookView>(widget)
                {
                    view.show_path(path);
                    self.ui.request_redraw();
                }
            }
            _ => return false,
        }
        true
    }

    /// Open a folder, `.hex-workspace`, `.sln`, `.slnx`, or `*.*proj` only when it is not
    /// already the active workspace/sole root/solution (prevents double-opening and preserves
    /// expansion/selection state). Returns `true` if a new workspace was opened.
    ///
    /// A real switch first asks about unsaved merge choices (`confirm_merge_choices_loss`); on
    /// cancel nothing changes. Already being on `path` neither asks nor reopens.
    pub(super) fn workspace_open_if_changed(&mut self, path: PathBuf) -> bool {
        let path = crate::workspace::full_path(&path);
        let exp_id = self.explorer_panel;
        let current = self
            .with_sidebar_ui(|pane_ui| {
                exp_id
                    .and_then(|id| pane_ui.get::<ExplorerPanel>(id))
                    .is_some_and(|panel| panel.is_current(&path))
            })
            .unwrap_or(false);
        let place = path.clone();
        let again = move |app: &mut Self| {
            if app.workspace_open_if_changed(place.clone()) {
                app.reveal_explorer_sidebar();
            }
        };
        if current || !self.from_the_beginning(again, |app| app.confirm_merge_choices_loss(false)) {
            return false;
        }
        let open_res = self.with_sidebar_ui(|pane_ui| {
            let panel = exp_id.and_then(|id| pane_ui.get_mut::<ExplorerPanel>(id))?;
            let res = panel.open_if_changed(&path);
            // `open` queues a `WorkspaceSwitched` that `workspace_after_switch` already applies.
            let rest = if matches!(res, Ok(true)) {
                switched_rest(panel.take_events())
            } else {
                Vec::new()
            };
            Some((res, rest))
        });

        match open_res.flatten() {
            Some((Ok(false), _)) => false,
            Some((Ok(true), rest)) => {
                self.workspace_after_switch(Some(&path));
                self.workspace_handle_events(rest);
                true
            }
            Some((Err(err), _)) => {
                self.set_status(format!("Cannot open {}: {err}", path.display()), true);
                false
            }
            None => false,
        }
    }

    /// Explicitly open or reload a workspace path, resetting stale UI edit/menu/trash state.
    /// The single guarded entry for every folder, `.hex-workspace`, solution and project open
    /// (Open Folder, recents, session, CLI): unsaved merge choices are asked about once before
    /// anything changes, and cancelling leaves the current workspace untouched (returns `false`).
    pub(super) fn workspace_open_path(&mut self, path: PathBuf) -> bool {
        // One way to write it, or the files in it seem to lie outside of it.
        let path = crate::workspace::full_path(&path);
        let place = path.clone();
        let again = move |app: &mut Self| {
            app.open_folder(place.clone());
        };
        if !self.from_the_beginning(again, |app| app.confirm_merge_choices_loss(false)) {
            return false;
        }
        // The panels of the side bar are built when first shown, and it may never have been.
        self.ensure_sidebar_page_mounted(SidebarView::Explorer);
        let exp_id = self.explorer_panel;
        let open_res = self.with_sidebar_ui(|pane_ui| {
            let panel = exp_id.and_then(|id| pane_ui.get_mut::<ExplorerPanel>(id))?;
            let res = panel.open(&path);
            let rest = if res.is_ok() {
                switched_rest(panel.take_events())
            } else {
                Vec::new()
            };
            Some((res, rest))
        });

        match open_res.flatten() {
            Some((Ok(()), rest)) => {
                self.workspace_after_switch(Some(&path));
                self.workspace_handle_events(rest);
                true
            }
            Some((Err(err), _)) => {
                self.set_status(format!("Cannot open {}: {err}", path.display()), true);
                false
            }
            None => false,
        }
    }

    /// Refresh project/solution metadata and explorer rows while preserving expansion and
    /// selection, then drain any resulting events.
    /// Can replace the `AppAction::RefreshWorkspace` arm in `src/app.rs`.
    pub(super) fn workspace_refresh(&mut self) {
        let exp_id = self.explorer_panel;
        let events = self
            .with_sidebar_ui(|pane_ui| {
                let panel = exp_id.and_then(|id| pane_ui.get_mut::<ExplorerPanel>(id))?;
                panel.refresh();
                Some(panel.take_events())
            })
            .flatten()
            .unwrap_or_default();
        self.workspace_handle_events(events);
        self.set_status("Workspace refreshed", false);
    }

    /// Immediately scan expanded directories and project/solution manifests (e.g. on window
    /// focus regain) and apply all resulting events.
    pub(super) fn workspace_on_window_focus(&mut self) {
        self.workspace_sync_unsaved_guard();
        let exp_id = self.explorer_panel;
        let events = self
            .with_sidebar_ui(|pane_ui| {
                let panel = exp_id.and_then(|id| pane_ui.get_mut::<ExplorerPanel>(id))?;
                Some(panel.check_changes_now())
            })
            .flatten()
            .unwrap_or_default();
        self.workspace_handle_events(events);
    }

    /// Hands git's status of the active repository to the explorer when there is another one, for the tints and dots of its rows.
    /// True if it did, and then the explorer has to be painted once more.
    pub(super) fn workspace_push_git_status(&mut self) -> bool {
        let (key, status) = {
            let vcs = self.vcs.borrow();
            let active = vcs.active_repository();
            let repo = active
                .and_then(|root| vcs.repositories().iter().find(|r| r.root == root))
                .or_else(|| vcs.repositories().first());
            let last = self.workspace_state.last_git_serial.as_ref();
            // Asked in every frame, so nothing is copied before it is known to be another one.
            if repo.map(|r| (&r.root, r.status_serial)) == last.map(|(root, serial)| (root, *serial)) {
                return false;
            }
            (repo.map(|r| (r.root.clone(), r.status_serial)), repo.and_then(|r| r.status.clone()))
        };
        self.workspace_state.last_git_serial = key;
        let exp_id = self.explorer_panel;
        self.with_sidebar_ui(|pane_ui| {
            if let Some(panel) = exp_id.and_then(|id| pane_ui.get_mut::<ExplorerPanel>(id)) {
                panel.set_git_status(status);
            }
        });
        true
    }

    /// Looks at the files at once when the system says that another program changed one that is shown.
    pub(super) fn workspace_take_disk_news(&mut self, is_in_front: bool) {
        let Some(disk) = &self.workspace_state.disk else { return };
        disk.set_in_front(is_in_front);
        if disk.take_changed() {
            self.workspace_on_window_focus();
            self.external_poll = 1.5;
            self.with_editor(Editor::poll_external_next);
            self.vcs.borrow_mut().files_changed();
        }
    }

    /// Tells the thread that watches the disk which folders and files are open, when that is not what it knows.
    pub(super) fn workspace_tell_disk(&mut self) {
        let exp_id = self.explorer_panel;
        let rows = |pane_ui: &Ui| Some(exp_id.and_then(|id| pane_ui.get::<ExplorerPanel>(id))?.workspace().shared_rows().clone());
        let rows = self.read_sidebar_ui(rows).flatten();
        let state = &self.workspace_state;
        let is_known = match (&rows, &state.watched_rows) {
            (Some(rows), Some(watched)) => Arc::ptr_eq(rows, watched),
            (None, None) => true,
            _ => false,
        };
        let files = || self.editor.tabs().iter().filter_map(|tab| tab.path());
        if is_known && files().eq(state.watched_files.iter().map(PathBuf::as_path)) {
            return;
        }
        let files: Vec<PathBuf> = files().map(Path::to_path_buf).collect();
        if self.workspace_state.disk.is_none() {
            // Tried again in the next frame, as the window gives its waker a little later.
            let Some(wake) = self.tools.debug.waker() else { return };
            self.workspace_state.disk = DiskWatch::start(move || wake());
        }
        let on_disk = |pane_ui: &Ui| Some(exp_id.and_then(|id| pane_ui.get::<ExplorerPanel>(id))?.workspace().on_disk(&files));
        let shown = self.read_sidebar_ui(on_disk).flatten().unwrap_or_else(|| Shown { files: files.clone(), ..Shown::default() });
        if let Some(disk) = &self.workspace_state.disk {
            disk.show(shown);
        }
        self.workspace_state.watched_rows = rows;
        self.workspace_state.watched_files = files;
    }

    /// Tells the Explorer which files have errors, when there is another list of problems.
    pub(super) fn workspace_push_errors(&mut self) {
        let problems = self.editor.shared_diagnostics();
        let mut errors: Vec<(PathBuf, usize)> = Vec::new();
        for item in problems.iter().filter(|item| item.is_error()) {
            match errors.iter_mut().find(|(path, _)| *path == item.path) {
                Some((_, count)) => *count += 1,
                None => errors.push((item.path.clone(), 1)),
            }
        }
        let panel = self.explorer_panel;
        self.with_sidebar_ui(|pane_ui| {
            if let Some(panel) = panel.and_then(|id| pane_ui.get_mut::<ExplorerPanel>(id)) {
                panel.set_errors(errors);
            }
        });
    }

    /// Drain `ExplorerPanel` actions, open requests, and incremental `WorkspaceEvent`s,
    /// keeping the unsaved-buffer guard in sync and refreshing dependent panes.
    /// Can replace block `// 1. ExplorerPanel actions` in `HexApp::poll_background_modules`.
    pub(super) fn workspace_poll_tick(&mut self) {
        self.workspace_sync_unsaved_guard();

        let exp_id = self.explorer_panel;
        let news = |pane_ui: &Ui| exp_id.and_then(|id| pane_ui.get::<ExplorerPanel>(id)).map(|panel| panel.has_news());
        let Some(has_news) = self.read_sidebar_ui(news).flatten() else {
            return;
        };
        let drained = has_news.then(|| {
            self.with_sidebar_ui(|pane_ui| {
                let panel = exp_id.and_then(|id| pane_ui.get_mut::<ExplorerPanel>(id))?;
                Some((
                    panel.take_actions(),
                    panel.take_events(),
                    panel.take_folder_requests(),
                ))
            })
        });
        let (actions, events, folder_requests) = drained.flatten().flatten().unwrap_or_default();

        for request in folder_requests {
            self.workspace_handle_folder_request(request);
        }

        // Preserve bridge action routing without double-opening files.
        self.queue.extend(actions);

        if !events.is_empty() {
            self.workspace_handle_events(events);
        }

        if self.workspace_state.search_refresh_pending {
            self.workspace_state.search_refresh_pending = false;
            self.workspace_refresh_active_search();
        }
    }

    /// Carries out one request the Explorer cannot (see [`ExplorerFolderRequest`]): the dialogs
    /// for adding a folder, opening and saving a workspace file, moving files, and the hand-offs
    /// to the system file manager, the terminal and Find in Files.
    pub(super) fn workspace_handle_folder_request(&mut self, request: ExplorerFolderRequest) {
        match request {
            ExplorerFolderRequest::Remove(path) => {
                self.workspace_remove_folder(&path);
            }
            ExplorerFolderRequest::AddFolderDialog => self.workspace_add_folder_dialog(),
            ExplorerFolderRequest::OpenWorkspaceDialog => self.workspace_open_workspace_dialog(),
            ExplorerFolderRequest::SaveWorkspace { save_as } => {
                self.workspace_save(save_as);
            }
            ExplorerFolderRequest::CloseWorkspace => {
                self.workspace_close();
            }
            ExplorerFolderRequest::Reveal(paths) => self.workspace_reveal_in_system(&paths),
            ExplorerFolderRequest::OpenInTerminal(folder) => {
                self.workspace_open_terminal_in(&folder);
            }
            ExplorerFolderRequest::FindInFolder { folder, scope } => {
                self.workspace_find_in_folder(&folder, &scope);
            }
            ExplorerFolderRequest::MoveTo(paths) => self.workspace_move_to_dialog(&paths),
            ExplorerFolderRequest::Compare { first, second } => self.compare_files(&first, &second),
        }
    }

    /// Where a workspace dialog starts: the first workspace folder, else nothing.
    fn workspace_dialog_start(&self) -> String {
        self.primary_root()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    /// "Add Folder to Workspace...": ask for a folder and add it.
    pub(super) fn workspace_add_folder_dialog(&mut self) {
        let req =
            FileDialogRequest::folder("Add Folder to Workspace", self.workspace_dialog_start());
        self.pick(&req, |app, picked| {
            app.workspace_add_folder(PathBuf::from(picked));
        });
    }

    /// Adds a folder to the workspace (the Explorer says why when it cannot) and lets Tools,
    /// Source Control, the terminal and the title follow through the `WorkspaceSwitched` event.
    pub(super) fn workspace_add_folder(&mut self, folder: PathBuf) -> bool {
        self.ensure_sidebar_page_mounted(SidebarView::Explorer);
        let exp_id = self.explorer_panel;
        let added = self
            .with_sidebar_ui(|pane_ui| {
                let panel = exp_id.and_then(|id| pane_ui.get_mut::<ExplorerPanel>(id))?;
                let ok = panel.add_folder(&folder);
                Some((ok, panel.take_events()))
            })
            .flatten();
        let Some((ok, events)) = added else {
            return false;
        };
        self.workspace_handle_events(events);
        if ok {
            self.nav_invalidate_index();
            self.layout_dirty = true;
        }
        ok
    }

    /// "Open Workspace...": ask for a `.hex-workspace` file and open it like any other path
    /// (unsaved merge choices are asked about first).
    pub(super) fn workspace_open_workspace_dialog(&mut self) {
        let req = FileDialogRequest::open("Open Workspace", self.workspace_dialog_start());
        self.pick(&req, |app, picked| {
            if app.workspace_open_path(PathBuf::from(picked)) {
                app.reveal_explorer_sidebar();
            }
        });
    }

    /// "Save Workspace" saves to the file the workspace has, "Save Workspace As..." (and a
    /// workspace without a file) asks for one. What is open in tabs is saved with it.
    pub(super) fn workspace_save(&mut self, save_as: bool) {
        let open_files: Vec<PathBuf> = self
            .editor
            .tabs()
            .iter()
            .filter_map(|tab| tab.path().map(Path::to_path_buf))
            .collect();
        let exp_id = self.explorer_panel;
        // Where it is saved already, and what a new file would be called, asked of the Explorer first
        // so the dialog (if any) runs with no UI borrowed.
        let known = self
            .with_sidebar_ui(|pane_ui| {
                let panel = exp_id.and_then(|id| pane_ui.get_mut::<ExplorerPanel>(id))?;
                if panel.workspace().is_empty() {
                    return None;
                }
                panel.workspace_mut().set_open_files(open_files);
                Some((
                    panel.workspace_file().is_some(),
                    format!("{}{WORKSPACE_EXTENSION}", panel.workspace().name()),
                ))
            })
            .flatten();
        let Some((has_file, default_name)) = known else {
            return;
        };
        if !save_as && has_file {
            self.workspace_save_in(None);
            return;
        }
        let req = FileDialogRequest::save(
            "Save Workspace As",
            self.workspace_dialog_start(),
            default_name,
        );
        self.pick(&req, |app, picked| app.workspace_save_in(Some(Path::new(&picked))));
    }

    /// Saves the workspace in `target`, or in the file that it has. One without a folder isn't saved.
    fn workspace_save_in(&mut self, target: Option<&Path>) {
        let exp_id = self.explorer_panel;
        self.with_sidebar_ui(|pane_ui| {
            let panel = exp_id.and_then(|id| pane_ui.get_mut::<ExplorerPanel>(id))?;
            if panel.workspace().is_empty() {
                return None;
            }
            panel.save_workspace(target)
        });
    }

    /// "Close Folder" and "Close Workspace": no folders, the Explorer empty; asks about unsaved merge choices first.
    /// The files of the folders go with them, and those that aren't saved stay.
    pub(super) fn workspace_close(&mut self) -> bool {
        let before = self.workspace_folders();
        let again = |app: &mut Self| {
            app.workspace_close();
        };
        if before.is_empty() || !self.from_the_beginning(again, |app| app.confirm_merge_choices_loss(false)) {
            return false;
        }
        self.start_keep_note();
        let exp_id = self.explorer_panel;
        let closed = self
            .with_sidebar_ui(|pane_ui| {
                let panel = exp_id.and_then(|id| pane_ui.get_mut::<ExplorerPanel>(id))?;
                panel.close_workspace();
                Some(switched_rest(panel.take_events()))
            })
            .flatten();
        let Some(rest) = closed else {
            return false;
        };
        self.workspace_after_switch(None);
        self.workspace_handle_events(rest);
        self.leave_files_of(&before);
        match before.as_slice() {
            [folder] => self.set_status(format!("Closed {}", folder.display()), false),
            folders => self.set_status(format!("Closed {} folders", folders.len()), false),
        }
        true
    }

    /// "Move To...": ask for a folder and move the paths into it.
    fn workspace_move_to_dialog(&mut self, paths: &[PathBuf]) {
        let start = paths
            .first()
            .and_then(|p| p.parent())
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.workspace_dialog_start());
        let req = FileDialogRequest::folder("Move To", start);
        let paths = paths.to_vec();
        self.pick(&req, move |app, picked| app.workspace_move_to(&paths, &PathBuf::from(picked)));
    }

    fn workspace_move_to(&mut self, paths: &[PathBuf], folder: &Path) {
        let exp_id = self.explorer_panel;
        let events = self
            .with_sidebar_ui(|pane_ui| {
                let panel = exp_id.and_then(|id| pane_ui.get_mut::<ExplorerPanel>(id))?;
                panel.move_paths_to(paths, folder);
                Some(panel.take_events())
            })
            .flatten();
        if let Some(events) = events {
            self.workspace_handle_events(events);
        }
    }

    /// "Reveal in File Explorer" (Finder on macOS, the file manager elsewhere): the item selected
    /// in a window of the system's own file manager. Only ever started by that menu item.
    pub(super) fn workspace_reveal_in_system(&mut self, paths: &[PathBuf]) {
        let Some(first) = paths.first() else {
            return;
        };
        match reveal_in_system(first, paths) {
            Ok(()) => {}
            Err(why) => {
                let name = first
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| first.display().to_string());
                self.set_status(format!("{name} couldn't be shown, {why}"), true);
            }
        }
    }

    /// "Open in Terminal": a new terminal tab with a shell started in `folder`.
    fn workspace_open_terminal_in(&mut self, folder: &Path) {
        self.terminal_state.user_shown = true;
        self.queue
            .push(AppAction::ShowBottomTab(BottomTab::Terminal));
        let cwd = folder.to_string_lossy().into_owned();
        let started = self.terminal_with(|term| open_terminal_tab_in(term, &cwd));
        match started {
            Some(Ok(())) => {}
            Some(Err(message)) => self.set_status(message, true),
            None => self.set_status("The terminal is not available yet.", true),
        }
    }

    /// "Find in Folder...": Find in Files with the folder in its include box (`scope` is what
    /// the box says, empty for a whole workspace folder), the query box focused.
    pub(super) fn workspace_find_in_folder(&mut self, _folder: &Path, scope: &str) {
        let srch_id = self.search_panel;
        let scope = scope.to_owned();
        self.with_sidebar_ui(|pane_ui| {
            let Some(panel) = srch_id.and_then(|id| pane_ui.get_mut::<SearchPanel>(id)) else {
                return;
            };
            let state = panel.state_mut();
            state.set_include_glob(scope.clone());
            state.set_scope_expanded(!scope.is_empty());
        });
        // Not `ShowSidebarView`, which closes the search when it is what already shows.
        self.dawn_leave_focus_modes();
        self.nav_show_search(false);
    }

    /// Removes a root folder from the workspace after the unsaved merge choices question
    /// (cancel leaves the workspace as it was). Driven by the Explorer's "Remove Folder from
    /// Workspace" request; Tools, VCS, Terminal and the title follow through the
    /// `WorkspaceSwitched` event it raises.
    pub(super) fn workspace_remove_folder(&mut self, path: &Path) -> bool {
        let folder = path.to_path_buf();
        let again = move |app: &mut Self| {
            app.workspace_remove_folder(&folder);
        };
        if !self.from_the_beginning(again, |app| app.confirm_merge_choices_loss(false)) {
            return false;
        }
        let exp_id = self.explorer_panel;
        let removed = self
            .with_sidebar_ui(|pane_ui| {
                let panel = exp_id.and_then(|id| pane_ui.get_mut::<ExplorerPanel>(id))?;
                panel.remove_folder(path).then(|| panel.take_events())
            })
            .flatten();
        let Some(events) = removed else {
            return false;
        };
        self.workspace_handle_events(events);
        self.vcs_teardown_merge();
        self.nav_invalidate_index();
        self.set_status(
            format!("Removed '{}' from workspace", display_name(path)),
            false,
        );
        true
    }

    /// Expand ancestors and select the currently active editor file in the Explorer tree.
    pub(super) fn workspace_reveal_active_file(&mut self) -> bool {
        let Some(active) = self.editor.active_path().map(Path::to_path_buf) else {
            return false;
        };
        self.workspace_reveal_path(&active)
    }

    /// Lets the tree go to the file in front once after another one came there, however that
    /// happened. A tree that is not on screen waits until it is; the keyboard stays where it is.
    pub(super) fn workspace_tree_follows(&mut self) {
        if !self.workspace_state.tree_behind
            || !self.sidebar_visible
            || self.sidebar_view != SidebarView::Explorer
        {
            return;
        }
        self.workspace_state.tree_behind = false;
        if self.settings.borrow().explorer_auto_reveal {
            self.workspace_reveal_active_file();
        }
    }

    /// Explicitly expand ancestors and select `path` in the Explorer tree.
    pub(super) fn workspace_reveal_path(&mut self, path: &Path) -> bool {
        let exp_id = self.explorer_panel;
        self.with_sidebar_ui(|pane_ui| {
            let panel = exp_id.and_then(|id| pane_ui.get_mut::<ExplorerPanel>(id))?;
            Some(panel.reveal_active_file(path))
        })
        .flatten()
        .unwrap_or(false)
    }

    // -------------------------------------------------------------------------
    // Internal coordination helpers
    // -------------------------------------------------------------------------

    fn workspace_sync_unsaved_guard(&mut self) {
        let mut dirty_paths: Vec<PathBuf> = self
            .editor
            .tabs()
            .iter()
            .filter(|tab| self.documents_is_unsaved(tab))
            .filter_map(|tab| tab.path().map(Path::to_path_buf))
            .collect();
        dirty_paths.sort();
        dirty_paths.dedup();

        if dirty_paths == self.workspace_state.last_dirty_paths {
            return;
        }
        self.workspace_state.last_dirty_paths = dirty_paths.clone();

        let exp_id = self.explorer_panel;
        self.with_sidebar_ui(|pane_ui| {
            if let Some(panel) = exp_id.and_then(|id| pane_ui.get_mut::<ExplorerPanel>(id)) {
                panel.set_unsaved_files(dirty_paths);
            }
        });
    }

    fn workspace_after_switch(&mut self, opened_path: Option<&Path>) {
        // Clear stale per-workspace transient tracking (never closes unsaved editor tabs).
        self.testing_reset();
        self.workspace_state.last_dirty_paths.clear();
        self.workspace_state.tree_behind = true;
        self.workspace_state.pending_retargets.clear();
        self.workspace_state.conflicted_files.clear();
        self.workspace_state.search_refresh_pending = false;
        self.workspace_state.last_git_serial = None;

        let (roots, solution_path) = self.workspace_roots_and_solution();

        self.workspace_sync_panes(&roots, solution_path.clone(), opened_path);
        match roots.first() {
            // Records the folder in the session history; recents are rebuilt from it below.
            Some(root) => self.session_on_workspace_opened(root),
            None => self.session_on_folders_changed(None),
        }
        // The merge editor belongs to the old workspace (its choices stay as a draft, and the
        // switch was confirmed by the caller); the file index must be walked again.
        self.vcs_teardown_merge();
        self.nav_invalidate_index();
        self.refresh_welcome_recents();
        self.workspace_sync_unsaved_guard();

        let display_label = opened_path
            .or_else(|| roots.first().map(PathBuf::as_path))
            .map(|p| p.display().to_string());
        // Tools/session hooks go through `with_editor`, which unmounts the live widget.
        self.mount_active_editor();
        self.tabs_dirty = true;
        self.layout_dirty = true;
        if let Some(label) = display_label {
            self.set_status(format!("Opened {label}"), false);
        }
        self.session_bring_waiting_scenes();
    }

    fn workspace_roots_and_solution(&self) -> (Vec<PathBuf>, Option<PathBuf>) {
        let Some(wb_id) = self.workbench_host else {
            return (Vec::new(), None);
        };
        let Some(wb) = self.ui.get::<crate::dock::DockWorkbenchHost>(wb_id) else {
            return (Vec::new(), None);
        };
        let pane_ui = wb.dock_host.ensure_pane_ui(crate::dock::SIDEBAR_ID);
        self.explorer_panel
            .and_then(|id| pane_ui.get::<ExplorerPanel>(id))
            .map(|panel| {
                let ws = panel.workspace();
                (
                    ws.folders().to_vec(),
                    ws.solution_path().map(Path::to_path_buf),
                )
            })
            .unwrap_or_default()
    }

    fn workspace_sync_panes(
        &mut self,
        roots: &[PathBuf],
        solution_path: Option<PathBuf>,
        title_hint: Option<&Path>,
    ) {
        let primary = roots.first().cloned();
        let extra: Vec<PathBuf> = roots.iter().skip(1).cloned().collect();

        // Update Source Control roots.
        self.vcs_attach(roots.to_vec());

        // Update Tools roots, solution selection and task discovery via the Tools host hook
        // (`tools_on_workspace_opened` rebinds LSP documents; nothing is executed).
        self.tools.set_selected_solution(solution_path.clone());
        self.tools_on_workspace_opened(primary.clone(), extra);
        self.workspace_state.last_solution_path = solution_path;

        // Update Terminal start directory and workspace folders.
        self.terminal_sync_workspace();

        // Update window title bar.
        if let Some(title_bar) = self
            .title_bar
            .and_then(|id| self.ui.get_mut::<TitleBar>(id))
        {
            let label = title_hint
                .or(primary.as_deref())
                .map(|p| {
                    p.file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| p.display().to_string())
                })
                .unwrap_or_default();
            title_bar.title = if label.is_empty() {
                "HexRS".to_owned()
            } else {
                format!("{label} — HexRS")
            };
        }

        // Refresh active search if a query is already present.
        self.workspace_state.search_refresh_pending = true;
    }

    pub(super) fn workspace_handle_events(&mut self, events: Vec<WorkspaceEvent>) {
        let mut editor_changed = false;
        let mut notice: Option<(String, bool)> = None;

        // The servers are asked before they hear that the files are gone.
        let renamed = events.iter().filter_map(|event| match event {
            WorkspaceEvent::PathRenamed { from, to, is_dir } => Some((from.clone(), to.clone(), *is_dir)),
            _ => None,
        });
        self.tools_ask_about_renamed(&renamed.collect::<Vec<_>>());

        for event in events {
            match event {
                WorkspaceEvent::WorkspaceSwitched { roots } => {
                    let (_, solution) = self.workspace_roots_and_solution();
                    self.workspace_sync_panes(&roots, solution, None);
                    self.session_on_folders_changed(roots.first().map(PathBuf::as_path));
                }
                WorkspaceEvent::FileCreated { path, is_dir } => {
                    if !is_dir {
                        let now_ms = self.now_ms();
                        self.tools
                            .on_files_changed(&[(path, FileChange::Created)], now_ms);
                        self.workspace_state.search_refresh_pending = true;
                    }
                }
                WorkspaceEvent::FileChanged {
                    path,
                    is_dir,
                    unsaved,
                } => {
                    if !is_dir {
                        let now_ms = self.now_ms();
                        self.tools
                            .on_files_changed(&[(path.clone(), FileChange::Changed)], now_ms);
                        self.workspace_state.search_refresh_pending = true;
                        let (changed, msg) = self.workspace_handle_disk_change(&path, unsaved);
                        editor_changed |= changed;
                        if msg.is_some() {
                            notice = msg;
                        }
                    }
                }
                WorkspaceEvent::FileRemoved { path, is_dir, in_hex } => {
                    if is_dir {
                        self.tools_on_folder_deleting(&path);
                    } else {
                        let now_ms = self.now_ms();
                        self.tools
                            .on_files_changed(&[(path.clone(), FileChange::Deleted)], now_ms);
                    }
                    self.workspace_dismiss_search_matches(&path, is_dir);
                    self.workspace_state.search_refresh_pending = true;
                    let (changed, msg) = self.workspace_handle_removal(&path, is_dir, in_hex);
                    editor_changed |= changed;
                    if msg.is_some() {
                        notice = msg;
                    }
                }
                WorkspaceEvent::PathRenamed { from, to, is_dir } => {
                    self.workspace_dismiss_search_matches(&from, is_dir);
                    self.workspace_state.search_refresh_pending = true;
                    if !is_dir {
                        let now_ms = self.now_ms();
                        self.tools.on_files_changed(
                            &[
                                (from.clone(), FileChange::Deleted),
                                (to.clone(), FileChange::Created),
                            ],
                            now_ms,
                        );
                    }
                    let (changed, msg) = self.workspace_handle_rename(&from, &to, is_dir);
                    editor_changed |= changed;
                    if msg.is_some() {
                        notice = msg;
                    }
                    self.engine_follow_names(&crate::engine::moved::along(&from, &to));
                }
                WorkspaceEvent::ProjectFilesChanged { paths } => {
                    let now_ms = self.now_ms();
                    let changes: Vec<(PathBuf, FileChange)> = paths
                        .iter()
                        .map(|p| {
                            let kind = if p.exists() {
                                FileChange::Changed
                            } else {
                                FileChange::Deleted
                            };
                            (p.clone(), kind)
                        })
                        .collect();
                    self.tools.on_files_changed(&changes, now_ms);

                    let (_, solution) = self.workspace_roots_and_solution();
                    if solution != self.workspace_state.last_solution_path {
                        self.tools.set_selected_solution(solution.clone());
                        self.workspace_state.last_solution_path = solution;
                    }
                    let active_file = self.editor.active_path().map(Path::to_path_buf);
                    let _ = self.tools.refresh_tasks(active_file.as_deref(), None);
                    self.diagnostics_dirty = true;
                    self.workspace_state.search_refresh_pending = true;
                }
                WorkspaceEvent::WorkspaceFileChanged { path } => {
                    notice = Some((
                        format!(
                            "Workspace file changed externally: {}",
                            path.file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_else(|| path.display().to_string())
                        ),
                        false,
                    ));
                }
            }
        }

        // `with_editor` unmounts the live widget, so always restore it (no-op when unchanged).
        if editor_changed {
            self.sync_editor_visibility();
            self.tabs_dirty = true;
            self.layout_dirty = true;
        }
        self.mount_active_editor();
        if let Some((text, is_error)) = notice {
            self.set_status(text, is_error);
        }
    }

    fn workspace_handle_disk_change(
        &mut self,
        path: &Path,
        unsaved_hint: bool,
    ) -> (bool, Option<(String, bool)>) {
        let Some(index) = self
            .editor
            .tabs()
            .iter()
            .position(|t| !t.is_diff() && t.path().is_some_and(|p| same_path(p, path)))
        else {
            return (false, None);
        };

        let (is_dirty, kind) = self.with_editor(|ed| {
            let kind = ed.check_tab_external_change(index);
            let dirty = ed.tabs().get(index).is_some_and(|t| t.is_dirty());
            (dirty, kind)
        });

        match kind {
            Some(ExternalChangeKind::Modified) => {
                if unsaved_hint || is_dirty {
                    remember_unique_path(&mut self.workspace_state.conflicted_files, path);
                    if let Some(id) = self.editor.tab(index).map(|tab| tab.id()) {
                        self.documents_ask_changed(super::documents::Changed::Tab(id));
                    }
                    (true, None)
                } else {
                    let reloaded = self.with_editor(|ed| ed.accept_external_change(index));
                    match reloaded {
                        Ok(()) => {
                            remove_matching_path(&mut self.workspace_state.conflicted_files, path);
                            (true, None)
                        }
                        Err(err) => (
                            false,
                            Some((
                                format!("Could not reload '{}': {err}", display_name(path)),
                                true,
                            )),
                        ),
                    }
                }
            }
            Some(ExternalChangeKind::Deleted) => {
                remember_unique_path(&mut self.workspace_state.conflicted_files, path);
                (
                    true,
                    Some((
                        format!(
                            "{} was deleted on disk. Save to bring it back.",
                            display_name(path)
                        ),
                        true,
                    )),
                )
            }
            None => {
                remove_matching_path(&mut self.workspace_state.conflicted_files, path);
                (false, None)
            }
        }
    }

    /// A tab goes with the file that was deleted in Hex. When another program did that, the text stays in its tab, which says
    /// that the file is gone. What was typed and not saved stays in any case.
    fn workspace_handle_removal(
        &mut self,
        target: &Path,
        is_dir: bool,
        in_hex: bool,
    ) -> (bool, Option<(String, bool)>) {
        // Whether a tab has unsaved text is read from its editor, which has to be back in it.
        self.unmount_active_editor();
        // By their numbers, because the places change when a comparison closes with its file.
        let matches: Vec<(crate::editor::TabId, PathBuf, bool, bool)> = self
            .editor
            .tabs()
            .iter()
            .filter_map(|tab| {
                let p = tab.path()?;
                let hit = if is_dir {
                    path_is_under(p, target)
                } else {
                    same_path(p, target)
                };
                // A comparison, a picture and a notebook have no text to save again.
                let is_text = !tab.is_diff() && !tab.is_placeholder() && p.extension().is_none_or(|e| !e.eq_ignore_ascii_case("ipynb"));
                hit.then(|| (tab.id(), p.to_path_buf(), tab.is_dirty(), is_text && !in_hex))
            })
            .collect();

        if matches.is_empty() {
            return (false, None);
        }

        let mut changed = false;
        let mut kept_dirty = 0usize;
        for (id, tab_path, is_dirty, stays) in matches {
            if is_dirty || stays {
                // Guard unsaved content: never close a dirty tab when its file disappears.
                self.with_editor(|ed| {
                    if let Some((idx, _)) = ed.tab_by_id(id) {
                        let _ = ed.check_tab_external_change(idx);
                    }
                });
                remember_unique_path(&mut self.workspace_state.conflicted_files, &tab_path);
                kept_dirty += usize::from(is_dirty);
                changed = true;
            } else {
                self.with_editor(|ed| {
                    ed.close_diffs_for_path(&tab_path);
                    if let Some((idx, _)) = ed.tab_by_id(id) {
                        let _ = ed.close_tab_force(idx);
                    }
                });
                self.tools_on_document_closed(&tab_path);
                remove_matching_path(&mut self.workspace_state.conflicted_files, &tab_path);
                changed = true;
            }
        }

        let notice = if kept_dirty > 0 {
            Some((
                match kept_dirty {
                    1 => format!("{} was deleted. One file with unsaved changes stays open.", display_name(target)),
                    _ => format!(
                        "{} was deleted. {kept_dirty} files with unsaved changes stay open.",
                        display_name(target)
                    ),
                },
                true,
            ))
        } else {
            None
        };
        (changed, notice)
    }

    /// Retargets every open tab at `from` (file) or under `from` (folder move) to its new path
    /// with `Editor::retarget_path`, keeping dirty state, caret and undo history. A collision
    /// (destination already open, or the editor refusing) never closes or overwrites a tab:
    /// the old path stays open and the mapping is kept in `pending_retargets`.
    ///
    /// A save that was still on its way writes the file under its old name once more. That text is the newer one, so it
    /// goes to the new name as well.
    pub(super) fn workspace_handle_rename(
        &mut self,
        from: &Path,
        to: &Path,
        is_dir: bool,
    ) -> (bool, Option<(String, bool)>) {
        let written_late: Vec<PathBuf> = (self.editor.tabs().iter())
            .filter(|tab| self.editor.is_writing_tab(tab.id()))
            .filter_map(|tab| tab.path().map(Path::to_path_buf))
            .collect();
        self.editor.finish_saves();
        self.unmount_active_editor();
        self.tools.debug.breakpoints_renamed(from, to);
        let affected: Vec<(PathBuf, PathBuf, bool)> = self
            .editor
            .tabs()
            .iter()
            .filter_map(|tab| {
                let old_path = tab.path()?;
                let new_path = moved_path(old_path, from, to)?;
                Some((old_path.to_path_buf(), new_path, tab.is_dirty()))
            })
            .collect();

        if affected.is_empty() {
            return (false, None);
        }

        let mut moved = 0usize;
        let mut collisions: Vec<String> = Vec::new();
        let mut backup_warnings: Vec<String> = Vec::new();
        let mut kept_dirty = 0usize;

        for (old_path, new_path, is_dirty) in affected {
            if written_late.contains(&old_path) && !same_path(&old_path, &new_path) && new_path.is_file() {
                // When it was written before the file got its new name, there is nothing left to move.
                let _ = std::fs::rename(&old_path, &new_path);
                if is_dir && let Some(folder) = old_path.parent() {
                    // Only goes when it is empty.
                    let _ = std::fs::remove_dir(folder);
                }
            }
            // Another tab (never this one: case-only renames match themselves) already owns
            // the destination.
            let occupied = self.editor.tabs().iter().any(|t| {
                t.path()
                    .is_some_and(|p| same_path(p, &new_path) && !same_path(p, &old_path))
            });
            let retargeted = !occupied
                && self.with_editor(|ed| {
                    let ok = ed.retarget_path(&old_path, &new_path);
                    if ok {
                        ed.close_diffs_for_path(&old_path);
                    }
                    ok
                });

            if retargeted {
                moved += 1;
                self.workspace_state
                    .pending_retargets
                    .retain(|(p, _)| !same_path(p, &old_path));
                if self
                    .workspace_state
                    .conflicted_files
                    .iter()
                    .any(|p| same_path(p, &old_path))
                {
                    remove_matching_path(&mut self.workspace_state.conflicted_files, &old_path);
                    remember_unique_path(&mut self.workspace_state.conflicted_files, &new_path);
                }
                if self
                    .editor
                    .active_path()
                    .is_some_and(|p| same_path(p, &new_path))
                {
                    self.vcs.borrow_mut().set_open_file(Some(new_path.clone()));
                }
                // Tools: LSP closes the old URI and reopens the buffer text at the new one.
                self.tools_on_document_moved(&old_path, &new_path);
                // Session: move the recovery backup; a failed write keeps the old backup.
                if let Some(warning) = self.session_on_document_retargeted(&old_path, &new_path) {
                    backup_warnings.push(warning);
                }
            } else {
                // Non-destructive conflict: tab (and any unsaved edits) stay at the old path.
                self.workspace_state
                    .pending_retargets
                    .retain(|(p, _)| !same_path(p, &old_path));
                self.workspace_state
                    .pending_retargets
                    .push((old_path.clone(), new_path.clone()));
                if is_dirty {
                    kept_dirty += 1;
                }
                collisions.push(display_name(&new_path));
            }
        }

        let notice = if let Some(warning) = backup_warnings.first() {
            Some((
                format!(
                    "Renamed, but {} kept at the old name: {warning}{}",
                    counted(backup_warnings.len(), "recovery backup"),
                    if collisions.is_empty() {
                        String::new()
                    } else {
                        format!(" ({} could not be retargeted)", counted(collisions.len(), "tab"))
                    }
                ),
                true,
            ))
        } else if !collisions.is_empty() {
            Some((
                format!(
                    "Could not retarget {} to {} ({}); open tabs kept at the old path{}",
                    counted(collisions.len(), "tab"),
                    collisions.join(", "),
                    if kept_dirty > 0 {
                        "unsaved edits preserved"
                    } else {
                        "destination already open"
                    },
                    if moved > 0 {
                        format!(". {} moved", counted(moved, "other tab"))
                    } else {
                        String::new()
                    },
                ),
                true,
            ))
        } else if moved > 0 && is_dir {
            Some((
                format!("Moved {} to '{}'", counted(moved, "open tab"), display_name(to)),
                false,
            ))
        } else {
            None
        };
        (moved > 0 || !collisions.is_empty(), notice)
    }

    fn workspace_dismiss_search_matches(&mut self, path: &Path, is_dir: bool) {
        let srch_id = self.search_panel;
        self.with_sidebar_ui(|pane_ui| {
            let Some(panel) = srch_id.and_then(|id| pane_ui.get_mut::<SearchPanel>(id)) else {
                return;
            };
            let state = panel.state_mut();
            if is_dir {
                let to_drop: Vec<PathBuf> = state
                    .groups()
                    .iter()
                    .filter(|g| path_is_under(&g.path, path))
                    .map(|g| g.path.clone())
                    .collect();
                for file in to_drop {
                    state.dismiss_file(&file);
                }
            } else {
                state.dismiss_file(path);
            }
        });
    }

    pub(super) fn workspace_refresh_active_search(&mut self) {
        let roots = self.workspace_folders();
        // The text of a tab is read from its editor, which has to be back in it. A comparison and
        // a picture have the name of a file and not its text.
        self.unmount_active_editor();
        let open_buffers: HashMap<String, OpenText> = self
            .editor
            .tabs()
            .iter()
            .filter(|t| !t.is_diff() && !t.is_placeholder())
            .filter_map(|t| {
                let p = t.path()?;
                let open = OpenText { path: p.to_path_buf(), text: t.document().text() };
                Some((normalize_path_key(p), open))
            })
            .collect();
        self.mount_active_editor();
        let srch_id = self.search_panel;
        self.with_sidebar_ui(|pane_ui| {
            let Some(panel) = srch_id.and_then(|id| pane_ui.get_mut::<SearchPanel>(id)) else {
                return;
            };
            if !panel.state().query().is_empty() && !panel.state().is_scanning() {
                panel.search_now(&roots, &open_buffers);
            }
        });
    }
}

/// Drops the `WorkspaceSwitched` events a fresh open queued (the host applies that switch
/// directly, exactly once) and keeps everything else for normal handling.
fn switched_rest(events: Vec<WorkspaceEvent>) -> Vec<WorkspaceEvent> {
    events
        .into_iter()
        .filter(|e| !matches!(e, WorkspaceEvent::WorkspaceSwitched { .. }))
        .collect()
}

fn display_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

fn remember_unique_path(list: &mut Vec<PathBuf>, path: &Path) {
    if !list.iter().any(|p| same_path(p, path)) {
        list.push(path.to_path_buf());
    }
}

fn remove_matching_path(list: &mut Vec<PathBuf>, path: &Path) {
    list.retain(|p| !same_path(p, path));
}

fn same_path(a: &Path, b: &Path) -> bool {
    if cfg!(windows) {
        a.to_string_lossy()
            .trim_end_matches(['/', '\\'])
            .eq_ignore_ascii_case(b.to_string_lossy().trim_end_matches(['/', '\\']))
    } else {
        a == b
    }
}

fn path_is_under(path: &Path, root: &Path) -> bool {
    strip_path_prefix(path, root).is_some()
}

/// Where `path` is once `from`, which is it or a folder around it, is called `to`. `None` when it stays where it was.
pub(super) fn moved_path(path: &Path, from: &Path, to: &Path) -> Option<PathBuf> {
    let inside = strip_path_prefix(path, from)?;
    Some(if inside.as_os_str().is_empty() { to.to_path_buf() } else { to.join(inside) })
}

fn strip_path_prefix(path: &Path, root: &Path) -> Option<PathBuf> {
    let p_comps: Vec<Component<'_>> = path.components().collect();
    let r_comps: Vec<Component<'_>> = root.components().collect();
    if p_comps.len() < r_comps.len() {
        return None;
    }
    for (a, b) in p_comps.iter().zip(r_comps.iter()) {
        let eq = if cfg!(windows) {
            a.as_os_str()
                .to_string_lossy()
                .eq_ignore_ascii_case(&b.as_os_str().to_string_lossy())
        } else {
            a == b
        };
        if !eq {
            return None;
        }
    }
    let mut rel = PathBuf::new();
    for comp in &p_comps[r_comps.len()..] {
        rel.push(comp.as_os_str());
    }
    Some(rel)
}

/// Starts a tab in `cwd` with the usual shell. A first terminal action discovers the machine's
/// shells (no shell starts until one is asked for, as `terminal_show` does).
#[cfg(not(target_arch = "wasm32"))]
fn open_terminal_tab_in(term: &mut TerminalTabs, cwd: &str) -> Result<(), String> {
    if term.wants_profiles() {
        term.discover_machine_profiles(true);
    }
    let Some(profile) = term.usual_profile().cloned() else {
        return Err("No shell profile is available".to_owned());
    };
    let id = term.open_tab(Some(&profile), Some(cwd), false);
    term.start_shell_in_tab(id, &profile, Some(cwd))
        .map_err(|err| format!("Cannot start {}: {err}", profile.name))
}

#[cfg(target_arch = "wasm32")]
fn open_terminal_tab_in(_term: &mut TerminalTabs, _cwd: &str) -> Result<(), String> {
    Err("A native shell is not available in the browser".to_owned())
}

/// Shows `path` in the system's file manager with it selected (Windows `explorer /select`,
/// macOS `open -R`, otherwise the folder opened with `xdg-open`). Several paths select all of
/// them on macOS; the others show the first.
#[cfg(not(target_arch = "wasm32"))]
#[cfg_attr(target_os = "macos", allow(unused_variables))]
fn reveal_in_system(path: &Path, all: &[PathBuf]) -> Result<(), String> {
    use std::process::Command;

    let _ = all;

    let mut command;
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command = Command::new("explorer.exe");
        let full = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        // The canonical form carries a `\\?\` prefix explorer does not understand.
        let shown = full.display().to_string();
        let shown = shown.strip_prefix(r"\\?\").unwrap_or(&shown).to_owned();
        command.raw_arg(format!("/select,\"{shown}\""));
    }
    #[cfg(target_os = "macos")]
    {
        command = Command::new("open");
        command.arg("-R");
        for item in all {
            command.arg(item);
        }
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        command = Command::new("xdg-open");
        command.arg(if path.is_dir() {
            path.to_path_buf()
        } else {
            path.parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| path.to_path_buf())
        });
    }

    let mut child = command.spawn().map_err(|err| err.to_string())?;
    // The file manager outlives the call; something has to collect it when it ends.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(target_arch = "wasm32")]
fn reveal_in_system(_path: &Path, _all: &[PathBuf]) -> Result<(), String> {
    Err("the system file manager is not available in the browser".to_owned())
}

#[cfg(test)]
mod removal_tests {
    use crate::HexApp;
    use crate::app::args::LaunchOptions;

    /// The file was empty, so what stands in for its editor in the tab looks just like it.
    #[test]
    fn what_was_typed_into_an_empty_file_stays_when_the_file_is_deleted() {
        let dir = std::env::temp_dir().join(format!("hex-removed-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a temporary folder");
        let file = dir.join("notes.txt");
        std::fs::write(&file, "").expect("a file");
        let mut app = HexApp::new(LaunchOptions::default());
        app.build_ui();
        app.open_file_at(file.clone(), None, None);
        app.sync_editor_tabs();
        app.mount_active_editor();
        app.with_mounted_editor(|code| code.document_mut().replace("an hour of work"))
            .expect("the editor is in the window");
        std::fs::remove_file(&file).expect("deleted");
        app.workspace_handle_removal(&file, false, true);
        app.unmount_active_editor();
        let index = app.editor.index_of_path(&file).expect("the tab is still there");
        let text = app.editor.tab(index).expect("the tab").document().text();
        assert_eq!(text, "an hour of work");
        let _ = std::fs::remove_dir_all(dir);
    }
}
