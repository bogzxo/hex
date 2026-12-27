//! The right-click menu of an editor tab (C# `DawnScene.ShowTabMenu`): a real Horizon
//! [`ContextMenu`] opened where the pointer is over a tab of the center strip, whose entries run
//! through the existing dispatch, so closing still asks before unsaved work is dropped.

use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;

use glam::{Vec2, vec2};
use horizon_core::{Origin, Rect};
use horizon_graphics::Font;
use horizon_input::{Event, InputEvent, InputState, Key, MouseButton, Phase};
use horizon_layout::Style;
use horizon_text::TextPosition;
use horizon_ui::commands::MenuModel;
use horizon_ui::editor::CodeEditor;
use horizon_ui::menus::MenuBar;
use horizon_ui::{Action, EventCtx, Paint, Widget, WidgetId};

use super::super::HexApp;
use crate::bridge::{AppAction, SidebarView};
use crate::dock::DockWorkbenchHost;
use crate::editor::{SideBySideDiff, TabId, TabSummary};
use crate::theme::{
    TabMenuAction, TabMenuFacts, build_comparison_menu, build_editor_context_menu, build_tab_context_menu,
};

/// In front of everything the main `Ui` holds, like a popup.
const MENU_Z: i32 = 60;

/// Pointer-anchored host for Horizon's shared popup painter and menu interaction.
struct ContextMenu {
    bar: MenuBar,
    anchor: Rect,
}

impl ContextMenu {
    fn new(model: MenuModel) -> Self {
        let mut bar = MenuBar::new();
        bar.add_menu(model);
        Self {
            bar,
            anchor: Rect::ZERO,
        }
    }

    fn set_menu(&mut self, model: MenuModel) {
        self.bar = Self::new(model).bar;
    }

    fn open_at(&mut self, point: Vec2, font: &Font) {
        // The hidden title bounds place the popup's top edge at the context click.
        self.anchor = Rect::new(point.x, point.y - 28.0, 40.0, 28.0);
        self.bar.prepare_measure(font);
        self.bar.open_menu(0);
    }

    /// Beneath `place`, or above it where there is no room.
    fn open_beside(&mut self, place: Rect, font: &Font) {
        self.anchor = Rect::new(place.x, place.y, 40.0, place.height);
        self.bar.prepare_measure(font);
        self.bar.open_menu(0);
    }

    fn is_open(&self) -> bool {
        self.bar.is_open()
    }

    fn close(&mut self) {
        self.bar = MenuBar::new();
    }
}

impl Widget for ContextMenu {
    fn measure(&self, _font: &Font, _available: Vec2) -> Vec2 {
        Vec2::ONE
    }

    fn focusable(&self) -> bool {
        true
    }

    fn paint(&self, _ctx: &mut Paint<'_>) {}

    fn overlay_bounds(&self, _bounds: Rect, viewport: Rect) -> Option<Rect> {
        self.bar.overlay_bounds(self.anchor, viewport)
    }

    fn overlay_hit_bounds(&self, _bounds: Rect, viewport: Rect) -> Option<Rect> {
        self.bar.overlay_hit_bounds(self.anchor, viewport)
    }

    fn tick(&mut self, ctx: &mut EventCtx, dt: f32) {
        let original = std::mem::replace(&mut ctx.bounds, self.anchor);
        self.bar.tick(ctx, dt);
        ctx.bounds = original;
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        if !self.is_open()
            || matches!(&event.event, InputEvent::Pointer(pointer)
            if pointer.button == MouseButton::Right)
        {
            return;
        }
        let original = std::mem::replace(&mut ctx.bounds, self.anchor);
        if let InputEvent::MouseMotion(point) = &event.event {
            let mut moved = event.clone();
            moved.event = InputEvent::moved(*point);
            self.bar.event(ctx, &moved);
        } else {
            self.bar.event(ctx, event);
        }
        ctx.bounds = original;
    }

    fn paint_overlay(&self, ctx: &mut Paint<'_>) {
        let original = std::mem::replace(&mut ctx.bounds, self.anchor);
        self.bar.paint_overlay(ctx);
        ctx.bounds = original;
    }
}

/// Per-instance tab menu state held in [`super::ShellState`]. [`Default`] is cheap and does no I/O.
#[derive(Default)]
pub(super) struct TabMenuState {
    widget: Option<WidgetId>,
    actions: HashMap<u64, TabMenuAction>,
    /// The tab the open menu is for, by identity: its index can move while the menu is up. The group is the one whose
    /// row it was opened in.
    target: Option<(usize, TabId)>,
    /// The editor's own right-click menu (Go to Definition, Undo, Find ...).
    editor_widget: Option<WidgetId>,
    editor_actions: HashMap<u64, AppAction>,
    /// The menu is the one of the terminal, which has the keyboard again afterwards.
    of_terminal: bool,
}

impl HexApp {
    /// Whether the tab menu is up.
    pub(in crate::app) fn shell_tab_menu_open(&self) -> bool {
        let tabs = &self.shell_state.tabs;
        [tabs.widget, tabs.editor_widget]
            .into_iter()
            .flatten()
            .filter_map(|id| self.ui.get::<ContextMenu>(id))
            .any(ContextMenu::is_open)
    }

    /// Opens, closes and dismisses the tab menu from this frame's pointer and key events; call it
    /// before `update_ui`. A right press on a tab of the center strip opens the menu there; a press
    /// outside the menu, or `Escape`, dismisses it. Called by [`HexApp::shell_poll_shortcuts`].
    pub(super) fn shell_poll_tab_menu(&mut self, input: &InputState) {
        let open = self.shell_tab_menu_open();
        if !open && !input.events().iter().any(is_right_press) {
            return;
        }
        let tabs = &self.shell_state.tabs;
        let menu_rects: Vec<_> = [tabs.widget, tabs.editor_widget]
            .into_iter()
            .flatten()
            .filter(|_| open)
            .filter_map(|id| self.ui.overlay_rect(id))
            .collect();
        for event in input.events() {
            match &event.event {
                // A menu with the keyboard takes the key itself. Closed here, whoever has the keyboard next would get it too.
                InputEvent::Key {
                    key: Key::Escape,
                    down: true,
                    ..
                } if self.shell_tab_menu_open() && !self.shell_tab_menu_has_keys() => self.shell_close_tab_menu(),
                InputEvent::Pointer(p) if p.phase == Phase::Down => {
                    // The engine hands the pointer over in the units the UI is laid out in.
                    let at = p.position;
                    let inside = menu_rects.iter().any(|rect| rect.contains(at));
                    if inside {
                        continue;
                    }
                    self.shell_close_tab_menu();
                    // A view that lies over the workbench, like a scene, has menus of its own.
                    let seen = self.workbench_host.is_some() && self.ui.hit_test(at) == self.workbench_host;
                    if p.button == MouseButton::Right && self.shell_open_engine_menu_at(at) {
                        continue;
                    }
                    if p.button == MouseButton::Right && seen && !self.shell_open_tab_menu_at(at) {
                        self.shell_open_editor_menu_at(at);
                    }
                }
                _ => {}
            }
        }
    }

    fn shell_tab_menu_has_keys(&self) -> bool {
        let tabs = &self.shell_state.tabs;
        self.ui.focused().is_some_and(|id| [tabs.widget, tabs.editor_widget].contains(&Some(id)))
    }

    /// Gives the keyboard back once a menu has closed on a key of its own. Call it after `update_ui`.
    pub(in crate::app) fn shell_leave_closed_menu(&mut self) {
        if self.shell_tab_menu_has_keys() && !self.shell_tab_menu_open() {
            self.shell_close_tab_menu();
        }
    }

    /// Dismisses the tab menu without running anything.
    pub(super) fn shell_close_tab_menu(&mut self) {
        let ids = [
            self.shell_state.tabs.widget,
            self.shell_state.tabs.editor_widget,
        ];
        for id in ids.into_iter().flatten() {
            if let Some(menu) = self.ui.get_mut::<ContextMenu>(id) {
                menu.close();
            }
            self.shell_menu_gives_keys_back(id);
        }
        self.shell_state.tabs.target = None;
    }

    /// The text has the keyboard after a menu of the text or of its tabs, and the terminal after one of its own.
    fn shell_menu_gives_keys_back(&mut self, menu: WidgetId) {
        if self.ui.focused() == Some(menu) {
            self.ui.set_focus(None);
            let tabs = &self.shell_state.tabs;
            if tabs.of_terminal && tabs.editor_widget == Some(menu) {
                self.terminal_take_keyboard();
            } else {
                self.focus_center();
            }
        }
    }

    /// Opens the tab menu for the tab under `at`; nothing happens where there is none, or while a
    /// modal dialog or the command palette has the keyboard.
    /// Returns `true` when `at` is on a tab (whether or not the menu could open), so the caller
    /// does not offer the editor's menu there.
    fn shell_open_tab_menu_at(&mut self, at: Vec2) -> bool {
        let Some((group, id)) = self.documents_tab_at(at) else {
            return false;
        };
        let ctx = self.shell_command_context();
        if ctx.modal_open || ctx.palette_open {
            return true;
        }
        let summaries = self.with_editor(|ed| ed.tab_summaries());
        self.mount_active_editor();
        let Some(tab) = summaries.iter().find(|tab| tab.id == id) else {
            return true;
        };
        let row = self.editor.tabs_of_group(group);
        // A split has two groups, and a file that both show can't go anywhere else.
        let can_open_to_side = self.editor.shown_in_group(1 - group) != Some(id)
            && self.editor.tab(tab.index).is_some_and(crate::editor::EditorTab::can_split);
        let facts = TabMenuFacts {
            pinned: tab.pinned,
            preview: tab.preview,
            has_path: tab.path.is_some(),
            can_open_to_side,
            has_others: row.len() > 1,
            has_right: row.last().is_some_and(|last| *last != tab.index),
            has_saved: summaries.iter().any(|s| !s.dirty && !s.pinned),
        };
        let keybindings = Rc::clone(&self.keybindings);
        let keybindings = keybindings.borrow();
        let (model, actions) = build_tab_context_menu(facts, &|id| {
            keybindings.shortcut_of(id).unwrap_or_default().to_owned()
        });
        drop(keybindings);

        // Whatever else was up (the menu bar's popup) gives way.
        self.shell_state.menus.dismiss(&mut self.ui, &self.theme);
        let widget = self.shell_tab_menu_widget(&model, false);
        let font = self.ui.font.clone();
        if let Some(menu) = self.ui.get_mut::<ContextMenu>(widget) {
            menu.set_menu(model);
            menu.open_at(at, &font);
        }
        self.ui.set_focus(Some(widget));
        self.shell_state.tabs.actions = actions;
        self.shell_state.tabs.target = Some((group, id));
        true
    }

    /// Whether code is what is seen at `at`, rather than a page, a picture or a layout in its place.
    fn shell_code_at(&mut self, at: Vec2) -> bool {
        let host = self.workbench_host.and_then(|id| self.ui.get_mut::<DockWorkbenchHost>(id));
        let Some(center) = host.and_then(DockWorkbenchHost::center_ui_mut) else {
            return false;
        };
        center.hit_test(at).is_some_and(|id| {
            center.get::<CodeEditor>(id).is_some() || center.get::<SideBySideDiff>(id).is_some()
        })
    }

    /// Opens the editor's right-click menu where the pointer is over the code of an open file
    /// (C# editor context menu), populated from the live [`MenuState`].
    fn shell_open_editor_menu_at(&mut self, at: Vec2) {
        if self.editor.is_empty() || !self.shell_code_at(at) {
            return;
        }
        let ctx = self.shell_command_context();
        if ctx.modal_open || ctx.palette_open {
            return;
        }
        let is_diff = self.documents_with_shown_diff(|_| ()).is_some();
        let (model, actions) = if is_diff {
            let Some(facts) = self.documents_right_click_in_diff(at) else { return };
            build_comparison_menu(&facts)
        } else if let Some(menu) = self.stop_menu_at(at) {
            menu
        } else {
            self.shell_place_caret_for_right_click(at);
            let state = self.shell_menu_state();
            self.mount_active_editor();
            build_editor_context_menu(&state)
        };
        self.shell_open_menu_at(at, model, actions);
    }

    /// Opens a menu of the terminal, which gets the keyboard back when it closes.
    pub(in crate::app) fn shell_open_terminal_menu_at(
        &mut self,
        at: Vec2,
        model: MenuModel,
        actions: HashMap<u64, AppAction>,
    ) {
        self.shell_open_menu_at(at, model, actions);
        self.shell_state.tabs.of_terminal = true;
    }

    pub(super) fn shell_open_menu_at(&mut self, at: Vec2, model: MenuModel, actions: HashMap<u64, AppAction>) {
        self.shell_state.menus.dismiss(&mut self.ui, &self.theme);
        let id = self.shell_tab_menu_widget(&model, true);
        let font = self.ui.font.clone();
        if let Some(menu) = self.ui.get_mut::<ContextMenu>(id) {
            menu.set_menu(model);
            menu.open_at(at, &font);
        }
        self.ui.set_focus(Some(id));
        self.shell_state.tabs.editor_actions = actions;
        self.shell_state.tabs.of_terminal = false;
    }

    /// Opens a menu of the code beneath its line with the caret, the first entry lit.
    pub(in crate::app) fn shell_open_menu_at_caret(
        &mut self,
        model: MenuModel,
        actions: HashMap<u64, AppAction>,
    ) {
        let caret = self.read_active_editor(|_, code| code.place_of(code.document().caret()));
        // The caret is out of view: at the top of the code.
        let place = caret.flatten().or_else(|| {
            let host = self.ui.get::<DockWorkbenchHost>(self.workbench_host?)?;
            let code = host.center_rects().1;
            Some(Rect::new(code.x + code.width * 0.5, code.y, 1.0, 1.0))
        });
        let Some(place) = place else { return };
        self.shell_state.menus.dismiss(&mut self.ui, &self.theme);
        let id = self.shell_tab_menu_widget(&model, true);
        let font = self.ui.font.clone();
        if let Some(menu) = self.ui.get_mut::<ContextMenu>(id) {
            menu.set_menu(model);
            menu.open_beside(place, &font);
        }
        self.ui.set_focus(Some(id));
        self.shell_state.tabs.editor_actions = actions;
    }

    /// A right click outside what is selected puts the caret there first, one inside leaves the
    /// selection alone (C# `HexCodeEditing.ShowCodeMenu`), so Cut, Copy and the rest act on what
    /// the menu was opened on.
    fn shell_place_caret_for_right_click(&mut self, at: Vec2) {
        let Some(clicked) = self.shell_editor_text_position(at) else {
            return;
        };
        self.with_editor(|ed| {
            let Some(widget) = ed.active_widget_mut() else {
                return;
            };
            let doc = widget.document_mut();
            let key = |p: TextPosition| (p.line, p.column);
            let inside = doc.has_selection()
                && key(doc.selection_start()) <= key(clicked)
                && key(clicked) <= key(doc.selection_end());
            if !inside {
                let target = doc.clamp(clicked);
                doc.move_to(target, false);
            }
        });
        self.mount_active_editor();
    }

    /// The text position of the mounted editor under `at` (UI units), `None` off the code. The
    /// widget has to be in its slot, so ask before `with_editor` unmounts it.
    fn shell_editor_text_position(&mut self, at: Vec2) -> Option<TextPosition> {
        let wb_id = self.workbench_host?;
        let slot = self.editor_slot?;
        let wb = self.ui.get_mut::<DockWorkbenchHost>(wb_id)?;
        let center = wb.center_ui_mut()?;
        center.get::<CodeEditor>(slot)?.text_position_at(at)
    }

    /// The menu's widget, made the first time one is wanted: a point in the corner whose popup is
    /// the whole of it.
    fn shell_tab_menu_widget(
        &mut self,
        model: &horizon_ui::commands::MenuModel,
        editor: bool,
    ) -> WidgetId {
        let slot = if editor {
            self.shell_state.tabs.editor_widget
        } else {
            self.shell_state.tabs.widget
        };
        if let Some(id) = slot.filter(|id| self.ui.get::<ContextMenu>(*id).is_some()) {
            return id;
        }
        let id = self.ui.add(ContextMenu::new(model.clone()));
        self.ui.set_z(id, MENU_Z);
        self.ui.set_style(
            id,
            Style {
                anchor: Origin::TopLeft,
                pivot: Some(Origin::TopLeft),
                size: vec2(1.0, 1.0),
                min: vec2(1.0, 1.0),
                max: vec2(1.0, 1.0),
                ..Style::default()
            },
        );
        if editor {
            self.shell_state.tabs.editor_widget = Some(id);
        } else {
            self.shell_state.tabs.widget = Some(id);
        }
        id
    }

    /// Runs the entry picked from the tab menu. Returns `true` when `widget` is the tab menu (its
    /// action is consumed).
    ///
    /// **Called by** [`HexApp::shell_route_menu_action`], so `drain_ui_actions` needs no new hook.
    pub(super) fn shell_route_tab_menu_action(
        &mut self,
        widget: WidgetId,
        action: &Action,
    ) -> bool {
        if self.shell_state.tabs.editor_widget == Some(widget) {
            if let Action::Command(id) = action {
                let picked = self.shell_state.tabs.editor_actions.get(id).cloned();
                self.shell_menu_gives_keys_back(widget);
                if let Some(picked) = picked {
                    self.queue.push(picked);
                }
            }
            return true;
        }
        if self.shell_state.tabs.widget != Some(widget) {
            return false;
        }
        let Action::Command(id) = action else {
            return true;
        };
        let picked = self.shell_state.tabs.actions.get(id).copied();
        let target = self.shell_state.tabs.target.take();
        self.shell_menu_gives_keys_back(widget);
        if let (Some(picked), Some((group, target))) = (picked, target) {
            self.shell_run_tab_action(group, target, picked);
        }
        true
    }

    /// Where the tab with `id` is now, if it is still open.
    fn shell_tab_index(summaries: &[TabSummary], id: TabId) -> Option<usize> {
        summaries.iter().position(|s| s.id == id)
    }

    fn shell_run_tab_action(&mut self, group: usize, target: TabId, action: TabMenuAction) {
        let (summaries, _) = self.with_editor(|ed| (ed.tab_summaries(), ed.active_index()));
        self.mount_active_editor();
        let Some(index) = Self::shell_tab_index(&summaries, target) else {
            self.set_status("That tab is no longer open.", true);
            return;
        };
        match action {
            TabMenuAction::Close => self.documents_close_in(group, target),
            // The commands work from the active tab, so the tab the menu was for becomes it first.
            TabMenuAction::CloseOthers => {
                self.documents_show_in(group, target);
                self.queue
                    .push(AppAction::RunCommand("documents.close_others".to_owned()));
            }
            TabMenuAction::CloseRight => {
                self.documents_show_in(group, target);
                self.queue
                    .push(AppAction::RunCommand("documents.close_right".to_owned()));
            }
            TabMenuAction::CloseAll => self
                .queue
                .push(AppAction::RunCommand("documents.close_all".to_owned())),
            TabMenuAction::CloseSaved => self.documents_close_saved(),
            TabMenuAction::KeepOpen => self.keep_tab(Some(target)),
            TabMenuAction::TogglePin => self.shell_toggle_tab_pin(index),
            // The side is the other one than where the tab is.
            TabMenuAction::OpenToSide if self.editor.is_split() && group != self.editor.group_in_use() => {
                self.documents_show_in(1 - group, target);
            }
            TabMenuAction::OpenToSide => self.documents_open_to_side(index),
            TabMenuAction::CopyPath => {
                if let Some(path) = summaries[index].path.as_deref() {
                    self.shell_copy_to_clipboard(path.display().to_string(), "Copied the path.");
                }
            }
            TabMenuAction::CopyRelativePath => {
                if let Some(path) = summaries[index].path.as_deref() {
                    let relative = self.shell_relative_path(path);
                    self.shell_copy_to_clipboard(relative, "Copied the relative path.");
                }
            }
            TabMenuAction::Reveal => {
                if let Some(path) = summaries[index].path.clone() {
                    self.shell_reveal_in_explorer(&path);
                }
            }
        }
    }

    /// Pins the tab at `index`, or unpins it, whichever it is not, without making it the active
    /// tab (the C# `PinTab`).
    fn shell_toggle_tab_pin(&mut self, index: usize) {
        let pinned = self.with_editor(|ed| {
            let now = ed.tab(index)?.is_pinned();
            ed.pin_tab(index, !now).then_some(!now)
        });
        self.mount_active_editor();
        self.tabs_dirty = true;
        match pinned {
            Some(true) => self.set_status("Pinned tab.", false),
            Some(false) => self.set_status("Unpinned tab.", false),
            None => {}
        }
    }

    /// `file.copy_path`, `file.copy_relative_path` and `file.reveal` of the File menu: the tab menu's
    /// entries, for the active file.
    pub(super) fn shell_run_path_command(&mut self, command: &str) {
        let path = self.with_editor(|ed| {
            ed.active_tab()
                .and_then(|tab| tab.path().map(Path::to_path_buf))
        });
        self.mount_active_editor();
        let Some(path) = path else {
            self.set_status("This file is not saved yet, it has no path.", true);
            return;
        };
        match command {
            "file.copy_path" => {
                self.shell_copy_to_clipboard(path.display().to_string(), "Copied the path.");
            }
            "file.copy_relative_path" => {
                let relative = self.shell_relative_path(&path);
                self.shell_copy_to_clipboard(relative, "Copied the relative path.");
            }
            _ => self.shell_reveal_in_explorer(&path),
        }
    }

    fn shell_copy_to_clipboard(&mut self, text: String, said: &str) {
        self.tools_state.pending_clipboard = Some(text);
        self.set_status(said, false);
    }

    /// `path` from the workspace folder it is in, or whole when it is in none.
    fn shell_relative_path(&self, path: &Path) -> String {
        self.primary_root()
            .as_deref()
            .and_then(|root| path.strip_prefix(root).ok())
            .map_or_else(
                || path.display().to_string(),
                |relative| relative.display().to_string(),
            )
    }

    /// Shows a file in the explorer, its folders opened up to it.
    fn shell_reveal_in_explorer(&mut self, path: &Path) {
        self.queue
            .push(AppAction::RevealSidebarView(SidebarView::Explorer));
        if !self.workspace_reveal_path(path) {
            self.set_status("That file is not in the workspace.", true);
        }
    }
}

/// A press of the right button.
fn is_right_press(event: &horizon_input::Event) -> bool {
    matches!(&event.event, InputEvent::Pointer(p)
        if p.phase == Phase::Down && p.button == MouseButton::Right)
}
