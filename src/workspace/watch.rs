//! Bounded, symlink-safe change detection for expanded workspace directories
//! and project/solution manifests.
//!
//! Mirrors the burst-settling and manifest-tracking behavior of C#
//! `HexFileWatch`, `HexDiskWatch`, and `DotnetSolutionTree.Matters` without
//! spawning background threads, traversing symlinks, running global scans, or
//! duplicating `crate::editor::watch` open-file content polling.

use std::collections::{BTreeMap, BTreeSet};
use std::{fs, io};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use web_time::{Duration, Instant};

use crate::workspace::filter::Visibility;
use crate::workspace::paths::{file_name_str, full_path, path_key, read_dir};
use crate::workspace::solution::{solution_matters, stamp_of};

/// Hard upper bound on expanded directories inspected per poll cycle so huge
/// workspaces cannot stall the UI thread.
pub const MAX_WATCHED_DIRS: usize = 512;

/// Default interval between directory/manifest metadata sweeps (seconds).
pub const DEFAULT_POLL_INTERVAL_SECS: f64 = 0.75;

/// Default quiet period before emitting a burst of disk changes (matches C#
/// `HexDiskWatch.SETTLE_MS = 250`).
pub const DEFAULT_SETTLE_SECS: f64 = 0.25;

/// Incremental event emitted by [`crate::workspace::Workspace`] and
/// [`crate::workspace::ExplorerPanel`] when tracked entries change on disk or
/// through explicit user file actions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkspaceEvent {
    /// A direct child entry appeared inside an expanded directory.
    FileCreated { path: PathBuf, is_dir: bool },
    /// A tracked file or directory changed metadata on disk.
    /// Open-file text diffing remains in `crate::editor::watch`; `unsaved`
    /// warns hosts not to discard dirty editor buffers.
    FileChanged {
        path: PathBuf,
        is_dir: bool,
        unsaved: bool,
    },
    /// A tracked entry disappeared on disk or was moved to Trash. `in_hex` when somebody asked Hex for that.
    FileRemoved { path: PathBuf, is_dir: bool, in_hex: bool },
    /// A file or directory was renamed or moved via workspace file actions.
    PathRenamed {
        from: PathBuf,
        to: PathBuf,
        is_dir: bool,
    },
    /// One or more solution/project/props/targets/Cargo manifest files changed.
    /// Hosts can forward this to Tools, build, and test discovery.
    ProjectFilesChanged { paths: Vec<PathBuf> },
    /// The active workspace root set changed (open, switch, add/remove folder).
    WorkspaceSwitched { roots: Vec<PathBuf> },
    /// The active `.hex-workspace` file changed externally on disk.
    WorkspaceFileChanged { path: PathBuf },
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct EntryStamp {
    path: PathBuf,
    is_dir: bool,
    len: u64,
    mtime_nanos: u128,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum PendingKind {
    Created { is_dir: bool },
    Changed { is_dir: bool },
    Removed { is_dir: bool },
}

#[derive(Debug, Clone)]
struct PendingEntry {
    path: PathBuf,
    kind: PendingKind,
    touched_at: Instant,
}

/// True when `path` is a solution/MSBuild/Cargo manifest file that affects
/// project trees, build targets, or Tools discovery.
pub fn is_project_or_manifest(path: &Path) -> bool {
    if solution_matters(path) {
        return true;
    }
    let name = file_name_str(path);
    name.eq_ignore_ascii_case("Cargo.toml") || name.eq_ignore_ascii_case("Cargo.lock")
}

/// Metadata-only, non-recursive watcher over currently expanded directories,
/// solution/project manifests, and the active `.hex-workspace` file.
#[derive(Debug, Clone)]
pub struct WorkspaceWatcher {
    poll_interval: f64,
    settle_duration: Duration,
    elapsed_since_poll: f64,
    dir_snapshots: BTreeMap<String, BTreeMap<String, EntryStamp>>,
    project_stamps: BTreeMap<String, (PathBuf, String)>,
    workspace_file_stamp: Option<(PathBuf, u128, u64)>,
    pending: BTreeMap<String, PendingEntry>,
    unsaved_keys: BTreeSet<String>,
    initialized: bool,
}

impl Default for WorkspaceWatcher {
    /// Cheap, side-effect-free watcher with no disk access or clock queries.
    fn default() -> Self {
        Self::new()
    }
}

impl WorkspaceWatcher {
    pub fn new() -> Self {
        Self {
            poll_interval: DEFAULT_POLL_INTERVAL_SECS,
            settle_duration: Duration::from_secs_f64(DEFAULT_SETTLE_SECS),
            elapsed_since_poll: 0.0,
            dir_snapshots: BTreeMap::new(),
            project_stamps: BTreeMap::new(),
            workspace_file_stamp: None,
            pending: BTreeMap::new(),
            unsaved_keys: BTreeSet::new(),
            initialized: false,
        }
    }

    pub fn poll_interval(&self) -> f64 {
        self.poll_interval
    }

    pub fn set_poll_interval(&mut self, seconds: f64) {
        if seconds.is_finite() && seconds > 0.0 {
            self.poll_interval = seconds.clamp(0.1, 60.0);
        }
    }

    pub fn set_settle_duration(&mut self, seconds: f64) {
        if seconds.is_finite() && seconds >= 0.0 {
            self.settle_duration = Duration::from_secs_f64(seconds.clamp(0.0, 5.0));
        }
    }

    pub fn set_unsaved_files(&mut self, paths: impl IntoIterator<Item = PathBuf>) {
        self.unsaved_keys = paths.into_iter().map(|p| path_key(&p)).collect();
    }

    pub fn is_unsaved(&self, path: &Path) -> bool {
        self.unsaved_keys.contains(&path_key(path))
    }

    /// Clear all cached metadata snapshots and pending change bursts.
    pub fn clear(&mut self) {
        self.dir_snapshots.clear();
        self.project_stamps.clear();
        self.workspace_file_stamp = None;
        self.pending.clear();
        self.elapsed_since_poll = 0.0;
        self.initialized = false;
    }

    /// Seed baseline snapshots from the current workspace without emitting
    /// spurious events (called on open, switch, or explicit full refresh).
    pub fn sync_baseline(
        &mut self,
        expanded_dirs: &[PathBuf],
        project_files: &[PathBuf],
        workspace_file: Option<&Path>,
        vis: &Visibility<'_>,
    ) {
        self.dir_snapshots.clear();
        self.project_stamps.clear();
        self.pending.clear();
        self.elapsed_since_poll = 0.0;

        for dir in expanded_dirs.iter().take(MAX_WATCHED_DIRS) {
            if is_symlink_or_missing(dir) || !dir.is_dir() {
                continue;
            }
            let key = path_key(dir);
            if let Ok(entries) = snapshot_dir_shallow(dir, vis) {
                self.dir_snapshots.insert(key, entries);
            }
        }

        for file in project_files {
            if is_symlink_or_missing(file) || !file.is_file() {
                continue;
            }
            let full = full_path(file);
            self.project_stamps
                .insert(path_key(&full), (full.clone(), stamp_of(&full)));
        }

        self.workspace_file_stamp = workspace_file.and_then(|ws| {
            let full = full_path(ws);
            let (mtime, len) = file_mtime_and_len(&full)?;
            Some((full, mtime, len))
        });

        self.initialized = true;
    }

    /// Whether a poll `dt` seconds from the last one would look at the disk or could give out
    /// events. When it would not, [`Self::skip`] counts the time and the caller need not list what
    /// is watched.
    #[must_use]
    pub fn is_due(&self, dt: f64) -> bool {
        let dt = if dt.is_finite() { dt.max(0.0) } else { 0.0 };
        !self.pending.is_empty() || self.elapsed_since_poll + dt >= self.poll_interval
    }

    /// Counts `dt` seconds in which nothing was due (see [`Self::is_due`]).
    pub fn skip(&mut self, dt: f64) {
        if dt.is_finite() && dt > 0.0 {
            self.elapsed_since_poll += dt;
        }
    }

    /// Advance the poll timer by `dt` seconds and return any settled events.
    pub fn poll(
        &mut self,
        dt: f64,
        expanded_dirs: &[PathBuf],
        project_files: &[PathBuf],
        workspace_file: Option<&Path>,
        vis: &Visibility<'_>,
    ) -> Vec<WorkspaceEvent> {
        if dt.is_finite() && dt > 0.0 {
            self.elapsed_since_poll += dt;
        }
        let has_pending = !self.pending.is_empty();
        if self.elapsed_since_poll < self.poll_interval && !has_pending {
            return Vec::new();
        }
        if self.elapsed_since_poll >= self.poll_interval {
            self.elapsed_since_poll = 0.0;
            self.scan(expanded_dirs, project_files, workspace_file, vis);
        }
        self.drain_settled(Instant::now())
    }

    /// Immediately scan expanded directories and manifests and emit settled changes
    /// (bypassing the burst settle window for explicit refreshes or focus regain).
    pub fn force_poll(
        &mut self,
        expanded_dirs: &[PathBuf],
        project_files: &[PathBuf],
        workspace_file: Option<&Path>,
        vis: &Visibility<'_>,
    ) -> Vec<WorkspaceEvent> {
        self.elapsed_since_poll = 0.0;
        self.scan(expanded_dirs, project_files, workspace_file, vis);
        self.drain_all()
    }

    fn scan(
        &mut self,
        expanded_dirs: &[PathBuf],
        project_files: &[PathBuf],
        workspace_file: Option<&Path>,
        vis: &Visibility<'_>,
    ) {
        if !self.initialized {
            self.sync_baseline(expanded_dirs, project_files, workspace_file, vis);
            return;
        }

        let now = Instant::now();
        let mut active_dir_keys = BTreeSet::new();

        for dir in expanded_dirs.iter().take(MAX_WATCHED_DIRS) {
            if is_symlink_or_missing(dir) {
                continue;
            }
            if !dir.is_dir() {
                continue;
            }
            let dir_key = path_key(dir);
            active_dir_keys.insert(dir_key.clone());

            // One that can't be read just now has what it had.
            let Ok(next) = snapshot_dir_shallow(dir, vis) else { continue };
            if let Some(prev) = self.dir_snapshots.get(&dir_key) {
                // Created & modified entries.
                for (entry_key, stamp) in &next {
                    match prev.get(entry_key) {
                        None => {
                            self.pending.insert(
                                entry_key.clone(),
                                PendingEntry {
                                    path: stamp.path.clone(),
                                    kind: PendingKind::Created {
                                        is_dir: stamp.is_dir,
                                    },
                                    touched_at: now,
                                },
                            );
                        }
                        Some(old)
                            if old.len != stamp.len
                                || old.mtime_nanos != stamp.mtime_nanos
                                || old.is_dir != stamp.is_dir =>
                        {
                            self.pending.insert(
                                entry_key.clone(),
                                PendingEntry {
                                    path: stamp.path.clone(),
                                    kind: PendingKind::Changed {
                                        is_dir: stamp.is_dir,
                                    },
                                    touched_at: now,
                                },
                            );
                        }
                        Some(_) => {}
                    }
                }
                // Removed entries.
                for (entry_key, old) in prev {
                    if !next.contains_key(entry_key) {
                        self.pending.insert(
                            entry_key.clone(),
                            PendingEntry {
                                path: old.path.clone(),
                                kind: PendingKind::Removed { is_dir: old.is_dir },
                                touched_at: now,
                            },
                        );
                    }
                }
            }
            self.dir_snapshots.insert(dir_key, next);
        }

        // Drop snapshots for collapsed or removed directories.
        self.dir_snapshots
            .retain(|key, _| active_dir_keys.contains(key));

        // Check tracked project/solution manifests via stamp_of (includes Directory.*.props/targets).
        let mut active_proj_keys = BTreeSet::new();
        for file in project_files {
            if is_symlink_or_missing(file) {
                continue;
            }
            let full = full_path(file);
            let key = path_key(&full);
            active_proj_keys.insert(key.clone());
            let stamp = stamp_of(&full);
            match self.project_stamps.get(&key) {
                Some((_, old_stamp)) if old_stamp != &stamp => {
                    self.pending.insert(
                        key.clone(),
                        PendingEntry {
                            path: full.clone(),
                            kind: PendingKind::Changed { is_dir: false },
                            touched_at: now,
                        },
                    );
                }
                _ => {}
            }
            self.project_stamps.insert(key, (full, stamp));
        }
        self.project_stamps
            .retain(|key, _| active_proj_keys.contains(key));

        // Check `.hex-workspace` metadata itself.
        match workspace_file {
            Some(ws) => {
                let full = full_path(ws);
                if let Some((mtime, len)) = file_mtime_and_len(&full) {
                    if let Some((prev_path, prev_mtime, prev_len)) = &self.workspace_file_stamp {
                        if path_key(prev_path) == path_key(&full)
                            && (*prev_mtime != mtime || *prev_len != len)
                        {
                            self.pending.insert(
                                format!("__ws__:{}", path_key(&full)),
                                PendingEntry {
                                    path: full.clone(),
                                    kind: PendingKind::Changed { is_dir: false },
                                    touched_at: now,
                                },
                            );
                        }
                    }
                    self.workspace_file_stamp = Some((full, mtime, len));
                }
            }
            None => self.workspace_file_stamp = None,
        }
    }

    fn drain_settled(&mut self, now: Instant) -> Vec<WorkspaceEvent> {
        let ready_keys: Vec<String> = self
            .pending
            .iter()
            .filter(|(_, entry)| {
                now.saturating_duration_since(entry.touched_at) >= self.settle_duration
            })
            .map(|(k, _)| k.clone())
            .collect();
        self.collect_events(ready_keys)
    }

    fn drain_all(&mut self) -> Vec<WorkspaceEvent> {
        let all_keys: Vec<String> = self.pending.keys().cloned().collect();
        self.collect_events(all_keys)
    }

    fn collect_events(&mut self, keys: Vec<String>) -> Vec<WorkspaceEvent> {
        let mut events = Vec::new();
        let mut project_paths = Vec::new();
        let mut project_seen = BTreeSet::new();

        for key in keys {
            let Some(entry) = self.pending.remove(&key) else {
                continue;
            };
            if key.starts_with("__ws__:") {
                events.push(WorkspaceEvent::WorkspaceFileChanged { path: entry.path });
                continue;
            }
            let unsaved = self.is_unsaved(&entry.path);
            let is_proj = is_project_or_manifest(&entry.path);
            if is_proj && project_seen.insert(path_key(&entry.path)) {
                project_paths.push(entry.path.clone());
            }
            match entry.kind {
                PendingKind::Created { is_dir } => {
                    events.push(WorkspaceEvent::FileCreated {
                        path: entry.path,
                        is_dir,
                    });
                }
                PendingKind::Changed { is_dir } => {
                    events.push(WorkspaceEvent::FileChanged {
                        path: entry.path,
                        is_dir,
                        unsaved,
                    });
                }
                PendingKind::Removed { is_dir } => {
                    events.push(WorkspaceEvent::FileRemoved {
                        path: entry.path,
                        is_dir,
                        in_hex: false,
                    });
                }
            }
        }

        if !project_paths.is_empty() {
            events.push(WorkspaceEvent::ProjectFilesChanged {
                paths: project_paths,
            });
        }

        events
    }
}

fn snapshot_dir_shallow(dir: &Path, vis: &Visibility<'_>) -> io::Result<BTreeMap<String, EntryStamp>> {
    let mut out = BTreeMap::new();
    for entry in read_dir(dir)? {
        let path = full_path(&entry?.path());
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        // Never follow symlinks during directory watching.
        if meta.file_type().is_symlink() {
            continue;
        }
        if vis.hidden(&path, meta.is_dir()) {
            continue;
        }
        let mtime_nanos = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        out.insert(
            path_key(&path),
            EntryStamp {
                path,
                is_dir: meta.is_dir(),
                len: meta.len(),
                mtime_nanos,
            },
        );
    }
    Ok(out)
}

fn is_symlink_or_missing(path: &Path) -> bool {
    match fs::symlink_metadata(path) {
        Ok(meta) => meta.file_type().is_symlink(),
        Err(_) => true,
    }
}

fn file_mtime_and_len(path: &Path) -> Option<(u128, u64)> {
    let meta = fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return None;
    }
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    Some((mtime, meta.len()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::paths::unreadable;
    use crate::workspace::{ExplorerViewMode, Workspace};

    #[test]
    fn a_folder_that_cannot_be_read_keeps_its_rows_and_its_solution() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        for file in ["one.sln", "Cargo.toml", "main.rs"] {
            fs::write(root.join(file), "").unwrap();
        }
        let labels = |workspace: &Workspace| workspace.visible_rows().iter().map(|row| row.label.clone()).collect::<Vec<_>>();
        let mut workspace = Workspace::open(root).unwrap();
        workspace.set_view_mode(ExplorerViewMode::Folders);
        let before = labels(&workspace);
        assert!(before.len() == 3 && workspace.solution_tree().is_some());
        // It was opened, which is an event as well.
        workspace.check_changes_now();

        unreadable::set(&[root]);
        assert_eq!(workspace.check_changes_now(), []);
        workspace.refresh();
        assert_eq!(workspace.poll_changes(1.0), []);
        assert_eq!(labels(&workspace), before);
        assert!(workspace.solution_tree().is_some());
        // One that is opened meanwhile has nothing to keep.
        let mut late = Workspace::open(root).unwrap();
        assert!(late.visible_rows().is_empty());

        fs::write(root.join("new.rs"), "").unwrap();
        unreadable::set(&[]);
        workspace.poll_changes(1.0);
        late.poll_changes(1.0);
        assert!(labels(&workspace).contains(&"new.rs".to_string()) && late.solution_tree().is_some());
        late.set_view_mode(ExplorerViewMode::Folders);
        assert_eq!(labels(&late), labels(&workspace));
    }
}
