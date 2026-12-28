//! Zen Mode (C# `DawnScene.Quiet`, `Ctrl+K Z`) and Stage Focus Mode (C# `DawnScene.FocusMode`,
//! `Shift+Alt+Z`): the editor and nothing else.
//!
//! Zen retracts the side bar, the bottom panel and the right dock, and hides the tab row, the
//! breadcrumbs and the panel strip. Stage Focus does the same and takes the activity bar too.
//! Both put back exactly what was shown before when they are toggled again or `Esc` is pressed.
//! Showing a side bar view on purpose leaves the mode without putting anything back.

use horizon_input::{InputState, Key};

use super::super::HexApp;
use crate::dock::{BOTTOM_ID, DockWorkbenchHost, SIDEBAR_ID};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Zen,
    Stage,
}

/// What was shown before the mode took it away.
#[derive(Debug, Clone, Copy)]
struct Saved {
    sidebar: bool,
    bottom: bool,
    properties: bool,
}

#[derive(Default)]
pub(super) struct FocusState {
    mode: Option<Mode>,
    saved: Option<Saved>,
}

impl FocusState {
    pub(super) fn chrome_hidden(&self) -> bool {
        self.mode.is_some()
    }

    pub(super) fn rail_hidden(&self) -> bool {
        self.mode == Some(Mode::Stage)
    }
}

impl HexApp {
    /// `Ctrl+K Z`.
    pub(super) fn dawn_zen_toggle(&mut self) {
        self.dawn_focus_toggle(Mode::Zen);
    }

    /// `Shift+Alt+Z`.
    pub(super) fn dawn_stage_toggle(&mut self) {
        self.dawn_focus_toggle(Mode::Stage);
    }

    fn dawn_focus_toggle(&mut self, mode: Mode) {
        match self.dawn_state.focus.mode {
            Some(current) if current == mode => self.dawn_focus_restore(),
            Some(_) => {
                // Zen to Stage and back: what is hidden stays hidden, the activity bar changes.
                self.dawn_state.focus.mode = Some(mode);
                self.layout_dirty = true;
                self.set_status(self.dawn_focus_message(mode), false);
            }
            None => {
                self.dawn_state.focus.saved = Some(Saved {
                    sidebar: self.sidebar_visible,
                    bottom: self.bottom_visible,
                    properties: self.dock.properties_visible(),
                });
                self.dawn_state.focus.mode = Some(mode);
                self.dawn_focus_apply(false, false, false);
                self.set_status(self.dawn_focus_message(mode), false);
            }
        }
        self.focus_editor_slot();
    }

    fn dawn_focus_message(&self, mode: Mode) -> String {
        match mode {
            Mode::Zen => self.with_keys("Zen Mode. Press {keys} or Esc to exit", "dawn.zen"),
            Mode::Stage => self.with_keys("Full Focus Mode. Press {keys} or Esc to exit", "dawn.focus"),
        }
    }

    /// Shows or hides the three panels to match the arguments.
    fn dawn_focus_apply(&mut self, sidebar: bool, bottom: bool, properties: bool) {
        self.sidebar_visible = sidebar;
        self.bottom_visible = bottom;
        self.dock.set_tool_panel_visible(SIDEBAR_ID, sidebar);
        self.dock.set_tool_panel_visible(BOTTOM_ID, bottom);
        self.dock.show_properties(properties);
        self.sync_sidebar_visibility();
        self.sync_bottom_visibility();
        self.layout_dirty = true;
    }

    /// Leaves the mode and puts the panels back.
    fn dawn_focus_restore(&mut self) {
        let saved = self.dawn_state.focus.saved.take();
        self.dawn_state.focus.mode = None;
        if let Some(saved) = saved {
            self.dawn_focus_apply(saved.sidebar, saved.bottom, saved.properties);
        }
        self.dawn_focus_show_tab_bar();
        self.set_status("Panels restored", false);
    }

    /// Leaves the mode and leaves the panels as they are (a side bar view was shown on purpose).
    pub(super) fn dawn_focus_leave_quietly(&mut self) {
        if self.dawn_state.focus.mode.take().is_some() {
            self.dawn_state.focus.saved = None;
            self.dawn_focus_show_tab_bar();
            self.layout_dirty = true;
        }
    }

    fn dawn_focus_show_tab_bar(&mut self) {
        self.dawn_focus_set_tab_bar(true);
        // The extensions host decides again whether documents or a view are in front.
        self.tabs_dirty = true;
    }

    fn dawn_focus_set_tab_bar(&mut self, shown: bool) {
        if let Some(wb_id) = self.workbench_host
            && let Some(wb) = self.ui.get_mut::<DockWorkbenchHost>(wb_id)
        {
            wb.show_tab_bar = shown;
        }
    }

    /// Every frame: the tab row stays away while the mode is on, and `Esc` ends the mode.
    pub(super) fn dawn_focus_tick(&mut self, input: &InputState) {
        if self.dawn_state.focus.mode.is_none() {
            return;
        }
        if input.pressed(Key::Escape) && !self.dawn_picker_open() && self.palette.is_none() {
            self.dawn_focus_restore();
            return;
        }
        self.dawn_focus_set_tab_bar(false);
    }
}
