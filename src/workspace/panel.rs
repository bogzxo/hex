//! Native Horizon UI Explorer sidebar widget bound to [`Workspace`].
//!
//! Ported from C# `Hex.Dawn.HexExplorer`, `DawnScene.ExplorerHead`,
//! `DawnScene.ExplorerFiles`, `DawnScene.ExplorerInPlace`, and
//! `DawnScene.ExplorerMarks`.
//!
//! Exposes [`ExplorerPanel`], which implements [`horizon_ui::Widget`], uses
//! [`crate::bridge::AppAction`] / [`crate::bridge::ActionQueue`] for host
//! dispatch, and uses [`crate::theme::icon_char`] for icons consistent with
//! `src/theme.rs`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};

use glam::Vec2;
use horizon::ui::controls::{ButtonFace, ListRow};
use horizon_core::{Color, Rect};
use horizon_graphics::{Font, TextOptions};
use horizon_input::{Event, InputEvent, Key, Modifiers, MouseButton, Phase, PointerKind, ScrollUnit};
use horizon_ui::settings::LineEdit;
use horizon_ui::theme::TextRole;
use horizon_ui::{Cursor, EventCtx, Paint, SidebarHeader, Theme, Widget};

use crate::bridge::{ActionQueue, AppAction};
use crate::theme::{icon_char, icon_names};
use crate::vcs::{GitChange, GitStatus};
use crate::workspace::Workspace;
use crate::workspace::paths::{file_name_str, file_stem_dotnet, full_path, paths_same};
use crate::workspace::tags::FinderTags;
use crate::workspace::tree::{ExplorerViewMode, NodeKind, TreeRow};
use crate::workspace::watch::WorkspaceEvent;

/// How many paths [`ExplorerPanel`] remembers git's word on before it starts over.
const MAX_KNOWN_GIT_CHANGES: usize = 4096;

const DEFAULT_ROW_HEIGHT: f32 = ListRow::HEIGHT;
const HEADER_HEIGHT: f32 = horizon_ui::theme::ThemeMetrics::PANE_HEADER_H;
const FILTER_HEIGHT: f32 = 32.0;
const CONFIRM_BAR_HEIGHT: f32 = 54.0;
const INDENT_WIDTH: f32 = 16.0;
const BASE_PAD_X: f32 = 10.0;
const ICON_SIZE: f32 = 16.0;
const ICON_GAP: f32 = 8.0;
/// Side inset and corner radius of the hover / selection pill of a tree row.
const PILL_INSET: f32 = 6.0;

const BUTTON_SIZE: f32 = 28.0;
/// Room before the header title and between the last header button and the panel edge.
const HEADER_PAD_LEFT: f32 = 14.0;
const HEADER_PAD_RIGHT: f32 = 8.0;
const DOUBLE_CLICK_SECS: f64 = 0.5;
const MENU_WIDTH: f32 = 212.0;
const MENU_ROW_HEIGHT: f32 = ListRow::HEIGHT;
const MENU_SEP_HEIGHT: f32 = 9.0;
const MENU_TAGS_HEIGHT: f32 = 28.0;
const MENU_PAD_Y: f32 = 4.0;

/// A request the Explorer cannot carry out by itself: a workspace-root change, a dialog, or
/// something that belongs to another part of the app. The panel never applies these: the host
/// drains them with [`ExplorerPanel::take_folder_requests`] and acts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExplorerFolderRequest {
    /// "Remove Folder from Workspace" on a root row; apply with [`ExplorerPanel::remove_folder`].
    Remove(PathBuf),
    /// "Add Folder to Workspace...": ask for a folder, then [`ExplorerPanel::add_folder`].
    AddFolderDialog,
    /// "Open Workspace...": ask for a `.hex-workspace` file, then [`ExplorerPanel::open`].
    OpenWorkspaceDialog,
    /// "Save Workspace" (`save_as` false, the file it has, a dialog when it has none) or
    /// "Save Workspace As...": [`ExplorerPanel::save_workspace`] once there is a path.
    SaveWorkspace { save_as: bool },
    /// "Close Workspace": [`ExplorerPanel::close_workspace`] after the unsaved-choices question.
    CloseWorkspace,
    /// "Reveal in File Explorer" (Finder on macOS) for the paths, selected ones with it.
    Reveal(Vec<PathBuf>),
    /// "Open in Terminal": a terminal started in the folder.
    OpenInTerminal(PathBuf),
    /// "Find in Folder...": Find in Files with `scope` in its include box (empty for a whole
    /// workspace folder, `Folder/sub` when the workspace has more than one).
    FindInFolder { folder: PathBuf, scope: String },
    /// "Move To...": ask for a folder, then [`ExplorerPanel::move_paths_to`].
    MoveTo(Vec<PathBuf>),
    /// "Compare with Selected": two files side by side, `first` on the left.
    Compare { first: PathBuf, second: PathBuf },
}

/// Metadata for an open-in-editor gesture emitted by [`ExplorerPanel`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExplorerOpenRequest {
    pub path: PathBuf,
    /// `false` for single-click preview open, `true` for double-click / Enter promote.
    pub permanent: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HeaderAction {
    NewFile,
    NewFolder,
    ToggleView,
    CollapseAll,
    ToggleFilter,
    Refresh,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InlineEditKind {
    NewFile,
    NewFolder,
    Rename,
}

#[derive(Debug, Clone)]
struct InlineEdit {
    kind: InlineEditKind,
    folder: PathBuf,
    target: Option<PathBuf>,
    default_extension: String,
    line: LineEdit,
    problem: Option<String>,
}

impl InlineEdit {
    fn new_file(folder: PathBuf, extension: String) -> Self {
        let line = named(format!("new{extension}"));
        Self {
            kind: InlineEditKind::NewFile,
            folder,
            target: None,
            default_extension: extension,
            line,
            problem: None,
        }
    }

    fn new_folder(folder: PathBuf) -> Self {
        let mut line = LineEdit::new("new folder");
        line.select_all();
        Self {
            kind: InlineEditKind::NewFolder,
            folder,
            target: None,
            default_extension: String::new(),
            line,
            problem: None,
        }
    }

    fn rename(target: PathBuf) -> Self {
        let line = named(file_name_str(&target));
        let folder = target
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        Self {
            kind: InlineEditKind::Rename,
            folder,
            target: Some(target),
            default_extension: String::new(),
            line,
            problem: None,
        }
    }
}

/// A file name to type over: all of it is chosen but its kind, such as `.scene.hor`.
fn named(name: String) -> LineEdit {
    let stem = name.char_indices().skip(1).find(|(_, letter)| *letter == '.');
    let stem = stem.map_or(name.len(), |(at, _)| at);
    let stem = name[..stem].chars().count();
    let mut line = LineEdit::new(name);
    line.move_to(0, false);
    line.move_to(stem, true);
    line
}

#[derive(Debug, Clone)]
enum MenuCommand {
    Open(PathBuf),
    NewFile(PathBuf),
    NewFolder(PathBuf),
    Cut(Vec<PathBuf>),
    Copy(Vec<PathBuf>),
    Paste(PathBuf),
    Duplicate(PathBuf),
    Rename(PathBuf),
    RequestTrash(PathBuf),
    CopyPath(PathBuf),
    CopyRelativePath(PathBuf),
    /// Keeps a file for "Compare with Selected" of another one.
    SelectForCompare(PathBuf),
    ToggleTag(PathBuf, FinderTags),
    ClearTags(PathBuf),
    RemoveRoot(PathBuf),
    Properties(PathBuf),
    Request(ExplorerFolderRequest),
    Refresh,
    CollapseAll,
    OpenFolderDialog,
    Undo,
}

#[derive(Debug, Clone)]
enum MenuEntry {
    Item {
        label: String,
        shortcut: &'static str,
        icon: &'static str,
        enabled: bool,
        command: MenuCommand,
    },
    Separator,
    TagSwatches(PathBuf),
}

impl MenuEntry {
    fn height(&self) -> f32 {
        match self {
            Self::Item { .. } => MENU_ROW_HEIGHT,
            Self::Separator => MENU_SEP_HEIGHT,
            Self::TagSwatches(_) => MENU_TAGS_HEIGHT,
        }
    }
}

fn menu_item(
    label: &str,
    shortcut: &'static str,
    icon: &'static str,
    enabled: bool,
    command: MenuCommand,
) -> MenuEntry {
    MenuEntry::Item {
        label: label.to_string(),
        shortcut,
        icon,
        enabled,
        command,
    }
}

#[derive(Debug, Clone)]
struct ContextMenu {
    position: Vec2,
    entries: Vec<MenuEntry>,
    hovered: Option<usize>,
    hovered_tag: Option<usize>,
}

impl ContextMenu {
    fn content_height(&self) -> f32 {
        self.entries.iter().map(MenuEntry::height).sum::<f32>() + MENU_PAD_Y * 2.0
    }

    fn placed_rect(&self, viewport: Rect) -> Rect {
        let w = MENU_WIDTH.min(viewport.width.max(120.0));
        let h = self.content_height().min(viewport.height.max(60.0));
        let mut x = self.position.x;
        let mut y = self.position.y;
        if x + w > viewport.right() {
            x = (viewport.right() - w).max(viewport.x);
        }
        if y + h > viewport.bottom() {
            y = (viewport.bottom() - h).max(viewport.y);
        }
        Rect::new(x, y, w, h)
    }

    fn hit_entry(&self, rect: Rect, point: Vec2) -> Option<(usize, Option<usize>)> {
        if !rect.contains(point) {
            return None;
        }
        let mut y = rect.y + MENU_PAD_Y;
        for (idx, entry) in self.entries.iter().enumerate() {
            let h = entry.height();
            if point.y >= y && point.y < y + h {
                if let MenuEntry::TagSwatches(_) = entry {
                    let swatch_idx = tag_swatch_hit(Rect::new(rect.x, y, rect.width, h), point);
                    return Some((idx, swatch_idx));
                }
                return Some((idx, None));
            }
            y += h;
        }
        None
    }
}

fn tag_swatch_hit(row: Rect, point: Vec2) -> Option<usize> {
    let start_x = row.x + 28.0;
    let step = 20.0;
    // 7 color swatches + 1 clear button at index 7.
    for idx in 0..8usize {
        let cx = start_x + idx as f32 * step;
        let cy = row.y + row.height * 0.5;
        let dx = point.x - cx;
        let dy = point.y - cy;
        if dx * dx + dy * dy <= 9.0 * 9.0 {
            return Some(idx);
        }
    }
    None
}

/// A drag of rows begun with the left button, the way C# `HexExplorer` lets a file be dropped on
/// a folder: moved there, or copied with Ctrl held.
#[derive(Debug, Clone)]
struct DragState {
    paths: Vec<PathBuf>,
    press: Vec2,
    pos: Vec2,
    active: bool,
    /// The folder the pointer would drop into now, `None` where nothing would move.
    drop: Option<PathBuf>,
    copy: bool,
    /// A folder row the press itself opened or closed, put back once the press turns out to be a drag.
    toggled_key: Option<String>,
}

/// Pixels the pointer moves with the button down before a press becomes a drag.
const DRAG_THRESHOLD: f32 = 5.0;

/// The parts of the Explorer's empty state, from the top down.
const EMPTY_ICON: f32 = 32.0;
const EMPTY_HEADING_H: f32 = 20.0;
const EMPTY_DESCRIPTION_H: f32 = 18.0;
const EMPTY_BUTTON_H: f32 = 26.0;
const EMPTY_BUTTON_GAP: f32 = 6.0;

/// Where the parts of the empty state go: icon, heading, description, then the buttons. Painting
/// and hit testing both read it, so a button is always pressed where it is seen.
struct EmptyStack {
    icon: f32,
    heading: f32,
    description: f32,
    buttons: f32,
}

impl EmptyStack {
    fn new(viewport: Rect, buttons: usize) -> Self {
        let text = EMPTY_ICON + 12.0 + EMPTY_HEADING_H + 4.0 + EMPTY_DESCRIPTION_H;
        let height = match buttons {
            0 => text,
            count => {
                text + 16.0 + count as f32 * (EMPTY_BUTTON_H + EMPTY_BUTTON_GAP) - EMPTY_BUTTON_GAP
            }
        };
        let icon = (viewport.y + 40.0)
            .min(viewport.center().y - height * 0.5)
            .max(viewport.y + 12.0)
            .round();
        let heading = icon + EMPTY_ICON + 12.0;
        let description = heading + EMPTY_HEADING_H + 4.0;
        Self {
            icon,
            heading,
            description,
            buttons: description + EMPTY_DESCRIPTION_H + 16.0,
        }
    }
}

/// Interactive Explorer sidebar widget implementing [`horizon_ui::Widget`].
///
/// Wraps a [`Workspace`] model, handles mouse/wheel/keyboard/context-menu/inline-edit
/// interactions directly, and emits [`AppAction`]s through an internal [`ActionQueue`]
/// for the app host to drain via [`Self::take_actions`].
pub struct ExplorerPanel {
    workspace: Workspace,
    actions: ActionQueue,
    open_requests: Vec<ExplorerOpenRequest>,
    folder_requests: Vec<ExplorerFolderRequest>,
    pending_events: Vec<WorkspaceEvent>,
    scroll_y: f32,
    scroll_ease: horizon_ui::motion::ScrollEase,
    hovered_row: Option<usize>,
    hovered_header: Option<HeaderAction>,
    hovered_clear_filter: bool,
    hovered_empty_btn: Option<usize>,
    hovered_confirm_btn: Option<usize>,
    filter_focused: bool,
    /// The filter box was asked for with its header button (it also shows while it has text or the keyboard).
    filter_open: bool,
    /// What git says about the files, for the tints and dots of the rows.
    git: Option<GitStatus>,
    /// What `git` said of the rows painted since it was set, by path. Working it out normalizes the
    /// path and makes a key of it, which is too much for every row of every paint.
    git_changes: RefCell<HashMap<PathBuf, GitChange>>,
    edit: Option<InlineEdit>,
    menu: Option<ContextMenu>,
    pending_trash: Option<PathBuf>,
    /// The file another one can be compared with.
    compares: Option<PathBuf>,
    drag: Option<DragState>,
    /// The folder that files from another program would be copied into, while they are held over it.
    held_files: Option<PathBuf>,
    last_click: Option<(String, f64)>,
    last_bounds: Rect,
    /// A row that comes into view with the next frame.
    show_row: Option<usize>,
    row_height: f32,
    status_notice: Option<(String, bool)>,
}

impl Default for ExplorerPanel {
    /// Cheap, side-effect-free empty Explorer panel.
    fn default() -> Self {
        Self::empty()
    }
}

impl ExplorerPanel {
    /// Construct an empty Explorer panel with no disk access.
    pub fn empty() -> Self {
        Self::new(Workspace::empty())
    }

    /// Construct an Explorer panel bound to an existing [`Workspace`].
    pub fn new(workspace: Workspace) -> Self {
        Self {
            workspace,
            actions: ActionQueue::new(),
            open_requests: Vec::new(),
            folder_requests: Vec::new(),
            pending_events: Vec::new(),
            scroll_y: 0.0,
            scroll_ease: horizon_ui::motion::ScrollEase::new(),
            hovered_row: None,
            hovered_header: None,
            hovered_clear_filter: false,
            hovered_empty_btn: None,
            hovered_confirm_btn: None,
            filter_focused: false,
            filter_open: false,
            git: None,
            git_changes: RefCell::default(),
            edit: None,
            menu: None,
            pending_trash: None,
            compares: None,
            drag: None,
            held_files: None,
            last_click: None,
            last_bounds: Rect::ZERO,
            show_row: None,
            row_height: DEFAULT_ROW_HEIGHT,
            status_notice: None,
        }
    }

    pub fn workspace(&self) -> &Workspace {
        &self.workspace
    }

    pub fn workspace_mut(&mut self) -> &mut Workspace {
        &mut self.workspace
    }

    /// Replace the bound workspace and reset all stale edit/menu/scroll/trash UI state.
    pub fn set_workspace(&mut self, mut workspace: Workspace) {
        // The user's `files.exclude` outlives a workspace switch.
        if let Some(globs) = self.workspace.files_exclude() {
            workspace.set_files_exclude(globs);
        }
        let roots = workspace.folders().to_vec();
        self.workspace = workspace;
        self.reset_ui_state();
        self.pending_events
            .push(WorkspaceEvent::WorkspaceSwitched { roots });
    }

    /// Open a folder, `.hex-workspace`, `.sln`, `.slnx`, or `*.*proj` in this panel,
    /// resetting any stale UI edit/menu/selection state.
    pub fn open(&mut self, path: &Path) -> io::Result<()> {
        let ws = Workspace::open(path)?;
        self.set_workspace(ws);
        Ok(())
    }

    /// Open `path` only if it is not already the active workspace file or sole root folder.
    /// Avoids double-opening and preserves expanded/selection state when already loaded.
    pub fn open_if_changed(&mut self, path: &Path) -> io::Result<bool> {
        if self.is_current(path) {
            return Ok(false);
        }
        self.open(&full_path(path))?;
        Ok(true)
    }

    /// Whether `path` is already the active workspace file, solution or sole root folder, so
    /// opening it would change nothing.
    pub fn is_current(&self, path: &Path) -> bool {
        let full = full_path(path);
        let same_ws_file = self
            .workspace
            .file_path()
            .is_some_and(|existing| paths_same(existing, &full));
        let same_sole_root = self.workspace.file_path().is_none()
            && self.workspace.solution_path().is_none()
            && self.workspace.folders().len() == 1
            && paths_same(&self.workspace.folders()[0], &full);
        let same_solution = self
            .workspace
            .solution_path()
            .is_some_and(|existing| paths_same(existing, &full));
        same_ws_file || same_sole_root || same_solution
    }

    /// Removes a root folder from the workspace and rebuilds the tree, keeping expansion and
    /// selection of the rest. The resulting `WorkspaceSwitched` event is returned by
    /// `take_events`. Returns `false` when `path` is not a root.
    pub fn remove_folder(&mut self, path: &Path) -> bool {
        let removed = self.workspace.remove_folder(path);
        if removed {
            self.refresh();
        }
        removed
    }

    fn reset_ui_state(&mut self) {
        self.actions = ActionQueue::new();
        self.open_requests.clear();
        self.folder_requests.clear();
        self.pending_events.clear();
        self.scroll_y = 0.0;
        self.hovered_row = None;
        self.hovered_header = None;
        self.hovered_clear_filter = false;
        self.hovered_empty_btn = None;
        self.hovered_confirm_btn = None;
        self.filter_focused = false;
        self.edit = None;
        self.menu = None;
        self.pending_trash = None;
        self.drag = None;
        self.last_click = None;
        self.status_notice = None;
    }

    /// Applies the `files.exclude` globs (C# `HexSettings.FilesExclude`) to the tree and the
    /// change watcher, keeping expansion, selection and scroll. This is the one hook for the host
    /// to call when that preference changes (and once at startup). Returns `false` when the
    /// globs were already applied.
    pub fn set_files_exclude<I, S>(&mut self, patterns: I) -> bool
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let changed = self.workspace.set_files_exclude(patterns);
        if changed {
            self.clamp_scroll(self.tree_viewport(self.last_bounds).height);
        }
        changed
    }

    /// Refresh project/solution metadata and visible tree rows, preserving expansion and selection.
    pub fn refresh(&mut self) {
        self.workspace.refresh();
        self.pending_events.extend(self.workspace.take_events());
        self.clamp_scroll(self.tree_viewport(self.last_bounds).height);
    }

    /// Mark open files that currently have unsaved editor buffers so external change
    /// notifications carry `unsaved: true` and do not prompt silent clobbering.
    pub fn set_unsaved_files(&mut self, paths: impl IntoIterator<Item = PathBuf>) {
        self.workspace.set_unsaved_files(paths);
    }

    /// Immediately poll expanded directories and project/solution manifests
    /// (e.g. when the window regains focus).
    pub fn check_changes_now(&mut self) -> Vec<WorkspaceEvent> {
        let mut events = self.workspace.check_changes_now();
        if !events.is_empty() {
            self.clamp_scroll(self.tree_viewport(self.last_bounds).height);
        }
        if !self.pending_events.is_empty() {
            let mut combined = std::mem::take(&mut self.pending_events);
            combined.append(&mut events);
            return combined;
        }
        events
    }

    /// Drain incremental workspace events (changes, renames, removals, project manifests).
    pub fn take_events(&mut self) -> Vec<WorkspaceEvent> {
        let mut out = std::mem::take(&mut self.pending_events);
        out.extend(self.workspace.take_events());
        out
    }

    /// Alias for [`Self::reveal_path`] that expands ancestors for the active editor file.
    pub fn reveal_active_file(&mut self, path: &Path) -> bool {
        self.reveal_path(path)
    }

    /// Switch between Folders view and Solution view.
    pub fn set_view_mode(&mut self, mode: ExplorerViewMode) {
        self.workspace.set_view_mode(mode);
        self.scroll_y = 0.0;
    }

    /// How far the tree is scrolled, in pixels.
    #[cfg(test)]
    pub(crate) fn scroll_y(&self) -> f32 {
        self.scroll_y
    }

    /// Expand ancestors for `path`, select it, and scroll it into view.
    pub fn reveal_path(&mut self, path: &Path) -> bool {
        if let Some(row_idx) = self.workspace.reveal_path(path) {
            // How much of the tree is to be seen is certain only in the next frame.
            self.show_row = Some(row_idx);
            true
        } else {
            false
        }
    }

    /// What git says about the files now (`None` outside a repository): rows are tinted by it.
    pub fn set_git_status(&mut self, status: Option<GitStatus>) {
        self.git = status;
        self.git_changes.get_mut().clear();
    }

    /// What git says about the file or folder at `path`.
    fn git_change(&self, path: &Path, is_folder: bool) -> GitChange {
        let Some(git) = &self.git else {
            return GitChange::None;
        };
        let mut known = self.git_changes.borrow_mut();
        if let Some(change) = known.get(path) {
            return *change;
        }
        let change = if is_folder {
            git.folder_change(path)
        } else {
            git.state_of(path).change
        };
        if known.len() >= MAX_KNOWN_GIT_CHANGES {
            known.clear();
        }
        known.insert(path.to_path_buf(), change);
        change
    }

    /// Focus the explorer filter box.
    /// Path of the currently selected Explorer row, if any.
    #[must_use]
    pub fn selected_file_path(&self) -> Option<PathBuf> {
        self.workspace
            .visible_rows()
            .iter()
            .find(|r| r.is_selected)
            .and_then(|r| r.path.clone())
    }

    /// Moves the Explorer selection by `delta` rows and returns the newly selected path.
    pub fn step_selection(&mut self, delta: isize) -> Option<PathBuf> {
        let rows = self.workspace.visible_rows();
        if rows.is_empty() {
            return None;
        }
        let current = rows.iter().position(|r| r.is_selected).unwrap_or(0) as isize;
        let next = (current + delta).clamp(0, rows.len() as isize - 1) as usize;
        let key = rows[next].key.clone();
        let path = rows[next].path.clone();
        self.workspace.select(&key);
        self.ensure_row_visible(next);
        path
    }

    pub fn focus_filter(&mut self) {
        self.filter_focused = true;
        self.menu = None;
    }

    /// Start inline creation of a new file in the active target folder.
    pub fn begin_new_file(&mut self) {
        if let Some(folder) = self.target_folder() {
            let ext = self.workspace.guess_extension(&folder);
            self.workspace.expand(&folder);
            let mut edit = InlineEdit::new_file(folder, ext);
            edit.problem = self.workspace.validate_name(
                &edit.folder,
                edit.line.text(),
                None,
                &edit.default_extension,
            );
            self.edit = Some(edit);
            self.filter_focused = false;
            self.menu = None;
        } else {
            self.actions.push(AppAction::OpenFolderDialog);
        }
    }

    /// Start inline creation of a new folder in the active target folder.
    pub fn begin_new_folder(&mut self) {
        if let Some(folder) = self.target_folder() {
            self.workspace.expand(&folder);
            let mut edit = InlineEdit::new_folder(folder);
            edit.problem = self
                .workspace
                .validate_name(&edit.folder, edit.line.text(), None, "");
            self.edit = Some(edit);
            self.filter_focused = false;
            self.menu = None;
        } else {
            self.actions.push(AppAction::OpenFolderDialog);
        }
    }

    /// Start inline rename on `path` (refuses workspace roots).
    pub fn begin_rename(&mut self, path: &Path) {
        let full = full_path(path);
        if self
            .workspace
            .folders()
            .iter()
            .any(|r| paths_same(r, &full))
        {
            return;
        }
        let edit = InlineEdit::rename(full);
        self.edit = Some(edit);
        self.filter_focused = false;
        self.menu = None;
    }

    /// Drain queued [`AppAction`]s emitted by user gestures.
    pub fn take_actions(&mut self) -> Vec<AppAction> {
        self.actions.drain().collect()
    }

    /// Drain open-in-editor requests including preview vs permanent intent.
    pub fn take_folder_requests(&mut self) -> Vec<ExplorerFolderRequest> {
        std::mem::take(&mut self.folder_requests)
    }

    pub fn take_open_requests(&mut self) -> Vec<ExplorerOpenRequest> {
        std::mem::take(&mut self.open_requests)
    }

    /// Last inline status notice `(message, is_error)`, if any.
    pub fn status_notice(&self) -> Option<&(String, bool)> {
        self.status_notice.as_ref()
    }

    // -------------------------------------------------------------------------
    // Layout geometry
    // -------------------------------------------------------------------------

    fn header_rect(&self, bounds: Rect) -> Rect {
        Rect::new(
            bounds.x,
            bounds.y,
            bounds.width,
            HEADER_HEIGHT.min(bounds.height),
        )
    }

    /// The filter box's height: none while it is neither asked for, focused nor holding text.
    fn filter_height(&self) -> f32 {
        if self.filter_open || self.filter_focused || !self.workspace.filter().is_empty() {
            FILTER_HEIGHT
        } else {
            0.0
        }
    }

    fn filter_rect(&self, bounds: Rect) -> Rect {
        let y = bounds.y + HEADER_HEIGHT;
        let h = self.filter_height().min((bounds.bottom() - y).max(0.0));
        Rect::new(bounds.x, y, bounds.width, h)
    }

    fn confirm_rect(&self, bounds: Rect) -> Option<Rect> {
        self.pending_trash.as_ref()?;
        let h = CONFIRM_BAR_HEIGHT.min(bounds.height);
        Some(Rect::new(bounds.x, bounds.bottom() - h, bounds.width, h))
    }

    fn tree_viewport(&self, bounds: Rect) -> Rect {
        let top = bounds.y + HEADER_HEIGHT + self.filter_height();
        let bottom = match self.confirm_rect(bounds) {
            Some(c) => c.y,
            None => bounds.bottom(),
        };
        Rect::new(bounds.x, top, bounds.width, (bottom - top).max(0.0))
    }

    fn header_buttons(&self, bounds: Rect) -> Vec<(HeaderAction, Rect, &'static str)> {
        let header = self.header_rect(bounds);
        // Collapse excess header actions cleanly below 220 px width so "Explorer" never clips.
        if header.width < 220.0 {
            return Vec::new();
        }
        let mut actions = Vec::new();
        if !self.workspace.is_empty() {
            actions.push((HeaderAction::NewFile, "new-file"));
            actions.push((HeaderAction::NewFolder, "new-folder"));
            if self.workspace.solution_tree().is_some() {
                let icon = match self.workspace.view_mode() {
                    ExplorerViewMode::Solution => "files",
                    ExplorerViewMode::Folders => "project",
                };
                actions.push((HeaderAction::ToggleView, icon));
            }
            actions.push((HeaderAction::CollapseAll, "collapse-all"));
        }
        actions.push((HeaderAction::ToggleFilter, "filter"));
        actions.push((HeaderAction::Refresh, icon_names::REFRESH));

        let mut out = Vec::with_capacity(actions.len());
        let mut x = header.right() - HEADER_PAD_RIGHT;
        let y = header.y + (header.height - BUTTON_SIZE) * 0.5;
        for (act, icon) in actions.into_iter().rev() {
            x -= BUTTON_SIZE;
            out.push((act, Rect::new(x, y, BUTTON_SIZE, BUTTON_SIZE), icon));
            x -= 2.0;
        }
        out.reverse();
        out
    }

    fn clear_filter_rect(&self, bounds: Rect) -> Option<Rect> {
        if self.workspace.filter().is_empty() {
            return None;
        }
        let fr = self.filter_rect(bounds);
        Some(Rect::new(
            fr.right() - 36.0,
            fr.y + 6.0,
            20.0,
            fr.height - 12.0,
        ))
    }

    fn empty_state_buttons(&self, bounds: Rect) -> Vec<(Rect, &'static str)> {
        let vp = self.tree_viewport(bounds);
        let bw = 124.0_f32.min((vp.width - 24.0).max(80.0));
        let bx = (vp.x + (vp.width - bw) * 0.5).round();
        let labels: &[&'static str] = if self.workspace.is_empty() {
            &["Open Folder"]
        } else {
            &["New File", "New Folder"]
        };
        let first = EmptyStack::new(vp, labels.len()).buttons;
        labels
            .iter()
            .enumerate()
            .map(|(row, &label)| {
                let y = first + row as f32 * (EMPTY_BUTTON_H + EMPTY_BUTTON_GAP);
                (Rect::new(bx, y, bw, EMPTY_BUTTON_H), label)
            })
            .collect()
    }

    fn confirm_buttons(&self, bar: Rect) -> (Rect, Rect) {
        let bw = 92.0_f32.min((bar.width - 24.0) * 0.5);
        let bh = 22.0;
        let y = bar.bottom() - bh - 6.0;
        let trash_rect = Rect::new(bar.x + 8.0, y, bw, bh);
        let cancel_rect = Rect::new(trash_rect.right() + 6.0, y, bw.min(72.0), bh);
        (trash_rect, cancel_rect)
    }

    fn content_height(&self) -> f32 {
        let extra = usize::from(
            self.edit
                .as_ref()
                .is_some_and(|e| e.kind != InlineEditKind::Rename),
        );
        (self.workspace.visible_rows().len() + extra) as f32 * self.row_height
    }

    fn clamp_scroll(&mut self, view_height: f32) {
        let max_scroll = (self.content_height() - view_height).max(0.0);
        self.scroll_y = self.scroll_y.clamp(0.0, max_scroll);
    }

    fn ensure_row_visible(&mut self, row_idx: usize) {
        let vp_h = self.tree_viewport(self.last_bounds).height;
        if vp_h <= 0.0 {
            return;
        }
        let top = row_idx as f32 * self.row_height;
        let bottom = top + self.row_height;
        if top < self.scroll_y {
            self.scroll_y = top;
        } else if bottom > self.scroll_y + vp_h {
            self.scroll_y = bottom - vp_h;
        }
        self.clamp_scroll(vp_h);
    }

    fn row_at_point(&self, bounds: Rect, point: Vec2) -> Option<usize> {
        let vp = self.tree_viewport(bounds);
        if !vp.contains(point) {
            return None;
        }
        let y = point.y - vp.y + self.scroll_y;
        if y < 0.0 {
            return None;
        }
        let idx = (y / self.row_height) as usize;
        (idx < self.workspace.visible_rows().len()).then_some(idx)
    }

    fn target_folder(&self) -> Option<PathBuf> {
        if let Some(selected) = self.workspace.primary_selection() {
            if selected.is_dir() {
                return Some(selected.to_path_buf());
            }
            if let Some(parent) = selected.parent() {
                return Some(parent.to_path_buf());
            }
        }
        self.workspace.root().map(Path::to_path_buf)
    }

    // -------------------------------------------------------------------------
    // Action execution & notices
    // -------------------------------------------------------------------------

    fn push_notice(&mut self, text: impl Into<String>, is_error: bool) {
        let msg = text.into();
        self.status_notice = Some((msg.clone(), is_error));
        self.actions.push(AppAction::StatusMessage {
            text: msg,
            is_error,
        });
    }

    fn run_header_action(&mut self, action: HeaderAction) {
        match action {
            HeaderAction::NewFile => self.begin_new_file(),
            HeaderAction::NewFolder => self.begin_new_folder(),
            HeaderAction::ToggleView => {
                let next = match self.workspace.view_mode() {
                    ExplorerViewMode::Folders => ExplorerViewMode::Solution,
                    ExplorerViewMode::Solution => ExplorerViewMode::Folders,
                };
                self.set_view_mode(next);
            }
            HeaderAction::CollapseAll => {
                self.workspace.collapse_all();
                self.scroll_y = 0.0;
            }
            HeaderAction::ToggleFilter => {
                self.filter_open = !self.filter_open;
                self.filter_focused = self.filter_open;
                if !self.filter_open && !self.workspace.filter().is_empty() {
                    self.workspace.set_filter("");
                }
                self.menu = None;
            }
            HeaderAction::Refresh => {
                self.refresh();
                self.actions.push(AppAction::RefreshWorkspace);
            }
        }
    }

    /// A press on a row that could become a drag: what is selected with it, never a workspace
    /// folder and never when Shift or Ctrl is extending the selection.
    fn begin_drag(
        &mut self,
        row_idx: usize,
        event: &Event,
        pos: Vec2,
        toggled_key: Option<String>,
    ) {
        self.drag = None;
        if event.modifiers.shift || event.modifiers.primary() {
            return;
        }
        let Some(row) = self.workspace.visible_rows().get(row_idx) else {
            return;
        };
        if row.is_root || row.path.is_none() {
            return;
        }
        let paths: Vec<PathBuf> = self
            .workspace
            .selected_paths()
            .into_iter()
            .filter(|p| {
                !self
                    .workspace
                    .folders()
                    .iter()
                    .any(|root| paths_same(root, p))
            })
            .collect();
        if paths.is_empty() {
            return;
        }
        self.drag = Some(DragState {
            paths,
            press: pos,
            pos,
            active: false,
            drop: None,
            copy: false,
            toggled_key,
        });
    }

    /// The pointer moved with the left button down on a row: past the threshold it is a drag,
    /// and the folder under it (or its first workspace folder) is where it would land.
    fn update_drag(&mut self, bounds: Rect, event: &Event, pos: Vec2) {
        let Some(mut drag) = self.drag.take() else {
            return;
        };
        drag.pos = pos;
        if !drag.active && (pos - drag.press).length() >= DRAG_THRESHOLD {
            drag.active = true;
            // The press opened or closed a folder; a drag is not that.
            if let Some(key) = drag.toggled_key.take() {
                self.workspace.toggle_row(&key);
            }
        }
        if drag.active {
            drag.copy = event.modifiers.primary();
            self.scroll_at_edge(bounds, pos);
            drag.drop = self.folder_under(bounds, pos, &drag.paths);
            self.hovered_row = None;
        }
        self.drag = Some(drag);
    }

    /// Rows scroll past when something is held at the edge of the tree.
    fn scroll_at_edge(&mut self, bounds: Rect, pos: Vec2) {
        let vp = self.tree_viewport(bounds);
        if pos.y < vp.y + 14.0 {
            self.scroll_y -= self.row_height * 0.5;
        } else if pos.y > vp.bottom() - 14.0 {
            self.scroll_y += self.row_height * 0.5;
        }
        self.clamp_scroll(vp.height);
    }

    /// The folder that `paths` would go into at `pos`, `None` beside the rows and where nothing would move.
    fn folder_under(&self, bounds: Rect, pos: Vec2, paths: &[PathBuf]) -> Option<PathBuf> {
        if !self.tree_viewport(bounds).contains(pos) {
            return None;
        }
        let row = self.row_at_point(bounds, pos).and_then(|idx| self.workspace.visible_rows().get(idx));
        self.workspace.drop_target(paths, row.and_then(|row| row.path.as_deref()))
    }

    /// The folder that files from another program would be copied into at `pos`. With `scrolls` they are still held and
    /// the rows go past at the edge of the tree.
    pub fn folder_at(&mut self, bounds: Rect, pos: Vec2, files: &[PathBuf], scrolls: bool) -> Option<PathBuf> {
        if scrolls && self.tree_viewport(bounds).contains(pos) {
            self.scroll_at_edge(bounds, pos);
        }
        self.folder_under(bounds, pos, files)
    }

    /// Marks the folder that files held over the window would be copied into.
    pub fn set_held_files(&mut self, folder: Option<PathBuf>) {
        self.held_files = folder;
    }

    #[cfg(test)]
    pub(crate) fn held_files(&self) -> Option<&Path> {
        self.held_files.as_deref()
    }

    /// Where the row of `path` is in the window.
    #[cfg(test)]
    pub(crate) fn place_of(&self, bounds: Rect, path: &Path) -> Option<Vec2> {
        let is_it = |row: &TreeRow| row.path.as_deref().is_some_and(|at| paths_same(at, path));
        let row = self.workspace.visible_rows().iter().position(is_it)?;
        let vp = self.tree_viewport(bounds);
        Some(Vec2::new(vp.x + 40.0, vp.y + (row as f32 + 0.5) * self.row_height - self.scroll_y))
    }

    /// Files from another program were copied into `folder`.
    pub fn files_arrived(&mut self, results: &[crate::workspace::TransferResult], folder: &Path) {
        self.workspace.note_transfer(results, folder, false, false);
        self.say_transfer(results, folder, true);
    }

    /// The button came up: drop where the drag would land, or nothing when it was only a click
    /// or was cancelled.
    fn finish_drag(&mut self, dropped: bool) {
        let Some(drag) = self.drag.take() else {
            return;
        };
        if !dropped || !drag.active {
            return;
        }
        if let Some(folder) = drag.drop {
            self.drop_paths(&drag.paths, &folder, drag.copy);
        }
    }

    fn commit_inline_edit(&mut self) {
        let Some(edit) = self.edit.take() else {
            return;
        };
        let typed = edit.line.text().trim().to_string();
        if typed.is_empty() {
            return;
        }
        let outcome = match edit.kind {
            InlineEditKind::NewFile => self
                .workspace
                .create_named_file(&edit.folder, &typed, &edit.default_extension)
                .map(|path| {
                    self.open_requests.push(ExplorerOpenRequest {
                        path: path.clone(),
                        permanent: true,
                    });
                    self.actions.push(AppAction::OpenFile(path.clone()));
                    format!("Created '{}'", file_name_str(&path))
                }),
            InlineEditKind::NewFolder => self
                .workspace
                .create_named_dir(&edit.folder, &typed)
                .map(|path| format!("Created folder '{}'", file_name_str(&path))),
            InlineEditKind::Rename => {
                let Some(target) = edit.target else {
                    return;
                };
                let old = file_name_str(&target);
                self.workspace
                    .rename_to(&target, &typed)
                    .map(|to| format!("Renamed '{old}' to '{}'", file_name_str(&to)))
            }
        };

        match outcome {
            Ok(msg) => self.push_notice(msg, false),
            Err(err) => self.push_notice(err.to_string(), true),
        }
    }

    fn update_edit_problem(&mut self) {
        let Some(edit) = self.edit.as_mut() else {
            return;
        };
        let current = edit.target.as_deref();
        edit.problem = self.workspace.validate_name(
            &edit.folder,
            edit.line.text(),
            current,
            &edit.default_extension,
        );
    }

    fn confirm_trash(&mut self) {
        let Some(path) = self.pending_trash.take() else {
            return;
        };
        let name = file_name_str(&path);
        match self.workspace.delete_to_trash(&path) {
            Ok(record) if record.in_system_trash() => {
                self.push_notice(format!("{name} is in the Recycle Bin"), false);
            }
            Ok(_) => self.push_notice(format!("{name} is in the trash"), false),
            Err(err) => self.push_notice(format!("couldn't delete {name}, {err}"), true),
        }
    }

    /// What the Properties item says about a row: its size and, for a text file, its lines,
    /// encoding and line endings; for an image its dimensions (C# `HexFileFacts`).
    fn show_properties(&mut self, path: &Path) {
        let name = file_name_str(path);
        match self.workspace.file_facts(path) {
            Ok(facts) => {
                let mut parts = vec![if facts.is_directory {
                    "folder".to_string()
                } else {
                    facts.size_exact_label.clone()
                }];
                if let Some(text) = &facts.text {
                    parts.push(format!("{} lines", text.lines));
                    parts.push(text.encoding.clone());
                    parts.push(text.line_endings.clone());
                    parts.push(text.indentation.clone());
                }
                if let Some(image) = &facts.image {
                    parts.push(format!(
                        "{} x {} {}",
                        image.width, image.height, image.format
                    ));
                }
                parts.retain(|part| !part.is_empty());
                self.push_notice(format!("{name}: {}", parts.join(", ")), false);
            }
            Err(err) => self.push_notice(format!("{name}: {err}"), true),
        }
    }

    // -------------------------------------------------------------------------
    // Workspace file operations the host calls once it has a path
    // -------------------------------------------------------------------------

    /// Add a folder to the workspace, its files in the Explorer from now on. Says why when it
    /// cannot (no such folder, already in). Returns `true` when added; the resulting
    /// `WorkspaceSwitched` event comes out of [`Self::take_events`].
    pub fn add_folder(&mut self, folder: &Path) -> bool {
        if !folder.is_dir() {
            self.push_notice(format!("there is no folder {}", folder.display()), true);
            return false;
        }
        if !self.workspace.add_folder(folder) {
            self.push_notice(
                format!("{} is in the workspace already", folder.display()),
                false,
            );
            return false;
        }
        self.refresh();
        let count = self.workspace.folders().len();
        self.push_notice(
            format!(
                "added {}, the workspace has {count} folder{}",
                file_name_str(&full_path(folder)),
                if count == 1 { "" } else { "s" }
            ),
            false,
        );
        true
    }

    /// Save the workspace to `path` (`.hex-workspace` added when missing), or to the file it was
    /// opened from when `path` is `None`. Returns the file written, `None` when there is no file
    /// to save to (ask for one) or the write failed (said).
    pub fn save_workspace(&mut self, path: Option<&Path>) -> Option<PathBuf> {
        let target = match path {
            Some(path) => path.to_path_buf(),
            None => self.workspace.file_path()?.to_path_buf(),
        };
        match self.workspace.save_as(&target) {
            Ok(saved) => {
                self.push_notice(format!("saved the workspace as {}", saved.display()), false);
                Some(saved)
            }
            Err(err) => {
                self.push_notice(format!("couldn't save the workspace, {err}"), true);
                None
            }
        }
    }

    /// The workspace file it was opened from or saved to, if it has one.
    pub fn workspace_file(&self) -> Option<&Path> {
        self.workspace.file_path()
    }

    /// Close the workspace: no folders, the Explorer empty (its file stays where it is). The
    /// `WorkspaceSwitched` event with no roots comes out of [`Self::take_events`].
    pub fn close_workspace(&mut self) {
        self.set_workspace(Workspace::empty());
        self.push_notice("the workspace is closed, no folders".to_string(), false);
    }

    /// Move files and folders into `folder` (the "Move To..." answer): what is in the folder
    /// already stays where it is, a name taken gets " copy" on the end.
    pub fn move_paths_to(&mut self, paths: &[PathBuf], folder: &Path) {
        let results = self.workspace.drop_into(paths, folder, false);
        self.say_transfer(&results, folder, false);
    }

    /// Files and folders dragged inside the Explorer onto `folder`, moved there or copied when `copy`.
    pub fn drop_paths(&mut self, paths: &[PathBuf], folder: &Path, copy: bool) {
        let results = self.workspace.drop_into(paths, folder, copy);
        self.say_transfer(&results, folder, copy);
    }

    fn say_transfer(
        &mut self,
        results: &[crate::workspace::TransferResult],
        folder: &Path,
        copy: bool,
    ) {
        let made: Vec<&PathBuf> = results.iter().filter_map(|r| r.to.as_ref()).collect();
        if let Some(why) = results.iter().find_map(|r| {
            r.error
                .as_deref()
                .map(|e| format!("couldn't copy {}, {e}", file_name_str(&r.from)))
        }) {
            self.push_notice(why, true);
        }
        if made.is_empty() {
            return;
        }
        let name = if made.len() > 1 {
            format!("{} items", made.len())
        } else {
            file_name_str(made[0])
        };
        let into = file_name_str(&full_path(folder));
        let said = if copy {
            format!("copied {name} into {into}")
        } else {
            format!("moved {name} into {into}")
        };
        self.push_notice(said, false);
    }

    /// What compares the file of a row, or the two files that are selected.
    fn compare_entries(&self, row: &TreeRow, path: &Path, selected: &[PathBuf]) -> Vec<MenuEntry> {
        let compare = |label: &str, first: &Path, second: &Path| {
            let request = ExplorerFolderRequest::Compare { first: first.to_owned(), second: second.to_owned() };
            menu_item(label, "", "diff", true, MenuCommand::Request(request))
        };
        if !row.kind.is_file() {
            return Vec::new();
        }
        if let [first, second] = selected {
            let files = first.is_file() && second.is_file();
            return if files { vec![compare("Compare Selected", first, second)] } else { Vec::new() };
        }
        if selected.len() > 2 {
            return Vec::new();
        }
        let mut entries = vec![menu_item(
            "Select for Compare",
            "",
            "",
            true,
            MenuCommand::SelectForCompare(path.to_owned()),
        )];
        if let Some(first) = self.compares.as_deref().filter(|first| *first != path && first.is_file()) {
            entries.push(compare("Compare with Selected", first, path));
        }
        entries
    }

    fn open_row_menu(&mut self, row_idx: usize, pos: Vec2) {
        let Some(row) = self.workspace.visible_rows().get(row_idx).cloned() else {
            return;
        };
        let selected = self.workspace.selected_paths();
        let target_paths = if row.is_selected && !selected.is_empty() {
            selected
        } else {
            row.path.clone().into_iter().collect()
        };

        let mut entries = Vec::new();
        if let Some(path) = row.path.clone() {
            let folder = if row.kind.is_folder() && path.is_dir() {
                path.clone()
            } else {
                path.parent()
                    .map(Path::to_path_buf)
                    .unwrap_or_else(|| path.clone())
            };
            let movable = !row.is_root && !target_paths.is_empty();

            if row.kind.is_file() || row.kind == NodeKind::ProjectReference {
                entries.push(menu_item(
                    "Open",
                    "Enter",
                    "go-to-file",
                    true,
                    MenuCommand::Open(path.clone()),
                ));
            }

            entries.push(menu_item(
                "New File...",
                "",
                "new-file",
                true,
                MenuCommand::NewFile(folder.clone()),
            ));
            entries.push(menu_item(
                "New Folder...",
                "",
                "new-folder",
                true,
                MenuCommand::NewFolder(folder.clone()),
            ));
            entries.push(MenuEntry::Separator);

            entries.push(menu_item(
                "Open in Terminal",
                "",
                "terminal",
                true,
                MenuCommand::Request(ExplorerFolderRequest::OpenInTerminal(folder.clone())),
            ));
            entries.push(menu_item(
                "Find in Folder...",
                "",
                "search",
                true,
                MenuCommand::Request(ExplorerFolderRequest::FindInFolder {
                    scope: self.workspace.scope_of(&folder),
                    folder: folder.clone(),
                }),
            ));
            entries.push(MenuEntry::Separator);

            let compares = self.compare_entries(&row, &path, &target_paths);
            if !compares.is_empty() {
                entries.extend(compares);
                entries.push(MenuEntry::Separator);
            }

            entries.push(menu_item(
                "Cut",
                "Ctrl+X",
                "diff-removed",
                movable,
                MenuCommand::Cut(target_paths.clone()),
            ));
            entries.push(menu_item(
                "Copy",
                "Ctrl+C",
                "copy",
                movable,
                MenuCommand::Copy(target_paths.clone()),
            ));
            entries.push(menu_item(
                "Paste",
                "Ctrl+V",
                "clippy",
                self.workspace.can_paste(),
                MenuCommand::Paste(folder),
            ));
            entries.push(menu_item(
                "Move To\u{2026}",
                "",
                "folder-opened",
                movable,
                MenuCommand::Request(ExplorerFolderRequest::MoveTo(target_paths.clone())),
            ));
            entries.push(menu_item(
                "Duplicate",
                "",
                "clone",
                !row.is_root,
                MenuCommand::Duplicate(path.clone()),
            ));
            entries.push(MenuEntry::Separator);

            entries.push(menu_item(
                "Rename...",
                "F2",
                "edit",
                !row.is_root,
                MenuCommand::Rename(path.clone()),
            ));
            entries.push(menu_item(
                if cfg!(target_os = "macos") {
                    "Reveal in Finder"
                } else {
                    "Reveal in File Explorer"
                },
                "",
                "link-external",
                true,
                MenuCommand::Request(ExplorerFolderRequest::Reveal(if target_paths.is_empty() {
                    vec![path.clone()]
                } else {
                    target_paths.clone()
                })),
            ));
            entries.push(menu_item(
                "Delete...",
                "Del",
                "trash",
                !row.is_root,
                MenuCommand::RequestTrash(path.clone()),
            ));
            entries.push(MenuEntry::Separator);

            entries.push(menu_item(
                "Copy Path",
                "",
                "link",
                true,
                MenuCommand::CopyPath(path.clone()),
            ));
            entries.push(menu_item(
                "Copy Relative Path",
                "",
                "file-symlink-file",
                true,
                MenuCommand::CopyRelativePath(path.clone()),
            ));

            if row.is_root && row.kind == NodeKind::WorkspaceRoot {
                entries.push(MenuEntry::Separator);
                entries.push(menu_item(
                    "Remove Folder from Workspace",
                    "",
                    "remove",
                    true,
                    MenuCommand::RemoveRoot(path.clone()),
                ));
                self.push_workspace_entries(&mut entries, false);
            }

            entries.push(MenuEntry::Separator);
            entries.push(MenuEntry::TagSwatches(path.clone()));

            // Last, where Windows and Visual Studio have it.
            entries.push(MenuEntry::Separator);
            entries.push(menu_item(
                "Properties",
                "Alt+Enter",
                "info",
                true,
                MenuCommand::Properties(path),
            ));
        }

        if self.workspace.can_undo() {
            entries.push(MenuEntry::Separator);
            entries.push(menu_item(
                &format!(
                    "Undo {}",
                    self.workspace
                        .undo_stack()
                        .last()
                        .map(|u| u.label())
                        .unwrap_or("Last Action")
                ),
                "Ctrl+Z",
                "discard",
                true,
                MenuCommand::Undo,
            ));
        }

        if !entries.is_empty() {
            self.menu = Some(ContextMenu {
                position: pos,
                entries,
                hovered: None,
                hovered_tag: None,
            });
        }
    }

    /// The workspace-file items (C# File menu, "workspace" group), shown on a root row and in the
    /// empty space of the tree: add a folder, open, save, save as, close.
    fn push_workspace_entries(&self, entries: &mut Vec<MenuEntry>, with_open: bool) {
        let has_folders = !self.workspace.is_empty();
        entries.push(MenuEntry::Separator);
        entries.push(menu_item(
            "Add Folder to Workspace...",
            "",
            "new-folder",
            true,
            MenuCommand::Request(ExplorerFolderRequest::AddFolderDialog),
        ));
        if with_open {
            entries.push(menu_item(
                "Open Workspace...",
                "",
                "folder-library",
                true,
                MenuCommand::Request(ExplorerFolderRequest::OpenWorkspaceDialog),
            ));
        }
        entries.push(menu_item(
            "Save Workspace",
            "",
            "save",
            has_folders,
            MenuCommand::Request(ExplorerFolderRequest::SaveWorkspace { save_as: false }),
        ));
        entries.push(menu_item(
            "Save Workspace As...",
            "",
            "save-as",
            has_folders,
            MenuCommand::Request(ExplorerFolderRequest::SaveWorkspace { save_as: true }),
        ));
        entries.push(menu_item(
            "Close Workspace",
            "",
            "close",
            has_folders,
            MenuCommand::Request(ExplorerFolderRequest::CloseWorkspace),
        ));
    }

    fn open_empty_menu(&mut self, pos: Vec2) {
        let mut entries = Vec::new();
        if let Some(folder) = self.target_folder() {
            entries.push(menu_item(
                "New File...",
                "",
                "new-file",
                true,
                MenuCommand::NewFile(folder.clone()),
            ));
            entries.push(menu_item(
                "New Folder...",
                "",
                "new-folder",
                true,
                MenuCommand::NewFolder(folder.clone()),
            ));
            entries.push(menu_item(
                "Paste",
                "Ctrl+V",
                "clippy",
                self.workspace.can_paste(),
                MenuCommand::Paste(folder),
            ));
            entries.push(MenuEntry::Separator);
            entries.push(menu_item(
                "Refresh",
                "F5",
                icon_names::REFRESH,
                true,
                MenuCommand::Refresh,
            ));
            entries.push(menu_item(
                "Collapse All",
                "",
                "collapse-all",
                true,
                MenuCommand::CollapseAll,
            ));
        } else {
            entries.push(menu_item(
                "Open Folder...",
                "",
                icon_names::FOLDER,
                true,
                MenuCommand::OpenFolderDialog,
            ));
        }
        self.push_workspace_entries(&mut entries, true);

        if self.workspace.can_undo() {
            entries.push(MenuEntry::Separator);
            entries.push(menu_item(
                "Undo Last Action",
                "Ctrl+Z",
                "discard",
                true,
                MenuCommand::Undo,
            ));
        }

        self.menu = Some(ContextMenu {
            position: pos,
            entries,
            hovered: None,
            hovered_tag: None,
        });
    }

    fn execute_menu_command(&mut self, ctx: &mut EventCtx, command: MenuCommand) {
        match command {
            MenuCommand::Open(path) => {
                self.open_requests.push(ExplorerOpenRequest {
                    path: path.clone(),
                    permanent: true,
                });
                self.actions.push(AppAction::OpenFile(path));
            }
            MenuCommand::NewFile(folder) => {
                let ext = self.workspace.guess_extension(&folder);
                self.workspace.expand(&folder);
                let mut edit = InlineEdit::new_file(folder, ext);
                edit.problem = self.workspace.validate_name(
                    &edit.folder,
                    edit.line.text(),
                    None,
                    &edit.default_extension,
                );
                self.edit = Some(edit);
                self.filter_focused = false;
            }
            MenuCommand::NewFolder(folder) => {
                self.workspace.expand(&folder);
                let mut edit = InlineEdit::new_folder(folder);
                edit.problem = self
                    .workspace
                    .validate_name(&edit.folder, edit.line.text(), None, "");
                self.edit = Some(edit);
                self.filter_focused = false;
            }
            MenuCommand::Cut(paths) => {
                self.workspace.cut_paths(&paths);
                self.push_notice(format!("Cut {} item(s)", paths.len()), false);
            }
            MenuCommand::Copy(paths) => {
                self.workspace.copy_paths(&paths);
                self.push_notice(format!("Copied {} item(s)", paths.len()), false);
            }
            MenuCommand::Paste(folder) => {
                let results = self.workspace.paste_into(&folder);
                let ok_count = results.iter().filter(|r| r.to.is_some()).count();
                let err_msg = results.iter().find_map(|r| r.error.as_deref());
                if let Some(err) = err_msg {
                    self.push_notice(err.to_string(), true);
                } else if ok_count > 0 {
                    self.push_notice(format!("Pasted {ok_count} item(s)"), false);
                }
            }
            MenuCommand::Duplicate(path) => match self.workspace.duplicate(&path) {
                Ok(copy) => {
                    self.push_notice(format!("Duplicated as '{}'", file_name_str(&copy)), false);
                }
                Err(err) => self.push_notice(err.to_string(), true),
            },
            MenuCommand::Rename(path) => self.begin_rename(&path),
            MenuCommand::RequestTrash(path) => {
                self.pending_trash = Some(path);
            }
            MenuCommand::CopyPath(path) => {
                let text = path.to_string_lossy().into_owned();
                ctx.copy_text(text.clone());
                self.push_notice(format!("Copied path: {text}"), false);
            }
            MenuCommand::CopyRelativePath(path) => {
                let text = self.workspace.relative_of(&path);
                ctx.copy_text(text.clone());
                self.push_notice(format!("Copied relative path: {text}"), false);
            }
            MenuCommand::SelectForCompare(path) => {
                self.push_notice(format!("{} is selected for a comparison", file_name_str(&path)), false);
                self.compares = Some(path);
            }
            MenuCommand::ToggleTag(path, tag) => {
                self.workspace.toggle_tag(&path, tag);
            }
            MenuCommand::ClearTags(path) => {
                self.workspace.set_tags(&path, FinderTags::NONE);
            }
            MenuCommand::RemoveRoot(path) => {
                // The host guards unsaved merge choices before the workspace changes.
                self.folder_requests
                    .push(ExplorerFolderRequest::Remove(path));
            }
            MenuCommand::Properties(path) => self.show_properties(&path),
            MenuCommand::Request(request) => self.folder_requests.push(request),
            MenuCommand::Refresh => self.run_header_action(HeaderAction::Refresh),
            MenuCommand::CollapseAll => self.run_header_action(HeaderAction::CollapseAll),
            MenuCommand::OpenFolderDialog => self.actions.push(AppAction::OpenFolderDialog),
            MenuCommand::Undo => self.run_undo(),
        }
    }

    fn run_undo(&mut self) {
        match self.workspace.undo_last_action() {
            Ok(Some(entry)) => self.push_notice(format!("Undid {}", entry.label()), false),
            Ok(None) => {}
            Err(err) => self.push_notice(format!("Undo failed: {err}"), true),
        }
    }

    // -------------------------------------------------------------------------
    // Input handling
    // -------------------------------------------------------------------------

    fn handle_menu_event(&mut self, ctx: &mut EventCtx, event: &Event) -> bool {
        let Some(menu) = self.menu.clone() else {
            return false;
        };
        let rect = menu.placed_rect(ctx.viewport);

        match &event.event {
            InputEvent::Key {
                key: Key::Escape,
                down: true,
                ..
            } => {
                self.menu = None;
                ctx.consume();
                ctx.redraw();
                true
            }
            InputEvent::Pointer(pointer) if pointer.kind == PointerKind::Mouse => {
                if pointer.phase == Phase::Move {
                    let hit = menu.hit_entry(rect, pointer.position);
                    if let Some(active) = self.menu.as_mut() {
                        active.hovered = hit.map(|(i, _)| i);
                        active.hovered_tag = hit.and_then(|(_, t)| t);
                    }
                    ctx.redraw();
                    return rect.contains(pointer.position);
                }
                if pointer.phase == Phase::Down {
                    if let Some((idx, tag_idx)) = menu.hit_entry(rect, pointer.position) {
                        if let Some(entry) = menu.entries.get(idx) {
                            match entry {
                                MenuEntry::Item {
                                    enabled: true,
                                    command,
                                    ..
                                } => {
                                    let cmd = command.clone();
                                    self.menu = None;
                                    self.execute_menu_command(ctx, cmd);
                                }
                                MenuEntry::TagSwatches(path) => {
                                    if let Some(swatch) = tag_idx {
                                        let cmd = if swatch < FinderTags::ALL.len() {
                                            MenuCommand::ToggleTag(
                                                path.clone(),
                                                FinderTags::ALL[swatch],
                                            )
                                        } else {
                                            MenuCommand::ClearTags(path.clone())
                                        };
                                        self.execute_menu_command(ctx, cmd);
                                    }
                                }
                                _ => {}
                            }
                        }
                    } else {
                        self.menu = None;
                    }
                    ctx.consume();
                    ctx.redraw();
                    return true;
                }
                false
            }
            _ => false,
        }
    }

    fn handle_edit_key(&mut self, ctx: &mut EventCtx, key: Key, modifiers: Modifiers) -> bool {
        if self.edit.is_none() {
            return false;
        }
        match key {
            Key::Escape => {
                self.edit = None;
                ctx.consume();
                ctx.redraw();
                true
            }
            Key::Enter | Key::KeypadEnter => {
                if self.edit.as_ref().is_some_and(|e| e.problem.is_none()) {
                    self.commit_inline_edit();
                }
                ctx.consume();
                ctx.redraw();
                true
            }
            _ if self.edit.as_mut().is_some_and(|edit| edit.line.key(key, modifiers)) => {
                self.update_edit_problem();
                ctx.consume();
                ctx.redraw();
                true
            }
            _ => false,
        }
    }

    fn handle_tree_key(&mut self, ctx: &mut EventCtx, event: &Event, key: Key) {
        let primary = event.modifiers.primary();
        if primary {
            match key {
                Key::F => {
                    self.filter_focused = true;
                    ctx.consume();
                    ctx.redraw();
                    return;
                }
                Key::C => {
                    let paths = self.workspace.selected_paths();
                    if !paths.is_empty() {
                        self.workspace.copy_paths(&paths);
                        self.push_notice(format!("Copied {} item(s)", paths.len()), false);
                    }
                    ctx.consume();
                    ctx.redraw();
                    return;
                }
                Key::X => {
                    let paths = self.workspace.selected_paths();
                    if !paths.is_empty() {
                        self.workspace.cut_paths(&paths);
                        self.push_notice(format!("Cut {} item(s)", paths.len()), false);
                    }
                    ctx.consume();
                    ctx.redraw();
                    return;
                }
                Key::V => {
                    if let Some(folder) = self.target_folder() {
                        self.execute_menu_command(ctx, MenuCommand::Paste(folder));
                    }
                    ctx.consume();
                    ctx.redraw();
                    return;
                }
                Key::Z => {
                    self.run_undo();
                    ctx.consume();
                    ctx.redraw();
                    return;
                }
                _ => {}
            }
        }

        let len = self.workspace.visible_rows().len();
        let current = self
            .workspace
            .visible_rows()
            .iter()
            .position(|r| r.is_selected);

        match key {
            Key::Space
                if !event.modifiers.control && !event.modifiers.alt && self.edit.is_none() =>
            {
                if self.selected_file_path().is_some() {
                    self.actions
                        .push(AppAction::RunCommand("explorer.quicklook".to_owned()));
                    ctx.consume();
                    ctx.redraw();
                }
            }
            Key::Up if len > 0 => {
                let next = current.map(|i| i.saturating_sub(1)).unwrap_or(0);
                let key = self.workspace.visible_rows()[next].key.clone();
                self.workspace.select(&key);
                self.ensure_row_visible(next);
                ctx.consume();
                ctx.redraw();
            }
            Key::Down if len > 0 => {
                let next = current.map(|i| (i + 1).min(len - 1)).unwrap_or(0);
                let key = self.workspace.visible_rows()[next].key.clone();
                self.workspace.select(&key);
                self.ensure_row_visible(next);
                ctx.consume();
                ctx.redraw();
            }
            Key::Home if len > 0 => {
                let key = self.workspace.visible_rows()[0].key.clone();
                self.workspace.select(&key);
                self.ensure_row_visible(0);
                ctx.consume();
                ctx.redraw();
            }
            Key::End if len > 0 => {
                let idx = len - 1;
                let key = self.workspace.visible_rows()[idx].key.clone();
                self.workspace.select(&key);
                self.ensure_row_visible(idx);
                ctx.consume();
                ctx.redraw();
            }
            Key::PageUp if len > 0 => {
                let step =
                    (self.tree_viewport(ctx.bounds).height / self.row_height).max(1.0) as usize;
                let next = current.map(|i| i.saturating_sub(step)).unwrap_or(0);
                let key = self.workspace.visible_rows()[next].key.clone();
                self.workspace.select(&key);
                self.ensure_row_visible(next);
                ctx.consume();
                ctx.redraw();
            }
            Key::PageDown if len > 0 => {
                let step =
                    (self.tree_viewport(ctx.bounds).height / self.row_height).max(1.0) as usize;
                let next = current.map(|i| (i + step).min(len - 1)).unwrap_or(0);
                let key = self.workspace.visible_rows()[next].key.clone();
                self.workspace.select(&key);
                self.ensure_row_visible(next);
                ctx.consume();
                ctx.redraw();
            }
            Key::Right => {
                if let Some(idx) = current {
                    let row = self.workspace.visible_rows()[idx].clone();
                    if row.has_children && !row.is_expanded {
                        self.workspace.toggle_row(&row.key);
                    } else if idx + 1 < self.workspace.visible_rows().len()
                        && self.workspace.visible_rows()[idx + 1].depth > row.depth
                    {
                        let child_key = self.workspace.visible_rows()[idx + 1].key.clone();
                        self.workspace.select(&child_key);
                        self.ensure_row_visible(idx + 1);
                    }
                    ctx.consume();
                    ctx.redraw();
                }
            }
            Key::Left => {
                if let Some(idx) = current {
                    let row = self.workspace.visible_rows()[idx].clone();
                    if row.has_children && row.is_expanded {
                        self.workspace.toggle_row(&row.key);
                    } else if row.depth > 0 {
                        if let Some(parent_idx) = (0..idx)
                            .rev()
                            .find(|&p| self.workspace.visible_rows()[p].depth < row.depth)
                        {
                            let pkey = self.workspace.visible_rows()[parent_idx].key.clone();
                            self.workspace.select(&pkey);
                            self.ensure_row_visible(parent_idx);
                        }
                    }
                    ctx.consume();
                    ctx.redraw();
                }
            }
            Key::Enter | Key::KeypadEnter if event.modifiers.alt => {
                if let Some(path) = current
                    .and_then(|idx| self.workspace.visible_rows().get(idx))
                    .and_then(|row| row.path.clone())
                {
                    self.show_properties(&path);
                }
                ctx.consume();
                ctx.redraw();
            }
            Key::Enter | Key::KeypadEnter => {
                if let Some(idx) = current {
                    let row = self.workspace.visible_rows()[idx].clone();
                    if row.has_children && !row.kind.is_file() {
                        self.workspace.toggle_row(&row.key);
                    } else if let Some(path) = row.path {
                        self.open_requests.push(ExplorerOpenRequest {
                            path: path.clone(),
                            permanent: true,
                        });
                        self.actions.push(AppAction::OpenFile(path));
                    }
                    ctx.consume();
                    ctx.redraw();
                }
            }
            Key::F2 => {
                if let Some(idx) = current {
                    let row = self.workspace.visible_rows()[idx].clone();
                    if !row.is_root {
                        if let Some(path) = row.path {
                            self.begin_rename(&path);
                        }
                    }
                    ctx.consume();
                    ctx.redraw();
                }
            }
            Key::F5 => {
                self.run_header_action(HeaderAction::Refresh);
                ctx.consume();
                ctx.redraw();
            }
            Key::Delete => {
                if let Some(idx) = current {
                    let row = self.workspace.visible_rows()[idx].clone();
                    if !row.is_root {
                        if let Some(path) = row.path {
                            self.pending_trash = Some(path);
                        }
                    }
                    ctx.consume();
                    ctx.redraw();
                }
            }
            Key::Escape => {
                if self.pending_trash.is_some() {
                    self.pending_trash = None;
                    ctx.consume();
                    ctx.redraw();
                } else if !self.workspace.filter().is_empty() {
                    self.workspace.set_filter("");
                    ctx.consume();
                    ctx.redraw();
                }
            }
            _ => {}
        }
    }

    fn handle_row_click(&mut self, event: &Event, row_idx: usize) {
        let Some(row) = self.workspace.visible_rows().get(row_idx).cloned() else {
            return;
        };

        if event.modifiers.shift {
            self.workspace.select_range(&row.key);
        } else if event.modifiers.primary() {
            self.workspace.select_toggle(&row.key);
        } else {
            self.workspace.select(&row.key);
        }

        if row.has_children && !row.kind.is_file() {
            self.workspace.toggle_row(&row.key);
            return;
        }

        if row.kind == NodeKind::File
            || row.kind == NodeKind::NestedFile
            || row.kind == NodeKind::SolutionItem
            || row.kind == NodeKind::ProjectReference
        {
            if let Some(path) = row.path {
                let double_click = self.last_click.as_ref().is_some_and(|(prev, t)| {
                    prev == &row.key && (event.time - *t) < DOUBLE_CLICK_SECS
                });
                self.last_click = Some((row.key, event.time));
                self.open_requests.push(ExplorerOpenRequest {
                    path: path.clone(),
                    permanent: double_click,
                });
                self.actions.push(AppAction::OpenFile(path));
            }
        }
    }

    // -------------------------------------------------------------------------
    // Painting helpers
    // -------------------------------------------------------------------------

    fn row_icon(row: &TreeRow) -> &'static str {
        match row.kind {
            NodeKind::WorkspaceRoot => "folder-library",
            NodeKind::Directory => {
                if row.is_expanded {
                    "folder-opened"
                } else {
                    icon_names::FOLDER
                }
            }
            NodeKind::SolutionRoot => "folder-library",
            NodeKind::SolutionFolder => {
                if row.is_expanded {
                    "folder-opened"
                } else {
                    icon_names::FOLDER
                }
            }
            NodeKind::SolutionProject => "project",
            NodeKind::ProjectDependencies => "library",
            NodeKind::ProjectReferencesGroup => "references",
            NodeKind::ProjectPackagesGroup => "package",
            NodeKind::ProjectReference => "project",
            NodeKind::PackageReference => "package",
            NodeKind::File | NodeKind::NestedFile | NodeKind::SolutionItem => {
                file_icon_name(row.path.as_deref().unwrap_or_else(|| Path::new(&row.label)))
            }
        }
    }

    fn draw_codicon_glyph(
        canvas: &mut horizon_graphics::Canvas,
        name: &str,
        rect: Rect,
        color: Color,
        scale: f32,
    ) {
        let Some(ch) = icon_char(name).or_else(|| icon_char(icon_names::FILE)) else {
            return;
        };
        let mut buf = [0u8; 4];
        let glyph = ch.encode_utf8(&mut buf);
        let px = rect.width.min(rect.height).max(1.0);
        let icons = Font::icons();
        let layout = icons.layout_shared(glyph, px, &TextOptions::default());
        let pos = rect.min() + (rect.size() - layout.size) * 0.5;
        canvas.draw_text(
            &icons,
            &layout,
            Vec2::new(pos.x.round(), pos.y.round()),
            px,
            scale.max(1.0),
            color,
        );
    }

    /// A logo of the Devicon font, `glyph` its character, centred in `rect`.
    pub(crate) fn draw_devicon_glyph(
        canvas: &mut horizon_graphics::Canvas,
        glyph: char,
        rect: Rect,
        color: Color,
        scale: f32,
    ) {
        let mut buf = [0u8; 4];
        let text = glyph.encode_utf8(&mut buf);
        let px = rect.width.min(rect.height).max(1.0);
        let font = Font::devicons();
        let layout = font.layout_shared(text, px, &TextOptions::default());
        let pos = rect.min() + (rect.size() - layout.size) * 0.5;
        canvas.draw_text(
            &font,
            &layout,
            Vec2::new(pos.x.round(), pos.y.round()),
            px,
            scale.max(1.0),
            color,
        );
    }

    fn paint_header(&self, ctx: &mut Paint<'_>) {
        let header = self.header_rect(ctx.bounds);
        let title = match self.workspace.view_mode() {
            ExplorerViewMode::Folders => "Explorer",
            ExplorerViewMode::Solution => "Solution",
        };

        let buttons = self.header_buttons(ctx.bounds);
        let max_title_right = buttons
            .first()
            .map(|(_, r, _)| r.x - 8.0)
            .unwrap_or(header.right() - HEADER_PAD_RIGHT);
        SidebarHeader::paint_bar(ctx, header, title, max_title_right);

        for (action, rect, icon) in buttons {
            if self.hovered_header == Some(action) {
                ctx.canvas.rounded_rect(rect, 6.0, ctx.theme.hover);
            }
            let icon_px = 16.0;
            let icon_rect = Rect::new(
                rect.x + (rect.width - icon_px) * 0.5,
                rect.y + (rect.height - icon_px) * 0.5,
                icon_px,
                icon_px,
            );
            let tint = if self.hovered_header == Some(action) {
                ctx.theme.text
            } else {
                ctx.theme.text_dim()
            };
            Self::draw_codicon_glyph(ctx.canvas, icon, icon_rect, tint, ctx.scale);
        }
    }

    fn paint_filter(&self, ctx: &mut Paint<'_>) {
        if self.filter_height() <= 0.0 {
            return;
        }
        let bar = self.filter_rect(ctx.bounds);
        ctx.canvas.fill_rect(bar, ctx.theme.surface);
        let input_rect = Rect::new(
            bar.x + 8.0,
            bar.y + 4.0,
            (bar.width - 16.0).max(0.0),
            (bar.height - 8.0).max(0.0),
        );
        ctx.canvas
            .rounded_rect(input_rect, ctx.theme.radius(4.0), ctx.theme.background);
        let border = if self.filter_focused {
            ctx.theme.accent
        } else {
            ctx.theme.border
        };
        ctx.canvas
            .stroke_rect(input_rect, ctx.theme.radius(4.0), 1.0, border);

        let icon_rect = Rect::new(
            input_rect.x + 10.0,
            input_rect.y + (input_rect.height - 12.0) * 0.5,
            12.0,
            12.0,
        );
        Self::draw_codicon_glyph(ctx.canvas, "search", icon_rect, ctx.theme.muted, ctx.scale);

        let px = ctx.theme.text_size(12.0, TextRole::Caption);
        let text_x = icon_rect.right() + 8.0;
        let text_w = (input_rect.right()
            - text_x
            - if self.workspace.filter().is_empty() {
                10.0
            } else {
                32.0
            })
        .max(0.0);
        let text_y = input_rect.y + (input_rect.height - px * 1.15) * 0.5;
        let clip = Rect::new(text_x, input_rect.y, text_w, input_rect.height);
        ctx.canvas.clipped(clip, |canvas| {
            let (shown, color) = if self.workspace.filter().is_empty() {
                ("Filter files...", ctx.theme.muted)
            } else {
                (self.workspace.filter(), ctx.theme.text)
            };
            canvas.text(ctx.font, shown, Vec2::new(text_x, text_y), px, color);
        });

        if let Some(clear_rect) = self.clear_filter_rect(ctx.bounds) {
            if self.hovered_clear_filter {
                ctx.canvas
                    .rounded_rect(clear_rect, ctx.theme.radius(3.0), ctx.theme.hover);
            }
            let glyph_rect = Rect::new(
                clear_rect.x + (clear_rect.width - 12.0) * 0.5,
                clear_rect.y + (clear_rect.height - 12.0) * 0.5,
                12.0,
                12.0,
            );
            Self::draw_codicon_glyph(
                ctx.canvas,
                icon_names::CLOSE,
                glyph_rect,
                ctx.theme.muted,
                ctx.scale,
            );
        }
    }

    fn paint_rows(&self, ctx: &mut Paint<'_>) {
        let vp = self.tree_viewport(ctx.bounds);
        ctx.canvas.fill_rect(vp, ctx.theme.surface);
        let rows = self.workspace.visible_rows();
        let px = ctx.theme.text_size(12.5, TextRole::Body);

        if rows.is_empty() {
            let (icon_name, title, desc) = if self.workspace.is_empty() {
                (
                    "folder-opened",
                    "No folder open",
                    "Open a folder to browse files and projects.",
                )
            } else if !self.workspace.filter().is_empty() {
                (
                    "search",
                    "No matching files",
                    "Try a different filter term.",
                )
            } else {
                (
                    "folder",
                    "Empty folder",
                    "Create a new file or folder to get started.",
                )
            };
            let cx = vp.center().x;
            let has_buttons = self.workspace.filter().is_empty();
            let button_count = match (has_buttons, self.workspace.is_empty()) {
                (false, _) => 0,
                (true, true) => 1,
                (true, false) => 2,
            };
            let stack = EmptyStack::new(vp, button_count);
            Self::draw_codicon_glyph(
                ctx.canvas,
                icon_name,
                Rect::new(
                    (cx - EMPTY_ICON * 0.5).round(),
                    stack.icon,
                    EMPTY_ICON,
                    EMPTY_ICON,
                ),
                ctx.theme.text_faint(),
                ctx.scale,
            );
            let tf = ctx.font.semibold();
            let tw = tf.measure(title, 15.0).x;
            ctx.canvas.text(
                &tf,
                title,
                Vec2::new((cx - tw * 0.5).round(), stack.heading),
                15.0,
                ctx.theme.text,
            );
            let dw = ctx.font.measure(desc, 12.5).x;
            ctx.canvas.text(
                ctx.font,
                desc,
                Vec2::new((cx - dw * 0.5).max(vp.x + 8.0).round(), stack.description),
                12.5,
                ctx.theme.text_dim(),
            );
            if has_buttons {
                for (idx, (rect, label)) in
                    self.empty_state_buttons(ctx.bounds).into_iter().enumerate()
                {
                    let hovered = self.hovered_empty_btn == Some(idx);
                    ButtonFace::primary_if(label, idx == 0)
                        .hovered(hovered)
                        .px(px)
                        .paint(ctx.canvas, ctx.font, ctx.theme, rect);
                }
            }
            return;
        }

        ctx.canvas.clipped(vp, |canvas| {
            let first = (self.scroll_y / self.row_height).floor().max(0.0) as usize;
            let visible_count = (vp.height / self.row_height).ceil() as usize + 2;
            let last = (first + visible_count).min(rows.len());

            for idx in first..last {
                let row = &rows[idx];
                let y = (vp.y + idx as f32 * self.row_height - self.scroll_y).round();
                let row_rect =
                    Rect::new(vp.x.round(), y, vp.width.round(), self.row_height.round());
                let pill = Rect::new(
                    (row_rect.x + PILL_INSET).round(),
                    row_rect.y,
                    (row_rect.width - PILL_INSET * 2.0).max(0.0).round(),
                    (row_rect.height - 1.0).round(),
                );

                let hovered = self.hovered_row == Some(idx);
                ListRow::paint_state(canvas, ctx.theme, pill, row.is_selected, hovered);

                // If renaming this row, render the inline text input instead of label.
                if let Some(edit) = &self.edit {
                    if edit.kind == InlineEditKind::Rename
                        && edit
                            .target
                            .as_ref()
                            .is_some_and(|t| row.path.as_ref() == Some(t))
                    {
                        Self::paint_inline_edit(
                            canvas, ctx.font, ctx.theme, row_rect, row.depth, edit, px,
                        );
                        continue;
                    }
                }

                let indent_x = (row_rect.x + BASE_PAD_X + row.depth as f32 * INDENT_WIDTH).round();
                let alpha = if row.is_cut { 0.5 } else { 1.0 };

                // Subtle indent guide lines.
                if row.depth > 0 {
                    let guide_color = ctx.theme.border.with_alpha(ctx.theme.border.a * 0.7);
                    for level in 0..row.depth {
                        let gx =
                            (row_rect.x + BASE_PAD_X + level as f32 * INDENT_WIDTH + 6.0).round();
                        canvas.fill_rect(
                            Rect::new(gx, row_rect.y, 1.0, row_rect.height),
                            guide_color,
                        );
                    }
                }

                // Disclosure chevron.
                if row.has_children {
                    let chev_name = if row.is_expanded {
                        icon_names::CHEVRON_DOWN
                    } else {
                        icon_names::CHEVRON_RIGHT
                    };
                    let chev_rect = Rect::new(
                        indent_x,
                        (row_rect.y + (row_rect.height - 12.0) * 0.5).round(),
                        12.0,
                        12.0,
                    );
                    Self::draw_codicon_glyph(
                        canvas,
                        chev_name,
                        chev_rect,
                        ctx.theme.muted.with_alpha(ctx.theme.muted.a * alpha),
                        ctx.scale,
                    );
                }

                // Node icon.
                let icon_x = (indent_x + 16.0).round();
                let icon_rect = Rect::new(
                    icon_x,
                    (row_rect.y + (row_rect.height - ICON_SIZE) * 0.5).round(),
                    ICON_SIZE,
                    ICON_SIZE,
                );
                let icon_color = if row.is_leftover {
                    ctx.theme.muted.with_alpha(0.6 * alpha)
                } else if row.kind.is_folder() {
                    ctx.theme.muted.with_alpha(ctx.theme.muted.a * alpha)
                } else {
                    ctx.theme.accent.with_alpha(0.9 * alpha)
                };
                let logo = (!row.kind.is_folder() && !row.is_leftover)
                    .then(|| row.path.as_deref().and_then(file_logo))
                    .flatten();
                if let Some((glyph, tint)) = logo {
                    Self::draw_devicon_glyph(
                        canvas,
                        glyph,
                        icon_rect,
                        tint.with_alpha(alpha),
                        ctx.scale,
                    );
                } else {
                    let tinted = (!row.kind.is_folder() && !row.is_leftover)
                        .then(|| row.path.as_deref().and_then(file_tint))
                        .flatten()
                        .map_or(icon_color, |t| t.with_alpha(0.9 * alpha));
                    Self::draw_codicon_glyph(
                        canvas,
                        Self::row_icon(row),
                        icon_rect,
                        tinted,
                        ctx.scale,
                    );
                }

                // What git says: the label takes its colour; only active non-clean states
                // (`Modified`/`Renamed`/`Added`/`Untracked`/`Deleted`/`Conflicted`) draw a dot.
                let git_change = row.path.as_deref().map_or(GitChange::None, |path| {
                    self.git_change(path, row.kind.is_folder())
                });
                let git_tint = git_tint(git_change, ctx.theme);
                let git_dot = git_dot_color(git_change, ctx.theme);

                // Right-aligned status dot, Finder tag dots, and optional detail badge.
                let mut right_edge = (row_rect.right() - PILL_INSET - 8.0).round();
                if let Some(dot) = git_dot {
                    canvas.circle(
                        Vec2::new(
                            (right_edge - 3.0).round(),
                            (row_rect.y + row_rect.height * 0.5).round(),
                        ),
                        3.0,
                        dot.with_alpha(alpha),
                    );
                    right_edge -= 12.0;
                }
                if !row.tags.is_empty() {
                    for rgba in row.tags.colors().into_iter().rev() {
                        let dot_x = (right_edge - 4.0).round();
                        let dot_y = (row_rect.y + row_rect.height * 0.5).round();
                        canvas.circle(
                            Vec2::new(dot_x, dot_y),
                            3.5,
                            Color::rgba(rgba[0], rgba[1], rgba[2], rgba[3] * alpha),
                        );
                        right_edge -= 9.0;
                    }
                    right_edge -= 3.0;
                }
                if let Some(detail) = &row.detail {
                    let dpx = ctx.theme.text_size(11.0, TextRole::Caption);
                    let dw = ctx.font.measure(detail, dpx).x;
                    if right_edge - dw > icon_rect.right() + 40.0 {
                        let dy = (row_rect.y + (row_rect.height - dpx * 1.15) * 0.5).round();
                        canvas.text(
                            ctx.font,
                            detail,
                            Vec2::new((right_edge - dw).round(), dy),
                            dpx,
                            ctx.theme.muted.with_alpha(ctx.theme.muted.a * alpha),
                        );
                        right_edge -= dw + 6.0;
                    }
                }

                // Label text.
                let label_x = (icon_rect.right() + ICON_GAP).round();
                let label_clip = Rect::new(
                    label_x,
                    row_rect.y,
                    (right_edge - label_x).max(0.0).round(),
                    row_rect.height,
                );
                let text_color = if row.is_leftover {
                    ctx.theme.muted.with_alpha(0.65 * alpha)
                } else if let Some(tint) = git_tint {
                    tint.with_alpha(alpha)
                } else {
                    ctx.theme.text.with_alpha(ctx.theme.text.a * alpha)
                };
                // The root of the workspace or solution is semibold; a name too long ends in `…`.
                let label_font =
                    if matches!(row.kind, NodeKind::WorkspaceRoot | NodeKind::SolutionRoot) {
                        ctx.font.semibold()
                    } else {
                        ctx.font.clone()
                    };
                let label = ellipsize(&label_font, &row.label, px, label_clip.width);
                canvas.clipped(label_clip, |c| {
                    let ly = (row_rect.y + (row_rect.height - px * 1.15) * 0.5).round();
                    c.text(&label_font, &label, Vec2::new(label_x, ly), px, text_color);
                });
            }

            // Where a drag in progress would drop: its folder's row outlined, the paths named at the pointer.
            let drag = self.drag.as_ref().filter(|d| d.active);
            if let Some(folder) = drag.and_then(|drag| drag.drop.as_ref()).or(self.held_files.as_ref())
                && let Some(idx) = rows
                    .iter()
                    .position(|r| r.path.as_deref().is_some_and(|p| paths_same(p, folder)))
            {
                let y = vp.y + idx as f32 * self.row_height - self.scroll_y;
                let target = Rect::new(vp.x + 1.0, y, vp.width - 2.0, self.row_height);
                canvas.fill_rect(target, ctx.theme.accent.with_alpha(0.18));
                canvas.stroke_rect(target, 0.0, 1.0, ctx.theme.accent);
            }
            if let Some(drag) = drag {
                let name = if drag.paths.len() == 1 {
                    file_name_str(&drag.paths[0])
                } else {
                    format!("{} items", drag.paths.len())
                };
                let label = if drag.copy && drag.drop.is_some() {
                    format!("+ {name}")
                } else {
                    name
                };
                let lw = ctx.font.measure(&label, px).x;
                let chip = Rect::new(
                    drag.pos.x + 12.0,
                    drag.pos.y + 10.0,
                    lw + 14.0,
                    self.row_height,
                );
                canvas.rounded_rect(chip, ctx.theme.radius(4.0), ctx.theme.elevated);
                canvas.stroke_rect(chip, ctx.theme.radius(4.0), 1.0, ctx.theme.border);
                canvas.text(
                    ctx.font,
                    &label,
                    Vec2::new(chip.x + 7.0, chip.y + (chip.height - px * 1.15) * 0.5),
                    px,
                    ctx.theme.text,
                );
            }

            // Inline new-file / new-folder prompt pinned below rows.
            if let Some(edit) = &self.edit {
                if edit.kind != InlineEditKind::Rename {
                    let y = vp.y + rows.len() as f32 * self.row_height - self.scroll_y;
                    let edit_rect = Rect::new(vp.x, y, vp.width, self.row_height);
                    Self::paint_inline_edit(canvas, ctx.font, ctx.theme, edit_rect, 1, edit, px);
                }
            }

            // Subtle scrollbar thumb when content overflows.
            let total = self.content_height();
            if total > vp.height && vp.height > 0.0 {
                let ratio = (vp.height / total).clamp(0.08, 1.0);
                let thumb_h = vp.height * ratio;
                let max_scroll = (total - vp.height).max(1.0);
                let thumb_y = vp.y + (self.scroll_y / max_scroll) * (vp.height - thumb_h);
                canvas.rounded_rect(
                    Rect::new(vp.right() - 5.0, thumb_y, 3.0, thumb_h),
                    1.5,
                    ctx.theme.muted.with_alpha(0.4),
                );
            }
        });
    }

    fn paint_inline_edit(
        canvas: &mut horizon_graphics::Canvas,
        font: &Font,
        theme: &Theme,
        row_rect: Rect,
        depth: usize,
        edit: &InlineEdit,
        px: f32,
    ) {
        let left = row_rect.x + BASE_PAD_X + depth as f32 * INDENT_WIDTH + 16.0;
        let box_rect = Rect::new(
            left,
            row_rect.y + 1.0,
            (row_rect.right() - left - 6.0).max(20.0),
            (row_rect.height - 2.0).max(16.0),
        );
        canvas.rounded_rect(box_rect, theme.radius(3.0), theme.background);
        let border = if edit.problem.is_some() {
            theme.danger
        } else {
            theme.accent
        };
        canvas.stroke_rect(box_rect, theme.radius(3.0), 1.0, border);
        let ly = box_rect.y + (box_rect.height - px * 1.15) * 0.5;
        canvas.clipped(
            Rect::new(
                box_rect.x + 4.0,
                box_rect.y,
                (box_rect.width - 8.0).max(0.0),
                box_rect.height,
            ),
            |c| {
                // What doesn't fit is scrolled away, so that the caret is always there.
                let caret = edit.line.caret_x(font, px);
                let left = box_rect.x + 4.0 - (caret + 10.0 - box_rect.width).max(0.0);
                if let Some((from, to)) = edit.line.selection_span(font, px) {
                    let chosen = Rect::new(left + from, box_rect.y + 2.0, to - from, box_rect.height - 4.0);
                    c.fill_rect(chosen, theme.accent.with_alpha(0.35));
                }
                c.text(
                    font,
                    edit.line.text(),
                    Vec2::new(left, ly),
                    px,
                    theme.text,
                );
                c.fill_rect(
                    Rect::new(left + caret, box_rect.y + 3.0, 1.0, box_rect.height - 6.0),
                    theme.accent,
                );
            },
        );
        if let Some(problem) = &edit.problem {
            let err_rect = Rect::new(box_rect.x, box_rect.bottom() + 1.0, box_rect.width, 18.0);
            canvas.rounded_rect(err_rect, 2.0, theme.danger);
            canvas.text(
                font,
                problem,
                Vec2::new(err_rect.x + 4.0, err_rect.y + 2.0),
                theme.text_size(11.0, TextRole::Caption),
                theme.on_accent,
            );
        }
    }

    fn paint_confirm_bar(&self, ctx: &mut Paint<'_>) {
        let (Some(path), Some(bar)) = (&self.pending_trash, self.confirm_rect(ctx.bounds)) else {
            return;
        };
        ctx.canvas.fill_rect(bar, ctx.theme.elevated);
        ctx.canvas.fill_rect(
            Rect::new(bar.x, bar.y, bar.width, 1.0),
            ctx.theme.danger.with_alpha(0.7),
        );
        let px = ctx.theme.text_size(11.5, TextRole::Caption);
        let label = format!(
            "Delete '{}'? It goes in the {}.",
            file_name_str(path),
            if self.workspace.system_trash() {
                "Recycle Bin"
            } else {
                "trash"
            }
        );
        ctx.canvas.clipped(
            Rect::new(bar.x + 8.0, bar.y + 4.0, (bar.width - 16.0).max(0.0), 18.0),
            |c| {
                c.text(
                    ctx.font,
                    &label,
                    Vec2::new(bar.x + 8.0, bar.y + 6.0),
                    px,
                    ctx.theme.text,
                );
            },
        );

        let (trash_rect, cancel_rect) = self.confirm_buttons(bar);
        let trash_bg = if self.hovered_confirm_btn == Some(0) {
            ctx.theme.danger
        } else {
            ctx.theme.danger.with_alpha(0.85)
        };
        ctx.canvas
            .rounded_rect(trash_rect, ctx.theme.radius(4.0), trash_bg);
        let tw = ctx.font.measure("Delete", px).x;
        ctx.canvas.text(
            ctx.font,
            "Delete",
            Vec2::new(
                trash_rect.x + (trash_rect.width - tw) * 0.5,
                trash_rect.y + (trash_rect.height - px * 1.15) * 0.5,
            ),
            px,
            ctx.theme.on_accent,
        );

        let cancel_bg = if self.hovered_confirm_btn == Some(1) {
            ctx.theme.hover
        } else {
            ctx.theme.surface
        };
        ctx.canvas
            .rounded_rect(cancel_rect, ctx.theme.radius(4.0), cancel_bg);
        ctx.canvas
            .stroke_rect(cancel_rect, ctx.theme.radius(4.0), 1.0, ctx.theme.border);
        let cw = ctx.font.measure("Cancel", px).x;
        ctx.canvas.text(
            ctx.font,
            "Cancel",
            Vec2::new(
                cancel_rect.x + (cancel_rect.width - cw) * 0.5,
                cancel_rect.y + (cancel_rect.height - px * 1.15) * 0.5,
            ),
            px,
            ctx.theme.text,
        );
    }
}

/// `text` cut to fit `max_w` at `px`, ending in `…` when it had to be cut.
fn ellipsize(font: &Font, text: &str, px: f32, max_w: f32) -> String {
    if max_w <= 0.0 || font.measure(text, px).x <= max_w {
        return text.to_owned();
    }
    let mut out = String::new();
    for ch in text.chars() {
        let candidate = format!("{out}{ch}\u{2026}");
        if font.measure(&candidate, px).x > max_w {
            break;
        }
        out.push(ch);
    }
    out.push('\u{2026}');
    out
}

impl Widget for ExplorerPanel {
    fn cursor(&self, bounds: Rect, point: Vec2) -> Option<Cursor> {
        if self
            .header_buttons(bounds)
            .iter()
            .any(|(_, r, _)| r.contains(point))
            || self
                .clear_filter_rect(bounds)
                .is_some_and(|r| r.contains(point))
            || self.confirm_rect(bounds).is_some_and(|r| r.contains(point))
            || (self.workspace.visible_rows().is_empty()
                && self.workspace.filter().is_empty()
                && self
                    .empty_state_buttons(bounds)
                    .iter()
                    .any(|(r, _)| r.contains(point)))
            || self.row_at_point(bounds, point).is_some()
        {
            return Some(Cursor::Pointer);
        }
        if self.filter_rect(bounds).contains(point) {
            return Some(Cursor::Text);
        }
        None
    }

    fn tooltip(&self) -> Option<&str> {
        Some(match self.hovered_header? {
            HeaderAction::NewFile => "New File",
            HeaderAction::NewFolder => "New Folder",
            HeaderAction::ToggleView => match self.workspace.view_mode() {
                ExplorerViewMode::Solution => "Show Folders",
                ExplorerViewMode::Folders => "Show Solution",
            },
            HeaderAction::CollapseAll => "Collapse All",
            HeaderAction::ToggleFilter => "Filter",
            HeaderAction::Refresh => "Refresh",
        })
    }

    fn theme_changed(&mut self, theme: &Theme) {
        // The Explorer's rows are 24 px whatever row height the skin gives lists and tables (the
        // Hex skins say 22 to 30), so the theme's `row_height` is deliberately not read here.
        let _ = theme;
        self.row_height = DEFAULT_ROW_HEIGHT;
    }

    fn tick(&mut self, ctx: &mut EventCtx, dt: f32) {
        let events = self.workspace.poll_changes(f64::from(dt));
        if !events.is_empty() {
            self.pending_events.extend(events);
            self.clamp_scroll(self.tree_viewport(self.last_bounds).height);
            ctx.redraw();
        }
        self.last_bounds = ctx.bounds;
        let height = self.tree_viewport(ctx.bounds).height;
        if let Some(row) = self.show_row.filter(|_| height > 0.0) {
            self.show_row = None;
            let top = row as f32 * self.row_height;
            if top < self.scroll_y || top + self.row_height > self.scroll_y + height {
                // Into the middle, so that what is around it can be seen as well.
                self.scroll_ease.goal = None;
                self.scroll_y = top - (height - self.row_height) / 2.0;
                self.clamp_scroll(height);
                ctx.redraw();
            }
        }
        if self.scroll_ease.needs_frame() || self.scroll_ease.goal.is_some() {
            let view_height = self.tree_viewport(ctx.bounds).height;
            let max_scroll = (self.content_height() - view_height).max(0.0);
            self.scroll_ease.clamp(max_scroll);
            self.scroll_ease.take_needs_frame();
            let next = self
                .scroll_ease
                .step(self.scroll_y, dt, 1.0)
                .clamp(0.0, max_scroll);
            if next != self.scroll_y {
                self.scroll_y = next;
                ctx.redraw();
            }
            if self.scroll_ease.needs_frame() || self.scroll_ease.goal.is_some() {
                ctx.request_smooth();
            }
        }
    }

    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        let min_w = 180.0;
        let w = if available.x.is_finite() && available.x > 0.0 {
            available.x.max(min_w)
        } else {
            240.0
        };
        let desired_h = HEADER_HEIGHT + self.filter_height() + self.content_height().max(120.0);
        let h = if available.y.is_finite() && available.y > 0.0 {
            available.y
        } else {
            desired_h
        };
        Vec2::new(w, h)
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        self.paint_header(ctx);
        self.paint_filter(ctx);
        self.paint_rows(ctx);
        self.paint_confirm_bar(ctx);
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        self.last_bounds = ctx.bounds;

        if self.menu.is_some() && self.handle_menu_event(ctx, event) {
            return;
        }

        match &event.event {
            InputEvent::Text(text) => {
                if self.edit.is_some() {
                    if let Some(edit) = self.edit.as_mut() {
                        edit.line.insert(text);
                    }
                    self.update_edit_problem();
                    ctx.consume();
                    ctx.redraw();
                } else if self.filter_focused {
                    let mut next = self.workspace.filter().to_string();
                    for ch in text.chars().filter(|c| !c.is_control()) {
                        next.push(ch);
                    }
                    self.workspace.set_filter(next);
                    self.scroll_y = 0.0;
                    ctx.consume();
                    ctx.redraw();
                }
            }
            InputEvent::Paste(text) => {
                if self.edit.is_some() {
                    if let Some(edit) = self.edit.as_mut() {
                        edit.line.insert(text);
                    }
                    self.update_edit_problem();
                    ctx.consume();
                    ctx.redraw();
                } else if self.filter_focused {
                    let mut next = self.workspace.filter().to_string();
                    next.push_str(text.trim());
                    self.workspace.set_filter(next);
                    self.scroll_y = 0.0;
                    ctx.consume();
                    ctx.redraw();
                }
            }
            InputEvent::Key {
                key, down: true, ..
            } => {
                if self.drag.is_some() && matches!(key, Key::Escape) {
                    self.drag = None;
                    ctx.release();
                    ctx.consume();
                    ctx.redraw();
                } else if self.edit.is_some() {
                    self.handle_edit_key(ctx, *key, event.modifiers);
                } else if self.filter_focused {
                    match key {
                        Key::Escape => {
                            self.filter_focused = false;
                            if !self.workspace.filter().is_empty() {
                                self.workspace.set_filter("");
                                ctx.consume();
                            }
                            ctx.redraw();
                        }
                        Key::Enter | Key::KeypadEnter => {
                            self.filter_focused = false;
                            ctx.consume();
                            ctx.redraw();
                        }
                        Key::Backspace => {
                            let mut next = self.workspace.filter().to_string();
                            next.pop();
                            self.workspace.set_filter(next);
                            self.scroll_y = 0.0;
                            ctx.consume();
                            ctx.redraw();
                        }
                        _ => {}
                    }
                } else if ctx.focused {
                    self.handle_tree_key(ctx, event, *key);
                }
            }
            InputEvent::Scroll(scroll) => {
                let vp = self.tree_viewport(ctx.bounds);
                if vp.contains(event.mouse) {
                    let max_scroll = (self.content_height() - vp.height).max(0.0);
                    if scroll.unit == ScrollUnit::Lines {
                        let delta = scroll.delta.y * 3.0 * self.row_height;
                        self.scroll_ease.wheel(self.scroll_y, -delta, max_scroll);
                        ctx.request_smooth();
                    } else {
                        let delta = scroll.pixels(vp.size()).y;
                        self.scroll_y = (self.scroll_y - delta).clamp(0.0, max_scroll);
                        self.scroll_ease.stop();
                        ctx.redraw();
                    }
                    ctx.consume();
                }
            }
            InputEvent::Pointer(pointer) if pointer.kind == PointerKind::Mouse => {
                let pos = pointer.position;
                match pointer.phase {
                    Phase::Move => {
                        if self.drag.is_some() {
                            self.update_drag(ctx.bounds, event, pos);
                            ctx.consume();
                            ctx.redraw();
                            return;
                        }
                        self.hovered_header = self
                            .header_buttons(ctx.bounds)
                            .into_iter()
                            .find(|(_, r, _)| r.contains(pos))
                            .map(|(a, _, _)| a);
                        self.hovered_clear_filter = self
                            .clear_filter_rect(ctx.bounds)
                            .is_some_and(|r| r.contains(pos));
                        self.hovered_row = self.row_at_point(ctx.bounds, pos);
                        self.hovered_empty_btn = if self.workspace.visible_rows().is_empty()
                            && self.workspace.filter().is_empty()
                        {
                            self.empty_state_buttons(ctx.bounds)
                                .into_iter()
                                .position(|(r, _)| r.contains(pos))
                        } else {
                            None
                        };
                        self.hovered_confirm_btn = self.confirm_rect(ctx.bounds).and_then(|bar| {
                            let (trash_r, cancel_r) = self.confirm_buttons(bar);
                            if trash_r.contains(pos) {
                                Some(0)
                            } else if cancel_r.contains(pos) {
                                Some(1)
                            } else {
                                None
                            }
                        });
                        ctx.redraw();
                    }
                    Phase::Down if pointer.button == MouseButton::Left => {
                        ctx.focus();
                        // Commit/cancel any active inline edit on outside click.
                        if self.edit.is_some() {
                            self.edit = None;
                        }

                        if let Some(bar) = self.confirm_rect(ctx.bounds) {
                            let (trash_r, cancel_r) = self.confirm_buttons(bar);
                            if trash_r.contains(pos) {
                                self.confirm_trash();
                                ctx.consume();
                                ctx.redraw();
                                return;
                            }
                            if cancel_r.contains(pos) {
                                self.pending_trash = None;
                                ctx.consume();
                                ctx.redraw();
                                return;
                            }
                        }

                        if let Some((action, _, _)) = self
                            .header_buttons(ctx.bounds)
                            .into_iter()
                            .find(|(_, r, _)| r.contains(pos))
                        {
                            self.filter_focused = false;
                            self.run_header_action(action);
                            ctx.consume();
                            ctx.redraw();
                            return;
                        }

                        if self
                            .clear_filter_rect(ctx.bounds)
                            .is_some_and(|r| r.contains(pos))
                        {
                            self.workspace.set_filter("");
                            self.scroll_y = 0.0;
                            ctx.consume();
                            ctx.redraw();
                            return;
                        }

                        if self.filter_rect(ctx.bounds).contains(pos) {
                            self.filter_focused = true;
                            ctx.consume();
                            ctx.redraw();
                            return;
                        }

                        self.filter_focused = false;

                        if self.workspace.visible_rows().is_empty()
                            && self.workspace.filter().is_empty()
                        {
                            if let Some(idx) = self
                                .empty_state_buttons(ctx.bounds)
                                .into_iter()
                                .position(|(r, _)| r.contains(pos))
                            {
                                if self.workspace.is_empty() {
                                    self.actions.push(AppAction::OpenFolderDialog);
                                } else if idx == 0 {
                                    self.begin_new_file();
                                } else {
                                    self.begin_new_folder();
                                }
                                ctx.consume();
                                ctx.redraw();
                                return;
                            }
                        }

                        if let Some(row_idx) = self.row_at_point(ctx.bounds, pos) {
                            let toggled_key = self
                                .workspace
                                .visible_rows()
                                .get(row_idx)
                                .filter(|row| row.has_children && !row.kind.is_file())
                                .map(|row| row.key.clone());
                            self.handle_row_click(event, row_idx);
                            self.begin_drag(row_idx, event, pos, toggled_key);
                            if self.drag.is_some() {
                                ctx.capture();
                            }
                            ctx.consume();
                            ctx.redraw();
                        }
                    }
                    Phase::Down if pointer.button == MouseButton::Right => {
                        ctx.focus();
                        self.filter_focused = false;
                        if let Some(row_idx) = self.row_at_point(ctx.bounds, pos) {
                            let row_key = self.workspace.visible_rows()[row_idx].key.clone();
                            if !self.workspace.visible_rows()[row_idx].is_selected {
                                self.workspace.select(&row_key);
                            }
                            self.open_row_menu(row_idx, pos);
                            ctx.consume();
                            ctx.redraw();
                        } else if self.tree_viewport(ctx.bounds).contains(pos) {
                            self.open_empty_menu(pos);
                            ctx.consume();
                            ctx.redraw();
                        }
                    }
                    Phase::Up | Phase::Cancel if self.drag.is_some() => {
                        ctx.release();
                        self.finish_drag(pointer.phase == Phase::Up);
                        ctx.consume();
                        ctx.redraw();
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    fn focusable(&self) -> bool {
        true
    }

    fn accepts_text(&self) -> bool {
        self.edit.is_some() || self.filter_focused
    }

    fn accepts_scroll(&self) -> bool {
        true
    }

    fn can_autoscroll_at(&self, bounds: Rect, point: Vec2) -> (bool, bool) {
        let viewport = self.tree_viewport(bounds);
        (
            false,
            viewport.contains(point) && self.content_height() > viewport.height,
        )
    }

    fn autoscroll_at(&mut self, bounds: Rect, anchor: Vec2, delta_px: Vec2) -> bool {
        let viewport = self.tree_viewport(bounds);
        if !viewport.contains(anchor) {
            return false;
        }
        self.scroll_ease.stop();
        let previous = self.scroll_y;
        let max_scroll = (self.content_height() - viewport.height).max(0.0);
        self.scroll_y = (previous + delta_px.y).clamp(0.0, max_scroll);
        self.scroll_y != previous
    }

    fn overlay_bounds(&self, _bounds: Rect, viewport: Rect) -> Option<Rect> {
        self.menu.as_ref().map(|m| m.placed_rect(viewport))
    }

    fn paint_overlay(&self, ctx: &mut Paint<'_>) {
        let Some(menu) = &self.menu else {
            return;
        };
        let rect = menu.placed_rect(ctx.viewport);
        let radius = ctx.theme.popup_radius(6.0);
        ctx.canvas
            .shadow(rect, radius, 12.0, Color::rgba(0.0, 0.0, 0.0, 0.35));
        ctx.canvas.rounded_rect(rect, radius, ctx.theme.floating());
        ctx.canvas
            .stroke_rect(rect, radius, 1.0, ctx.theme.hairline_strong());

        let px = ctx.theme.text_size(12.0, TextRole::Body);
        let spx = ctx.theme.text_size(11.0, TextRole::Caption);
        let mut y = rect.y + MENU_PAD_Y;

        for (idx, entry) in menu.entries.iter().enumerate() {
            let h = entry.height();
            let row_rect = Rect::new(rect.x + 4.0, y, rect.width - 8.0, h);
            match entry {
                MenuEntry::Separator => {
                    ctx.canvas.fill_rect(
                        Rect::new(rect.x + 8.0, y + h * 0.5, rect.width - 16.0, 1.0),
                        ctx.theme.border,
                    );
                }
                MenuEntry::Item {
                    label,
                    shortcut,
                    icon,
                    enabled,
                    ..
                } => {
                    if *enabled && menu.hovered == Some(idx) {
                        ctx.canvas.rounded_rect(
                            row_rect,
                            ctx.theme.radius(4.0),
                            ctx.theme.accent.with_alpha(0.20),
                        );
                    }
                    let fg = if *enabled {
                        ctx.theme.text
                    } else {
                        ctx.theme.muted.with_alpha(0.45)
                    };
                    let icon_rect = Rect::new(row_rect.x + 6.0, y + (h - 13.0) * 0.5, 13.0, 13.0);
                    Self::draw_codicon_glyph(ctx.canvas, icon, icon_rect, fg, ctx.scale);
                    ctx.canvas.text(
                        ctx.font,
                        label,
                        Vec2::new(row_rect.x + 24.0, y + (h - px * 1.15) * 0.5),
                        px,
                        fg,
                    );
                    if !shortcut.is_empty() {
                        let sw = ctx.font.measure(shortcut, spx).x;
                        ctx.canvas.text(
                            ctx.font,
                            shortcut,
                            Vec2::new(row_rect.right() - sw - 6.0, y + (h - spx * 1.15) * 0.5),
                            spx,
                            ctx.theme.muted,
                        );
                    }
                }
                MenuEntry::TagSwatches(path) => {
                    let active = self.workspace.tags_of(path);
                    let start_x = rect.x + 28.0;
                    let cy = y + h * 0.5;
                    for (t_idx, tag) in FinderTags::ALL.iter().enumerate() {
                        let cx = start_x + t_idx as f32 * 20.0;
                        let rgba = tag.color();
                        let hovered = menu.hovered == Some(idx) && menu.hovered_tag == Some(t_idx);
                        if active.contains(*tag) || hovered {
                            ctx.canvas.circle(
                                Vec2::new(cx, cy),
                                7.5,
                                if active.contains(*tag) {
                                    ctx.theme.text
                                } else {
                                    ctx.theme.muted
                                },
                            );
                        }
                        ctx.canvas.circle(
                            Vec2::new(cx, cy),
                            5.5,
                            Color::rgba(rgba[0], rgba[1], rgba[2], rgba[3]),
                        );
                    }
                    // Clear-tags button at index 7.
                    let clear_x = start_x + 7.0 * 20.0;
                    let clear_rect = Rect::new(clear_x - 6.0, cy - 6.0, 12.0, 12.0);
                    let clear_color = if menu.hovered == Some(idx) && menu.hovered_tag == Some(7) {
                        ctx.theme.danger
                    } else {
                        ctx.theme.muted
                    };
                    Self::draw_codicon_glyph(
                        ctx.canvas,
                        icon_names::CLOSE,
                        clear_rect,
                        clear_color,
                        ctx.scale,
                    );
                }
            }
            y += h;
        }
    }
}

/// The colour git gives a row label in the tree, `None` for a clean one.
fn git_tint(change: GitChange, theme: &Theme) -> Option<Color> {
    match change {
        GitChange::Modified | GitChange::Renamed => Some(theme.warning()),
        GitChange::Added | GitChange::Untracked => Some(theme.success),
        GitChange::Deleted | GitChange::Conflicted => Some(theme.danger),
        GitChange::Ignored => Some(theme.muted.with_alpha(0.7)),
        GitChange::None => None,
    }
}

/// The colour of the right-side git status dot — `None` for clean and ignored rows so only
/// active non-clean states render a dot.
fn git_dot_color(change: GitChange, theme: &Theme) -> Option<Color> {
    match change {
        GitChange::Modified | GitChange::Renamed => Some(theme.warning()),
        GitChange::Added | GitChange::Untracked => Some(theme.success),
        GitChange::Deleted | GitChange::Conflicted => Some(theme.danger),
        GitChange::Ignored | GitChange::None => None,
    }
}

/// The Devicon logo and colour of a file of a language that has one (C# `HexExplorer`'s
/// Devicon glyphs), `None` for any other file, which keeps the plain file glyph.
pub(crate) fn file_logo(path: &Path) -> Option<(char, Color)> {
    let name = file_name_str(path);
    let lower = name.to_ascii_lowercase();
    let (logo, rgb): (&str, [f32; 3]) = match lower.as_str() {
        "cargo.toml" | "cargo.lock" => ("rust", [0.87, 0.65, 0.52]),
        "dockerfile" | "docker-compose.yml" | "docker-compose.yaml" => {
            ("docker", [0.20, 0.58, 0.92])
        }
        ".gitignore" | ".gitattributes" | ".gitmodules" => ("git", [0.94, 0.33, 0.20]),
        "package.json" => ("nodejs", [0.45, 0.73, 0.36]),
        _ => {
            let (_, ext) = file_stem_dotnet(&name);
            match ext.to_ascii_lowercase().as_str() {
                ".rs" => ("rust", [0.87, 0.65, 0.52]),
                ".cs" | ".csx" => ("csharp", [0.69, 0.48, 0.85]),
                ".fs" | ".fsx" => ("fsharp", [0.36, 0.69, 0.82]),
                ".csproj" | ".fsproj" | ".vbproj" | ".sln" | ".slnx" => {
                    ("visualstudio", [0.62, 0.42, 0.87])
                }
                ".py" | ".pyw" => ("python", [0.36, 0.60, 0.85]),
                ".md" | ".markdown" => ("markdown", [0.45, 0.70, 0.88]),
                ".ts" | ".tsx" => ("typescript", [0.29, 0.56, 0.89]),
                ".js" | ".jsx" | ".mjs" | ".cjs" => ("javascript", [0.95, 0.85, 0.30]),
                ".html" | ".htm" => ("html", [0.90, 0.38, 0.22]),
                ".css" => ("css", [0.30, 0.65, 0.95]),
                ".scss" | ".sass" => ("sass", [0.80, 0.40, 0.60]),
                ".yaml" | ".yml" => ("yaml", [0.85, 0.40, 0.45]),
                ".go" => ("go", [0.00, 0.68, 0.85]),
                ".c" | ".h" => ("c", [0.36, 0.55, 0.74]),
                ".cpp" | ".hpp" | ".cc" | ".cxx" => ("cpp", [0.36, 0.55, 0.74]),
                ".java" => ("java", [0.90, 0.45, 0.20]),
                ".kt" | ".kts" => ("kotlin", [0.62, 0.45, 0.90]),
                ".php" => ("php", [0.50, 0.55, 0.80]),
                ".rb" => ("ruby", [0.85, 0.25, 0.25]),
                ".swift" => ("swift", [0.95, 0.45, 0.25]),
                ".lua" => ("lua", [0.30, 0.45, 0.85]),
                ".sh" | ".bash" | ".zsh" => ("bash", [0.54, 0.88, 0.32]),
                ".ps1" | ".psm1" => ("powershell", [0.33, 0.57, 1.00]),
                ".vue" => ("vue", [0.25, 0.72, 0.52]),
                ".svelte" => ("svelte", [0.95, 0.35, 0.20]),
                ".dart" => ("dart", [0.30, 0.70, 0.90]),
                ".sql" | ".sqlite" | ".db" => ("sqlite", [0.35, 0.65, 0.85]),
                _ => return None,
            }
        }
    };
    Some((
        horizon_graphics::devicon_char(logo)?,
        Color::rgba(rgb[0], rgb[1], rgb[2], 1.0),
    ))
}

/// How a file is told apart in a list: the logo of its language with its colour, or without one the tint of its kind.
pub(crate) fn file_look(path: &Path) -> (Option<char>, Option<Color>) {
    match file_logo(path) {
        Some((logo, tint)) => (Some(logo), Some(tint)),
        None => (None, file_tint(path)),
    }
}

/// Icon and tint of the `.hor` documents that have a look of their own, told apart by the whole
/// ending, not the extension. `None` for every other file, a plain `.hor` included.
fn hor_kind(name: &str) -> Option<(&'static str, [f32; 3])> {
    let ends_with = |ending: &str| {
        name.len() >= ending.len()
            && name.as_bytes()[name.len() - ending.len()..].eq_ignore_ascii_case(ending.as_bytes())
    };
    if ends_with(".scene.hor") {
        Some(("layers", [0.30, 0.58, 0.93]))
    } else if ends_with(".prefab.hor") {
        Some(("package", [0.66, 0.47, 0.90]))
    } else if ends_with(".layout.hor") {
        Some(("layout", [0.12, 0.66, 0.62]))
    } else if name.eq_ignore_ascii_case("project.hor") {
        Some(("project", [0.55, 0.59, 0.66]))
    } else {
        None
    }
}

/// The icon of a `.scene.hor`, `.prefab.hor`, `.layout.hor` or `project.hor` document.
pub(crate) fn hor_kind_icon(path: &Path) -> Option<&'static str> {
    // Borrowed, not copied: the toolbar asks on every frame.
    let name = path.file_name()?.to_str()?;
    hor_kind(name).map(|(icon, _)| icon)
}

/// A tint for the files that have no Devicon logo but a kind worth telling apart.
pub(crate) fn file_tint(path: &Path) -> Option<Color> {
    let name = file_name_str(path);
    if let Some((_, [r, g, b])) = hor_kind(&name) {
        return Some(Color::rgba(r, g, b, 1.0));
    }
    let (_, ext) = file_stem_dotnet(&name);
    let rgb = match ext.to_ascii_lowercase().as_str() {
        ".hor" => [0.96, 0.55, 0.25],
        ".toml" | ".ini" | ".cfg" | ".props" | ".targets" => [0.62, 0.65, 0.72],
        ".json" | ".jsonc" => [0.95, 0.80, 0.35],
        ".xml" | ".xaml" | ".axaml" => [0.55, 0.75, 0.55],
        ".png" | ".jpg" | ".jpeg" | ".gif" | ".bmp" | ".webp" | ".ico" | ".svg" => {
            [0.60, 0.80, 0.60]
        }
        ".txt" | ".log" => [0.65, 0.68, 0.72],
        _ => return None,
    };
    Some(Color::rgba(rgb[0], rgb[1], rgb[2], 1.0))
}

/// Map a file path to its Codicon name consistent with `src/theme.rs` and C# `HexExplorer.FileIcon`.
pub(crate) fn file_icon_name(path: &Path) -> &'static str {
    let name = file_name_str(path);
    if let Some((icon, _)) = hor_kind(&name) {
        return icon;
    }
    let (_, ext) = file_stem_dotnet(&name);
    if ext.eq_ignore_ascii_case(".hex-workspace") {
        return "folder-library";
    }
    if name.eq_ignore_ascii_case("skin.hor") {
        return "paintcan";
    }
    if name.eq_ignore_ascii_case("Cargo.toml") || name.eq_ignore_ascii_case("Cargo.lock") {
        return "package";
    }
    match ext.to_ascii_lowercase().as_str() {
        ".rs" | ".cs" | ".fs" | ".vb" | ".ts" | ".tsx" | ".js" | ".jsx" | ".py" | ".go" | ".c"
        | ".cpp" | ".h" | ".hpp" | ".hor" => "file-code",
        ".json" | ".toml" | ".yaml" | ".yml" | ".xml" | ".props" | ".targets" => "json",
        ".md" | ".txt" => "file-text",
        ".sln" | ".slnx" | ".csproj" | ".fsproj" | ".vbproj" => "project",
        ".png" | ".jpg" | ".jpeg" | ".gif" | ".bmp" | ".webp" | ".ico" | ".svg" => "file-media",
        _ => icon_names::FILE,
    }
}

#[cfg(test)]
mod name_tests {
    use super::*;

    #[test]
    fn a_new_name_replaces_the_old_one_and_leaves_its_kind() {
        for (old, new) in [
            ("figure.glb", "hero.glb"),
            ("Main.scene.hor", "hero.scene.hor"),
            ("models", "hero"),
            (".gitignore", "hero"),
        ] {
            let mut edit = InlineEdit::rename(Path::new("game").join(old));
            edit.line.insert("hero");
            assert_eq!(edit.line.text(), new, "{old}");
        }
        let mut edit = InlineEdit::rename(Path::new("game").join("figure.glb"));
        let all = Modifiers { control: true, super_key: true, ..Modifiers::default() };
        assert!(edit.line.key(Key::A, all));
        edit.line.insert("hero.glb");
        assert_eq!(edit.line.text(), "hero.glb");
    }
}

#[cfg(test)]
mod compare_tests {
    use std::fs;

    use super::*;

    #[test]
    fn two_files_of_the_tree_can_be_compared() {
        let folder = std::env::temp_dir().join(format!("hex-tree-compare-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(folder.join("deep")).expect("a folder");
        for name in ["a.txt", "b.txt"] {
            fs::write(folder.join(name), name).expect("a file");
        }
        let mut panel = ExplorerPanel::empty();
        assert!(panel.add_folder(&folder));
        let row = |panel: &ExplorerPanel, name: &str| {
            let is_it = |row: &&TreeRow| row.path.as_deref().and_then(Path::file_name) == Some(name.as_ref());
            panel.workspace.visible_rows().iter().find(is_it).cloned().expect("a row")
        };
        let offered = |panel: &ExplorerPanel, name: &str, selected: &[PathBuf]| {
            let row = row(panel, name);
            let path = row.path.clone().expect("a path");
            let entries = panel.compare_entries(&row, &path, selected);
            let label = |entry| match entry {
                MenuEntry::Item { label, .. } => label,
                _ => String::new(),
            };
            entries.into_iter().map(label).collect::<Vec<_>>()
        };
        assert_eq!(offered(&panel, "a.txt", &[]), ["Select for Compare"]);
        assert!(offered(&panel, "deep", &[]).is_empty());
        let (first, second) = (folder.join("a.txt"), folder.join("b.txt"));
        assert_eq!(offered(&panel, "a.txt", &[first.clone(), second.clone()]), ["Compare Selected"]);
        assert!(offered(&panel, "a.txt", &[first.clone(), folder.join("deep")]).is_empty());
        panel.compares = row(&panel, "a.txt").path;
        assert_eq!(offered(&panel, "a.txt", &[]), ["Select for Compare"]);
        assert_eq!(offered(&panel, "b.txt", &[]), ["Select for Compare", "Compare with Selected"]);
        // A file that is gone isn't offered.
        fs::remove_file(&first).expect("a file");
        assert_eq!(offered(&panel, "b.txt", &[]), ["Select for Compare"]);
        let _ = fs::remove_dir_all(&folder);
    }
}

#[cfg(test)]
mod empty_state_tests {
    use super::*;

    #[test]
    fn the_buttons_come_after_the_words() {
        for height in [120.0, 300.0, 900.0] {
            let viewport = Rect::new(0.0, 70.0, 240.0, height);
            for buttons in 0..=2 {
                let stack = EmptyStack::new(viewport, buttons);
                assert!(stack.icon >= viewport.y);
                assert!(stack.heading >= stack.icon + EMPTY_ICON);
                assert!(stack.description >= stack.heading + EMPTY_HEADING_H);
                assert!(stack.buttons >= stack.description + EMPTY_DESCRIPTION_H);
            }
        }
    }
}

#[cfg(test)]
mod hor_kind_tests {
    use super::*;

    #[test]
    fn scenes_prefabs_layouts_and_the_manifest_look_different() {
        let icon = |name: &str| file_icon_name(Path::new(name));
        assert_eq!(icon("levels/Main.scene.hor"), "layers");
        assert_eq!(icon("coin.Prefab.HOR"), "package");
        assert_eq!(icon("hud.layout.hor"), "layout");
        assert_eq!(icon("project.hor"), "project");
        assert_eq!(icon("theme.hor"), "file-code");
        assert_eq!(hor_kind_icon(Path::new("theme.hor")), None);
        for name in ["a.scene.hor", "a.prefab.hor", "a.layout.hor", "project.hor"] {
            let glyph = hor_kind_icon(Path::new(name)).and_then(icon_char);
            assert!(glyph.is_some(), "{name} has no glyph");
        }
    }
}
