//! Hex workbench docking controller: pane layouts, editor split tree, tab groups
//! and tear/drag, tool panel show/hide/focus, layout save/restore, and Horizon
//! [`DockHost`] / [`TabStrip`] binding.
//!
//! `Editor` owns text buffers. `Dock` tracks document identity and metadata
//! ([`DocumentRef`]), split geometry ([`EditorSplitTree`]), shell panel state
//! ([`DockSnapshot`]), and binds them to `horizon_docking` and `horizon_ui`.
//!
//! Direct Rust port of C# `DawnEditorSplitTree.cs`, `DawnScene.DockLayout.cs`,
//! `DawnScene.Tabs.cs`, `DawnScene.TabFocus.cs`, `HexPanelReveal.cs`, and
//! `HexSideColumns.cs`.

mod auxiliary;
mod host;
mod layout;
mod overview;
mod split_tree;
mod tabs;

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};

use horizon_core::{Rect, Vec2};
use horizon_docking::{
    DockDropTarget, DockExternalZone, DockLayoutState, DockPane, DockSide, DockWorkspace,
};
use horizon_ui::choices::TabStrip;
use horizon_ui::dock_widget::{
    DockChromeStyle, DockHost, DockPaneView, DockPopoutEvent, DockPopoutId, DockPopoutRequest,
};
use horizon_ui::lists::TabStripView;
use horizon_ui::{Action, Ui, WidgetId};

use crate::bridge::{AppAction, BottomTab, SidebarView};

pub use auxiliary::{
    AUX_CASCADE_STEP, AUX_DEFAULT_HEIGHT, AUX_DEFAULT_WIDTH, AUX_MIN_HEIGHT, AUX_MIN_WIDTH,
    AuxiliaryWindowManager, AuxiliaryWindowState, clamp_auxiliary_bounds, format_auxiliary_title,
};
pub use host::{
    ActionOrigin, CENTER_TAB_BAR_HEIGHT, DockWorkbenchHost, RoutedAction, ZONE_AGENTS,
    ZONE_EDITOR_LEFT, ZONE_EDITOR_RIGHT, ZONE_TERMINAL,
};
pub use layout::{
    BOTTOM_ID, COLLAPSED_BOTTOM_STRIP_HEIGHT, DEFAULT_BOTTOM_RATIO, DEFAULT_PROPERTIES_RATIO,
    DEFAULT_REF_HEIGHT, DEFAULT_REF_WIDTH, DEFAULT_SIDEBAR_RATIO, DockSnapshot, FocusRegion,
    GRIP_HOLD, HexSide, MAX_PANEL_HEIGHT, MAX_SIDE_WIDTH, MAXIMIZED_EDITOR_RATIO, MIN_CENTER_WIDTH,
    MIN_KEPT_PANEL_HEIGHT, MIN_PANEL_HEIGHT, MIN_SIDE_WIDTH, PROPERTIES_ID, PanelAsker,
    SIDE_DRAG_LEAST, SIDEBAR_DRAG_THRESHOLD, SIDEBAR_ID, SideDragOutcome, SidebarDragState,
    build_layout_state, kept_panel_height, load_layout_state_from_path, load_snapshot_json,
    maximize_bottom_in_layout, panel_open_at_start, panel_reveals, placed_bottom_height,
    placed_pane_width, preferred_side, read_layout_state, save_layout_state_to_path,
    save_snapshot_json, side_drag_outcome,
};
pub use overview::{
    TAB_OVERVIEW_BAR_HEIGHT, TAB_OVERVIEW_BAR_MIN_TOP, TAB_OVERVIEW_BAR_WIDTH,
    TAB_OVERVIEW_CARD_GAP, TAB_OVERVIEW_CARD_RADIUS, TAB_OVERVIEW_GRID_MARGIN, TabOverviewCard,
    TabOverviewState, compute_tab_overview_columns, compute_tab_overview_top_margin,
    deduplicate_tab_overview_indices, matches_tab_overview_filter,
};
pub use split_tree::{
    DocumentRef, EditorPaneGroup, EditorSplitAxis, EditorSplitDivider, EditorSplitTree,
    SplitDirection, dragged_side_width, path_key, snap_to_pixel,
};
pub use tabs::{
    DropPreview, HORIZON_PREVIEW_TAB_ID, InternalDropZone, TAB_DOUBLE_CLICK_SECONDS,
    TabClickTracker, TabSlotTarget, TabTearState, build_tab_strip, build_tab_strip_view,
    document_to_tab_index, find_internal_drop_zone, find_tab_tear_off_zone, open_preview_in_list,
    pin_document_in_list, promote_preview_in_list, reorder_tabs, resolve_horizon_tab_slot,
    resolve_tab_target, sync_tab_strip,
};

/// Descriptor for a registered workbench tool panel hosted in [`DockHost`].
#[derive(Clone, Debug, PartialEq)]
pub struct ToolPanelSpec {
    pub id: String,
    pub title: String,
    pub icon: Option<String>,
    pub default_side: DockSide,
    pub default_ratio: f32,
    pub min_size: Vec2,
    pub default_float_size: Vec2,
    pub closable: bool,
    pub can_float: bool,
    pub can_dock: bool,
    pub default_visible: bool,
}

impl ToolPanelSpec {
    /// Creates a new tool panel specification with sensible defaults.
    #[must_use]
    pub fn new(id: impl Into<String>, title: impl Into<String>, side: DockSide) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            icon: None,
            default_side: side,
            default_ratio: 0.22,
            min_size: Vec2::new(160.0, 120.0),
            default_float_size: Vec2::new(360.0, 280.0),
            closable: true,
            can_float: true,
            can_dock: true,
            default_visible: false,
        }
    }

    #[must_use]
    pub fn with_icon(mut self, icon: impl Into<String>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    #[must_use]
    pub fn with_ratio(mut self, ratio: f32) -> Self {
        self.default_ratio = ratio;
        self
    }

    #[must_use]
    pub fn with_min_size(mut self, min_size: Vec2) -> Self {
        self.min_size = min_size;
        self
    }

    #[must_use]
    pub fn with_default_visible(mut self, visible: bool) -> Self {
        self.default_visible = visible;
        self
    }

    #[must_use]
    pub fn with_closable(mut self, closable: bool) -> Self {
        self.closable = closable;
        self
    }

    #[must_use]
    pub fn with_can_float(mut self, can_float: bool) -> Self {
        self.can_float = can_float;
        self
    }

    /// Converts this spec into a [`horizon_docking::DockPane`].
    #[must_use]
    pub fn to_dock_pane(&self) -> DockPane {
        DockPane {
            id: self.id.clone(),
            min_size: self.min_size,
            default_side: self.default_side,
            default_ratio: self.default_ratio,
            default_float_size: self.default_float_size,
            closable: self.closable,
            can_float: self.can_float,
            can_dock: self.can_dock,
            default_visible: self.default_visible,
        }
    }

    /// Converts this spec into a [`horizon_ui::dock_widget::DockPaneView`].
    #[must_use]
    pub fn to_pane_view(&self) -> DockPaneView {
        DockPaneView {
            id: self.id.clone(),
            title: self.title.clone(),
            icon: self.icon.clone(),
            closable: self.closable,
            can_float: self.can_float,
            painter: None,
            event_handler: None,
        }
    }
}

/// Actions emitted by [`Dock`] for lightweight integration in `HexApp`.
#[derive(Clone, Debug, PartialEq)]
pub enum DockAction {
    ActivateDocument {
        pane_id: u32,
        key: String,
        path: Option<PathBuf>,
    },
    ActivateHorizonPreview,
    CloseDocument {
        pane_id: u32,
        key: String,
        path: Option<PathBuf>,
    },
    CloseHorizonPreview,
    PromotePreview {
        pane_id: u32,
        key: String,
        path: Option<PathBuf>,
    },
    PinDocument {
        pane_id: u32,
        key: String,
        pinned: bool,
    },
    ReorderTabs {
        pane_id: u32,
        from: usize,
        to: usize,
        clamped_differed: bool,
    },
    OpenToSide {
        source_pane_id: u32,
        target_pane_id: u32,
        key: String,
        path: Option<PathBuf>,
        axis: EditorSplitAxis,
    },
    SplitChanged {
        active_pane_id: u32,
        pane_count: usize,
    },
    ToolPanelVisibility {
        pane_id: String,
        visible: bool,
    },
    ToolPanelFocused {
        pane_id: String,
    },
    SidebarSideChanged {
        on_right: bool,
    },
    SidebarPageChanged {
        side: HexSide,
    },
    BottomTabChanged {
        tab: BottomTab,
    },
    TabMovesFocusChanged {
        enabled: bool,
    },
    LayoutChanged,
    LayoutReset,
    PopoutRequested(DockPopoutRequest),
    PopoutEvent(DockPopoutEvent),
    ToolPanelFloated {
        pane_id: String,
    },
    ToolPanelRedocked {
        pane_id: String,
    },
    ToolPanelExternalDocked {
        pane_id: String,
        zone_id: String,
    },
    AuxiliaryOpened(AuxiliaryWindowState),
    AuxiliaryClosed {
        window_id: u32,
        doc_key: String,
    },
    AuxiliaryAlwaysOnTop {
        window_id: u32,
        always_on_top: bool,
    },
    AuxiliaryReattached {
        window_id: u32,
        doc_key: String,
        path: Option<PathBuf>,
    },
    TabOverviewChanged {
        open: bool,
    },
    DropProxy {
        zone: InternalDropZone,
        path: PathBuf,
    },
    ExternalPaneDragEnded {
        pane_id: String,
        changed: bool,
    },
    DragCancelled,
    TabDragMoved {
        tab_index: usize,
        pointer: Vec2,
        preview: Option<DropPreview>,
    },
    TabDragDropped {
        tab_index: usize,
        pointer: Vec2,
        zone: InternalDropZone,
    },
    CaretFocusPreserved {
        pane_id: u32,
        doc_key: String,
    },
    StatusMessage {
        text: String,
        is_error: bool,
    },
    /// The keyboard should go to `region` (a focus command, the focus cycle, or a pane that took
    /// it). The app gives the widget its keyboard focus: `DockWorkbenchHost::focus_region`.
    FocusRegionChanged {
        region: FocusRegion,
    },
    /// The bottom panel was maximized over the editor or given its share back.
    PanelMaximizeChanged {
        maximized: bool,
    },
    /// A side was dragged past its least and put away (kept as wide again as it was); the app can
    /// say so and persist the layout.
    SideCollapsedByDrag {
        pane_id: String,
    },
}

/// Built-in workbench split, tab, layout, floating window, and overview commands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DockCommand {
    ToggleSplit,
    SplitRight,
    SplitDown,
    FocusSplitLeft,
    FocusSplitRight,
    FocusSplitUp,
    FocusSplitDown,
    EqualizeSplits,
    ToggleMaximizeEditorGroup,
    CloseActiveSplitGroup,
    MoveSidebarLeftRight,
    ResetWorkspaceLayout,
    TearOffActiveTab,
    ToggleFloatingAlwaysOnTop,
    ToggleTabOverview,
    ToggleTabMovesFocus,
    CloseOtherTabs,
    CloseSavedTabs,
    CloseAllTabs,
    PinActiveTab,
    KeepPreviewTabOpen,
    FocusSidebar,
    FocusEditor,
    FocusBottomPanel,
    CycleFocusRegion,
    ToggleMaximizeBottomPanel,
}

/// Metadata for surfacing a [`DockCommand`] in menus and the command palette.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DockCommandInfo {
    pub command: DockCommand,
    pub id: &'static str,
    pub label: &'static str,
    pub shortcut: &'static str,
    pub icon: &'static str,
}

/// Complete catalog of dock/split/tab/layout commands matching C# Hex.Dawn.
pub const DOCK_COMMANDS: [DockCommandInfo; 26] = [
    DockCommandInfo {
        command: DockCommand::ToggleSplit,
        id: "view.toggle_split",
        label: "Toggle Split Editor",
        shortcut: "Ctrl+\\",
        icon: "split-horizontal",
    },
    DockCommandInfo {
        command: DockCommand::SplitRight,
        id: "view.split_editor_right",
        label: "Split Editor Right",
        shortcut: "",
        icon: "split-horizontal",
    },
    DockCommandInfo {
        command: DockCommand::SplitDown,
        id: "view.split_editor_down",
        label: "Split Editor Down",
        shortcut: "Ctrl+K Ctrl+\\",
        icon: "split-vertical",
    },
    DockCommandInfo {
        command: DockCommand::FocusSplitLeft,
        id: "view.focus_split_left",
        label: "Focus Split Left",
        shortcut: "Ctrl+K Ctrl+Left",
        icon: "arrow-left",
    },
    DockCommandInfo {
        command: DockCommand::FocusSplitRight,
        id: "view.focus_split_right",
        label: "Focus Split Right",
        shortcut: "Ctrl+K Ctrl+Right",
        icon: "arrow-right",
    },
    DockCommandInfo {
        command: DockCommand::FocusSplitUp,
        id: "view.focus_split_up",
        label: "Focus Split Up",
        shortcut: "Ctrl+K Ctrl+Up",
        icon: "arrow-up",
    },
    DockCommandInfo {
        command: DockCommand::FocusSplitDown,
        id: "view.focus_split_down",
        label: "Focus Split Down",
        shortcut: "Ctrl+K Ctrl+Down",
        icon: "arrow-down",
    },
    DockCommandInfo {
        command: DockCommand::EqualizeSplits,
        id: "view.equalize_splits",
        label: "Equalize Splits",
        shortcut: "",
        icon: "layout",
    },
    DockCommandInfo {
        command: DockCommand::ToggleMaximizeEditorGroup,
        id: "view.toggle_maximize_editor_group",
        label: "Toggle Maximize Editor Group",
        shortcut: "Ctrl+K Ctrl+M",
        icon: "screen-full",
    },
    DockCommandInfo {
        command: DockCommand::CloseActiveSplitGroup,
        id: "view.close_split_editor_group",
        label: "Close Split Editor Group",
        shortcut: "",
        icon: "close",
    },
    DockCommandInfo {
        command: DockCommand::MoveSidebarLeftRight,
        id: "view.move_sidebar_left_right",
        label: "Move Primary Side Bar Left/Right",
        shortcut: "",
        icon: "arrow-swap",
    },
    DockCommandInfo {
        command: DockCommand::ResetWorkspaceLayout,
        id: "view.reset_workspace_layout",
        label: "Reset Workspace Layout",
        shortcut: "",
        icon: "layout",
    },
    DockCommandInfo {
        command: DockCommand::TearOffActiveTab,
        id: "view.tear_off_tab",
        label: "Tear Off Tab to Floating Window",
        shortcut: "",
        icon: "window",
    },
    DockCommandInfo {
        command: DockCommand::ToggleFloatingAlwaysOnTop,
        id: "view.toggle_floating_always_on_top",
        label: "Toggle Floating Window Always on Top",
        shortcut: "",
        icon: "pin",
    },
    DockCommandInfo {
        command: DockCommand::ToggleTabOverview,
        id: "view.tab_overview",
        label: "Tab Overview",
        shortcut: "Shift+Alt+O",
        icon: "editor-layout",
    },
    DockCommandInfo {
        command: DockCommand::ToggleTabMovesFocus,
        id: "view.toggle_tab_moves_focus",
        label: "Toggle Tab Key Moves Focus",
        shortcut: "Ctrl+M",
        icon: "arrow-right",
    },
    DockCommandInfo {
        command: DockCommand::CloseOtherTabs,
        id: "tabs.close_others",
        label: "Close Other Tabs",
        shortcut: "",
        icon: "clear-all",
    },
    DockCommandInfo {
        command: DockCommand::CloseSavedTabs,
        id: "tabs.close_saved",
        label: "Close Saved Tabs",
        shortcut: "Ctrl+K U",
        icon: "chrome-close",
    },
    DockCommandInfo {
        command: DockCommand::CloseAllTabs,
        id: "tabs.close_all",
        label: "Close All Tabs",
        shortcut: "",
        icon: "close-all",
    },
    DockCommandInfo {
        command: DockCommand::PinActiveTab,
        id: "tabs.toggle_pin",
        label: "Pin/Unpin Active Tab",
        shortcut: "Ctrl+K Shift+Enter",
        icon: "pin",
    },
    DockCommandInfo {
        command: DockCommand::KeepPreviewTabOpen,
        id: "tabs.keep_open",
        label: "Keep Tab Open",
        shortcut: "",
        icon: "pin",
    },
    // C# Hex has no keys for these: Ctrl+0 is Reset Zoom there and Ctrl+J / Ctrl+` toggle and focus
    // the panel (View menu), so the focus commands stay unbound until the lead picks keys.
    DockCommandInfo {
        command: DockCommand::FocusSidebar,
        id: "view.focus_sidebar",
        label: "Focus Side Bar",
        shortcut: "",
        icon: "layout-sidebar-left",
    },
    DockCommandInfo {
        command: DockCommand::FocusEditor,
        id: "view.focus_editor",
        label: "Focus Editor",
        shortcut: "",
        icon: "edit",
    },
    DockCommandInfo {
        command: DockCommand::FocusBottomPanel,
        id: "view.focus_panel",
        label: "Focus Panel",
        shortcut: "",
        icon: "layout-panel",
    },
    DockCommandInfo {
        command: DockCommand::CycleFocusRegion,
        id: "view.cycle_focus_region",
        label: "Focus Next Part of the Workbench",
        shortcut: "F6",
        icon: "arrow-swap",
    },
    DockCommandInfo {
        command: DockCommand::ToggleMaximizeBottomPanel,
        id: "view.toggle_maximize_panel",
        label: "Toggle Maximized Panel",
        shortcut: "",
        icon: "screen-full",
    },
];

impl DockAction {
    /// Maps dock actions that have a direct counterpart onto [`crate::bridge::AppAction`].
    #[must_use]
    pub fn to_app_action(&self) -> Option<AppAction> {
        match self {
            Self::ActivateDocument {
                path: Some(path), ..
            } => Some(AppAction::OpenFile(path.clone())),
            // A visibility change is a state, never a command: mapping it onto `ToggleSidebar` /
            // `ToggleBottomPanel` flipped the panel again, whose `set_tool_panel_visible` queued
            // the same action, so the panels opened and closed every frame. The app mirrors the
            // dock's state instead (`HexApp::poll_background_modules`).
            Self::ToolPanelVisibility { .. } => None,
            Self::SidebarPageChanged { side } => {
                side.to_sidebar_view().map(AppAction::RevealSidebarView)
            }
            Self::BottomTabChanged { tab } => Some(AppAction::RevealBottomTab(*tab)),
            Self::AuxiliaryReattached {
                path: Some(path), ..
            } => Some(AppAction::OpenFile(path.clone())),
            Self::DropProxy {
                zone: InternalDropZone::SplitLeft | InternalDropZone::SplitRight,
                path,
            } => Some(AppAction::OpenFile(path.clone())),
            Self::StatusMessage { text, is_error } => Some(AppAction::StatusMessage {
                text: text.clone(),
                is_error: *is_error,
            }),
            _ => None,
        }
    }
}

/// Top-level Hex workbench docking controller.
///
/// [`Default`] is cheap and side-effect-free: no filesystem reads, no GPU work,
/// and no widget allocation until [`Self::build_host`] or [`Self::attach_host`]
/// is called.
#[derive(Clone, Debug)]
pub struct Dock {
    snapshot: DockSnapshot,
    layout_revision: u64,
    split_tree: EditorSplitTree,
    custom_panels: Vec<ToolPanelSpec>,
    custom_visibility: HashMap<String, bool>,
    /// What the host last showed for the side bar, properties and bottom panels, so only a change the
    /// host itself made is adopted (a host that has not caught up with the app is never read back).
    host_seen: Option<(bool, bool, bool)>,
    focused_tool_panel: Option<String>,
    horizon_tab_open: bool,
    horizon_tab_active: bool,
    horizon_tab_index: usize,
    tab_clicks: TabClickTracker,
    tab_tear: Option<TabTearState>,
    sidebar_drag: SidebarDragState,
    auxiliary: AuxiliaryWindowManager,
    overview: TabOverviewState,
    last_snapped_center: bool,
    tab_moves_focus: bool,
    popout_enabled: bool,
    chrome_style: DockChromeStyle,
    ref_width: f32,
    ref_height: f32,
    /// The bottom panel holds the whole column for now (never saved).
    bottom_maximized: bool,
    /// Where the keyboard is (as far as the dock has been told).
    focus_region: FocusRegion,
    pending_actions: VecDeque<DockAction>,
}

impl Default for Dock {
    fn default() -> Self {
        Self::new()
    }
}

impl Dock {
    /// Creates a default workbench dock with zero side effects.
    #[must_use]
    pub fn new() -> Self {
        Self {
            snapshot: DockSnapshot::default(),
            layout_revision: 0,
            split_tree: EditorSplitTree::default(),
            custom_panels: Vec::new(),
            custom_visibility: HashMap::new(),
            host_seen: None,
            focused_tool_panel: None,
            horizon_tab_open: false,
            horizon_tab_active: false,
            horizon_tab_index: usize::MAX,
            tab_clicks: TabClickTracker::default(),
            tab_tear: None,
            sidebar_drag: SidebarDragState::default(),
            auxiliary: AuxiliaryWindowManager::new(),
            overview: TabOverviewState::new(),
            last_snapped_center: true,
            tab_moves_focus: false,
            popout_enabled: false,
            // C# Hex's side bars are flat and borderless, with no caption of their own: the panel
            // inside (Explorer, the bottom tabs) draws its single header.
            chrome_style: DockChromeStyle::Flat,
            ref_width: DEFAULT_REF_WIDTH,
            ref_height: DEFAULT_REF_HEIGHT,
            bottom_maximized: false,
            focus_region: FocusRegion::Editor,
            pending_actions: VecDeque::new(),
        }
    }

    // ---------------------------------------------------------------------
    // Document tabs (metadata/IDs only; Editor owns buffers)
    // ---------------------------------------------------------------------

    /// Opens or activates a file path in the active editor pane.
    pub fn open_document(&mut self, path: impl Into<PathBuf>) -> String {
        self.open_document_ref(DocumentRef::from_path(path))
    }

    /// Opens or activates a document descriptor in the active editor pane.
    pub fn open_document_ref(&mut self, doc: DocumentRef) -> String {
        let key = doc.key.clone();
        let path = doc.path.clone();
        let pane_id = self.split_tree.active_pane_id();
        self.horizon_tab_active = false;
        self.split_tree.active_group_mut().add_or_activate(doc);
        self.pending_actions
            .push_back(DockAction::ActivateDocument {
                pane_id,
                key: key.clone(),
                path,
            });
        key
    }

    /// Opens a path as an ephemeral preview tab, replacing any previous unmodified
    /// preview tab in place.
    pub fn open_preview(&mut self, path: impl Into<PathBuf>) -> String {
        let doc = DocumentRef::from_path(path);
        let key = doc.key.clone();
        let doc_path = doc.path.clone();
        let pane_id = self.split_tree.active_pane_id();
        self.horizon_tab_active = false;

        let group = self.split_tree.active_group_mut();
        if group.contains(&key) {
            group.activate(&key);
        } else {
            let replaced = open_preview_in_list(group.documents_mut(), doc);
            group.activate(&key);
            if let Some(old_key) = replaced {
                self.pending_actions.push_back(DockAction::CloseDocument {
                    pane_id,
                    key: old_key,
                    path: None,
                });
            }
        }
        self.pending_actions
            .push_back(DockAction::ActivateDocument {
                pane_id,
                key: key.clone(),
                path: doc_path,
            });
        key
    }

    /// Activates an existing document by key in any pane containing it (preferring active).
    pub fn activate_document(&mut self, key: &str) -> bool {
        let Some(pane_id) = self.split_tree.find_group_containing(key).map(|g| g.id()) else {
            return false;
        };
        let Some(group) = self.split_tree.find_group_mut(pane_id) else {
            return false;
        };
        let path = group.document(key).and_then(|d| d.path.clone());
        group.activate(key);
        self.split_tree.set_active_pane(pane_id);
        self.horizon_tab_active = false;
        self.pending_actions
            .push_back(DockAction::ActivateDocument {
                pane_id,
                key: key.to_owned(),
                path,
            });
        true
    }

    /// Selects a tab strip index in `pane_id`, handling double-click preview promotion
    /// when `now_s` is provided.
    pub fn activate_tab_index(
        &mut self,
        pane_id: u32,
        tab_index: usize,
        now_s: Option<f64>,
    ) -> bool {
        let has_horizon = self.has_horizon_tab();
        let stored = self.horizon_tab_index;
        let Some(group) = self.split_tree.find_group(pane_id) else {
            return false;
        };
        let slot = resolve_horizon_tab_slot(
            group.documents().len(),
            group.pinned_count(),
            has_horizon,
            stored,
        );
        match resolve_tab_target(tab_index, group.documents().len(), slot) {
            TabSlotTarget::Preview => {
                self.horizon_tab_active = true;
                self.pending_actions
                    .push_back(DockAction::ActivateHorizonPreview);
                true
            }
            TabSlotTarget::Document(doc_idx) => {
                let Some(doc) = group.documents().get(doc_idx).cloned() else {
                    return false;
                };
                self.horizon_tab_active = false;
                self.split_tree.set_active_pane(pane_id);
                if let Some(group_mut) = self.split_tree.find_group_mut(pane_id) {
                    group_mut.activate(&doc.key);
                }
                if let Some(t) = now_s
                    && self.tab_clicks.record_click(&doc.key, t)
                    && doc.preview
                {
                    self.promote_preview(&doc.key);
                }
                self.pending_actions
                    .push_back(DockAction::ActivateDocument {
                        pane_id,
                        key: doc.key,
                        path: doc.path,
                    });
                true
            }
            TabSlotTarget::None => false,
        }
    }

    /// Cycles to the next tab in the active pane.
    pub fn next_tab(&mut self) -> Option<String> {
        self.step_tab(1)
    }

    /// Cycles to the previous tab in the active pane.
    pub fn prev_tab(&mut self) -> Option<String> {
        self.step_tab(-1)
    }

    fn step_tab(&mut self, delta: isize) -> Option<String> {
        let pane_id = self.split_tree.active_pane_id();
        let group = self.split_tree.active_group_mut();
        let len = group.documents().len();
        if len == 0 {
            return None;
        }
        let current = group.active_index().unwrap_or(0) as isize;
        let next = (current + delta).rem_euclid(len as isize) as usize;
        let doc = group.documents()[next].clone();
        group.activate(&doc.key);
        self.horizon_tab_active = false;
        self.pending_actions
            .push_back(DockAction::ActivateDocument {
                pane_id,
                key: doc.key.clone(),
                path: doc.path.clone(),
            });
        Some(doc.key)
    }

    /// Closes a document from the active pane (or any pane containing it).
    pub fn close_document(&mut self, key: &str) -> Option<DocumentRef> {
        let pane_id = self.split_tree.find_group_containing(key)?.id();
        self.close_document_in_pane(pane_id, key)
    }

    /// Closes a document from a specific pane group.
    pub fn close_document_in_pane(&mut self, pane_id: u32, key: &str) -> Option<DocumentRef> {
        let removed = self
            .split_tree
            .find_group_mut(pane_id)?
            .remove_document(key)?;
        self.pending_actions.push_back(DockAction::CloseDocument {
            pane_id,
            key: removed.key.clone(),
            path: removed.path.clone(),
        });
        if let Some(next_doc) = self
            .split_tree
            .find_group(pane_id)
            .and_then(EditorPaneGroup::active_document)
        {
            self.pending_actions
                .push_back(DockAction::ActivateDocument {
                    pane_id,
                    key: next_doc.key.clone(),
                    path: next_doc.path.clone(),
                });
        }
        Some(removed)
    }

    /// Closes tabs matching a filter in `pane_id`. Stops before closing modified tabs if
    /// `only_saved` is true or pinned tabs if `keep_pinned` is true.
    pub fn close_others(
        &mut self,
        pane_id: u32,
        except_key: &str,
        keep_pinned: bool,
    ) -> Vec<DocumentRef> {
        self.close_matching(pane_id, |doc| {
            doc.key != except_key && !(keep_pinned && doc.pinned)
        })
    }

    /// Closes all unmodified tabs (optionally keeping pinned tabs).
    pub fn close_saved(&mut self, pane_id: u32, keep_pinned: bool) -> Vec<DocumentRef> {
        self.close_matching(pane_id, |doc| !doc.modified && !(keep_pinned && doc.pinned))
    }

    /// Closes all tabs (optionally keeping pinned tabs).
    pub fn close_all(&mut self, pane_id: u32, keep_pinned: bool) -> Vec<DocumentRef> {
        self.close_matching(pane_id, |doc| !(keep_pinned && doc.pinned))
    }

    fn close_matching(
        &mut self,
        pane_id: u32,
        predicate: impl Fn(&DocumentRef) -> bool,
    ) -> Vec<DocumentRef> {
        let keys: Vec<String> = self
            .split_tree
            .find_group(pane_id)
            .map(|g| {
                g.documents()
                    .iter()
                    .filter(|d| predicate(d))
                    .map(|d| d.key.clone())
                    .collect()
            })
            .unwrap_or_default();
        let mut closed = Vec::with_capacity(keys.len());
        for key in keys {
            if let Some(removed) = self.close_document_in_pane(pane_id, &key) {
                closed.push(removed);
            }
        }
        closed
    }

    /// Pins or unpins a document across its pane group, keeping pinned tabs clustered first.
    pub fn pin_document(&mut self, key: &str, pin: bool) -> bool {
        let Some(pane_id) = self.split_tree.find_group_containing(key).map(|g| g.id()) else {
            return false;
        };
        let Some(group) = self.split_tree.find_group_mut(pane_id) else {
            return false;
        };
        if !pin_document_in_list(group.documents_mut(), key, pin) {
            return false;
        }
        self.pending_actions.push_back(DockAction::PinDocument {
            pane_id,
            key: key.to_owned(),
            pinned: pin,
        });
        true
    }

    /// Promotes an ephemeral preview tab to a permanent tab (e.g. on edit, save, or double-click).
    pub fn promote_preview(&mut self, key: &str) -> bool {
        let Some(pane_id) = self.split_tree.find_group_containing(key).map(|g| g.id()) else {
            return false;
        };
        let Some(group) = self.split_tree.find_group_mut(pane_id) else {
            return false;
        };
        let path = group.document(key).and_then(|d| d.path.clone());
        if !promote_preview_in_list(group.documents_mut(), key) {
            return false;
        }
        self.pending_actions.push_back(DockAction::PromotePreview {
            pane_id,
            key: key.to_owned(),
            path,
        });
        true
    }

    /// Returns whether `key` is currently an ephemeral preview tab.
    #[must_use]
    pub fn is_preview(&self, key: &str) -> bool {
        self.split_tree
            .find_group_containing(key)
            .and_then(|g| g.document(key))
            .is_some_and(|d| d.preview)
    }

    /// Updates modified state for a document key; editing automatically promotes preview tabs.
    pub fn mark_modified(&mut self, key: &str, modified: bool) -> bool {
        let mut updated = false;
        let mut promoted = None;
        self.split_tree.for_each_group_mut(|group| {
            let group_id = group.id();
            if let Some(doc) = group.document_mut(key) {
                doc.modified = modified;
                updated = true;
                if modified && doc.preview {
                    doc.preview = false;
                    promoted = Some((group_id, doc.path.clone()));
                }
            }
        });
        if let Some((pane_id, path)) = promoted {
            self.pending_actions.push_back(DockAction::PromotePreview {
                pane_id,
                key: key.to_owned(),
                path,
            });
        }
        updated
    }

    /// Updates the display title and backing path when a document is renamed or saved-as.
    pub fn rename_document(
        &mut self,
        old_key: &str,
        new_path: impl Into<PathBuf>,
    ) -> Option<String> {
        let next = DocumentRef::from_path(new_path);
        let new_key = next.key.clone();
        let mut renamed = false;
        self.split_tree.for_each_group_mut(|group| {
            if let Some(doc) = group.document_mut(old_key) {
                doc.key = new_key.clone();
                doc.path = next.path.clone();
                doc.title = next.title.clone();
                doc.preview = false;
                if group.active_key() == Some(old_key) {
                    group.activate(&new_key);
                }
                renamed = true;
            }
        });
        renamed.then_some(new_key)
    }

    /// Reorders tabs within `pane_id`, keeping pinned tabs clustered at the front.
    pub fn reorder_tab(&mut self, pane_id: u32, from: usize, to: usize) -> bool {
        let has_horizon = self.has_horizon_tab();
        let mut stored = self.horizon_tab_index;
        let Some(group) = self.split_tree.find_group_mut(pane_id) else {
            return false;
        };
        let (moved, clamped_differed) = reorder_tabs(
            group.documents_mut(),
            |d| d.pinned,
            has_horizon,
            &mut stored,
            from,
            to,
        );
        if !moved {
            return false;
        }
        let preserved_active = group.active_key().map(ToOwned::to_owned);
        self.horizon_tab_index = stored;
        self.pending_actions.push_back(DockAction::ReorderTabs {
            pane_id,
            from,
            to,
            clamped_differed,
        });
        if let Some(doc_key) = preserved_active {
            self.pending_actions
                .push_back(DockAction::CaretFocusPreserved { pane_id, doc_key });
        }
        true
    }

    /// Moves a document into `target_pane_id` and activates it there.
    pub fn move_document_to_pane(&mut self, key: &str, target_pane_id: u32) -> bool {
        if !self.split_tree.move_document_to_pane(key, target_pane_id) {
            return false;
        }
        let path = self
            .split_tree
            .find_group(target_pane_id)
            .and_then(|g| g.document(key))
            .and_then(|d| d.path.clone());
        self.pending_actions
            .push_back(DockAction::ActivateDocument {
                pane_id: target_pane_id,
                key: key.to_owned(),
                path,
            });
        self.pending_actions
            .push_back(DockAction::CaretFocusPreserved {
                pane_id: target_pane_id,
                doc_key: key.to_owned(),
            });
        true
    }

    /// Splits the active pane and opens `key` in the newly created pane.
    pub fn open_to_side(&mut self, key: &str, axis: EditorSplitAxis) -> Option<u32> {
        let source_pane_id = self.split_tree.active_pane_id();
        let doc = self
            .split_tree
            .find_group_containing(key)
            .and_then(|g| g.document(key))
            .cloned()?;
        let path = doc.path.clone();
        let target_pane_id = self.split_tree.split_active(axis, Some(doc));
        self.pending_actions.push_back(DockAction::OpenToSide {
            source_pane_id,
            target_pane_id,
            key: key.to_owned(),
            path,
            axis,
        });
        self.pending_actions.push_back(DockAction::SplitChanged {
            active_pane_id: target_pane_id,
            pane_count: self.split_tree.leaf_count(),
        });
        Some(target_pane_id)
    }

    /// Reconciles the active pane's open files with a snapshot list from `Editor`.
    pub fn sync_open_files(&mut self, open_files: &[PathBuf], active_file: Option<&Path>) {
        let pane_id = self.split_tree.active_pane_id();
        let desired_keys: Vec<String> = open_files.iter().map(|p| path_key(p)).collect();
        let existing_to_remove: Vec<String> = self
            .split_tree
            .find_group(pane_id)
            .map(|g| {
                g.documents()
                    .iter()
                    .filter(|d| d.path.is_some() && !desired_keys.contains(&d.key))
                    .map(|d| d.key.clone())
                    .collect()
            })
            .unwrap_or_default();

        if let Some(group) = self.split_tree.find_group_mut(pane_id) {
            for key in existing_to_remove {
                group.remove_document(&key);
            }
            for path in open_files {
                let key = path_key(path);
                if !group.contains(&key) {
                    group
                        .documents_mut()
                        .push(DocumentRef::from_path(path.as_path()));
                }
            }
            if let Some(active) = active_file {
                let key = path_key(active);
                group.activate(&key);
            }
        }
    }

    /// Ordered document references in `pane_id`.
    #[must_use]
    pub fn tab_entries(&self, pane_id: u32) -> &[DocumentRef] {
        self.split_tree
            .find_group(pane_id)
            .map(EditorPaneGroup::documents)
            .unwrap_or(&[])
    }

    /// Active document in the active editor pane.
    #[must_use]
    pub fn active_document(&self) -> Option<&DocumentRef> {
        self.split_tree.active_group().active_document()
    }

    /// Active editor pane ID.
    #[must_use]
    pub const fn active_pane_id(&self) -> u32 {
        self.split_tree.active_pane_id()
    }

    /// Total document entries in the active editor pane.
    #[must_use]
    pub fn document_count(&self) -> usize {
        self.split_tree.active_group().documents().len()
    }

    // ---------------------------------------------------------------------
    // Editor split tree
    // ---------------------------------------------------------------------

    /// Read-only access to the underlying editor split tree.
    #[must_use]
    pub const fn split_tree(&self) -> &EditorSplitTree {
        &self.split_tree
    }

    /// Splits the active editor pane along `axis` and returns the new pane id.
    pub fn split_active(&mut self, axis: EditorSplitAxis, initial_doc: Option<DocumentRef>) -> u32 {
        let new_id = self.split_tree.split_active(axis, initial_doc);
        self.pending_actions.push_back(DockAction::SplitChanged {
            active_pane_id: new_id,
            pane_count: self.split_tree.leaf_count(),
        });
        new_id
    }

    /// Closes an editor split pane by id (fails if it is the sole pane).
    pub fn close_pane(&mut self, pane_id: u32) -> bool {
        if !self.split_tree.close_pane(pane_id) {
            return false;
        }
        self.pending_actions.push_back(DockAction::SplitChanged {
            active_pane_id: self.split_tree.active_pane_id(),
            pane_count: self.split_tree.leaf_count(),
        });
        true
    }

    /// Collapses all editor splits back to a single pane.
    pub fn collapse_to_single(&mut self, active_doc: Option<DocumentRef>) {
        self.split_tree.collapse_to_single(active_doc);
        self.pending_actions.push_back(DockAction::SplitChanged {
            active_pane_id: self.split_tree.active_pane_id(),
            pane_count: 1,
        });
    }

    /// Balances all interior editor split ratios.
    pub fn equalize_splits(&mut self) {
        self.split_tree.equalize();
        self.pending_actions.push_back(DockAction::LayoutChanged);
    }

    /// Toggles maximized state on the active editor pane.
    pub fn toggle_maximize_active(&mut self) -> bool {
        let maximized = self.split_tree.toggle_maximize_active();
        self.pending_actions.push_back(DockAction::LayoutChanged);
        maximized
    }

    /// Moves active pane focus spatially in `dir` (Y-down coordinates).
    pub fn focus_direction(&mut self, dir: SplitDirection) -> bool {
        if !self.split_tree.focus_direction(dir) {
            return false;
        }
        self.pending_actions.push_back(DockAction::SplitChanged {
            active_pane_id: self.split_tree.active_pane_id(),
            pane_count: self.split_tree.leaf_count(),
        });
        true
    }

    /// Computes exact editor pane rectangles inside `area`.
    pub fn compute_editor_layout(
        &mut self,
        area: Rect,
        rects: &mut HashMap<u32, Rect>,
        gap: f32,
        min_extent: f32,
    ) {
        self.split_tree.compute_layout(area, rects, gap, min_extent);
    }

    /// Collects all visible interior editor split dividers.
    pub fn editor_dividers(&self, out: &mut Vec<EditorSplitDivider>) {
        self.split_tree.collect_dividers(out);
    }

    /// Adjusts an interior editor split divider by `delta_px`.
    pub fn resize_editor_divider(
        &mut self,
        path: &[u8],
        delta_px: f32,
        gap: f32,
        min_extent: f32,
    ) -> bool {
        let changed = self
            .split_tree
            .resize_divider(path, delta_px, gap, min_extent);
        if changed {
            self.pending_actions.push_back(DockAction::LayoutChanged);
        }
        changed
    }

    #[must_use]
    pub fn is_split(&self) -> bool {
        self.split_tree.is_split()
    }

    #[must_use]
    pub fn pane_count(&self) -> usize {
        self.split_tree.leaf_count()
    }

    #[must_use]
    pub fn has_maximized_pane(&self) -> bool {
        self.split_tree.has_maximized_pane()
    }

    /// Toggles `Ctrl+M` mode where Tab leaves the code editor rather than indenting.
    pub fn toggle_tab_moves_focus(&mut self) -> bool {
        self.tab_moves_focus = !self.tab_moves_focus;
        self.pending_actions
            .push_back(DockAction::TabMovesFocusChanged {
                enabled: self.tab_moves_focus,
            });
        self.tab_moves_focus
    }

    #[must_use]
    pub const fn tab_moves_focus(&self) -> bool {
        self.tab_moves_focus
    }

    // ---------------------------------------------------------------------
    // Tool panels, show/hide/focus, sidebar side, bottom reveal
    // ---------------------------------------------------------------------

    /// Registers a custom tool panel specification.
    pub fn register_tool_panel(&mut self, spec: ToolPanelSpec) {
        self.layout_revision = self.layout_revision.wrapping_add(1);
        let id = spec.id.clone();
        let default_visible = spec.default_visible;
        if let Some(existing) = self.custom_panels.iter_mut().find(|p| p.id == id) {
            *existing = spec;
        } else {
            self.custom_panels.push(spec);
            self.custom_visibility.entry(id).or_insert(default_visible);
        }
    }

    /// Unregisters a custom tool panel by id.
    pub fn unregister_tool_panel(&mut self, id: &str) -> bool {
        let before = self.custom_panels.len();
        self.custom_panels.retain(|p| p.id != id);
        self.custom_visibility.remove(id);
        if self.focused_tool_panel.as_deref() == Some(id) {
            self.focused_tool_panel = None;
        }
        let removed = self.custom_panels.len() != before;
        if removed {
            self.layout_revision = self.layout_revision.wrapping_add(1);
        }
        removed
    }

    /// Returns all registered custom tool panels.
    #[must_use]
    pub fn custom_tool_panels(&self) -> &[ToolPanelSpec] {
        &self.custom_panels
    }

    /// Returns the built-in shell tool panel specifications (`sidebar`, `properties`, `bottom`).
    #[must_use]
    pub fn core_tool_panels(&self) -> [ToolPanelSpec; 3] {
        let sidebar_side = if self.snapshot.sidebar_on_right {
            DockSide::Right
        } else {
            DockSide::Left
        };
        let props_side = if self.snapshot.sidebar_on_right {
            DockSide::Left
        } else {
            DockSide::Right
        };
        [
            ToolPanelSpec::new(SIDEBAR_ID, self.snapshot.active_side.label(), sidebar_side)
                .with_icon("files")
                .with_ratio(DEFAULT_SIDEBAR_RATIO)
                // Draggable down to half the least, past which the side is put away on release
                .with_min_size(Vec2::new(SIDE_DRAG_LEAST, 160.0))
                .with_default_visible(self.snapshot.sidebar_visible),
            ToolPanelSpec::new(PROPERTIES_ID, "Properties", props_side)
                .with_icon("info")
                .with_ratio(DEFAULT_PROPERTIES_RATIO)
                .with_min_size(Vec2::new(SIDE_DRAG_LEAST, 160.0))
                .with_default_visible(self.snapshot.properties_visible),
            ToolPanelSpec::new(
                BOTTOM_ID,
                self.snapshot.active_bottom_tab.label(),
                DockSide::Bottom,
            )
            .with_icon("terminal")
            .with_ratio(DEFAULT_BOTTOM_RATIO)
            .with_min_size(Vec2::new(MIN_CENTER_WIDTH, MIN_PANEL_HEIGHT))
            .with_default_visible(self.snapshot.bottom_visible),
        ]
    }

    /// Shows a built-in or custom tool panel.
    pub fn show_tool_panel(&mut self, id: &str) -> bool {
        self.set_tool_panel_visible(id, true)
    }

    /// Hides a built-in or custom tool panel.
    pub fn hide_tool_panel(&mut self, id: &str) -> bool {
        self.set_tool_panel_visible(id, false)
    }

    /// Toggles visibility of a built-in or custom tool panel.
    pub fn toggle_tool_panel(&mut self, id: &str) -> bool {
        let visible = self.is_tool_panel_visible(id);
        self.set_tool_panel_visible(id, !visible)
    }

    /// Sets visibility of a built-in or custom tool panel.
    pub fn set_tool_panel_visible(&mut self, id: &str, visible: bool) -> bool {
        let changed = match id {
            SIDEBAR_ID => {
                let c = self.snapshot.sidebar_visible != visible;
                self.snapshot.sidebar_visible = visible;
                c
            }
            PROPERTIES_ID => {
                let c = self.snapshot.properties_visible != visible;
                self.snapshot.properties_visible = visible;
                c
            }
            BOTTOM_ID => {
                let c = self.snapshot.bottom_visible != visible;
                self.snapshot.bottom_visible = visible;
                if !visible && self.bottom_maximized {
                    self.bottom_maximized = false;
                    self.pending_actions
                        .push_back(DockAction::PanelMaximizeChanged { maximized: false });
                }
                c
            }
            other if self.custom_panels.iter().any(|p| p.id == other) => {
                let prev = self.custom_visibility.insert(other.to_owned(), visible);
                prev != Some(visible)
            }
            _ => return false,
        };
        if !visible && self.focused_tool_panel.as_deref() == Some(id) {
            self.focused_tool_panel = None;
            if FocusRegion::of_pane(id) == self.focus_region {
                // The part that had the keyboard went away: it goes back to the editor
                self.focus_region = FocusRegion::Editor;
                self.pending_actions
                    .push_back(DockAction::FocusRegionChanged {
                        region: FocusRegion::Editor,
                    });
            }
        }
        if changed {
            self.pending_actions
                .push_back(DockAction::ToolPanelVisibility {
                    pane_id: id.to_owned(),
                    visible,
                });
            self.pending_actions.push_back(DockAction::LayoutChanged);
        }
        true
    }

    /// Returns whether a built-in or custom tool panel is currently visible.
    #[must_use]
    pub fn is_tool_panel_visible(&self, id: &str) -> bool {
        match id {
            SIDEBAR_ID => self.snapshot.sidebar_visible,
            PROPERTIES_ID => self.snapshot.properties_visible,
            BOTTOM_ID => self.snapshot.bottom_visible,
            other => self.custom_visibility.get(other).copied().unwrap_or(false),
        }
    }

    /// Reveals and focuses a built-in or custom tool panel.
    pub fn focus_tool_panel(&mut self, id: &str) -> bool {
        if !self.set_tool_panel_visible(id, true) {
            return false;
        }
        self.focused_tool_panel = Some(id.to_owned());
        self.pending_actions
            .push_back(DockAction::ToolPanelFocused {
                pane_id: id.to_owned(),
            });
        true
    }

    #[must_use]
    pub fn focused_tool_panel(&self) -> Option<&str> {
        self.focused_tool_panel.as_deref()
    }

    pub fn show_sidebar(&mut self) {
        self.set_tool_panel_visible(SIDEBAR_ID, true);
    }

    pub fn hide_sidebar(&mut self) {
        self.set_tool_panel_visible(SIDEBAR_ID, false);
    }

    pub fn toggle_sidebar(&mut self) -> bool {
        let next = !self.snapshot.sidebar_visible;
        self.set_tool_panel_visible(SIDEBAR_ID, next);
        next
    }

    /// Switches the active sidebar page (and reveals the sidebar if hidden).
    pub fn set_active_side(&mut self, side: HexSide) {
        self.snapshot.active_side = side;
        self.set_tool_panel_visible(SIDEBAR_ID, true);
        self.pending_actions
            .push_back(DockAction::SidebarPageChanged { side });
        self.pending_actions.push_back(DockAction::LayoutChanged);
    }

    /// Switches the sidebar to a shared [`SidebarView`] (toggling closed if already shown
    /// on the same view when `toggle_if_same` is true).
    pub fn show_sidebar_view(&mut self, view: SidebarView, toggle_if_same: bool) {
        let target = HexSide::from(view);
        if toggle_if_same && self.snapshot.sidebar_visible && self.snapshot.active_side == target {
            self.hide_sidebar();
            return;
        }
        self.set_active_side(target);
    }

    #[must_use]
    pub const fn active_side(&self) -> HexSide {
        self.snapshot.active_side
    }

    #[must_use]
    pub const fn active_sidebar_view(&self) -> Option<SidebarView> {
        self.snapshot.active_side.to_sidebar_view()
    }

    #[must_use]
    pub const fn sidebar_visible(&self) -> bool {
        self.snapshot.sidebar_visible
    }

    #[must_use]
    pub const fn sidebar_on_right(&self) -> bool {
        self.snapshot.sidebar_on_right
    }

    /// Moves the primary sidebar to the left or right edge.
    pub fn move_sidebar_side(&mut self, on_right: bool) {
        if self.snapshot.sidebar_on_right == on_right {
            return;
        }
        self.snapshot.sidebar_on_right = on_right;
        self.layout_revision = self.layout_revision.wrapping_add(1);
        self.pending_actions
            .push_back(DockAction::SidebarSideChanged { on_right });
        self.pending_actions.push_back(DockAction::LayoutChanged);
    }

    pub fn toggle_sidebar_side(&mut self) -> bool {
        let next = !self.snapshot.sidebar_on_right;
        self.move_sidebar_side(next);
        next
    }

    pub fn show_properties(&mut self, visible: bool) {
        self.set_tool_panel_visible(PROPERTIES_ID, visible);
    }

    pub fn toggle_properties(&mut self) -> bool {
        let next = !self.snapshot.properties_visible;
        self.set_tool_panel_visible(PROPERTIES_ID, next);
        next
    }

    #[must_use]
    pub const fn properties_visible(&self) -> bool {
        self.snapshot.properties_visible
    }

    pub fn show_bottom_panel(&mut self) {
        self.set_tool_panel_visible(BOTTOM_ID, true);
    }

    pub fn hide_bottom_panel(&mut self) {
        self.set_tool_panel_visible(BOTTOM_ID, false);
    }

    pub fn toggle_bottom_panel(&mut self) -> bool {
        let next = !self.snapshot.bottom_visible;
        self.set_tool_panel_visible(BOTTOM_ID, next);
        next
    }

    /// Selects a bottom panel tab and reveals the bottom panel when permitted by `asker`.
    pub fn reveal_bottom_panel(
        &mut self,
        tab: BottomTab,
        asker: PanelAsker,
        agents_reveal_terminal: bool,
    ) -> bool {
        let is_console = tab == BottomTab::Terminal;
        if !panel_reveals(asker, is_console, agents_reveal_terminal) {
            return false;
        }
        self.snapshot.active_bottom_tab = tab;
        self.pending_actions
            .push_back(DockAction::BottomTabChanged { tab });
        self.set_tool_panel_visible(BOTTOM_ID, true);
        self.focused_tool_panel = Some(BOTTOM_ID.to_owned());
        self.focus_region = FocusRegion::Bottom;
        self.pending_actions
            .push_back(DockAction::ToolPanelFocused {
                pane_id: BOTTOM_ID.to_owned(),
            });
        true
    }

    pub fn show_bottom_tab(&mut self, tab: BottomTab) {
        self.reveal_bottom_panel(tab, PanelAsker::Person, false);
    }

    #[must_use]
    pub const fn active_bottom_tab(&self) -> BottomTab {
        self.snapshot.active_bottom_tab
    }

    #[must_use]
    pub const fn bottom_visible(&self) -> bool {
        self.snapshot.bottom_visible
    }

    /// Updates saved pixel widths/height for the shell panels (clamped to safe limits).
    pub fn set_panel_sizes(&mut self, left_width: f32, right_width: f32, bottom_height: f32) {
        self.layout_revision = self.layout_revision.wrapping_add(1);
        self.snapshot.left_width = if left_width > 0.0 && left_width.is_finite() {
            left_width.clamp(MIN_SIDE_WIDTH, MAX_SIDE_WIDTH)
        } else {
            0.0
        };
        self.snapshot.right_width = if right_width > 0.0 && right_width.is_finite() {
            right_width.clamp(MIN_SIDE_WIDTH, MAX_SIDE_WIDTH)
        } else {
            0.0
        };
        self.snapshot.bottom_height = if bottom_height > 0.0 && bottom_height.is_finite() {
            bottom_height.clamp(MIN_PANEL_HEIGHT, MAX_PANEL_HEIGHT)
        } else {
            0.0
        };
        self.pending_actions.push_back(DockAction::LayoutChanged);
    }

    /// Sets reference viewport size used when converting ratios <-> pixels during save/load.
    pub fn set_reference_size(&mut self, width: f32, height: f32) {
        if width.is_finite() && width >= 640.0 {
            self.ref_width = width;
        }
        if height.is_finite() && height >= 400.0 {
            self.ref_height = height;
        }
    }

    #[must_use]
    pub const fn layout_snapshot(&self) -> &DockSnapshot {
        &self.snapshot
    }

    pub fn sidebar_drag_down(&mut self, point: Vec2) {
        self.sidebar_drag.pointer_down(point);
    }

    pub fn sidebar_drag_cancel(&mut self) {
        self.sidebar_drag.cancel();
    }

    pub fn sidebar_drag_up(&mut self, point: Vec2, window_bounds: Rect) -> bool {
        let Some(next_right) = self.sidebar_drag.pointer_up(
            point,
            window_bounds.width,
            window_bounds.center().x,
            self.snapshot.sidebar_on_right,
        ) else {
            return false;
        };
        self.move_sidebar_side(next_right);
        true
    }

    /// The bottom-panel height to open at: the saved one when it is worth keeping
    /// (C# `LoadDawnDockLayout`), else `None` and the panel keeps the height its layout gives it.
    #[must_use]
    pub fn kept_panel_height(&self) -> Option<f32> {
        kept_panel_height(self.snapshot.bottom_height)
    }

    /// The width a side opens at: the saved one, else `usual`, between the least and most.
    #[must_use]
    pub fn preferred_side_width(&self, left: bool, usual: f32) -> f32 {
        let saved = if left {
            self.snapshot.left_width
        } else {
            self.snapshot.right_width
        };
        preferred_side(saved, usual)
    }

    /// A drag of a side grip, `width` where it is now: records the width while it is wide enough to
    /// keep, and puts the side away when it is let go of narrower than [`MIN_SIDE_WIDTH`]
    /// (C# `SideGrip`). `left` is the primary side bar's column (the one `sidebar_on_right` puts
    /// on its edge), `finished` the pointer was released. Returns the outcome.
    pub fn drag_side(&mut self, left: bool, width: f32, finished: bool) -> SideDragOutcome {
        let outcome = side_drag_outcome(width);
        if let SideDragOutcome::Keep {
            width,
            remember: true,
        } = outcome
        {
            self.layout_revision = self.layout_revision.wrapping_add(1);
            if left {
                self.snapshot.left_width = width;
            } else {
                self.snapshot.right_width = width;
            }
        }
        if finished {
            if matches!(outcome, SideDragOutcome::Collapse) {
                let id = if left { SIDEBAR_ID } else { PROPERTIES_ID };
                let _ = self.set_tool_panel_visible(id, false);
                self.pending_actions
                    .push_back(DockAction::SideCollapsedByDrag {
                        pane_id: id.to_owned(),
                    });
            }
            self.pending_actions.push_back(DockAction::LayoutChanged);
        }
        outcome
    }

    /// A double click on a side's edge: back to the width the layout has for it (C# `ResetSide`).
    pub fn reset_side_width(&mut self, left: bool) {
        self.layout_revision = self.layout_revision.wrapping_add(1);
        if left {
            self.snapshot.left_width = 0.0;
        } else {
            self.snapshot.right_width = 0.0;
        }
        self.pending_actions.push_back(DockAction::LayoutChanged);
    }

    // ---------------------------------------------------------------------
    // Keyboard focus between the parts of the workbench, the maximized panel
    // ---------------------------------------------------------------------

    #[must_use]
    pub const fn focus_region(&self) -> FocusRegion {
        self.focus_region
    }

    /// Notes where the keyboard is without asking anyone to move it.
    fn note_focus_region(&mut self, region: FocusRegion) {
        self.focus_region = region;
        if region == FocusRegion::Editor {
            self.focused_tool_panel = None;
        }
    }

    /// Puts the keyboard in `region`, revealing a hidden side or panel first (a person asked for
    /// it). Queues [`DockAction::FocusRegionChanged`]; the app then calls
    /// `DockWorkbenchHost::focus_region(region)`. `false` for a region that cannot be shown.
    pub fn focus_region_command(&mut self, region: FocusRegion) -> bool {
        match region.pane_id() {
            None => {
                self.note_focus_region(FocusRegion::Editor);
            }
            Some(id) => {
                if !self.focus_tool_panel(id) {
                    return false;
                }
                self.note_focus_region(region);
            }
        }
        self.pending_actions
            .push_back(DockAction::FocusRegionChanged { region });
        true
    }

    /// The regions the focus cycle can land on right now: the editor and every visible part.
    #[must_use]
    pub fn visible_focus_regions(&self) -> Vec<FocusRegion> {
        FocusRegion::CYCLE
            .into_iter()
            .filter(|region| match region.pane_id() {
                None => true,
                Some(id) => self.is_tool_panel_visible(id),
            })
            .collect()
    }

    /// Moves the keyboard to the next (or previous) visible part of the workbench and returns it
    /// (F6 / Shift+F6).
    pub fn cycle_focus_region(&mut self, backwards: bool) -> Option<FocusRegion> {
        let regions = self.visible_focus_regions();
        if regions.len() < 2 {
            return None;
        }
        let at = regions
            .iter()
            .position(|r| *r == self.focus_region)
            .unwrap_or(0);
        let next = if backwards {
            (at + regions.len() - 1) % regions.len()
        } else {
            (at + 1) % regions.len()
        };
        let region = regions[next];
        self.focus_region_command(region).then_some(region)
    }

    #[must_use]
    pub const fn bottom_maximized(&self) -> bool {
        self.bottom_maximized
    }

    /// The bottom panel over the whole column, or given its height back. Opens the panel first when
    /// it is away. Not saved: a restart brings the layout back as it was before.
    pub fn toggle_maximize_bottom_panel(&mut self) -> bool {
        let next = !self.bottom_maximized;
        if next {
            let _ = self.set_tool_panel_visible(BOTTOM_ID, true);
        }
        self.set_bottom_maximized(next);
        next
    }

    pub fn set_bottom_maximized(&mut self, maximized: bool) {
        if self.bottom_maximized == maximized {
            return;
        }
        self.bottom_maximized = maximized;
        self.pending_actions
            .push_back(DockAction::PanelMaximizeChanged { maximized });
        self.pending_actions.push_back(DockAction::LayoutChanged);
    }

    // ---------------------------------------------------------------------
    // The center tab strip's own words (`tab-moved:`, `close:`)
    // ---------------------------------------------------------------------

    /// The document the tab at strip index `tab_index` of `pane_id` stands for, `None` for the
    /// Horizon preview tab or an index with no tab (use it for `close:{index}` from the strip, a
    /// middle click, or the keyboard).
    #[must_use]
    pub fn tab_document_at(&self, pane_id: u32, tab_index: usize) -> Option<&DocumentRef> {
        let group = self.split_tree.find_group(pane_id)?;
        let slot = resolve_horizon_tab_slot(
            group.documents().len(),
            group.pinned_count(),
            self.has_horizon_tab(),
            self.horizon_tab_index,
        );
        match resolve_tab_target(tab_index, group.documents().len(), slot) {
            TabSlotTarget::Document(i) => group.documents().get(i),
            TabSlotTarget::Preview | TabSlotTarget::None => None,
        }
    }

    /// Takes the center tab strip's `tab-moved:{from}->{to}` (a tab dragged along the strip, or
    /// moved with Ctrl+Shift+PageUp/Down): the dock's order follows, pinned tabs staying first,
    /// and [`DockAction::ReorderTabs`] says what the document order must become. Returns whether
    /// the action was a tab move.
    pub fn handle_tab_action(&mut self, action: &Action) -> bool {
        let Action::Custom(raw) = action else {
            return false;
        };
        let Some(rest) = raw.strip_prefix("tab-moved:") else {
            return false;
        };
        let Some((from, to)) = rest.split_once("->") else {
            return false;
        };
        let (Ok(from), Ok(to)) = (from.parse::<usize>(), to.parse::<usize>()) else {
            return false;
        };
        let pane_id = self.active_pane_id();
        let _ = self.reorder_tab(pane_id, from, to);
        true
    }

    // ---------------------------------------------------------------------
    // Tab tear/drag & Horizon Game Preview tab slot
    // ---------------------------------------------------------------------

    pub fn set_horizon_tab_open(&mut self, open: bool) {
        self.horizon_tab_open = open;
        if !open {
            self.horizon_tab_active = false;
            self.horizon_tab_index = usize::MAX;
        }
    }

    pub fn set_horizon_tab_active(&mut self, active: bool) {
        if active {
            self.horizon_tab_open = true;
            self.horizon_tab_active = true;
            self.pending_actions
                .push_back(DockAction::ActivateHorizonPreview);
        } else {
            self.horizon_tab_active = false;
        }
    }

    #[must_use]
    pub const fn has_horizon_tab(&self) -> bool {
        self.horizon_tab_open || self.horizon_tab_active
    }

    #[must_use]
    pub fn horizon_tab_slot(&self) -> Option<usize> {
        let group = self.split_tree.active_group();
        resolve_horizon_tab_slot(
            group.documents().len(),
            group.pinned_count(),
            self.has_horizon_tab(),
            self.horizon_tab_index,
        )
    }

    /// Starts tearing a tab out of `pane_id`.
    pub fn begin_tab_tear(&mut self, pane_id: u32, tab_index: usize, pointer: Vec2) -> bool {
        let has_horizon = self.has_horizon_tab();
        let stored = self.horizon_tab_index;
        let Some(group) = self.split_tree.find_group(pane_id) else {
            return false;
        };
        let slot = resolve_horizon_tab_slot(
            group.documents().len(),
            group.pinned_count(),
            has_horizon,
            stored,
        );
        let TabSlotTarget::Document(doc_idx) =
            resolve_tab_target(tab_index, group.documents().len(), slot)
        else {
            return false;
        };
        let Some(doc) = group.documents().get(doc_idx) else {
            return false;
        };
        self.tab_tear = Some(TabTearState {
            pane_id,
            tab_index,
            doc_key: doc.key.clone(),
            pointer,
            preview: None,
        });
        true
    }

    /// Updates an active tab tear-off drag and returns the current split preview, if any.
    pub fn update_tab_tear(&mut self, pointer: Vec2, editor_bounds: Rect) -> Option<DropPreview> {
        let tear = self.tab_tear.as_mut()?;
        tear.pointer = pointer;
        let preview = self
            .split_tree
            .find_group(tear.pane_id)
            .and_then(|g| g.document(&tear.doc_key))
            .and_then(|doc| find_tab_tear_off_zone(doc, pointer, editor_bounds));
        tear.preview = preview;
        preview
    }

    /// Completes an active tab tear-off drag, opening the torn document to the side when
    /// dropped on an editor half.
    pub fn drop_tab_tear(&mut self, pointer: Vec2, editor_bounds: Rect) -> Option<DropPreview> {
        let tear = self.tab_tear.take()?;
        let preview = self
            .split_tree
            .find_group(tear.pane_id)
            .and_then(|g| g.document(&tear.doc_key))
            .and_then(|doc| find_tab_tear_off_zone(doc, pointer, editor_bounds))?;
        self.split_tree.set_active_pane(tear.pane_id);
        let _ = self.open_to_side(&tear.doc_key, EditorSplitAxis::Horizontal);
        Some(preview)
    }

    pub fn cancel_tab_tear(&mut self) {
        self.tab_tear = None;
    }

    #[must_use]
    pub const fn active_tab_tear(&self) -> Option<&TabTearState> {
        self.tab_tear.as_ref()
    }

    /// Resolves an internal workbench drop zone for a dragged document proxy.
    #[must_use]
    pub fn find_drop_zone(
        &self,
        point: Vec2,
        terminal_bounds: Option<Rect>,
        agents_bounds: Option<Rect>,
        editor_bounds: Option<Rect>,
    ) -> DropPreview {
        let allow_split = self.active_document().is_some_and(DocumentRef::can_split);
        find_internal_drop_zone(
            point,
            terminal_bounds,
            agents_bounds,
            editor_bounds,
            allow_split,
        )
    }

    /// Handles dropping a file proxy onto a resolved internal drop zone.
    pub fn drop_proxy(
        &mut self,
        path: impl Into<PathBuf>,
        point: Vec2,
        terminal_bounds: Option<Rect>,
        agents_bounds: Option<Rect>,
        editor_bounds: Option<Rect>,
    ) -> InternalDropZone {
        let path = path.into();
        let preview = self.find_drop_zone(point, terminal_bounds, agents_bounds, editor_bounds);
        match preview.zone {
            InternalDropZone::Terminal | InternalDropZone::Agents => {
                self.pending_actions.push_back(DockAction::DropProxy {
                    zone: preview.zone,
                    path,
                });
            }
            InternalDropZone::SplitLeft | InternalDropZone::SplitRight => {
                let key = self.open_document(path.clone());
                let _ = self.open_to_side(&key, EditorSplitAxis::Horizontal);
                self.pending_actions.push_back(DockAction::DropProxy {
                    zone: preview.zone,
                    path,
                });
            }
            InternalDropZone::None => {}
        }
        preview.zone
    }

    // ---------------------------------------------------------------------
    // Layout save / restore / reset
    // ---------------------------------------------------------------------

    /// Captures the current shell layout as a [`horizon_docking::DockLayoutState`], the one that is
    /// saved: a maximized bottom panel is saved at the height it will come back to.
    #[must_use]
    pub fn capture_layout_state(&self) -> DockLayoutState {
        self.layout_state(false)
    }

    /// The layout the live host shows: [`Self::capture_layout_state`] with the bottom panel holding
    /// the column while it is maximized.
    #[must_use]
    fn live_layout_state(&self) -> DockLayoutState {
        let mut state = self.layout_state(true);
        // A hidden side pane reopens beside the center column, including its bottom
        // panel. The primary sidebar also wraps the properties pane when it is open.
        for (id, siblings) in [
            (SIDEBAR_ID, &[BOTTOM_ID, PROPERTIES_ID][..]),
            (PROPERTIES_ID, &[BOTTOM_ID][..]),
        ] {
            if let Some(placement) = state.remembered_placements.get_mut(id) {
                placement.anchor_subtree_pane_ids =
                    Some(siblings.iter().map(|id| (*id).to_owned()).collect());
            }
        }
        state
    }

    fn layout_state(&self, live: bool) -> DockLayoutState {
        let mut state = build_layout_state(&self.snapshot, self.ref_width, self.ref_height);
        if live && self.bottom_maximized && self.snapshot.bottom_visible {
            maximize_bottom_in_layout(&mut state);
        }
        for panel in &self.custom_panels {
            let visible = self
                .custom_visibility
                .get(&panel.id)
                .copied()
                .unwrap_or(panel.default_visible);
            state.visibility.insert(panel.id.clone(), visible);
        }
        state
    }

    /// Applies a [`DockLayoutState`] snapshot to this controller.
    pub fn apply_layout_state(&mut self, state: &DockLayoutState) {
        self.layout_revision = self.layout_revision.wrapping_add(1);
        let mut next = read_layout_state(state, self.ref_width, self.ref_height);
        next.active_bottom_tab = self.snapshot.active_bottom_tab;
        self.snapshot = next;
        for panel in &self.custom_panels {
            if let Some(&visible) = state.visibility.get(&panel.id) {
                self.custom_visibility.insert(panel.id.clone(), visible);
            }
        }
        if self.bottom_maximized {
            self.bottom_maximized = false;
            self.pending_actions
                .push_back(DockAction::PanelMaximizeChanged { maximized: false });
        }
        self.pending_actions.push_back(DockAction::LayoutChanged);
    }

    /// Serializes the current dock layout to pretty JSON.
    pub fn save_layout_json(&self) -> Result<String, String> {
        self.capture_layout_state()
            .to_json_pretty()
            .map_err(|e| e.to_string())
    }

    /// Restores the dock layout from JSON produced by [`Self::save_layout_json`].
    pub fn load_layout_json(&mut self, json: &str) -> Result<(), String> {
        let state = DockLayoutState::from_json(json).map_err(|e| e.to_string())?;
        self.apply_layout_state(&state);
        Ok(())
    }

    /// Writes the current layout JSON to an explicit path.
    pub fn save_layout_to_path(&self, path: &Path) -> Result<(), String> {
        save_layout_state_to_path(path, &self.capture_layout_state())
    }

    /// Loads and applies a layout JSON file from an explicit path.
    pub fn load_layout_from_path(&mut self, path: &Path) -> Result<(), String> {
        let state = load_layout_state_from_path(path)?;
        self.apply_layout_state(&state);
        Ok(())
    }

    /// Resets shell panel placement, visibility, and sizes back to defaults.
    pub fn reset_layout(&mut self) {
        self.layout_revision = self.layout_revision.wrapping_add(1);
        self.snapshot = DockSnapshot {
            sidebar_on_right: false,
            sidebar_visible: true,
            properties_visible: true,
            // C# `ResetWorkspaceLayout`: side bar, properties and panel all shown, none folded
            bottom_visible: true,
            left_width: 0.0,
            right_width: 0.0,
            bottom_height: 0.0,
            active_side: HexSide::Explorer,
            active_bottom_tab: BottomTab::Terminal,
        };
        for panel in &self.custom_panels {
            self.custom_visibility
                .insert(panel.id.clone(), panel.default_visible);
        }
        self.focus_region = FocusRegion::Editor;
        self.focused_tool_panel = None;
        if self.bottom_maximized {
            self.bottom_maximized = false;
            self.pending_actions
                .push_back(DockAction::PanelMaximizeChanged { maximized: false });
        }
        self.pending_actions.push_back(DockAction::LayoutReset);
        self.pending_actions.push_back(DockAction::LayoutChanged);
    }

    // ---------------------------------------------------------------------
    // Horizon DockWorkspace, DockHost & TabStrip widget binding
    // ---------------------------------------------------------------------

    pub fn set_chrome_style(&mut self, style: DockChromeStyle) {
        self.chrome_style = style;
    }

    #[must_use]
    pub const fn chrome_style(&self) -> DockChromeStyle {
        self.chrome_style
    }

    pub fn set_popout_enabled(&mut self, enabled: bool) {
        self.popout_enabled = enabled;
    }

    #[must_use]
    pub const fn popout_enabled(&self) -> bool {
        self.popout_enabled
    }

    /// Builds a standalone [`horizon_docking::DockWorkspace`] populated with all
    /// built-in and custom tool panes plus the center editor slot.
    #[must_use]
    pub fn build_workspace(&self) -> DockWorkspace {
        let mut workspace = DockWorkspace::new();
        workspace.set_has_center_slot(true);
        for spec in self.core_tool_panels() {
            let _ = workspace.register_pane(spec.to_dock_pane());
        }
        for spec in &self.custom_panels {
            let _ = workspace.register_pane(spec.to_dock_pane());
        }
        workspace.apply_layout(self.live_layout_state());
        workspace
    }

    /// Builds a [`horizon_ui::dock_widget::DockHost`] bound to this dock's panes,
    /// chrome style, popout setting, and current layout state.
    #[must_use]
    pub fn build_host(&self) -> DockHost {
        let mut host = DockHost::new();
        host.set_chrome_style(self.chrome_style);
        if self.chrome_style == DockChromeStyle::Flat {
            // No pane caption (title, split and close buttons) above the panel's own header.
            host.set_chrome(false, 0.0, 4.0);
        }
        host.set_popout_enabled(self.popout_enabled);
        host.observe_changes();
        {
            let ws = host.workspace_mut();
            ws.set_has_center_slot(true);
        }
        self.register_tool_panes(&host);
        self.sync_host(&host);
        host
    }

    /// Registers core and custom tool panes on an existing [`DockHost`].
    pub fn register_tool_panes(&self, host: &DockHost) {
        for spec in self.core_tool_panels() {
            let _ = host.register_pane(spec.to_dock_pane(), spec.to_pane_view());
        }
        for spec in &self.custom_panels {
            let _ = host.register_pane(spec.to_dock_pane(), spec.to_pane_view());
        }
    }

    /// Pushes this controller's layout snapshot, visibility, and focused pane to `host`.
    pub fn sync_host(&self, host: &DockHost) {
        if let Ok(json) = self.live_layout_state().to_json_pretty() {
            let _ = host.load_layout_json(&json);
        }
        if let Some(focused) = self.focused_tool_panel.as_deref()
            && self.is_tool_panel_visible(focused)
        {
            let _ = host.focus_pane(focused);
        }
    }

    /// Constructs a [`DockHost`] and attaches it directly to a Horizon [`Ui`].
    pub fn attach_host(&self, ui: &mut Ui) -> WidgetId {
        let host = self.build_host();
        ui.add(host)
    }

    /// Reconciles visibility, active pane, and popout events emitted by `host` back into
    /// this controller and queues corresponding [`DockAction`]s.
    pub fn poll_host_events(&mut self, host: &DockHost) {
        // Read snapshots first so no Ref borrow stays alive across subsequent calls.
        // Avoid allocating when no custom panels exist or active pane did not change.
        let (sidebar_vis, props_vis, bottom_vis, active_pane, custom_vis) = {
            let ws = host.workspace();
            let custom_vis: Vec<(String, bool)> = if self.custom_panels.is_empty() {
                Vec::new()
            } else {
                self.custom_panels
                    .iter()
                    .filter_map(|p| {
                        let vis = ws.is_pane_visible(&p.id);
                        (self.custom_visibility.get(&p.id).copied() != Some(vis))
                            .then(|| (p.id.clone(), vis))
                    })
                    .collect()
            };
            let active_changed = ws.active_pane_id().and_then(|active| {
                (self.focused_tool_panel.as_deref() != Some(active)).then(|| active.to_owned())
            });
            (
                ws.is_pane_visible(SIDEBAR_ID),
                ws.is_pane_visible(PROPERTIES_ID),
                ws.is_pane_visible(BOTTOM_ID),
                active_changed,
                custom_vis,
            )
        };

        let seen = self.host_seen.replace((sidebar_vis, props_vis, bottom_vis));
        let host_changed = |now: bool, was: fn(&(bool, bool, bool)) -> bool| {
            seen.as_ref().is_some_and(|s| was(s) != now)
        };
        if host_changed(sidebar_vis, |s| s.0) && self.snapshot.sidebar_visible != sidebar_vis {
            self.snapshot.sidebar_visible = sidebar_vis;
            self.pending_actions
                .push_back(DockAction::ToolPanelVisibility {
                    pane_id: SIDEBAR_ID.to_owned(),
                    visible: sidebar_vis,
                });
        }
        if host_changed(props_vis, |s| s.1) && self.snapshot.properties_visible != props_vis {
            self.snapshot.properties_visible = props_vis;
            self.pending_actions
                .push_back(DockAction::ToolPanelVisibility {
                    pane_id: PROPERTIES_ID.to_owned(),
                    visible: props_vis,
                });
        }
        if host_changed(bottom_vis, |s| s.2) && self.snapshot.bottom_visible != bottom_vis {
            self.snapshot.bottom_visible = bottom_vis;
            self.pending_actions
                .push_back(DockAction::ToolPanelVisibility {
                    pane_id: BOTTOM_ID.to_owned(),
                    visible: bottom_vis,
                });
        }
        for (id, visible) in custom_vis {
            if self.custom_visibility.get(&id).copied() != Some(visible) {
                self.custom_visibility.insert(id.clone(), visible);
                self.pending_actions
                    .push_back(DockAction::ToolPanelVisibility {
                        pane_id: id,
                        visible,
                    });
            }
        }
        if let Some(active) = active_pane
            && self.focused_tool_panel.as_deref() != Some(active.as_str())
        {
            self.focused_tool_panel = Some(active.clone());
            self.pending_actions
                .push_back(DockAction::ToolPanelFocused { pane_id: active });
        }

        for req in host.drain_popout_requests() {
            self.pending_actions
                .push_back(DockAction::PopoutRequested(req));
        }
        for event in host.drain_popout_events() {
            self.pending_actions
                .push_back(DockAction::PopoutEvent(event));
        }
    }

    /// Requests secondary window popout for a tool panel on `host`.
    pub fn popout_tool_panel(
        &mut self,
        host: &DockHost,
        pane_id: &str,
        suggested_bounds: Option<Rect>,
    ) -> Option<DockPopoutId> {
        let id = host.popout_pane(pane_id, suggested_bounds)?;
        for req in host.drain_popout_requests() {
            self.pending_actions
                .push_back(DockAction::PopoutRequested(req));
        }
        Some(id)
    }

    /// Builds a [`TabStrip<String>`] for an editor pane group.
    #[must_use]
    pub fn build_tab_strip(&self, pane_id: u32) -> TabStrip<String> {
        let Some(group) = self.split_tree.find_group(pane_id) else {
            return TabStrip::default();
        };
        build_tab_strip(
            group.documents(),
            group.active_key(),
            self.has_horizon_tab(),
            self.horizon_tab_active,
            self.horizon_tab_index,
        )
    }

    /// Builds a retained [`TabStripView`] widget for an editor pane group.
    #[must_use]
    pub fn build_tab_strip_view(&self, pane_id: u32) -> TabStripView {
        TabStripView::new(self.build_tab_strip(pane_id)).with_hide_clipped_tabs(true)
    }

    /// Synchronizes an existing [`TabStrip<String>`] with an editor pane group.
    pub fn sync_tab_strip(&self, pane_id: u32, strip: &mut TabStrip<String>) {
        let Some(group) = self.split_tree.find_group(pane_id) else {
            *strip = TabStrip::default();
            return;
        };
        sync_tab_strip(
            strip,
            group.documents(),
            group.active_key(),
            self.has_horizon_tab(),
            self.horizon_tab_active,
            self.horizon_tab_index,
        );
    }

    /// Builds a complete [`DockWorkbenchHost`] binding this dock's tool panels,
    /// center tab strip, and embedded center document slot.
    #[must_use]
    pub fn build_workbench_host(&self) -> DockWorkbenchHost {
        let mut dock_host = self.build_host();
        let center_tabs = self.build_tab_strip_view(self.active_pane_id());
        // Panes without the keyboard step back, so the one being worked in leads.
        dock_host.set_quiet_neighbours(true);
        let mut wb = DockWorkbenchHost::new(dock_host, center_tabs);
        wb.dock_layout_revision = Some((self.layout_revision, self.bottom_maximized));
        wb
    }

    /// Attaches a complete [`DockWorkbenchHost`] to a Horizon [`Ui`].
    pub fn attach_workbench_host(&self, ui: &mut Ui) -> WidgetId {
        ui.add(self.build_workbench_host())
    }

    /// Syncs both the tool-panel [`DockHost`] and center [`TabStripView`] inside `wb`.
    pub fn sync_workbench_host(&self, wb: &mut DockWorkbenchHost) {
        self.sync_workbench_host_with_animation(wb, true);
    }

    pub(crate) fn sync_workbench_host_with_animation(
        &self,
        wb: &mut DockWorkbenchHost,
        animated: bool,
    ) {
        let revision = (self.layout_revision, self.bottom_maximized);
        if !animated || wb.dock_layout_revision != Some(revision) {
            self.sync_host(&wb.dock_host);
            wb.dock_layout_revision = Some(revision);
        } else if !self.bottom_maximized {
            for id in [SIDEBAR_ID, PROPERTIES_ID, BOTTOM_ID]
                .into_iter()
                .chain(self.custom_panels.iter().map(|panel| panel.id.as_str()))
            {
                wb.dock_host
                    .set_pane_open(id, self.is_tool_panel_visible(id), true);
            }
            if let Some(focused) = self.focused_tool_panel.as_deref()
                && self.is_tool_panel_visible(focused)
                && wb.dock_host.focused_pane_id().as_deref() != Some(focused)
            {
                let _ = wb.dock_host.focus_pane(focused);
            }
        }
        let pane_id = self.active_pane_id();
        if let Some(view) = wb.center_tabs_mut() {
            // Only when the dock itself holds the documents: the app keeps the editor's tabs in
            // `sync_editor_tabs`, and an empty dock group here blanked the whole tab row each time a
            // panel was toggled.
            if self
                .split_tree
                .find_group(pane_id)
                .is_some_and(|group| !group.documents().is_empty())
            {
                self.sync_tab_strip(pane_id, &mut view.strip);
            }
        } else {
            wb.set_center_tabs(self.build_tab_strip_view(pane_id));
        }
    }

    /// Processes a [`horizon_ui::Action`] emitted by [`DockHost`] (`dock.active:*`,
    /// `dock.activate:*`, `dock.close:*`, `dock.float:*`, `dock.redock:*`,
    /// `dock.popout:*:*`, `dock.external:*:*`, `dock.visibility:*:*`, `dock.layout`),
    /// updating retained state and queueing corresponding [`DockAction`]s.
    ///
    /// Returns `true` when the action was recognized and handled.
    pub fn handle_host_action(&mut self, action: &Action, host: Option<&DockHost>) -> bool {
        let Action::Custom(raw) = action else {
            return false;
        };
        if raw == "dock.layout" {
            if let Some(h) = host
                && !h.any_pane_animating()
            {
                let before = self.snapshot;
                self.sync_retained_layout_from_host(h);
                let _ = self.settle_dragged_panels(h, &before);
            }
            self.pending_actions.push_back(DockAction::LayoutChanged);
            return true;
        }
        if raw.starts_with("tab-moved:") {
            return self.handle_tab_action(action);
        }
        if let Some(id) = raw
            .strip_prefix("dock.active:")
            .or_else(|| raw.strip_prefix("dock.activate:"))
        {
            if id.is_empty() {
                self.focused_tool_panel = None;
            } else {
                self.focused_tool_panel = Some(id.to_owned());
                self.pending_actions
                    .push_back(DockAction::ToolPanelFocused {
                        pane_id: id.to_owned(),
                    });
                self.note_focus_region(FocusRegion::of_pane(id));
            }
            return true;
        }
        if let Some(id) = raw.strip_prefix("dock.close:") {
            let _ = self.set_tool_panel_visible(id, false);
            return true;
        }
        if let Some(id) = raw.strip_prefix("dock.float:") {
            self.pending_actions
                .push_back(DockAction::ToolPanelFloated {
                    pane_id: id.to_owned(),
                });
            if let Some(h) = host {
                self.sync_retained_layout_from_host(h);
            }
            return true;
        }
        if let Some(id) = raw.strip_prefix("dock.redock:") {
            self.pending_actions
                .push_back(DockAction::ToolPanelRedocked {
                    pane_id: id.to_owned(),
                });
            if let Some(h) = host {
                self.sync_retained_layout_from_host(h);
            }
            return true;
        }
        if let Some(rest) = raw.strip_prefix("dock.visibility:") {
            let mut parts = rest.splitn(2, ':');
            if let (Some(flag), Some(id)) = (parts.next(), parts.next()) {
                let visible = flag == "1";
                // The workspace inserts a pane at the start of its opening spring.
                // A rapid reversal can leave that insertion queued while it is closing.
                if visible
                    && !self.is_tool_panel_visible(id)
                    && host.is_some_and(DockHost::any_pane_animating)
                {
                    return true;
                }
                let _ = self.set_tool_panel_visible(id, visible);
                return true;
            }
            return false;
        }
        if let Some(rest) = raw.strip_prefix("dock.external:") {
            let mut parts = rest.splitn(2, ':');
            if let (Some(pane_id), Some(zone_id)) = (parts.next(), parts.next()) {
                self.pending_actions
                    .push_back(DockAction::ToolPanelExternalDocked {
                        pane_id: pane_id.to_owned(),
                        zone_id: zone_id.to_owned(),
                    });
                return true;
            }
            return false;
        }
        if let Some(rest) = raw.strip_prefix("dock.popout:") {
            if let Some(h) = host {
                for req in h.drain_popout_requests() {
                    self.pending_actions
                        .push_back(DockAction::PopoutRequested(req));
                }
            }
            let _ = rest;
            return true;
        }
        if raw == "dock.drag_cancel" {
            if let Some(h) = host {
                h.cancel_external_pane_drag();
            }
            self.tab_tear = None;
            self.pending_actions.push_back(DockAction::DragCancelled);
            return true;
        }
        if let Some(rest) = raw.strip_prefix("dock.external_drag_end:") {
            let mut parts = rest.rsplitn(2, ':');
            if let (Some(flag), Some(pane_id)) = (parts.next(), parts.next()) {
                let changed = flag == "1";
                if changed && let Some(h) = host {
                    self.sync_retained_layout_from_host(h);
                }
                self.pending_actions
                    .push_back(DockAction::ExternalPaneDragEnded {
                        pane_id: pane_id.to_owned(),
                        changed,
                    });
                return true;
            }
            return false;
        }
        if raw == "hex.tab_drag_cancel" {
            self.tab_tear = None;
            self.pending_actions.push_back(DockAction::DragCancelled);
            return true;
        }
        if let Some(idx_str) = raw.strip_prefix("hex.tab_drag_start:")
            && let Ok(tab_index) = idx_str.parse::<usize>()
        {
            let pane_id = self.active_pane_id();
            let _ = self.begin_tab_tear(pane_id, tab_index, Vec2::ZERO);
            return true;
        }
        if let Some(coords) = raw.strip_prefix("hex.tab_drag_move:")
            && let Some(point) = parse_point_pair(coords)
        {
            let editor_bounds = host
                .and_then(|h| h.workspace().arranged_center())
                .unwrap_or(Rect::new(0.0, 0.0, self.ref_width, self.ref_height));
            let preview = self.update_tab_tear(point, editor_bounds);
            if let Some(tear) = self.tab_tear.as_ref() {
                self.pending_actions.push_back(DockAction::TabDragMoved {
                    tab_index: tear.tab_index,
                    pointer: point,
                    preview,
                });
            }
            return true;
        }
        if let Some(coords) = raw.strip_prefix("hex.tab_drag_drop:")
            && let Some(point) = parse_point_pair(coords)
        {
            let editor_bounds = host
                .and_then(|h| h.workspace().arranged_center())
                .unwrap_or(Rect::new(0.0, 0.0, self.ref_width, self.ref_height));
            let tab_index = self.tab_tear.as_ref().map_or(0, |t| t.tab_index);
            let dropped = self.drop_tab_tear(point, editor_bounds);
            let zone = dropped.map_or(InternalDropZone::None, |p| p.zone);
            self.pending_actions.push_back(DockAction::TabDragDropped {
                tab_index,
                pointer: point,
                zone,
            });
            return true;
        }
        false
    }

    /// Attaches an external dock zone descriptor onto `host`.
    pub fn attach_external_zone(&self, host: &DockHost, zone: DockExternalZone) {
        host.attach_zone(zone);
    }

    /// Detaches an external dock zone from `host`.
    pub fn detach_external_zone(&self, host: &DockHost, zone_id: &str) -> bool {
        host.detach_zone(zone_id)
    }

    /// Starts dragging `pane_id` from an external zone into `host`, rejecting duplicate drags.
    pub fn begin_external_pane_drag(
        &mut self,
        host: &DockHost,
        pane_id: &str,
        pointer: Vec2,
    ) -> bool {
        if self.tab_tear.is_some() || host.is_dragging_pane() {
            return false;
        }
        host.begin_external_pane_drag(pane_id, pointer)
    }

    /// Updates an active external pane drag preview target on `host`.
    pub fn update_external_pane_drag(
        &self,
        host: &DockHost,
        pointer: Vec2,
    ) -> Option<DockDropTarget> {
        host.update_external_pane_drag(pointer)
    }

    /// Completes an active external pane drag on `host`, syncing retained layout on change.
    pub fn end_external_pane_drag(&mut self, host: &DockHost, pointer: Vec2) -> bool {
        let pane_id = host.dragging_pane_id().unwrap_or_default();
        let changed = host.end_external_pane_drag(pointer);
        if changed {
            self.sync_retained_layout_from_host(host);
            self.pending_actions.push_back(DockAction::LayoutChanged);
        }
        if !pane_id.is_empty() {
            self.pending_actions
                .push_back(DockAction::ExternalPaneDragEnded { pane_id, changed });
        }
        changed
    }

    /// Cancels any active external pane drag or tab tear-off drag without modifying layout.
    pub fn cancel_external_pane_drag(&mut self, host: &DockHost) {
        host.cancel_external_pane_drag();
        self.tab_tear = None;
        self.pending_actions.push_back(DockAction::DragCancelled);
    }

    /// Reads the live [`DockLayoutState`] from `host` back into [`DockSnapshot`] and
    /// custom-panel retained visibility without overwriting `active_bottom_tab`.
    pub fn sync_retained_layout_from_host(&mut self, host: &DockHost) {
        let state = host.workspace().capture_layout();
        let mut next = read_layout_state(&state, self.ref_width, self.ref_height);
        // Visibility is the app's to decide (`set_tool_panel_visible`), never read back from a host
        // that may still be a layout behind; closes made in the host come as `dock.close:` actions.
        next.sidebar_visible = self.snapshot.sidebar_visible;
        next.properties_visible = self.snapshot.properties_visible;
        next.bottom_visible = self.snapshot.bottom_visible;
        next.active_bottom_tab = self.snapshot.active_bottom_tab;
        if self.bottom_maximized {
            // What the host shows is the maximized split, not the height the panel comes back to
            next.bottom_height = self.snapshot.bottom_height;
        }
        self.snapshot = next;
        for panel in &self.custom_panels {
            if let Some(&visible) = state.visibility.get(&panel.id) {
                self.custom_visibility.insert(panel.id.clone(), visible);
            }
        }
    }

    /// After a drag of a divider, the way C# `SideGrip` settles it: a side let go of narrower than
    /// [`MIN_SIDE_WIDTH`] is put away (kept as wide again as it was before the drag), one dragged
    /// wider than [`MAX_SIDE_WIDTH`] and a bottom panel outside [`MIN_PANEL_HEIGHT`]..
    /// [`MAX_PANEL_HEIGHT`] are put back inside them. `true` when the host has to be shown the
    /// settled layout again ([`Self::sync_host`] is called then).
    fn settle_dragged_panels(&mut self, host: &DockHost, before: &DockSnapshot) -> bool {
        let state = host.workspace().capture_layout();
        let mut changed = false;
        for id in [SIDEBAR_ID, PROPERTIES_ID] {
            let visible = if id == SIDEBAR_ID {
                self.snapshot.sidebar_visible
            } else {
                self.snapshot.properties_visible
            };
            if !visible {
                continue;
            }
            let Some(raw) = placed_pane_width(&state, id, self.ref_width) else {
                continue;
            };
            match side_drag_outcome(raw) {
                SideDragOutcome::Collapse => {
                    if id == SIDEBAR_ID {
                        self.snapshot.sidebar_visible = false;
                        self.snapshot.left_width = before.left_width;
                    } else {
                        self.snapshot.properties_visible = false;
                        self.snapshot.right_width = before.right_width;
                    }
                    if self.focused_tool_panel.as_deref() == Some(id) {
                        self.focused_tool_panel = None;
                    }
                    self.pending_actions
                        .push_back(DockAction::ToolPanelVisibility {
                            pane_id: id.to_owned(),
                            visible: false,
                        });
                    self.pending_actions
                        .push_back(DockAction::SideCollapsedByDrag {
                            pane_id: id.to_owned(),
                        });
                    changed = true;
                }
                SideDragOutcome::Keep { width, .. } => {
                    if raw > width + 0.5 {
                        changed = true;
                    }
                }
            }
        }
        if !self.bottom_maximized
            && self.snapshot.bottom_visible
            && let Some(raw) = placed_bottom_height(&state, self.ref_height)
            && (raw > MAX_PANEL_HEIGHT + 0.5 || raw < MIN_PANEL_HEIGHT - 0.5)
        {
            changed = true;
        }
        if changed {
            self.pending_actions.push_back(DockAction::LayoutChanged);
            self.sync_host(host);
        }
        changed
    }

    // ---------------------------------------------------------------------
    // Split workflow commands & magnetic divider snapping (DawnScene.Split.cs)
    // ---------------------------------------------------------------------

    /// Toggles side-by-side split view (`Ctrl+\`). Collapses when already split;
    /// otherwise pairs the active splittable document with the last other splittable
    /// document (or `fallback_other_key`).
    pub fn toggle_split(&mut self, fallback_other_key: Option<&str>) -> bool {
        if self.split_tree.is_split() {
            let active = self.active_document().cloned();
            self.collapse_to_single(active);
            self.last_snapped_center = true;
            return true;
        }
        let Some(current) = self.active_document().cloned() else {
            return false;
        };
        if !current.can_split() {
            self.pending_actions.push_back(DockAction::StatusMessage {
                text: "Only code files can be split side by side.".to_owned(),
                is_error: true,
            });
            return false;
        }
        let other = fallback_other_key
            .and_then(|k| self.split_tree.active_group().document(k).cloned())
            .filter(|d| d.key != current.key && d.can_split())
            .or_else(|| {
                self.split_tree
                    .active_group()
                    .documents()
                    .iter()
                    .rev()
                    .find(|d| d.key != current.key && d.can_split())
                    .cloned()
            });
        let Some(other_doc) = other else {
            self.pending_actions.push_back(DockAction::StatusMessage {
                text: "Open another text file to split side by side.".to_owned(),
                is_error: true,
            });
            return false;
        };
        let other_title = other_doc.title.clone();
        let current_title = current.title.clone();
        self.split_tree.collapse_to_single(Some(other_doc));
        let new_id = self
            .split_tree
            .split_active(EditorSplitAxis::Horizontal, Some(current));
        self.last_snapped_center = true;
        self.pending_actions.push_back(DockAction::SplitChanged {
            active_pane_id: new_id,
            pane_count: self.split_tree.leaf_count(),
        });
        self.pending_actions.push_back(DockAction::StatusMessage {
            text: format!("Split {other_title} | {current_title}."),
            is_error: false,
        });
        true
    }

    /// Mirrors C# `SplitFollows`: preserves pane assignment when switching to a
    /// document already active in another split pane, and collapses splits when
    /// switching to a non-splittable document.
    pub fn split_follows(&mut self, doc: DocumentRef) {
        if !self.split_tree.is_split() {
            if doc.can_split() {
                self.split_tree.active_group_mut().add_or_activate(doc);
            }
            return;
        }
        if !doc.can_split() {
            self.collapse_to_single(Some(doc));
            return;
        }
        if self.split_tree.active_group().active_key() == Some(doc.key.as_str()) {
            return;
        }
        if let Some(pane_id) = self
            .split_tree
            .find_group_with_active(&doc.key)
            .map(EditorPaneGroup::id)
        {
            self.split_tree.set_active_pane(pane_id);
            self.pending_actions.push_back(DockAction::SplitChanged {
                active_pane_id: pane_id,
                pane_count: self.split_tree.leaf_count(),
            });
            return;
        }
        self.split_tree.active_group_mut().add_or_activate(doc);
    }

    /// Prunes closed or non-splittable documents from split panes and collapses empty branches.
    pub fn prune_closed_split_documents(&mut self, live_keys: &[String]) -> bool {
        let changed = self
            .split_tree
            .prune_documents(|doc| doc.can_split() && live_keys.iter().any(|k| k == &doc.key));
        if changed {
            self.pending_actions.push_back(DockAction::SplitChanged {
                active_pane_id: self.split_tree.active_pane_id(),
                pane_count: self.split_tree.leaf_count(),
            });
        }
        changed
    }

    /// Drags an editor split divider with magnetic center snapping (`±12px`).
    /// Returns `(changed, snapped_center)`.
    pub fn drag_editor_divider_snapped(
        &mut self,
        path: &[u8],
        point: Vec2,
        editor_area: Rect,
        gap: f32,
    ) -> (bool, bool) {
        let (changed, snapped) =
            self.split_tree
                .drag_divider_snapped(path, point, editor_area, gap);
        if path.is_empty() {
            self.last_snapped_center = snapped;
        }
        if changed {
            self.pending_actions.push_back(DockAction::LayoutChanged);
        }
        (changed, snapped)
    }

    /// Resets an editor split divider back to `0.5`.
    pub fn reset_editor_divider(&mut self, path: &[u8]) -> bool {
        let changed = self.split_tree.reset_branch_divider(path);
        if path.is_empty() {
            self.last_snapped_center = true;
        }
        if changed {
            self.pending_actions.push_back(DockAction::LayoutChanged);
        }
        changed
    }

    #[must_use]
    pub const fn last_snapped_center(&self) -> bool {
        self.last_snapped_center
    }

    // ---------------------------------------------------------------------
    // Auxiliary floating editor windows (DawnScene.AuxiliaryWindow.cs)
    // ---------------------------------------------------------------------

    /// Tears a document off into a floating auxiliary editor window (or focuses existing).
    pub fn tear_off_document(
        &mut self,
        key: &str,
        frame_bounds: Rect,
    ) -> Option<AuxiliaryWindowState> {
        let doc = self
            .split_tree
            .find_group_containing(key)
            .and_then(|g| g.document(key))
            .cloned()?;
        if !doc.can_split() {
            self.pending_actions.push_back(DockAction::StatusMessage {
                text: "Only code/text tabs can be torn off to a floating window.".to_owned(),
                is_error: true,
            });
            return None;
        }
        let (state, created) = self.auxiliary.tear_off(&doc, frame_bounds)?;
        if created {
            self.pending_actions
                .push_back(DockAction::AuxiliaryOpened(state.clone()));
            self.pending_actions.push_back(DockAction::StatusMessage {
                text: format!("Opened {} in floating window.", doc.title),
                is_error: false,
            });
        }
        Some(state)
    }

    /// Toggles Always-on-Top pin state for an auxiliary floating editor window.
    pub fn toggle_auxiliary_always_on_top(&mut self, window_id: u32) -> Option<bool> {
        let doc = self
            .auxiliary
            .find(window_id)
            .map(|w| w.doc_key.clone())
            .and_then(|k| {
                self.split_tree
                    .find_group_containing(&k)
                    .and_then(|g| g.document(&k))
                    .cloned()
            });
        let updated = self
            .auxiliary
            .toggle_always_on_top(window_id, doc.as_ref())?;
        self.pending_actions
            .push_back(DockAction::AuxiliaryAlwaysOnTop {
                window_id,
                always_on_top: updated.always_on_top,
            });
        Some(updated.always_on_top)
    }

    /// Closes an auxiliary floating window and activates its document back in the main editor.
    pub fn reattach_auxiliary_window(&mut self, window_id: u32) -> bool {
        let Some(closed) = self.auxiliary.close(window_id) else {
            return false;
        };
        let path = self
            .split_tree
            .find_group_containing(&closed.doc_key)
            .and_then(|g| g.document(&closed.doc_key))
            .and_then(|d| d.path.clone());
        let _ = self.activate_document(&closed.doc_key);
        self.pending_actions
            .push_back(DockAction::AuxiliaryReattached {
                window_id,
                doc_key: closed.doc_key,
                path,
            });
        true
    }

    /// Closes an auxiliary floating window, remembering its bounds.
    pub fn close_auxiliary_window(&mut self, window_id: u32) -> bool {
        let Some(closed) = self.auxiliary.close(window_id) else {
            return false;
        };
        self.pending_actions.push_back(DockAction::AuxiliaryClosed {
            window_id,
            doc_key: closed.doc_key,
        });
        true
    }

    /// Syncs auxiliary window titles with live documents and closes windows whose document closed.
    pub fn sync_auxiliary_windows(&mut self) {
        let closed = self.auxiliary.sync_with_documents(|key| {
            self.split_tree
                .find_group_containing(key)
                .and_then(|g| g.document(key))
        });
        for win in closed {
            self.pending_actions.push_back(DockAction::AuxiliaryClosed {
                window_id: win.id,
                doc_key: win.doc_key,
            });
        }
    }

    #[must_use]
    pub fn auxiliary_windows(&self) -> &[AuxiliaryWindowState] {
        self.auxiliary.windows()
    }

    #[must_use]
    pub fn auxiliary_manager(&self) -> &AuxiliaryWindowManager {
        &self.auxiliary
    }

    pub fn auxiliary_manager_mut(&mut self) -> &mut AuxiliaryWindowManager {
        &mut self.auxiliary
    }

    // ---------------------------------------------------------------------
    // Tab Overview Exposé grid (DawnScene.TabOverview.cs)
    // ---------------------------------------------------------------------

    pub fn show_tab_overview(&mut self, available_width: f32) {
        let group = self.split_tree.active_group();
        self.overview
            .open(group.documents(), group.active_key(), available_width);
        self.pending_actions
            .push_back(DockAction::TabOverviewChanged { open: true });
    }

    pub fn close_tab_overview(&mut self) {
        if !self.overview.is_open() {
            return;
        }
        self.overview.close();
        self.pending_actions
            .push_back(DockAction::TabOverviewChanged { open: false });
    }

    pub fn toggle_tab_overview(&mut self, available_width: f32) -> bool {
        if self.overview.is_open() {
            self.close_tab_overview();
            false
        } else {
            self.show_tab_overview(available_width);
            true
        }
    }

    pub fn set_tab_overview_query(&mut self, query: impl Into<String>, available_width: f32) {
        let group = self.split_tree.active_group();
        self.overview.set_query(
            query,
            group.documents(),
            group.active_key(),
            available_width,
        );
    }

    pub fn refresh_tab_overview(&mut self, available_width: f32) {
        let group = self.split_tree.active_group();
        self.overview
            .refresh(group.documents(), group.active_key(), available_width);
    }

    #[must_use]
    pub const fn tab_overview(&self) -> &TabOverviewState {
        &self.overview
    }

    #[must_use]
    pub const fn is_tab_overview_open(&self) -> bool {
        self.overview.is_open()
    }

    // ---------------------------------------------------------------------
    // Command catalog & dispatch
    // ---------------------------------------------------------------------

    #[must_use]
    pub const fn dock_commands() -> &'static [DockCommandInfo] {
        &DOCK_COMMANDS
    }

    /// Whether `cmd` is currently enabled given active document and split state.
    #[must_use]
    pub fn is_command_enabled(&self, cmd: DockCommand) -> bool {
        let can_split = self.active_document().is_some_and(DocumentRef::can_split);
        let is_split = self.split_tree.is_split();
        match cmd {
            DockCommand::ToggleSplit => is_split || can_split,
            DockCommand::SplitRight | DockCommand::SplitDown | DockCommand::TearOffActiveTab => {
                can_split
            }
            DockCommand::FocusSplitLeft
            | DockCommand::FocusSplitRight
            | DockCommand::FocusSplitUp
            | DockCommand::FocusSplitDown
            | DockCommand::EqualizeSplits
            | DockCommand::ToggleMaximizeEditorGroup
            | DockCommand::CloseActiveSplitGroup => is_split,
            DockCommand::ToggleFloatingAlwaysOnTop => !self.auxiliary.is_empty(),
            DockCommand::KeepPreviewTabOpen => self.active_document().is_some_and(|d| d.preview),
            DockCommand::PinActiveTab
            | DockCommand::CloseOtherTabs
            | DockCommand::CloseSavedTabs
            | DockCommand::CloseAllTabs => self.active_document().is_some(),
            DockCommand::MoveSidebarLeftRight
            | DockCommand::ResetWorkspaceLayout
            | DockCommand::ToggleTabOverview
            | DockCommand::ToggleTabMovesFocus
            | DockCommand::FocusSidebar
            | DockCommand::FocusEditor
            | DockCommand::FocusBottomPanel
            | DockCommand::ToggleMaximizeBottomPanel => true,
            DockCommand::CycleFocusRegion => self.visible_focus_regions().len() > 1,
        }
    }

    /// Whether `cmd` should display a checked indicator in menus or the palette.
    #[must_use]
    pub fn is_command_checked(&self, cmd: DockCommand) -> bool {
        match cmd {
            DockCommand::ToggleMaximizeEditorGroup => self.split_tree.has_maximized_pane(),
            DockCommand::ToggleFloatingAlwaysOnTop => self
                .auxiliary
                .resolve_target(self.active_document().map(|d| d.key.as_str()))
                .and_then(|id| self.auxiliary.find(id))
                .is_some_and(|w| w.always_on_top),
            DockCommand::ToggleTabOverview => self.overview.is_open(),
            DockCommand::ToggleTabMovesFocus => self.tab_moves_focus,
            DockCommand::ToggleMaximizeBottomPanel => self.bottom_maximized,
            DockCommand::PinActiveTab => self.active_document().is_some_and(|d| d.pinned),
            _ => false,
        }
    }

    /// Executes a [`DockCommand`], returning `true` when it performed a valid action.
    pub fn execute_command(&mut self, cmd: DockCommand) -> bool {
        let pane_id = self.active_pane_id();
        match cmd {
            DockCommand::ToggleSplit => self.toggle_split(None),
            DockCommand::SplitRight => {
                if !self.is_command_enabled(cmd) {
                    return false;
                }
                let _ = self.split_active(EditorSplitAxis::Horizontal, None);
                true
            }
            DockCommand::SplitDown => {
                if !self.is_command_enabled(cmd) {
                    return false;
                }
                let _ = self.split_active(EditorSplitAxis::Vertical, None);
                true
            }
            DockCommand::FocusSplitLeft => self.focus_direction(SplitDirection::Left),
            DockCommand::FocusSplitRight => self.focus_direction(SplitDirection::Right),
            DockCommand::FocusSplitUp => self.focus_direction(SplitDirection::Up),
            DockCommand::FocusSplitDown => self.focus_direction(SplitDirection::Down),
            DockCommand::EqualizeSplits => {
                if !self.is_split() {
                    return false;
                }
                self.equalize_splits();
                true
            }
            DockCommand::ToggleMaximizeEditorGroup => {
                if !self.is_split() {
                    return false;
                }
                let _ = self.toggle_maximize_active();
                true
            }
            DockCommand::CloseActiveSplitGroup => self.close_pane(pane_id),
            DockCommand::MoveSidebarLeftRight => {
                let _ = self.toggle_sidebar_side();
                true
            }
            DockCommand::ResetWorkspaceLayout => {
                self.reset_layout();
                true
            }
            DockCommand::TearOffActiveTab => {
                let Some(key) = self.active_document().map(|d| d.key.clone()) else {
                    return false;
                };
                self.tear_off_document(&key, Rect::new(0.0, 0.0, self.ref_width, self.ref_height))
                    .is_some()
            }
            DockCommand::ToggleFloatingAlwaysOnTop => {
                let active_key = self.active_document().map(|d| d.key.as_str());
                let Some(win_id) = self.auxiliary.resolve_target(active_key) else {
                    return false;
                };
                self.toggle_auxiliary_always_on_top(win_id).is_some()
            }
            DockCommand::ToggleTabOverview => {
                let _ = self.toggle_tab_overview(self.ref_width);
                true
            }
            DockCommand::ToggleTabMovesFocus => {
                let _ = self.toggle_tab_moves_focus();
                true
            }
            DockCommand::CloseOtherTabs => {
                let Some(key) = self.active_document().map(|d| d.key.clone()) else {
                    return false;
                };
                !self.close_others(pane_id, &key, true).is_empty()
            }
            DockCommand::CloseSavedTabs => !self.close_saved(pane_id, true).is_empty(),
            DockCommand::CloseAllTabs => !self.close_all(pane_id, true).is_empty(),
            DockCommand::PinActiveTab => {
                let Some(doc) = self.active_document() else {
                    return false;
                };
                let (key, next_pin) = (doc.key.clone(), !doc.pinned);
                self.pin_document(&key, next_pin)
            }
            DockCommand::KeepPreviewTabOpen => {
                let Some(key) = self.active_document().map(|d| d.key.clone()) else {
                    return false;
                };
                self.promote_preview(&key)
            }
            DockCommand::FocusSidebar => self.focus_region_command(FocusRegion::Sidebar),
            DockCommand::FocusEditor => self.focus_region_command(FocusRegion::Editor),
            DockCommand::FocusBottomPanel => self.focus_region_command(FocusRegion::Bottom),
            DockCommand::CycleFocusRegion => self.cycle_focus_region(false).is_some(),
            DockCommand::ToggleMaximizeBottomPanel => {
                let _ = self.toggle_maximize_bottom_panel();
                true
            }
        }
    }

    /// Dispatches a command by its string ID (matching [`DOCK_COMMANDS`]).
    pub fn execute_command_id(&mut self, id: &str) -> bool {
        let Some(info) = DOCK_COMMANDS.iter().find(|info| info.id == id) else {
            return false;
        };
        self.execute_command(info.command)
    }

    // ---------------------------------------------------------------------
    // Action draining
    // ---------------------------------------------------------------------

    /// Drains all queued [`DockAction`]s emitted since the last call.
    pub fn drain_actions(&mut self) -> Vec<DockAction> {
        self.pending_actions.drain(..).collect()
    }

    /// Drains queued actions mapped onto shared [`AppAction`]s where a counterpart exists.
    pub fn drain_app_actions(&mut self) -> Vec<AppAction> {
        self.pending_actions
            .drain(..)
            .filter_map(|action| action.to_app_action())
            .collect()
    }
}

fn parse_point_pair(raw: &str) -> Option<Vec2> {
    let mut parts = raw.splitn(2, ':');
    let x = parts.next()?.parse::<f32>().ok()?;
    let y = parts.next()?.parse::<f32>().ok()?;
    if x.is_finite() && y.is_finite() {
        Some(Vec2::new(x, y))
    } else {
        None
    }
}
