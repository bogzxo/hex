//! What of the debugger is around the code: the view Run and Debug of the side panel, the tools in the row of the tabs, and
//! Time Travel below the code. Each of them is only touched when it has something to show or was pressed.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use glam::vec2;
use horizon::prelude::Rect;
use horizon_layout::Style;

use super::super::HexApp;
use crate::dock::DockWorkbenchHost;
use crate::settings::keys_shown;
use crate::tools::debug_tools::{debug_tools, use_debug_tool};
use crate::tools::ribbon::GameTime;
use crate::tools::time_travel::TimeTravel;
use crate::tools::{DebugPanel, Start};

/// So often the panel says where a game is that runs on. Nobody can read sixty numbers a second.
const LOOKS: Duration = Duration::from_millis(100);

/// What the views were last given.
#[derive(Debug, Default)]
pub(in crate::app) struct DebugViews {
    /// The history of the running game.
    history: Option<(u64, u64, u64)>,
    looked: Option<Instant>,
    /// How high Time Travel is, 0 while it is away.
    foot: f32,
    /// The file that what F5 starts was looked up for.
    starts_of: Option<Option<PathBuf>>,
    /// The history of a game that a test says is running.
    #[cfg(test)]
    pub(in crate::app) test_history: Option<(u64, u64, u64)>,
}

impl HexApp {
    /// How high Time Travel is below the code, 0 while it is away.
    #[cfg(test)]
    pub(in crate::app) fn debug_foot(&self) -> f32 {
        self.tools_state.debug_views.foot
    }

    /// Feeds the view Run and Debug and does what was pressed in it.
    pub(super) fn debug_poll_panel(&mut self) {
        let is_dirty = std::mem::take(&mut self.tools_state.debug_panel_dirty);
        let Some(id) = self.debug_panel else {
            return;
        };
        let (is_shown, was_pressed, has_moved) = self
            .read_sidebar_ui(|ui| {
                let panel = ui.get::<DebugPanel>(id);
                let is = |what: &dyn Fn(&DebugPanel) -> bool| panel.is_some_and(what);
                (ui.is_visible(id), is(&|panel| panel.has_actions()), is(&|panel| panel.is_behind_game(&self.tools)))
            })
            .unwrap_or_default();
        let starts = if is_shown && self.sidebar_visible { self.debug_starts(is_dirty) } else { None };
        if !(is_dirty || was_pressed || has_moved || starts.is_some()) {
            return;
        }
        let mut actions = Vec::new();
        if let Some(workbench) = self.workbench_host
            && let Some(host) = self.ui.get_mut::<DockWorkbenchHost>(workbench)
            && let Some(panel) = host.dock_host.ensure_pane_ui(super::super::SIDEBAR_ID).get_mut::<DebugPanel>(id)
        {
            actions = panel.apply_to_tools(&mut self.tools);
            panel.sync_from_tools(&self.tools);
            if let Some(starts) = starts {
                panel.set_starts(starts);
            }
        }
        if was_pressed {
            self.tools_state.last_gutter_path = None;
            self.tools_state.debug_views.starts_of = None;
        }
        self.tools_queue_debug_actions(actions);
    }

    /// What F5 can start, when that may be something else than at the last look.
    fn debug_starts(&mut self, looks_again: bool) -> Option<Vec<Start>> {
        if self.tools.debug.is_debugging() {
            return None;
        }
        let active = self.editor.active_path().map(Path::to_path_buf);
        if !looks_again && self.tools_state.debug_views.starts_of.as_ref() == Some(&active) {
            return None;
        }
        self.tools_state.debug_views.starts_of = Some(active.clone());
        if self.tools_state.project_summary.is_none() {
            self.tools_refresh_launch_summary();
        }
        let summary = self.tools_state.project_summary.as_ref();
        let root = self.tools.workspace_root();
        let chosen = self.tools.chosen_launch(summary, active.as_deref()).ok().map(|chosen| chosen.id);
        let all = self.tools.launch_configurations(summary, active.as_deref());
        let start = |config: crate::tools::LaunchConfiguration| Start {
            says: config.says(root),
            is_chosen: chosen.as_ref() == Some(&config.id),
            name: config.title(),
        };
        Some(all.into_iter().map(start).collect())
    }

    /// Keeps the tools in the row of the tabs and Time Travel in step with the program.
    pub(super) fn debug_poll_views(&mut self) {
        let history = self.engine_history();
        let is_held = self.engine_is_paused();
        let game = history.map(|(oldest, _, tick)| GameTime { oldest, tick, is_held });
        self.tools.debug.ribbon_mut().set_game(game);
        #[cfg(test)]
        let history = history.or(self.tools_state.debug_views.test_history);

        self.debug_show_tools();
        self.debug_poll_time(history, is_held);
    }

    fn debug_show_tools(&mut self) {
        let tools = if self.tools.debug.is_debugging() {
            let keybindings = self.keybindings.borrow();
            let keys = |id: &str, usual: &str| keys_shown(keybindings.shortcut_of(id).unwrap_or(usual));
            debug_tools(&self.tools, self.tools_state.extras.heatmap.enabled, self.chrome_row_is_narrow(), &keys)
        } else {
            Vec::new()
        };
        self.chrome_show_debug_tools(tools);
    }

    /// One of the tools in the row of the tabs was pressed.
    pub(in crate::app) fn debug_use_tool(&mut self, id: &str) {
        let actions = use_debug_tool(id, &mut self.tools);
        self.tools_state.debug_panel_dirty = true;
        self.tools_state.last_gutter_path = None;
        self.tools_queue_debug_actions(actions);
    }

    fn debug_poll_time(&mut self, history: Option<(u64, u64, u64)>, is_held: bool) {
        let Some(id) = self.tools_state.panel_ids.time_travel else {
            return;
        };
        let is_on = self.settings.borrow().debug_time_travel && !self.mode_covers_workbench();
        if is_on {
            self.debug_feed_time(id, history, is_held);
        }
        let shown = self.ui.get::<TimeTravel>(id).filter(|panel| is_on && panel.is_there());
        let wanted = shown.map_or(0.0, TimeTravel::whole);
        // The code gets another height when no button is held on it.
        if wanted == self.tools_state.debug_views.foot || self.documents_text_stays() {
            return;
        }
        self.tools_state.debug_views.foot = wanted;
        if let Some(host) = self.workbench_host.and_then(|host| self.ui.get_mut::<DockWorkbenchHost>(host)) {
            host.set_center_foot(wanted);
        }
        self.layout_dirty = true;
        self.ui.request_redraw();
    }

    /// Gives Time Travel what is new and does what was asked for in it.
    fn debug_feed_time(&mut self, id: horizon_ui::WidgetId, history: Option<(u64, u64, u64)>, is_held: bool) {
        let views = &self.tools_state.debug_views;
        let (Some(panel), before) = (self.ui.get::<TimeTravel>(id), views.history) else {
            return;
        };
        let runs_on = !is_held && history.is_some() && before.is_some();
        let waits = runs_on && views.looked.is_some_and(|looked| looked.elapsed() < LOOKS);
        let has_moved = history != before && !waits;
        if !has_moved && !panel.has_actions() && (waits || !panel.is_behind(&self.tools)) {
            return;
        }
        let Some(panel) = self.ui.get_mut::<TimeTravel>(id) else {
            return;
        };
        if has_moved {
            panel.show_game(history);
        }
        let actions = panel.apply_to_tools(&mut self.tools);
        let is_closed = panel.take_closed();
        panel.sync_from_tools(&self.tools);
        let views = &mut self.tools_state.debug_views;
        views.looked = Some(Instant::now());
        if has_moved {
            views.history = history;
        }
        if is_closed {
            self.debug_switch_time();
        }
        if !actions.is_empty() {
            self.tools_state.debug_panel_dirty = true;
            self.queue.extend(actions);
        }
    }

    /// Shows Time Travel from now on or leaves it away.
    pub(super) fn debug_switch_time(&mut self) {
        self.dawn_switch("Time Travel", |settings| &mut settings.debug_time_travel);
    }

    /// Puts Time Travel where the workbench has room for it.
    pub(in crate::app) fn debug_layout_time(&mut self, place: Rect) {
        let Some(id) = self.tools_state.panel_ids.time_travel else {
            return;
        };
        let is_shown = !place.is_empty();
        if self.ui.is_visible(id) != is_shown {
            self.ui.set_visible(id, is_shown);
        }
        let is_there = |style: &Style| style.position == place.min() && style.size == place.size();
        if !is_shown || self.ui.style(id).is_some_and(is_there) {
            return;
        }
        if let Some(style) = self.ui.style_mut(id) {
            style.position = place.min();
            style.size = vec2(place.width, place.height);
        }
    }
}
