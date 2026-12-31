//! The Explorer, the files of a project as a tree: with what Git says of them, a search by name, new names where they stand, and
//! files that are dragged from one folder to another. It is a [`View`] of Horizon UI, and [`Explorer`] is what it shows.

mod menus;
mod rows;

use std::cell::RefCell;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use glam::Vec2;
use horizon_core::Rect;
use horizon_input::{Key, Modifiers};
use horizon_ui::controls::Tool;
use horizon_ui::lists::{Landing, LinePart, Taken};
use horizon_ui::look::parts::Variant;
use horizon_ui::look::Icon;
use horizon_ui::menus::MenuEntries;
use horizon_ui::view::{Asks, Field, Parts, Rows, Said, Spot, View, ViewModel};
use horizon_ui::{Action, EmptyState, EventCtx};

use self::rows::{Facts, Lines, NewLine};
use crate::bridge::{ActionQueue, AppAction};
use crate::vcs::GitStatus;
use crate::words::counted;
use crate::workspace::paths::{file_name_str, full_path, path_key, paths_same};
use crate::workspace::tags::FinderTags;
use crate::workspace::tree::{ExplorerViewMode, NodeKind, TreeRow};
use crate::workspace::watch::WorkspaceEvent;
use crate::workspace::{Selection, Workspace};

pub use self::menus::MenuCommand;

// The parts of the view.
const HEAD: &str = "head";
const FILTER: &str = "filter";
const LIST: &str = "files";
const EMPTY: &str = "empty";
const TRASH: &str = "trash";

// Its buttons.
const MORE: &str = "more";
const SEARCH: &str = "search";
const ADD: &str = "add";
const DELETE: &str = "delete";
const CANCEL: &str = "cancel";

/// How many lines go past with each move of files that are held at an edge of the tree.
const PAST: f32 = 0.5;

/// The view of the files of a project.
pub type ExplorerPanel = View<Explorer>;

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
/// What a name is typed for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Naming {
    NewFile,
    NewFolder,
    Rename,
}

/// A name that is typed where the file stands, or will stand.
#[derive(Debug, Clone)]
struct InlineEdit {
    kind: Naming,
    folder: PathBuf,
    target: Option<PathBuf>,
    default_extension: String,
    problem: Option<String>,
}

/// What a press did, which isn't meant when it turns out to be a drag.
struct Press {
    before: Selection,
    /// A folder that it opened or closed.
    toggled: Option<String>,
}

/// What the Explorer shows and does, bound to a [`Workspace`]. The host drains its [`AppAction`]s with [`Self::take_actions`].
#[derive(Default)]
pub struct Explorer {
    workspace: Workspace,
    actions: ActionQueue,
    folder_requests: Vec<ExplorerFolderRequest>,
    pending_events: Vec<WorkspaceEvent>,
    /// The field to search in was asked for with its button. It also shows while there is text in it.
    filter_open: bool,
    /// What Git and the language servers say of the files.
    facts: Rc<Facts>,
    /// The rows as lines, made anew when something in them is another one.
    lines: RefCell<Rc<Lines>>,
    edit: Option<InlineEdit>,
    pending_trash: Option<PathBuf>,
    /// The file another one can be compared with.
    compares: Option<PathBuf>,
    /// The row that the keyboard is on, by its key.
    at: Option<String>,
    /// What was selected when another row was chosen, until the next frame.
    before: Option<Selection>,
    press: Option<Press>,
    /// The files that go with the pointer.
    dragged: Vec<PathBuf>,
    /// The folder that files from another program would be copied into, while they are held over it.
    held_files: Option<PathBuf>,
    status_notice: Option<(String, bool)>,
    asks: Asks,
}

impl Explorer {
    pub fn workspace(&self) -> &Workspace {
        &self.workspace
    }

    pub fn workspace_mut(&mut self) -> &mut Workspace {
        &mut self.workspace
    }

    /// Replace the bound workspace, and forget what was begun in the one before.
    pub fn set_workspace(&mut self, mut workspace: Workspace) {
        // The user's `files.exclude` outlives a workspace switch.
        if let Some(globs) = self.workspace.files_exclude() {
            workspace.set_files_exclude(globs);
        }
        workspace.set_show_hidden(self.workspace.show_hidden());
        let roots = workspace.folders().to_vec();
        *self = Self {
            workspace,
            filter_open: self.filter_open,
            facts: Rc::clone(&self.facts),
            compares: self.compares.take(),
            pending_events: vec![WorkspaceEvent::WorkspaceSwitched { roots }],
            ..Self::default()
        };
        self.asks.top(LIST);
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
    /// Applies the `files.exclude` globs to the tree and the change watcher, keeping expansion, selection and scroll. This is the
    /// one hook for the host to call when that preference changes (and once at startup). Returns `false` when the globs were
    /// already applied.
    pub fn set_files_exclude<I, S>(&mut self, patterns: I) -> bool
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        self.workspace.set_files_exclude(patterns)
    }

    /// Shows what `files.exclude` leaves out too, or hides it again.
    pub fn set_show_hidden(&mut self, show: bool) {
        self.workspace.set_show_hidden(show);
    }

    /// Refresh project/solution metadata and visible tree rows, preserving expansion and selection.
    pub fn refresh(&mut self) {
        self.workspace.refresh();
        self.pending_events.extend(self.workspace.take_events());
    }

    /// The tree again, and all that Hex knows about the folder.
    fn refresh_all(&mut self) {
        self.refresh();
        self.actions.push(AppAction::RefreshWorkspace);
    }

    /// Mark open files that currently have unsaved editor buffers so external change
    /// notifications carry `unsaved: true` and do not prompt silent clobbering.
    pub fn set_unsaved_files(&mut self, paths: impl IntoIterator<Item = PathBuf>) {
        self.workspace.set_unsaved_files(paths);
    }

    /// Immediately poll expanded directories and project/solution manifests
    /// (e.g. when the window regains focus).
    pub fn check_changes_now(&mut self) -> Vec<WorkspaceEvent> {
        let mut events = std::mem::take(&mut self.pending_events);
        events.extend(self.workspace.check_changes_now());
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
        self.asks.top(LIST);
    }

    /// Expand ancestors for `path`, select it, and scroll it into view.
    pub fn reveal_path(&mut self, path: &Path) -> bool {
        let Some(row) = self.workspace.reveal_path(path) else { return false };
        self.at = Some(self.workspace.visible_rows()[row].key.clone());
        self.asks.reveal_around(LIST);
        true
    }

    /// What git says about the files now (`None` outside a repository).
    pub fn set_git_status(&mut self, status: Option<GitStatus>) {
        self.facts = Rc::new(self.facts.with_git(status));
    }

    /// The files with errors, each with how many it has.
    pub fn set_errors(&mut self, errors: Vec<(PathBuf, usize)>) {
        if *self.facts.errors() != errors {
            self.facts = Rc::new(self.facts.with_errors(errors));
        }
    }

    /// Path of the currently selected Explorer row, if any.
    #[must_use]
    pub fn selected_file_path(&self) -> Option<PathBuf> {
        self.workspace.visible_rows().get(self.row_at()?)?.path.clone()
    }

    /// Moves the Explorer selection by `delta` rows and returns the newly selected path.
    pub fn step_selection(&mut self, delta: isize) -> Option<PathBuf> {
        let last = self.workspace.visible_rows().len().checked_sub(1)?;
        let next = self.row_at().unwrap_or(0).saturating_add_signed(delta).min(last);
        let row = self.workspace.visible_rows()[next].clone();
        self.select(&row.key);
        self.asks.reveal(LIST);
        row.path
    }

    /// Opens the field to search in, with what stands there to be typed over.
    pub fn focus_filter(&mut self) {
        self.filter_open = true;
        self.asks.keyboard(FILTER);
    }

    /// Start inline creation of a new file in the active target folder.
    pub fn begin_new_file(&mut self) {
        self.begin_new_here(Naming::NewFile);
    }

    /// Start inline creation of a new folder in the active target folder.
    pub fn begin_new_folder(&mut self) {
        self.begin_new_here(Naming::NewFolder);
    }

    fn begin_new_here(&mut self, kind: Naming) {
        match self.target_folder() {
            Some(folder) => self.begin_new(kind, folder),
            None => self.actions.push(AppAction::OpenFolderDialog),
        }
    }

    /// Opens a line for a name in the folder it is for, where it can be seen.
    fn begin_new(&mut self, kind: Naming, folder: PathBuf) {
        self.workspace.expand(&folder);
        let default_extension = if kind == Naming::NewFile { self.workspace.guess_extension(&folder) } else { String::new() };
        let name = if kind == Naming::NewFile { format!("new{default_extension}") } else { "new folder".to_owned() };
        self.edit = Some(InlineEdit { kind, folder, target: None, default_extension, problem: None });
        self.check_name(&name);
        let at = self.new_line().map_or(0, |new| new.at);
        self.asks.write(LIST, at, LinePart::File, name, "Name");
        self.asks.reveal_around(LIST);
    }

    /// Start inline rename on `path` (refuses workspace roots).
    pub fn begin_rename(&mut self, path: &Path) {
        let full = full_path(path);
        let is_root = |root: &PathBuf| paths_same(root, &full);
        let Some(row) = self.row_of(&full).filter(|_| !self.workspace.folders().iter().any(is_root)) else { return };
        let folder = full.parent().map_or_else(|| PathBuf::from("."), Path::to_path_buf);
        let name = file_name_str(&full);
        let part = if full.is_dir() { LinePart::Name } else { LinePart::File };
        self.edit = Some(InlineEdit { kind: Naming::Rename, folder, target: Some(full), default_extension: String::new(), problem: None });
        self.asks.write(LIST, row, part, name, "Name");
    }

    /// Drain queued [`AppAction`]s emitted by user gestures.
    pub fn take_actions(&mut self) -> Vec<AppAction> {
        self.actions.drain().collect()
    }

    pub fn take_folder_requests(&mut self) -> Vec<ExplorerFolderRequest> {
        std::mem::take(&mut self.folder_requests)
    }

    /// Whether one of these three has something to give. It is asked with a shared borrow: a mutable one builds the view
    /// again and asks for a frame, so a window that borrows it so with every frame never comes to rest.
    pub fn has_news(&self) -> bool {
        !(self.actions.is_empty() && self.folder_requests.is_empty() && self.pending_events.is_empty()) || self.workspace.has_events()
    }

    /// Last inline status notice `(message, is_error)`, if any.
    pub fn status_notice(&self) -> Option<&(String, bool)> {
        self.status_notice.as_ref()
    }

    // --- Rows and lines ---

    /// The rows as the list shows them. Whoever changes the workspace gives it other rows, so this is quick while nothing happened.
    fn lines(&self) -> Rc<Lines> {
        let mut lines = self.lines.borrow_mut();
        let new = self.new_line();
        if !lines.is_of(self.workspace.shared_rows(), self.workspace.selected(), &self.facts, new.as_ref()) {
            let (rows, selected) = (Arc::clone(self.workspace.shared_rows()), Arc::clone(self.workspace.selected()));
            *lines = Rc::new(Lines::new(rows, selected, Rc::clone(&self.facts), new));
        }
        Rc::clone(&lines)
    }

    /// Where the name of a new file or folder is typed. It is the first line of its folder.
    fn new_line(&self) -> Option<NewLine> {
        let edit = self.edit.as_ref().filter(|edit| edit.kind != Naming::Rename)?;
        // The only folder has no row, and its files begin at the top.
        let (at, depth) = self.row_of(&edit.folder).map_or((0, 0), |at| (at + 1, self.workspace.visible_rows()[at].depth + 1));
        Some(NewLine { at, depth, is_folder: edit.kind == Naming::NewFolder })
    }

    /// The row of a file or a folder.
    fn row_of(&self, path: &Path) -> Option<usize> {
        let key = path_key(&full_path(path));
        self.workspace.visible_rows().iter().position(|row| row.key == key)
    }

    /// The row that the keyboard is on, or the first one that is selected.
    fn row_at(&self) -> Option<usize> {
        let (rows, selected) = (self.workspace.visible_rows(), self.workspace.selected());
        let at = self.at.as_ref().and_then(|at| rows.iter().position(|row| row.key == *at));
        // Another one was selected from elsewhere.
        at.filter(|at| selected.is_empty() || selected.contains(&rows[*at].key))
            .or_else(|| rows.iter().position(|row| selected.contains(&row.key)))
            .or(at)
    }

    fn row(&self, line: usize) -> Option<TreeRow> {
        self.lines().row(line).cloned()
    }

    fn select(&mut self, key: &str) {
        self.workspace.select(key);
        self.at = Some(key.to_owned());
    }

    /// The line of a folder, or all of the list for one without a line.
    fn landing(&self, folder: &Path) -> Landing {
        self.row_of(folder).map_or(Landing::All, |row| Landing::Line(self.lines().line_of(row)))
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
    // --- What is done with files ---

    fn push_notice(&mut self, text: impl Into<String>, is_error: bool) {
        let msg = text.into();
        self.status_notice = Some((msg.clone(), is_error));
        self.actions.push(AppAction::StatusMessage {
            text: msg,
            is_error,
        });
    }
    /// Marks the folder that files held over the window would be copied into.
    pub fn set_held_files(&mut self, folder: Option<PathBuf>) {
        self.held_files = folder;
    }

    #[cfg(test)]
    pub(crate) fn held_files(&self) -> Option<&Path> {
        self.held_files.as_deref()
    }

    /// Files from another program were copied into `folder`.
    pub fn files_arrived(&mut self, results: &[crate::workspace::TransferResult], folder: &Path) {
        self.workspace.note_transfer(results, folder, false, false);
        self.say_transfer(results, folder, true);
    }

    /// Gives the file the name that was typed, or makes it.
    fn name_it(&mut self, typed: &str) {
        let Some(edit) = self.edit.take() else {
            return;
        };
        let typed = typed.trim().to_string();
        if typed.is_empty() {
            return;
        }
        let outcome = match edit.kind {
            Naming::NewFile => self
                .workspace
                .create_named_file(&edit.folder, &typed, &edit.default_extension)
                .map(|path| {
                    self.actions.push(AppAction::OpenFile(path.clone()));
                    format!("Created '{}'", file_name_str(&path))
                }),
            Naming::NewFolder => self
                .workspace
                .create_named_dir(&edit.folder, &typed)
                .map(|path| format!("Created folder '{}'", file_name_str(&path))),
            Naming::Rename => {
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
    /// Says what is wrong with a name as soon as it is typed.
    fn check_name(&mut self, typed: &str) {
        let Some(edit) = self.edit.as_mut() else { return };
        edit.problem = self.workspace.validate_name(&edit.folder, typed, edit.target.as_deref(), &edit.default_extension);
    }

    /// Asks before a file goes. Its button has the keyboard, so that Enter answers.
    fn ask_to_delete(&mut self, path: PathBuf) {
        self.pending_trash = Some(path);
        self.asks.keyboard(TRASH);
    }

    fn keep_it(&mut self) {
        self.pending_trash = None;
        self.asks.keyboard(LIST);
    }

    fn confirm_trash(&mut self) {
        let Some(path) = self.pending_trash.take() else {
            return;
        };
        let name = file_name_str(&path);
        match self.workspace.delete_to_trash(&path) {
            Ok(record) if record.in_system_trash() => {
                self.push_notice(format!("Moved {name} to the Recycle Bin"), false);
            }
            Ok(_) => self.push_notice(format!("Moved {name} to the trash"), false),
            Err(err) => self.push_notice(format!("Can't delete {name}: {err}"), true),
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

    /// Add a folder to the workspace, its files in the Explorer from now on. Says why when it
    /// cannot (no such folder, already in). Returns `true` when added; the resulting
    /// `WorkspaceSwitched` event comes out of [`Self::take_events`].
    pub fn add_folder(&mut self, folder: &Path) -> bool {
        if !folder.is_dir() {
            self.push_notice(format!("Folder not found: {}", folder.display()), true);
            return false;
        }
        if !self.workspace.add_folder(folder) {
            self.push_notice(
                format!("{} is already in the workspace", folder.display()),
                false,
            );
            return false;
        }
        self.refresh();
        let count = self.workspace.folders().len();
        self.push_notice(
            format!(
                "Added {}. The workspace has {count} folder{}.",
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
                self.push_notice(format!("Workspace saved as {}", saved.display()), false);
                Some(saved)
            }
            Err(err) => {
                self.push_notice(format!("Can't save the workspace: {err}"), true);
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
                .map(|e| format!("Can't copy {}: {e}", file_name_str(&r.from)))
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
            format!("Copied {name} to {into}")
        } else {
            format!("Moved {name} to {into}")
        };
        self.push_notice(said, false);
    }
    fn does(&mut self, command: MenuCommand, ctx: &mut EventCtx) {
        match command {
            MenuCommand::Open(path) => {
                self.actions.push(AppAction::OpenFile(path));
            }
            MenuCommand::OpenBeside(path) => self.actions.push(AppAction::OpenBeside { path, at: None }),
            MenuCommand::NewFile(folder) => self.begin_new(Naming::NewFile, folder),
            MenuCommand::NewFolder(folder) => self.begin_new(Naming::NewFolder, folder),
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
            MenuCommand::RequestTrash(path) => self.ask_to_delete(path),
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
                self.push_notice(format!("Selected {} for comparison", file_name_str(&path)), false);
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
                self.asks.top(LIST);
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
            Err(err) => self.push_notice(format!("Can't undo: {err}"), true),
        }
    }
    // --- What somebody does with the view ---

    fn close_filter(&mut self) {
        self.filter_open = false;
        self.workspace.set_filter("");
        self.asks.keyboard(LIST);
    }

    fn press_head(&mut self, id: &str) {
        match id {
            SEARCH if self.filter_open => self.close_filter(),
            SEARCH => self.focus_filter(),
            id => {
                let at = self.head_tools().iter().position(|tool| tool.id == id);
                self.asks.menu(HEAD, at.unwrap_or(0));
            }
        }
    }

    fn head_tools(&self) -> Vec<Tool> {
        if self.workspace.is_empty() {
            return Vec::new();
        }
        let tool = |id, icon, tip| Tool::new(id, "").with_icon(Some(icon)).with_tip(tip);
        vec![
            tool(MORE, Icon::MORE, "More Actions").shy(),
            tool(SEARCH, Icon::SEARCH, "Search Files by Name"),
            tool(ADD, Icon::ADD, "New File or Folder"),
        ]
    }

    /// What it says without a row.
    fn nothing(&self) -> EmptyState {
        if self.workspace.is_empty() {
            return EmptyState::new("files", "No folder open", "Open a folder to see its files").with_button("Open Folder");
        }
        if !self.workspace.filter().is_empty() {
            return EmptyState::new("search", "No matching files", "Ctrl+Shift+F searches file contents");
        }
        let says = EmptyState::new("group", "Empty folder", "Create a file or a folder");
        says.with_button("New File").with_button("New Folder")
    }

    /// A row was chosen with the pointer or taken with Enter.
    fn take(&mut self, line: usize, how: Taken) {
        let Some(row) = self.row(line) else { return };
        // Whoever selects several files wants to do something with them and not see each one.
        match how {
            Taken::UpTo => {
                self.at = Some(row.key.clone());
                return self.workspace.select_range(&row.key);
            }
            Taken::Also => {
                self.at = Some(row.key.clone());
                return self.workspace.select_toggle(&row.key);
            }
            Taken::Pressed | Taken::Twice => {
                let before = self.before.take().unwrap_or_else(|| self.workspace.selection());
                self.press = Some(Press { before, toggled: None });
            }
            Taken::Entered | Taken::Beside => {}
        }
        self.select(&row.key);
        if row.has_children && !row.kind.is_file() {
            return self.toggle(&row.key);
        }
        let is_shown = row.kind.is_file() || row.kind == NodeKind::ProjectReference;
        let Some(path) = row.path else { return };
        match how {
            Taken::Beside => self.actions.push(AppAction::OpenBeside { path, at: None }),
            Taken::Entered => self.actions.push(AppAction::OpenFile(path)),
            Taken::Twice if is_shown => self.actions.push(AppAction::OpenFile(path)),
            Taken::Pressed if is_shown => self.actions.push(AppAction::PreviewFile { path, at: None }),
            _ => {}
        }
    }

    fn toggle(&mut self, key: &str) {
        self.workspace.toggle_row(key);
        if let Some(press) = &mut self.press {
            press.toggled = Some(key.to_owned());
        }
    }

    /// What goes with the pointer when a row is dragged: it alone, or all that are selected with it. A folder of the workspace
    /// stays where it is.
    fn carried(&self, line: usize) -> Vec<PathBuf> {
        let Some(row) = self.row(line).filter(|row| !row.is_root) else { return Vec::new() };
        let Some(path) = row.path else { return Vec::new() };
        let mut paths = if self.workspace.selected().contains(&row.key) { self.workspace.selected_paths() } else { vec![path] };
        paths.retain(|path| !self.workspace.folders().iter().any(|root| paths_same(root, path)));
        paths
    }

    /// The press was the beginning of a drag, so what it did wasn't meant.
    fn lift(&mut self, line: usize) {
        if let (Some(press), Some(row)) = (self.press.take(), self.row(line)) {
            if let Some(key) = press.toggled {
                self.workspace.toggle_row(&key);
            }
            if press.before.has_with_others(&row.key) {
                self.workspace.set_selection(press.before);
            }
        }
        self.dragged = self.carried(line);
    }

    fn drop_folder(&self, over: Option<usize>) -> Option<PathBuf> {
        let over = over.and_then(|line| self.row(line)?.path);
        self.workspace.drop_target(&self.dragged, over.as_deref())
    }

    /// The keys of the tree besides those that every list has.
    fn tree_key(&mut self, key: Key, mods: Modifiers, ctx: &mut EventCtx) -> bool {
        let row = self.row_at().and_then(|at| self.workspace.visible_rows().get(at).cloned());
        if mods.primary() {
            let paths = self.workspace.selected_paths();
            match key {
                Key::C if !paths.is_empty() => self.does(MenuCommand::Copy(paths), ctx),
                Key::X if !paths.is_empty() => self.does(MenuCommand::Cut(paths), ctx),
                Key::V => {
                    if let Some(folder) = self.target_folder() {
                        self.does(MenuCommand::Paste(folder), ctx);
                    }
                }
                Key::Z => self.run_undo(),
                Key::C | Key::X => {}
                _ => return false,
            }
            return true;
        }
        let path = row.as_ref().and_then(|row| row.path.clone());
        let own = path.clone().filter(|_| row.is_some_and(|row| !row.is_root));
        match key {
            Key::Space if !mods.alt && path.is_some() => {
                self.actions.push(AppAction::RunCommand("explorer.quicklook".to_owned()));
            }
            Key::Enter | Key::KeypadEnter if mods.alt => {
                if let Some(path) = path {
                    self.show_properties(&path);
                }
            }
            Key::F2 => {
                if let Some(path) = own {
                    self.begin_rename(&path);
                }
            }
            Key::Delete => {
                if let Some(path) = own {
                    self.ask_to_delete(path);
                }
            }
            Key::F5 => self.refresh_all(),
            Key::Escape if self.pending_trash.is_some() => self.keep_it(),
            Key::Escape if !self.workspace.filter().is_empty() => self.close_filter(),
            _ => return false,
        }
        true
    }
}

impl ViewModel for Explorer {
    type Pick = MenuCommand;

    fn build(&self, parts: &mut Parts) {
        let title = match self.workspace.view_mode() {
            ExplorerViewMode::Folders => "Explorer",
            ExplorerViewMode::Solution => "Solution",
        };
        parts.head(HEAD, title, self.head_tools());
        let filter = self.workspace.filter();
        if self.filter_open || !filter.is_empty() {
            parts.field(FILTER, Field { hint: "Search files", is_search: true, ..Field::new(filter) });
        }
        let lines = self.lines();
        if lines.is_empty() {
            let says = self.nothing();
            parts.own(EMPTY, None, EmptyState::default, |shown| {
                if shown.title != says.title {
                    *shown = says;
                }
            });
        } else {
            let chosen = self.row_at().map(|row| lines.line_of(row));
            let held = self.held_files.as_deref().map(|folder| self.landing(folder));
            let wrong = self.edit.as_ref().and_then(|edit| edit.problem.clone());
            parts.list(LIST, Rows::new(lines).chosen(chosen).several().landing(held).wrong(wrong));
        }
        if let Some(path) = &self.pending_trash {
            let place = if self.workspace.system_trash() { "Recycle Bin" } else { "trash" };
            let button = |id, text| Tool::new(id, text).with_variant(Variant::Secondary);
            let says = format!("Delete {}? It is moved to the {place}.", file_name_str(path));
            parts.card(TRASH, says, vec![button(DELETE, "Delete"), button(CANCEL, "Cancel")]);
        }
    }

    fn heard(&mut self, part: &'static str, said: Said, _ctx: &mut EventCtx) {
        match (part, said) {
            (HEAD, Said::Pressed(id)) => self.press_head(&id),
            (FILTER, Said::Typed(text)) => {
                self.workspace.set_filter(&text);
                self.asks.top(LIST);
            }
            (FILTER, Said::Entered) => self.asks.keyboard(LIST),
            (LIST, Said::Chose(Some(line))) => {
                if let Some(row) = self.row(line) {
                    self.before = Some(self.workspace.selection());
                    self.select(&row.key);
                }
            }
            (LIST, Said::Took(line, how)) => self.take(line, how),
            (LIST, Said::Switched(line)) => {
                if let Some(row) = self.row(line) {
                    self.press = None;
                    self.select(&row.key);
                    self.toggle(&row.key);
                }
            }
            (LIST, Said::Writing(name)) => self.check_name(&name),
            (LIST, Said::Wrote(_, name)) => self.name_it(&name),
            (LIST, Said::GaveUp) => self.edit = None,
            (LIST, Said::Lifted(line)) => self.lift(line),
            (LIST, Said::Dropped { over, copies, .. }) => {
                if let Some(folder) = self.drop_folder(over) {
                    let paths = std::mem::take(&mut self.dragged);
                    self.drop_paths(&paths, &folder, copies);
                }
            }
            (EMPTY, Said::Own(Action::Selected(0))) => self.begin_new_file(),
            (EMPTY, Said::Own(Action::Selected(_))) => self.begin_new_folder(),
            (TRASH, Said::Pressed(id)) => {
                if id == DELETE {
                    self.confirm_trash();
                }
                self.keep_it();
            }
            _ => {}
        }
    }

    fn asks(&mut self) -> &mut Asks {
        &mut self.asks
    }

    fn key(&mut self, spot: Spot, key: Key, mods: Modifiers, ctx: &mut EventCtx) -> bool {
        if key == Key::F && mods.primary() && !self.workspace.is_empty() {
            self.focus_filter();
            return true;
        }
        match spot {
            Spot::List(_) => self.tree_key(key, mods, ctx),
            Spot::Field(_) if key == Key::Escape => {
                // One that is empty already leaves the key to whoever has something to close.
                let has_text = !self.workspace.filter().is_empty();
                self.close_filter();
                has_text
            }
            Spot::Bar(TRASH) if key == Key::Escape => {
                self.keep_it();
                true
            }
            _ => false,
        }
    }

    fn carries(&self, _list: &'static str, line: usize) -> Option<String> {
        match self.carried(line).as_slice() {
            [] => None,
            [one] => Some(file_name_str(one)),
            many => Some(counted(many.len(), "item")),
        }
    }

    fn lands(&self, _list: &'static str, over: Option<usize>, _copies: bool) -> Option<Landing> {
        Some(self.landing(&self.drop_folder(over)?))
    }

    fn menu(&self, part: &'static str, at: Option<usize>) -> MenuEntries<MenuCommand> {
        match (part, at) {
            (LIST, Some(line)) => self.row(line).map_or_else(MenuEntries::new, |row| self.row_entries(&row)),
            (LIST | EMPTY, None) => self.tree_entries(),
            (HEAD, Some(at)) => match self.head_tools().get(at).map(|tool| tool.id.as_str()) {
                Some(MORE) => self.tree_entries(),
                Some(ADD) => self.add_entries(),
                _ => MenuEntries::new(),
            },
            _ => MenuEntries::new(),
        }
    }

    fn picked(&mut self, pick: MenuCommand, ctx: &mut EventCtx) {
        self.does(pick, ctx);
    }

    fn passed(&mut self, _ctx: &mut EventCtx, dt: f32) -> bool {
        self.before = None;
        let rows = Arc::clone(self.workspace.shared_rows());
        let events = self.workspace.poll_changes(f64::from(dt));
        let is_new = !events.is_empty() || !Arc::ptr_eq(&rows, self.workspace.shared_rows());
        self.pending_events.extend(events);
        is_new
    }
}

/// The folder that files from another program would be copied into at `pos`, `None` beside the rows and where nothing would move.
/// With `scrolls` they are still held, and the rows go past at the edge of the tree.
pub fn folder_at(panel: &mut ExplorerPanel, bounds: Rect, pos: Vec2, files: &[PathBuf], scrolls: bool) -> Option<PathBuf> {
    if scrolls {
        panel.scroll_at_edge(bounds, LIST, pos, PAST);
    }
    let is_beside = || panel.place_of(bounds, Spot::Own(EMPTY)).is_none_or(|empty| !empty.contains(pos));
    let line = match panel.line_under(bounds, LIST, pos) {
        Some(line) => line,
        None if is_beside() => return None,
        None => None,
    };
    let over = line.and_then(|line| Explorer::row(panel, line)?.path);
    panel.workspace.drop_target(files, over.as_deref())
}

/// Where the row of `path` is in the window.
#[cfg(test)]
pub(crate) fn place_of(panel: &ExplorerPanel, bounds: Rect, path: &Path) -> Option<Vec2> {
    let line = panel.lines().line_of(panel.row_of(path)?);
    let place = panel.list(LIST)?.place(panel.place_of(bounds, Spot::List(LIST))?, line);
    Some(Vec2::new(place.x + 34.0, place.center().y))
}

/// Whether the tree shows its first row.
#[cfg(test)]
pub(crate) fn is_at_its_top(panel: &ExplorerPanel, bounds: Rect) -> bool {
    let area = panel.place_of(bounds, Spot::List(LIST)).expect("the tree has rows");
    panel.list(LIST).is_some_and(|list| list.place(area, 0).y == area.y)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use horizon_graphics::Canvas;
    use horizon_input::{InputEvent, InputState, MouseButton};
    use horizon_layout::{Fill, Style};
    use horizon_ui::{Ui, WidgetId};

    use super::*;

    const BOUNDS: Rect = Rect::new(0.0, 0.0, 300.0, 600.0);

    #[test]
    fn what_hex_and_git_keep_for_themselves_shows_on_demand() {
        let folder = std::env::temp_dir().join(format!("hex-tree-hidden-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        for name in [".git", ".hex", "scripts"] {
            fs::create_dir_all(folder.join(name)).expect("a folder");
        }
        fs::write(folder.join(".gitignore"), "target").expect("a file");
        let mut panel = Explorer::default();
        assert!(panel.add_folder(&folder));
        let names = |panel: &Explorer| {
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
    /// A window with the tree of a folder of its own.
    struct Shown {
        folder: PathBuf,
        ui: Ui,
        id: WidgetId,
        input: InputState,
        time: f64,
    }

    impl Drop for Shown {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.folder);
        }
    }

    impl Shown {
        fn new(name: &str, folders: &[&str], files: &[&str]) -> Self {
            let folder = std::env::temp_dir().join(format!("hex-tree-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&folder);
            fs::create_dir_all(&folder).expect("a folder");
            for name in folders {
                fs::create_dir_all(folder.join(name)).expect("a folder");
            }
            for name in files {
                fs::write(folder.join(name), name).expect("a file");
            }
            let mut ui = Ui::new();
            let id = ui.add(ExplorerPanel::default());
            ui.set_style(id, Style { fill: Fill::Both, ..Style::default() });
            ui.set_focus(Some(id));
            let mut shown = Self { folder, ui, id, input: InputState::default(), time: 0.0 };
            let folder = shown.folder.clone();
            assert!(shown.panel().add_folder(&folder));
            shown.after(InputEvent::moved(Vec2::ZERO));
            shown
        }

        fn panel(&mut self) -> &mut ExplorerPanel {
            self.ui.get_mut(self.id).expect("the tree")
        }

        fn after(&mut self, event: InputEvent) {
            self.time += 1.0;
            self.input.push_at(self.time, event);
            self.ui.update(&self.input, BOUNDS, 0.02);
            self.input.end_frame();
            self.ui.draw(&mut Canvas::new(), 1.0);
        }

        fn key(&mut self, key: Key) {
            self.after(InputEvent::key(key, true));
            self.after(InputEvent::key(key, false));
        }

        fn row(&mut self, name: &str) -> Vec2 {
            let path = self.folder.join(name);
            place_of(self.panel(), BOUNDS, &path).expect("a row")
        }

        fn button(&mut self, is_down: bool, at: Vec2) {
            self.after(InputEvent::mouse(MouseButton::Left, is_down, at));
        }

        fn click(&mut self, name: &str) {
            let at = self.row(name);
            self.after(InputEvent::moved(at));
            self.button(true, at);
            self.button(false, at);
        }

        fn selected(&mut self) -> Vec<String> {
            self.panel().workspace.selected_paths().iter().map(|path| file_name_str(path)).collect()
        }

        fn has(&self, name: &str) -> bool {
            self.folder.join(name).exists()
        }
    }

    #[test]
    fn several_files_go_with_the_pointer_and_a_folder_that_is_dragged_stays_as_it_was() {
        let mut shown = Shown::new("drag", &["deep"], &["a.txt", "b.txt", "c.txt"]);
        shown.click("a.txt");
        shown.input.modifiers = Modifiers { shift: true, ..Modifiers::default() };
        shown.click("b.txt");
        shown.input.modifiers = Modifiers::default();
        assert_eq!(shown.selected(), ["a.txt", "b.txt"]);
        // The press on one of them chooses it alone, and what follows shows that both were meant.
        let (from, to) = (shown.row("b.txt"), shown.row("deep"));
        shown.after(InputEvent::moved(from));
        shown.button(true, from);
        assert_eq!(shown.selected(), ["b.txt"]);
        shown.after(InputEvent::moved(from + Vec2::new(0.0, 8.0)));
        assert_eq!(shown.selected(), ["a.txt", "b.txt"]);
        shown.after(InputEvent::moved(to));
        shown.button(false, to);
        assert!(shown.has("deep/a.txt") && shown.has("deep/b.txt") && shown.has("c.txt"));
        assert!(!shown.has("a.txt") && !shown.has("b.txt"));

        // The press on a folder opens it, and a drag of it doesn't. Beside the tree nothing lands.
        let is_open = |shown: &mut Shown| shown.panel().workspace.visible_rows().iter().any(|row| row.is_expanded);
        if is_open(&mut shown) {
            shown.click("deep");
        }
        let from = shown.row("deep");
        shown.after(InputEvent::moved(from));
        shown.button(true, from);
        assert!(is_open(&mut shown));
        shown.after(InputEvent::moved(Vec2::new(500.0, 20.0)));
        assert!(!is_open(&mut shown));
        shown.button(false, Vec2::new(500.0, 20.0));
        assert!(shown.has("deep/a.txt"));
    }

    #[test]
    fn a_name_is_typed_where_the_file_stands_and_a_wrong_one_is_not_taken() {
        let mut shown = Shown::new("names", &[], &["figure.glb", "taken.glb"]);
        shown.click("figure.glb");
        shown.key(Key::F2);
        for letter in ["t", "a", "k", "e", "n"] {
            shown.after(InputEvent::Text(letter.to_owned()));
        }
        // Its kind stayed, and there is one with that name.
        assert!(shown.panel().edit.as_ref().is_some_and(|edit| edit.problem.is_some()));
        shown.key(Key::Enter);
        assert!(shown.panel().edit.is_some() && shown.has("figure.glb"));
        shown.after(InputEvent::Text("2".to_owned()));
        shown.key(Key::Enter);
        assert!(shown.panel().edit.is_none() && shown.has("taken2.glb") && !shown.has("figure.glb"));

        shown.panel().begin_new_folder();
        shown.after(InputEvent::moved(Vec2::ZERO));
        shown.after(InputEvent::Text("models".to_owned()));
        shown.key(Key::Enter);
        assert!(shown.has("models"));
        shown.panel().begin_new_file();
        shown.after(InputEvent::moved(Vec2::ZERO));
        shown.key(Key::Escape);
        assert!(shown.panel().edit.is_none());
    }

    #[test]
    fn deleting_asks_first_and_both_answers_have_a_key() {
        let mut shown = Shown::new("delete", &[], &["a.txt"]);
        shown.click("a.txt");
        shown.key(Key::Delete);
        assert!(shown.panel().pending_trash.is_some());
        shown.key(Key::Escape);
        assert!(shown.panel().pending_trash.is_none() && shown.has("a.txt"));
        shown.key(Key::Delete);
        shown.key(Key::Right);
        shown.key(Key::Enter);
        assert!(shown.panel().pending_trash.is_none() && shown.has("a.txt"), "the second button keeps it");
        assert!(matches!(shown.panel().spot(), Some(Spot::List(_))), "the keys are for the tree again");
    }

    #[test]
    fn with_shift_the_arrow_keys_select_as_well() {
        let mut shown = Shown::new("keys", &[], &["a.txt", "b.txt", "c.txt"]);
        shown.click("a.txt");
        shown.input.modifiers = Modifiers { shift: true, ..Modifiers::default() };
        shown.key(Key::Down);
        shown.key(Key::Down);
        assert_eq!(shown.selected(), ["a.txt", "b.txt", "c.txt"]);
        shown.key(Key::Up);
        assert_eq!(shown.selected(), ["a.txt", "b.txt"]);
        shown.input.modifiers = Modifiers::default();
        shown.key(Key::Down);
        assert_eq!(shown.selected(), ["c.txt"]);
    }
}
