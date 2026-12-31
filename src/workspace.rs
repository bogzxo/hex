//! Hex workspace/project loader and file explorer model.
//!
//! Ported from C# `Hex.Core.HexWorkspace`, `Hex.Core.WorkspacePaths`,
//! `Hex.Core.HexRunTarget`, `Hex.Core.HexTrash`, `Hex.Core.HexFileFacts`,
//! `Hex.Core.Projects.DotnetSolutions`, `DotnetSolutionTree`, and
//! `Hex.Dawn.HexExplorer`.
//!
//! Defaults are cheap and side-effect-free. All filesystem mutations are
//! explicitly user-triggered and reversible (trash + undo stack).

pub(crate) mod disk;
mod facts;
mod filter;
mod format;
mod ops;
mod panel;
pub(crate) mod paths;
pub(crate) mod quicklook;
mod solution;
mod tags;
mod tree;
mod watch;
mod xml;

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use horizon_hidl::Value;

pub use facts::{
    FileFacts, ImageFacts, TextFacts, analyze_text_bytes, format_size, format_size_exact,
    looks_like_text, parse_image_header, read_file_facts, read_image_facts, read_text_facts,
};
pub use format::{DEFAULT_CONFIGURATION, RunTarget, RunTargetKind, WORKSPACE_EXTENSION};
pub use ops::{
    FileClipboard, TransferResult, TrashRecord, UndoEntry, guess_extension, is_leftover,
};
pub use panel::{Explorer, ExplorerFolderRequest, ExplorerPanel, MenuCommand, folder_at};
#[cfg(test)]
pub(crate) use panel::{is_at_its_top, place_of};
pub use quicklook::{QUICKLOOK_HEIGHT, QUICKLOOK_WIDTH, QuickLookView};
pub use solution::{
    CargoPackageInfo, SolutionFolder, SolutionPackage, SolutionProject, SolutionProjectFile,
    SolutionTree, build_target_in, is_sdk_project, only_solution_in, project_of, projects_in,
    projects_under, read_cargo_manifest, read_project, solution_matters, solutions_in,
};
pub use tags::FinderTags;
pub use tree::{ExplorerViewMode, NodeKind, TreeRow};
pub use watch::{
    DEFAULT_POLL_INTERVAL_SECS, DEFAULT_SETTLE_SECS, MAX_WATCHED_DIRS, WorkspaceEvent,
    WorkspaceWatcher, is_project_or_manifest,
};

use filter::{EntryFilter, Visibility};
use format::{WorkspaceDocument, normalize_folder, parse_workspace_hidl, write_workspace_hidl};
use ops::{
    copy_on_disk, move_on_disk, move_to_trash, parse_typed_segments, recycle_on_system,
    restore_from_trash,
};
pub(crate) use ops::transfer_paths;
pub(crate) use paths::{full_path, is_same_entry, paths_same};
use paths::{
    file_name_str, file_stem_dotnet, folder_name, free_name, is_fs_root,
    is_hex_workspace_file, is_project_file, is_solution_file, is_under, may_pass, name_problem, path_key,
    to_forward_slashes, trim_trailing_sep,
};
use tree::{TreeBuildContext, build_visible_rows};

/// The rows that are selected and the one that a range begins at.
#[derive(Debug, Clone, Default)]
pub struct Selection {
    keys: Arc<BTreeSet<String>>,
    anchor: Option<String>,
}

impl Selection {
    /// Whether a row is one of several.
    pub fn has_with_others(&self, key: &str) -> bool {
        self.keys.len() > 1 && self.keys.contains(key)
    }
}

/// Complete workspace state, project/solution metadata, explorer tree, clipboard, and undo stack.
#[derive(Debug, Clone)]
pub struct Workspace {
    /// Path where this workspace is saved (`.hex-workspace`), if any.
    file_path: Option<PathBuf>,
    /// Workspace root folders in the order they were added.
    folders: Vec<PathBuf>,
    /// Expanded filesystem paths (normalized key -> original path).
    expanded_paths: BTreeMap<String, PathBuf>,
    /// Expanded virtual solution-tree node keys (`sln:root:...`, `sln:folder/...`, etc.).
    expanded_virtual: BTreeSet<String>,
    /// Files currently recorded as open in the workspace.
    open_files: Vec<PathBuf>,
    /// Debugger watch expressions saved with the workspace.
    watches: Vec<String>,
    /// Active F5 / Run target.
    run_target: Option<RunTarget>,
    /// Opaque terminal session HIDL object preserved across `.hex-workspace` round-trips.
    terminal: Option<Value>,
    /// Persisted view preference (`None` = Solution view when one top-level solution exists).
    solution_view: Option<bool>,
    /// Effective active explorer view mode.
    view_mode: ExplorerViewMode,
    /// Persisted bottom panel visibility preference.
    panel: Option<bool>,
    /// Explicit `.sln` or `.slnx` path configured for this workspace.
    solution_path: Option<PathBuf>,
    /// Cached parsed solution tree for `solution_path` (or discovered sole solution).
    solution_tree: Option<SolutionTree>,
    /// Metadata for a standalone `*.*proj` opened directly.
    standalone_project: Option<SolutionProject>,
    /// Lightweight `Cargo.toml` metadata if the primary folder is a Rust crate/workspace.
    cargo_info: Option<CargoPackageInfo>,
    /// Active build configuration (`"Debug"`, `"Release"`, or solution-defined).
    configuration: String,
    /// Persisted editor face (`dawn`, `engine`, `noon`, etc.).
    face: Option<String>,
    /// Selected launch profile per project (path key -> (project path, profile name)).
    launch_profiles: BTreeMap<String, (PathBuf, String)>,
    /// Finder-style color tags per file or folder (path key -> (path, tags)).
    file_tags: BTreeMap<String, (PathBuf, FinderTags)>,

    // Explorer UI/view state
    selected: Arc<BTreeSet<String>>,
    selection_anchor: Option<String>,
    /// `files.exclude` globs plus optional extra names, shared with the watcher.
    entry_filter: EntryFilter,
    /// The last globs `set_files_exclude` applied (`None` while Hex's usual ones are in effect).
    files_exclude: Option<Vec<String>>,
    compact_folders: bool,
    file_nesting: bool,
    filter: String,
    rows: Arc<Vec<TreeRow>>,
    /// The folders that `rows` are from.
    rows_of: Vec<PathBuf>,
    /// Whether a file or folder couldn't be read for the projects or the rows. The next poll tries again.
    is_unread: bool,
    clipboard: FileClipboard,
    undo_stack: Vec<UndoEntry>,
    last_made_extension: Option<String>,
    /// Whether Delete goes to the operating system's own trash first (the Windows Recycle Bin,
    /// like C# `HexTrash`); Hex's reversible trash folder takes over where that is not possible.
    system_trash: bool,
    dirty: bool,
    watcher: WorkspaceWatcher,
    pending_events: Vec<WorkspaceEvent>,
}

impl Default for Workspace {
    fn default() -> Self {
        Self::empty()
    }
}

impl Workspace {
    /// Create a cheap, side-effect-free empty workspace with no disk access.
    pub fn empty() -> Self {
        Self {
            file_path: None,
            folders: Vec::new(),
            expanded_paths: BTreeMap::new(),
            expanded_virtual: BTreeSet::new(),
            open_files: Vec::new(),
            watches: Vec::new(),
            run_target: None,
            terminal: None,
            solution_view: None,
            view_mode: ExplorerViewMode::Folders,
            panel: None,
            solution_path: None,
            solution_tree: None,
            standalone_project: None,
            cargo_info: None,
            configuration: DEFAULT_CONFIGURATION.to_string(),
            face: None,
            launch_profiles: BTreeMap::new(),
            file_tags: BTreeMap::new(),
            selected: Arc::default(),
            selection_anchor: None,
            entry_filter: EntryFilter::default(),
            files_exclude: None,
            compact_folders: true,
            file_nesting: true,
            filter: String::new(),
            rows: Arc::default(),
            rows_of: Vec::new(),
            is_unread: false,
            clipboard: FileClipboard::new(),
            undo_stack: Vec::new(),
            last_made_extension: None,
            system_trash: cfg!(windows),
            dirty: false,
            watcher: WorkspaceWatcher::new(),
            pending_events: Vec::new(),
        }
    }

    /// Open a real folder, `.hex-workspace`, `.sln`, `.slnx`, or MSBuild `*.*proj` file.
    pub fn open(path: &Path) -> io::Result<Self> {
        let full = full_path(path);
        if !full.exists() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("workspace not found: {}", full.display()),
            ));
        }

        if full.is_dir() {
            let mut ws = Self::empty();
            ws.add_folder(&full);
            ws.detect_projects();
            ws.refresh_tree();
            ws.sync_watcher();
            return Ok(ws);
        }

        if is_hex_workspace_file(&full) {
            return Self::load(&full);
        }

        if is_solution_file(&full) {
            let folder = full.parent().ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("solution has no parent folder: {}", full.display()),
                )
            })?;
            let mut ws = Self::empty();
            ws.add_folder(folder);
            ws.solution_path = Some(full.clone());
            ws.solution_view = Some(true);
            ws.view_mode = ExplorerViewMode::Solution;
            ws.solution_tree = SolutionTree::read(&full, None).ok();
            if let Some(sln) = &ws.solution_tree {
                ws.expanded_virtual
                    .insert(format!("sln:root:{}", path_key(&sln.path)));
                if !sln
                    .configurations
                    .iter()
                    .any(|c| c.eq_ignore_ascii_case(&ws.configuration))
                {
                    if let Some(first) = sln.configurations.first() {
                        ws.configuration = first.clone();
                    }
                }
            }
            ws.refresh_tree();
            ws.sync_watcher();
            return Ok(ws);
        }

        if is_project_file(&full) {
            let folder = full.parent().ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("project has no parent folder: {}", full.display()),
                )
            })?;
            let mut ws = Self::empty();
            ws.add_folder(folder);
            ws.standalone_project = Some(read_project(&full));
            ws.select_path(&full);
            ws.refresh_tree();
            ws.sync_watcher();
            return Ok(ws);
        }

        Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "unsupported workspace '{}'. Expected a folder, .hex-workspace, .sln, .slnx or .*proj",
                full.display()
            ),
        ))
    }

    /// Load a `.hex-workspace` HIDL file from disk.
    pub fn load(path: &Path) -> io::Result<Self> {
        let full = full_path(path);
        let text = fs::read_to_string(&full)?;
        let relative_to = full.parent().unwrap_or_else(|| Path::new("."));
        let mut ws = Self::empty();
        ws.file_path = Some(full.clone());
        ws.read_hidl(&text, relative_to)?;
        ws.detect_projects();
        ws.refresh_tree();
        ws.sync_watcher();
        Ok(ws)
    }

    /// Parse HIDL workspace text into this `Workspace`, resolving paths relative to `relative_to`.
    pub fn read_hidl(&mut self, code: &str, relative_to: &Path) -> io::Result<()> {
        let doc = parse_workspace_hidl(code, relative_to)?;
        self.folders = doc.folders;
        self.expanded_paths = doc.expanded;
        self.open_files = doc.open_files;
        self.watches = doc.watches;
        self.run_target = doc.run_target;
        self.terminal = doc.terminal;
        self.solution_view = doc.solution_view;
        self.panel = doc.panel;
        self.solution_path = doc.solution;
        self.configuration = doc.configuration;
        self.face = doc.face;
        self.launch_profiles = doc.launch_profiles;
        self.file_tags = doc.file_tags;
        self.dirty = false;
        Ok(())
    }

    /// Save this workspace to `path` as a `.hex-workspace` HIDL file.
    pub fn save(&mut self, path: &Path) -> io::Result<()> {
        let full = full_path(path);
        let relative_to = full.parent();
        let text = self.write_hidl(relative_to)?;
        if let Some(parent) = relative_to {
            fs::create_dir_all(parent)?;
        }
        fs::write(&full, text)?;
        self.file_path = Some(full);
        self.dirty = false;
        Ok(())
    }

    /// Save this workspace to `path`, `.hex-workspace` put on the end when it has none (C#
    /// `HexExplorer.SaveWorkspaceAs`). The workspace is then saved there from now on; returns
    /// the file written.
    pub fn save_as(&mut self, path: &Path) -> io::Result<PathBuf> {
        let mut target = path.as_os_str().to_os_string();
        if !target
            .to_string_lossy()
            .to_ascii_lowercase()
            .ends_with(WORKSPACE_EXTENSION)
        {
            target.push(WORKSPACE_EXTENSION);
        }
        let target = PathBuf::from(target);
        self.save(&target)?;
        Ok(self.file_path.clone().unwrap_or(target))
    }

    /// Serialize this workspace as `.hex-workspace` HIDL text.
    pub fn write_hidl(&self, relative_to: Option<&Path>) -> io::Result<String> {
        let doc = WorkspaceDocument {
            folders: self.folders.clone(),
            expanded: self.expanded_paths.clone(),
            open_files: self.open_files.clone(),
            watches: self.watches.clone(),
            run_target: self.run_target.clone(),
            terminal: self.terminal.clone(),
            solution_view: self.solution_view,
            panel: self.panel,
            solution: self.solution_path.clone(),
            configuration: self.configuration.clone(),
            face: self.face.clone(),
            launch_profiles: self.launch_profiles.clone(),
            file_tags: self.file_tags.clone(),
        };
        write_workspace_hidl(&doc, relative_to)
    }

    // -------------------------------------------------------------------------
    // Identity & metadata
    // -------------------------------------------------------------------------

    /// Display name matching C# `HexWorkspace.Name`.
    pub fn name(&self) -> String {
        if let Some(file) = &self.file_path {
            return file_stem_dotnet(&file_name_str(file)).0.to_string();
        }
        match self.folders.as_slice() {
            [] => "no folders".to_string(),
            [only] => folder_name(only),
            _ => "untitled".to_string(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.folders.is_empty()
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    pub fn file_path(&self) -> Option<&Path> {
        self.file_path.as_deref()
    }

    /// Primary workspace folder (the first added folder), convenient for `AppSnapshot`.
    pub fn root(&self) -> Option<&Path> {
        self.folders.first().map(PathBuf::as_path)
    }

    pub fn folders(&self) -> &[PathBuf] {
        &self.folders
    }

    /// Add a root folder if not already present (expands it automatically). Returns `true` if added.
    pub fn add_folder(&mut self, folder: &Path) -> bool {
        let full = normalize_folder(folder);
        if self
            .folders
            .iter()
            .any(|existing| paths_same(existing, &full))
        {
            return false;
        }
        self.folders.push(full.clone());
        self.expanded_paths.insert(path_key(&full), full);
        self.dirty = true;
        self.pending_events.push(WorkspaceEvent::WorkspaceSwitched {
            roots: self.folders.clone(),
        });
        true
    }

    /// Remove a root folder from the workspace. Returns `true` if removed.
    pub fn remove_folder(&mut self, folder: &Path) -> bool {
        let full = normalize_folder(folder);
        let before = self.folders.len();
        self.folders.retain(|existing| !paths_same(existing, &full));
        let removed = self.folders.len() != before;
        if removed {
            self.expanded_paths.remove(&path_key(&full));
            Arc::make_mut(&mut self.selected).remove(&path_key(&full));
            self.dirty = true;
            self.detect_projects();
            self.pending_events.push(WorkspaceEvent::WorkspaceSwitched {
                roots: self.folders.clone(),
            });
            self.sync_watcher();
        }
        removed
    }

    /// The deepest workspace folder containing `path`, if any.
    pub fn folder_of(&self, path: &Path) -> Option<&Path> {
        let full = full_path(path);
        self.folders
            .iter()
            .filter(|folder| is_under(&full, folder))
            .max_by_key(|folder| folder.as_os_str().len())
            .map(PathBuf::as_path)
    }

    /// Forward-slash path relative to its containing workspace folder, or the full path if outside.
    pub fn relative_of(&self, path: &Path) -> String {
        let full = full_path(path);
        for root in &self.folders {
            if is_under(&full, root) && !paths_same(&full, root) {
                if let Some(rel) = paths::relative_from(&full, root) {
                    return to_forward_slashes(&rel);
                }
            }
        }
        to_forward_slashes(&full)
    }

    /// Include scope string for Find in Files (`folder/sub` for multi-root workspaces).
    pub fn scope_of(&self, folder: &Path) -> String {
        let full = full_path(folder);
        for root in &self.folders {
            if !is_under(&full, root) {
                continue;
            }
            if paths_same(&full, root) {
                return String::new();
            }
            if let Some(rel) = paths::relative_from(&full, root) {
                let inside = to_forward_slashes(&rel);
                return if self.folders.len() > 1 {
                    format!("{}/{inside}", folder_name(root))
                } else {
                    inside
                };
            }
        }
        String::new()
    }

    // -------------------------------------------------------------------------
    // Workspace preferences, run target, open files, tags
    // -------------------------------------------------------------------------

    pub fn open_files(&self) -> &[PathBuf] {
        &self.open_files
    }

    pub fn set_open_files(&mut self, files: Vec<PathBuf>) {
        self.open_files = files.into_iter().map(|p| full_path(&p)).collect();
        self.dirty = true;
    }

    pub fn watches(&self) -> &[String] {
        &self.watches
    }

    pub fn set_watches(&mut self, watches: Vec<String>) {
        let mut seen = BTreeSet::new();
        self.watches = watches
            .into_iter()
            .map(|w| w.trim().to_string())
            .filter(|w| !w.is_empty() && seen.insert(w.clone()))
            .collect();
        self.dirty = true;
    }

    pub fn run_target(&self) -> Option<&RunTarget> {
        self.run_target.as_ref()
    }

    pub fn set_run_target(&mut self, target: Option<RunTarget>) {
        self.run_target = target;
        self.dirty = true;
    }

    pub fn configuration(&self) -> &str {
        &self.configuration
    }

    pub fn set_configuration(&mut self, configuration: impl Into<String>) {
        let cfg = configuration.into();
        self.configuration = if cfg.trim().is_empty() {
            DEFAULT_CONFIGURATION.to_string()
        } else {
            cfg
        };
        self.dirty = true;
    }

    pub fn panel(&self) -> Option<bool> {
        self.panel
    }

    pub fn set_panel(&mut self, panel: Option<bool>) {
        self.panel = panel;
        self.dirty = true;
    }

    pub fn face(&self) -> Option<&str> {
        self.face.as_deref()
    }

    pub fn set_face(&mut self, face: Option<String>) {
        self.face = face.filter(|s| !s.is_empty());
        self.dirty = true;
    }

    pub fn launch_profile(&self, project: &Path) -> Option<&str> {
        self.launch_profiles
            .get(&path_key(project))
            .map(|(_, profile)| profile.as_str())
    }

    pub fn set_launch_profile(&mut self, project: &Path, profile: Option<String>) {
        let key = path_key(project);
        match profile.filter(|s| !s.is_empty()) {
            Some(p) => {
                self.launch_profiles.insert(key, (full_path(project), p));
            }
            None => {
                self.launch_profiles.remove(&key);
            }
        }
        self.dirty = true;
    }

    pub fn tags_of(&self, path: &Path) -> FinderTags {
        self.file_tags
            .get(&path_key(path))
            .map(|(_, tags)| *tags)
            .unwrap_or(FinderTags::NONE)
    }

    pub fn set_tags(&mut self, path: &Path, tags: FinderTags) {
        let key = path_key(path);
        if tags.is_empty() {
            self.file_tags.remove(&key);
        } else {
            self.file_tags.insert(key, (full_path(path), tags));
        }
        self.dirty = true;
        self.refresh_tree();
    }

    pub fn toggle_tag(&mut self, path: &Path, tag: FinderTags) -> FinderTags {
        let next = self.tags_of(path).toggle(tag);
        self.set_tags(path, next);
        next
    }

    // -------------------------------------------------------------------------
    // Solution & project metadata
    // -------------------------------------------------------------------------

    pub fn solution_path(&self) -> Option<&Path> {
        self.solution_path.as_deref()
    }

    pub fn solution_tree(&self) -> Option<&SolutionTree> {
        self.solution_tree.as_ref()
    }

    pub fn standalone_project(&self) -> Option<&SolutionProject> {
        self.standalone_project.as_ref()
    }

    pub fn cargo_info(&self) -> Option<&CargoPackageInfo> {
        self.cargo_info.as_ref()
    }

    pub fn available_configurations(&self) -> Vec<String> {
        if let Some(sln) = &self.solution_tree {
            return sln.configurations.clone();
        }
        vec!["Debug".to_string(), "Release".to_string()]
    }

    /// Re-detect solution, standalone project, and `Cargo.toml` metadata for the current folders.
    /// What can't be read just now stays as it was.
    pub fn detect_projects(&mut self) {
        let target_solution = match self.solution_path.clone().filter(|p| p.is_file()) {
            Some(path) => Some(path),
            None => only_solution_in(&self.folders).unwrap_or_else(|_| {
                self.is_unread = true;
                let known = self.solution_tree.as_ref().map(|tree| tree.path.clone());
                known.filter(|path| path.parent().is_some_and(|folder| self.folders.iter().any(|open| open == folder)))
            }),
        };

        if let Some(sln_path) = target_solution {
            let updated = match SolutionTree::read(&sln_path, self.solution_tree.as_ref()) {
                Ok(tree) => Some(tree),
                Err(why) if may_pass(&why) => {
                    self.is_unread = true;
                    self.solution_tree.take().filter(|tree| tree.path == full_path(&sln_path))
                }
                Err(_) => None,
            };
            if let Some(tree) = &updated {
                self.expanded_virtual
                    .insert(format!("sln:root:{}", path_key(&tree.path)));
            }
            self.solution_tree = updated;
            if self.solution_view == Some(true)
                || (self.solution_view.is_none() && self.solution_tree.is_some())
            {
                self.view_mode = ExplorerViewMode::Solution;
            }
        } else {
            self.solution_tree = None;
            if self.solution_view != Some(true) {
                self.view_mode = ExplorerViewMode::Folders;
            }
        }

        let manifest = self.folders.first().map(|dir| dir.join("Cargo.toml")).filter(|p| p.is_file());
        self.cargo_info = manifest.and_then(|path| match read_cargo_manifest(&path) {
            Ok(info) => Some(info),
            Err(why) if may_pass(&why) => {
                self.is_unread = true;
                self.cargo_info.take().filter(|info| info.manifest_path == full_path(&path))
            }
            Err(_) => None,
        });
    }

    /// Explicitly select a `.sln` or `.slnx` solution file for Solution view.
    pub fn set_solution(&mut self, path: Option<&Path>) {
        self.solution_path = path.map(full_path);
        self.dirty = true;
        self.detect_projects();
        self.refresh_tree();
    }

    pub fn view_mode(&self) -> ExplorerViewMode {
        self.view_mode
    }

    pub fn set_view_mode(&mut self, mode: ExplorerViewMode) {
        self.view_mode = mode;
        self.solution_view = Some(mode == ExplorerViewMode::Solution);
        self.dirty = true;
        self.refresh_tree();
    }

    // -------------------------------------------------------------------------
    // Tree state, expansion, selection, filtering
    // -------------------------------------------------------------------------

    /// Cached flattened rows for the explorer sidebar.
    pub fn visible_rows(&self) -> &[TreeRow] {
        &self.rows
    }

    /// The same for somebody who keeps them. They are others as soon as one of them is.
    pub fn shared_rows(&self) -> &Arc<Vec<TreeRow>> {
        &self.rows
    }

    /// The keys of the rows that are selected.
    pub fn selected(&self) -> &Arc<BTreeSet<String>> {
        &self.selected
    }

    /// What is selected, to go back to it with [`Self::set_selection`].
    pub fn selection(&self) -> Selection {
        Selection { keys: Arc::clone(&self.selected), anchor: self.selection_anchor.clone() }
    }

    pub fn set_selection(&mut self, selection: Selection) {
        (self.selected, self.selection_anchor) = (selection.keys, selection.anchor);
    }

    /// Direct child rows of a folder on disk (convenience helper for lazy callers).
    pub fn children_of(&self, path: &Path) -> Vec<TreeRow> {
        let mut temp_expanded = BTreeMap::new();
        let target = full_path(path);
        temp_expanded.insert(path_key(&target), target.clone());
        let ctx = TreeBuildContext {
            folders: std::slice::from_ref(&target),
            solution: None,
            view_mode: ExplorerViewMode::Folders,
            expanded_paths: &temp_expanded,
            expanded_virtual: &self.expanded_virtual,
            file_tags: &self.file_tags,
            entries: Visibility {
                filter: &self.entry_filter,
                roots: &self.folders,
            },
            compact_folders: self.compact_folders,
            file_nesting: self.file_nesting,
            filter: "",
            is_cut: &|p| self.clipboard.is_cut_path(p),
            is_unread: &Cell::default(),
        };
        // The only folder has no row of its own.
        build_visible_rows(&ctx).into_iter().filter(|row| row.depth == 0).collect()
    }

    /// Rebuild the visible row cache from disk and solution state, preserving expansion and selection.
    /// While a folder can't be read, the rows stay as they were.
    pub fn refresh_tree(&mut self) {
        let is_unread = Cell::new(false);
        let ctx = TreeBuildContext {
            folders: &self.folders,
            solution: self.solution_tree.as_ref(),
            view_mode: self.view_mode,
            expanded_paths: &self.expanded_paths,
            expanded_virtual: &self.expanded_virtual,
            file_tags: &self.file_tags,
            entries: Visibility {
                filter: &self.entry_filter,
                roots: &self.folders,
            },
            compact_folders: self.compact_folders,
            file_nesting: self.file_nesting,
            filter: &self.filter,
            is_cut: &|p| self.clipboard.is_cut_path(p),
            is_unread: &is_unread,
        };
        let rows = build_visible_rows(&ctx);
        if is_unread.get() {
            self.is_unread = true;
            if !self.rows.is_empty() && self.rows_of == self.folders {
                return;
            }
        }
        self.rows = Arc::new(rows);
        self.rows_of.clone_from(&self.folders);
    }

    /// Refresh both project/solution metadata and the explorer tree, preserving
    /// expansion and selection, and resyncing the directory/manifest watch baseline.
    pub fn refresh(&mut self) {
        self.detect_projects();
        self.refresh_tree();
        self.sync_watcher();
    }

    /// Record which open files currently have unsaved editor buffers so external
    /// change events mark `unsaved: true` instead of encouraging silent reloads.
    pub fn set_unsaved_files(&mut self, paths: impl IntoIterator<Item = PathBuf>) {
        self.watcher.set_unsaved_files(paths);
    }

    pub fn is_file_unsaved(&self, path: &Path) -> bool {
        self.watcher.is_unsaved(path)
    }

    /// Poll expanded directories and project/solution manifests incrementally.
    /// Does not duplicate `crate::editor::watch` open-file content diffing.
    /// Automatically refreshes solution metadata and explorer rows when changes settle.
    pub fn poll_changes(&mut self, dt: f64) -> Vec<WorkspaceEvent> {
        if !self.watcher.is_due(dt) {
            self.watcher.skip(dt);
            return std::mem::take(&mut self.pending_events);
        }
        let expanded = self.watched_dirs();
        let manifests = self.watched_manifests();
        let mut events = self.watcher.poll(
            dt,
            &expanded,
            &manifests,
            self.file_path.as_deref(),
            &Visibility {
                filter: &self.entry_filter,
                roots: &self.folders,
            },
        );
        self.apply_detected_events(&mut events);
        if std::mem::take(&mut self.is_unread) {
            self.detect_projects();
            self.refresh_tree();
        }
        events
    }

    /// Immediately scan expanded directories and project/solution manifests,
    /// draining all pending changes (e.g. on window focus regain).
    pub fn check_changes_now(&mut self) -> Vec<WorkspaceEvent> {
        let expanded = self.watched_dirs();
        let manifests = self.watched_manifests();
        let mut events = self.watcher.force_poll(
            &expanded,
            &manifests,
            self.file_path.as_deref(),
            &Visibility {
                filter: &self.entry_filter,
                roots: &self.folders,
            },
        );
        self.apply_detected_events(&mut events);
        events
    }

    /// Drain action-originated and watcher-originated workspace events.
    pub fn take_events(&mut self) -> Vec<WorkspaceEvent> {
        std::mem::take(&mut self.pending_events)
    }

    /// Alias for [`Self::reveal_path`] for revealing the active editor file.
    pub fn reveal_active_file(&mut self, path: &Path) -> Option<usize> {
        self.reveal_path(path)
    }

    fn apply_detected_events(&mut self, events: &mut Vec<WorkspaceEvent>) {
        let has_project_change = events
            .iter()
            .any(|e| matches!(e, WorkspaceEvent::ProjectFilesChanged { .. }));
        let has_tree_change = events.iter().any(|e| {
            matches!(
                e,
                WorkspaceEvent::FileCreated { .. }
                    | WorkspaceEvent::FileRemoved { .. }
                    | WorkspaceEvent::PathRenamed { .. }
                    | WorkspaceEvent::ProjectFilesChanged { .. }
                    // Something came into a folded folder or went from it, and its row says how much is in it.
                    | WorkspaceEvent::FileChanged { is_dir: true, .. }
            )
        });
        if has_project_change {
            self.detect_projects();
        }
        if has_tree_change {
            self.refresh_tree();
        }
        if !self.pending_events.is_empty() {
            let mut combined = std::mem::take(&mut self.pending_events);
            combined.append(events);
            *events = combined;
        }
    }

    fn watched_dirs(&self) -> Vec<PathBuf> {
        let mut dirs = self.expanded_paths.clone();
        // The only folder is always open, as it has no row to fold.
        if let [only] = &*self.folders {
            dirs.insert(path_key(only), only.clone());
        }
        // The folder above the last one of a chain in one row is where a change of that one is seen.
        let chains = self.rows.iter().filter(|row| row.kind == NodeKind::Directory && row.label.contains(" / "));
        for above in chains.filter_map(|row| row.path.as_deref()?.parent()) {
            dirs.insert(path_key(above), above.to_path_buf());
        }
        dirs.into_values().collect()
    }

    fn watched_manifests(&self) -> Vec<PathBuf> {
        let mut out = Vec::new();
        if let Some(sln) = &self.solution_path {
            out.push(sln.clone());
        }
        if let Some(tree) = &self.solution_tree {
            if !self
                .solution_path
                .as_ref()
                .is_some_and(|p| paths_same(p, &tree.path))
            {
                out.push(tree.path.clone());
            }
            for project in tree.projects() {
                out.push(project.path.clone());
            }
        }
        if let Some(standalone) = &self.standalone_project {
            out.push(standalone.path.clone());
        }
        if let Some(cargo) = &self.cargo_info {
            out.push(cargo.manifest_path.clone());
        }
        out
    }

    /// What the system is asked to watch for a window at rest, with the files that are open in it.
    pub(crate) fn on_disk(&self, open: &[PathBuf]) -> disk::Shown {
        let files = self.watched_manifests().into_iter().chain(self.file_path.clone()).chain(open.iter().cloned());
        let mut folders = self.watched_dirs();
        folders.truncate(MAX_WATCHED_DIRS);
        disk::Shown { roots: self.folders.clone(), folders, files: files.collect() }
    }

    /// Whether [`take_events`](Self::take_events) has something to give.
    pub fn has_events(&self) -> bool {
        !self.pending_events.is_empty()
    }

    fn sync_watcher(&mut self) {
        let expanded = self.watched_dirs();
        let manifests = self.watched_manifests();
        self.watcher.sync_baseline(
            &expanded,
            &manifests,
            self.file_path.as_deref(),
            &Visibility {
                filter: &self.entry_filter,
                roots: &self.folders,
            },
        );
    }

    fn emit_event(&mut self, event: WorkspaceEvent) {
        self.pending_events.push(event);
    }

    fn emit_project_if_manifest(&mut self, path: &Path) {
        if is_project_or_manifest(path) {
            self.pending_events
                .push(WorkspaceEvent::ProjectFilesChanged {
                    paths: vec![full_path(path)],
                });
        }
    }

    pub fn filter(&self) -> &str {
        &self.filter
    }

    pub fn set_filter(&mut self, filter: impl Into<String>) {
        self.filter = filter.into();
        self.refresh_tree();
    }

    /// Whether the tree has what `files.exclude` leaves out too.
    pub fn show_hidden(&self) -> bool {
        self.entry_filter.show_hidden()
    }

    pub fn set_show_hidden(&mut self, show: bool) {
        if self.entry_filter.show_hidden() != show {
            self.entry_filter.set_show_hidden(show);
            self.apply_entry_filter();
        }
    }

    /// Replaces the `files.exclude` globs the Explorer leaves out (C# `HexSettings.FilesExclude`,
    /// matched with the shared `crate::search::Excludes`). Expansion and selection are kept; the
    /// rows are rebuilt and the watch baseline is re-seeded so entries that appear or disappear
    /// because of the new globs raise no file events. Returns `false` and does nothing when the
    /// globs are the ones already applied.
    pub fn set_files_exclude<I, S>(&mut self, patterns: I) -> bool
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let next: Vec<String> = patterns
            .into_iter()
            .map(|p| p.as_ref().to_owned())
            .collect();
        if self.files_exclude.as_ref() == Some(&next) {
            return false;
        }
        self.entry_filter.set_files_exclude(next.iter());
        self.files_exclude = Some(next);
        self.apply_entry_filter();
        true
    }

    /// The `files.exclude` globs `set_files_exclude` applied, or `None` while Hex's usual ones
    /// are in effect. Lets a replacement workspace inherit them.
    pub fn files_exclude(&self) -> Option<&[String]> {
        self.files_exclude.as_deref()
    }

    /// Rebuilds the rows and the watch baseline after the entry filter changed.
    fn apply_entry_filter(&mut self) {
        self.refresh_tree();
        self.sync_watcher();
    }

    pub fn compact_folders(&self) -> bool {
        self.compact_folders
    }

    pub fn set_compact_folders(&mut self, enabled: bool) {
        if self.compact_folders != enabled {
            self.compact_folders = enabled;
            self.refresh_tree();
        }
    }

    pub fn file_nesting(&self) -> bool {
        self.file_nesting
    }

    pub fn set_file_nesting(&mut self, enabled: bool) {
        if self.file_nesting != enabled {
            self.file_nesting = enabled;
            self.refresh_tree();
        }
    }

    /// Extra lower-case names hidden at any depth, on top of `files.exclude` (empty by default).
    pub fn ignored_names(&self) -> &BTreeSet<String> {
        self.entry_filter.ignored_names()
    }

    pub fn set_ignored_names(&mut self, names: impl IntoIterator<Item = String>) {
        let names = names
            .into_iter()
            .map(|n| n.trim().to_ascii_lowercase())
            .filter(|n| !n.is_empty())
            .collect();
        self.entry_filter.set_ignored_names(names);
        self.apply_entry_filter();
    }

    pub fn is_expanded(&self, path: &Path) -> bool {
        self.expanded_paths.contains_key(&path_key(path))
    }

    pub fn is_key_expanded(&self, key: &str) -> bool {
        self.expanded_paths.contains_key(key) || self.expanded_virtual.contains(key)
    }

    /// Expand a filesystem path (folder or nested-file parent).
    pub fn expand(&mut self, path: &Path) {
        let full = full_path(path);
        self.expanded_paths.insert(path_key(&full), full);
        self.dirty = true;
        self.refresh_tree();
    }

    /// Collapse a filesystem path.
    pub fn collapse(&mut self, path: &Path) {
        self.expanded_paths.remove(&path_key(path));
        self.dirty = true;
        self.refresh_tree();
    }

    /// Set expansion state for a filesystem path.
    pub fn set_expanded(&mut self, path: &Path, expanded: bool) {
        if expanded {
            self.expand(path);
        } else {
            self.collapse(path);
        }
    }

    /// Toggle expansion state for a filesystem path. Returns new expanded state.
    pub fn toggle_expanded(&mut self, path: &Path) -> bool {
        let key = path_key(path);
        let now_expanded = if self.expanded_paths.remove(&key).is_some() {
            false
        } else {
            self.expanded_paths.insert(key, full_path(path));
            true
        };
        self.dirty = true;
        self.refresh_tree();
        now_expanded
    }

    /// Toggle expansion state by [`TreeRow::key`] (handles both real paths and virtual solution nodes).
    pub fn toggle_row(&mut self, key: &str) -> bool {
        let now_expanded = if key.starts_with("sln:") {
            if !self.expanded_virtual.remove(key) {
                self.expanded_virtual.insert(key.to_string());
                true
            } else {
                false
            }
        } else if let Some(row_path) = self
            .rows
            .iter()
            .find(|r| r.key == key)
            .and_then(|r| r.path.clone())
        {
            return self.toggle_expanded(&row_path);
        } else if self.expanded_paths.remove(key).is_some() {
            false
        } else {
            self.expanded_virtual.insert(key.to_string());
            true
        };
        self.refresh_tree();
        now_expanded
    }

    pub fn collapse_all(&mut self) {
        self.expanded_paths.clear();
        self.expanded_virtual.clear();
        for root in &self.folders {
            self.expanded_paths.insert(path_key(root), root.clone());
        }
        if let Some(sln) = &self.solution_tree {
            self.expanded_virtual
                .insert(format!("sln:root:{}", path_key(&sln.path)));
        }
        self.dirty = true;
        self.refresh_tree();
    }

    /// Select a single row by key, clearing prior selection.
    pub fn select(&mut self, key: &str) {
        self.selected = Arc::new(BTreeSet::from([key.to_string()]));
        self.selection_anchor = Some(key.to_string());
    }

    /// Select a single row by filesystem path, clearing prior selection.
    pub fn select_path(&mut self, path: &Path) {
        self.select(&path_key(path));
    }

    /// Toggle a row's selection state without clearing other selected rows (Ctrl/Cmd-click).
    pub fn select_toggle(&mut self, key: &str) {
        let selected = Arc::make_mut(&mut self.selected);
        if !selected.remove(key) {
            selected.insert(key.to_string());
        }
        self.selection_anchor = Some(key.to_string());
    }

    /// Select all currently visible rows between the anchor and `key` (Shift-click).
    pub fn select_range(&mut self, key: &str) {
        let Some(anchor) = self.selection_anchor.clone() else {
            self.select(key);
            return;
        };
        let start = self.rows.iter().position(|r| r.key == anchor);
        let end = self.rows.iter().position(|r| r.key == key);
        match (start, end) {
            (Some(a), Some(b)) => {
                let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
                self.selected = Arc::new(self.rows[lo..=hi].iter().map(|row| row.key.clone()).collect());
            }
            _ => self.select(key),
        }
    }

    pub fn clear_selection(&mut self) {
        self.selected = Arc::default();
        self.selection_anchor = None;
    }

    pub fn primary_selection(&self) -> Option<&Path> {
        let key = self
            .selection_anchor
            .as_deref()
            .filter(|k| self.selected.contains(*k))
            .or_else(|| self.selected.iter().next().map(String::as_str))?;
        self.rows
            .iter()
            .find(|r| r.key == key)
            .and_then(|r| r.path.as_deref())
    }

    pub fn selected_paths(&self) -> Vec<PathBuf> {
        self.rows
            .iter()
            .filter(|r| self.selected.contains(&r.key))
            .filter_map(|r| r.path.clone())
            .collect()
    }

    /// Expand every ancestor leading to `path` and select it in the tree. Returns row index if visible.
    pub fn reveal_path(&mut self, path: &Path) -> Option<usize> {
        let full = full_path(path);
        let root = self.folder_of(&full)?.to_path_buf();

        let mut cursor = full.parent().map(Path::to_path_buf);
        while let Some(dir) = cursor {
            if !is_under(&dir, &root) {
                break;
            }
            self.expanded_paths.insert(path_key(&dir), dir.clone());
            if paths_same(&dir, &root) {
                break;
            }
            cursor = dir.parent().map(Path::to_path_buf);
        }

        if let Some(sln) = &self.solution_tree {
            self.expanded_virtual
                .insert(format!("sln:root:{}", path_key(&sln.path)));
            expand_solution_ancestors(
                &sln.root,
                "sln:folder",
                &full,
                &mut self.expanded_virtual,
                &mut self.expanded_paths,
            );
        }

        let target_key = path_key(&full);
        self.selected = Arc::new(BTreeSet::from([target_key.clone()]));
        self.selection_anchor = Some(target_key.clone());
        if let Some(row) = self.rows.iter().position(|r| r.key == target_key) {
            return Some(row);
        }
        self.refresh_tree();
        self.rows.iter().position(|r| r.key == target_key)
    }

    // -------------------------------------------------------------------------
    // Clipboard
    // -------------------------------------------------------------------------

    pub fn clipboard(&self) -> &FileClipboard {
        &self.clipboard
    }

    pub fn copy_paths(&mut self, paths: &[PathBuf]) {
        self.clipboard.set(paths, false, &self.folders);
        self.refresh_tree();
    }

    pub fn cut_paths(&mut self, paths: &[PathBuf]) {
        self.clipboard.set(paths, true, &self.folders);
        self.refresh_tree();
    }

    pub fn cancel_clipboard(&mut self) {
        self.clipboard.clear();
        self.refresh_tree();
    }

    pub fn can_paste(&self) -> bool {
        self.clipboard.can_paste()
    }

    // -------------------------------------------------------------------------
    // Explicit user-triggered file actions & undo
    // -------------------------------------------------------------------------

    /// Validate a typed name before creating or renaming an entry.
    pub fn validate_name(
        &self,
        folder: &Path,
        typed: &str,
        current: Option<&Path>,
        default_extension: &str,
    ) -> Option<String> {
        name_problem(folder, typed, current, default_extension)
    }

    /// Suggest a default extension for a new file in `folder`.
    pub fn guess_extension(&self, folder: &Path) -> String {
        guess_extension(folder, self.last_made_extension.as_deref())
    }

    /// Create an empty file at `path`, creating missing parent directories.
    pub fn create_file(&mut self, path: &Path) -> io::Result<PathBuf> {
        let full = full_path(path);
        if full.exists() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("'{}' already exists", file_name_str(&full)),
            ));
        }
        if let Some(parent) = full.parent() {
            fs::create_dir_all(parent)?;
            self.expanded_paths
                .insert(path_key(parent), parent.to_path_buf());
        }
        fs::write(&full, b"")?;
        let created_name = file_name_str(&full);
        let (_, ext) = file_stem_dotnet(&created_name);
        if !ext.is_empty() {
            self.last_made_extension = Some(ext.to_ascii_lowercase());
        }
        self.undo_stack
            .push(UndoEntry::CreatedFile { path: full.clone() });
        self.emit_event(WorkspaceEvent::FileCreated {
            path: full.clone(),
            is_dir: false,
        });
        if is_project_or_manifest(&full) {
            self.detect_projects();
            self.emit_project_if_manifest(&full);
        }
        self.select_path(&full);
        self.refresh_tree();
        self.sync_watcher();
        Ok(full)
    }

    /// Create a file relative to `folder` (`"util/tool.rs"` creates intermediate folders),
    /// appending `default_extension` when the last segment has no extension.
    pub fn create_named_file(
        &mut self,
        folder: &Path,
        typed: &str,
        default_extension: &str,
    ) -> io::Result<PathBuf> {
        let mut parts = parse_typed_segments(typed)?;
        if !default_extension.is_empty() {
            let last = parts.len() - 1;
            let (_, ext) = file_stem_dotnet(&parts[last]);
            if ext.is_empty() {
                parts[last].push_str(default_extension);
            }
        }
        let mut target = full_path(folder);
        for part in &parts {
            target.push(part);
        }
        self.create_file(&target)
    }

    /// Create a directory at `path`, expanding it and its parent.
    pub fn create_dir(&mut self, path: &Path) -> io::Result<PathBuf> {
        let full = full_path(path);
        if full.exists() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("'{}' already exists", file_name_str(&full)),
            ));
        }
        fs::create_dir_all(&full)?;
        if let Some(parent) = full.parent() {
            self.expanded_paths
                .insert(path_key(parent), parent.to_path_buf());
        }
        self.expanded_paths.insert(path_key(&full), full.clone());
        self.undo_stack
            .push(UndoEntry::CreatedDir { path: full.clone() });
        self.emit_event(WorkspaceEvent::FileCreated {
            path: full.clone(),
            is_dir: true,
        });
        self.select_path(&full);
        self.refresh_tree();
        self.sync_watcher();
        Ok(full)
    }

    /// Create a named subdirectory inside `folder` (supports nested segments like `"a/b"`).
    pub fn create_named_dir(&mut self, folder: &Path, typed: &str) -> io::Result<PathBuf> {
        let parts = parse_typed_segments(typed)?;
        let mut target = full_path(folder);
        for part in &parts {
            target.push(part);
        }
        self.create_dir(&target)
    }

    /// Rename or move an entry relative to its parent directory (rejects `..` and escaping workspace roots).
    pub fn rename_to(&mut self, path: &Path, typed: &str) -> io::Result<PathBuf> {
        let from = full_path(path);
        let old_name = file_name_str(&from);
        let parts = parse_typed_segments(typed)?;
        let joined = parts.join("/");
        if joined == old_name {
            return Ok(from);
        }
        let parent = from.parent().ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "a root folder can't be renamed")
        })?;
        let mut to = parent.to_path_buf();
        for part in &parts {
            to.push(part);
        }
        let to = full_path(&to);
        if parts.len() > 1 && !self.folders.iter().any(|root| is_under(&to, root)) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("'{joined}' is outside the workspace folders"),
            ));
        }
        self.relocate_internal(&from, &to, true)
    }

    /// Move a file or directory to `to`.
    pub fn move_to(&mut self, from: &Path, to: &Path) -> io::Result<PathBuf> {
        self.relocate_internal(&full_path(from), &full_path(to), false)
    }

    fn relocate_internal(
        &mut self,
        from: &Path,
        to: &Path,
        is_rename: bool,
    ) -> io::Result<PathBuf> {
        if self.folders.iter().any(|root| paths_same(root, from)) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "a workspace folder can't be moved or renamed",
            ));
        }
        move_on_disk(from, to)?;
        let is_dir = to.is_dir();
        self.retarget_metadata(from, to);
        self.undo_stack.push(if is_rename {
            UndoEntry::Renamed {
                from: from.to_path_buf(),
                to: to.to_path_buf(),
            }
        } else {
            UndoEntry::Moved {
                from: from.to_path_buf(),
                to: to.to_path_buf(),
            }
        });
        self.emit_event(WorkspaceEvent::PathRenamed {
            from: from.to_path_buf(),
            to: to.to_path_buf(),
            is_dir,
        });
        if is_project_or_manifest(from) || is_project_or_manifest(to) {
            self.detect_projects();
            let mut paths = vec![full_path(from)];
            if !paths_same(from, to) {
                paths.push(full_path(to));
            }
            self.emit_event(WorkspaceEvent::ProjectFilesChanged { paths });
        }
        self.select_path(to);
        self.refresh_tree();
        self.sync_watcher();
        Ok(to.to_path_buf())
    }

    /// Copy a file or directory to `to` (refusing symlinks and self-nesting).
    pub fn copy_to(&mut self, from: &Path, to: &Path) -> io::Result<PathBuf> {
        let src = full_path(from);
        let dst = full_path(to);
        copy_on_disk(&src, &dst)?;
        self.undo_stack
            .push(UndoEntry::Copied { dest: dst.clone() });
        self.refresh_tree();
        Ok(dst)
    }

    /// Duplicate a file or folder beside itself (`x copy.rs`, `x copy 2.rs`, `.env copy`).
    pub fn duplicate(&mut self, path: &Path) -> io::Result<PathBuf> {
        let full = full_path(path);
        let parent = full.parent().ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "a workspace folder can't be duplicated")
        })?;
        let dest = free_name(parent, &file_name_str(&full));
        let made = self.copy_to(&full, &dest)?;
        self.select_path(&made);
        self.refresh_tree();
        Ok(made)
    }

    /// Paste the internal clipboard (copy or cut) into `folder`.
    pub fn paste_into(&mut self, folder: &Path) -> Vec<TransferResult> {
        let sources = self.clipboard.paths().to_vec();
        let cut = self.clipboard.is_cut();
        self.transfer_into(&sources, folder, cut, true)
    }

    /// Where files and folders dragged would go with the pointer over `over` (a row's path,
    /// `None` for the space under the rows): the folder itself, a file's own folder, else the
    /// workspace's first folder. `None` for a workspace folder dragged, a folder dragged into
    /// itself, or nothing that would move (C# `DawnScene.ExplorerDropAt`).
    pub fn drop_target(&self, dragged: &[PathBuf], over: Option<&Path>) -> Option<PathBuf> {
        if dragged.is_empty() || self.folders.is_empty() {
            return None;
        }
        let folder = match over {
            Some(path) if path.is_dir() => full_path(path),
            Some(path) => path
                .parent()
                .map(full_path)
                .unwrap_or_else(|| self.folders[0].clone()),
            None => self.folders[0].clone(),
        };
        if !folder.is_dir() {
            return None;
        }

        let mut moves = false;
        for item in dragged {
            let item = trim_trailing_sep(&full_path(item));
            if self.folders.iter().any(|root| paths_same(root, &item)) {
                return None;
            }
            let is_dir = item.is_dir();
            if !is_dir && !item.is_file() {
                return None;
            }
            if is_dir && is_under(&folder, &item) {
                return None;
            }
            moves |= !item
                .parent()
                .is_some_and(|parent| paths_same(parent, &folder));
        }
        moves.then_some(folder)
    }

    /// Files and folders dropped on a folder of the Explorer: moved there, or copied when
    /// `copy`. What is in the folder already stays where it is (C# `ExplorerDropped`).
    pub fn drop_into(
        &mut self,
        sources: &[PathBuf],
        folder: &Path,
        copy: bool,
    ) -> Vec<TransferResult> {
        let dest = full_path(folder);
        let moving: Vec<PathBuf> = sources
            .iter()
            .filter(|source| {
                copy || !source
                    .parent()
                    .is_some_and(|parent| paths_same(parent, &dest))
            })
            .cloned()
            .collect();
        if moving.is_empty() {
            return Vec::new();
        }
        self.transfer_into(&moving, folder, !copy, false)
    }

    fn transfer_into(
        &mut self,
        sources: &[PathBuf],
        folder: &Path,
        cut: bool,
        from_clipboard: bool,
    ) -> Vec<TransferResult> {
        let results = transfer_paths(sources, folder, cut);
        self.note_transfer(&results, folder, cut, from_clipboard);
        results
    }

    /// Takes over what [`transfer_paths`] did: the steps for Undo, the events and the rows.
    fn note_transfer(&mut self, results: &[TransferResult], folder: &Path, cut: bool, from_clipboard: bool) {
        let mut any_ok = false;
        for res in results {
            if let Some(to) = &res.to {
                any_ok = true;
                if cut {
                    if !paths_same(&res.from, to) {
                        self.retarget_metadata(&res.from, to);
                        self.undo_stack.push(UndoEntry::Moved {
                            from: res.from.clone(),
                            to: to.clone(),
                        });
                        self.emit_event(WorkspaceEvent::PathRenamed {
                            from: res.from.clone(),
                            to: to.clone(),
                            is_dir: to.is_dir(),
                        });
                        if is_project_or_manifest(&res.from) || is_project_or_manifest(to) {
                            self.detect_projects();
                            self.emit_event(WorkspaceEvent::ProjectFilesChanged {
                                paths: vec![res.from.clone(), to.clone()],
                            });
                        }
                    }
                    if from_clipboard {
                        self.clipboard.remove_transferred(&res.from);
                    }
                } else {
                    self.undo_stack.push(UndoEntry::Copied { dest: to.clone() });
                }
            }
        }
        if any_ok {
            let full_dir = full_path(folder);
            self.expanded_paths.insert(path_key(&full_dir), full_dir);
            self.refresh_tree();
            self.sync_watcher();
        }
    }

    /// Whether Delete goes to the operating system's own trash first.
    pub fn system_trash(&self) -> bool {
        self.system_trash
    }

    /// Choose whether Delete uses the operating system's trash (Windows Recycle Bin) before
    /// Hex's own reversible trash folder. On by default on Windows, as C# `HexTrash` does.
    pub fn set_system_trash(&mut self, enabled: bool) {
        self.system_trash = enabled;
    }

    /// Put a file or folder in the trash: the Windows Recycle Bin where the system has one,
    /// else a reversible trash folder with a restore note (never a permanent delete). Items
    /// in Hex's own trash can be brought back with [`Self::undo_last_action`]; the Recycle
    /// Bin's are restored from there. Refuses workspace root folders and filesystem roots.
    pub fn delete_to_trash(&mut self, path: &Path) -> io::Result<TrashRecord> {
        let full = full_path(path);
        if self.folders.iter().any(|root| paths_same(root, &full)) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "a workspace folder can't be deleted. Remove it from the workspace instead",
            ));
        }
        if is_fs_root(&full) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "a root folder can't be moved to the trash",
            ));
        }
        if fs::symlink_metadata(&full).is_err() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("{} doesn't exist", full.display()),
            ));
        }

        let is_dir = full.is_dir();
        let system = self.system_trash && recycle_on_system(&trim_trailing_sep(&full)).is_ok();
        let record = if system {
            TrashRecord {
                original: full.clone(),
                trashed: PathBuf::new(),
                info_file: None,
                is_dir,
            }
        } else {
            Self::trash_in_hex(&full)?
        };
        self.record_trashed_files(std::iter::once(record.clone()));
        Ok(record)
    }

    /// Puts a file in Hex's reversible trash. This part can run outside the workspace's window.
    pub(crate) fn trash_in_hex(path: &Path) -> io::Result<TrashRecord> {
        move_to_trash(path)
    }

    /// Records files a worker has moved to the trash and refreshes the file tree once.
    pub(crate) fn record_trashed_files(&mut self, files: impl IntoIterator<Item = TrashRecord>) {
        let mut changed = false;
        let mut manifests = Vec::new();
        for record in files {
            let full = record.original.clone();
            Arc::make_mut(&mut self.selected).remove(&path_key(&full));
            self.expanded_paths.remove(&path_key(&full));
            self.emit_event(WorkspaceEvent::FileRemoved { path: full.clone(), is_dir: record.is_dir, in_hex: true });
            if !record.in_system_trash() {
                self.undo_stack.push(UndoEntry::Trashed(record));
            }
            if is_project_or_manifest(&full) {
                manifests.push(full);
            }
            changed = true;
        }
        if !manifests.is_empty() {
            self.detect_projects();
            for path in manifests {
                self.emit_project_if_manifest(&path);
            }
        }
        if changed {
            self.refresh_tree();
            self.sync_watcher();
        }
    }

    /// Read properties of a file or directory without opening it in an editor.
    pub fn file_facts(&self, path: &Path) -> io::Result<FileFacts> {
        read_file_facts(path)
    }

    pub fn undo_stack(&self) -> &[UndoEntry] {
        &self.undo_stack
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    /// Reverse the most recent file action recorded in `undo_stack`.
    pub fn undo_last_action(&mut self) -> io::Result<Option<UndoEntry>> {
        let Some(entry) = self.undo_stack.pop() else {
            return Ok(None);
        };

        let result = match &entry {
            UndoEntry::Trashed(record) => restore_from_trash(record),
            UndoEntry::Renamed { from, to } | UndoEntry::Moved { from, to } => {
                move_on_disk(to, from).map(|()| {
                    self.retarget_metadata(to, from);
                })
            }
            UndoEntry::CreatedFile { path } | UndoEntry::Copied { dest: path } => {
                if path.exists() {
                    move_to_trash(path).map(|_| ())
                } else {
                    Ok(())
                }
            }
            UndoEntry::CreatedDir { path } => {
                if path.exists() {
                    match fs::remove_dir(path) {
                        Ok(()) => Ok(()),
                        Err(_) => move_to_trash(path).map(|_| ()),
                    }
                } else {
                    Ok(())
                }
            }
        };

        if let Err(err) = result {
            // Put the entry back so the user can retry after resolving the conflict.
            self.undo_stack.push(entry);
            return Err(err);
        }

        match &entry {
            UndoEntry::Trashed(record) => {
                self.emit_event(WorkspaceEvent::FileCreated {
                    path: record.original.clone(),
                    is_dir: record.is_dir,
                });
                self.emit_project_if_manifest(&record.original);
            }
            UndoEntry::Renamed { from, to } | UndoEntry::Moved { from, to } => {
                self.emit_event(WorkspaceEvent::PathRenamed {
                    from: to.clone(),
                    to: from.clone(),
                    is_dir: from.is_dir(),
                });
                if is_project_or_manifest(from) || is_project_or_manifest(to) {
                    self.emit_event(WorkspaceEvent::ProjectFilesChanged {
                        paths: vec![from.clone(), to.clone()],
                    });
                }
            }
            UndoEntry::CreatedFile { path } | UndoEntry::Copied { dest: path } => {
                self.emit_event(WorkspaceEvent::FileRemoved {
                    path: path.clone(),
                    is_dir: false,
                    in_hex: true,
                });
                self.emit_project_if_manifest(path);
            }
            UndoEntry::CreatedDir { path } => {
                self.emit_event(WorkspaceEvent::FileRemoved {
                    path: path.clone(),
                    is_dir: true,
                    in_hex: true,
                });
            }
        }

        self.detect_projects();
        self.refresh_tree();
        self.sync_watcher();
        Ok(Some(entry))
    }

    fn retarget_metadata(&mut self, from: &Path, to: &Path) {
        let from_key = path_key(from);
        if self.expanded_paths.remove(&from_key).is_some() {
            self.expanded_paths.insert(path_key(to), to.to_path_buf());
        }
        if let Some(parent) = to.parent() {
            self.expanded_paths
                .insert(path_key(parent), parent.to_path_buf());
        }

        for open in &mut self.open_files {
            if paths_same(open, from) {
                *open = to.to_path_buf();
            } else if is_under(open, from) {
                if let Some(rel) = paths::relative_from(open, from) {
                    *open = to.join(rel);
                }
            }
        }

        let moved_tags: Vec<(String, PathBuf, FinderTags)> = self
            .file_tags
            .iter()
            .filter_map(|(k, (p, tags))| {
                if paths_same(p, from) {
                    Some((k.clone(), to.to_path_buf(), *tags))
                } else if is_under(p, from) {
                    paths::relative_from(p, from).map(|rel| (k.clone(), to.join(rel), *tags))
                } else {
                    None
                }
            })
            .collect();
        for (old_key, new_path, tags) in moved_tags {
            self.file_tags.remove(&old_key);
            self.file_tags.insert(path_key(&new_path), (new_path, tags));
        }
    }
}

fn expand_solution_ancestors(
    folder: &SolutionFolder,
    key_prefix: &str,
    target: &Path,
    expanded_virtual: &mut BTreeSet<String>,
    expanded_paths: &mut BTreeMap<String, PathBuf>,
) -> bool {
    let mut found = folder.files.iter().any(|f| paths_same(f, target));
    for project in &folder.projects {
        if paths_same(&project.path, target) {
            found = true;
        } else if is_under(target, &project.folder) {
            expanded_paths.insert(path_key(&project.path), project.path.clone());
            found = true;
        }
    }

    for sub in &folder.folders {
        let key = format!("{key_prefix}/{}", sub.name.to_ascii_lowercase());
        if expand_solution_ancestors(sub, &key, target, expanded_virtual, expanded_paths) {
            expanded_virtual.insert(key);
            found = true;
        }
    }

    found
}
