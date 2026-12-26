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
//! - menus: `self.dusk_active()` swaps the menu bar's model for `crate::dusk_mode::menus()`,
//!   an entry runs `self.dusk_run_command(command)`.

use horizon_core::Rect;
use horizon_input::{InputEvent, InputState, Key};
use horizon_ui::WidgetId;
use horizon_ui::panels::StatusBar;
use horizon_ui::terminal_widget::TerminalSource;

use super::shell::WorkspaceMode;
use crate::bridge::{AppAction, BottomTab, CommandDescriptor};
use crate::dusk_mode::{
    DawnLayout, DuskPage, DuskStatus, MODE_SHORTCUT, PAGE_SHORTCUT, command, size_text,
    status::{look_label, tab_label},
    wants_dusk,
};
use horizon_terminal::split_tree::SplitOrientation;

/// Space the Quake dropdown keeps from the window's left and right edges.
const QUAKE_SIDE_MARGIN: f32 = 12.0;
/// The same for the full-window terminal.
const DUSK_SIDE_MARGIN: f32 = 12.0;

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
    shown_status: Option<[String; 7]>,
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
            // The full-window terminal keeps 12px off the left and right of the window: its tab
            // row and its first column start clear of the edge.
            let inset = DUSK_SIDE_MARGIN.min(body_rect.width * 0.25);
            Rect::new(
                body_rect.x + inset,
                body_rect.y,
                body_rect.width - 2.0 * inset,
                body_rect.height,
            )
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
        self.dock.show_bottom_tab(page_tab);
        self.dock.set_bottom_maximized(true);
        self.dock.set_reference_size(target.width, target.height);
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
        let (term_id, prob_id, out_id, strip_id, collapse_id) = (
            self.terminal_panel,
            self.problems_panel,
            self.output_panel,
            self.bottom_tabs,
            self.bottom_collapse,
        );
        self.with_bottom_ui(|pane_ui| {
            if let Some(id) = term_id {
                pane_ui.set_visible(id, page_tab == BottomTab::Terminal);
            }
            if let Some(id) = prob_id {
                pane_ui.set_visible(id, page_tab == BottomTab::Problems);
            }
            if let Some(id) = out_id {
                pane_ui.set_visible(id, page_tab == BottomTab::Output);
            }
            if let Some(strip) = strip_id {
                pane_ui.set_visible(strip, false);
            }
            if let Some(btn) = collapse_id {
                pane_ui.set_visible(btn, false);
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

    /// Runs a Dusk command (the mode commands, and the entries of Dusk's menus). True when `id`
    /// is one of them.
    pub(super) fn dusk_run_command(&mut self, id: &str) -> bool {
        match id {
            command::TOGGLE => self.dusk_toggle(),
            command::ENTER => self.dusk_enter(),
            command::LEAVE => self.dusk_leave(),
            command::PAGE => self.dusk_toggle_page(),
            command::QUAKE => self.dusk_toggle_quake(),
            other => match other.strip_prefix("dusk.") {
                Some(name) => return self.dusk_menu_command(name),
                None => return false,
            },
        }
        true
    }

    /// An entry of Dusk's menus, by name (C# `Run(command)`).
    fn dusk_menu_command(&mut self, name: &str) -> bool {
        match name {
            "new_tab" => self.terminal_new_tab(None),
            "new_tab_with" => self.terminal_choose_shell(),
            "split_right" => self.terminal_split(SplitOrientation::Horizontal),
            "split_down" => self.terminal_split(SplitOrientation::Vertical),
            "close_pane" | "close_tab" | "close_whole_tab" => {
                if !self.terminal_kill_active() {
                    return self.terminal_run_named(name);
                }
            }
            "rename_tab" | "zoom_in" | "zoom_out" | "zoom_reset" | "focus_left" | "focus_right"
            | "focus_up" | "focus_down" => {
                if !self.terminal_run_named(name) {
                    self.set_status("That terminal command is not available here.", true);
                }
            }
            "theme_next" => self.dusk_next_theme(),
            "palette" => self.queue.push(AppAction::ToggleCommandPalette),
            "open_settings" => self.queue.push(AppAction::OpenSettings),
            "keys" | "open_keys" => self
                .queue
                .push(AppAction::RunCommand("open_shortcuts".to_owned())),
            "about" => self.set_status(
                format!(
                    "Hex {} {}, the Terminal workspace.",
                    super::shell::RELEASE_NAME,
                    super::shell::RELEASE_VERSION
                ),
                false,
            ),
            "quit" => self.queue.push(AppAction::Quit),
            _ => return false,
        }
        true
    }

    /// The theme of Hex that comes after this one in the list of the settings. The terminal takes its colours from it.
    fn dusk_next_theme(&mut self) {
        let themes = crate::theme::platform_themes();
        let now = themes.iter().position(|(key, _)| key.eq_ignore_ascii_case(self.theme.key()));
        let next = now.map_or(0, |now| (now + 1) % themes.len());
        self.preferences_select_theme(themes[next].0);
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
            self.set_status("Terminal module is disabled.", true);
            return;
        }
        self.ensure_bottom_mounted();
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
        let saved = self.dusk_mode_state.saved.take().unwrap_or_default();
        let saved_focus = self.dusk_mode_state.saved_focus.take();

        self.dock.set_bottom_maximized(saved.bottom_maximized);
        if saved.bottom_visible {
            self.bottom_tab = saved.bottom_tab;
            self.bottom_visible = true;
            self.dock.show_bottom_tab(saved.bottom_tab);
        } else {
            self.bottom_visible = false;
            self.dock.hide_bottom_panel();
        }
        self.sync_bottom_visibility();
        if saved.sidebar_visible {
            self.sidebar_view = saved.sidebar_view;
            self.sidebar_visible = true;
            self.dock.show_sidebar_view(saved.sidebar_view, false);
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
        // The status bar is written again from the editor's own state.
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
        let mut rail: Vec<WidgetId> = Vec::new();
        rail.extend(self.activity_panel);
        rail.extend(self.activity_buttons.iter().map(|(_, id)| *id));
        rail.extend(self.activity_rows.iter().copied());
        rail.extend(self.activity_extra.iter().map(|(_, id)| *id));
        for id in rail {
            self.ui.set_visible(id, !hidden);
        }
        let strip = self.bottom_tabs;
        let collapse = self.bottom_collapse;
        self.with_bottom_ui(|pane_ui| {
            if let Some(strip) = strip {
                pane_ui.set_visible(strip, !hidden);
            }
            if let Some(btn) = collapse {
                pane_ui.set_visible(btn, !hidden);
            }
        });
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
                self.dock.show_bottom_tab(BottomTab::Output);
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

    /// What Dusk's status bar says: the theme, the focused terminal's size and its folder.
    fn dusk_status(&mut self) -> DuskStatus {
        let (columns, rows) = self
            .terminal_with(|term| {
                term.active_pane().and_then(|pane| {
                    pane.emulator()
                        .map(|emu| (TerminalSource::columns(emu), TerminalSource::rows(emu)))
                })
            })
            .flatten()
            .unwrap_or((0, 0));
        let folder = self
            .terminal_with(|term| term.active_cwd())
            .flatten()
            .or_else(|| {
                self.primary_root()
                    .map(|p| p.to_string_lossy().into_owned())
            })
            .map(|cwd| {
                std::path::Path::new(&cwd)
                    .file_name()
                    .map_or(cwd.clone(), |name| name.to_string_lossy().into_owned())
            })
            .unwrap_or_default();
        DuskStatus {
            theme: look_label(self.theme.title()),
            size: size_text(columns, rows),
            folder: tab_label(&folder),
        }
    }

    /// In Dusk the status bar is Dusk's: `Solstice Dusk   175 x 51   folder` at the right end and
    /// nothing of the editor's. True when it did (the host skips its own status sync).
    pub(super) fn dusk_sync_status(&mut self) -> bool {
        if !self.dusk_mode_state.active {
            return false;
        }
        let status = self.dusk_status();
        let [theme, size, folder] = status.items();
        let slots = [
            self.status_slots.workspace,
            self.status_slots.branch,
            self.status_slots.message,
            self.status_slots.cursor,
            self.status_slots.language,
            self.status_slots.encoding,
            self.status_slots.diagnostics,
        ];
        let wanted: [String; 7] = [
            String::new(),
            String::new(),
            self.status.message.clone(),
            String::new(),
            theme.to_owned(),
            size.to_owned(),
            folder.to_owned(),
        ];
        if self.dusk_mode_state.shown_status.as_ref() == Some(&wanted) {
            return true;
        }
        if let Some(bar) = self
            .status_bar
            .and_then(|id| self.ui.get_mut::<StatusBar>(id))
        {
            for (slot, text) in slots.into_iter().zip(wanted.iter()) {
                bar.set_text(slot, text);
            }
        }
        self.dusk_mode_state.shown_status = Some(wanted);
        self.ui.request_redraw();
        true
    }
}

#[cfg(test)]
mod tests {
    use crate::bridge::AppAction;
    use crate::app::shortcut_tests::{app, with_a_file};

    #[test]
    fn next_theme_goes_through_all_themes_and_the_status_bar_names_them() {
        let (mut window, _) = with_a_file("dusk-theme");
        let hex = app(&mut window);
        hex.dusk_mode_state.active = true;
        let first = hex.theme.key().to_owned();
        let count = crate::theme::platform_themes().len();
        let mut seen = std::collections::HashSet::new();
        for _ in 0..count {
            app(&mut window).dispatch(AppAction::RunCommand("dusk.theme_next".into()));
            window.frame();
            let hex = app(&mut window);
            let title = hex.theme.title().to_owned();
            assert!(hex.dusk_status().theme.ends_with(&title), "{title}");
            assert!(seen.insert(hex.theme.key().to_owned()), "{title} came twice");
        }
        assert_eq!(app(&mut window).theme.key(), first, "it comes round");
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
        app(&mut window).dispatch(AppAction::RunCommand("dusk.open_settings".into()));
        window.frame();
        assert!(app(&mut window).dusk_mode_state.active, "the settings are a window over the terminal");
        assert!(app(&mut window).subwindows_close_settings(), "they were open");
    }

    #[test]
    fn dusk_quits_hex() {
        let (mut window, _) = with_a_file("dusk-quit");
        app(&mut window).dusk_mode_state.active = true;
        app(&mut window).dispatch(AppAction::RunCommand("dusk.quit".into()));
        window.frame();
        assert!(app(&mut window).should_quit);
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
