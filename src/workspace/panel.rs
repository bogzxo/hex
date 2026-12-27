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
use horizon_core::{Color, Rect};
use horizon_graphics::Font;
use horizon_input::{Event, InputEvent, Key, Modifiers, MouseButton, Phase, PointerKind, ScrollUnit};
use horizon_ui::settings::LineEdit;
use horizon_ui::{Cursor, EventCtx, Paint, SidebarHeader, Theme, Widget};

use crate::bridge::{ActionQueue, AppAction};
use crate::look::files::kind_of;
use crate::look::parts::{self, Face, Weight};
use crate::look::{Density, FAINT, Icon, Look, OFF, State, control, corner, height, icon, line, space, text};
use crate::theme::icon_names;
use crate::vcs::{GitChange, GitStatus};
use crate::workspace::Workspace;
use crate::workspace::paths::{file_name_str, full_path, paths_same};
use crate::workspace::tags::FinderTags;
use crate::workspace::tree::{ExplorerViewMode, NodeKind, TreeRow};
use crate::workspace::watch::WorkspaceEvent;
use crate::words::counted;

/// How many paths [`ExplorerPanel`] remembers git's word on before it starts over.
const MAX_KNOWN_GIT_CHANGES: usize = 4096;

const HEADER_HEIGHT: f32 = height::HEAD;
const FILTER_HEIGHT: f32 = height::BUTTON + space::NEAR;
const CONFIRM_BAR_HEIGHT: f32 = height::CHIP + height::BUTTON + space::NEAR + space::GAP + space::INNER;
const CONFIRM_BUTTON: f32 = 92.0;
/// Room between the last header button and the panel edge.
const HEADER_PAD_RIGHT: f32 = space::NEAR;
/// Half of a dot in the color of a tag.
const TAG: f32 = 3.5;
const DOUBLE_CLICK_SECS: f64 = 0.5;
const MENU_WIDTH: f32 = 264.0;
const MENU_ROW_HEIGHT: f32 = height::STATUS;
const MENU_SEP_HEIGHT: f32 = 9.0;
const MENU_TAGS_HEIGHT: f32 = 28.0;
const MENU_PAD_Y: f32 = space::NEAR;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HeaderAction {
    /// Everything about the whole tree. It is there while the pointer is in the head.
    More,
    ToggleFilter,
    Add,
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
    OpenBeside(PathBuf),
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
    /// Shows what `files.exclude` leaves out, or hides it again.
    ShowHidden,
    ToggleView,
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
const EMPTY_HEADING_H: f32 = height::CHIP;
const EMPTY_DESCRIPTION_H: f32 = height::CHIP;
const EMPTY_BUTTON_H: f32 = height::BUTTON;
const EMPTY_BUTTON_GAP: f32 = space::NEAR;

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
    folder_requests: Vec<ExplorerFolderRequest>,
    pending_events: Vec<WorkspaceEvent>,
    scroll_y: f32,
    scroll_ease: horizon_ui::motion::ScrollEase,
    hovered_row: Option<usize>,
    hovered_header: Option<HeaderAction>,
    is_over_head: bool,
    hovered_clear_filter: bool,
    hovered_empty_btn: Option<usize>,
    hovered_confirm_btn: Option<usize>,
    filter_focused: bool,
    /// What is typed in the field to search in, with its caret.
    search: LineEdit,
    /// The filter box was asked for with its header button (it also shows while it has text or the keyboard).
    filter_open: bool,
    /// What git says about the files, for the tints and dots of the rows.
    git: Option<GitStatus>,
    /// What `git` said of the rows painted since it was set, by path. Working it out normalizes the
    /// path and makes a key of it, which is too much for every row of every paint.
    git_changes: RefCell<HashMap<PathBuf, (GitChange, Option<[usize; 2]>)>>,
    /// How many errors each file has that has some, and what that is for the rows painted since.
    errors: Vec<(PathBuf, usize)>,
    errors_known: RefCell<HashMap<PathBuf, usize>>,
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
            folder_requests: Vec::new(),
            pending_events: Vec::new(),
            scroll_y: 0.0,
            scroll_ease: horizon_ui::motion::ScrollEase::new(),
            hovered_row: None,
            hovered_header: None,
            is_over_head: false,
            hovered_clear_filter: false,
            hovered_empty_btn: None,
            hovered_confirm_btn: None,
            filter_focused: false,
            search: LineEdit::new(""),
            filter_open: false,
            git: None,
            git_changes: RefCell::default(),
            errors: Vec::new(),
            errors_known: RefCell::default(),
            edit: None,
            menu: None,
            pending_trash: None,
            compares: None,
            drag: None,
            held_files: None,
            last_click: None,
            last_bounds: Rect::ZERO,
            show_row: None,
            row_height: Density::default().row() - line::THIN,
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
        workspace.set_show_hidden(self.workspace.show_hidden());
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

    /// Shows what `files.exclude` leaves out too, or hides it again.
    pub fn set_show_hidden(&mut self, show: bool) {
        self.workspace.set_show_hidden(show);
        self.clamp_scroll(self.tree_viewport(self.last_bounds).height);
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

    /// The files with errors, each with how many it has.
    pub fn set_errors(&mut self, errors: Vec<(PathBuf, usize)>) {
        if self.errors != errors {
            self.errors = errors;
            self.errors_known.get_mut().clear();
        }
    }

    /// How many errors are in a file, or in all files of a folder.
    fn errors_in(&self, path: &Path, is_folder: bool) -> usize {
        if self.errors.is_empty() {
            return 0;
        }
        let mut known = self.errors_known.borrow_mut();
        if let Some(count) = known.get(path) {
            return *count;
        }
        let here = |file: &Path| if is_folder { file.ancestors().any(|above| paths_same(above, path)) } else { paths_same(file, path) };
        let count = self.errors.iter().filter(|(file, _)| here(file)).map(|(_, count)| count).sum();
        known.insert(path.to_path_buf(), count);
        count
    }

    /// What git says about the file or folder at `path`, and how many lines came and went in it.
    fn git_change(&self, path: &Path, is_folder: bool) -> (GitChange, Option<[usize; 2]>) {
        let Some(git) = &self.git else {
            return Default::default();
        };
        let mut known = self.git_changes.borrow_mut();
        if let Some(change) = known.get(path) {
            return *change;
        }
        let change = if is_folder {
            (git.folder_change(path), None)
        } else {
            let state = git.state_of(path);
            (state.change, state.lines)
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
        self.type_search();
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
            self.begin_new(edit);
        } else {
            self.actions.push(AppAction::OpenFolderDialog);
        }
    }

    /// Opens the line for a name in the folder it is for, where it can be seen.
    fn begin_new(&mut self, edit: InlineEdit) {
        self.edit = Some(edit);
        self.filter_focused = false;
        self.menu = None;
        self.show_row = self.new_line().map(|(at, _)| at);
    }

    /// Start inline creation of a new folder in the active target folder.
    pub fn begin_new_folder(&mut self) {
        if let Some(folder) = self.target_folder() {
            self.workspace.expand(&folder);
            let mut edit = InlineEdit::new_folder(folder);
            edit.problem = self
                .workspace
                .validate_name(&edit.folder, edit.line.text(), None, "");
            self.begin_new(edit);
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

    pub fn take_folder_requests(&mut self) -> Vec<ExplorerFolderRequest> {
        std::mem::take(&mut self.folder_requests)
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

    fn header_buttons(&self, bounds: Rect) -> Vec<(HeaderAction, Rect, Icon)> {
        let mut line = self.header_rect(bounds);
        line.width -= HEADER_PAD_RIGHT;
        let mut place = || {
            let place = Rect::new(line.right() - height::BUTTON, line.center().y - height::BUTTON * 0.5, height::BUTTON, height::BUTTON);
            line.width -= height::BUTTON;
            place
        };
        let mut out = Vec::new();
        if !self.workspace.is_empty() {
            out.push((HeaderAction::Add, place(), Icon::Add));
            out.push((HeaderAction::ToggleFilter, place(), Icon::Search));
            if self.is_over_head {
                out.push((HeaderAction::More, place(), Icon::More));
            }
        }
        out.reverse();
        out
    }

    /// The field that files are searched in.
    fn search_field(&self, bounds: Rect) -> Rect {
        let bar = self.filter_rect(bounds);
        let high = self.row_height.min(bar.height);
        Rect::new(bar.x + space::INNER, bar.y, (bar.width - space::INNER * 2.0).max(0.0), high)
    }

    /// The cross that ends the search.
    fn clear_filter_rect(&self, bounds: Rect) -> Option<Rect> {
        if self.filter_height() <= 0.0 {
            return None;
        }
        let field = self.search_field(bounds);
        Some(Rect::new(field.right() - field.height, field.y, field.height, field.height))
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
        let wide = CONFIRM_BUTTON.min((bar.width - space::EDGE * 2.0 - space::NEAR) * 0.5);
        let delete = Rect::new(bar.x + space::EDGE, bar.bottom() - space::GAP - height::BUTTON, wide, height::BUTTON);
        (delete, Rect::new(delete.right() + space::NEAR, delete.y, wide, delete.height))
    }

    fn content_height(&self) -> f32 {
        (self.workspace.visible_rows().len() + usize::from(self.new_line().is_some())) as f32 * self.row_height
    }

    /// Before which row the line stands that the name of a new file or folder is typed in, and how deep. It is the first one of its
    /// folder.
    fn new_line(&self) -> Option<(usize, usize)> {
        let edit = self.edit.as_ref().filter(|edit| edit.kind != InlineEditKind::Rename)?;
        let rows = self.workspace.visible_rows();
        let of_folder = |row: &TreeRow| row.path.as_deref().is_some_and(|path| paths_same(path, &edit.folder));
        // The only folder has no row, and its files begin at the top.
        Some(rows.iter().position(of_folder).map_or((0, 0), |at| (at + 1, rows[at].depth + 1)))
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
        let line = (y / self.row_height) as usize;
        let idx = match self.new_line() {
            Some((at, _)) if line == at => return None,
            Some((at, _)) if line > at => line - 1,
            _ => line,
        };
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

    /// Does what a button of the head is for, which lies at `place`.
    fn run_header_action(&mut self, action: HeaderAction, place: Rect) {
        match action {
            HeaderAction::More => self.open_empty_menu(Vec2::new(place.x, place.bottom() + space::TIGHT)),
            HeaderAction::Add => self.open_add_menu(Vec2::new(place.x, place.bottom() + space::TIGHT)),
            HeaderAction::ToggleFilter => {
                self.filter_open = !self.filter_open;
                self.filter_focused = false;
                if self.filter_open {
                    self.type_search();
                }
                if !self.filter_open && !self.workspace.filter().is_empty() {
                    self.workspace.set_filter("");
                }
                self.menu = None;
            }
        }
    }

    fn refresh_all(&mut self) {
        self.refresh();
        self.actions.push(AppAction::RefreshWorkspace);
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
                    parts.push(counted(text.lines, "line"));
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
                entries.push(menu_item(
                    "Open to the Side",
                    "Ctrl+Enter",
                    "split-horizontal",
                    true,
                    MenuCommand::OpenBeside(path.clone()),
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

    /// What the button with the plus offers.
    fn open_add_menu(&mut self, pos: Vec2) {
        let Some(folder) = self.target_folder() else { return };
        let entries = vec![
            menu_item("New File...", "", "new-file", true, MenuCommand::NewFile(folder.clone())),
            menu_item("New Folder...", "", "new-folder", true, MenuCommand::NewFolder(folder)),
            MenuEntry::Separator,
            menu_item(
                "Add Folder to Workspace...",
                "",
                "root-folder",
                true,
                MenuCommand::Request(ExplorerFolderRequest::AddFolderDialog),
            ),
        ];
        self.menu = Some(ContextMenu { position: pos, entries, hovered: None, hovered_tag: None });
    }

    /// What the row of the only folder would offer, as it has none.
    fn only_folder_entries(&self) -> Vec<MenuEntry> {
        let [only] = self.workspace.folders() else { return Vec::new() };
        let reveal = if cfg!(target_os = "macos") { "Reveal in Finder" } else { "Reveal in File Explorer" };
        let find = ExplorerFolderRequest::FindInFolder { scope: self.workspace.scope_of(only), folder: only.clone() };
        vec![
            MenuEntry::Separator,
            menu_item(
                "Open in Terminal",
                "",
                "terminal",
                true,
                MenuCommand::Request(ExplorerFolderRequest::OpenInTerminal(only.clone())),
            ),
            menu_item("Find in Folder...", "", "search", true, MenuCommand::Request(find)),
            menu_item(
                reveal,
                "",
                "link-external",
                true,
                MenuCommand::Request(ExplorerFolderRequest::Reveal(vec![only.clone()])),
            ),
            menu_item("Copy Path", "", "link", true, MenuCommand::CopyPath(only.clone())),
            menu_item("Properties", "Alt+Enter", "info", true, MenuCommand::Properties(only.clone())),
        ]
    }

    /// The menu of the whole tree, from the head and from the room below the rows.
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
            let (label, icon) =
                if self.workspace.show_hidden() { ("Hide Hidden Files", "eye-closed") } else { ("Show Hidden Files", "eye") };
            entries.push(menu_item(label, "", icon, true, MenuCommand::ShowHidden));
            if self.workspace.solution_tree().is_some() {
                let (label, icon) = match self.workspace.view_mode() {
                    ExplorerViewMode::Solution => ("Show Folders", "files"),
                    ExplorerViewMode::Folders => ("Show Solution", "project"),
                };
                entries.push(menu_item(label, "", icon, true, MenuCommand::ToggleView));
            }
            entries.extend(self.only_folder_entries());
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
                self.actions.push(AppAction::OpenFile(path));
            }
            MenuCommand::OpenBeside(path) => self.actions.push(AppAction::OpenBeside { path, at: None }),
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
                self.begin_new(edit);
            }
            MenuCommand::NewFolder(folder) => {
                self.workspace.expand(&folder);
                let mut edit = InlineEdit::new_folder(folder);
                edit.problem = self
                    .workspace
                    .validate_name(&edit.folder, edit.line.text(), None, "");
                self.begin_new(edit);
            }
            MenuCommand::Cut(paths) => {
                self.workspace.cut_paths(&paths);
                self.push_notice(format!("Cut {}", counted(paths.len(), "item")), false);
            }
            MenuCommand::Copy(paths) => {
                self.workspace.copy_paths(&paths);
                self.push_notice(format!("Copied {}", counted(paths.len(), "item")), false);
            }
            MenuCommand::Paste(folder) => {
                let results = self.workspace.paste_into(&folder);
                let ok_count = results.iter().filter(|r| r.to.is_some()).count();
                let err_msg = results.iter().find_map(|r| r.error.as_deref());
                if let Some(err) = err_msg {
                    self.push_notice(err.to_string(), true);
                } else if ok_count > 0 {
                    self.push_notice(format!("Pasted {}", counted(ok_count, "item")), false);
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
            MenuCommand::Refresh => self.refresh_all(),
            MenuCommand::CollapseAll => {
                self.workspace.collapse_all();
                self.scroll_y = 0.0;
            }
            MenuCommand::ShowHidden => self.actions.push(AppAction::RunCommand("view.toggle_hidden_files".to_owned())),
            MenuCommand::ToggleView => self.set_view_mode(match self.workspace.view_mode() {
                ExplorerViewMode::Folders => ExplorerViewMode::Solution,
                ExplorerViewMode::Solution => ExplorerViewMode::Folders,
            }),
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

    /// The keys go to the search from here on, and what stands there is replaced by the next letter.
    fn type_search(&mut self) {
        self.filter_focused = true;
        self.search = LineEdit::new(self.workspace.filter());
        self.search.select_all();
    }

    /// Shows the files that what was typed fits.
    fn searched(&mut self) {
        self.workspace.set_filter(self.search.text());
        self.scroll_y = 0.0;
    }

    fn handle_tree_key(&mut self, ctx: &mut EventCtx, event: &Event, key: Key) {
        let primary = event.modifiers.primary();
        if primary {
            match key {
                Key::F => {
                    self.type_search();
                    ctx.consume();
                    ctx.redraw();
                    return;
                }
                Key::C => {
                    let paths = self.workspace.selected_paths();
                    if !paths.is_empty() {
                        self.workspace.copy_paths(&paths);
                        self.push_notice(format!("Copied {}", counted(paths.len(), "item")), false);
                    }
                    ctx.consume();
                    ctx.redraw();
                    return;
                }
                Key::X => {
                    let paths = self.workspace.selected_paths();
                    if !paths.is_empty() {
                        self.workspace.cut_paths(&paths);
                        self.push_notice(format!("Cut {}", counted(paths.len(), "item")), false);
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
                        self.actions.push(if event.modifiers.primary() {
                            AppAction::OpenBeside { path, at: None }
                        } else {
                            AppAction::OpenFile(path)
                        });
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
                self.refresh_all();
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

        // Whoever selects several files wants to do something with them and not see each one.
        if event.modifiers.shift {
            self.workspace.select_range(&row.key);
            return;
        }
        if event.modifiers.primary() {
            self.workspace.select_toggle(&row.key);
            return;
        }
        self.workspace.select(&row.key);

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
                self.actions.push(if double_click {
                    AppAction::OpenFile(path)
                } else {
                    AppAction::PreviewFile { path, at: None }
                });
            }
        }
    }

    // -------------------------------------------------------------------------
    // Painting helpers
    // -------------------------------------------------------------------------

    /// The icon of a row that isn't a file.
    fn row_icon(row: &TreeRow) -> Icon {
        match row.kind {
            NodeKind::SolutionRoot => Icon::Files,
            NodeKind::ProjectDependencies => Icon::Layers,
            NodeKind::ProjectReferencesGroup | NodeKind::ProjectReference => Icon::Open,
            NodeKind::SolutionProject | NodeKind::ProjectPackagesGroup | NodeKind::PackageReference => Icon::Package,
            _ => Icon::Group,
        }
    }

    fn paint_header(&self, ctx: &mut Paint<'_>) {
        let header = self.header_rect(ctx.bounds);
        let title = match self.workspace.view_mode() {
            ExplorerViewMode::Folders => "Explorer",
            ExplorerViewMode::Solution => "Solution",
        };

        let buttons = self.header_buttons(ctx.bounds);
        let max_title_right = buttons.first().map_or(header.right(), |(_, place, _)| place.x) - space::INNER;
        SidebarHeader::paint_bar(ctx, header, title, max_title_right);
        for (action, place, icon) in buttons.into_iter().filter(|(action, ..)| *action != HeaderAction::More || ctx.hovered || self.menu.is_some()) {
            let state = State::over(self.hovered_header == Some(action));
            parts::button(ctx.canvas, ctx.font, ctx.theme, place, Face::icon(icon), Weight::Plain, state);
        }
    }

    fn paint_filter(&self, ctx: &mut Paint<'_>) {
        if self.filter_height() <= 0.0 {
            return;
        }
        ctx.canvas.fill_rect(self.filter_rect(ctx.bounds), ctx.theme.surface);
        let (t, font, field) = (ctx.theme, ctx.font, self.search_field(ctx.bounds));
        const HINT: &str = "Search files";
        if self.filter_focused {
            // What is typed is drawn below, with its caret.
            let (typed, _) = parts::search(ctx.canvas, font, t, field, ("", "", true), None);
            parts::ring(ctx.canvas, t, field, corner::FIELD);
            let x = field.x + space::NEAR * 2.0 + icon::USUAL;
            let room = Rect::new(x, typed.y, (typed.right() - x).max(0.0), typed.height);
            parts::typed(ctx.canvas, font, t, room, &self.search, HINT, 0.0);
        } else {
            let over = self.clear_filter_rect(ctx.bounds).filter(|_| self.hovered_clear_filter).map(|close| close.center());
            parts::search(ctx.canvas, font, t, field, (self.workspace.filter(), HINT, true), over);
        }
    }

    fn paint_rows(&self, ctx: &mut Paint<'_>) {
        let vp = self.tree_viewport(ctx.bounds);
        ctx.canvas.fill_rect(vp, ctx.theme.surface);
        let rows = self.workspace.visible_rows();
        if rows.is_empty() {
            let t = ctx.theme;
            let is_searching = !self.workspace.filter().is_empty();
            let (icon, title, says) = match (self.workspace.is_empty(), is_searching) {
                (true, _) => (Icon::Files, "No folder open", "Open one to see its files here."),
                (false, true) => (Icon::Search, "No file has that in its name", "Look for text in files with Ctrl+Shift+F."),
                (false, false) => (Icon::Group, "Nothing in this folder yet", "Begin with a file or a folder."),
            };
            let buttons = if is_searching { Vec::new() } else { self.empty_state_buttons(ctx.bounds) };
            let stack = EmptyStack::new(vp, buttons.len());
            let line = |y: f32, high: f32| Rect::new(vp.x + space::EDGE, y, (vp.width - space::EDGE * 2.0).max(0.0), high);
            let place = line(stack.icon, EMPTY_ICON);
            let sign = Rect::new((place.center().x - EMPTY_ICON * 0.5).round(), place.y, EMPTY_ICON, EMPTY_ICON);
            parts::sign(ctx.canvas, sign, icon, EMPTY_ICON, t.quiet());
            parts::word_in_middle(ctx.canvas, parts::bold(), line(stack.heading, EMPTY_HEADING_H), title, text::NAME, t.ink());
            parts::word_in_middle(ctx.canvas, ctx.font, line(stack.description, EMPTY_DESCRIPTION_H), says, text::SIDE, t.quiet());
            for (at, (place, name)) in buttons.into_iter().enumerate() {
                let weight = if at == 0 { Weight::Main } else { Weight::Filled };
                parts::button(ctx.canvas, ctx.font, t, place, Face::text(name), weight, State::over(self.hovered_empty_btn == Some(at)));
            }
            return;
        }

        ctx.canvas.clipped(vp, |canvas| {
            let first = (self.scroll_y / self.row_height).floor().max(0.0) as usize;
            let visible_count = (vp.height / self.row_height).ceil() as usize + 2;
            let last = first + visible_count;

            let new = self.new_line();
            let mut typed = None;
            for line in first..last {
                let at = Rect::new(vp.x, (vp.y + line as f32 * self.row_height - self.scroll_y).round(), vp.width, self.row_height);
                let idx = match new {
                    Some((new, depth)) if line == new => {
                        typed = self.edit.as_ref().map(|edit| (at, depth, edit));
                        continue;
                    }
                    Some((new, _)) if line > new => line - 1,
                    _ => line,
                };
                let Some(row) = rows.get(idx) else { break };
                match self.edit.as_ref().filter(|edit| edit.kind == InlineEditKind::Rename && edit.target == row.path) {
                    Some(edit) => typed = Some((at, row.depth, edit)),
                    None => self.paint_row(canvas, ctx.font, ctx.theme, at, row, self.hovered_row == Some(idx) && ctx.hovered),
                }
            }
            // What is wrong with the name stands over the row below.
            if let Some((at, depth, edit)) = typed {
                Self::paint_inline_edit(canvas, ctx.font, ctx.theme, at, depth, edit);
            }

            // Where a drag in progress would drop: its folder's row outlined, the paths named at the pointer.
            let drag = self.drag.as_ref().filter(|d| d.active);
            if let Some(folder) = drag.and_then(|drag| drag.drop.as_ref()).or(self.held_files.as_ref())
            {
                let row = rows.iter().position(|row| row.path.as_deref().is_some_and(|path| paths_same(path, folder)));
                // The only folder has no row, and all of the tree is it.
                let target = row.map_or(vp, |row| Rect::new(vp.x, vp.y + row as f32 * self.row_height - self.scroll_y, vp.width, self.row_height));
                let target = Rect::new(target.x + space::NEAR, target.y, target.width - space::NEAR * 2.0, target.height);
                canvas.rounded_rect(target, corner::FIELD, ctx.theme.accent.with_alpha(if row.is_some() { 0.18 } else { 0.05 }));
                canvas.stroke_rect(target, corner::FIELD, line::THIN, ctx.theme.ring());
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
                let wide = ctx.font.measure(&label, text::NAME).x + space::NEAR * 2.0;
                let chip = Rect::new(drag.pos.x + space::EDGE, drag.pos.y + space::GAP, wide, self.row_height);
                parts::plate(canvas, ctx.theme, chip);
                parts::word_in_middle(canvas, ctx.font, chip, &label, text::NAME, ctx.theme.ink());
            }

            // Subtle scrollbar thumb when content overflows.
            let total = self.content_height();
            if total > vp.height && vp.height > 0.0 {
                let ratio = (vp.height / total).clamp(0.08, 1.0);
                let thumb_h = vp.height * ratio;
                let max_scroll = (total - vp.height).max(1.0);
                let thumb_y = vp.y + (self.scroll_y / max_scroll) * (vp.height - thumb_h);
                let thumb = Rect::new(vp.right() - space::NEAR + line::THIN, thumb_y, space::TIGHT - line::THIN, thumb_h);
                canvas.rounded_rect(thumb, line::MARK, ctx.theme.line());
            }
        });
    }

    /// In a row the places of its arrow and its icon, and where the name begins.
    fn places(row: Rect, depth: usize) -> [Rect; 3] {
        let x = row.x + space::NEAR + space::INNER + depth as f32 * space::STEP;
        let arrow = Rect::new(x, row.y, icon::ARROW, row.height);
        let sign = Rect::new(arrow.right() + space::INNER, row.y, icon::USUAL, row.height);
        let end = row.right() - space::NEAR - space::INNER;
        let name = sign.right() + space::INNER;
        [arrow, sign, Rect::new(name, row.y, (end - name).max(0.0), row.height)]
    }

    fn paint_row(&self, canvas: &mut horizon_graphics::Canvas, font: &Font, t: &Theme, at: Rect, row: &TreeRow, is_over: bool) {
        let ground = Rect::new(at.x + space::NEAR, at.y, (at.width - space::NEAR * 2.0).max(0.0), at.height);
        parts::row(canvas, t, ground, row.is_selected, if is_over { 1.0 } else { 0.0 });
        let [arrow, sign, mut room] = Self::places(at, row.depth);
        let is_folder = row.kind.is_folder();
        let ((change, lines), errors) = match row.path.as_deref() {
            Some(path) => (self.git_change(path, is_folder), self.errors_in(path, is_folder)),
            None => Default::default(),
        };
        let strength = match () {
            () if row.is_cut => OFF,
            () if row.is_leftover || change == GitChange::Ignored => FAINT,
            () => 1.0,
        };
        let faded = |ink: Color| ink.with_alpha(ink.a * strength);
        let (ink, quiet) = if row.is_selected { (t.chosen_ink(), t.chosen_ink()) } else { (t.ink(), t.quiet()) };
        if row.has_children {
            parts::fold(canvas, t, arrow, row.is_expanded);
        }
        if row.kind.is_file() {
            let kind = kind_of(row.path.as_deref().unwrap_or_else(|| Path::new(&row.label))).0;
            kind.paint(canvas, sign, icon::USUAL, faded(kind.color(t)));
        } else {
            parts::sign(canvas, sign, Self::row_icon(row), icon::USUAL, faded(quiet));
        }

        let name_font = if row.is_root { parts::bold() } else { font };
        let name = name_font.measure(&row.label, text::NAME).x;
        // An open folder shows it in the rows below.
        let errors = if row.is_expanded { 0 } else { errors };
        let mut end = room;
        let mut say = |canvas: &mut horizon_graphics::Canvas, said: &str, ink: Color, gap: f32| {
            end.width = (parts::word_at_end(canvas, font, end, said, text::SIDE, faded(ink)) - gap - end.x).max(0.0);
        };
        // The name is worth more than how much is new, and an error more than the end of the name.
        let has_room = |said: &str| name + space::GAP + font.measure(said, text::SIDE).x <= room.width;
        if errors > 0 {
            say(canvas, &counted(errors, "error"), t.wrong(), space::INNER);
        } else if let Some([came, went]) = lines.filter(|lines| *lines != [0, 0] && !is_folder) {
            if has_room(&format!("+{came} \u{2212}{went}")) {
                for (count, sign, ink) in [(went, '\u{2212}', t.wrong()), (came, '+', t.go())] {
                    if count > 0 {
                        say(canvas, &format!("{sign}{count}"), ink, space::TIGHT);
                    }
                }
            }
        } else if let Some((said, ink)) = says_git(change, t).filter(|(said, _)| !is_folder && has_room(said)) {
            say(canvas, said, ink, space::INNER);
        } else if is_folder && !row.is_expanded && !matches!(change, GitChange::None | GitChange::Ignored) {
            // Something in a folded folder is new.
            canvas.circle(Vec2::new(end.right() - control::DOT, at.center().y), control::DOT, faded(t.held()));
            end.width = (end.width - space::GAP).max(0.0);
        }
        if let Some(detail) = row.detail.as_deref().filter(|detail| has_room(detail)) {
            end.width = (parts::word_at_end(canvas, font, end, detail, text::SIDE, faded(quiet)) - space::INNER - end.x).max(0.0);
        }
        for rgba in row.tags.colors().into_iter().rev() {
            canvas.circle(Vec2::new(end.right() - TAG, at.center().y), TAG, faded(Color::rgba(rgba[0], rgba[1], rgba[2], rgba[3])));
            end.width = (end.width - TAG * 2.0 - space::HAIR).max(0.0);
        }
        room.width = end.width;
        let ink = if errors > 0 { t.wrong() } else { ink };
        let after = parts::word(canvas, name_font, room, &row.label, text::NAME, faded(ink)) + space::INNER;
        if let Some(count) = row.count.filter(|count| *count > 0) {
            let rest = Rect::new(after, room.y, (room.right() - after).max(0.0), room.height);
            let said = count.to_string();
            if font.measure(&said, text::NAME).x <= rest.width {
                parts::word(canvas, font, rest, &said, text::NAME, faded(quiet));
            }
        }
    }

    fn paint_inline_edit(canvas: &mut horizon_graphics::Canvas, font: &Font, t: &Theme, row: Rect, depth: usize, edit: &InlineEdit) {
        let x = Self::places(row, depth)[1].x;
        let place = Rect::new(x, row.y, (row.right() - x - space::NEAR).max(0.0), row.height);
        parts::field(canvas, t, place, true, State::Rest);
        let line = if edit.problem.is_some() { t.wrong() } else { t.accent };
        canvas.stroke_rect(place, corner::FIELD, line::THIN, line);
        let room = Rect::new(place.x + space::NEAR, place.y, (place.width - space::NEAR * 2.0).max(0.0), place.height);
        parts::typed(canvas, font, t, room, &edit.line, "Name", 0.0);
        if let Some(problem) = &edit.problem {
            let below = Rect::new(place.x, place.bottom() + line::MARK, place.width, place.height);
            parts::plate(canvas, t, below);
            let room = Rect::new(below.x + space::NEAR, below.y, (below.width - space::NEAR * 2.0).max(0.0), below.height);
            parts::word(canvas, font, room, problem, text::SIDE, t.wrong());
        }
    }

    fn paint_confirm_bar(&self, ctx: &mut Paint<'_>) {
        let (Some(path), Some(bar)) = (&self.pending_trash, self.confirm_rect(ctx.bounds)) else {
            return;
        };
        let t = ctx.theme;
        ctx.canvas.fill_rect(bar, t.field());
        parts::rule(ctx.canvas, t, bar.x, bar.y, bar.width);
        let place = if self.workspace.system_trash() { "Recycle Bin" } else { "trash" };
        let said = format!("Delete {}? It goes in the {place}.", file_name_str(path));
        let words = Rect::new(bar.x + space::EDGE, bar.y + space::NEAR, (bar.width - space::EDGE * 2.0).max(0.0), height::CHIP);
        parts::word(ctx.canvas, ctx.font, words, &said, text::NAME, t.ink());
        let (delete, cancel) = self.confirm_buttons(bar);
        for (at, place, name) in [(0, delete, "Delete"), (1, cancel, "Cancel")] {
            let state = State::over(self.hovered_confirm_btn == Some(at));
            parts::button(ctx.canvas, ctx.font, t, place, Face::text(name), Weight::Filled, state);
        }
    }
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
            HeaderAction::More => "Collapse, refresh and what else there is for the whole tree",
            HeaderAction::ToggleFilter => "Search for a file by its name",
            HeaderAction::Add => "New file or folder",
        })
    }

    fn theme_changed(&mut self, theme: &Theme) {
        self.row_height = theme.rows().list;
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
                    self.search.insert(text);
                    self.searched();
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
                    self.search.insert(text.trim());
                    self.searched();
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
                            (self.filter_open, self.filter_focused) = (false, false);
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
                        _ if self.search.key(*key, event.modifiers) => {
                            if self.search.text() != self.workspace.filter() {
                                self.searched();
                            }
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
                        self.is_over_head = self.header_rect(ctx.bounds).contains(pos);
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

                        if let Some((action, place, _)) = self
                            .header_buttons(ctx.bounds)
                            .into_iter()
                            .find(|(_, r, _)| r.contains(pos))
                        {
                            self.filter_focused = false;
                            self.run_header_action(action, place);
                            ctx.consume();
                            ctx.redraw();
                            return;
                        }

                        if self
                            .clear_filter_rect(ctx.bounds)
                            .is_some_and(|r| r.contains(pos))
                        {
                            self.workspace.set_filter("");
                            (self.filter_open, self.filter_focused) = (false, false);
                            self.scroll_y = 0.0;
                            ctx.consume();
                            ctx.redraw();
                            return;
                        }

                        if self.filter_rect(ctx.bounds).contains(pos) {
                            self.type_search();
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
        let t = ctx.theme;
        parts::plate(ctx.canvas, t, rect);
        let mut y = rect.y + MENU_PAD_Y;

        for (idx, entry) in menu.entries.iter().enumerate() {
            let h = entry.height();
            let row_rect = Rect::new(rect.x + space::NEAR, y, rect.width - space::NEAR * 2.0, h);
            match entry {
                MenuEntry::Separator => {
                    parts::rule(ctx.canvas, t, row_rect.x + space::INNER, (y + h * 0.5).floor(), row_rect.width - space::INNER * 2.0);
                }
                MenuEntry::Item {
                    label,
                    shortcut,
                    icon,
                    enabled,
                    ..
                } => {
                    let is_over = *enabled && menu.hovered == Some(idx);
                    parts::row(ctx.canvas, t, row_rect, is_over, 0.0);
                    let strength = if *enabled { 1.0 } else { OFF };
                    let faded = |ink: Color| if is_over { t.chosen_ink() } else { ink.with_alpha(ink.a * strength) };
                    let sign = Rect::new(row_rect.x + space::INNER, y, icon::USUAL, h);
                    parts::codicon(ctx.canvas, sign, icon, icon::USUAL, faded(t.quiet()));
                    let x = sign.right() + space::INNER;
                    let words = Rect::new(x, y, (row_rect.right() - space::INNER - x).max(0.0), h);
                    let end = if shortcut.is_empty() {
                        words.right()
                    } else {
                        parts::word_at_end(ctx.canvas, ctx.font, words, shortcut, text::SIDE, faded(t.quiet())) - space::INNER
                    };
                    parts::word(ctx.canvas, ctx.font, Rect::new(x, y, (end - x).max(0.0), h), label, text::NAME, faded(t.ink()));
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
                                if active.contains(*tag) { t.ink() } else { t.quiet() },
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
                        t.wrong()
                    } else {
                        t.quiet()
                    };
                    parts::sign(ctx.canvas, clear_rect, Icon::Close, icon::ARROW, clear_color);
                }
            }
            y += h;
        }
    }
}

/// What the row of a file says about git where no lines can be counted.
fn says_git(change: GitChange, t: &Theme) -> Option<(&'static str, Color)> {
    match change {
        GitChange::Added | GitChange::Untracked => Some(("new", t.go())),
        GitChange::Modified => Some(("changed", t.held())),
        GitChange::Renamed => Some(("renamed", t.held())),
        GitChange::Deleted => Some(("deleted", t.wrong())),
        GitChange::Conflicted => Some(("conflict", t.wrong())),
        GitChange::Ignored | GitChange::None => None,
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
mod hidden_tests {
    use std::fs;

    use super::*;

    #[test]
    fn what_hex_and_git_keep_for_themselves_shows_on_demand() {
        let folder = std::env::temp_dir().join(format!("hex-tree-hidden-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        for name in [".git", ".hex", "scripts"] {
            fs::create_dir_all(folder.join(name)).expect("a folder");
        }
        fs::write(folder.join(".gitignore"), "target").expect("a file");
        let mut panel = ExplorerPanel::empty();
        assert!(panel.add_folder(&folder));
        let names = |panel: &ExplorerPanel| {
            let rows = panel.workspace.visible_rows().iter().filter_map(|row| row.path.as_deref());
            let inside = rows.filter(|path| path.parent().is_some_and(|parent| paths_same(parent, &folder)));
            inside.filter_map(|path| path.file_name()?.to_str().map(str::to_owned)).collect::<Vec<_>>()
        };
        assert_eq!(names(&panel), ["scripts", ".gitignore"]);
        panel.set_show_hidden(true);
        assert_eq!(names(&panel), [".git", ".hex", "scripts", ".gitignore"]);
        // Another folder in the same window is shown the same way.
        panel.set_workspace(Workspace::default());
        assert!(panel.workspace.show_hidden());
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
