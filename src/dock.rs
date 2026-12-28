//! The panels around the documents: which of them are shown, how much room they have, and the host that draws them.
//!
//! The documents and their groups belong to [`crate::editor::Editor`]. This keeps the side bar, the properties and the
//! panel at the bottom, saves their places, and shows them in the [`DockHost`] of Horizon UI.

mod layout;

use std::cell::Cell;
use std::collections::VecDeque;

use horizon_core::Vec2;
use horizon_docking::{DockLayoutState, DockPane, DockSide};
use horizon_ui::dock_widget::{DockChromeStyle, DockHost, DockPaneView};
use horizon_ui::{Action, Ui, WidgetId};
use serde::{Deserialize, Serialize};

use crate::bridge::{AppAction, BottomTab, SidebarView};

// The name the rest of Hex has for it. It becomes `Workbench` everywhere once the branches that are open now are in.
pub use horizon_ui::workbench::{ActionOrigin, RoutedAction, SecondRow, TabDone, Workbench as DockWorkbenchHost};
pub(crate) use layout::DEFAULT_BOTTOM_RATIO;
pub use layout::{BOTTOM_ID, COLLAPSED_BOTTOM_STRIP_HEIGHT, DockSnapshot, HexSide, PROPERTIES_ID, SIDEBAR_ID};

use layout::{
    DEFAULT_PROPERTIES_RATIO, DEFAULT_REF_HEIGHT, DEFAULT_REF_WIDTH, MAX_PANEL_HEIGHT,
    MAX_SIDE_WIDTH, MIN_CENTER_WIDTH, MIN_PANEL_HEIGHT, MIN_SIDE_WIDTH, SIDE_DRAG_LEAST, build_layout_state,
    maximize_bottom_in_layout, placed_bottom_height, placed_pane_width, read_layout_state, usual_sidebar_ratio,
};

/// The panels of the workbench, in the order the host has them.
const PANELS: [&str; 3] = [SIDEBAR_ID, PROPERTIES_ID, BOTTOM_ID];

/// The places of the panels in a session.
#[derive(Serialize, Deserialize)]
struct Saved {
    #[serde(flatten)]
    places: DockLayoutState,
    /// The width and the height that the sizes in it are shares of. The window that reads them hasn't got its own size yet.
    room: Option<[f32; 2]>,
}

/// Which panels are shown and how much room they have. Makes no widget before [`Self::attach_workbench_host`].
#[derive(Clone, Debug)]
pub struct Dock {
    snapshot: DockSnapshot,
    layout_revision: u64,
    /// The layout that the workbench was last given whole, and whether the panel at the bottom had the column then.
    given: Cell<Option<(u64, bool)>>,
    /// What the host last showed for each of [`PANELS`], so only a change the host itself made is adopted (a host that
    /// has not caught up with the app is never read back).
    host_seen: Option<[bool; 3]>,
    focused_tool_panel: Option<String>,
    ref_width: f32,
    ref_height: f32,
    /// The bottom panel holds the whole column for now (never saved).
    bottom_maximized: bool,
    pending_actions: VecDeque<AppAction>,
}

impl Default for Dock {
    fn default() -> Self {
        Self::new()
    }
}

impl Dock {
    #[must_use]
    pub fn new() -> Self {
        Self {
            snapshot: DockSnapshot::default(),
            layout_revision: 0,
            given: Cell::new(None),
            host_seen: None,
            focused_tool_panel: None,
            ref_width: DEFAULT_REF_WIDTH,
            ref_height: DEFAULT_REF_HEIGHT,
            bottom_maximized: false,
            pending_actions: VecDeque::new(),
        }
    }

    // ---------------------------------------------------------------------
    // What is shown
    // ---------------------------------------------------------------------

    fn shown(&mut self, id: &str) -> Option<&mut bool> {
        match id {
            SIDEBAR_ID => Some(&mut self.snapshot.sidebar_visible),
            PROPERTIES_ID => Some(&mut self.snapshot.properties_visible),
            BOTTOM_ID => Some(&mut self.snapshot.bottom_visible),
            _ => None,
        }
    }

    /// Shows a panel or puts it away. `false` for a panel there isn't.
    pub fn set_tool_panel_visible(&mut self, id: &str, visible: bool) -> bool {
        let Some(shown) = self.shown(id) else {
            return false;
        };
        *shown = visible;
        if !visible {
            if id == BOTTOM_ID {
                self.bottom_maximized = false;
            }
            if self.focused_tool_panel.as_deref() == Some(id) {
                self.focused_tool_panel = None;
            }
        }
        true
    }

    #[must_use]
    pub fn is_tool_panel_visible(&self, id: &str) -> bool {
        match id {
            SIDEBAR_ID => self.snapshot.sidebar_visible,
            PROPERTIES_ID => self.snapshot.properties_visible,
            BOTTOM_ID => self.snapshot.bottom_visible,
            _ => false,
        }
    }

    /// Shows a panel and gives it the keyboard.
    pub fn focus_tool_panel(&mut self, id: &str) -> bool {
        let is_there = self.set_tool_panel_visible(id, true);
        if is_there {
            self.focused_tool_panel = Some(id.to_owned());
        }
        is_there
    }

    pub fn show_sidebar(&mut self) {
        self.set_tool_panel_visible(SIDEBAR_ID, true);
    }

    pub fn hide_sidebar(&mut self) {
        self.set_tool_panel_visible(SIDEBAR_ID, false);
    }

    /// Shows a view in the side bar. With `toggle_if_same` the side bar goes away when it shows that view already.
    pub fn show_sidebar_view(&mut self, view: SidebarView, toggle_if_same: bool) {
        let side = HexSide::from(view);
        if toggle_if_same && self.snapshot.sidebar_visible && self.snapshot.active_side == side {
            self.hide_sidebar();
            return;
        }
        self.snapshot.active_side = side;
        self.show_sidebar();
        self.pending_actions.extend(side.to_sidebar_view().map(AppAction::RevealSidebarView));
    }

    #[must_use]
    pub const fn active_side(&self) -> HexSide {
        self.snapshot.active_side
    }

    #[must_use]
    pub const fn sidebar_visible(&self) -> bool {
        self.snapshot.sidebar_visible
    }

    #[must_use]
    pub const fn sidebar_on_right(&self) -> bool {
        self.snapshot.sidebar_on_right
    }

    pub fn show_properties(&mut self, visible: bool) {
        self.set_tool_panel_visible(PROPERTIES_ID, visible);
    }

    #[must_use]
    pub const fn properties_visible(&self) -> bool {
        self.snapshot.properties_visible
    }

    pub fn hide_bottom_panel(&mut self) {
        self.set_tool_panel_visible(BOTTOM_ID, false);
    }

    pub fn toggle_bottom_panel(&mut self) -> bool {
        let next = !self.snapshot.bottom_visible;
        self.set_tool_panel_visible(BOTTOM_ID, next);
        next
    }

    pub fn show_bottom_tab(&mut self, tab: BottomTab) {
        self.pending_actions.push_back(AppAction::RevealBottomTab(tab));
        self.focus_tool_panel(BOTTOM_ID);
    }

    #[must_use]
    pub const fn bottom_visible(&self) -> bool {
        self.snapshot.bottom_visible
    }

    #[must_use]
    pub const fn bottom_maximized(&self) -> bool {
        self.bottom_maximized
    }

    /// The bottom panel over the whole column, or given its height back. Opens the panel first when it is away. Not
    /// saved: a restart brings the layout back as it was before.
    pub fn toggle_maximize_bottom_panel(&mut self) -> bool {
        let next = !self.bottom_maximized;
        if next {
            self.set_tool_panel_visible(BOTTOM_ID, true);
        }
        self.bottom_maximized = next;
        next
    }

    pub fn set_bottom_maximized(&mut self, maximized: bool) {
        self.bottom_maximized = maximized;
    }

    /// The room that the panels and the editor share. They keep their size while it gets another one, for which the host
    /// has to be shown the layout again when this answers `true`.
    #[must_use]
    pub fn set_reference_size(&mut self, width: f32, height: f32) -> bool {
        let before = (self.ref_width, self.ref_height);
        if width.is_finite() && width >= 640.0 {
            self.ref_width = width;
        }
        if height.is_finite() && height >= 400.0 {
            self.ref_height = height;
        }
        let is_new = before != (self.ref_width, self.ref_height);
        if is_new {
            self.layout_revision = self.layout_revision.wrapping_add(1);
        }
        is_new
    }

    // ---------------------------------------------------------------------
    // What is saved
    // ---------------------------------------------------------------------

    /// The places of the panels, as they are written into a session.
    pub fn save_layout_json(&self) -> Result<String, String> {
        let places = build_layout_state(&self.snapshot, self.ref_width, self.ref_height);
        serde_json::to_string_pretty(&Saved { places, room: Some([self.ref_width, self.ref_height]) }).map_err(|e| e.to_string())
    }

    /// Takes the places that [`Self::save_layout_json`] wrote.
    pub fn load_layout_json(&mut self, json: &str) -> Result<(), String> {
        let saved: Saved = serde_json::from_str(json).map_err(|e| e.to_string())?;
        let [width, height] = saved.room.unwrap_or([self.ref_width, self.ref_height]);
        self.layout_revision = self.layout_revision.wrapping_add(1);
        self.snapshot = read_layout_state(&saved.places, width, height);
        self.bottom_maximized = false;
        Ok(())
    }

    /// The layout the live host shows: what is saved, with the bottom panel holding the column while it is maximized.
    fn live_layout_state(&self) -> DockLayoutState {
        let mut state = build_layout_state(&self.snapshot, self.ref_width, self.ref_height);
        if self.bottom_maximized && self.snapshot.bottom_visible {
            maximize_bottom_in_layout(&mut state);
        }
        // A hidden side pane reopens beside the center column, including its bottom
        // panel. The primary sidebar also wraps the properties pane when it is open.
        for (id, siblings) in [(SIDEBAR_ID, &[BOTTOM_ID, PROPERTIES_ID][..]), (PROPERTIES_ID, &[BOTTOM_ID][..])] {
            if let Some(placement) = state.remembered_placements.get_mut(id) {
                placement.anchor_subtree_pane_ids = Some(siblings.iter().map(|id| (*id).to_owned()).collect());
            }
        }
        state
    }

    // ---------------------------------------------------------------------
    // The host
    // ---------------------------------------------------------------------

    /// The panels for the host, each with its name, side, usual share and least size.
    fn panes(&self) -> [(DockPane, DockPaneView); 3] {
        let (side, other) = if self.snapshot.sidebar_on_right {
            (DockSide::Right, DockSide::Left)
        } else {
            (DockSide::Left, DockSide::Right)
        };
        // Draggable down to half the least, past which the side is put away on release
        let least = Vec2::new(SIDE_DRAG_LEAST, 160.0);
        let bottom = Vec2::new(MIN_CENTER_WIDTH, MIN_PANEL_HEIGHT);
        [
            (SIDEBAR_ID, self.snapshot.active_side.label(), side, usual_sidebar_ratio(self.ref_width), least),
            (PROPERTIES_ID, "Properties", other, DEFAULT_PROPERTIES_RATIO, least),
            (BOTTOM_ID, "Panel", DockSide::Bottom, DEFAULT_BOTTOM_RATIO, bottom),
        ]
        .map(|(id, title, side, ratio, least)| {
            let pane = DockPane {
                id: id.to_owned(),
                min_size: least,
                default_side: side,
                default_ratio: ratio,
                default_float_size: Vec2::new(360.0, 280.0),
                closable: true,
                can_float: false,
                can_dock: true,
                default_visible: self.is_tool_panel_visible(id),
            };
            let view = DockPaneView {
                id: id.to_owned(),
                title: title.to_owned(),
                icon: None,
                closable: true,
                can_float: false,
                painter: None,
                event_handler: None,
            };
            (pane, view)
        })
    }

    fn build_host(&self) -> DockHost {
        let mut host = DockHost::new();
        host.set_chrome_style(DockChromeStyle::Flat);
        // No caption with a title and buttons above a panel: each has its own head.
        host.set_chrome(false, 0.0, 4.0);
        host.observe_changes();
        // Panes without the keyboard step back, so the one being worked in leads.
        host.set_quiet_neighbours(true);
        host.workspace_mut().set_has_center_slot(!self.bottom_maximized);
        for (pane, view) in self.panes() {
            let _ = host.register_pane(pane, view);
        }
        self.sync_host(&host);
        host
    }

    /// Shows `host` the layout, and which panel is in front.
    fn sync_host(&self, host: &DockHost) {
        if let Ok(json) = self.live_layout_state().to_json_pretty() {
            let _ = host.load_layout_json(&json);
        }
        self.sync_focus(host);
    }

    fn sync_focus(&self, host: &DockHost) {
        if let Some(focused) = self.focused_tool_panel.as_deref()
            && self.is_tool_panel_visible(focused)
            && host.focused_pane_id().as_deref() != Some(focused)
        {
            let _ = host.focus_pane(focused);
        }
    }

    /// Makes the [`DockWorkbenchHost`] with the panels, the tabs and the room for the documents.
    pub fn attach_workbench_host(&self, ui: &mut Ui) -> WidgetId {
        self.given.set(Some((self.layout_revision, self.bottom_maximized)));
        ui.add(DockWorkbenchHost::new(self.build_host()))
    }

    pub fn sync_workbench_host(&self, wb: &mut DockWorkbenchHost) {
        self.sync_workbench_host_with_animation(wb, true);
    }

    pub(crate) fn sync_workbench_host_with_animation(&self, wb: &mut DockWorkbenchHost, animated: bool) {
        let revision = (self.layout_revision, self.bottom_maximized);
        if !animated || self.given.get() != Some(revision) {
            wb.dock_host.workspace_mut().set_has_center_slot(!self.bottom_maximized);
            self.sync_host(&wb.dock_host);
            self.given.set(Some(revision));
        } else if !self.bottom_maximized {
            for id in PANELS {
                wb.dock_host.set_pane_open(id, self.is_tool_panel_visible(id), true);
            }
            self.sync_focus(&wb.dock_host);
        }
    }

    /// Takes over what the host changed by itself: a panel it closed or opened, and the one in front.
    pub fn poll_host_events(&mut self, host: &DockHost) {
        let (now, active) = {
            let workspace = host.workspace();
            let active = workspace.active_pane_id().filter(|id| self.focused_tool_panel.as_deref() != Some(*id));
            (PANELS.map(|id| workspace.is_pane_visible(id)), active.map(str::to_owned))
        };
        if let Some(seen) = self.host_seen.replace(now) {
            for ((id, now), seen) in PANELS.into_iter().zip(now).zip(seen) {
                if now != seen && let Some(shown) = self.shown(id) {
                    *shown = now;
                }
            }
        }
        if active.is_some() {
            self.focused_tool_panel = active;
        }
    }

    /// Takes an action of the [`DockHost`]. `true` when it was one.
    pub fn handle_host_action(&mut self, action: &Action, host: &DockHost) -> bool {
        let Action::Custom(raw) = action else {
            return false;
        };
        let Some(raw) = raw.strip_prefix("dock.") else {
            return false;
        };
        match raw.split_once(':') {
            None if raw == "layout" => {
                if !host.any_pane_animating() {
                    let before = self.snapshot;
                    self.read_sizes(host);
                    self.settle_dragged_panels(host, &before);
                }
            }
            Some(("active" | "activate", id)) => {
                self.focused_tool_panel = Some(id.to_owned()).filter(|id| !id.is_empty());
            }
            Some(("close", id)) => {
                self.set_tool_panel_visible(id, false);
            }
            Some(("visibility", rest)) => {
                if let Some((flag, id)) = rest.split_once(':') {
                    let visible = flag == "1";
                    // The workspace inserts a pane at the start of its opening spring.
                    // A rapid reversal can leave that insertion queued while it is closing.
                    let is_late = visible && !self.is_tool_panel_visible(id) && host.any_pane_animating();
                    if !is_late {
                        self.set_tool_panel_visible(id, visible);
                    }
                }
            }
            _ => {}
        }
        true
    }

    /// Takes over the sizes and sides the host has. What is shown is for the app to say ([`Self::set_tool_panel_visible`])
    /// and is never read back from a host that may still be a layout behind.
    fn read_sizes(&mut self, host: &DockHost) {
        let state = host.workspace().capture_layout();
        let mut next = read_layout_state(&state, self.ref_width, self.ref_height);
        next.sidebar_visible = self.snapshot.sidebar_visible;
        next.properties_visible = self.snapshot.properties_visible;
        next.bottom_visible = self.snapshot.bottom_visible;
        if self.bottom_maximized {
            // What the host shows is the maximized split, not the height the panel comes back to
            next.bottom_height = self.snapshot.bottom_height;
        }
        self.snapshot = next;
    }

    /// After a drag of a line: a side let go of narrower than [`MIN_SIDE_WIDTH`] is put away (as wide again as it was
    /// before the drag when it comes back), a side wider than [`MAX_SIDE_WIDTH`] and a bottom panel outside
    /// [`MIN_PANEL_HEIGHT`]..[`MAX_PANEL_HEIGHT`] go back inside them.
    fn settle_dragged_panels(&mut self, host: &DockHost, before: &DockSnapshot) {
        let state = host.workspace().capture_layout();
        let mut changed = false;
        for id in [SIDEBAR_ID, PROPERTIES_ID] {
            if !self.is_tool_panel_visible(id) {
                continue;
            }
            let Some(width) = placed_pane_width(&state, id, self.ref_width) else {
                continue;
            };
            if width < MIN_SIDE_WIDTH {
                if id == SIDEBAR_ID {
                    self.snapshot.left_width = before.left_width;
                } else {
                    self.snapshot.right_width = before.right_width;
                }
                self.set_tool_panel_visible(id, false);
                changed = true;
            } else if width > MAX_SIDE_WIDTH + 0.5 {
                changed = true;
            }
        }
        if !self.bottom_maximized
            && self.snapshot.bottom_visible
            && let Some(height) = placed_bottom_height(&state, self.ref_height)
            && (height > MAX_PANEL_HEIGHT + 0.5 || height < MIN_PANEL_HEIGHT - 0.5)
        {
            changed = true;
        }
        if changed {
            self.sync_host(host);
        }
    }

    /// Takes what the app should do about the changes since the last call.
    pub fn drain_app_actions(&mut self) -> Vec<AppAction> {
        self.pending_actions.drain(..).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A window begins small, and is only then made as large as it was.
    #[test]
    fn the_panels_are_as_large_after_each_start() {
        let mut saved = DockSnapshot { sidebar_visible: true, bottom_visible: true, ..DockSnapshot::default() };
        (saved.left_width, saved.bottom_height) = (400.0, 300.0);
        let mut dock = Dock { snapshot: saved, ..Dock::new() };
        for _ in 0..3 {
            let _ = dock.set_reference_size(1872.0, 1080.0);
            let json = dock.save_layout_json().expect("a layout");
            dock = Dock::new();
            dock.load_layout_json(&json).expect("the same layout");
            let _ = dock.set_reference_size(1232.0, 720.0);
            let sizes = [dock.snapshot.left_width, dock.snapshot.bottom_height].map(f32::round);
            assert_eq!(sizes, [400.0, 300.0]);
        }
    }
}
