//! Shell integration for [`HexApp`]: the main menu bar, global shortcuts and key chords, and the
//! command palette, all wired to the real [`CommandRouter`], [`Keybindings`],
//! [`MainMenuController`] and [`PaletteController`].
//!
//! Every method here is a `pub(super)` method on `impl HexApp`, so the host in `app.rs` only has to
//! hold one [`ShellState`] (`self.shell_state`) and call the methods at the points listed in the
//! integration notes of each method. Nothing here duplicates a command handler: menu items, key
//! bindings and palette rows all resolve to an [`AppAction`] that `HexApp::dispatch` executes.
//!
//! The mounted editor stays authoritative. State that lives in the editor tab widgets (dirty flag,
//! undo/redo, selection) is read through `HexApp::with_editor`, which unmounts the slot first and
//! is followed by `HexApp::mount_active_editor`.

use std::collections::VecDeque;
use std::rc::Rc;

mod engine_pill;
mod frame;
mod modes;
mod notice_card;
mod status;
mod tabs;
mod toasts;

#[allow(unused_imports)] // for the host: the welcome page, the status bar and the pills
pub(super) use modes::WorkspaceMode;
#[allow(unused_imports)]
pub(super) use status::SurfaceStatus;
#[allow(unused_imports)]
pub(super) use status::{status_problems_text, tone_of_problems};
#[allow(unused_imports)]
pub(super) use notice_card::Words;
pub(super) use toasts::{NoticeAction, NoticeSeverity};

use horizon_input::{InputEvent, InputState, Key, Modifiers};
use horizon_ui::commands::{KeyChord, KeyStroke, MenuModel, parse_chord};
use horizon_ui::menus::MenuBar;
use horizon_ui::{Action, WidgetId};

use crate::app::engine_mode::window::{front_ui, picker_ui};
use super::HexApp;
use super::commands::{
    self, CHORD_WAIT_SECONDS, CommandContext, CommandOutcome, CommandRouter, canonical_command_id,
    is_command_available,
};
use crate::bridge::{AppAction, BottomTab, CommandDescriptor};
use crate::dock::{BOTTOM_ID, DockWorkbenchHost, SIDEBAR_ID};
use crate::extensions::{ExtensionCommandInfo, Extensions};
use crate::palette::{
    CommandSource, PaletteCommand, PaletteContext, PaletteController, PaletteOutcome,
};
use crate::settings::{Keybindings, SettingsPanel, SettingsPanelTab, THEME};
use crate::terminal::{Terminal, TerminalTabId};
use crate::theme::{EditorShows, MainMenuController, MenuState};

/// Drop from the top of the window to the top of the command palette card (`PaletteDrop = 88px`).
const PALETTE_GAP: f32 = 56.0;

/// What the text of the clipboard is wanted for. It comes a little after it was asked for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum ClipboardFor {
    #[default]
    Pasting,
    Comparing,
    Snippets,
    /// A right click in this tab of the terminal.
    Terminal(TerminalTabId),
}

/// Per-instance shell state held by `HexApp` as `shell_state`. [`Default`] is cheap and does no I/O.
#[derive(Default)]
pub(super) struct ShellState {
    router: CommandRouter,
    pub(super) menus: MainMenuController,
    pub(super) palette: PaletteController,
    last_menu_state: Option<MenuState>,
    menu_dirty: bool,
    palette_dirty: bool,
    keybindings_seeded: bool,
    /// Cached probe signature `(tab, tabs, doc_version, undo, redo, sel)` and last exact result so
    /// `shell_frame` does not swap the editor widget out and back in every idle frame.
    probe_cache: Option<(
        (Option<crate::editor::TabId>, usize, u64, bool, bool, bool),
        EditorProbe,
    )>,
    /// First stroke of a two-stroke extension shortcut and when it was pressed.
    ext_pending: Option<(KeyStroke, f64)>,
    /// Chord hint currently written into the status message.
    shown_hint: Option<String>,
    /// Missed-chord hint that must not be shown because an extension shortcut consumed the chord.
    suppressed_hint: Option<String>,
    /// The right-click menu of an editor tab.
    tabs: tabs::TabMenuState,
    /// The decorated Aero window frame.
    frame: frame::FrameState,
    /// The pressable status bar and its pickers.
    status: status::StatusState,
    /// The mode pills and the title on the top bar.
    modes: modes::ModeState,
    engine_pill: engine_pill::EnginePill,
    /// The notice cards and the history behind them.
    toasts: toasts::ToastState,
    /// What waits for the text of the clipboard, in the order it was asked for, and how much of that the desktop hasn't been asked yet.
    /// [`HexApp::shell_clipboard_text`] gets the answers.
    clipboard_for: VecDeque<ClipboardFor>,
    clipboard_to_ask: usize,
    /// What was copied with its colours, as HTML and as bare text, until the desktop takes it.
    copied_html: Option<(String, String)>,
    /// The key that started a command which goes on while it is held, and the command.
    held: Option<(Key, AppAction)>,
    /// What the keys would have started, kept instead of started while a test listens.
    #[cfg(test)]
    pub(super) heard: Option<Vec<AppAction>>,
}

/// Editor state read from the tab widgets (not valid while a tab widget is mounted in the slot).
#[derive(Debug, Clone, Copy, Default)]
struct EditorProbe {
    has_active_file: bool,
    has_active_path: bool,
    active_dirty: bool,
    has_dirty_files: bool,
    can_undo: bool,
    can_redo: bool,
    has_selection: bool,
    open_tab_count: usize,
}

/// Which input surface currently owns the keyboard.
#[derive(Debug, Clone, Copy, Default)]
struct FocusProbe {
    terminal: bool,
    editor: bool,
    find: bool,
    settings: bool,
    text: bool,
    capturing_key: bool,
}

impl HexApp {
    // ---------------------------------------------------------------------------------------
    // Menus
    // ---------------------------------------------------------------------------------------

    /// Create the real main menu bar (File/Edit/View/Go/Run/Terminal/Help) and return its widget.
    ///
    /// **Replaces** in `build_ui`: `let menu_bar = self.ui.add(commands::build_menu_bar());`
    /// with `let menu_bar = self.shell_mount_menu_bar();` (the `set_style(...)` and
    /// `self.menu_bar = Some(menu_bar)` lines stay).
    pub(super) fn shell_mount_menu_bar(&mut self) -> WidgetId {
        self.shell_seed_keybindings();
        let state = self.shell_menu_state_from(&EditorProbe::default());
        let id = self
            .shell_state
            .menus
            .mount(&mut self.ui, None, &state, &self.theme);
        self.shell_state.last_menu_state = Some(state);
        self.shell_apply_menu_shortcuts();
        id
    }

    /// Route an action emitted by the menu bar or by the editor tab's context menu. Returns `true`
    /// when the action was a menu command (already queued as an [`AppAction`]).
    ///
    /// **Replaces** the `// Menu bar command actions` block in `drain_ui_actions` with
    /// `if self.shell_route_menu_action(widget, &action) { continue; }`.
    pub(super) fn shell_route_menu_action(&mut self, widget: WidgetId, action: &Action) -> bool {
        // The status bar, the mode pills, the notice cards and the pickers are the shell's too.
        if self.shell_route_status_action(widget, action)
            || self.shell_route_mode_action(widget, action)
            || self.shell_route_toast_action(widget, action)
            || self.shell_route_picker_action(widget, action)
        {
            return true;
        }
        if self.shell_route_tab_menu_action(widget, action) {
            return true;
        }
        if self.shell_state.menus.widget_id() != Some(widget) {
            return false;
        }
        if !matches!(action, Action::Command(_)) {
            return false;
        }
        if let Some(app_action) = self.shell_state.menus.handle_action(widget, action) {
            self.queue.push(app_action);
        }
        true
    }

    /// Current menu enablement/check state; feeds the editor right-click menu (`shell/tabs.rs`) with
    /// `theme::build_editor_context_menu`.
    pub(super) fn shell_menu_state(&mut self) -> MenuState {
        let probe = self.shell_probe_editor();
        let mut state = self.shell_menu_state_from(&probe);
        // These facts only affect the editor menu, which is rebuilt when it opens.
        state.has_selection = probe.has_selection;
        state.has_symbol_navigation = self.editor.active_tab().is_some_and(|tab| {
            !tab.language_id()
                .eq_ignore_ascii_case(horizon_syntax::PLAIN_TEXT)
                || tab
                    .path()
                    .is_some_and(|path| self.tools.lsp.document_server_key(path).is_some())
        });
        state
    }

    fn shell_menu_state_from(&mut self, probe: &EditorProbe) -> MenuState {
        let term_id = self.terminal_panel;
        let has_terminal = self
            .with_bottom_ui(|ui| {
                term_id
                    .and_then(|id| ui.get::<Terminal>(id))
                    .is_some_and(|t| !t.tabs().is_empty())
            })
            .unwrap_or(false);
        let designer_active = self.designer_active();
        let notebook_active = self.notebooks_is_active();
        let covered = self.mode_covers_workbench();
        let mut state = MenuState {
            has_active_file: probe.has_active_file,
            has_active_path: probe.has_active_path,
            has_dirty_files: probe.has_dirty_files,
            has_workspace: self.primary_root().is_some(),
            can_undo: probe.can_undo && !covered,
            can_redo: probe.can_redo && !covered,
            open_tab_count: probe.open_tab_count,
            sidebar_visible: self.sidebar_visible,
            sidebar_view: self.sidebar_view,
            bottom_visible: self.bottom_visible,
            bottom_tab: self.bottom_tab,
            has_terminal,
            is_debugging: self.tools.debug.is_debugging(),
            game_running: self.engine_has_child(),
            active_theme_key: self.theme.key().to_owned(),
            code_active: probe.has_active_file && !designer_active && !notebook_active,
            designer_active,
            notebook_active,
            tests_failed: self.testing_command_available("test.run_failed"),
            tests_last_run: self.testing_command_available("test.repeat"),
            agents_ready: !self.options.no_ai,
            compact_title_bar: self.shell_compact_title_bar(),
            editor_shows: self.shell_editor_shows(),
            has_repository: self.primary_root().is_some() && {
                let vcs = self.vcs.borrow();
                vcs.active_repository().is_some() || !vcs.repositories().is_empty()
            },
            ..MenuState::default()
        };
        state.set_recent_files(&self.recent_files);
        state
    }

    /// What the editor shows beside the text, for the marks in the View menu.
    fn shell_editor_shows(&self) -> EditorShows {
        let settings = self.settings.borrow();
        EditorShows {
            word_wrap: settings.wrap_code,
            minimap: settings.minimap,
            whitespace: settings.render_whitespace == "all",
            sticky_scroll: settings.sticky_scroll,
            breadcrumbs: settings.breadcrumbs,
            column_selection: settings.column_selection,
        }
    }

    /// Show the live shortcut of every menu item from [`Keybindings`] (rebinds and the Visual
    /// Studio layer included), matching C# `DawnScene.MarkReboundKeys`.
    fn shell_apply_menu_shortcuts(&mut self) {
        let Some(bar_id) = self.shell_state.menus.widget_id() else {
            return;
        };
        let keybindings = Rc::clone(&self.keybindings);
        let keybindings = keybindings.borrow();
        let menus = &self.shell_state.menus;
        let descriptors = &self.commands;
        let Some(bar) = self.ui.get_mut::<MenuBar>(bar_id) else {
            return;
        };
        let mut index = 0;
        while let Some(menu) = bar.menu_mut(index) {
            relabel_shortcuts(menu, bar_id, menus, descriptors, &keybindings);
            index += 1;
        }
    }

    // ---------------------------------------------------------------------------------------
    // Shortcuts and chords
    // ---------------------------------------------------------------------------------------

    /// Match this frame's key presses against [`Keybindings`] (single keys, two-stroke chords such
    /// as `Ctrl+K Ctrl+S`, and extension shortcuts) and queue the resulting [`AppAction`].
    /// Focus guards keep Ctrl+Z/Ctrl+Y, typed characters, the Find bar's keys and terminal input
    /// with the focused control, and a menu, palette, modal or key-capture prompt blocks commands.
    ///
    /// **Replaces** in `Scene::update`:
    /// ```ignore
    /// if let Some(action) = commands::poll_global_shortcut(c.input) { self.queue.push(action); }
    /// ```
    /// with `self.shell_poll_shortcuts(c.input);`.
    pub(super) fn shell_poll_shortcuts(&mut self, input: &InputState) {
        let in_the_code = !self.engine_state.windows.at_work;
        if in_the_code {
            self.shell_poll_tab_menu(input);
        }
        let ctx = self.shell_command_context();

        // The overlay is modal and blocks commands, so its own toggle keys are handled here.
        if self.shell_command_palette_open()
            && let Some(stroke) = key_strokes(input).find(|stroke| is_palette_toggle(*stroke))
        {
            front_ui!(self).take_key(stroke.key);
            self.shell_close_command_palette();
            return;
        }

        // Going back in time works wherever the keyboard is: the terminal, the debug console and a
        // menu that Alt opened would otherwise keep these keys from the paused program.
        if !ctx.modal_open
            && !ctx.palette_open
            && let Some(command) = self.shell_time_travel_key(input)
        {
            self.shell_state.router.cancel_chord();
            self.shell_state.ext_pending = None;
            self.queue.push(AppAction::RunCommand(command.to_owned()));
            return;
        }

        self.shell_state.router.tick(ctx.now_seconds);
        // What neither the terminal nor its shell has a use for works from there as from a text box.
        let in_a_terminal =
            ctx.terminal_focused && !ctx.modal_open && !ctx.palette_open && !ctx.popup_open;
        let ctx = CommandContext {
            terminal_focused: ctx.terminal_focused && !in_a_terminal,
            text_focused: ctx.text_focused || in_a_terminal,
            ..ctx
        };
        if ctx.blocks_commands() {
            self.shell_state.held = None;
            self.shell_state.router.cancel_chord();
            self.shell_state.ext_pending = None;
            return;
        }

        self.shell_repeat_held(input);
        let keybindings = Rc::clone(&self.keybindings);
        let keybindings = keybindings.borrow();
        let can_pick = |id: &str| {
            is_command_available(ctx, id) && !(in_a_terminal && is_for_the_file_in_front(id))
        };
        let typing = ctx.is_typing();
        let mut extensions: Option<Vec<ExtensionCommandInfo>> = None;
        let mut fired: Option<AppAction> = None;
        let mut fired_by = None;

        for stroke in key_strokes(input) {
            if in_a_terminal
                && self.shell_state.router.pending().is_none()
                && self.shell_terminal_takes(stroke, input.modifiers)
            {
                continue;
            }
            if in_the_code && self.shell_state.router.pending().is_none() && self.vcs_merge_takes(stroke) {
                continue;
            }
            let outcome = self.shell_state.router.handle_stroke(
                stroke,
                &keybindings,
                &self.commands,
                ctx,
                &can_pick,
            );
            // The text would otherwise do something with the key as well, such as cut the line.
            if !matches!(outcome, CommandOutcome::None) {
                front_ui!(self).take_key(stroke.key);
            }
            match outcome {
                CommandOutcome::Action(action) => {
                    self.shell_state.ext_pending = None;
                    fired = Some(action);
                    fired_by = Some(stroke.key);
                    break;
                }
                // The second key of a chord can come in the same frame.
                CommandOutcome::Consumed | CommandOutcome::ChordPending { .. } => {
                    self.shell_state.ext_pending = None;
                }
                CommandOutcome::ChordMissed {
                    first,
                    second,
                    hint,
                } => {
                    let exts = extensions.get_or_insert_with(|| self.extensions.commands());
                    if let Some(action) = match_extension(exts, first, Some(second)) {
                        self.shell_state.suppressed_hint = Some(hint);
                        fired = Some(action);
                    }
                    break;
                }
                CommandOutcome::None => {
                    if stroke == KeyStroke::new(Key::F1, false, false, false) {
                        front_ui!(self).take_key(stroke.key);
                        fired = Some(AppAction::ToggleCommandPalette);
                        break;
                    }
                    // Plain characters belong to the focused input, never to extension shortcuts. Extensions
                    // work on the file, so in a box none of their shortcuts are meant.
                    let in_a_box = ctx.find_bar_focused || ctx.text_focused;
                    if in_a_box || typing && !stroke.control && !stroke.alt && !stroke.raw_control {
                        self.shell_state.ext_pending = None;
                        continue;
                    }
                    let exts = extensions.get_or_insert_with(|| self.extensions.commands());
                    if exts.is_empty() {
                        continue;
                    }
                    if let Some((first, at)) = self.shell_state.ext_pending.take()
                        && ctx.now_seconds - at <= CHORD_WAIT_SECONDS
                        && let Some(action) = match_extension(exts, first, Some(stroke))
                    {
                        front_ui!(self).take_key(stroke.key);
                        fired = Some(action);
                        break;
                    }
                    if let Some(action) = match_extension(exts, stroke, None) {
                        front_ui!(self).take_key(stroke.key);
                        fired = Some(action);
                        break;
                    }
                    if extension_chord_starts(exts, stroke) {
                        front_ui!(self).take_key(stroke.key);
                        self.shell_state.ext_pending = Some((stroke, ctx.now_seconds));
                    }
                }
            }
        }
        drop(keybindings);

        if let Some(mut action) = fired {
            if let Some(key) = fired_by {
                self.nav_walk_tabs_began(&action, key, input.modifiers);
            }
            self.shell_state.held = fired_by
                .filter(|_| goes_on_while_held(&action))
                .map(|key| (key, action.clone()));
            if matches!(&action, AppAction::RunCommand(id) if id == "preview.toggle")
                && let Some(command) = self.tools_f7_command()
            {
                action = AppAction::RunCommand(command.to_owned());
            }
            #[cfg(test)]
            if let Some(heard) = &mut self.shell_state.heard {
                heard.push(action);
                return;
            }
            self.queue.push(action);
        }
    }

    /// Starts the command of a held key again for every repeat the system sends.
    fn shell_repeat_held(&mut self, input: &InputState) {
        for event in input.events() {
            let InputEvent::Key { key, down, repeat } = event.event else {
                continue;
            };
            let Some((held, action)) = &self.shell_state.held else {
                return;
            };
            if down && repeat && key == *held {
                let action = action.clone();
                #[cfg(test)]
                if let Some(heard) = &mut self.shell_state.heard {
                    heard.push(action);
                    continue;
                }
                self.queue.push(action);
            } else if !repeat {
                // Let go, or something else is pressed, a modifier too.
                self.shell_state.held = None;
            }
        }
    }

    /// The time-travel command whose key was pressed this frame while a program is debugged, with
    /// the keys the user gave them. A command without a key is never returned.
    fn shell_time_travel_key(&self, input: &InputState) -> Option<&'static str> {
        if !self.tools.debug.is_debugging() {
            return None;
        }
        let keybindings = self.keybindings.borrow();
        [
            ("debug.step_back", "Alt+F10"),
            ("debug.reverse_continue", "Alt+F5"),
        ]
        .into_iter()
        .find_map(|(id, default)| {
            let chord = parse_chord(keybindings.shortcut_of(id).unwrap_or(default))?;
            let pressed =
                chord.second.is_none() && key_strokes(input).any(|stroke| stroke == chord.first);
            pressed.then_some(id)
        })
    }

    /// Whether a key in the terminal is for the terminal: one of its own shortcuts or one of the shell.
    fn shell_terminal_takes(&mut self, stroke: KeyStroke, held: Modifiers) -> bool {
        let mac = cfg!(target_os = "macos");
        if belongs_to_the_shell(stroke, mac) {
            return true;
        }
        self.terminal_with(|terminal| terminal.match_shortcut(stroke.key, held).is_some())
            .unwrap_or(false)
    }

    /// Live focus and workbench state for the router (mirrors C# `DawnScene.Keys.cs`).
    pub(super) fn shell_command_context(&mut self) -> CommandContext {
        let in_the_code = !self.engine_state.windows.at_work;
        let focus = if in_the_code {
            self.shell_probe_focus()
        } else {
            FocusProbe { text: front_ui!(self).wants_text_input(), ..FocusProbe::default() }
        };
        let find_bar_focused = focus.find;
        // The keyboard is mostly in a box of the dialog, not in the dialog itself.
        let ui = front_ui!(self);
        let mut around = std::iter::successors(ui.focused(), |id| ui.parent(*id));
        let modal_open = focus.capturing_key || around.any(|id| ui.is_modal(id));
        CommandContext {
            modal_open,
            palette_open: self.nav_picker_open()
                || self.shell_command_palette_open()
                || in_the_code && self.shell_picker_open(),
            popup_open: in_the_code && (self.shell_state.menus.is_open(&self.ui) || self.shell_tab_menu_open()),
            terminal_focused: focus.terminal,
            editor_focused: focus.editor,
            find_bar_focused,
            settings_focused: focus.settings,
            designer_active: self.designer_active(),
            text_focused: focus.text,
            // The merge editor lies over the file, which its keys for saving and searching don't mean.
            has_active_document: !self.editor.is_empty() && !self.vcs_merge_visible(),
            has_folder: self.read_workspace_folders(|folders| !folders.is_empty()).unwrap_or(false),
            is_debugging: self.tools.debug.is_debugging(),
            game_running: self.engine_has_child(),
            engine_active: self.engine_has_keys(),
            notebook_active: self.notebooks_is_active(),
            ai_editing: self.ai_edit_busy(),
            has_results: self.nav_has_results(),
            macro_ready: self.dawn_macro_can_replay(),
            now_seconds: self.started_at.elapsed().as_secs_f64(),
        }
    }

    fn shell_probe_focus(&mut self) -> FocusProbe {
        let mut probe = FocusProbe::default();
        let Some(wb_id) = self.workbench_host else {
            return probe;
        };
        let top_focus = self.ui.focused();
        let (settings_id, search_id, vcs_id, terminal_id, slot_id) = (
            self.settings_panel,
            self.search_panel,
            self.vcs_panel,
            self.terminal_panel,
            self.editor_slot,
        );
        let sidebar_visible = self.sidebar_visible;
        let terminal_shown = self.bottom_visible && self.bottom_tab == BottomTab::Terminal;
        let Some(wb) = self.ui.get_mut::<DockWorkbenchHost>(wb_id) else {
            return probe;
        };
        // Not the dock's own focused pane: that stays when the keyboard is in the document.
        match wb.keyboard_pane().as_deref() {
            Some(pane) if pane == SIDEBAR_ID => {
                if sidebar_visible {
                    let pane_ui = wb.dock_host.ensure_pane_ui(SIDEBAR_ID);
                    if let Some(focused) = pane_ui.focused() {
                        probe.settings = settings_id == Some(focused);
                        probe.text = [settings_id, search_id, vcs_id].contains(&Some(focused))
                            || pane_ui.wants_text_input();
                        probe.capturing_key = settings_id
                            .and_then(|id| pane_ui.get::<SettingsPanel>(id))
                            .is_some_and(SettingsPanel::is_capturing_key);
                    }
                }
            }
            Some(pane) if pane == BOTTOM_ID => {
                if terminal_shown {
                    let pane_ui = wb.dock_host.ensure_pane_ui(BOTTOM_ID);
                    // The terminal widget owns the keyboard while it is the focused widget of its
                    // pane; a text field elsewhere in the pane (rename, filter) also keeps keys.
                    probe.terminal =
                        pane_ui.focused().is_some() && pane_ui.focused() == terminal_id;
                    probe.text = !probe.terminal && pane_ui.wants_text_input();
                }
            }
            _ => {
                if top_focus == Some(wb_id)
                    && let Some(center) = wb.center_ui_mut()
                {
                    probe.editor = slot_id.is_some() && center.focused() == slot_id;
                    probe.text = !probe.editor && center.wants_text_input();
                    probe.find = probe.editor
                        && slot_id
                            .and_then(|id| center.get::<horizon_ui::editor::CodeEditor>(id))
                            .is_some_and(horizon_ui::editor::CodeEditor::is_find_focused);
                    probe.editor &= !probe.find;
                }
            }
        }
        // A top-level text field, prompt or dialog input (welcome page, rename box, ...) that
        // holds the keyboard keeps plain keys and Ctrl+Z/Ctrl+Y. The workbench takes text for what is
        // in it, which was looked at above.
        if top_focus != Some(wb_id) && self.ui.wants_text_input() {
            probe.text = true;
        }
        probe
    }

    /// Put the chord prefix (`Ctrl+K …`) or a missed-chord notice into the status message.
    fn shell_sync_chord_hint(&mut self) {
        let hint = self
            .shell_state
            .router
            .hint_text()
            .filter(|text| self.shell_state.suppressed_hint.as_deref() != Some(*text))
            .map(str::to_owned);
        if self.shell_state.router.hint_text().is_none() {
            self.shell_state.suppressed_hint = None;
        }
        if hint == self.shell_state.shown_hint {
            return;
        }
        match (&self.shell_state.shown_hint, &hint) {
            (_, Some(text)) => {
                self.status.message = text.clone();
                self.status.message_is_error = text.ends_with("does nothing here");
            }
            (Some(old), None) => {
                if self.status.message == *old {
                    self.status.message.clear();
                    self.status.message_is_error = false;
                }
            }
            (None, None) => {}
        }
        self.shell_state.shown_hint = hint;
    }

    /// Seed the key registry with the catalog's defaults once per app lifetime; preferences owns
    /// the seeding.
    fn shell_seed_keybindings(&mut self) {
        if self.shell_state.keybindings_seeded {
            return;
        }
        self.shell_state.keybindings_seeded = true;
        self.preferences_seed_keybindings();
    }

    /// Allocation-free check whether `last_menu_state` still matches the live workbench state.
    /// Avoids cloning `recent_files` and `active_theme_key` on every 240 Hz frame while idle.
    fn shell_menu_state_matches(&mut self, probe: &EditorProbe) -> bool {
        let Some(prev) = self.shell_state.last_menu_state.as_ref() else {
            return false;
        };
        if prev.has_active_file != probe.has_active_file
            || prev.has_active_path != probe.has_active_path
            || prev.has_dirty_files != probe.has_dirty_files
            || prev.can_undo != probe.can_undo
            || prev.can_redo != probe.can_redo
            || prev.open_tab_count != probe.open_tab_count
            || prev.sidebar_visible != self.sidebar_visible
            || prev.sidebar_view != self.sidebar_view
            || prev.bottom_visible != self.bottom_visible
            || prev.bottom_tab != self.bottom_tab
            || prev.is_debugging != self.tools.debug.is_debugging()
            || prev.game_running != self.engine_has_child()
            || prev.active_theme_key != self.theme.key()
            || prev.compact_title_bar != self.shell_compact_title_bar()
            || prev.editor_shows != self.shell_editor_shows()
            || prev.agents_ready != !self.options.no_ai
            || prev.recent_files.as_slice() != self.recent_files.entries()
        {
            return false;
        }
        let has_workspace = self.primary_root().is_some();
        if prev.has_workspace != has_workspace {
            return false;
        }
        let designer_active = self.designer_active();
        let notebook_active = self.notebooks_is_active();
        let code_active = probe.has_active_file && !designer_active && !notebook_active;
        if prev.designer_active != designer_active
            || prev.notebook_active != notebook_active
            || prev.code_active != code_active
            || prev.tests_failed != self.testing_command_available("test.run_failed")
            || prev.tests_last_run != self.testing_command_available("test.repeat")
        {
            return false;
        }
        let has_repository = has_workspace && {
            let vcs = self.vcs.borrow();
            vcs.active_repository().is_some() || !vcs.repositories().is_empty()
        };
        if prev.has_repository != has_repository {
            return false;
        }
        let prev_has_terminal = prev.has_terminal;
        let term_id = self.terminal_panel;
        let has_terminal = self
            .with_bottom_ui(|ui| {
                term_id
                    .and_then(|id| ui.get::<Terminal>(id))
                    .is_some_and(|t| !t.tabs().is_empty())
            })
            .unwrap_or(false);
        prev_has_terminal == has_terminal
    }

    // ---------------------------------------------------------------------------------------
    // Per-frame sync
    // ---------------------------------------------------------------------------------------

    pub(super) fn shell_sync_dock_panels(&mut self) {
        let animated = self.dock_animations_ready
            && !self.dusk_active()
            && self.shell_workspace_mode() != WorkspaceMode::Dusk;
        if let Some(wb) = self
            .workbench_host
            .and_then(|id| self.ui.get_mut::<DockWorkbenchHost>(id))
        {
            self.dock.sync_workbench_host_with_animation(wb, animated);
            if wb.dock_host.any_pane_animating() {
                self.ui.request_smooth();
                self.ui.request_redraw();
            }
        }
    }

    /// Keep the menu enablement/checkmarks, the live shortcut labels, the chord hint and an open
    /// palette in step with the workbench.
    ///
    /// **Add** to `Scene::update`, right after `self.sync_status_bar();`.
    pub(super) fn shell_frame(&mut self, dt: f32, pointer: glam::Vec2) {
        self.shell_dress_frame();
        self.shell_sync_chrome(dt);
        self.shell_arm_status_bar();
        self.shell_sync_toasts(pointer);
        let menu_open = self.shell_state.menus.is_open(&self.ui);
        if !menu_open {
            let probe = self.shell_probe_editor();
            if self.shell_state.menu_dirty || !self.shell_menu_state_matches(&probe) {
                let state = self.shell_menu_state_from(&probe);
                self.shell_state
                    .menus
                    .sync_state(&mut self.ui, &state, &self.theme);
                self.shell_apply_menu_shortcuts();
                self.shell_state.last_menu_state = Some(state);
                self.shell_state.menu_dirty = false;
            }
        }
        self.shell_sync_chord_hint();
        if self.shell_state.palette_dirty && self.shell_state.palette.is_open() {
            self.shell_state.palette_dirty = false;
            self.shell_refresh_palette_sources();
            let ctx = self.shell_palette_context();
            self.shell_state.palette.refresh_open(picker_ui!(self), &ctx);
        }
    }

    /// Clears any half-typed chord or extension chord and forces a full menu bar refresh after
    /// switching workspace modes (e.g. Dusk -> Dawn).
    pub(super) fn shell_reset_input_after_mode_switch(&mut self) {
        self.shell_state.router.cancel_chord();
        self.shell_state.ext_pending = None;
        self.shell_state.shown_hint = None;
        self.shell_state.suppressed_hint = None;
        self.shell_state.menu_dirty = true;
        self.shell_state.palette_dirty = true;
    }

    /// Opens a Command Palette picker listing all shipped color themes (`preferences.color_theme`).
    fn shell_open_theme_picker(&mut self) {
        let active_key = self.theme.key().to_owned();
        let rows: Vec<PaletteCommand> = crate::theme::platform_themes()
            .into_iter()
            .map(|(key, title)| {
                let label = if key.eq_ignore_ascii_case(&active_key) {
                    format!("{title}  (current)")
                } else {
                    title.to_owned()
                };
                let mut cmd = PaletteCommand::new(
                    format!("theme.set:{key}"),
                    label,
                    AppAction::RunCommand(format!("theme.set:{key}")),
                );
                cmd.icon = "color-mode".to_owned();
                cmd
            })
            .collect();
        self.shell_open_picker_rows("Color Theme", "Select a color theme...", rows);
    }

    /// Opens a Command Palette picker listing built-in and saved Look/Material presets
    /// (`preferences.look`).
    fn shell_open_look_picker(&mut self) {
        let (active_preset, presets) = {
            let s = self.settings.borrow();
            (
                s.preset.clone(),
                crate::settings::appearance::all_presets(&s, cfg!(windows)),
            )
        };
        let rows: Vec<PaletteCommand> = presets
            .into_iter()
            .map(|preset| {
                let name = preset.name;
                let label = if name.eq_ignore_ascii_case(&active_preset) {
                    format!("{name}  (current)")
                } else {
                    name.clone()
                };
                let mut cmd = PaletteCommand::new(
                    format!("appearance.preset:{name}"),
                    label,
                    AppAction::RunCommand(format!("appearance.preset:{name}")),
                );
                cmd.icon = "sparkle".to_owned();
                cmd
            })
            .collect();
        self.shell_open_picker_rows("Appearance Preset", "Select a visual preset...", rows);
    }

    /// Call after a key binding or the extension set changed (`preferences_on_keybindings_changed`
    /// does): relabels the menu shortcuts and rebuilds the palette's shortcut column.
    pub(super) fn shell_on_keybindings_changed(&mut self) {
        self.shell_state.menu_dirty = true;
        self.shell_state.palette_dirty = true;
    }

    /// Call after the workbench theme changed and `Theme::apply_to_ui` ran: restyles the menu bar
    /// and the welcome page and refreshes the menus, the palette and the layout.
    pub(super) fn shell_on_theme_changed(&mut self) {
        self.shell_state
            .menus
            .apply_theme(&mut self.ui, &self.theme);
        self.welcome
            .set_plain_mode(&mut self.ui, false, &self.theme);
        self.welcome
            .set_recent_files(&mut self.ui, &self.recent_files, &self.theme);
        // The two calls above return early when the page and the list are the same as before, which
        // is every live theme switch, so the page is painted in the new colours here.
        self.welcome.apply_theme(&mut self.ui, &self.theme);
        self.chrome_welcome_dirty();
        self.shell_state.menu_dirty = true;
        self.shell_state.palette_dirty = true;
        self.layout_dirty = true;
    }

    /// `View > Theme > <name>` arrives as `RunCommand("theme.set:<key>")`; preferences owns the pick.
    fn shell_select_theme(&mut self, key: &str) {
        self.preferences_select_theme(key);
    }

    // ---------------------------------------------------------------------------------------
    // Command palette
    // ---------------------------------------------------------------------------------------

    /// Whether the command palette overlay is open.
    pub(super) fn shell_command_palette_open(&self) -> bool {
        self.shell_state.palette.is_open() && self.list_is_here()
    }

    /// The window that has the palette is gone, and the palette with it.
    pub(super) fn shell_forget_palette(&mut self) {
        self.shell_state.palette.forget();
    }

    /// The palette doesn't wait for its card to fade.
    pub(super) fn shell_palette_is_gone(&mut self) {
        self.shell_state.palette.close_at_once(picker_ui!(self));
    }

    /// Open the palette, or close it when it is already open.
    ///
    /// **Replaces** the `AppAction::ToggleCommandPalette` arm of `dispatch` with
    /// `self.shell_toggle_command_palette()`, and the `PaletteMode::Commands` branch of
    /// `open_palette` is no longer reached.
    pub(super) fn shell_toggle_command_palette(&mut self) {
        if self.shell_command_palette_open() {
            self.shell_close_command_palette();
        } else {
            self.shell_open_command_palette("");
        }
    }

    /// Open the command palette pre-filled with `initial_query` (for example `"> "` style prefixes
    /// or a typed expression for the Spotlight calculator).
    pub(super) fn shell_open_command_palette(&mut self, initial_query: &str) {
        self.nav_close_picker();
        self.shell_close_picker();
        self.list_opens_here();
        self.shell_state.menus.dismiss(&mut self.ui, &self.theme);
        self.shell_refresh_palette_sources();
        let ctx = self.shell_palette_context();
        let top = self.shell_frame_insets().top + PALETTE_GAP;
        let palette = &mut self.shell_state.palette;
        palette.set_top_offset(top);
        let widget = palette.open_with_query(picker_ui!(self), &ctx, initial_query);
        // In front of the bars and the breadcrumbs, like the other pickers.
        picker_ui!(self).set_z(widget, super::navigation::PICKER_Z);
        self.shell_state.palette_dirty = false;
    }

    /// Close the palette overlay (restores the previously focused widget). **Call** at the start of
    /// `open_palette` so Quick Open / Go to Symbol / Go to Line never stack on top of it.
    pub(super) fn shell_close_command_palette(&mut self) {
        self.shell_state.palette.close(picker_ui!(self));
    }

    /// Route an action emitted by the palette overlay. Returns `true` when `widget` is the palette
    /// (its action is consumed; a chosen command is queued as the real [`AppAction`]).
    ///
    /// **Add** to `drain_ui_actions` before the existing `// Command palette overlay` block:
    /// `if self.shell_route_palette_action(widget, &action) { continue; }`.
    pub(super) fn shell_route_palette_action(&mut self, widget: WidgetId, action: &Action) -> bool {
        if !self.engine_state.windows.at_work && self.shell_route_picker_action(widget, action) {
            return true;
        }
        if !self.list_is_here() || self.shell_state.palette.widget_id() != Some(widget) {
            return false;
        }
        match self
            .shell_state
            .palette
            .handle_ui_action(picker_ui!(self), widget, action)
        {
            Some(PaletteOutcome::Executed { action, .. }) => self.queue.push(action),
            Some(PaletteOutcome::Copied { text }) => {
                self.set_status(format!("Copied {text}"), false);
            }
            Some(PaletteOutcome::Dismissed) | None => {}
        }
        true
    }

    /// Recently used palette commands as JSON, for the host to persist.
    pub(super) fn shell_palette_recents_json(&self) -> String {
        self.shell_state.palette.export_recents_json()
    }

    /// Restore recently used palette commands saved by [`Self::shell_palette_recents_json`].
    pub(super) fn shell_restore_palette_recents(&mut self, raw: &str) {
        self.shell_state.palette.import_recents_json(raw);
    }

    /// Rebuild the palette's command sources from the live app: the catalog and Tools commands
    /// with the current key bindings, enabled extension commands and the terminal's commands.
    pub(super) fn shell_refresh_palette_sources(&mut self) {
        self.shell_seed_keybindings();
        let mut descriptors: Vec<CommandDescriptor> = self.commands.clone();
        for tool_command in self.tools.commands() {
            if descriptors.iter().all(|c| c.id != tool_command.id) {
                descriptors.push(tool_command);
            }
        }
        let known = descriptors;
        let descriptors: Vec<_> = known.iter().filter(|command| self.shell_command_applies(command.id)).cloned().collect();
        let shortcuts: Vec<String> = {
            let keybindings = self.keybindings.borrow();
            commands::palette_choices_with_keybindings(&descriptors, &keybindings)
                .into_iter()
                .map(|choice| choice.keys)
                .collect()
        };
        // The commands of the extensions and the contributed views that apply to this file.
        let extension_commands = self.extension_palette_commands();
        self.mount_active_editor();
        let menu_state = self.shell_menu_state();
        let mut offered = self.shell_state.menus.palette_commands(&menu_state);
        offered.retain(|row| !known.iter().any(|known| commands::is_same_command(known, &row.action)));
        for row in &mut offered {
            if let Some(live) = commands::shortcut_for_command_id(&row.id, &self.keybindings.borrow()) {
                row.shortcut = live.to_owned();
            }
        }
        self.shell_state.palette.set_source_commands(CommandSource::Menu, offered);
        self.shell_register_notification_commands();
        let terminal_id = self.terminal_panel;
        let terminal_commands = self
            .with_bottom_ui(|ui| {
                terminal_id
                    .and_then(|id| ui.get::<Terminal>(id))
                    .map(|t| PaletteCommand::from_terminal_commands(t.commands().all()))
            })
            .flatten()
            .unwrap_or_default();

        let palette = &mut self.shell_state.palette;
        palette.set_apply_standard_when(true);
        palette.set_static_commands_with_shortcuts(&descriptors, &shortcuts);
        palette.set_extension_commands(&extension_commands);
        palette.set_source_commands(CommandSource::Terminal, terminal_commands);
    }

    /// Whether the palette names a command that is only good for what is open now, a cell of a notebook for example.
    fn shell_command_applies(&self, id: &str) -> bool {
        match id.split('.').next() {
            Some("notebook" | "table") => self.notebooks_command_available(id),
            Some("multibuffer") => self.multibuffer_command_available(id),
            _ => true,
        }
    }

    /// Selected context for the palette: workspace, active document and its dirty flag, open
    /// tabs, selection, visible panels and the current problem counts.
    fn shell_palette_context(&mut self) -> PaletteContext {
        let probe = self.shell_probe_editor();
        let mut ctx = PaletteContext::from_snapshot(&self.snapshot())
            .with_active_dirty(probe.active_dirty)
            .with_selection(probe.has_selection)
            .with_diagnostics(self.status.errors, self.status.warnings);
        ctx.has_active_file = probe.has_active_file;
        ctx.open_tab_count = probe.open_tab_count;
        ctx
    }

    // ---------------------------------------------------------------------------------------
    // Shell-owned RunCommand ids
    // ---------------------------------------------------------------------------------------

    /// Execute the `RunCommand` ids the shell owns: `theme.set:<key>` (View > Theme),
    /// `terminal:<name>` (terminal commands from the palette), `settings.keybindings` /
    /// `open_shortcuts` (Keyboard Shortcuts page), `settings.appearance`. `run.start` is the Tools host's (real F5 run/debug).
    /// Returns `false` for every other id.
    ///
    /// **Add** as the first statement of the `AppAction::RunCommand(cmd)` arm of `dispatch`:
    /// `if self.shell_run_command(&cmd) { return; }`.
    pub(super) fn shell_run_command(&mut self, command: &str) -> bool {
        if let Some(key) = command.strip_prefix("theme.set:") {
            self.shell_select_theme(key);
            return true;
        }
        if let Some(name) = command.strip_prefix("terminal:") {
            self.shell_run_terminal_command(name);
            return true;
        }
        if self.shell_run_status_command(command) {
            return true;
        }
        if let Some(index) = command
            .strip_prefix("notifications.said:")
            .and_then(|n| n.parse::<usize>().ok())
        {
            self.shell_say_notice_again(index);
            return true;
        }
        match command {
            "preferences.color_theme" => {
                self.shell_open_theme_picker();
                true
            }
            "preferences.look" => {
                self.shell_open_look_picker();
                true
            }
            "notifications.show" => {
                self.shell_open_notification_history();
                true
            }
            "notifications.accept" => {
                self.shell_accept_notice();
                true
            }
            "notifications.close_all" => {
                self.shell_close_notices();
                true
            }
            "file.copy_path" | "file.copy_relative_path" | "file.reveal" => {
                self.shell_run_path_command(command);
                true
            }
            "edit.copy" | "edit.cut" => {
                self.shell_copy_or_cut_selection(command == "edit.cut");
                true
            }
            "edit.paste" => {
                self.shell_ask_clipboard(ClipboardFor::Pasting);
                true
            }
            // The Test menu is the Test Explorer's. The test task has a command of its own, `tasks.run_test_task`.
            other if other.starts_with("test.") => self.testing_run_command(other),
            other if other.starts_with("agents.") => {
                self.set_status("That needs a module this build does not have yet.", false);
                true
            }
            _ => self.shell_run_settings_command(command),
        }
    }

    /// The settings pages the shell opens: `settings.keybindings` / `open_shortcuts` for the
    /// Keyboard Shortcuts tab, and `settings.appearance` for the theme section of Preferences.
    fn shell_run_settings_command(&mut self, command: &str) -> bool {
        match command {
            "settings.keybindings" | "open_shortcuts" => {
                self.shell_open_settings_at(SettingsPanelTab::KeyboardShortcuts, None);
                true
            }
            "settings.appearance" => {
                self.shell_open_settings_at(SettingsPanelTab::Preferences, Some(THEME));
                true
            }
            _ => false,
        }
    }

    /// Opens the Settings window on `tab`, scrolled to `section` when one is given. A search left
    /// over from the last visit is cleared first, because it could be hiding that section.
    pub(super) fn shell_open_settings_at(&mut self, tab: SettingsPanelTab, section: Option<&str>) {
        self.subwindows_open_settings();
        let Some(id) = self.subwindows_settings_widget() else {
            return;
        };
        if let Some(panel) = self.ui.get_mut::<SettingsPanel>(id) {
            panel.set_tab(tab);
            if let Some(section) = section {
                let page = panel.settings_page_mut();
                page.set_search("");
                page.go_to(section);
            }
        }
        self.ui.set_keyboard_focus(Some(id));
        self.ui.request_redraw();
    }

    /// Copy (or cut) the selection of the active editor onto the clipboard.
    fn shell_copy_or_cut_selection(&mut self, cut: bool) {
        let text = self.with_editor(|ed| {
            if cut {
                ed.cut_selection()
            } else {
                ed.copy_selection()
            }
        });
        self.mount_active_editor();
        if let Some(text) = text {
            self.tools_state.pending_clipboard = Some(text);
        }
    }

    /// Copies what [`Self::shell_copy_or_cut_selection`] does, with the colours of the code for programs that take them.
    pub(super) fn shell_copy_with_colors(&mut self) {
        let theme = self.ui.theme;
        let copied = self.with_editor(|ed| {
            let text = ed.copy_selection()?;
            Some((ed.active_widget()?.html_to_copy(&theme), text))
        });
        self.mount_active_editor();
        self.shell_state.copied_html = copied;
    }

    /// The HTML and the text that were copied with their colours since the last call.
    pub(super) fn shell_take_copied_html(&mut self) -> Option<(String, String)> {
        self.shell_state.copied_html.take()
    }

    /// How often the desktop is to be asked for the text of the clipboard since the last call. **Call** once a frame in
    /// `Scene::update`, and hand the text to [`Self::shell_clipboard_text`] from
    /// `Scene::desktop_event` (`DesktopEvent::ClipboardText(Ok(text))`).
    pub(super) fn shell_take_clipboard_requests(&mut self) -> usize {
        std::mem::take(&mut self.shell_state.clipboard_to_ask)
    }

    pub(super) fn shell_ask_clipboard(&mut self, what_for: ClipboardFor) {
        self.shell_state.clipboard_for.push_back(what_for);
        self.shell_state.clipboard_to_ask += 1;
    }

    /// Asks for the text of the clipboard to compare it with the one on screen.
    pub(super) fn shell_compare_clipboard(&mut self) {
        self.shell_ask_clipboard(ClipboardFor::Comparing);
    }

    /// The text of the clipboard as the desktop answered, empty when it holds none.
    pub(super) fn shell_clipboard_text(&mut self, text: &str) {
        match self.shell_state.clipboard_for.pop_front().unwrap_or_default() {
            ClipboardFor::Comparing if text.is_empty() => self.set_status("The clipboard holds no text to compare.", true),
            ClipboardFor::Comparing => self.compare_with_clipboard(text),
            ClipboardFor::Snippets => self.snippets_take_clipboard(text),
            ClipboardFor::Terminal(tab) => self.terminal_paste(tab, text),
            ClipboardFor::Pasting if text.is_empty() => {}
            ClipboardFor::Pasting => self.shell_paste_text(text),
        }
    }

    /// Inserts a text at the caret of the active editor.
    fn shell_paste_text(&mut self, text: &str) {
        if self.editor.is_empty() {
            return;
        }
        self.with_editor(|ed| ed.paste_text(text));
        self.mount_active_editor();
    }

    fn shell_run_terminal_command(&mut self, name: &str) {
        self.dispatch(AppAction::ShowBottomTab(BottomTab::Terminal));
        let terminal_id = self.terminal_panel;
        let ran = self
            .with_bottom_ui(|ui| {
                terminal_id
                    .and_then(|id| ui.get_mut::<Terminal>(id))
                    .map(|t| t.commands_mut().run(name))
            })
            .flatten()
            .unwrap_or(false);
        if !ran {
            self.set_status(format!("Terminal command '{name}' is not available"), true);
        }
    }

    // ---------------------------------------------------------------------------------------
    // Editor probe
    // ---------------------------------------------------------------------------------------

    /// Drops the cached editor probe after tabs change or save.
    pub(super) fn shell_invalidate_probe(&mut self) {
        self.shell_state.probe_cache = None;
    }

    /// Read editor state straight from the mounted slot when unchanged, avoiding a per-frame
    /// `swap_tab_widget` unmount/remount cycle while idle. Falls back to `with_editor` whenever
    /// tab count, document version, undo/redo, or selection changes.
    fn shell_probe_editor(&mut self) -> EditorProbe {
        let open_tab_count = self.editor.tabs().len();
        let mounted = self.mounted_tab;
        if let Some(tab_id) = mounted
            && self
                .editor
                .active_tab()
                .is_some_and(|t| t.id() == tab_id && !t.is_diff())
        {
            let slot_id = self.editor_slot;
            let live = self
                .read_center_ui(|center_ui| {
                    let w = slot_id
                        .and_then(|id| center_ui.get::<horizon_ui::editor::CodeEditor>(id))?;
                    let doc = w.document();
                    Some((
                        doc.version(),
                        doc.can_undo(),
                        doc.can_redo(),
                        doc.has_selection(),
                    ))
                })
                .flatten();
            if let Some((version, can_undo, can_redo, has_selection)) = live {
                let key = (
                    mounted,
                    open_tab_count,
                    version,
                    can_undo,
                    can_redo,
                    has_selection,
                );
                if let Some((prev_key, probe)) = self.shell_state.probe_cache
                    && prev_key == key
                {
                    return probe;
                }
                let probe = self.with_editor(|ed| {
                    let tab = ed.active_tab();
                    EditorProbe {
                        has_active_file: tab.is_some(),
                        has_active_path: tab.is_some_and(|t| t.path().is_some()),
                        active_dirty: tab.is_some_and(|t| t.is_dirty()),
                        has_dirty_files: ed.has_dirty_tabs(),
                        can_undo: ed.can_undo(),
                        can_redo: ed.can_redo(),
                        has_selection: ed.has_selection(),
                        open_tab_count: ed.tabs().len(),
                    }
                });
                self.mount_active_editor();
                self.shell_state.probe_cache = Some((key, probe));
                return probe;
            }
        }
        let probe = self.with_editor(|ed| {
            let tab = ed.active_tab();
            EditorProbe {
                has_active_file: tab.is_some(),
                has_active_path: tab.is_some_and(|t| t.path().is_some()),
                active_dirty: tab.is_some_and(|t| t.is_dirty()),
                has_dirty_files: ed.has_dirty_tabs(),
                can_undo: ed.can_undo(),
                can_redo: ed.can_redo(),
                has_selection: ed.has_selection(),
                open_tab_count: ed.tabs().len(),
            }
        });
        self.mount_active_editor();
        self.shell_state.probe_cache = None;
        probe
    }
}

// -------------------------------------------------------------------------------------------
// Free helpers
// -------------------------------------------------------------------------------------------

/// Non-repeating, non-modifier key presses of this frame as strokes.
/// Whether the shell or the programs in a terminal have a use for a key, `mac` as on macOS, where all
/// of theirs are without Command. Elsewhere they share Control with Hex: the letters and what moves
/// the caret are theirs, except `Ctrl+P`, which does there what the arrow up does.
pub(super) fn belongs_to_the_shell(stroke: KeyStroke, mac: bool) -> bool {
    if stroke.raw_control || !stroke.control {
        return true;
    }
    if mac {
        return false;
    }
    if stroke.alt {
        return true;
    }
    let free = matches!(
        stroke.key,
        Key::P
            | Key::Number0
            | Key::Number1
            | Key::Number2
            | Key::Number3
            | Key::Number4
            | Key::Number5
            | Key::Number6
            | Key::Number7
            | Key::Number8
            | Key::Number9
            | Key::Comma
            | Key::Period
            | Key::Semicolon
            | Key::Equal
            | Key::Minus
            | Key::Tab
    );
    let letter = (Key::A as usize..=Key::Z as usize).contains(&(stroke.key as usize));
    !(free || stroke.shift && letter)
}

/// What works on the file in front, which somebody in a terminal does not look at. Closing it instead
/// of the terminal would be the worst of them.
fn is_for_the_file_in_front(command: &str) -> bool {
    matches!(
        canonical_command_id(command),
        "file.close_tab" | "file.revert" | "edit.find_in_file" | "edit.replace_in_file"
    )
}

fn key_strokes(input: &InputState) -> impl Iterator<Item = KeyStroke> + '_ {
    input.events().iter().filter_map(|ev| {
        let InputEvent::Key {
            key,
            down: true,
            repeat: false,
        } = ev.event
        else {
            return None;
        };
        if key.is_modifier() {
            return None;
        }
        Some(KeyStroke::pressed(key, ev.modifiers))
    })
}

/// Commands that take one step and are held to take many. Everything else starts once per press.
fn goes_on_while_held(action: &AppAction) -> bool {
    const STEPS: &[&str] = &[
        "dawn.next_problem",
        "dawn.prev_problem",
        "edit.add_caret_above",
        "edit.add_caret_below",
        "edit.add_next_occurrence",
        "edit.skip_occurrence",
        "edit.undo_caret",
        "edit.redo_caret",
        "edit.grow_selection",
        "edit.shrink_selection",
        "edit.copy_line_down",
        "edit.copy_line_up",
        "edit.delete_line",
        "edit.delete_word_backward",
        "edit.previous_subword",
        "edit.next_subword",
        "edit.select_previous_subword",
        "edit.select_next_subword",
        "edit.delete_previous_subword",
        "edit.delete_next_subword",
        "edit.delete_word_forward",
        "edit.duplicate_line",
        "edit.expand_selection",
        "edit.indent",
        "edit.join_lines",
        "edit.move_line_down",
        "edit.move_line_up",
        "edit.open_line_above",
        "edit.open_line_below",
        "edit.outdent",
        "places.back",
        "places.forward",
    ];
    match action {
        AppAction::NextTab | AppAction::PrevTab => true,
        AppAction::RunCommand(id) => STEPS.contains(&id.as_str()),
        _ => false,
    }
}

/// `Ctrl+Shift+P` or `F1`: the keys that toggle the palette.
fn is_palette_toggle(stroke: KeyStroke) -> bool {
    (stroke.key == Key::P && stroke.control && stroke.shift && !stroke.alt)
        || (stroke.key == Key::F1 && !stroke.control && !stroke.shift && !stroke.alt)
}

/// Action of the extension command whose shortcut is exactly `first` (then `second`).
fn match_extension(
    commands: &[ExtensionCommandInfo],
    first: KeyStroke,
    second: Option<KeyStroke>,
) -> Option<AppAction> {
    let target = KeyChord { first, second };
    commands
        .iter()
        .find(|cmd| cmd.shortcut.as_deref().and_then(parse_chord) == Some(target))
        .map(|cmd| AppAction::RunCommand(Extensions::command_action_id(cmd)))
}

/// Whether any extension shortcut is a two-stroke chord starting with `first`.
fn extension_chord_starts(commands: &[ExtensionCommandInfo], first: KeyStroke) -> bool {
    commands.iter().any(|cmd| {
        cmd.shortcut
            .as_deref()
            .and_then(parse_chord)
            .is_some_and(|chord| chord.first == first && chord.second.is_some())
    })
}

/// Rewrite each menu item's shortcut from the live binding of the catalog command it runs.
fn relabel_shortcuts(
    menu: &mut MenuModel,
    bar_id: WidgetId,
    menus: &MainMenuController,
    descriptors: &[CommandDescriptor],
    keybindings: &Keybindings,
) {
    for item in &mut menu.items {
        if let Some(submenu) = item.submenu.as_mut() {
            relabel_shortcuts(submenu, bar_id, menus, descriptors, keybindings);
            continue;
        }
        let Some(menu_id) = item.id else {
            continue;
        };
        let Some(action) = menus.handle_action(bar_id, &Action::Command(menu_id)) else {
            continue;
        };
        let live = descriptors
            .iter()
            .filter(|desc| desc.action == action)
            .find_map(|desc| keybindings.shortcut_of(desc.id));
        if let Some(shortcut) = live {
            item.shortcut = shortcut.to_owned();
        }
    }
}
