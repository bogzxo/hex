//! Recent files (`hex_recent.txt`), dock layout snapshot (`dawn_panels.json`),
//! window bounds, and open-document session persistence (`hex_session.hor`).
//!
//! Port of `DawnScene.Recent.cs`, `DawnScene.DockLayout.cs`, and
//! `DawnScene.AuxiliaryWindow.cs` (pure snapshot & persistence only; Editor owns
//! live document models). All disk I/O uses caller-supplied paths and [`SettingsStorage`].

use super::backups::{
    BACKUP_AFTER, BACKUP_AGAIN, BackupRestoreReport, BackupRetarget, UnsavedBackups,
};
use super::beside::{Claim, Recents};
use super::keybindings::{Keybindings, KeybindingsError};
use super::model::{
    CredentialError, CredentialStore, HexSettings, KEYS_FILE, LEGACY_FILE, LEGACY_KEYS_FILE,
    LEAST_INTERFACE_SIZE, MOST_INTERFACE_SIZE, RECENT_FILE, RECENT_FOLDERS_FILE, SESSION_FILE, SETTINGS_FILE,
    UnavailableCredentialStore, portable_path_str,
};
use super::panel::SettingsFiles;
use super::persistence::{load_with_legacy, save_to_with_store};
use super::shared::FileMistake;
use super::starts::Start;
use super::text::load_texts;
use crate::bridge::{AppSnapshot, BottomTab, SidebarView};
use crate::dock::{DEFAULT_BOTTOM_RATIO, Dock};
use crate::editor::{Editor, EditorError, TabId};
use horizon_hidl::{HidlDocument, HidlObject, Value, run_with_host};
use horizon_text::{TextDocument, TextPosition};
use horizon_ui::editor::CodeEditor;
use horizon_ui::recalled::Recalled;
use horizon_ui::settings::{OnMalformed, SettingsStorage};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    hash::{Hash, Hasher},
    io,
    path::{Path, PathBuf},
    rc::Rc,
    time::{Duration, Instant, SystemTime},
};
use thiserror::Error;

pub const DOCK_LAYOUT_FILE: &str = "dawn_panels.json";
const SESSION_LOCK: &str = "hex_session.lock";
const START_FILE: &str = "hex_start.txt";
/// After so many starts in a row that didn't get done the unsaved text isn't opened either. The last two were without the folder
/// and its files, so it can be the reason.
const TEXT_WAITS_AFTER: u32 = 3;
pub const SESSION_SAVE_EVERY: Duration = Duration::from_secs(3);

/// How many files are kept, and as many folders.
pub const MAX_RECENT: usize = 40;
/// How many of them the File menu has. The list of the command has them all.
pub const SHOWN_RECENT: usize = 8;
/// Hex's texts, in the `localisation` folder of the settings folder.
pub const TEXT_FILE: &str = "en-gb.hor";
pub const SESSION_VERSION: i32 = 1;
pub const DAWN_DOCK_SIDEBAR_ID: &str = "sidebar";
pub const DAWN_DOCK_PROPERTIES_ID: &str = "properties";
pub const DAWN_DOCK_BOTTOM_ID: &str = "bottom";
pub const DAWN_REF_WIDTH: f32 = 1280.0;
pub const DAWN_REF_HEIGHT: f32 = 800.0;
pub const MIN_SIDE: f32 = 160.0;
pub const MAX_SIDE: f32 = 640.0;
pub const MIN_PANEL: f32 = 120.0;
pub const MAX_PANEL: f32 = 520.0;

#[derive(Debug, Error)]
pub enum SessionError {
    #[error("can't parse the session: {0}")]
    Parse(String),
    #[error("can't access the session: {0}")]
    Io(#[from] std::io::Error),
}

// ---- Recent files (`hex_recent.txt`) ------------------------------------------------------------

/// Ordered list of recently opened files (newest first, max [`MAX_RECENT`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RecentFiles {
    entries: Vec<PathBuf>,
}

impl RecentFiles {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn entries(&self) -> &[PathBuf] {
        &self.entries
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// One path per line, the newest first. Nothing is asked of the disk, since a share that doesn't answer would hold
    /// up the start, and a stick that isn't plugged in now may be there again tomorrow.
    pub fn from_text(text: &str) -> Self {
        let mut entries: Vec<PathBuf> = Vec::new();
        for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
            let path = PathBuf::from(line);
            if entries.len() < MAX_RECENT && !entries.iter().any(|existing| same_path(existing, &path)) {
                entries.push(path);
            }
        }
        Self { entries }
    }

    pub fn to_text(&self) -> String {
        self.entries.iter().map(|path| format!("{}\n", path.display())).collect()
    }

    /// Records `path` as the most recently used file (ignoring `skip_path`, e.g. the editor's own layout).
    pub fn remember(&mut self, path: impl Into<PathBuf>, skip_path: Option<&Path>) {
        let candidate = path.into();
        if let Some(skip) = skip_path
            && same_path(&candidate, skip)
        {
            return;
        }
        self.entries.retain(|existing| !same_path(existing, &candidate));
        self.entries.insert(0, candidate);
        self.entries.truncate(MAX_RECENT);
    }

    pub fn forget(&mut self, path: &Path) {
        self.entries.retain(|existing| !same_path(existing, path));
    }
}

// ---- Window & auxiliary window bounds -----------------------------------------------------------

/// Persisted main or auxiliary window geometry.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WindowBounds {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub maximized: bool,
}

impl Default for WindowBounds {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            width: DAWN_REF_WIDTH,
            height: DAWN_REF_HEIGHT,
            maximized: false,
        }
    }
}

impl WindowBounds {
    pub fn is_valid(&self) -> bool {
        self.width.is_finite()
            && self.height.is_finite()
            && self.width > 0.0
            && self.height > 0.0
    }
}

/// The window of the Engine workspace for a project: where it was the last time, and whether the workspace was in it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EngineWindowPlace {
    pub project: PathBuf,
    pub is_out: bool,
    pub bounds: WindowBounds,
}

/// How the preview beside the text of a scene was left in a project.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScenePreview {
    pub project: PathBuf,
    pub is_open: bool,
    /// As large as somebody made it, `None` for as large as it comes.
    pub size: Option<[f32; 2]>,
}

/// So many projects have a place for that window, and a preview. The one used longest ago gives way.
const MOST_ENGINE_WINDOWS: usize = 30;

// ---- Open document references (Editor owns live documents) --------------------------------------

/// What is folded in a text, the first and the last line of each range. They only mean something in a text of `lines`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClosedFolds {
    lines: usize,
    ranges: Vec<(usize, usize)>,
}

impl ClosedFolds {
    /// The most that are kept of one file.
    const MOST: usize = 1_000;

    fn of(document: &TextDocument) -> Self {
        let ranges = document.collapsed_folds().take(Self::MOST);
        let mut ranges: Vec<_> = ranges.map(|fold| (fold.start_line, fold.end_line)).collect();
        ranges.sort_unstable();
        Self { lines: if ranges.is_empty() { 0 } else { document.line_count() }, ranges }
    }

    /// `120 12-20 30-44`, the number of lines and then the ranges.
    fn text(&self) -> String {
        let ranges = self.ranges.iter().map(|(start, end)| format!(" {start}-{end}"));
        ranges.fold(self.lines.to_string(), |text, range| text + &range)
    }

    fn read(text: &str) -> Option<Self> {
        let mut words = text.split(' ');
        let lines = words.next()?.parse().ok()?;
        let range = |word: &str| {
            let (start, end) = word.split_once('-')?;
            Some((start.parse().ok()?, end.parse().ok()?))
        };
        Some(Self { lines, ranges: words.take(Self::MOST).map(range).collect::<Option<_>>()? })
    }

    /// Folds them, unless another program made the text longer or shorter since.
    fn close_in(&self, editor: &mut CodeEditor) {
        if self.lines == editor.document().line_count() && self.ranges.iter().all(|&(start, end)| start < end && end < self.lines) {
            editor.fold_lines(&self.ranges);
        }
    }
}

/// Reference metadata for an open document tab persisted across sessions.
/// Live text buffers, undo history, and dirty flags remain owned by `crate::editor`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OpenDocumentRef {
    pub path: PathBuf,
    pub pinned: bool,
    /// The tab was the one for looking at files.
    pub preview: bool,
    pub cursor_line: usize,
    pub cursor_column: usize,
    /// How long the text was that the caret stood in, when it was not saved. Its copy can be of a
    /// moment before.
    pub unsaved_bytes: Option<usize>,
    pub scroll_pixels: f32,
    pub folds: ClosedFolds,
    pub language_override: Option<String>,
    /// A file a preview shows instead of the text editor (a picture): reopened by the host as a
    /// picture tab, never read as text.
    pub placeholder: bool,
    /// Which of the two groups of a split editor have a tab for it, neither when the editor wasn't split.
    pub groups: [bool; 2],
}

/// What the session calls the groups that a file was open in.
const GROUPS: [(&str, [bool; 2]); 3] = [("first", [true, false]), ("second", [false, true]), ("both", [true, true])];

impl OpenDocumentRef {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            pinned: false,
            preview: false,
            cursor_line: 0,
            cursor_column: 0,
            unsaved_bytes: None,
            scroll_pixels: 0.0,
            folds: ClosedFolds::default(),
            language_override: None,
            placeholder: false,
            groups: [false; 2],
        }
    }
}

/// The split editor: two documents side by side or above each other (`DawnEditorSplitTree`). The active document is
/// the primary pane; this is the other one, by its place in `open_documents`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SplitSnapshot {
    /// Index of the second pane's document in [`SessionState::open_documents`].
    pub secondary: usize,
    /// Share of the editor the first pane takes (`0.15..=0.85`).
    pub ratio: f32,
    /// Whether the keyboard focus was in the second pane.
    pub focus_secondary: bool,
    /// Whether the active document was in the left pane, or in the upper one.
    #[serde(default = "in_the_left_pane")]
    pub active_left: bool,
    /// Whether the panes were above each other.
    #[serde(default)]
    pub stacked: bool,
}

fn in_the_left_pane() -> bool {
    true
}

// ---- Dock / pane layout snapshot (`DawnScene.DockLayout.cs`) ------------------------------------

/// Sidebar panel tab identifier matching C# `HexSide`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum HexSide {
    #[default]
    Explorer,
    Search,
    Outline,
    Design,
    Debug,
    Tests,
    SourceControl,
    Agents,
}

impl HexSide {
    pub const fn key(self) -> &'static str {
        match self {
            Self::Explorer => "explorer",
            Self::Search => "search",
            Self::Outline => "outline",
            Self::Design => "design",
            Self::Debug => "debug",
            Self::Tests => "tests",
            Self::SourceControl => "git",
            Self::Agents => "agents",
        }
    }

    pub fn parse_key(key: &str) -> Option<Self> {
        match key.trim().to_ascii_lowercase().as_str() {
            "explorer" => Some(Self::Explorer),
            "search" => Some(Self::Search),
            "outline" => Some(Self::Outline),
            "design" => Some(Self::Design),
            "debug" => Some(Self::Debug),
            "tests" => Some(Self::Tests),
            "git" | "sourcecontrol" => Some(Self::SourceControl),
            "agents" => Some(Self::Agents),
            _ => None,
        }
    }

    pub fn from_sidebar_view(view: SidebarView) -> Self {
        match view {
            SidebarView::Explorer => Self::Explorer,
            SidebarView::Search => Self::Search,
            SidebarView::SourceControl => Self::SourceControl,
            SidebarView::Tools => Self::Design,
            SidebarView::Settings => Self::Explorer,
        }
    }

    pub fn to_sidebar_view(self) -> SidebarView {
        match self {
            Self::Explorer | Self::Outline => SidebarView::Explorer,
            Self::Search => SidebarView::Search,
            Self::SourceControl => SidebarView::SourceControl,
            Self::Design | Self::Debug | Self::Tests | Self::Agents => SidebarView::Tools,
        }
    }
}

/// Snapshot of Dawn's primary shell panel placements, visibility, and dimensions.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DockSnapshot {
    pub sidebar_on_right: bool,
    pub sidebar_visible: bool,
    pub properties_visible: bool,
    pub bottom_visible: bool,
    pub panel_collapsed: bool,
    pub left_width: f32,
    pub right_width: f32,
    pub bottom_height: f32,
    pub active_side: HexSide,
}

impl Default for DockSnapshot {
    fn default() -> Self {
        Self {
            sidebar_on_right: false,
            sidebar_visible: true,
            properties_visible: true,
            bottom_visible: true,
            panel_collapsed: true,
            left_width: 0.0,
            right_width: 0.0,
            bottom_height: 0.0,
            active_side: HexSide::Explorer,
        }
    }
}

impl DockSnapshot {
    /// Captures dock geometry and visibility flags from [`HexSettings`].
    pub fn from_settings(settings: &HexSettings) -> Self {
        Self {
            sidebar_on_right: false,
            sidebar_visible: !settings.side_bar_hidden,
            properties_visible: !settings.properties_hidden,
            bottom_visible: !settings.panel_hidden,
            panel_collapsed: settings.panel_collapsed,
            left_width: settings.left_width,
            right_width: settings.right_width,
            bottom_height: settings.panel_height,
            active_side: HexSide::Explorer,
        }
    }

    /// Computes normalized split ratios matching `DawnScene.BuildDawnDockLayoutState`.
    pub fn ratios(&self, ref_width: f32, ref_height: f32) -> (f32, f32, f32) {
        let safe_w = ref_width.max(640.0);
        let safe_h = ref_height.max(400.0);
        let sidebar_ratio = if self.left_width > 0.0 {
            (self.left_width / safe_w).clamp(0.12, 0.48)
        } else {
            0.21
        };
        let props_ratio = if self.right_width > 0.0 {
            (self.right_width / safe_w).clamp(0.12, 0.48)
        } else {
            0.22
        };
        let bottom_ratio = if self.bottom_height > 0.0 {
            (self.bottom_height / safe_h).clamp(0.10, 0.55)
        } else {
            DEFAULT_BOTTOM_RATIO
        };
        (sidebar_ratio, props_ratio, bottom_ratio)
    }

    /// Serializes a compact JSON dock layout compatible with `dawn_panels.json` ratios.
    pub fn to_dock_json(&self, ref_width: f32, ref_height: f32) -> Result<String, SessionError> {
        let (sidebar_ratio, props_ratio, bottom_ratio) = self.ratios(ref_width, ref_height);
        let payload = serde_json::json!({
            "version": SESSION_VERSION,
            "visibility": {
                DAWN_DOCK_SIDEBAR_ID: self.sidebar_visible,
                DAWN_DOCK_PROPERTIES_ID: self.properties_visible,
                DAWN_DOCK_BOTTOM_ID: self.bottom_visible,
            },
            "panel_collapsed": self.panel_collapsed,
            "sidebar_on_right": self.sidebar_on_right,
            "active_side": self.active_side.key(),
            "ratios": {
                DAWN_DOCK_SIDEBAR_ID: sidebar_ratio,
                DAWN_DOCK_PROPERTIES_ID: props_ratio,
                DAWN_DOCK_BOTTOM_ID: bottom_ratio,
            }
        });
        let mut text = serde_json::to_string_pretty(&payload)
            .map_err(|e| SessionError::Parse(e.to_string()))?;
        text.push('\n');
        Ok(text)
    }

    /// Restores a [`DockSnapshot`] from JSON written by [`Self::to_dock_json`].
    pub fn from_dock_json(
        json: &str,
        ref_width: f32,
        ref_height: f32,
    ) -> Result<Self, SessionError> {
        let safe_w = ref_width.max(640.0);
        let safe_h = ref_height.max(400.0);
        let root: serde_json::Value =
            serde_json::from_str(json).map_err(|e| SessionError::Parse(e.to_string()))?;

        let vis = root.get("visibility");
        let ratios = root.get("ratios");
        let sidebar_ratio = ratios
            .and_then(|r| r.get(DAWN_DOCK_SIDEBAR_ID))
            .and_then(|v| v.as_f64())
            .map(|r| r as f32);
        let props_ratio = ratios
            .and_then(|r| r.get(DAWN_DOCK_PROPERTIES_ID))
            .and_then(|v| v.as_f64())
            .map(|r| r as f32);
        let bottom_ratio = ratios
            .and_then(|r| r.get(DAWN_DOCK_BOTTOM_ID))
            .and_then(|v| v.as_f64())
            .map(|r| r as f32);

        let left_width = match sidebar_ratio {
            Some(r) if (0.0..0.95).contains(&r) && (r - 0.21).abs() > 0.002 => {
                (r * safe_w).clamp(MIN_SIDE, MAX_SIDE)
            }
            _ => 0.0,
        };
        let right_width = match props_ratio {
            Some(r) if (0.0..0.95).contains(&r) && (r - 0.22).abs() > 0.002 => {
                (r * safe_w).clamp(MIN_SIDE, MAX_SIDE)
            }
            _ => 0.0,
        };
        let bottom_height = match bottom_ratio {
            Some(r) if (0.0..0.95).contains(&r) && (r - DEFAULT_BOTTOM_RATIO).abs() > 0.002 => {
                (r * safe_h).clamp(MIN_PANEL, MAX_PANEL)
            }
            _ => 0.0,
        };

        Ok(Self {
            sidebar_on_right: root
                .get("sidebar_on_right")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
            sidebar_visible: vis
                .and_then(|v| v.get(DAWN_DOCK_SIDEBAR_ID))
                .and_then(|v| v.as_bool())
                .unwrap_or(true),
            properties_visible: vis
                .and_then(|v| v.get(DAWN_DOCK_PROPERTIES_ID))
                .and_then(|v| v.as_bool())
                .unwrap_or(true),
            bottom_visible: vis
                .and_then(|v| v.get(DAWN_DOCK_BOTTOM_ID))
                .and_then(|v| v.as_bool())
                .unwrap_or(true),
            panel_collapsed: root
                .get("panel_collapsed")
                .and_then(|v| v.as_bool())
                .unwrap_or(true),
            left_width,
            right_width,
            bottom_height,
            active_side: root
                .get("active_side")
                .and_then(|v| v.as_str())
                .and_then(HexSide::parse_key)
                .unwrap_or(HexSide::Explorer),
        })
    }
}

// ---- Complete session state (`hex_session.hor`) -------------------------------------------------

/// Full persisted workbench session state (workspace root, solution, recent folders,
/// open tab references with caret & scroll, active tab, window bounds & scale, dock layout).
#[derive(Debug, Clone, PartialEq)]
pub struct SessionState {
    pub version: i32,
    pub last_workspace: Option<PathBuf>,
    pub last_solution: Option<PathBuf>,
    /// The recent folders, which a session had before they got a file of their own. Only read.
    pub recent_folders: Vec<PathBuf>,
    pub open_documents: Vec<OpenDocumentRef>,
    pub active_document_index: Option<usize>,
    pub window_bounds: Option<WindowBounds>,
    pub ui_scale: Option<f32>,
    /// Where the window of the Engine workspace is, for the projects used last. The latest is the first.
    pub engine_windows: Vec<EngineWindowPlace>,
    /// The previews of scenes, as each project has them. The latest is the first.
    pub scene_previews: Vec<ScenePreview>,
    /// The split editor, `None` for one pane.
    pub split: Option<SplitSnapshot>,
    pub dock: DockSnapshot,
    /// Optional serialized JSON from [`Dock::save_layout_json`].
    pub dock_layout_json: Option<String>,
    pub active_sidebar_view: SidebarView,
    /// The parts below the Explorer that are open, by name.
    pub open_parts: Vec<String>,
    pub active_bottom_tab: BottomTab,
    /// Hex was closed in the Engine workspace.
    pub engine_open: bool,
    /// What was searched for, and what was written in its place, the newest last.
    pub searches: Vec<String>,
    pub replacements: Vec<String>,
    pub saved_at_utc: String,
}

impl Default for SessionState {
    fn default() -> Self {
        Self {
            version: SESSION_VERSION,
            last_workspace: None,
            last_solution: None,
            recent_folders: Vec::new(),
            open_documents: Vec::new(),
            active_document_index: None,
            window_bounds: None,
            ui_scale: None,
            engine_windows: Vec::new(),
            scene_previews: Vec::new(),
            split: None,
            dock: DockSnapshot::default(),
            dock_layout_json: None,
            active_sidebar_view: SidebarView::Explorer,
            open_parts: Vec::new(),
            active_bottom_tab: BottomTab::Terminal,
            engine_open: false,
            searches: Vec::new(),
            replacements: Vec::new(),
            saved_at_utc: String::new(),
        }
    }
}

impl SessionState {
    /// Returns whether startup should restore this session according to `settings.reopen_last`.
    pub fn should_restore_on_startup(&self, settings: &HexSettings) -> bool {
        settings.reopen_last
            && (self.last_workspace.is_some()
                || !self.open_documents.is_empty()
                || self.window_bounds.is_some())
    }

    /// Captures workbench state from an [`AppSnapshot`] and [`HexSettings`].
    pub fn capture_from(settings: &HexSettings, snapshot: &AppSnapshot) -> Self {
        let open_documents: Vec<OpenDocumentRef> = snapshot
            .open_files
            .iter()
            .cloned()
            .map(|p| {
                let lang = settings
                    .language_overrides
                    .get(&portable_path_str(&p.to_string_lossy()))
                    .cloned();
                OpenDocumentRef {
                    path: p,
                    pinned: false,
                    preview: false,
                    cursor_line: 0,
                    cursor_column: 0,
                    unsaved_bytes: None,
                    scroll_pixels: 0.0,
                    folds: ClosedFolds::default(),
                    language_override: lang,
                    placeholder: false,
                    groups: [false; 2],
                }
            })
            .collect();
        let active_document_index = snapshot.active_file.as_ref().and_then(|active| {
            open_documents
                .iter()
                .position(|doc| same_path(&doc.path, active))
        });

        let mut dock = DockSnapshot::from_settings(settings);
        dock.sidebar_visible = snapshot.sidebar_visible;
        dock.bottom_visible = snapshot.bottom_visible;
        dock.active_side = HexSide::from_sidebar_view(snapshot.sidebar_view);

        Self {
            version: SESSION_VERSION,
            last_workspace: snapshot.workspace_root.clone(),
            last_solution: None,
            recent_folders: Vec::new(),
            open_documents,
            active_document_index,
            window_bounds: None,
            ui_scale: None,
            engine_windows: Vec::new(),
            scene_previews: Vec::new(),
            split: None,
            dock,
            dock_layout_json: None,
            active_sidebar_view: snapshot.sidebar_view,
            open_parts: snapshot.open_parts.clone(),
            active_bottom_tab: snapshot.bottom_tab,
            engine_open: snapshot.engine_open,
            searches: Vec::new(),
            replacements: Vec::new(),
            saved_at_utc: String::new(),
        }
    }

    /// Produces a restored [`AppSnapshot`] filtering out missing files when `storage` is provided.
    pub fn to_app_snapshot(&self, storage: Option<&dyn SettingsStorage>) -> AppSnapshot {
        let open_files: Vec<PathBuf> = self
            .open_documents
            .iter()
            .map(|d| d.path.clone())
            .filter(|p| storage.is_none_or(|s| s.exists(p)))
            .collect();
        let active_file = self
            .active_document_index
            .and_then(|idx| self.open_documents.get(idx))
            .map(|d| d.path.clone())
            .filter(|p| open_files.iter().any(|open| same_path(open, p)))
            .or_else(|| open_files.first().cloned());

        AppSnapshot {
            workspace_root: self
                .last_workspace
                .clone()
                .filter(|p| storage.is_none_or(|s| s.exists(p))),
            active_file,
            open_files,
            sidebar_view: self.active_sidebar_view,
            open_parts: self.open_parts.clone(),
            sidebar_visible: self.dock.sidebar_visible,
            bottom_tab: self.active_bottom_tab,
            bottom_visible: self.dock.bottom_visible,
            engine_open: self.engine_open,
            code_zoom: 1.0,
        }
    }

    /// Serializes this session into canonical HIDL format (`let session = { ... };`).
    pub fn to_hidl(&self) -> Result<String, SessionError> {
        let docs: Vec<HidlObject> = self
            .open_documents
            .iter()
            .map(|doc| {
                let mut obj = HidlObject::new()
                    .add("path", portable_path_str(&doc.path.to_string_lossy()))
                    .add("pinned", doc.pinned)
                    .add("cursor_line", doc.cursor_line as i32)
                    .add("cursor_column", doc.cursor_column as i32)
                    .add("scroll_pixels", doc.scroll_pixels);
                if let Some(bytes) = doc.unsaved_bytes {
                    obj = obj.add("unsaved_bytes", bytes as f64);
                }
                if let Some(lang) = &doc.language_override {
                    obj = obj.add("language_override", lang.as_str());
                }
                if doc.placeholder {
                    obj = obj.add("placeholder", true);
                }
                if doc.preview {
                    obj = obj.add("preview", true);
                }
                if let Some((name, _)) = GROUPS.iter().find(|(_, groups)| *groups == doc.groups) {
                    obj = obj.add("groups", *name);
                }
                if !doc.folds.ranges.is_empty() {
                    obj = obj.add("folds", doc.folds.text());
                }
                obj
            })
            .collect();

        let engine_windows: Vec<HidlObject> = self
            .engine_windows
            .iter()
            .map(|window| {
                HidlObject::new()
                    .add("project", window.project.to_string_lossy().as_ref())
                    .add("is_out", window.is_out)
                    .add("bounds", bounds_object(&window.bounds))
            })
            .collect();
        let scene_previews: Vec<HidlObject> = self
            .scene_previews
            .iter()
            .map(|preview| {
                let object = HidlObject::new()
                    .add("project", preview.project.to_string_lossy().as_ref())
                    .add("is_open", preview.is_open);
                match preview.size {
                    Some([width, height]) => object.add("width", width).add("height", height),
                    None => object,
                }
            })
            .collect();

        let dock = HidlObject::new()
            .add("sidebar_on_right", self.dock.sidebar_on_right)
            .add("sidebar_visible", self.dock.sidebar_visible)
            .add("properties_visible", self.dock.properties_visible)
            .add("bottom_visible", self.dock.bottom_visible)
            .add("panel_collapsed", self.dock.panel_collapsed)
            .add("left_width", self.dock.left_width)
            .add("right_width", self.dock.right_width)
            .add("bottom_height", self.dock.bottom_height)
            .add("active_side", self.dock.active_side.key());

        let mut root = HidlObject::new()
            .add("version", self.version)
            .add(
                "last_workspace",
                self.last_workspace
                    .as_ref()
                    .map(|p| portable_path_str(&p.to_string_lossy()))
                    .unwrap_or_default(),
            )
            .add(
                "last_solution",
                self.last_solution
                    .as_ref()
                    .map(|p| portable_path_str(&p.to_string_lossy()))
                    .unwrap_or_default(),
            )
            .add("open_documents", docs)
            .add(
                "active_document_index",
                self.active_document_index.map(|i| i as i32).unwrap_or(-1),
            )
            .add("engine_windows", engine_windows)
            .add("scene_previews", scene_previews)
            .add("dock", dock)
            .add("active_sidebar_view", sidebar_view_key(self.active_sidebar_view))
            .add("active_bottom_tab", bottom_tab_key(self.active_bottom_tab))
            .add("engine_open", self.engine_open)
            .add("saved_at_utc", self.saved_at_utc.as_str());

        if let Some(scale) = self.ui_scale.filter(|s| s.is_finite() && *s > 0.0) {
            root = root.add("ui_scale", scale.clamp(LEAST_INTERFACE_SIZE, MOST_INTERFACE_SIZE));
        }
        if let Some(layout_json) = &self.dock_layout_json {
            root = root.add("dock_layout_json", layout_json.as_str());
        }
        for (key, texts) in [("searches", &self.searches), ("replacements", &self.replacements), ("open_parts", &self.open_parts)] {
            if !texts.is_empty() {
                root = root.add(key, texts.clone());
            }
        }
        if let Some(split) = self.split {
            root = root.add(
                "split",
                HidlObject::new()
                    .add("secondary", split.secondary as i32)
                    .add("ratio", split.ratio)
                    .add("focus_secondary", split.focus_secondary)
                    .add("active_left", split.active_left)
                    .add("stacked", split.stacked),
            );
        }

        if let Some(wb) = self.window_bounds {
            root = root.add(
                "window_bounds",
                bounds_object(&wb),
            );
        }

        HidlDocument::new()
            .comment("Session state of the editor: open tabs, active tab, window bounds, dock layout.")
            .declare("session", root, None)
            .write()
            .map_err(|e| SessionError::Parse(e.to_string()))
    }

    /// Parses a `hex_session.hor` string back into [`SessionState`].
    pub fn from_hidl(text: &str) -> Result<Self, SessionError> {
        let globals = run_with_host(text, |name, _| {
            Err(format!("a session file can't call {name}"))
        })
        .map_err(|e| SessionError::Parse(e.to_string()))?;

        let Some((_, Value::Object(entries))) = globals.iter().find(|(k, _)| k == "session") else {
            return Err(SessionError::Parse(
                "The session file must declare `let session = { ... };`".to_string(),
            ));
        };

        let get = |k: &str| entries.iter().find(|(name, _)| name == k).map(|(_, v)| v);
        let version = get("version")
            .and_then(|v| v.as_f64())
            .map(|n| n as i32)
            .unwrap_or(SESSION_VERSION);
        let last_workspace = get("last_workspace")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        let last_solution = get("last_solution")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        let mut recent_folders: Vec<PathBuf> = Vec::new();
        if let Some(Value::Array(items)) = get("recent_folders") {
            for item in items {
                if let Value::String(s) = item
                    && !s.is_empty()
                    && recent_folders.len() < MAX_RECENT
                {
                    let p = PathBuf::from(s);
                    if !recent_folders.iter().any(|existing| same_path(existing, &p)) {
                        recent_folders.push(p);
                    }
                }
            }
        }
        let ui_scale = get("ui_scale")
            .and_then(|v| v.as_f64())
            .map(|s| s as f32)
            .filter(|s| s.is_finite() && *s > 0.0)
            .map(|s| s.clamp(LEAST_INTERFACE_SIZE, MOST_INTERFACE_SIZE));
        let dock_layout_json = get("dock_layout_json")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let active_document_index = get("active_document_index")
            .and_then(|v| v.as_f64())
            .map(|n| n as i32)
            .filter(|&i| i >= 0)
            .map(|i| i as usize);
        let saved_at_utc = get("saved_at_utc")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();

        let mut open_documents = Vec::new();
        if let Some(Value::Array(items)) = get("open_documents") {
            for item in items {
                let Value::Object(props) = item else {
                    continue;
                };
                let path = match props.iter().find(|(k, _)| k == "path") {
                    Some((_, Value::String(s))) if !s.is_empty() => PathBuf::from(s),
                    _ => continue,
                };
                let pinned = props
                    .iter()
                    .find(|(k, _)| k == "pinned")
                    .and_then(|(_, v)| v.as_bool())
                    .unwrap_or(false);
                let preview = props
                    .iter()
                    .find(|(k, _)| k == "preview")
                    .and_then(|(_, v)| v.as_bool())
                    .unwrap_or(false);
                let cursor_line = props
                    .iter()
                    .find(|(k, _)| k == "cursor_line")
                    .and_then(|(_, v)| v.as_f64())
                    .map(|n| n.max(0.0) as usize)
                    .unwrap_or(0);
                let cursor_column = props
                    .iter()
                    .find(|(k, _)| k == "cursor_column")
                    .and_then(|(_, v)| v.as_f64())
                    .map(|n| n.max(0.0) as usize)
                    .unwrap_or(0);
                let unsaved_bytes = props
                    .iter()
                    .find(|(k, _)| k == "unsaved_bytes")
                    .and_then(|(_, v)| v.as_f64())
                    .map(|n| n.max(0.0) as usize);
                let scroll_pixels = props
                    .iter()
                    .find(|(k, _)| k == "scroll_pixels")
                    .and_then(|(_, v)| v.as_f64())
                    .map(|n| n.max(0.0) as f32)
                    .filter(|n| n.is_finite())
                    .unwrap_or(0.0);
                let folds = props.iter().find(|(name, _)| name == "folds").and_then(|(_, folds)| folds.as_str());
                let groups = props.iter().find(|(name, _)| name == "groups").and_then(|(_, groups)| groups.as_str());
                let groups = groups.and_then(|groups| GROUPS.iter().find(|(name, _)| *name == groups));
                let language_override = props
                    .iter()
                    .find(|(k, _)| k == "language_override")
                    .and_then(|(_, v)| v.as_str())
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                let placeholder = props
                    .iter()
                    .find(|(k, _)| k == "placeholder")
                    .and_then(|(_, v)| v.as_bool())
                    .unwrap_or(false);
                open_documents.push(OpenDocumentRef {
                    path,
                    pinned,
                    preview,
                    cursor_line,
                    cursor_column,
                    unsaved_bytes,
                    scroll_pixels,
                    folds: folds.and_then(ClosedFolds::read).unwrap_or_default(),
                    language_override,
                    placeholder,
                    groups: groups.map_or([false; 2], |(_, groups)| *groups),
                });
            }
        }

        let window_bounds = get("window_bounds").and_then(parse_bounds_value);

        let split = match get("split") {
            Some(Value::Object(props)) => {
                let number = |k: &str| {
                    props
                        .iter()
                        .find(|(name, _)| name == k)
                        .and_then(|(_, v)| v.as_f64())
                };
                number("secondary")
                    .filter(|n| *n >= 0.0)
                    .map(|n| n as usize)
                    .filter(|index| *index < open_documents.len())
                    .map(|secondary| SplitSnapshot {
                        secondary,
                        ratio: number("ratio")
                            .map(|r| r as f32)
                            .filter(|r| r.is_finite())
                            .unwrap_or(0.5)
                            .clamp(0.15, 0.85),
                        focus_secondary: props
                            .iter()
                            .find(|(name, _)| name == "focus_secondary")
                            .and_then(|(_, v)| v.as_bool())
                            .unwrap_or(false),
                        active_left: props
                            .iter()
                            .find(|(name, _)| name == "active_left")
                            .and_then(|(_, v)| v.as_bool())
                            .unwrap_or(true),
                        stacked: props
                            .iter()
                            .find(|(name, _)| name == "stacked")
                            .and_then(|(_, v)| v.as_bool())
                            .unwrap_or(false),
                    })
            }
            _ => None,
        };

        let mut engine_windows = Vec::new();
        if let Some(Value::Array(items)) = get("engine_windows") {
            for item in items {
                let Value::Object(props) = item else {
                    continue;
                };
                let of = |name: &str| props.iter().find(|(key, _)| key == name).map(|(_, value)| value);
                let project = of("project").and_then(Value::as_str).filter(|project| !project.is_empty());
                let bounds = of("bounds").and_then(parse_bounds_value).filter(WindowBounds::is_valid);
                if let (Some(project), Some(bounds)) = (project, bounds) {
                    let is_out = of("is_out").and_then(Value::as_bool).unwrap_or(false);
                    engine_windows.push(EngineWindowPlace { project: PathBuf::from(project), is_out, bounds });
                }
            }
        }

        let mut scene_previews = Vec::new();
        if let Some(Value::Array(items)) = get("scene_previews") {
            for item in items {
                let Value::Object(props) = item else {
                    continue;
                };
                let of = |name: &str| props.iter().find(|(key, _)| key == name).map(|(_, value)| value);
                let long = |name: &str| of(name).and_then(Value::as_f64).map(|long| long as f32).filter(|long| *long > 0.0);
                if let Some(project) = of("project").and_then(Value::as_str).filter(|project| !project.is_empty()) {
                    scene_previews.push(ScenePreview {
                        project: PathBuf::from(project),
                        is_open: of("is_open").and_then(Value::as_bool).unwrap_or(false),
                        size: long("width").zip(long("height")).map(|(width, height)| [width, height]),
                    });
                }
            }
        }

        let dock = match get("dock") {
            Some(Value::Object(d)) => {
                let b = |k: &str, default: bool| {
                    d.iter()
                        .find(|(name, _)| name == k)
                        .and_then(|(_, v)| v.as_bool())
                        .unwrap_or(default)
                };
                let f = |k: &str| {
                    d.iter()
                        .find(|(name, _)| name == k)
                        .and_then(|(_, v)| v.as_f64())
                        .map(|n| n as f32)
                        .unwrap_or(0.0)
                };
                DockSnapshot {
                    sidebar_on_right: b("sidebar_on_right", false),
                    sidebar_visible: b("sidebar_visible", true),
                    properties_visible: b("properties_visible", true),
                    bottom_visible: b("bottom_visible", true),
                    panel_collapsed: b("panel_collapsed", true),
                    left_width: f("left_width"),
                    right_width: f("right_width"),
                    bottom_height: f("bottom_height"),
                    active_side: d
                        .iter()
                        .find(|(name, _)| name == "active_side")
                        .and_then(|(_, v)| v.as_str())
                        .and_then(HexSide::parse_key)
                        .unwrap_or(HexSide::Explorer),
                }
            }
            _ => DockSnapshot::default(),
        };

        let active_sidebar_view = get("active_sidebar_view")
            .and_then(|v| v.as_str())
            .map(parse_sidebar_view)
            .unwrap_or(SidebarView::Explorer);
        let active_bottom_tab = get("active_bottom_tab")
            .and_then(|v| v.as_str())
            .map(parse_bottom_tab)
            .unwrap_or(BottomTab::Terminal);
        let engine_open = get("engine_open").and_then(|v| v.as_bool()).unwrap_or(false);
        let texts = |key| match get(key) {
            Some(Value::Array(items)) => items.iter().filter_map(|item| item.as_str().map(str::to_owned)).collect(),
            _ => Vec::new(),
        };

        Ok(Self {
            version,
            last_workspace,
            last_solution,
            recent_folders,
            open_documents,
            active_document_index,
            window_bounds,
            ui_scale,
            engine_windows,
            scene_previews,
            split,
            dock,
            dock_layout_json,
            active_sidebar_view,
            open_parts: texts("open_parts"),
            active_bottom_tab,
            engine_open,
            searches: texts("searches"),
            replacements: texts("replacements"),
            saved_at_utc,
        })
    }

    /// What a window beside the one with the session takes from it: how its panels are, and nothing that is open there.
    fn for_a_window_beside(self) -> Self {
        Self {
            version: self.version,
            recent_folders: self.recent_folders,
            ui_scale: self.ui_scale,
            dock: self.dock,
            dock_layout_json: self.dock_layout_json,
            searches: self.searches,
            replacements: self.replacements,
            ..Self::default()
        }
    }

    /// Loads `hex_session.hor` from caller-supplied storage and path.
    pub fn load_from(
        storage: &dyn SettingsStorage,
        path: &Path,
    ) -> Result<Option<Self>, SessionError> {
        if !storage.exists(path) {
            return Ok(None);
        }
        let text = storage.read(path)?;
        Self::from_hidl(&text).map(Some)
    }

    /// Saves `hex_session.hor` to caller-supplied storage and path.
    pub fn save_to(&self, storage: &dyn SettingsStorage, path: &Path) -> Result<(), SessionError> {
        let text = self.to_hidl()?;
        storage.write(path, &text)?;
        Ok(())
    }
}

/// The texts of the search boxes that go into a session. A whole page that somebody pasted there doesn't.
fn worth_keeping(texts: Recalled) -> Vec<String> {
    let mut texts = texts.all();
    texts.retain(|text| text.len() <= 1000);
    texts
}

fn bounds_object(bounds: &WindowBounds) -> HidlObject {
    HidlObject::new()
        .add("x", bounds.x)
        .add("y", bounds.y)
        .add("width", bounds.width)
        .add("height", bounds.height)
        .add("maximized", bounds.maximized)
}

fn parse_bounds_value(value: &Value) -> Option<WindowBounds> {
    let Value::Object(props) = value else {
        return None;
    };
    let num = |k: &str, d: f32| {
        props
            .iter()
            .find(|(name, _)| name == k)
            .and_then(|(_, v)| v.as_f64())
            .map(|n| n as f32)
            .unwrap_or(d)
    };
    let bounds = WindowBounds {
        x: num("x", 0.0),
        y: num("y", 0.0),
        width: num("width", DAWN_REF_WIDTH),
        height: num("height", DAWN_REF_HEIGHT),
        maximized: props
            .iter()
            .find(|(name, _)| name == "maximized")
            .and_then(|(_, v)| v.as_bool())
            .unwrap_or(false),
    };
    bounds.is_valid().then_some(bounds)
}

fn sidebar_view_key(view: SidebarView) -> &'static str {
    match view {
        SidebarView::Explorer => "explorer",
        SidebarView::Search => "search",
        SidebarView::SourceControl => "source_control",
        SidebarView::Tools => "tools",
        SidebarView::Settings => "settings",
    }
}

fn parse_sidebar_view(key: &str) -> SidebarView {
    match key {
        "search" => SidebarView::Search,
        "source_control" | "git" => SidebarView::SourceControl,
        "tools" => SidebarView::Tools,
        "settings" => SidebarView::Settings,
        _ => SidebarView::Explorer,
    }
}

fn bottom_tab_key(tab: BottomTab) -> &'static str {
    match tab {
        BottomTab::Terminal => "terminal",
        BottomTab::Problems => "problems",
        BottomTab::Output => "output",
        BottomTab::DebugConsole => "debug_console",
    }
}

fn parse_bottom_tab(key: &str) -> BottomTab {
    match key {
        "problems" => BottomTab::Problems,
        "output" => BottomTab::Output,
        "debug_console" => BottomTab::DebugConsole,
        _ => BottomTab::Terminal,
    }
}

fn same_path(a: &Path, b: &Path) -> bool {
    if cfg!(windows) {
        a.to_string_lossy()
            .replace('/', "\\")
            .eq_ignore_ascii_case(&b.to_string_lossy().replace('/', "\\"))
    } else {
        a == b
    }
}


// ---- Production startup / incremental / close session controller --------------------------------

/// Caller-supplied paths for all Hex persistence files (never defaults to real `%APPDATA%`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionPaths {
    pub settings_file: PathBuf,
    pub legacy_settings_file: Option<PathBuf>,
    pub keys_file: PathBuf,
    pub legacy_keys_file: Option<PathBuf>,
    pub recent_file: PathBuf,
    pub recent_folders_file: PathBuf,
    pub session_file: PathBuf,
    /// Locked by the window that writes the session.
    pub session_lock: PathBuf,
    /// There while a start isn't done, see [`Start`].
    pub start_file: PathBuf,
    pub dock_layout_file: PathBuf,
    pub backups_folder: PathBuf,
    /// Hex's texts, `localisation/en-gb.hor` (what a user changes to say things their way).
    pub text_file: PathBuf,
}

impl SessionPaths {
    /// Builds canonical file names under a caller-owned root directory.
    pub fn under(root: impl AsRef<Path>) -> Self {
        let dir = root.as_ref();
        Self {
            settings_file: dir.join(SETTINGS_FILE),
            legacy_settings_file: Some(dir.join(LEGACY_FILE)),
            keys_file: dir.join(KEYS_FILE),
            legacy_keys_file: Some(dir.join(LEGACY_KEYS_FILE)),
            recent_file: dir.join(RECENT_FILE),
            recent_folders_file: dir.join(RECENT_FOLDERS_FILE),
            session_file: dir.join(SESSION_FILE),
            session_lock: dir.join(SESSION_LOCK),
            start_file: dir.join(START_FILE),
            dock_layout_file: dir.join(DOCK_LAYOUT_FILE),
            backups_folder: dir.join("backups"),
            text_file: dir.join("localisation").join(TEXT_FILE),
        }
    }
}

/// Summary produced by [`SessionController::startup`].
#[derive(Debug, Clone, Default)]
pub struct StartupReport {
    pub resolved_workspace: Option<PathBuf>,
    pub resolved_solution: Option<PathBuf>,
    pub restored_documents: usize,
    pub skipped_documents: Vec<PathBuf>,
    /// What became of the unsaved text of a Hex that did not end properly.
    pub backups: BackupRestoreReport,
    pub window_bounds: Option<WindowBounds>,
    /// Which panels were open in the last run and how wide they were (`None` without a session, then the settings say it).
    pub panels: Option<DockSnapshot>,
    /// The side bar view and bottom panel tab of the last run (`None` without a session).
    pub sidebar_view: Option<SidebarView>,
    pub open_parts: Vec<String>,
    pub bottom_tab: Option<BottomTab>,
    /// The last run ended in the Engine workspace.
    pub engine_open: bool,
    /// How many starts right before this one ended before they were done.
    pub failed_starts: u32,
    /// What was open last and isn't opened now, since the start before didn't get done.
    pub left_out: Option<Box<SessionState>>,
    /// Files a preview shows (pictures) that were open: the host opens them as picture tabs, in
    /// this order, then puts the active tab back with [`Self::active_path`].
    pub placeholders: Vec<PathBuf>,
    /// Command line files that are not text, with their line and column counted from one. The host
    /// opens them as it opens any file, which asks first.
    pub binary_files: Vec<(PathBuf, Option<usize>, Option<usize>)>,
    /// Path of the tab that was active in the last run, whatever kind of tab it was.
    pub active_path: Option<PathBuf>,
    pub ui_scale: f32,
    pub used_legacy_settings: bool,
    pub migrated_appearance: bool,
    /// Files that people write by hand and that have a mistake. What could be read of them counts.
    pub mistakes: Vec<FileMistake>,
    pub warnings: Vec<String>,
}

/// Summary produced by [`SessionController::shutdown`] or [`SessionController::save_session_now`].
#[derive(Debug, Clone, Default)]
pub struct SessionSaveReport {
    pub settings_saved: bool,
    pub workspace_saved: bool,
    pub keys_saved: bool,
    pub recent_saved: bool,
    pub session_saved: bool,
    pub dock_saved: bool,
    pub backups_written: usize,
    pub credential_warning: Option<CredentialError>,
    pub errors: Vec<String>,
}

/// Opens the files of a session in their order, each as it was left, and the split of the editor.
fn bring_back(session: &SessionState, storage: &dyn SettingsStorage, editor: &mut Editor, report: &mut StartupReport) {
    let documents = &session.open_documents;
    // Restore open documents in exact persisted order with pin, caret, scroll, language.
    let mut active_target_index: Option<usize> = None;
    // Tab id of each restored entry by its place in the saved list, for the split.
    let mut restored_tabs: Vec<Option<TabId>> = vec![None; documents.len()];
    for (saved_idx, doc) in documents.iter().enumerate() {
        if !storage.exists(&doc.path) {
            report.skipped_documents.push(doc.path.clone());
            continue;
        }
        if session.active_document_index == Some(saved_idx) {
            report.active_path = Some(doc.path.clone());
        }
        // A picture is no text: the host opens it as a picture tab.
        if doc.placeholder {
            report.placeholders.push(doc.path.clone());
            report.restored_documents += 1;
            continue;
        }
        // A binary file that was open was opened as text, so it is not asked about again.
        let opened = match editor.open(&doc.path) {
            Err(EditorError::BinaryFile { .. }) => editor.open_binary_as_text(&doc.path),
            opened => opened,
        };
        match opened {
            Ok(tab_id) => {
                if let Some((tab_pos, _)) = editor.tab_by_id(tab_id) {
                    // Only pinned tabs: unpinning a tab also moves it, to the front.
                    if doc.pinned {
                        let _ = editor.pin_tab(tab_pos, true);
                    } else if doc.preview {
                        editor.restore_preview(tab_id);
                    }
                    if let Some(lang) = &doc.language_override {
                        let _ = editor.set_active_language_id(Some(lang));
                    }
                    editor.go_to_position(doc.cursor_line, doc.cursor_column);
                    if let Some(tab) = editor.tab_by_id_mut(tab_id) {
                        // Before the text is scrolled, since what is folded takes no room.
                        doc.folds.close_in(tab.editor_mut());
                        if doc.scroll_pixels > 0.0 {
                            tab.editor_mut().set_scroll_pixels(doc.scroll_pixels);
                        }
                    }
                    if session.active_document_index == Some(saved_idx) {
                        active_target_index = Some(tab_pos);
                    }
                    restored_tabs[saved_idx] = Some(tab_id);
                    report.restored_documents += 1;
                }
            }
            Err(err) => {
                report.skipped_documents.push(doc.path.clone());
                report
                    .warnings
                    .push(format!("Can't restore '{}': {err}", doc.path.display()));
            }
        }
    }
    if let Some(active_idx) = active_target_index {
        let _ = editor.select_tab(active_idx);
    }

    // The split editor: the active document stays the first pane, the saved second one
    // opens beside it.
    if let Some(split) = session.split
        && active_target_index.is_some()
        && let Some(Some(secondary)) = restored_tabs.get(split.secondary).copied()
        && editor.open_to_side(secondary)
    {
        editor.set_split_ratio(split.ratio);
        editor.set_split_stacked(split.stacked);
        editor.set_active_pane_left(split.active_left);
        editor.focus_split_pane(split.focus_secondary);
        // A session of before the groups had tabs of their own names none, so all are where the active one is.
        let here = usize::from(!split.active_left);
        let groups = documents.iter().zip(&restored_tabs).enumerate().filter_map(|(place, (doc, tab))| {
            let group = if place == split.secondary { 1 - here } else { here };
            let usual = [group == 0, group == 1];
            Some(((*tab)?, if doc.groups == [false; 2] { usual } else { doc.groups }))
        });
        editor.restore_groups(groups);
    }
}

/// Whether a window of Hex has the session in the data folder `root` now.
pub fn has_a_window(root: &Path) -> bool {
    let mut claim = Claim::default();
    claim.ask(&root.join(SESSION_LOCK));
    claim.is_beside()
}

/// Coordinates startup restore, incremental auto-save/backup ticks, and clean shutdown save
/// using caller-supplied storage, paths, and [`CredentialStore`].
///
/// `SessionController::default()` performs zero disk I/O and never touches user data.
pub struct SessionController {
    paths: Option<SessionPaths>,
    storage: Option<Rc<dyn SettingsStorage>>,
    credential_store: Rc<dyn CredentialStore>,
    recent_files: Recents,
    recent_folders: Recents,
    claim: Claim,
    start: Start,
    backups: UnsavedBackups,
    /// What [`Self::watch`] saw last.
    watched: Option<u64>,
    copies_due: Option<Instant>,
    session_due: Option<Instant>,
    session_checked: Instant,
    /// The panels as the last run left them. Nobody chose them in the settings, so they are kept out of the settings file.
    panels: Option<DockSnapshot>,
    last_saved_session: Option<SessionState>,
    last_saved_dock_json: Option<String>,
    /// Pictures shown in tabs of their own that have no path of their own in the editor (the host
    /// sets them with [`Self::set_picture_tabs`]).
    pictures: Vec<(TabId, PathBuf)>,
    engine_windows: Vec<EngineWindowPlace>,
    scene_previews: Vec<ScenePreview>,
    dirty: bool,
}

impl Default for SessionController {
    fn default() -> Self {
        Self::new()
    }
}

impl SessionController {
    /// Creates an inert controller with no disk paths or storage attached.
    pub fn new() -> Self {
        Self {
            paths: None,
            storage: None,
            credential_store: Rc::new(UnavailableCredentialStore),
            recent_files: Recents::default(),
            recent_folders: Recents::default(),
            claim: Claim::default(),
            start: Start::default(),
            backups: UnsavedBackups::new(None),
            watched: None,
            copies_due: None,
            session_due: None,
            session_checked: Instant::now(),
            panels: None,
            last_saved_session: None,
            last_saved_dock_json: None,
            pictures: Vec::new(),
            engine_windows: Vec::new(),
            scene_previews: Vec::new(),
            dirty: false,
        }
    }

    pub fn with_paths(mut self, paths: SessionPaths) -> Self {
        self.backups.set_folder(Some(paths.backups_folder.clone()));
        self.paths = Some(paths);
        self
    }

    pub fn with_storage(mut self, storage: Rc<dyn SettingsStorage>) -> Self {
        self.storage = Some(storage);
        self
    }

    pub fn with_credential_store(mut self, store: Rc<dyn CredentialStore>) -> Self {
        self.credential_store = store;
        self
    }

    pub fn paths(&self) -> Option<&SessionPaths> {
        self.paths.as_ref()
    }

    /// Where the Settings window writes a change, as soon as it is made.
    pub fn files(&self) -> Option<SettingsFiles> {
        let (paths, storage) = (self.paths.as_ref()?, self.storage.as_ref()?);
        Some(SettingsFiles {
            storage: Rc::clone(storage),
            settings: paths.settings_file.clone(),
            keys: paths.keys_file.clone(),
            secrets: Rc::clone(&self.credential_store),
        })
    }

    /// Asks for the session, before [`Self::startup`]. Another window may have it.
    pub fn claim_session(&mut self) {
        if let Some(paths) = &self.paths {
            self.claim.ask(&paths.session_lock);
        }
    }

    /// Whether the session belongs to another window.
    pub fn is_beside(&self) -> bool {
        self.claim.is_beside()
    }

    /// Once in every frame, with the time in milliseconds. After how long it wants one, `None` when the start is done.
    pub fn start_tick(&mut self, now: u64) -> Option<u64> {
        self.start.tick(now)
    }

    /// Hex ends, and not by a crash.
    pub fn start_is_done(&mut self) {
        self.start.done();
    }

    pub fn recent_files(&self) -> &RecentFiles {
        self.recent_files.list()
    }

    pub fn recent_folders(&self) -> &RecentFiles {
        self.recent_folders.list()
    }

    pub fn backups_mut(&mut self) -> &mut UnsavedBackups {
        &mut self.backups
    }

    pub fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    /// The pictures open in tabs of their own whose editor tab has no path: `(tab, file)`. They are
    /// saved with the open documents and come back as picture tabs.
    pub fn set_picture_tabs(&mut self, pictures: Vec<(TabId, PathBuf)>) {
        self.pictures = pictures;
    }

    /// The window of the Engine workspace for a project, as it was the last time.
    pub fn engine_window(&self, project: &Path) -> Option<&EngineWindowPlace> {
        self.engine_windows.iter().find(|window| window.project == project)
    }

    pub fn keep_engine_window(&mut self, window: EngineWindowPlace) {
        if self.engine_window(&window.project) != Some(&window) {
            self.engine_windows.retain(|kept| kept.project != window.project);
            self.engine_windows.insert(0, window);
            self.engine_windows.truncate(MOST_ENGINE_WINDOWS);
            self.dirty = true;
        }
    }

    /// The preview of scenes in a project, as it was left.
    pub fn scene_preview(&self, project: &Path) -> Option<&ScenePreview> {
        self.scene_previews.iter().find(|preview| preview.project == project)
    }

    pub fn keep_scene_preview(&mut self, preview: ScenePreview) {
        if self.scene_preview(&preview.project) != Some(&preview) {
            self.scene_previews.retain(|kept| kept.project != preview.project);
            self.scene_previews.insert(0, preview);
            self.scene_previews.truncate(MOST_ENGINE_WINDOWS);
            self.dirty = true;
        }
    }

    pub fn remember_file(&mut self, path: impl Into<PathBuf>) {
        self.recent_files.remember(path.into());
        self.dirty = true;
    }

    pub fn remember_folder(&mut self, folder: impl Into<PathBuf>) {
        self.recent_folders.remember(folder.into());
        self.dirty = true;
    }

    /// Whether this file or folder was open lately.
    #[must_use]
    pub fn is_recent(&self, path: &Path) -> bool {
        let mut all = self.recent_files.list().entries().iter().chain(self.recent_folders.list().entries());
        all.any(|entry| same_path(entry, path))
    }

    /// Takes a file or folder that isn't there any more out of the recent ones.
    pub fn forget_recent(&mut self, path: &Path) {
        self.recent_files.forget(path);
        self.recent_folders.forget(path);
        self.dirty = true;
    }

    pub fn clear_recent(&mut self) {
        self.recent_files.clear();
        self.recent_folders.clear();
        self.dirty = true;
    }

    /// Migrates a document's recovery backup after `Editor::retarget_path(old, new)` succeeded.
    /// Call only once the tab is open at `new_path`; the old backup is removed only after the
    /// new one was written (see [`UnsavedBackups::retarget`]).
    pub fn retarget_backup(
        &mut self,
        editor: &Editor,
        old_path: &Path,
        new_path: &Path,
    ) -> BackupRetarget {
        let outcome = self.backups.retarget(editor, old_path, new_path);
        self.dirty = true;
        outcome
    }

    /// Captures live session state including tab order, pinned flags, caret, scroll,
    /// language overrides, active tab, recent folders, window bounds, UI scale, and dock JSON.
    pub fn capture_session(
        &self,
        settings: &HexSettings,
        editor: &Editor,
        dock: &Dock,
        snapshot: &AppSnapshot,
        window_bounds: Option<WindowBounds>,
        ui_scale: Option<f32>,
        solution_path: Option<&Path>,
    ) -> SessionState {
        let mut open_documents = Vec::with_capacity(editor.tab_count());
        // The editor tab of every entry of `open_documents`, to find the active and split ones.
        let mut tab_ids: Vec<TabId> = Vec::with_capacity(editor.tab_count());
        for tab in editor.tabs() {
            // A diff is a view of two files, not a file to open again.
            if tab.is_diff() {
                continue;
            }
            // A picture in a tab of its own has the file the host said, not a path of the editor's.
            let picture = self
                .pictures
                .iter()
                .find(|(id, _)| *id == tab.id())
                .map(|(_, path)| path.clone());
            let (path, placeholder) = match (tab.path(), picture) {
                (Some(path), _) => (path.to_path_buf(), tab.is_placeholder()),
                (None, Some(path)) => (path, true),
                (None, None) => continue,
            };
            let caret = tab.caret();
            tab_ids.push(tab.id());
            open_documents.push(OpenDocumentRef {
                path,
                pinned: tab.is_pinned(),
                preview: tab.is_preview(),
                cursor_line: caret.line,
                cursor_column: caret.column,
                unsaved_bytes: tab.is_dirty().then(|| tab.document().byte_len()),
                scroll_pixels: if placeholder { 0.0 } else { tab.editor().scroll_pixels().max(0.0) },
                folds: ClosedFolds::of(tab.document()),
                language_override: tab.language_override().map(str::to_string),
                placeholder,
                groups: if editor.is_split() { tab.groups() } else { [false; 2] },
            });
        }
        let active_document_index = editor
            .active_tab()
            .map(|active| active.id())
            .and_then(|active| tab_ids.iter().position(|id| *id == active));
        let split = editor.split_tabs().1.and_then(|secondary| {
            let index = tab_ids.iter().position(|id| *id == secondary)?;
            // A split with its other half beyond what is saved is not worth keeping.
            (active_document_index.is_some()
                && (active_document_index != Some(index) || editor.is_twin()))
            .then(|| SplitSnapshot {
                secondary: index,
                ratio: editor.split_ratio(),
                focus_secondary: editor.focused_tab_id() == Some(secondary),
                active_left: editor.active_pane_is_left(),
                stacked: editor.is_split_stacked(),
            })
        });

        let mut dock_snap = self.panels.clone().unwrap_or_else(|| DockSnapshot::from_settings(settings));
        dock_snap.sidebar_visible = snapshot.sidebar_visible;
        dock_snap.bottom_visible = snapshot.bottom_visible;
        dock_snap.active_side = HexSide::from_sidebar_view(snapshot.sidebar_view);

        let dock_layout_json = dock.save_layout_json().ok();
        let resolved_scale = ui_scale
            .filter(|s| s.is_finite() && *s > 0.0)
            .map(|s| s.clamp(LEAST_INTERFACE_SIZE, MOST_INTERFACE_SIZE))
            .or(Some(settings.interface_size));

        SessionState {
            version: SESSION_VERSION,
            last_workspace: snapshot.workspace_root.clone(),
            last_solution: solution_path.map(Path::to_path_buf),
            recent_folders: Vec::new(),
            open_documents,
            active_document_index,
            window_bounds,
            ui_scale: resolved_scale,
            engine_windows: self.engine_windows.clone(),
            scene_previews: self.scene_previews.clone(),
            split,
            dock: dock_snap,
            dock_layout_json,
            active_sidebar_view: snapshot.sidebar_view,
            open_parts: snapshot.open_parts.clone(),
            active_bottom_tab: snapshot.bottom_tab,
            engine_open: snapshot.engine_open,
            searches: worth_keeping(Recalled::Searches),
            replacements: worth_keeping(Recalled::Replacements),
            saved_at_utc: String::new(),
        }
    }

    /// Minimal startup hook: loads settings, keybindings, recent files, dock layout,
    /// previous session (if `reopen_last`), workspace overrides, and recoverable backups.
    ///
    /// The unsaved text of a Hex that is gone is only taken over when the host has started
    /// [`Self::backups_mut`] and `recover` says so.
    #[allow(clippy::too_many_arguments)]
    pub fn startup(
        &mut self,
        settings: &mut HexSettings,
        keybindings: &mut Keybindings,
        editor: &mut Editor,
        dock: &mut Dock,
        cli_folder: Option<&Path>,
        cli_files: &[(PathBuf, Option<usize>, Option<usize>)],
        cli_scale: Option<f32>,
        recover: bool,
        follows_system_by_default: bool,
    ) -> StartupReport {
        let mut report = StartupReport {
            ui_scale: settings.interface_size,
            ..StartupReport::default()
        };
        let (Some(paths), Some(storage)) = (self.paths.clone(), self.storage.clone()) else {
            report.resolved_workspace = cli_folder.map(Path::to_path_buf);
            if let Some(scale) = cli_scale {
                report.ui_scale = scale.clamp(LEAST_INTERFACE_SIZE, MOST_INTERFACE_SIZE);
            }
            return report;
        };

        // 1. User settings (with optional legacy hex_settings.hor fallback).
        let loaded = load_with_legacy(
            storage.as_ref(),
            &paths.settings_file,
            paths.legacy_settings_file.as_deref(),
            true,
            follows_system_by_default,
        );
        report.used_legacy_settings = loaded.used_legacy;
        report.migrated_appearance = loaded.migrated_appearance;
        report.mistakes.extend(loaded.mistake);
        *settings = loaded.settings;

        // 1b. Hex's texts, when the user has a file of their own (the English is in the code).
        if let Err(err) = load_texts(storage.as_ref(), &paths.text_file) {
            report.warnings.push(format!("Can't read the localization file: {err}"));
        }

        // 2. Keybindings (dawn_keys.hor) + Visual Studio layer.
        keybindings.apply_layer(settings.visual_studio_keys, true);
        if let Err(err) = keybindings.load_from(storage.as_ref(), &paths.keys_file) {
            match err {
                KeybindingsError::Mistake(mistake) => report.mistakes.push(mistake),
                other => report.warnings.push(other.to_string()),
            }
        }

        // 3. Recent files and folders.
        if let Err(err) = self.recent_files.read(storage.as_ref(), &paths.recent_file) {
            report.warnings.push(err.to_string());
        }
        let has_folders = self.recent_folders.read(storage.as_ref(), &paths.recent_folders_file).unwrap_or_else(|err| {
            report.warnings.push(err.to_string());
            true
        });

        // 4. Dock layout fallback file (dawn_panels.json).
        if storage.exists(&paths.dock_layout_file)
            && let Ok(json) = storage.read(&paths.dock_layout_file)
        {
            if let Err(err) = dock.load_layout_json(&json) {
                report.warnings.push(format!("Dock layout ignored: {err}"));
            } else {
                self.last_saved_dock_json = Some(json);
            }
        }

        // A window beside another one opens nothing of the last session.
        if !self.is_beside() {
            report.failed_starts = self.start.begin(&paths.start_file);
        }
        let is_careful = report.failed_starts > 0;

        // 5. Session restore (only when settings.reopen_last is enabled).
        let mut session_loaded: Option<SessionState> = None;
        {
            match SessionState::load_from(storage.as_ref(), &paths.session_file) {
                Ok(Some(session)) => {
                    self.engine_windows = session.engine_windows.clone();
                    self.scene_previews = session.scene_previews.clone();
                    if self.is_beside() {
                        // Where they were is worth knowing, but they belong to the other Hex.
                        self.engine_windows.iter_mut().for_each(|window| window.is_out = false);
                    }
                    if !has_folders {
                        for folder in session.recent_folders.iter().rev() {
                            self.recent_folders.remember(folder.clone());
                        }
                    }
                    let session = if self.is_beside() { session.for_a_window_beside() } else { session };
                    session_loaded = settings.reopen_last.then_some(session);
                }
                Ok(None) => {}
                Err(err) => report.warnings.push(err.to_string()),
            }
        }

        if let Some(session) = session_loaded {
            self.panels = Some(session.dock.clone());
            report.panels = Some(session.dock.clone());
            if let Some(layout_json) = &session.dock_layout_json
                && let Err(err) = dock.load_layout_json(layout_json)
            {
                report
                    .warnings
                    .push(format!("Dock layout of the session ignored: {err}"));
            }
            report.window_bounds = session.window_bounds;
            report.sidebar_view = Some(session.active_sidebar_view);
            report.open_parts.clone_from(&session.open_parts);
            report.bottom_tab = Some(session.active_bottom_tab);
            report.engine_open = session.engine_open && !is_careful;
            Recalled::Searches.restore(session.searches.clone());
            Recalled::Replacements.restore(session.replacements.clone());
            if let Some(scale) = session.ui_scale {
                report.ui_scale = scale.clamp(LEAST_INTERFACE_SIZE, MOST_INTERFACE_SIZE);
            }
            if cli_folder.is_none() && !is_careful {
                if let Some(ws) = &session.last_workspace
                    && storage.exists(ws)
                {
                    report.resolved_workspace = Some(ws.clone());
                }
                if let Some(sln) = &session.last_solution
                    && storage.exists(sln)
                {
                    report.resolved_solution = Some(sln.clone());
                }
            }

            // Another folder on the command line starts with its own tabs, not with the last one's.
            let elsewhere = matches!(
                (cli_folder, session.last_workspace.as_deref()),
                (Some(asked), Some(last)) if !same_path(asked, last)
            );
            if !elsewhere && !is_careful {
                bring_back(&session, storage.as_ref(), editor, &mut report);
            } else if !elsewhere && recover {
                let mut left = session.clone();
                left.last_workspace = left.last_workspace.filter(|folder| cli_folder.is_none() && storage.exists(folder));
                report.left_out = Some(Box::new(left));
            }
            self.last_saved_session = Some(session);
        }

        // CLI arguments always take precedence over restored session state.
        if let Some(folder) = cli_folder {
            report.resolved_workspace = Some(folder.to_path_buf());
            self.recent_folders.remember(folder.to_path_buf());
        }
        if let Some(scale) = cli_scale {
            report.ui_scale = scale.clamp(LEAST_INTERFACE_SIZE, MOST_INTERFACE_SIZE);
        } else if report.ui_scale <= 0.0 {
            report.ui_scale = settings.interface_size;
        }

        // 6. Load workspace overrides (.hex/settings.hor) for the resolved folder.
        if let Some(folder) = report.resolved_workspace.as_deref() {
            report.mistakes.extend(settings.load_workspace(Some(folder), storage.as_ref()));
        }

        // 7. The unsaved text of a Hex that did not end properly.
        if recover {
            let (mut entries, unreadable) = self.backups.take_over();
            let mut not_opened = Vec::new();
            if report.failed_starts >= TEXT_WAITS_AFTER {
                not_opened = std::mem::take(&mut entries).into_iter().map(|entry| self.backups.keep_aside(entry)).collect();
            }
            // The caret may have moved on since the text was copied, and then the session is the newer
            // one. When the texts are not the same, the copy of a later one was still being written.
            let saved = fs::metadata(&paths.session_file).and_then(|m| m.modified());
            let session = self.last_saved_session.as_ref();
            let newer = |path: &Path, copied: SystemTime, bytes: usize| {
                if !saved.as_ref().is_ok_and(|saved| *saved > copied) {
                    return None;
                }
                let mut documents = session?.open_documents.iter();
                let document = documents.find(|document| same_path(&document.path, path))?;
                (document.unsaved_bytes == Some(bytes))
                    .then(|| TextPosition::new(document.cursor_line, document.cursor_column))
            };
            let (scenes, entries) = entries.into_iter().partition(|entry| entry.scene);
            report.backups = self.backups.restore_into_editor(entries, editor, &newer);
            report.backups.scenes = scenes;
            report.backups.unreadable = unreadable;
            report.backups.not_opened = not_opened;
        }

        // What came back with its unsaved text is open.
        if let Some(left) = &mut report.left_out {
            let is_open = |path: &Path| editor.tabs().iter().any(|tab| tab.path().is_some_and(|open| same_path(open, path)));
            let is_there = |document: &OpenDocumentRef| is_open(&document.path) || !storage.exists(&document.path);
            if left.last_workspace.is_none() && left.open_documents.iter().all(is_there) {
                report.left_out = None;
            }
        }

        // 8. Explicit CLI files open last so they stay active in front of restored tabs.
        for (path, line_1based, col_1based) in cli_files {
            match editor.open(path) {
                Ok(_) => {}
                Err(EditorError::BinaryFile { .. }) => {
                    report
                        .binary_files
                        .push((path.clone(), *line_1based, *col_1based));
                    continue;
                }
                Err(err) => {
                    report
                        .warnings
                        .push(format!("Can't open '{}': {err}", path.display()));
                    continue;
                }
            }
            if let Some(line) = line_1based {
                let col = col_1based.unwrap_or(1).saturating_sub(1);
                editor.go_to_position(line.saturating_sub(1), col);
            }
            self.recent_files.remember(path.clone());
        }

        report
    }

    /// Opens the files that were left out, see [`StartupReport::left_out`].
    pub fn bring_back(&self, left: &SessionState, editor: &mut Editor) -> StartupReport {
        let mut report = StartupReport::default();
        if let Some(storage) = &self.storage {
            bring_back(left, storage.as_ref(), editor, &mut report);
        }
        report
    }

    /// Looks whether a text or the open tabs changed, once a frame. `shown` has the versions of the
    /// texts that are in the window and so not in their tabs. All waiting goes by the clock: a window
    /// at rest draws no frames, and the first one after a rest counts as a sixtieth of a second
    /// however long it was.
    pub fn watch(&mut self, editor: &Editor, shown: [Option<u64>; 3], now: Instant) {
        let mut sum = std::hash::DefaultHasher::new();
        shown.hash(&mut sum);
        editor.active_tab().map(|tab| tab.id()).hash(&mut sum);
        for tab in editor.tabs() {
            let version = match tab.diff() {
                Some(diff) => diff.right_editor().document().version(),
                None => tab.document().version(),
            };
            (tab.id(), version).hash(&mut sum);
        }
        let sum = sum.finish();
        if self.watched != Some(sum) {
            self.watched = Some(sum);
            self.copies_due.get_or_insert(now + BACKUP_AFTER);
            self.session_due.get_or_insert(now + SESSION_SAVE_EVERY);
        }
    }

    /// Whether [`Self::tick`] has something to do, which needs every tab to hold its own editor.
    pub fn is_due(&self, now: Instant) -> bool {
        let past = |due: Option<Instant>| due.is_some_and(|due| due <= now);
        self.storage.is_some()
            && (past(self.copies_due)
                || past(self.session_due)
                || now.duration_since(self.session_checked) >= SESSION_SAVE_EVERY)
    }

    /// How long until this wants a frame, `None` when nothing is on its way.
    pub fn wants_frame_in(&self, now: Instant) -> Option<Duration> {
        self.storage.as_ref()?;
        let written = self
            .backups
            .is_waiting()
            .then(|| now + Duration::from_millis(200));
        [self.copies_due, self.session_due, written]
            .into_iter()
            .flatten()
            .min()
            .map(|due| due.saturating_duration_since(now))
    }

    /// What the disk said about the copies: the tabs that could not be kept, and why.
    pub fn copies_failed(&mut self, now: Instant) -> Option<(Vec<String>, io::Error)> {
        let failed = self.backups.poll();
        if self.backups.has_failed() {
            self.copies_due.get_or_insert(now + BACKUP_AGAIN);
        }
        failed
    }

    /// Hands unsaved text to the disk a second after it changed, and writes `hex_session.hor` and
    /// `dawn_panels.json` every three seconds when they changed.
    #[allow(clippy::too_many_arguments)]
    pub fn tick(
        &mut self,
        now: Instant,
        settings: &HexSettings,
        editor: &Editor,
        dock: &Dock,
        snapshot: &AppSnapshot,
        window_bounds: Option<WindowBounds>,
        ui_scale: Option<f32>,
        solution_path: Option<&Path>,
    ) {
        if self.storage.is_none() {
            return;
        }
        let session_due = self.session_due.is_some_and(|due| due <= now)
            || now.duration_since(self.session_checked) >= SESSION_SAVE_EVERY;
        // Before the session, so that its carets are never of a text that no copy has.
        if session_due || self.copies_due.is_some_and(|due| due <= now) {
            self.copies_due = None;
            self.backups.sync_editor(editor);
        }
        if session_due {
            self.session_due = None;
            self.session_checked = now;
            let _ = self.save_session_if_changed(
                settings,
                editor,
                dock,
                snapshot,
                window_bounds,
                ui_scale,
                solution_path,
            );
        }
    }

    /// Saves `hex_session.hor`, `dawn_panels.json` and the recent files and folders only when changed. While the session
    /// belongs to another window only the last two.
    #[allow(clippy::too_many_arguments)]
    pub fn save_session_if_changed(
        &mut self,
        settings: &HexSettings,
        editor: &Editor,
        dock: &Dock,
        snapshot: &AppSnapshot,
        window_bounds: Option<WindowBounds>,
        ui_scale: Option<f32>,
        solution_path: Option<&Path>,
    ) -> SessionSaveReport {
        let mut report = SessionSaveReport::default();
        let (Some(paths), Some(storage)) = (self.paths.clone(), self.storage.clone()) else {
            return report;
        };
        if self.is_beside() {
            self.claim_session();
        }
        if self.is_beside() {
            if std::mem::take(&mut self.dirty) {
                self.save_recent(storage.as_ref(), &paths, &mut report);
            }
            return report;
        }

        let captured = self.capture_session(
            settings,
            editor,
            dock,
            snapshot,
            window_bounds,
            ui_scale,
            solution_path,
        );

        if let Some(json) = &captured.dock_layout_json
            && self.last_saved_dock_json.as_deref() != Some(json.as_str())
        {
            match storage.write(&paths.dock_layout_file, json) {
                Ok(()) => {
                    self.last_saved_dock_json = Some(json.clone());
                    report.dock_saved = true;
                }
                Err(err) => report.errors.push(format!("Can't save the dock layout: {err}")),
            }
        }

        if self.last_saved_session.as_ref() != Some(&captured) || self.dirty {
            match captured.save_to(storage.as_ref(), &paths.session_file) {
                Ok(()) => {
                    self.last_saved_session = Some(captured);
                    report.session_saved = true;
                }
                Err(err) => report.errors.push(err.to_string()),
            }
            self.save_recent(storage.as_ref(), &paths, &mut report);
            self.dirty = false;
        }

        report
    }

    fn save_recent(&mut self, storage: &dyn SettingsStorage, paths: &SessionPaths, report: &mut SessionSaveReport) {
        report.recent_saved = true;
        for (list, file) in [(&mut self.recent_files, &paths.recent_file), (&mut self.recent_folders, &paths.recent_folders_file)] {
            if let Err(err) = list.save(storage, file) {
                report.recent_saved = false;
                report.errors.push(err.to_string());
            }
        }
    }

    /// Minimal close/shutdown hook: persists session, dock layout, recents, user settings
    /// (with secret protection), workspace overrides, hand keybindings, and dirty-tab backups.
    #[allow(clippy::too_many_arguments)]
    pub fn shutdown(
        &mut self,
        settings: &mut HexSettings,
        keybindings: &Keybindings,
        editor: &Editor,
        dock: &Dock,
        snapshot: &AppSnapshot,
        window_bounds: Option<WindowBounds>,
        ui_scale: Option<f32>,
        solution_path: Option<&Path>,
    ) -> SessionSaveReport {
        let mut report = self.save_session_if_changed(
            settings,
            editor,
            dock,
            snapshot,
            window_bounds,
            ui_scale,
            solution_path,
        );
        self.start.done();
        let (Some(paths), Some(storage)) = (self.paths.clone(), self.storage.clone()) else {
            return report;
        };

        // On the disk before anybody is asked whether to save: the system may end Hex meanwhile.
        report.backups_written = self.backups.sync_editor(editor);
        if !self.backups.flush(Duration::from_secs(5)) {
            report
                .errors
                .push("Timeout while backing up unsaved changes".to_owned());
        }

        match save_to_with_store(
            storage.as_ref(),
            &paths.settings_file,
            settings,
            OnMalformed::Refuse,
            self.credential_store.as_ref(),
        ) {
            Ok(saved) => {
                report.settings_saved = true;
                report.credential_warning = saved.credential_warning;
            }
            Err(err) => report.errors.push(err.to_string()),
        }

        if settings.workspace_path().is_some() {
            match settings.save_workspace(storage.as_ref()) {
                None => report.workspace_saved = true,
                Some(err) => report.errors.push(err),
            }
        }

        match keybindings.save_to(storage.as_ref(), &paths.keys_file) {
            Ok(saved) => report.keys_saved = saved,
            Err(err) => report.errors.push(err.to_string()),
        }

        // Another window may go on with the session now.
        self.claim.give_back();
        report
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_project_has_its_preview_as_it_was_left() {
        let mut controller = SessionController::new();
        let one = |project: &str, is_open, size| ScenePreview { project: project.into(), is_open, size };
        controller.keep_scene_preview(one("D:/yard", true, None));
        controller.keep_scene_preview(one("D:/hall", true, Some([520.0, 330.0])));
        controller.keep_scene_preview(one("D:/yard", false, None));
        assert_eq!(controller.scene_previews.len(), 2, "each project once");

        let session = SessionState { scene_previews: controller.scene_previews.clone(), ..SessionState::default() };
        let text = session.to_hidl().expect("a text");
        let read = SessionState::from_hidl(&text).expect("what was written");
        assert_eq!(read.scene_previews, [one("D:/yard", false, None), one("D:/hall", true, Some([520.0, 330.0]))], "{text}");
    }
}
