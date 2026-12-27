//! Shell dock layout serialization, side-panel identifiers, sidebar drag-to-swap,
//! and panel reveal rules.
//!
//! Direct Rust port of C# `DawnScene.DockLayout.cs` and `HexPanelReveal.cs`.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use horizon_core::Vec2;
use horizon_docking::{
    DockLayoutNode, DockLayoutState, DockSavedPlacement, DockSide, DockSplitNode,
    DockSplitOrientation, DockTabGroupNode,
};

use crate::bridge::{BottomTab, SidebarView};

/// Stable dock pane ID for the primary sidebar.
pub const SIDEBAR_ID: &str = "sidebar";
/// Stable dock pane ID for the properties / inspector sidebar.
pub const PROPERTIES_ID: &str = "properties";
/// Stable dock pane ID for the bottom panel (terminal / problems / output).
pub const BOTTOM_ID: &str = "bottom";

pub const DEFAULT_REF_WIDTH: f32 = 1280.0;
pub const DEFAULT_REF_HEIGHT: f32 = 800.0;

/// The side panel is this wide until somebody drags its edge, however wide the window is.
pub const USUAL_SIDEBAR_WIDTH: f32 = 284.0;
pub const DEFAULT_PROPERTIES_RATIO: f32 = 0.22;
pub const DEFAULT_BOTTOM_RATIO: f32 = 0.225;

/// Default height of the slim collapsed bottom tab strip (`Problems · Output · Terminal · ^`).
pub const COLLAPSED_BOTTOM_STRIP_HEIGHT: f32 = horizon_ui::look::height::STRIP;

/// Least a side column is kept at (C# `DawnScene.MIN_SIDE`); a drag that lets go below it puts the side away.
pub const MIN_SIDE_WIDTH: f32 = 180.0;
/// Widest a side column can be dragged to (C# `DawnScene.MAX_SIDE`).
pub const MAX_SIDE_WIDTH: f32 = 640.0;
/// Least the bottom panel can be dragged to (C# `DawnScene.MIN_PANEL`).
pub const MIN_PANEL_HEIGHT: f32 = 80.0;
/// Tallest the bottom panel can be dragged to (C# `DawnScene.MAX_PANEL`).
pub const MAX_PANEL_HEIGHT: f32 = 600.0;
/// A saved bottom-panel height under this is not worth keeping (C# `DawnScene.MIN_KEPT_PANEL`).
pub const MIN_KEPT_PANEL_HEIGHT: f32 = 140.0;
/// Least width the editor in the middle keeps while a side is dragged (C# `DawnScene.MIN_CENTER`).
pub const MIN_CENTER_WIDTH: f32 = 240.0;
/// How wide the strip is that the pointer takes hold of a column edge in (C# `DawnScene.GRIP_HOLD`).
pub const GRIP_HOLD: f32 = 10.0;
/// Least a side can be *dragged* to, half of [`MIN_SIDE_WIDTH`]: past it the side is put away on release.
pub const SIDE_DRAG_LEAST: f32 = MIN_SIDE_WIDTH * 0.5;
/// Share of the column the editor-over-panel split gives the editor while the bottom panel is maximized.
pub const MAXIMIZED_EDITOR_RATIO: f32 = 0.12;

/// Minimum horizontal drag distance before the sidebar header swaps sides.
pub const SIDEBAR_DRAG_THRESHOLD: f32 = 36.0;

/// Sidebar page identifier matching C# `HexSide`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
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
    /// Returns the persisted layout key for this sidebar view.
    #[must_use]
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

    /// Parses a persisted sidebar key (matching C# `TryParseSideKey`).
    #[must_use]
    pub fn parse_key(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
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

    /// Human-readable label for this sidebar view.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Explorer => "Explorer",
            Self::Search => "Search",
            Self::Outline => "Outline",
            Self::Design => "Design",
            Self::Debug => "Debug",
            Self::Tests => "Tests",
            Self::SourceControl => "Source Control",
            Self::Agents => "Agents",
        }
    }

    /// Maps into the shared [`SidebarView`] enum when there is a direct counterpart.
    #[must_use]
    pub const fn to_sidebar_view(self) -> Option<SidebarView> {
        match self {
            Self::Explorer => Some(SidebarView::Explorer),
            Self::Search => Some(SidebarView::Search),
            Self::SourceControl => Some(SidebarView::SourceControl),
            Self::Outline | Self::Design | Self::Debug | Self::Tests | Self::Agents => None,
        }
    }
}

impl From<SidebarView> for HexSide {
    fn from(value: SidebarView) -> Self {
        match value {
            SidebarView::Explorer => Self::Explorer,
            SidebarView::Search => Self::Search,
            SidebarView::SourceControl => Self::SourceControl,
            SidebarView::Tools => Self::Design,
            SidebarView::Settings => Self::Explorer,
        }
    }
}

/// A part of the workbench the keyboard can be put in (the focus keys and the focus cycle).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FocusRegion {
    /// The document in the middle.
    #[default]
    Editor,
    /// The primary side bar (`sidebar`).
    Sidebar,
    /// The properties / inspector side (`properties`).
    Properties,
    /// The bottom panel (terminal, problems, output).
    Bottom,
}

impl FocusRegion {
    /// Order the focus cycle walks the regions in.
    pub const CYCLE: [Self; 4] = [Self::Editor, Self::Sidebar, Self::Bottom, Self::Properties];

    /// The dock pane that holds this region, `None` for the editor.
    #[must_use]
    pub const fn pane_id(self) -> Option<&'static str> {
        match self {
            Self::Editor => None,
            Self::Sidebar => Some(SIDEBAR_ID),
            Self::Properties => Some(PROPERTIES_ID),
            Self::Bottom => Some(BOTTOM_ID),
        }
    }

    /// The region a dock pane id belongs to; an unknown or empty id is the editor.
    #[must_use]
    pub fn of_pane(pane_id: &str) -> Self {
        match pane_id {
            SIDEBAR_ID => Self::Sidebar,
            PROPERTIES_ID => Self::Properties,
            BOTTOM_ID => Self::Bottom,
            _ => Self::Editor,
        }
    }
}

/// Who asked for the bottom panel to reveal (port of C# `PanelAsker`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PanelAsker {
    /// A human action (shortcut, click, command palette).
    Person,
    /// An automated agent action (MCP tool or background command result).
    Agent,
}

/// Whether the bottom panel should open for `asker`, mirroring C# `HexPanelReveal.Reveals`.
#[must_use]
pub const fn panel_reveals(asker: PanelAsker, is_console: bool, agents_reveal_terminal: bool) -> bool {
    matches!(asker, PanelAsker::Person) || (is_console && agents_reveal_terminal)
}

/// The share of a window that [`USUAL_SIDEBAR_WIDTH`] is.
#[must_use]
pub fn usual_sidebar_ratio(ref_width: f32) -> f32 {
    (USUAL_SIDEBAR_WIDTH / ref_width.max(640.0)).clamp(0.12, 0.48)
}

/// The width a side is laid out at: what was saved (else `usual`) between the least and the most
/// (C# `DawnScene.PreferredSide`).
#[must_use]
pub fn preferred_side(saved: f32, usual: f32) -> f32 {
    let pick = if saved.is_finite() && saved > 0.0 { saved } else { usual };
    pick.clamp(MIN_SIDE_WIDTH, MAX_SIDE_WIDTH)
}

/// What letting go of a side drag does (C# `SideGrip.OnResizeEnded`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SideDragOutcome {
    /// The side stays, at this width; it is remembered only when `remember` (wide enough to keep).
    Keep { width: f32, remember: bool },
    /// Dragged past its least: the side is put away, as wide again as it was kept when it comes back.
    Collapse,
}

/// Decides what a side dragged to `width` becomes on release, the width clamped to the most it can be.
#[must_use]
pub fn side_drag_outcome(width: f32) -> SideDragOutcome {
    if !width.is_finite() || width < MIN_SIDE_WIDTH {
        return SideDragOutcome::Collapse;
    }
    SideDragOutcome::Keep {
        width: width.min(MAX_SIDE_WIDTH),
        remember: true,
    }
}

/// The bottom-panel height to lay out at, `None` when the saved one is too small to keep
/// (C# `LoadDawnDockLayout`: `BottomHeight >= MIN_KEPT_PANEL`).
#[must_use]
pub fn kept_panel_height(saved: f32) -> Option<f32> {
    (saved.is_finite() && saved >= MIN_KEPT_PANEL_HEIGHT)
        .then(|| saved.clamp(MIN_PANEL_HEIGHT, MAX_PANEL_HEIGHT))
}

/// Whether the bottom panel should start open from persisted state (`kept ?? false`).
#[must_use]
pub const fn panel_open_at_start(kept: Option<bool>) -> bool {
    match kept {
        Some(open) => open,
        None => false,
    }
}

/// Snapshot of primary shell panel placements and visibility serialized to [`DockLayoutState`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DockSnapshot {
    pub sidebar_on_right: bool,
    pub sidebar_visible: bool,
    pub properties_visible: bool,
    pub bottom_visible: bool,
    pub left_width: f32,
    pub right_width: f32,
    pub bottom_height: f32,
    pub active_side: HexSide,
    pub active_bottom_tab: BottomTab,
}

impl Default for DockSnapshot {
    fn default() -> Self {
        Self {
            sidebar_on_right: false,
            sidebar_visible: false,
            properties_visible: false,
            bottom_visible: panel_open_at_start(None),
            left_width: 0.0,
            right_width: 0.0,
            bottom_height: 0.0,
            active_side: HexSide::Explorer,
            active_bottom_tab: BottomTab::Terminal,
        }
    }
}

/// Builds a serializable [`DockLayoutState`] from a [`DockSnapshot`].
///
/// Mirrors C# `DawnScene.BuildDawnDockLayoutState`.
#[must_use]
pub fn build_layout_state(
    snapshot: &DockSnapshot,
    ref_width: f32,
    ref_height: f32,
) -> DockLayoutState {
    let safe_ref_w = ref_width.max(640.0);
    let safe_ref_h = ref_height.max(400.0);
    let active_key = snapshot.active_side.key().to_owned();

    let sidebar_ratio = if snapshot.left_width > 0.0 {
        (snapshot.left_width / safe_ref_w).clamp(0.12, 0.48)
    } else {
        usual_sidebar_ratio(ref_width)
    };
    let props_ratio = if snapshot.right_width > 0.0 {
        (snapshot.right_width / safe_ref_w).clamp(0.12, 0.48)
    } else {
        DEFAULT_PROPERTIES_RATIO
    };
    let bottom_ratio = if snapshot.bottom_height > 0.0 {
        (snapshot.bottom_height / safe_ref_h).clamp(0.10, 0.55)
    } else {
        DEFAULT_BOTTOM_RATIO
    };

    let center_slot = DockLayoutNode::Tabs(DockTabGroupNode {
        pane_ids: Vec::new(),
        active_pane_id: None,
        is_center_slot: true,
    });

    let mut main_node = center_slot;
    if snapshot.bottom_visible {
        main_node = DockLayoutNode::Split(DockSplitNode {
            orientation: DockSplitOrientation::Vertical,
            ratio: (1.0 - bottom_ratio).clamp(0.45, 0.90),
            first: Box::new(main_node),
            second: Box::new(DockLayoutNode::Tabs(DockTabGroupNode {
                pane_ids: vec![BOTTOM_ID.to_owned()],
                active_pane_id: Some(BOTTOM_ID.to_owned()),
                is_center_slot: false,
            })),
        });
    }

    let sidebar_group = snapshot.sidebar_visible.then(|| {
        DockLayoutNode::Tabs(DockTabGroupNode {
            pane_ids: vec![SIDEBAR_ID.to_owned()],
            active_pane_id: Some(active_key.clone()),
            is_center_slot: false,
        })
    });
    let props_group = snapshot.properties_visible.then(|| {
        DockLayoutNode::Tabs(DockTabGroupNode {
            pane_ids: vec![PROPERTIES_ID.to_owned()],
            active_pane_id: Some(PROPERTIES_ID.to_owned()),
            is_center_slot: false,
        })
    });

    let mut root = main_node;
    if !snapshot.sidebar_on_right {
        if let Some(props) = props_group {
            root = DockLayoutNode::Split(DockSplitNode {
                orientation: DockSplitOrientation::Horizontal,
                ratio: (1.0 - props_ratio).clamp(0.52, 0.88),
                first: Box::new(root),
                second: Box::new(props),
            });
        }
        if let Some(sidebar) = sidebar_group {
            root = DockLayoutNode::Split(DockSplitNode {
                orientation: DockSplitOrientation::Horizontal,
                ratio: sidebar_ratio,
                first: Box::new(sidebar),
                second: Box::new(root),
            });
        }
    } else {
        if let Some(props) = props_group {
            root = DockLayoutNode::Split(DockSplitNode {
                orientation: DockSplitOrientation::Horizontal,
                ratio: props_ratio,
                first: Box::new(props),
                second: Box::new(root),
            });
        }
        if let Some(sidebar) = sidebar_group {
            root = DockLayoutNode::Split(DockSplitNode {
                orientation: DockSplitOrientation::Horizontal,
                ratio: (1.0 - sidebar_ratio).clamp(0.52, 0.88),
                first: Box::new(root),
                second: Box::new(sidebar),
            });
        }
    }

    let mut visibility = BTreeMap::new();
    visibility.insert(SIDEBAR_ID.to_owned(), snapshot.sidebar_visible);
    visibility.insert(PROPERTIES_ID.to_owned(), snapshot.properties_visible);
    visibility.insert(BOTTOM_ID.to_owned(), snapshot.bottom_visible);

    let mut remembered_placements = BTreeMap::new();
    remembered_placements.insert(
        SIDEBAR_ID.to_owned(),
        DockSavedPlacement {
            side: if snapshot.sidebar_on_right {
                DockSide::Right
            } else {
                DockSide::Left
            },
            anchor_pane_id: Some(active_key.clone()),
            anchor_target_is_center: true,
            ratio: sidebar_ratio,
            tab_group_pane_ids: Some(vec![active_key]),
            ..Default::default()
        },
    );
    remembered_placements.insert(
        PROPERTIES_ID.to_owned(),
        DockSavedPlacement {
            side: if snapshot.sidebar_on_right {
                DockSide::Left
            } else {
                DockSide::Right
            },
            anchor_target_is_center: true,
            ratio: props_ratio,
            ..Default::default()
        },
    );
    remembered_placements.insert(
        BOTTOM_ID.to_owned(),
        DockSavedPlacement {
            side: DockSide::Bottom,
            anchor_target_is_center: true,
            ratio: bottom_ratio,
            ..Default::default()
        },
    );

    DockLayoutState {
        version: DockLayoutState::CURRENT_VERSION,
        root: Some(root),
        floating: Vec::new(),
        visibility,
        external_zones: BTreeMap::new(),
        remembered_placements,
    }
}

/// Extracts a [`DockSnapshot`] from a deserialized [`DockLayoutState`].
///
/// Mirrors C# `DawnScene.ReadDawnDockLayoutState`.
#[must_use]
pub fn read_layout_state(
    state: &DockLayoutState,
    ref_width: f32,
    ref_height: f32,
) -> DockSnapshot {
    let safe_ref_w = ref_width.max(640.0);
    let safe_ref_h = ref_height.max(400.0);

    let sidebar_visible = state.visibility.get(SIDEBAR_ID).copied().unwrap_or(false);
    let properties_visible = state.visibility.get(PROPERTIES_ID).copied().unwrap_or(false);
    // Fresh/empty layouts start with the bottom panel collapsed to its slim 28px tab strip.
    let bottom_visible = state.visibility.get(BOTTOM_ID).copied().unwrap_or(false);

    let sidebar_place = state.remembered_placements.get(SIDEBAR_ID);
    let mut sidebar_on_right = sidebar_place.is_some_and(|p| p.side == DockSide::Right);
    if !sidebar_on_right
        && let Some(root) = state.root.as_ref()
        && let Some(inferred) = infer_side_of_pane(root, SIDEBAR_ID)
    {
        sidebar_on_right = inferred == DockSide::Right;
    }

    let active_side = state
        .root
        .as_ref()
        .and_then(|root| find_group_with_pane(root, SIDEBAR_ID))
        .and_then(|group| group.active_pane_id.as_deref())
        .and_then(HexSide::parse_key)
        .or_else(|| {
            sidebar_place
                .and_then(|p| {
                    p.anchor_pane_id
                        .as_deref()
                        .or_else(|| p.tab_group_pane_ids.as_ref().and_then(|v| v.first().map(String::as_str)))
                })
                .and_then(HexSide::parse_key)
        })
        .unwrap_or(HexSide::Explorer);

    let left_width = sidebar_place
        .filter(|p| p.ratio > 0.0 && p.ratio < 0.95 && (p.ratio - usual_sidebar_ratio(ref_width)).abs() > 0.002)
        .map_or(0.0, |p| (p.ratio * safe_ref_w).clamp(MIN_SIDE_WIDTH, MAX_SIDE_WIDTH));
    let right_width = state
        .remembered_placements
        .get(PROPERTIES_ID)
        .filter(|p| p.ratio > 0.0 && p.ratio < 0.95 && (p.ratio - DEFAULT_PROPERTIES_RATIO).abs() > 0.002)
        .map_or(0.0, |p| (p.ratio * safe_ref_w).clamp(MIN_SIDE_WIDTH, MAX_SIDE_WIDTH));
    let bottom_height = state
        .remembered_placements
        .get(BOTTOM_ID)
        .filter(|p| p.ratio > 0.0 && p.ratio < 0.95 && (p.ratio - DEFAULT_BOTTOM_RATIO).abs() > 0.002)
        .map_or(0.0, |p| (p.ratio * safe_ref_h).clamp(MIN_PANEL_HEIGHT, MAX_PANEL_HEIGHT));

    DockSnapshot {
        sidebar_on_right,
        sidebar_visible,
        properties_visible,
        bottom_visible,
        left_width,
        right_width,
        bottom_height,
        active_side,
        active_bottom_tab: BottomTab::Terminal,
    }
}

/// The width in pixels a remembered placement says `pane_id` has, before any clamping, `None` for a
/// pane the layout never placed or one at its default share (what [`read_layout_state`] reads as 0).
#[must_use]
pub fn placed_pane_width(state: &DockLayoutState, pane_id: &str, ref_width: f32) -> Option<f32> {
    let default = match pane_id {
        SIDEBAR_ID => usual_sidebar_ratio(ref_width),
        PROPERTIES_ID => DEFAULT_PROPERTIES_RATIO,
        _ => return None,
    };
    let place = state.remembered_placements.get(pane_id)?;
    (place.ratio > 0.0 && place.ratio < 0.95 && (place.ratio - default).abs() > 0.002)
        .then(|| place.ratio * ref_width.max(640.0))
}

/// The height in pixels a remembered placement says the bottom panel has, before any clamping, `None`
/// at its default share.
#[must_use]
pub fn placed_bottom_height(state: &DockLayoutState, ref_height: f32) -> Option<f32> {
    let place = state.remembered_placements.get(BOTTOM_ID)?;
    (place.ratio > 0.0 && place.ratio < 0.95 && (place.ratio - DEFAULT_BOTTOM_RATIO).abs() > 0.002)
        .then(|| place.ratio * ref_height.max(400.0))
}

/// Gives the bottom panel the place of the editor as well, and leaves the panes at the sides where they are. The host
/// must have no center slot meanwhile, or it makes a new one. For the live host only, never for what is saved.
pub fn maximize_bottom_in_layout(state: &mut DockLayoutState) {
    if let Some(root) = &mut state.root {
        leave_out_the_center(root);
    }
}

fn leave_out_the_center(node: &mut DockLayoutNode) -> bool {
    let DockLayoutNode::Split(split) = node else {
        return false;
    };
    let is_center = |node: &DockLayoutNode| matches!(node, DockLayoutNode::Tabs(group) if group.is_center_slot);
    if is_center(&split.first) {
        let rest = (*split.second).clone();
        *node = rest;
        return true;
    }
    leave_out_the_center(&mut split.first) || leave_out_the_center(&mut split.second)
}

/// Serializes a layout snapshot to pretty JSON.
pub fn save_snapshot_json(
    snapshot: &DockSnapshot,
    ref_width: f32,
    ref_height: f32,
) -> Result<String, String> {
    build_layout_state(snapshot, ref_width, ref_height)
        .to_json_pretty()
        .map_err(|e| e.to_string())
}

/// Parses a layout snapshot from JSON.
pub fn load_snapshot_json(
    json: &str,
    ref_width: f32,
    ref_height: f32,
) -> Result<DockSnapshot, String> {
    let state = DockLayoutState::from_json(json).map_err(|e| e.to_string())?;
    Ok(read_layout_state(&state, ref_width, ref_height))
}

/// Writes a [`DockLayoutState`] to an explicit path, creating parent directories if needed.
pub fn save_layout_state_to_path(path: &Path, state: &DockLayoutState) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let json = state.to_json_pretty().map_err(|e| e.to_string())?;
    fs::write(path, json).map_err(|e| e.to_string())
}

/// Loads a [`DockLayoutState`] from an explicit path.
pub fn load_layout_state_from_path(path: &Path) -> Result<DockLayoutState, String> {
    let json = fs::read_to_string(path).map_err(|e| e.to_string())?;
    DockLayoutState::from_json(&json).map_err(|e| e.to_string())
}

/// Drag-to-swap state matching C# `DawnScene.SidebarDragHandle`.
#[derive(Clone, Copy, Debug, Default)]
pub struct SidebarDragState {
    dragging: bool,
    down_at: Vec2,
}

impl SidebarDragState {
    pub fn pointer_down(&mut self, point: Vec2) {
        self.dragging = true;
        self.down_at = point;
    }

    pub fn cancel(&mut self) {
        self.dragging = false;
    }

    /// Completes a sidebar header drag and returns `Some(new_sidebar_on_right)` when the
    /// pointer moved past [`SIDEBAR_DRAG_THRESHOLD`] across the window midline.
    pub fn pointer_up(
        &mut self,
        point: Vec2,
        window_width: f32,
        window_center_x: f32,
        current_on_right: bool,
    ) -> Option<bool> {
        if !self.dragging {
            return None;
        }
        self.dragging = false;
        if (point.x - self.down_at.x).abs() < SIDEBAR_DRAG_THRESHOLD || window_width <= 0.0 {
            return None;
        }
        if !current_on_right && point.x > window_center_x + SIDEBAR_DRAG_THRESHOLD {
            Some(true)
        } else if current_on_right && point.x < window_center_x - SIDEBAR_DRAG_THRESHOLD {
            Some(false)
        } else {
            None
        }
    }
}

fn find_group_with_pane<'a>(node: &'a DockLayoutNode, pane_id: &str) -> Option<&'a DockTabGroupNode> {
    match node {
        DockLayoutNode::Tabs(group) => group.pane_ids.iter().any(|id| id == pane_id).then_some(group),
        DockLayoutNode::Split(split) => find_group_with_pane(&split.first, pane_id)
            .or_else(|| find_group_with_pane(&split.second, pane_id)),
    }
}

fn infer_side_of_pane(node: &DockLayoutNode, pane_id: &str) -> Option<DockSide> {
    let DockLayoutNode::Split(split) = node else {
        return None;
    };
    let in_first = contains_pane(&split.first, pane_id);
    let in_second = contains_pane(&split.second, pane_id);
    let first_has_center = contains_center_slot(&split.first);
    let second_has_center = contains_center_slot(&split.second);

    if split.orientation == DockSplitOrientation::Horizontal {
        if in_first && second_has_center {
            return Some(DockSide::Left);
        }
        if in_second && first_has_center {
            return Some(DockSide::Right);
        }
    }
    if in_first && let Some(side) = infer_side_of_pane(&split.first, pane_id) {
        return Some(side);
    }
    if in_second {
        return infer_side_of_pane(&split.second, pane_id);
    }
    None
}

fn contains_pane(node: &DockLayoutNode, pane_id: &str) -> bool {
    match node {
        DockLayoutNode::Tabs(g) => g.pane_ids.iter().any(|id| id == pane_id),
        DockLayoutNode::Split(s) => contains_pane(&s.first, pane_id) || contains_pane(&s.second, pane_id),
    }
}

fn contains_center_slot(node: &DockLayoutNode) -> bool {
    match node {
        DockLayoutNode::Tabs(g) => g.is_center_slot,
        DockLayoutNode::Split(s) => {
            contains_center_slot(&s.first) || contains_center_slot(&s.second)
        }
    }
}
