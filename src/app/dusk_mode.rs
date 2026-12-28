//! Host integration for `crate::dusk_mode` inside `HexApp` (C# `Hex.Dusk`, `HexModes`): the face
//! switch between Dawn and Dusk in the one window.
//!
//! Solely owns `src/app/dusk_mode.rs`. Per-instance state lives in [`DuskModeState`] (cheap
//! `Default`, no I/O). Entering Dusk does not close or recreate anything: the sidebar and the
//! activity rail are put away, the bottom panel is given the whole window on its Terminal page,
//! and leaving puts Dawn back as it was left, so the editor tabs, the open files, the shells,
//! their tabs, splits and scrollback are all where they were.
//!
//! # Hooks (all `pub(super)` on `HexApp`)
//! - `app.rs`: `mod dusk_mode;`, `dusk_mode_state: dusk_mode::DuskModeState` (+ `Default`),
//!   `all_commands.extend(HexApp::dusk_commands());`.
//! - `AppAction::RunCommand(cmd)`: try `self.dusk_run_command(&cmd)`.
//! - `update`, once a frame after the shell frame: `self.dusk_tick(dt);`, and with the frame's
//!   `InputState`: `if self.dusk_handle_input(&input) { return/continue }` before the shell's own
//!   key routing (it takes `Ctrl+Alt+Shift+D` anywhere and `F6` while in Dusk).
//! - `sync_status_bar`: `if self.dusk_sync_status() { return; }` as its first line.
//! - `fit_layout`: when `self.dusk_covers_workbench()` is `true`, call `self.dusk_layout(body_rect)`
//!   so the terminal surface + Dusk tab bar fill 100% of the body rect (or the top 45% in Quake
//!   dropdown mode); otherwise the left inset of the workbench is `ACTIVITY_BAR_W` less
//!   `self.dusk_rail_width()` (0 in Dusk), the bottom tab strip row is `self.dusk_hides_bottom_tabs()`.
//! - `shell/modes.rs`: the pills call `dusk_enter` (Dusk) and `dusk_leave` (Dawn);
//!   `shell_sync_title` uses `dusk_title()` when it is `Some`; add the Engine pill.
//! - `update`: what is queued goes through `self.dusk_dispatch(action)`, which brings Code to the
//!   front for what only Code can show.

use horizon_core::Rect;
use horizon_input::{InputEvent, InputState, Key};
use horizon_ui::WidgetId;
use horizon_ui::panels::StatusBar;
use horizon_ui::look::height;
use horizon_ui::terminal_tabs::{StripShown, TerminalTabs};

use super::shell::WorkspaceMode;
use crate::bridge::{AppAction, BottomTab, CommandDescriptor, SidebarView};
use crate::dusk_mode::{
    DawnLayout, DuskPage, DuskStatus, MODE_SHORTCUT, PAGE_SHORTCUT, command, wants_dusk,
};

/// Space the Quake dropdown keeps from the window's left and right edges.
const QUAKE_SIDE_MARGIN: f32 = 12.0;

/// Whether an action goes to a place in the code, or to a page that only Code has.
fn leads_to_the_code(action: &AppAction) -> bool {
    match action {
        AppAction::OpenFile(_) | AppAction::OpenFileAt { .. } | AppAction::OpenBeside { .. } | AppAction::PreviewFile { .. } => true,
        AppAction::ShowSidebarView(view) => *view != SidebarView::Settings,
        AppAction::ShowBottomTab(tab) => !matches!(tab, BottomTab::Terminal | BottomTab::Output),
        AppAction::RunCommand(id) => matches!(
            id.as_str(),
            "places.back" | "places.forward" | "places.last_edit" | "dawn.next_problem" | "dawn.prev_problem" | "dawn.bookmark_next" | "dawn.bookmark_prev"
        ),
        _ => false,
    }
}

/// Per-instance Dusk state held by `HexApp` as `dusk_mode_state`.
#[derive(Default)]
pub(super) struct DuskModeState {
    active: bool,
    quake_open: bool,
    page: DuskPage,
    /// Dawn as it was left, put back by [`HexApp::dusk_leave`].
    saved: Option<DawnLayout>,
    /// Widget that held keyboard focus before entering Dusk, restored on leave.
    saved_focus: Option<WidgetId>,
    /// `--face=terminal` was looked at (once, when the window is built).
    launch_applied: bool,
    /// `--terminal-cwd` / `--cwd` was handed to the first terminal.
    cwd_applied: bool,
    /// Dawn's rail and the bottom tab strip are hidden.
    chrome_hidden: bool,
    /// What the status bar was last written as, so it is written when it changes.
    shown_status: Option<Vec<(usize, String)>>,
}

#[allow(dead_code)] // wired into `app.rs` by the host (see the hooks above)
impl super::HexApp {
    // ---------------------------------------------------------------------------------------
    // Commands
    // ---------------------------------------------------------------------------------------

    /// Dusk's commands for the palette and the menus.
    pub(super) fn dusk_commands() -> Vec<CommandDescriptor> {
        fn descriptor(
            id: &'static str,
            label: &'static str,
            shortcut: &'static str,
        ) -> CommandDescriptor {
            CommandDescriptor {
                id,
                label,
                category: "View",
                shortcut,
                action: AppAction::RunCommand(id.to_owned()),
            }
        }
        vec![
            descriptor(
                command::TOGGLE,
                "View: Switch Between Code and Terminal",
                MODE_SHORTCUT,
            ),
            descriptor(command::ENTER, "View: Show Terminal Workspace", ""),
            descriptor(command::LEAVE, "View: Show Code Workspace", ""),
            descriptor(
                command::PAGE,
                "Terminal: Switch Between Terminal and Output",
                PAGE_SHORTCUT,
            ),
            descriptor(command::QUAKE, "Terminal: Toggle Quake Dropdown", ""),
        ]
    }

    /// Whether Dusk is what the window shows.
    #[allow(dead_code)] // for the shell (menus, pills)
    pub(super) fn dusk_active(&self) -> bool {
        self.dusk_mode_state.active
    }

    /// Whether Dusk owns 100% of the workbench body rect (full-window Dusk face, not Quake).
    #[allow(dead_code)] // for `fit_layout` in `app.rs`
    pub(super) fn dusk_covers_workbench(&self) -> bool {
        self.dusk_mode_state.active
    }

    /// Whether the Quake dropdown overlay is open.
    #[allow(dead_code)]
    pub(super) fn dusk_quake_open(&self) -> bool {
        self.dusk_mode_state.quake_open
    }

    /// Lays out Dusk's terminal surface across the full `body_rect` (or the top 45% in Quake
    /// dropdown mode). Call from `app.rs::fit_layout` when `self.dusk_covers_workbench()` is true.
    #[allow(dead_code)] // for `fit_layout` in `app.rs`
    pub(super) fn dusk_layout(&mut self, body_rect: Rect) {
        let target = if self.dusk_mode_state.quake_open {
            // The dropdown hangs from the top edge and keeps 12px off the window's left and right
            let inset = QUAKE_SIDE_MARGIN.min(body_rect.width * 0.25);
            Rect::new(
                body_rect.x + inset,
                body_rect.y,
                body_rect.width - 2.0 * inset,
                (body_rect.height * 0.45).max(160.0),
            )
        } else {
            body_rect
        };
        let mut changed = false;
        if let Some(wb) = self.workbench_host {
            if !self.ui.is_visible(wb) {
                self.ui.set_visible(wb, true);
                changed = true;
            }
            let pos = glam::vec2(target.x, target.y);
            let size = glam::vec2(target.width.max(160.0), target.height.max(100.0));
            if let Some(style) = self.ui.style_mut(wb)
                && (style.position != pos || style.size != size)
            {
                style.position = pos;
                style.size = size;
                changed = true;
            }
        }
        // Always hide Dawn's Welcome page and center CodeEditor while Dusk owns the window.
        self.welcome.set_visible(&mut self.ui, false);
        if let Some(slot) = self.editor_slot {
            self.with_center_ui(|center_ui| {
                if center_ui.is_visible(slot) {
                    center_ui.set_visible(slot, false);
                    changed = true;
                }
            });
        }
        let page = self.dusk_mode_state.page;
        let page_tab = page.bottom_tab();
        if !self.bottom_visible || self.bottom_tab != page_tab || !self.dock.bottom_maximized() {
            changed = true;
        }
        self.bottom_visible = true;
        self.bottom_tab = page_tab;
        self.dock.focus_tool_panel(crate::dock::BOTTOM_ID);
        self.dock.set_bottom_maximized(true);
        changed |= self.dock.set_reference_size(target.width, target.height);
        // Route `DockWorkbenchHost` into fullscreen pane mode on `BOTTOM_ID` so the Dusk terminal
        // (and F6 Output page) genuinely fill 100% of `body_rect` (~44 rows at 1440×900) instead
        // of being split under an empty center slot.
        if let Some(wb_id) = self.workbench_host
            && let Some(wb) = self.ui.get_mut::<crate::dock::DockWorkbenchHost>(wb_id)
            && wb.fullscreen_pane.as_deref() != Some(crate::dock::BOTTOM_ID)
        {
            wb.fullscreen_pane = Some(crate::dock::BOTTOM_ID.to_owned());
            changed = true;
        }
        // Toggle bottom-pane child widgets directly without calling `sync_bottom_visibility()`.
        self.bottom_show_page(page_tab);
        let head = [self.bottom_tabs, self.bottom_collapse, self.bottom_maximize];
        self.with_bottom_ui(|pane_ui| {
            for widget in head.into_iter().flatten() {
                pane_ui.set_visible(widget, false);
            }
        });
        if changed {
            self.ui.request_redraw();
        }
    }

    /// Separate `keys.hor` user binding path for Dusk (`TerminalFiles.cs`: `<data>/dusk/keys.hor`).
    pub(super) fn dusk_keys_file() -> Option<std::path::PathBuf> {
        super::session::rust_hex_data_dir().map(|dir| dir.join("dusk").join("keys.hor"))
    }

    /// Toggles the Quake dropdown terminal overlay (`dusk.toggle_quake`).
    pub(super) fn dusk_toggle_quake(&mut self) {
        self.dusk_mode_state.quake_open = !self.dusk_mode_state.quake_open;
        if self.dusk_mode_state.quake_open {
            if !self.dusk_mode_state.active {
                self.dusk_enter();
            }
            self.set_status("Quake dropdown opened", false);
        } else {
            self.set_status("Quake dropdown hidden", false);
        }
        self.layout_dirty = true;
        self.ui.request_redraw();
    }

    /// Runs a Dusk command. True when `id` is one of them.
    pub(super) fn dusk_run_command(&mut self, id: &str) -> bool {
        match id {
            command::TOGGLE => self.dusk_toggle(),
            command::ENTER => self.dusk_enter(),
            command::LEAVE => self.dusk_leave(),
            command::PAGE => self.dusk_toggle_page(),
            command::QUAKE => self.dusk_toggle_quake(),
            _ => return false,
        }
        true
    }

    /// Does what was asked for. A file or a page of the side bar can't be seen in this workspace, so whatever leads to one brings
    /// Code to the front with it.
    pub(super) fn dusk_dispatch(&mut self, action: AppAction) {
        if self.dusk_mode_state.active && leads_to_the_code(&action) {
            self.dusk_leave();
        }
        // These come by themselves, when something has ended.
        let is_asked = !matches!(action, AppAction::RevealSidebarView(_) | AppAction::RevealBottomTab(_));
        if !self.dusk_mode_state.active || !is_asked {
            self.dispatch(action);
            return;
        }
        let shown = |app: &Self| app.editor.active_tab().map(crate::editor::EditorTab::id);
        let before = shown(self);
        self.dispatch(action);
        if !self.dusk_mode_state.active {
            return;
        }
        let pages = [DuskPage::Terminal, DuskPage::Output];
        let page = pages.into_iter().find(|page| page.bottom_tab() == self.bottom_tab);
        let has_other_file = shown(self).is_some_and(|tab| before != Some(tab));
        match page {
            Some(page) if !self.sidebar_visible && !has_other_file => {
                if self.dusk_mode_state.page != page {
                    self.dusk_set_page(page);
                    self.bottom_take_keyboard();
                }
            }
            _ => {
                let in_the_side_bar = self.sidebar_visible.then(|| self.with_sidebar_ui(|ui| ui.focused()).flatten()).flatten();
                self.dusk_leave();
                if in_the_side_bar.is_some() {
                    self.sidebar_take_keyboard(in_the_side_bar);
                } else if page.is_none() {
                    self.bottom_take_keyboard();
                }
            }
        }
    }

    // ---------------------------------------------------------------------------------------
    // Switching
    // ---------------------------------------------------------------------------------------

    /// `Ctrl+Alt+Shift+D` and the pill: the other face.
    pub(super) fn dusk_toggle(&mut self) {
        if self.dusk_mode_state.active {
            self.dusk_leave();
        } else {
            self.dusk_enter();
        }
    }

    /// Dawn to Dusk. The editor, its tabs and the shells are not touched, the chrome of Dawn is
    /// put away and the terminal has the window. Does nothing when already there.
    pub(super) fn dusk_enter(&mut self) {
        if self.dusk_mode_state.active {
            return;
        }
        if !self.module_enabled(crate::modules::ModuleId::Dusk) {
            self.set_status("The module Terminal is disabled", true);
            return;
        }
        self.ensure_bottom_mounted();
        self.tools_hide_values();
        self.shell_leave_others(WorkspaceMode::Dusk);
        // What the workspace before has left to do is done first, or the file that Engine shows would bring Code to the front again.
        for action in self.queue.drain().collect::<Vec<_>>() {
            self.dispatch(action);
        }
        self.dusk_mode_state.saved = Some(DawnLayout {
            sidebar_visible: self.sidebar_visible,
            sidebar_view: self.sidebar_view,
            bottom_visible: self.bottom_visible,
            bottom_tab: self.bottom_tab,
            bottom_maximized: self.dock.bottom_maximized(),
        });
        self.dusk_mode_state.saved_focus = self.ui.focused();
        self.dusk_mode_state.active = true;
        self.dusk_mode_state.page = DuskPage::Terminal;
        self.dusk_mode_state.shown_status = None;
        self.welcome.set_visible(&mut self.ui, false);
        // Whatever another workspace said in the status bar (`Engine workspace: Play (F5)...`)
        // is not Dusk's to show.
        self.set_status("", false);

        // `--terminal-cwd` is where the first shell starts, the folder Dusk was started from.
        if !self.dusk_mode_state.cwd_applied {
            self.dusk_mode_state.cwd_applied = true;
            if let Some(cwd) = self.options.terminal_cwd.clone() {
                let text = cwd.to_string_lossy().into_owned();
                let _ = self.terminal_with(|term| term.set_workspace_root(Some(text)));
            }
        }

        self.sidebar_visible = false;
        self.dock.hide_sidebar();
        self.sync_sidebar_visibility();
        // Shows the terminal (a first tab when there is none, the keyboard in it), then gives it
        // the whole column.
        self.terminal_show();
        self.terminal_use_keys();
        self.dock.set_bottom_maximized(true);
        self.dusk_hide_dawn_chrome(true);
        self.shell_set_workspace_mode(WorkspaceMode::Dusk);
        self.layout_dirty = true;
        self.ui.request_redraw();
    }

    /// Dusk to Dawn, with Dawn as it was left: its side bar, its panel, its focus.
    pub(super) fn dusk_leave(&mut self) {
        if !self.dusk_mode_state.active {
            return;
        }
        self.ensure_dawn_core_mounted();
        self.dusk_mode_state.active = false;
        self.dusk_mode_state.shown_status = None;
        self.terminal_use_keys();
        if let Some(wb_id) = self.workbench_host
            && let Some(wb) = self.ui.get_mut::<crate::dock::DockWorkbenchHost>(wb_id)
        {
            wb.fullscreen_pane = None;
        }
        let mut saved = self.dusk_mode_state.saved.take().unwrap_or_default();
        // A page that was asked for here is what Code comes back with.
        let has_side = self.sidebar_visible;
        if self.bottom_tab != self.dusk_mode_state.page.bottom_tab() {
            (saved.bottom_visible, saved.bottom_tab) = (true, self.bottom_tab);
        }
        let saved_focus = self.dusk_mode_state.saved_focus.take();

        self.dock.set_bottom_maximized(saved.bottom_maximized);
        if saved.bottom_visible {
            self.bottom_tab = saved.bottom_tab;
            self.bottom_visible = true;
            self.dock.focus_tool_panel(crate::dock::BOTTOM_ID);
            self.bottom_mark_tab(saved.bottom_tab);
        } else {
            self.bottom_visible = false;
            self.dock.hide_bottom_panel();
        }
        self.sync_bottom_visibility();
        if saved.sidebar_visible && !has_side {
            self.sidebar_view = saved.sidebar_view;
            self.sidebar_visible = true;
            self.dock.show_sidebar_view(saved.sidebar_view);
            self.sync_sidebar_visibility();
        }
        self.dusk_hide_dawn_chrome(false);
        self.sync_bottom_tab_strip();
        self.sync_editor_visibility();
        self.shell_set_workspace_mode(WorkspaceMode::Dawn);
        // Reset any half-typed chord and restore Dawn menus + keyboard focus so `Ctrl+P` /
        // `Ctrl+Shift+P` work immediately after Dawn -> Dusk -> Dawn.
        self.shell_reset_input_after_mode_switch();
        if !self.editor.is_empty() {
            self.focus_editor_slot();
        } else {
            let safe_focus = saved_focus.filter(|&id| Some(id) != self.workbench_host);
            self.ui.set_keyboard_focus(safe_focus);
        }
        let own = self.status_slots.terminal.map(|slot| (slot, String::new()));
        self.dusk_write_status(&own);
        // The rest of the status bar is written again from the editor's own state.
        for shown in &mut self.shown_status {
            shown.clear();
        }
        self.status_cache = None;
        self.layout_dirty = true;
        self.ui.request_redraw();
    }

    /// The activity rail and the bottom panel's own tab strip (Terminal, Problems, Output) are
    /// Dawn's chrome; Dusk's terminal has its own tab row.
    fn dusk_hide_dawn_chrome(&mut self, hidden: bool) {
        if self.dusk_mode_state.chrome_hidden == hidden {
            return;
        }
        self.dusk_mode_state.chrome_hidden = hidden;
        self.terminal_with(|term| Self::dusk_dress_tabs(term, hidden));
        if let Some(bar) = self.activity_bar {
            self.ui.set_visible(bar, !hidden);
        }
        let head = [self.bottom_tabs, self.bottom_collapse, self.bottom_maximize];
        self.with_bottom_ui(|pane_ui| {
            for widget in head.into_iter().flatten() {
                pane_ui.set_visible(widget, !hidden);
            }
        });
    }

    /// The workspace has the row with the tabs and the buttons over the terminal. The panel of Code has it only for several
    /// terminals, and the buttons in its head.
    pub(super) fn dusk_dress_tabs(term: &mut TerminalTabs, has_the_window: bool) {
        let (shown, height) = if has_the_window {
            (StripShown::Always, height::BAR)
        } else {
            (StripShown::WhenSeveral, height::STRIP)
        };
        term.set_strip(shown, height);
    }

    // ---------------------------------------------------------------------------------------
    // Pages
    // ---------------------------------------------------------------------------------------

    /// `F6`: Terminal and Output, the two pages of the Dusk window.
    pub(super) fn dusk_toggle_page(&mut self) {
        if !self.dusk_mode_state.active {
            return;
        }
        let next = self.dusk_mode_state.page.toggled();
        self.dusk_set_page(next);
        self.set_status(format!("Terminal workspace: {}", next.label()), false);
    }

    pub(super) fn dusk_set_page(&mut self, page: DuskPage) {
        if !self.dusk_mode_state.active {
            return;
        }
        self.dusk_mode_state.page = page;
        match page {
            DuskPage::Terminal => self.terminal_show(),
            DuskPage::Output => {
                self.dock.focus_tool_panel(crate::dock::BOTTOM_ID);
                self.bottom_tab = BottomTab::Output;
                self.bottom_visible = true;
                self.sync_bottom_visibility();
                self.dock.set_bottom_maximized(true);
            }
        }
        self.layout_dirty = true;
    }

    /// `Ctrl+Alt+Shift+D` anywhere, `F6` while in Dusk. True when a key of this frame was one of
    /// them (the shell must not route it again).
    pub(super) fn dusk_handle_input(&mut self, input: &InputState) -> bool {
        let mut handled = false;
        for event in input.events() {
            let InputEvent::Key {
                key,
                down: true,
                repeat: false,
            } = event.event
            else {
                continue;
            };
            let m = event.modifiers;
            if key == Key::D && m.primary() && m.alt && m.shift {
                self.dusk_toggle();
                handled = true;
            } else if key == Key::F6
                && !m.control
                && !m.alt
                && !m.shift
                && self.dusk_mode_state.active
            {
                self.dusk_toggle_page();
                handled = true;
            }
        }
        handled
    }

    // ---------------------------------------------------------------------------------------
    // Per frame
    // ---------------------------------------------------------------------------------------

    /// Once a frame: `--face=terminal` is taken the first time the window exists, and while in Dusk
    /// the terminal keeps the window (something that un-maximized the panel or brought the side
    /// bar back is put right).
    pub(super) fn dusk_tick(&mut self, _dt: f32) {
        if !self.dusk_mode_state.launch_applied && self.workbench_host.is_some() {
            self.dusk_mode_state.launch_applied = true;
            if wants_dusk(self.options.face.as_deref()) {
                self.dusk_enter();
            }
        }
        if !self.dusk_mode_state.active {
            return;
        }
        let page_tab = self.dusk_mode_state.page.bottom_tab();
        if self.sidebar_visible {
            self.sidebar_visible = false;
            self.dock.hide_sidebar();
            self.sync_sidebar_visibility();
            self.layout_dirty = true;
        }
        if !self.dock.bottom_visible()
            || !self.dock.bottom_maximized()
            || self.bottom_tab != page_tab
        {
            let page = self.dusk_mode_state.page;
            self.dusk_set_page(page);
        }
        // The last tab closed leaves Dusk's terminal page empty: Dusk asks for a fresh one, as a
        // terminal does.
        if self.dusk_mode_state.page == DuskPage::Terminal
            && self
                .terminal_with(|term| term.tab_count() == 0)
                .unwrap_or(false)
            && self.terminal_state.user_shown
        {
            self.terminal_new_tab(None);
        }
    }

    /// Keep the top bar free of centered title text in Dusk too so nothing ever overlaps the
    /// Command Center or mode pills at 1024px/1440px.
    #[allow(dead_code)] // for `shell_sync_title`
    pub(super) fn dusk_title(&self) -> Option<(String, String)> {
        None
    }

    /// The width of Dawn's activity rail, nothing in Dusk.
    #[allow(dead_code)] // for `fit_layout`
    pub(super) fn dusk_rail_width(&self) -> f32 {
        if self.dusk_mode_state.active {
            0.0
        } else {
            super::ACTIVITY_BAR_W
        }
    }

    /// Whether the bottom panel's tab strip is gone (Dusk), so the terminal takes its row.
    #[allow(dead_code)] // for `fit_layout`
    pub(super) fn dusk_hides_bottom_tabs(&self) -> bool {
        self.dusk_mode_state.active
    }

    // ---------------------------------------------------------------------------------------
    // Status bar
    // ---------------------------------------------------------------------------------------

    /// In Dusk the status bar has the shell, its folder and the branch on the left, and the size and the number of terminals on the
    /// right. True when it did (the host skips its own status sync).
    pub(super) fn dusk_sync_status(&mut self) -> bool {
        if !self.dusk_mode_state.active {
            return false;
        }
        let mut says = self.terminal_read(|term| DuskStatus::of(&term.status())).unwrap_or_default();
        if says.folder.is_empty() {
            says.folder = self.primary_root().map(|root| root.to_string_lossy().into_owned()).unwrap_or_default();
        }
        let slots = &self.status_slots;
        let [shell, size, terminals] = slots.terminal;
        let wanted = vec![
            (shell, says.shell),
            (slots.workspace, says.folder),
            (slots.branch, self.vcs_branch_label()),
            (slots.message, self.status.message.clone()),
            (size, says.size),
            (terminals, says.terminals),
            (slots.cursor, String::new()),
            (slots.language, String::new()),
            (slots.encoding, String::new()),
            (slots.diagnostics, String::new()),
        ];
        if self.dusk_mode_state.shown_status.as_ref() != Some(&wanted) {
            self.dusk_write_status(&wanted);
            self.dusk_mode_state.shown_status = Some(wanted);
        }
        true
    }

    fn dusk_write_status(&mut self, texts: &[(usize, String)]) {
        if let Some(bar) = self.status_bar.and_then(|id| self.ui.get_mut::<StatusBar>(id)) {
            for (slot, text) in texts {
                bar.set_text(*slot, text);
            }
        }
        self.ui.request_redraw();
    }
}

#[cfg(test)]
mod tests {
    use horizon_ui::menus::MenuBar;

    use crate::app::shell::keys_with_own;
    use crate::app::shortcut_tests::{app, with_a_file};
    use crate::app::typing_tests::Window;
    use crate::bridge::{AppAction, BottomTab, SidebarView};
    use crate::dusk_mode::DawnLayout;

    #[test]
    fn the_status_bar_says_which_terminal_is_in_front() {
        let (mut window, _) = with_a_file("dusk-status");
        let hex = app(&mut window);
        hex.ensure_bottom_mounted();
        // Without a shell, which the words don't need.
        hex.terminal_with(|term| term.open_tab(None, Some("C:/yard"), false));
        window.frame();
        let before = own_texts(app(&mut window));
        app(&mut window).dusk_mode_state.active = true;
        // The panel gets the whole window at the end of a frame, and the terminal learns how large it is in the next one.
        window.comes_to_rest();
        let hex = app(&mut window);
        let [shell, size, terminals] = hex.status_slots.terminal;
        let (folder, line) = (hex.status_slots.workspace, hex.status_slots.cursor);
        let says = texts(hex);
        // Which shell a new terminal is for depends on the ones that the computer has.
        let status = hex.terminal_read(|term| term.status()).expect("the terminals");
        let columns = status.size.expect("a terminal").0;
        assert_eq!((&says[shell], says[folder].as_str(), says[line].as_str()), (&status.shell, "C:/yard", ""));
        assert!(says[size].starts_with(&columns.to_string()), "{}", says[size]);
        assert_eq!(says[terminals], "1 terminal");
        hex.dusk_leave();
        window.frame();
        assert_eq!(own_texts(app(&mut window)), before, "the editor's own words are back");
    }

    /// Without the notes of extensions, which can come and change at any time.
    fn own_texts(hex: &crate::HexApp) -> Vec<String> {
        let note = hex.shell_note_item();
        texts(hex).into_iter().enumerate().filter(|(at, _)| Some(*at) != note).map(|(_, text)| text).collect()
    }

    fn texts(hex: &crate::HexApp) -> Vec<String> {
        let bar = hex.status_bar.and_then(|id| hex.ui.get::<horizon_ui::panels::StatusBar>(id));
        bar.expect("the status bar").items().iter().map(|item| item.text.clone()).collect()
    }

    #[test]
    fn dusk_opens_the_settings_and_its_drop_down() {
        let (mut window, _) = with_a_file("dusk-commands");
        // Without `dusk_enter`, which starts a shell.
        app(&mut window).dusk_mode_state.active = true;
        for open in [true, false] {
            app(&mut window).dispatch(AppAction::RunCommand("dusk.toggle_quake".into()));
            window.frame();
            assert_eq!(app(&mut window).dusk_quake_open(), open);
        }
        assert!(!app(&mut window).subwindows_close_settings());
        app(&mut window).dispatch(AppAction::OpenSettings);
        window.frame();
        assert!(app(&mut window).dusk_mode_state.active, "the settings are a window over the terminal");
        assert!(app(&mut window).subwindows_close_settings(), "they were open");
    }

    /// The window with the terminal workspace in front and a terminal without a shell, since `dusk_enter` starts one.
    fn in_the_terminal(name: &str) -> (Window, std::path::PathBuf) {
        let (mut window, folder) = with_a_file(name);
        let hex = app(&mut window);
        hex.ensure_bottom_mounted();
        hex.terminal_with(|term| term.open_tab(None, Some("C:/yard"), false));
        go_there(&mut window);
        (window, folder)
    }

    fn go_there(window: &mut Window) {
        let hex = app(window);
        hex.sidebar_visible = false;
        hex.dock.hide_sidebar();
        hex.sync_sidebar_visibility();
        hex.dusk_mode_state.active = true;
        hex.shell_set_workspace_mode(crate::app::shell::WorkspaceMode::Dusk);
        window.frame();
        window.comes_to_rest();
    }

    #[test]
    fn what_only_code_can_show_brings_code_to_the_front() {
        let (mut window, folder) = in_the_terminal("dusk-asks");
        let file = folder.join("project/main.rs");
        let asks = [
            // The one that is open behind the terminal already.
            AppAction::OpenFileAt { path: file, line: 1, column: 0 },
            AppAction::NewFile,
            AppAction::ShowSidebarView(SidebarView::SourceControl),
            AppAction::ShowBottomTab(BottomTab::Problems),
            AppAction::ToggleSidebar,
            AppAction::RunCommand("test.explorer".to_owned()),
            AppAction::RunCommand("debug.show_console".to_owned()),
        ];
        for asked in asks {
            app(&mut window).queue.push(asked.clone());
            window.frame();
            window.frame();
            let hex = app(&mut window);
            assert!(!hex.dusk_active(), "{asked:?}");
            match &asked {
                AppAction::ShowSidebarView(view) => assert!(hex.sidebar_visible && hex.sidebar_view == *view),
                AppAction::ToggleSidebar => assert!(hex.sidebar_visible),
                AppAction::ShowBottomTab(tab) => assert!(hex.bottom_visible && hex.bottom_tab == *tab),
                AppAction::RunCommand(id) if id == "test.explorer" => assert!(hex.sidebar_visible && hex.testing_sidebar_active()),
                AppAction::RunCommand(_) => assert!(hex.bottom_visible && hex.bottom_tab == BottomTab::DebugConsole),
                _ => {}
            }
            go_there(&mut window);
        }
        // What Code had open before doesn't come back over what was asked for.
        for (asked, has_come) in [
            (AppAction::ShowBottomTab(BottomTab::Problems), (SidebarView::Explorer, BottomTab::Problems)),
            (AppAction::ShowSidebarView(SidebarView::SourceControl), (SidebarView::SourceControl, BottomTab::Output)),
        ] {
            let before = DawnLayout { sidebar_visible: true, bottom_visible: true, bottom_tab: BottomTab::Output, ..DawnLayout::default() };
            app(&mut window).dusk_mode_state.saved = Some(before);
            app(&mut window).queue.push(asked.clone());
            for _ in 0..3 {
                window.frame();
            }
            let hex = app(&mut window);
            assert!(!hex.dusk_active() && hex.sidebar_visible && hex.bottom_visible, "{asked:?}");
            assert_eq!((hex.sidebar_view, hex.bottom_tab), has_come, "{asked:?}");
            go_there(&mut window);
        }
        // What the workspace can show itself stays in it, and so does what comes by itself.
        for (asked, page) in [
            (AppAction::ShowBottomTab(BottomTab::Output), BottomTab::Output),
            (AppAction::ToggleOrFocusTerminal, BottomTab::Terminal),
            (AppAction::ToggleOrFocusTerminal, BottomTab::Terminal),
            (AppAction::ToggleBottomPanel, BottomTab::Terminal),
            (AppAction::RevealBottomTab(BottomTab::Problems), BottomTab::Terminal),
            (AppAction::RevealSidebarView(SidebarView::Tools), BottomTab::Terminal),
            (AppAction::OpenSettings, BottomTab::Terminal),
        ] {
            app(&mut window).queue.push(asked.clone());
            window.frame();
            window.frame();
            let hex = app(&mut window);
            assert!(hex.dusk_active() && !hex.sidebar_visible, "{asked:?}");
            assert_eq!((hex.bottom_visible, hex.bottom_tab), (true, page), "{asked:?}");
        }
        drop(window);
        let _ = std::fs::remove_dir_all(folder);
    }

    /// It once put the panel in its place again in every frame, which had the next one do the same.
    #[test]
    fn the_workspace_of_the_terminal_comes_to_rest() {
        let (mut window, folder) = in_the_terminal("dusk-rests");
        for _ in 0..3 {
            window.frame();
        }
        assert!(!app(&mut window).layout_dirty && app(&mut window).queue.is_empty());
        drop(window);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn the_menus_stay_in_the_workspace_of_the_terminal() {
        let (mut window, folder) = with_a_file("dusk-menus");
        window.frame();
        let titles = |window: &mut Window| {
            let hex = app(window);
            let bar = hex.ui.get::<MenuBar>(hex.menu_bar.expect("mounted")).expect("the bar");
            bar.menus().iter().map(|menu| menu.title.clone()).collect::<Vec<_>>()
        };
        let in_code = titles(&mut window);
        app(&mut window).ensure_bottom_mounted();
        app(&mut window).terminal_with(|term| term.open_tab(None, None, false));
        go_there(&mut window);
        assert_eq!(titles(&mut window), in_code);
        let state = app(&mut window).shell_menu_state();
        assert!(!state.file.is_open && state.terminal.is_open, "the file is behind the terminal");
        assert_eq!((state.terminal.panes, state.terminal.has_failed), (1, false));

        // The last command decides whether there is something to ask an agent about.
        let run = |window: &mut Window, code: i32| {
            let wrote = format!("\u{1b}]133;A\u{7}$ \u{1b}]133;B\u{7}cargo test\r\n\u{1b}]133;C\u{7}no\r\n\u{1b}]133;D;{code}\u{7}\u{1b}]133;A\u{7}$ \u{1b}]133;B\u{7}");
            app(window).terminal_with(|term| term.active_pane_mut().expect("a pane").feed_str(&wrote));
            app(window).terminal_menu_state().has_failed
        };
        assert!(run(&mut window, 101));
        assert!(!run(&mut window, 0));
        app(&mut window).dispatch(AppAction::RunCommand("terminal.ask_agent".to_owned()));
        let said = app(&mut window).status.message.clone();
        assert!(said.contains("didn't fail") || said.contains("Agents are disabled"), "{said}");
        // Its rows have the keys that count while the keyboard is in the terminal.
        let (own, others) = (app(&mut window).terminal_menu_keys(), app(&mut window).shell_menu_keys());
        let keys = |id: &str| keys_with_own(&own, &AppAction::RunCommand(id.to_owned()), &others);
        let paste = Some(crate::settings::keys_shown("Ctrl+Shift+V"));
        assert_eq!(keys("terminal.paste"), paste);
        // Elsewhere these are the keys of the history, and no two rows can have the same.
        let history = "dawn.clipboard_history";
        assert_eq!((others(&AppAction::RunCommand(history.to_owned())), keys(history)), (paste, None));
        drop(window);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn dusk_takes_its_own_keys_over_those_of_the_terminal() {
        let (mut window, _) = with_a_file("dusk-keys");
        let hex = app(&mut window);
        hex.ensure_bottom_mounted();
        let files = |hex: &mut crate::HexApp| {
            let files = hex.terminal_with(|term| term.keys_files().to_vec()).expect("a terminal");
            files.iter().map(|file| file.display().to_string().replace('\\', "/")).collect::<Vec<_>>()
        };
        hex.terminal_use_keys();
        let before = files(hex);
        assert!(before.len() == 1 && before[0].ends_with("terminal/keys.hor"), "{before:?}");
        // Without `dusk_enter`, which starts a shell.
        hex.dusk_mode_state.active = true;
        hex.terminal_use_keys();
        let dusk = files(hex);
        assert!(dusk.len() == 2 && dusk[0] == before[0] && dusk[1].ends_with("dusk/keys.hor"), "{dusk:?}");
        hex.dusk_leave();
        assert_eq!(files(hex), before);
    }
}
