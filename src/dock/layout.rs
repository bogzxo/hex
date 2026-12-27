//! The names of the panels, their usual sizes, and the way from what is shown to a saved layout and back.

use std::collections::BTreeMap;

use horizon_docking::{
    DockLayoutNode, DockLayoutState, DockSavedPlacement, DockSide, DockSplitNode,
    DockSplitOrientation, DockTabGroupNode,
};

use crate::bridge::SidebarView;

/// The panel at the side.
pub const SIDEBAR_ID: &str = "sidebar";
/// The properties at the other side.
pub const PROPERTIES_ID: &str = "properties";
/// The panel at the bottom with the problems, the output and the terminal.
pub const BOTTOM_ID: &str = "bottom";

pub(super) const DEFAULT_REF_WIDTH: f32 = 1280.0;
pub(super) const DEFAULT_REF_HEIGHT: f32 = 800.0;

/// The side panel is this wide until somebody drags its edge, but leaves the text most of a narrow window.
const USUAL_SIDEBAR_WIDTH: f32 = 340.0;
const MOST_OF_A_WINDOW: f32 = 0.26;
pub(super) const DEFAULT_PROPERTIES_RATIO: f32 = 0.22;
pub(super) const DEFAULT_BOTTOM_RATIO: f32 = 0.225;

/// The row of tabs that stays of the bottom panel while it is put away.
pub const COLLAPSED_BOTTOM_STRIP_HEIGHT: f32 = horizon_ui::look::height::STRIP;

/// The least width of a panel at the side. Let go of below it, the panel is put away.
pub(super) const MIN_SIDE_WIDTH: f32 = 180.0;
pub(super) const MAX_SIDE_WIDTH: f32 = 640.0;
pub(super) const MIN_PANEL_HEIGHT: f32 = 80.0;
pub(super) const MAX_PANEL_HEIGHT: f32 = 600.0;
/// The least width of the documents while a side is dragged.
pub(super) const MIN_CENTER_WIDTH: f32 = 240.0;
/// How narrow a side can be dragged, so that it can go below [`MIN_SIDE_WIDTH`].
pub(super) const SIDE_DRAG_LEAST: f32 = MIN_SIDE_WIDTH * 0.5;

/// The view the side panel shows.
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

    /// Reads what [`Self::key`] wrote.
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

/// The share of a window that [`USUAL_SIDEBAR_WIDTH`] is.
pub(super) fn usual_sidebar_ratio(ref_width: f32) -> f32 {
    (USUAL_SIDEBAR_WIDTH / ref_width.max(640.0)).clamp(0.12, MOST_OF_A_WINDOW)
}

/// Which panels are shown, where, and how large. A size of 0 is the usual one.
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
}

impl Default for DockSnapshot {
    fn default() -> Self {
        Self {
            sidebar_on_right: false,
            sidebar_visible: false,
            properties_visible: false,
            bottom_visible: false,
            left_width: 0.0,
            right_width: 0.0,
            bottom_height: 0.0,
            active_side: HexSide::Explorer,
        }
    }
}

/// The layout for the host, and for the session.
pub(super) fn build_layout_state(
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

/// What a layout says of the panels.
pub(super) fn read_layout_state(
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
    }
}

/// The width in pixels a remembered placement says `pane_id` has, before any clamping, `None` for a
/// pane the layout never placed or one at its default share (what [`read_layout_state`] reads as 0).
pub(super) fn placed_pane_width(state: &DockLayoutState, pane_id: &str, ref_width: f32) -> Option<f32> {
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
pub(super) fn placed_bottom_height(state: &DockLayoutState, ref_height: f32) -> Option<f32> {
    let place = state.remembered_placements.get(BOTTOM_ID)?;
    (place.ratio > 0.0 && place.ratio < 0.95 && (place.ratio - DEFAULT_BOTTOM_RATIO).abs() > 0.002)
        .then(|| place.ratio * ref_height.max(400.0))
}

/// Gives the bottom panel the place of the editor as well, and leaves the panes at the sides where they are. The host
/// must have no center slot meanwhile, or it makes a new one. For the live host only, never for what is saved.
pub(super) fn maximize_bottom_in_layout(state: &mut DockLayoutState) {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_side_bar_is_as_wide_as_drawn_and_leaves_a_narrow_window_its_text() {
        let wide = |window: f32| (usual_sidebar_ratio(window) * window).round();
        assert_eq!([3840.0, 1920.0, 1400.0].map(wide), [461.0, 340.0, 340.0]);
        assert_eq!([1280.0, 1000.0].map(wide), [333.0, 260.0]);
    }
}
