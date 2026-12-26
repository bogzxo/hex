//! Retained hosting widget binding document widgets and tool-panel views into
//! a real [`horizon_ui::dock_widget::DockHost`] and center [`TabStripView`].
//!
//! Wires Horizon's `DockExternalZone` / `begin_external_pane_drag` /
//! `update_external_pane_drag` / `end_external_pane_drag` /
//! `cancel_external_pane_drag` directly into the Hex workbench layout, with
//! duplicate-drag guards, `Escape` / capture-loss / focus-loss cancellation,
//! tab tear-off gestures, and caret-focus retention across tab moves.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;

use horizon_core::{Origin, Rect, Vec2};
use horizon_docking::{DockDropTarget, DockExternalZone, DockSide};
use horizon_graphics::Font;
use horizon_input::{Event, InputEvent, InputState, Key, Modifiers, MouseButton, Phase};
use horizon_layout::{Fill, Style};
use horizon_ui::dock_widget::DockHost;
use horizon_ui::editor::CodeEditor;
use horizon_ui::lists::TabStripView;
use horizon_ui::{Action, Cursor, EventCtx, Paint, Theme, Ui, Widget, WidgetId};

use crate::editor::{SPLIT_GAP, SideBySideDiff};

use super::layout::FocusRegion;

/// Default height of the center document tab strip in logical pixels (`ThemeMetrics::TAB_STRIP_H`).
pub const CENTER_TAB_BAR_HEIGHT: f32 = horizon_ui::theme::ThemeMetrics::TAB_STRIP_H;

/// Room before the first editor tab (the tab row is not flush against the sidebar divider).
const TAB_LEFT_INSET: f32 = 6.0;

/// The part of the tab row the tab strip itself uses: inset on the left and clear of the
/// trailing toolbar buttons (`Split`, `Run`, `Config`).
fn strip_rect(tab_rect: Rect, trailing_reserve: f32) -> Rect {
    Rect::new(
        tab_rect.x + TAB_LEFT_INSET,
        tab_rect.y,
        (tab_rect.width - TAB_LEFT_INSET - trailing_reserve.max(0.0)).max(0.0),
        tab_rect.height,
    )
}

/// External dock zone id for splitting into the left half of the editor area.
pub const ZONE_EDITOR_LEFT: &str = "hex.editor.left";
/// External dock zone id for splitting into the right half of the editor area.
pub const ZONE_EDITOR_RIGHT: &str = "hex.editor.right";
/// External dock zone id for dropping file proxies or panes onto the terminal panel.
pub const ZONE_TERMINAL: &str = "hex.terminal";
/// External dock zone id for dropping file proxies or panes onto the agents panel.
pub const ZONE_AGENTS: &str = "hex.agents";

/// Vertical drag distance outside the center tab strip before tab tear-off begins.
const TAB_TEAR_THRESHOLD_PX: f32 = 8.0;

/// Most routed widget actions kept between two [`DockWorkbenchHost::drain_routed_actions`] calls;
/// the oldest are dropped past this (counted by [`DockWorkbenchHost::dropped_routed_actions`]).
const MAX_ROUTED_ACTIONS: usize = 1024;

/// Where the tabs of the second editor group are.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum SecondRow {
    /// There is one group.
    #[default]
    None,
    /// Beside the first row, this far from the left edge of the center.
    Beside(f32),
    /// Over the lower editor, this far below the first row.
    Below(f32),
}

/// The tabs of one editor group.
struct TabRow {
    ui: RefCell<Ui>,
    widget: WidgetId,
    input: InputState,
}

impl TabRow {
    fn new(strip: TabStripView, theme: Option<Theme>, scales: Option<(f32, f32)>) -> Self {
        let mut ui = Ui::new();
        if let Some(theme) = theme {
            ui.set_theme(theme);
        }
        if let Some((ui_scale, display_scale)) = scales {
            ui.set_scales(ui_scale, display_scale);
        }
        let widget = ui.add(strip);
        left_align_tabs(&mut ui, widget);
        Self { ui: RefCell::new(ui), widget, input: InputState::default() }
    }

    fn view(&mut self) -> Option<&mut TabStripView> {
        self.ui.get_mut().get_mut::<TabStripView>(self.widget)
    }
}

/// Which nested [`Ui`] raised a [`RoutedAction`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActionOrigin {
    /// A widget inside the [`Ui`] of the tool pane with this id.
    Pane(String),
    /// A widget inside the center document [`Ui`] (the editor, the welcome view, ...).
    Center,
}

/// An action raised by a widget of a nested [`Ui`], with the id of that widget *inside that Ui* and
/// the pane it came from, delivered once and in the order it was raised.
#[derive(Debug, Clone, PartialEq)]
pub struct RoutedAction {
    /// The nested Ui (and for a pane, which pane) that raised it.
    pub origin: ActionOrigin,
    /// The widget that raised it, in the id space of that nested Ui (not the shell's).
    pub widget: WidgetId,
    /// What it raised.
    pub action: Action,
}

/// Where keys go inside the workbench.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KbRegion {
    /// Nobody has chosen: a focused tool pane first, else the center document.
    Auto,
    /// The user last put the caret in the center document.
    Center,
    /// The user (or a command) last focused a tool pane.
    Pane,
}

/// The nested [`Ui`] that has the keyboard right now.
#[derive(Debug, Clone, PartialEq, Eq)]
enum KeyTarget {
    Pane(String),
    Center,
    None,
}

/// What [`DockWorkbenchHost::route_keyboard`] decided for a key / text event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeyRoute {
    /// A nested Ui took it; the event is consumed.
    Handled,
    /// No nested Ui owns the keyboard: the dock host gets it as before.
    ToDock,
    /// The nested Ui would not take it (Tab at the end of its stops, a key with nobody to type to):
    /// not consumed, so the parent [`Ui`] walks its own focus order / shortcuts.
    Parent,
}

/// Explicit pointer-capture owner latched on `Phase::Down` and cleared on `Phase::Up | Phase::Cancel`
/// so drags (especially dock splitters dragged outward over the editor) never lose `Move` events.
#[derive(Debug, Clone, PartialEq, Eq)]
enum CaptureOwner {
    None,
    DockChrome,
    TabStrip(usize),
    Center(String),
    Fullscreen,
}

/// The nested UI that owns a middle-button gesture, including after a click latches it.
#[derive(Clone)]
enum MiddleCapture {
    Center,
    Pane(String),
}

/// The queue behind exclusive routing: where nested widget actions wait for the shell, once.
#[derive(Debug, Default)]
struct ActionRouter {
    exclusive: bool,
    routed: VecDeque<RoutedAction>,
    dropped: usize,
}

impl ActionRouter {
    fn push(&mut self, origin: ActionOrigin, widget: WidgetId, action: Action) {
        if self.routed.len() >= MAX_ROUTED_ACTIONS {
            self.routed.pop_front();
            self.dropped += 1;
        }
        self.routed.push_back(RoutedAction {
            origin,
            widget,
            action,
        });
    }
}

/// Small hosting widget that composes:
/// - a real [`DockHost`] for side/bottom/floating tool panels and the center editor slot,
/// - a retained [`TabStripView`] anchored to the top of the center editor slot, and
/// - an embedded [`Ui`] hosting the active document/editor widget tree inside the center slot.
///
/// Tool panel contents attach directly to `dock_host` (`ensure_pane_ui`, `set_pane_painter`,
/// or `set_pane_event_handler`). Events emitted by the tab bar and center editor UI are
/// drained through [`Self::drain_tab_actions`] and [`Self::drain_center_actions`] without
/// coupling `Dock` to `HexApp`.
pub struct DockWorkbenchHost {
    /// Underlying Horizon dock host widget owning tool panels, splitters, and pop-outs.
    pub dock_host: DockHost,
    pub(super) dock_layout_revision: Option<(u64, bool)>,
    /// Height of the center tab bar when tabs are shown.
    pub tab_bar_height: f32,
    /// Whether the center tab bar is visible.
    pub show_tab_bar: bool,
    /// Whether clicking or moving a tab preserves the center editor's keyboard caret focus.
    pub preserve_center_focus: bool,
    /// Width reserved at the right end of the center tab bar for trailing toolbar actions
    /// (`Split`, `Run`, `Config`) so editor tabs clip cleanly before them.
    pub tab_trailing_reserve: f32,
    /// When set (e.g. Dusk full-window terminal mode), the named pane's nested `Ui` is laid out,
    /// painted, ticked, and receives input across 100% of this host's bounds instead of splitting
    /// space with the center slot.
    pub fullscreen_pane: Option<String>,
    fullscreen_input: InputState,
    theme: Option<Theme>,
    scales: Option<(f32, f32)>,
    last_bounds: Rect,
    last_editor_body: Rect,
    last_modifiers: Modifiers,
    center_ui: RefCell<Option<Ui>>,
    center_editor: Option<WidgetId>,
    center_wrap_hint_active: Cell<bool>,
    center_input: InputState,
    retained_center_focus: Option<WidgetId>,
    rows: [TabRow; 2],
    second_row: SecondRow,
    /// The row of the group with the keyboard, and the one that has the pointer.
    front_row: usize,
    held_row: usize,
    /// Where a tab that is dragged would go.
    drop_mark: Option<Rect>,
    center_captured: bool,
    tabs_captured: bool,
    capture_owner: CaptureOwner,
    external_drag_active: bool,
    /// The tab under the pointer when the button went down, by its id, since the row moves its tabs meanwhile.
    tab_press: Option<(String, Vec2)>,
    tab_clicks: super::TabClickTracker,
    /// The closable tab a middle-button press began on; the release on the same tab closes it.
    middle_press: Option<usize>,
    middle_capture: Option<MiddleCapture>,
    /// Escape was pressed in this frame, so what is cancelled in it is taken back and not only ended.
    takes_back: Cell<bool>,
    tab_drag_active: bool,
    pending_tab_actions: VecDeque<(usize, Action)>,
    pending_center_actions: VecDeque<(WidgetId, Action)>,
    router: ActionRouter,
    kb_region: KbRegion,
    last_focused_pane: Option<String>,
    /// See [`Self::pressed_in`].
    pressed_pane: Option<String>,
    tab_taken: bool,
}

impl Default for DockWorkbenchHost {
    fn default() -> Self {
        Self::new(
            DockHost::new(),
            TabStripView::from_labels(std::iter::empty::<&str>()),
        )
    }
}

/// What the center tab strip says in the words the app (and [`super::Dock::handle_tab_action`])
/// listen for: a tab closed from the keyboard is the same as one closed by its cross or a middle
/// click, `close:{index}`.
fn normalize_tab_action(action: Action) -> Action {
    match action {
        Action::Custom(raw) => match raw.strip_prefix("tab-closed:") {
            Some(index) => Action::Custom(format!("close:{index}")),
            None => Action::Custom(raw),
        },
        other => other,
    }
}

/// The tab row fills the bar from its left edge (C# `DawnScene.Tabs`: tabs start at the editor
/// column's left edge, never centred in the bar).
fn left_align_tabs(ui: &mut Ui, id: WidgetId) {
    ui.set_style(
        id,
        Style {
            anchor: Origin::TopLeft,
            pivot: Some(Origin::TopLeft),
            fill: Fill::Both,
            ..Style::default()
        },
    );
}

impl DockWorkbenchHost {
    /// Creates a new hosting widget around `dock_host` and `center_tabs`.
    #[must_use]
    pub fn new(dock_host: DockHost, center_tabs: TabStripView) -> Self {
        let nothing = TabStripView::from_labels(std::iter::empty::<&str>());
        Self {
            dock_host,
            dock_layout_revision: None,
            tab_bar_height: CENTER_TAB_BAR_HEIGHT,
            show_tab_bar: true,
            preserve_center_focus: true,
            tab_trailing_reserve: 0.0,
            fullscreen_pane: None,
            fullscreen_input: InputState::default(),
            theme: None,
            scales: None,
            last_bounds: Rect::ZERO,
            last_editor_body: Rect::ZERO,
            last_modifiers: Modifiers::default(),
            center_ui: RefCell::new(None),
            center_editor: None,
            center_wrap_hint_active: Cell::new(false),
            center_input: InputState::default(),
            retained_center_focus: None,
            rows: [center_tabs, nothing].map(|strip| TabRow::new(strip, None, None)),
            second_row: SecondRow::None,
            front_row: 0,
            held_row: 0,
            drop_mark: None,
            center_captured: false,
            tabs_captured: false,
            capture_owner: CaptureOwner::None,
            external_drag_active: false,
            tab_press: None,
            tab_clicks: super::TabClickTracker::default(),
            middle_press: None,
            middle_capture: None,
            takes_back: Cell::new(false),
            tab_drag_active: false,
            pending_tab_actions: VecDeque::new(),
            pending_center_actions: VecDeque::new(),
            router: ActionRouter::default(),
            kb_region: KbRegion::Auto,
            last_focused_pane: None,
            pressed_pane: None,
            tab_taken: false,
        }
    }

    /// Mutable access to the embedded center document [`Ui`], creating it if absent.
    pub fn ensure_center_ui(&mut self) -> &mut Ui {
        let theme = self.theme;
        let scales = self.scales;
        self.center_ui.get_mut().get_or_insert_with(|| {
            let mut ui = Ui::new();
            if let Some(t) = theme {
                ui.set_theme(t);
            }
            if let Some((ui_scale, display_scale)) = scales {
                ui.set_scales(ui_scale, display_scale);
            }
            ui
        })
    }

    /// Runs `f` on the center, without the measuring and layout [`Self::ensure_center_ui`] leads to.
    pub(crate) fn read_center_ui<R>(&self, f: impl FnOnce(&Ui) -> R) -> Option<R> {
        self.center_ui.borrow().as_ref().map(f)
    }

    /// Returns whether an embedded center document [`Ui`] has been created.
    #[must_use]
    pub fn has_center_ui(&self) -> bool {
        self.center_ui.borrow().is_some()
    }

    /// Mutable access to the embedded center document [`Ui`], if created.
    pub fn center_ui_mut(&mut self) -> Option<&mut Ui> {
        self.center_ui.get_mut().as_mut()
    }

    /// Replaces the center document [`Ui`], inheriting current theme and scales if uncustomized.
    pub fn set_center_ui(&mut self, mut ui: Ui) {
        if let Some(t) = self.theme
            && ui.base_theme() == Theme::default()
        {
            ui.set_theme(t);
        }
        if let Some((ui_scale, display_scale)) = self.scales {
            ui.set_scales(ui_scale, display_scale);
        }
        self.center_input = InputState::default();
        self.center_captured = false;
        self.retained_center_focus = ui.focused();
        *self.center_ui.get_mut() = Some(ui);
    }

    /// Replaces the center tab strip widget inside the retained tab bar UI without
    /// disturbing the embedded center editor's keyboard/caret focus.
    pub fn set_center_tabs(&mut self, strip: TabStripView) {
        self.set_tabs_of(0, strip);
    }

    /// The same for one of the two rows of tabs.
    pub fn set_tabs_of(&mut self, row: usize, strip: TabStripView) {
        self.rows[row] = TabRow::new(strip, self.theme, self.scales);
        self.tabs_captured = false;
        self.tab_press = None;
        self.tab_drag_active = false;
        self.restore_center_focus_if_retained();
    }

    /// Whether the pointer holds a tab, which must stay the one it is until the button is up.
    #[must_use]
    pub fn holds_a_tab(&self) -> bool {
        self.tab_drag_active || self.tab_press.is_some()
    }

    /// Says where the second row of tabs is, and which of the rows belongs to the group with the keyboard.
    pub fn place_tab_rows(&mut self, second: SecondRow, front: usize) {
        (self.second_row, self.front_row) = (second, front);
    }

    /// Marks where a dragged tab would go, `None` for nowhere.
    pub fn mark_drop(&mut self, place: Option<Rect>) {
        self.drop_mark = place;
    }

    /// Where the two rows of tabs are. The second is empty without a second group.
    #[must_use]
    pub fn tab_rows(&self) -> [Rect; 2] {
        let (row, body) = self.center_rects();
        if row.is_empty() {
            return [Rect::ZERO; 2];
        }
        match self.second_row {
            SecondRow::None => [row, Rect::ZERO],
            SecondRow::Beside(at) => {
                let at = at.clamp(0.0, row.width);
                let first = Rect::new(row.x, row.y, (at - SPLIT_GAP).max(0.0), row.height);
                [first, Rect::new(row.x + at, row.y, row.width - at, row.height)]
            }
            SecondRow::Below(at) => {
                let at = at.clamp(0.0, body.height);
                [row, Rect::new(body.x, body.y + at, body.width, row.height.min(body.height - at))]
            }
        }
    }

    /// The row of tabs that `point` is on.
    #[must_use]
    pub fn tab_row_at(&self, point: Vec2) -> Option<usize> {
        self.tab_rows().iter().position(|row| !row.is_empty() && row.contains(point))
    }

    /// The room that the buttons at the right take from a row. They stand over the row that ends at the upper right.
    fn reserve_of(&self, row: usize) -> f32 {
        let last = usize::from(matches!(self.second_row, SecondRow::Beside(_)));
        if row == last { self.tab_trailing_reserve } else { 0.0 }
    }

    /// Which tab of the center is at `point`, as its row and its place in it.
    pub fn tab_at(&mut self, font: &Font, point: Vec2) -> Option<(usize, usize)> {
        let row = self.tab_row_at(point)?;
        let at = strip_rect(self.tab_rows()[row], self.reserve_of(row));
        Some((row, self.rows[row].view()?.strip.tab_at(font, at, point)?))
    }

    /// Where a tab of a row is, for a test that goes there with the mouse.
    #[cfg(test)]
    pub fn place_of_tab(&mut self, font: &Font, row: usize, place: usize) -> Rect {
        let at = strip_rect(self.tab_rows()[row], self.reserve_of(row));
        self.rows[row].view().expect("the row").strip.tab_bounds(font, at, place)
    }

    /// Returns a mutable reference to the hosted center [`TabStripView`], if present.
    pub fn center_tabs_mut(&mut self) -> Option<&mut TabStripView> {
        self.rows[0].view()
    }

    /// The tabs of one of the two rows.
    pub fn tabs_of_mut(&mut self, row: usize) -> Option<&mut TabStripView> {
        self.rows[row].view()
    }

    /// Last layout bounds assigned to this workbench host.
    #[must_use]
    pub const fn last_bounds(&self) -> Rect {
        self.last_bounds
    }

    /// Whether the nested [`Ui`] that has the keyboard (the focused tool pane, else the center
    /// document) would take a `Tab` (`Shift+Tab` with `shift`) press, per [`Ui::takes_tab`]. When
    /// it would not (the end of its tab stops, nothing to stop on) the host leaves the key
    /// unconsumed and the parent [`Ui`] walks its own focus order.
    #[must_use]
    pub fn takes_tab(&self, shift: bool) -> bool {
        self.with_target_ui(|ui| ui.takes_tab(shift))
            .unwrap_or(false)
    }

    /// Whether the nested [`Ui`] that has the keyboard would take `key` with `modifiers`
    /// ([`Ui::takes_key`]); Tab is answered by [`Self::takes_tab`].
    #[must_use]
    pub fn takes_key(&self, key: Key, modifiers: Modifiers) -> bool {
        self.with_target_ui(|ui| ui.takes_key(key, modifiers))
            .unwrap_or(false)
    }

    /// The tool pane that has the keyboard, or `None` when it is the center document (or nothing).
    #[must_use]
    pub fn keyboard_pane(&self) -> Option<String> {
        match self.keyboard_target() {
            KeyTarget::Pane(id) => Some(id),
            KeyTarget::Center | KeyTarget::None => None,
        }
    }

    /// The tool pane that was pressed with the pointer, when that is the last thing the person did.
    #[must_use]
    pub fn pressed_in(&self) -> Option<&str> {
        self.pressed_pane.as_deref()
    }

    /// Something else was pressed or typed since.
    pub fn forget_press(&mut self) {
        self.pressed_pane = None;
    }

    /// Whether the center document, rather than a tool pane, has the keyboard.
    #[must_use]
    pub fn center_has_keyboard(&self) -> bool {
        self.keyboard_target() == KeyTarget::Center
    }

    /// Tells the document and the panes which of them has the keyboard, so there is one caret on show. This
    /// widget is without it while something over the window has it, such as the command palette.
    fn tell_who_has_the_keyboard(&self, focused: bool) {
        if let Some(pane) = &self.fullscreen_pane {
            self.dock_host.ensure_pane_ui(pane).set_keyboard_elsewhere(!focused);
            return;
        }
        let in_center = self.center_has_keyboard();
        self.dock_host.set_center_working(in_center);
        self.dock_host.set_keyboard_elsewhere(!focused);
        if let Some(center) = self.center_ui.borrow_mut().as_mut() {
            center.set_keyboard_elsewhere(!(focused && in_center));
        }
    }

    /// The document and the panes that are drawn as having the keyboard.
    #[cfg(test)]
    pub(crate) fn drawn_with_keyboard(&self) -> Vec<String> {
        let panes = self.dock_host.workspace().panes().iter().map(|pane| pane.id.clone()).collect::<Vec<_>>();
        let has = |id: &String| self.dock_host.has_pane_ui(id) && !self.dock_host.ensure_pane_ui(id).keyboard_elsewhere();
        let mut drawn: Vec<_> = panes.into_iter().filter(has).collect();
        drawn.extend(self.read_center_ui(Ui::keyboard_elsewhere).filter(|away| !away).map(|_| "text".to_owned()));
        drawn
    }

    /// Gives the keyboard to the center document (the same as the user clicking into it).
    pub fn focus_center(&mut self) {
        self.kb_region = KbRegion::Center;
    }

    /// Gives the keyboard to the tool pane `pane_id` ([`DockHost::focus_pane`]); `false` when the
    /// dock has no such pane.
    pub fn focus_pane(&mut self, pane_id: &str) -> bool {
        if !self.dock_host.focus_pane(pane_id) {
            return false;
        }
        self.last_focused_pane = self.dock_host.focused_pane_id();
        self.kb_region = KbRegion::Pane;
        true
    }

    /// Gives the keyboard to `region` (C# `FocusEditor` / the side and panel focus keys): the center
    /// document for [`FocusRegion::Editor`], else the tool pane of that region. `false` when the dock
    /// has no such pane (hidden panes are not focusable).
    pub fn focus_region(&mut self, region: FocusRegion) -> bool {
        match region.pane_id() {
            None => {
                self.focus_center();
                true
            }
            Some(pane_id) => self.focus_pane(pane_id),
        }
    }

    /// Turns exclusive action routing on or off (off by default, which keeps the older behavior).
    ///
    /// On, every action raised by a widget of a nested [`Ui`] is delivered **once**, only through
    /// [`Self::drain_routed_actions`], with the widget id inside that nested Ui and, for a tool
    /// pane, the pane id:
    /// * pane widgets are retained by [`DockHost::set_retain_pane_actions`] and no longer
    ///   `ctx.emit`ted (a plain emit would lose the widget id);
    /// * center-document widgets are no longer `ctx.emit`ted nor queued for
    ///   [`Self::drain_center_actions`] / [`Self::drain_center_actions_with_ids`];
    /// * center tab-strip actions are queued for [`Self::drain_tab_actions`] only, not `ctx.emit`ted.
    ///
    /// Host-level `dock.*` / `hex.tab_drag_*` custom actions are not widget actions and are still
    /// emitted from the host (for `Dock::handle_host_action`) exactly as before.
    pub fn set_exclusive_routing(&mut self, on: bool) {
        if self.router.exclusive == on {
            return;
        }
        if !on {
            self.collect_pane_actions();
        }
        self.router.exclusive = on;
        self.dock_host.set_retain_pane_actions(on);
    }

    /// Whether [`Self::set_exclusive_routing`] is on.
    #[must_use]
    pub const fn exclusive_routing(&self) -> bool {
        self.router.exclusive
    }

    /// Takes the nested widget actions raised since the last call, oldest first, each exactly once.
    /// Empty unless [`Self::set_exclusive_routing`] is on. Call it after the frame's `Ui::update`.
    pub fn drain_routed_actions(&mut self) -> Vec<RoutedAction> {
        self.collect_pane_actions();
        self.router.routed.drain(..).collect()
    }

    /// Like [`Self::drain_routed_actions`] but only the tool-pane actions, as
    /// `(pane id, widget id in that pane's Ui, action)`; center-document actions stay queued.
    pub fn drain_routed_pane_actions(&mut self) -> Vec<(String, WidgetId, Action)> {
        self.collect_pane_actions();
        let mut taken = Vec::new();
        let mut kept = VecDeque::with_capacity(self.router.routed.len());
        for routed in self.router.routed.drain(..) {
            match routed.origin {
                ActionOrigin::Pane(pane) => taken.push((pane, routed.widget, routed.action)),
                ActionOrigin::Center => kept.push_back(routed),
            }
        }
        self.router.routed = kept;
        taken
    }

    /// How many routed actions were dropped for being too many (more than the cap between two
    /// drains, here or in the dock host) since the last call.
    pub fn dropped_routed_actions(&mut self) -> usize {
        std::mem::take(&mut self.router.dropped) + self.dock_host.dropped_pane_actions()
    }

    /// Runs `f` on the nested [`Ui`] that has the keyboard, if any.
    fn with_target_ui<R>(&self, f: impl FnOnce(&Ui) -> R) -> Option<R> {
        match self.keyboard_target() {
            KeyTarget::Pane(id) => {
                if !self.dock_host.has_pane_ui(&id) {
                    return None;
                }
                let ui = self.dock_host.ensure_pane_ui(&id);
                Some(f(&*ui))
            }
            KeyTarget::Center => self.center_ui.borrow().as_ref().map(f),
            KeyTarget::None => None,
        }
    }

    /// The nested [`Ui`] that has the keyboard. A tool pane with a Ui wins unless the user last
    /// clicked into the center document.
    fn keyboard_target(&self) -> KeyTarget {
        let pane = self
            .dock_host
            .focused_pane_id()
            .filter(|id| self.dock_host.has_pane_ui(id));
        let has_center = self.center_ui.borrow().is_some();
        match (self.kb_region, pane) {
            (KbRegion::Center, _) if has_center => KeyTarget::Center,
            (_, Some(id)) => KeyTarget::Pane(id),
            _ if has_center => KeyTarget::Center,
            _ => KeyTarget::None,
        }
    }

    /// The dock has a pane in front whenever one is shown, also one nobody went to. That moves the
    /// keyboard only out of a pane that is gone: a pane gets it from a press or
    /// [`Self::focus_pane`].
    fn note_pane_focus(&mut self) {
        let now = self.dock_host.focused_pane_id();
        if now != self.last_focused_pane {
            if self.kb_region == KbRegion::Pane {
                self.kb_region = KbRegion::Center;
            }
            self.last_focused_pane = now;
        }
    }

    /// Moves what the dock host retained for its panes into the routed queue.
    fn collect_pane_actions(&mut self) {
        if !self.router.exclusive {
            return;
        }
        for (pane, widget, action) in self.dock_host.drain_pane_actions() {
            self.router.push(ActionOrigin::Pane(pane), widget, action);
        }
    }

    /// Whether `point` is inside the body of a docked tool pane or a floating tool window.
    fn over_tool_pane(&self, point: Vec2) -> bool {
        let ws = self.dock_host.workspace();
        ws.arranged_groups()
            .iter()
            .any(|g| !g.is_center_slot && g.body_rect.contains(point))
            || ws
                .arranged_floating()
                .iter()
                .any(|f| f.window_rect.contains(point))
    }

    /// The dock host's own event handling, followed by what its panes raised.
    fn dock_event(&mut self, ctx: &mut EventCtx, event: &Event) {
        self.dock_host.event(ctx, event);
        self.collect_pane_actions();
    }

    fn pane_captured(&self, id: &str) -> bool {
        self.dock_host.pane_content_bounds(id).is_some()
            && self.dock_host.has_pane_ui(id)
            && self.dock_host.ensure_pane_ui(id).captured().is_some()
    }

    fn route_middle_capture(&mut self, ctx: &mut EventCtx, body: Rect, event: &Event) -> bool {
        let Some(target) = self.middle_capture.clone() else {
            return false;
        };
        if !matches!(
            &event.event,
            InputEvent::Pointer(_) | InputEvent::MouseMotion(_) | InputEvent::Focus(false)
        ) && !Self::is_escape_down(event)
        {
            return false;
        }
        let captured = match target {
            MiddleCapture::Center => {
                self.forward_to_center_ui(ctx, body, event);
                self.center_captured
            }
            MiddleCapture::Pane(id) => {
                self.dock_event(ctx, event);
                self.pane_captured(&id)
            }
        };
        if captured {
            ctx.capture();
        } else {
            self.middle_capture = None;
            self.capture_owner = CaptureOwner::None;
            ctx.release();
        }
        ctx.consume();
        true
    }

    /// Decides where a key / text / paste event goes: into the nested [`Ui`] that has the
    /// keyboard, to the dock host, or back to the parent [`Ui`].
    fn route_keyboard(&mut self, ctx: &mut EventCtx, body_rect: Rect, event: &Event) -> KeyRoute {
        let target = self.keyboard_target();
        if target == KeyTarget::None {
            return KeyRoute::ToDock;
        }
        // Escape that a tool pane has no use for leads back to the document.
        let leaves = matches!(target, KeyTarget::Pane(_)) && Self::is_escape_down(event);
        let takes = match &event.event {
            InputEvent::Key {
                key: Key::Tab,
                down,
                ..
            } if !event.modifiers.primary() && !event.modifiers.alt => {
                if *down {
                    let taken = self.takes_tab(event.modifiers.shift);
                    self.tab_taken = taken;
                    taken
                } else {
                    // A release follows the press only when the press was ours.
                    std::mem::take(&mut self.tab_taken)
                }
            }
            InputEvent::Key { key, .. } => self.takes_key(*key, event.modifiers),
            _ => self
                .with_target_ui(|ui| ui.wants_text_input() || ui.has_keyboard_owner())
                .unwrap_or(false),
        };
        if !takes {
            if leaves {
                self.focus_center();
                ctx.consume();
                ctx.redraw();
                return KeyRoute::Handled;
            }
            return KeyRoute::Parent;
        }
        match target {
            KeyTarget::Center => {
                self.forward_to_center_ui(ctx, body_rect, event);
                ctx.consume();
            }
            KeyTarget::Pane(_) => {
                self.dock_event(ctx, event);
                if leaves && self.with_target_ui(|ui| ui.escape_unused()) == Some(true) {
                    self.focus_center();
                    ctx.redraw();
                }
                ctx.consume();
            }
            KeyTarget::None => return KeyRoute::ToDock,
        }
        KeyRoute::Handled
    }

    /// Currently remembered focused widget id inside the center document [`Ui`].
    #[must_use]
    pub const fn retained_center_focus(&self) -> Option<WidgetId> {
        self.retained_center_focus
    }

    /// Explicitly restores keyboard focus to the last focused widget in the center editor.
    pub fn restore_center_focus_if_retained(&mut self) {
        if !self.preserve_center_focus {
            return;
        }
        let Some(widget_id) = self.retained_center_focus else {
            return;
        };
        if let Some(ui) = self.center_ui.get_mut().as_mut()
            && ui.focused().is_none()
            && ui.is_focusable(widget_id)
        {
            ui.set_keyboard_focus(Some(widget_id));
        }
    }

    /// Returns the current center tab-bar and document-body rectangles inside the dock host.
    #[must_use]
    /// Updates the trailing width reserved for toolbar actions on the center tab strip and
    /// forwards it directly to `TabStripView::set_trailing_inset`.
    pub fn set_tab_trailing_reserve(&mut self, reserve: f32) {
        let clamped = reserve.max(0.0);
        if (self.tab_trailing_reserve - clamped).abs() <= 0.01 {
            return;
        }
        self.tab_trailing_reserve = clamped;
        for row in 0..self.rows.len() {
            let reserve = self.reserve_of(row);
            if let Some(view) = self.rows[row].view() {
                view.set_trailing_inset(reserve);
            }
        }
    }

    pub(crate) fn set_center_editor(&mut self, editor: WidgetId) {
        self.center_editor = Some(editor);
    }

    fn set_center_wrap_hint(
        ui: &mut Ui,
        editor: Option<WidgetId>,
        hint_active: &Cell<bool>,
        viewport: Option<Rect>,
    ) {
        let was_active = hint_active.replace(viewport.is_some());
        if viewport.is_none() && !was_active {
            return;
        }
        let font = ui.font.clone();
        if let Some(editor) = editor.and_then(|id| ui.get_mut::<CodeEditor>(id)) {
            editor.set_wrap_width_hint(
                viewport.map(|bounds| editor.wrap_width_for_viewport(bounds, &font)),
            );
        }
    }

    fn center_wrap_hint(&self, bounds: Rect) -> Option<Rect> {
        if !self.dock_host.any_pane_animating() {
            return None;
        }
        let mut center = self.dock_host.target_center_rect(bounds)?;
        if self.show_tab_bar {
            let bar = self.tab_bar_height.clamp(0.0, center.height);
            center.y += bar;
            center.height -= bar;
        }
        Some(center)
    }

    /// Where the active document tab is, while the center tab row is on show.
    pub fn active_tab_rect(&mut self, font: &horizon_graphics::Font) -> Option<Rect> {
        let row = self.tab_rows()[self.front_row];
        if row.is_empty() {
            return None;
        }
        let row = strip_rect(row, self.reserve_of(self.front_row));
        let view = self.rows[self.front_row].view()?;
        let active = view.strip.active()?;
        Some(view.strip.tab_bounds(font, row, active)).filter(|tab| !tab.is_empty())
    }

    pub fn center_rects(&self) -> (Rect, Rect) {
        if self.fullscreen_pane.is_some() {
            return (Rect::ZERO, Rect::ZERO);
        }
        let Some(center) = self.dock_host.workspace().arranged_center() else {
            return (Rect::ZERO, Rect::ZERO);
        };
        if center.is_empty() {
            return (Rect::ZERO, Rect::ZERO);
        }
        if !self.show_tab_bar {
            return (Rect::ZERO, center);
        }
        let bar_h = self.tab_bar_height.max(0.0).min(center.height);
        let tab_rect = Rect::new(center.x, center.y, center.width, bar_h);
        let body_rect = Rect::new(
            center.x,
            center.y + bar_h,
            center.width,
            (center.height - bar_h).max(0.0),
        );
        (tab_rect, body_rect)
    }

    /// Attaches or updates an external dock zone descriptor on the underlying [`DockHost`].
    pub fn attach_external_zone(&self, zone: DockExternalZone) {
        self.dock_host.attach_zone(zone);
    }

    /// Detaches an external dock zone by id from the underlying [`DockHost`].
    pub fn detach_external_zone(&self, zone_id: &str) -> bool {
        self.dock_host.detach_zone(zone_id)
    }

    /// Synchronizes left/right editor split external dock zones with `body_rect`.
    pub fn sync_editor_zones(&mut self, body_rect: Rect) {
        if self.last_editor_body == body_rect {
            return;
        }
        self.last_editor_body = body_rect;
        if body_rect.is_empty() {
            self.dock_host.detach_zone(ZONE_EDITOR_LEFT);
            self.dock_host.detach_zone(ZONE_EDITOR_RIGHT);
            return;
        }
        let half_w = body_rect.width * 0.5;
        let left = Rect::new(body_rect.x, body_rect.y, half_w, body_rect.height);
        let right = Rect::new(
            body_rect.x + half_w,
            body_rect.y,
            (body_rect.width - half_w).max(0.0),
            body_rect.height,
        );
        self.dock_host.attach_zone(DockExternalZone::new(
            ZONE_EDITOR_LEFT,
            "Open to the Left",
            DockSide::Left,
            left,
        ));
        self.dock_host.attach_zone(DockExternalZone::new(
            ZONE_EDITOR_RIGHT,
            "Open to the Right",
            DockSide::Right,
            right,
        ));
    }

    /// Returns true while a Horizon external pane drag, dock splitter drag, or tab tear drag is active.
    #[must_use]
    pub fn is_dragging(&self) -> bool {
        self.external_drag_active
            || self.tab_drag_active
            || self.dock_host.is_dragging_pane()
            || self.dock_host.is_dragging_splitter()
    }

    /// Starts an external pane drag on the underlying [`DockHost`], rejecting duplicate drags.
    pub fn begin_external_pane_drag(&mut self, pane_id: &str, pointer: Vec2) -> bool {
        if self.is_dragging() {
            return false;
        }
        if !self.dock_host.begin_external_pane_drag(pane_id, pointer) {
            return false;
        }
        self.external_drag_active = true;
        self.tabs_captured = false;
        self.center_captured = false;
        self.tab_press = None;
        self.tab_drag_active = false;
        true
    }

    /// Updates the live external pane drag preview target on the underlying [`DockHost`].
    pub fn update_external_pane_drag(&mut self, pointer: Vec2) -> Option<DockDropTarget> {
        if !self.external_drag_active && !self.dock_host.is_dragging_pane() {
            return None;
        }
        self.dock_host.update_external_pane_drag(pointer)
    }

    /// Completes an active external pane drag at `pointer` and returns whether layout changed.
    pub fn end_external_pane_drag(&mut self, pointer: Vec2) -> bool {
        let changed = self.dock_host.end_external_pane_drag(pointer);
        self.external_drag_active = false;
        self.tab_press = None;
        self.tab_drag_active = false;
        changed
    }

    /// Says before the events of a frame whether Escape is among them.
    pub fn note_escape(&self, pressed: bool) {
        self.takes_back.set(pressed);
    }

    /// Cancels any active external pane drag or tab tear drag without modifying layout.
    pub fn cancel_active_drag(&mut self) -> bool {
        let had_external = self.external_drag_active || self.dock_host.is_dragging_pane();
        let had_tab = self.tab_drag_active || self.tab_press.is_some();
        if had_external {
            self.dock_host.cancel_external_pane_drag();
        }
        self.external_drag_active = false;
        self.tab_drag_active = false;
        self.tab_press = None;
        self.tabs_captured = false;
        // What holds the pointer in the document hears of it too, or it goes on with its drag without a button.
        if std::mem::take(&mut self.center_captured)
            && let Some(center) = self.center_ui.get_mut()
        {
            center.cancel_capture();
        }
        self.capture_owner = CaptureOwner::None;
        had_external || had_tab
    }

    /// Drains actions emitted by the center document tab strips and tab-drag gestures, each with its row.
    pub fn drain_tab_actions(&mut self) -> Vec<(usize, Action)> {
        self.pending_tab_actions.drain(..).collect()
    }

    /// Drains actions emitted by widgets hosted in the center document [`Ui`].
    pub fn drain_center_actions(&mut self) -> Vec<Action> {
        self.pending_center_actions
            .drain(..)
            .map(|(_, action)| action)
            .collect()
    }

    /// Drains actions emitted by widgets hosted in the center document [`Ui`],
    /// preserving the originating [`WidgetId`] for nested command routing.
    pub fn drain_center_actions_with_ids(&mut self) -> Vec<(WidgetId, Action)> {
        self.pending_center_actions.drain(..).collect()
    }

    /// Drains any pending actions with their originating [`WidgetId`] directly from
    /// a pane's embedded [`Ui`] if one exists.
    ///
    /// This only sees actions a pane [`Ui`] has not yet handed to the dock host. Actions raised
    /// while the host forwards `tick` / `event` to the pane are emitted without their widget id
    /// unless [`Self::set_exclusive_routing`] is on: then they are retained with ids and come out
    /// of [`Self::drain_routed_actions`] / [`Self::drain_routed_pane_actions`].
    #[must_use]
    pub fn drain_pane_actions_with_ids(&self, pane_id: &str) -> Vec<(WidgetId, Action)> {
        if !self.dock_host.has_pane_ui(pane_id) {
            return Vec::new();
        }
        self.dock_host
            .ensure_pane_ui(pane_id)
            .drain_actions()
            .collect()
    }

    fn absorb_center_ui(&mut self, ctx: &mut EventCtx) {
        let Some(ui) = self.center_ui.get_mut().as_mut() else {
            self.center_captured = false;
            return;
        };
        if let Some(focused) = ui.focused() {
            self.retained_center_focus = Some(focused);
        }
        for (id, action) in ui.drain_actions() {
            if self.router.exclusive {
                self.router.push(ActionOrigin::Center, id, action);
            } else {
                self.pending_center_actions.push_back((id, action.clone()));
                ctx.emit(action);
            }
        }
        if let Some(text) = ui.take_clipboard() {
            ctx.copy_text(text);
        }
        if ui.needs_redraw() {
            ctx.redraw();
        }
        if ui.take_smooth_requested() {
            ctx.request_smooth();
        }
        if let Some(seconds) = ui.redraw_after_seconds() {
            ctx.redraw_after(seconds);
        }
        self.center_captured = ui.captured().is_some();
    }

    /// Hands an action of the row that has the pointer to the app.
    fn push_tab_action(&mut self, action: Action) {
        self.pending_tab_actions.push_back((self.held_row, action));
    }

    /// The ids of the tabs the row with the pointer shows, in order.
    fn strip_ids(&mut self) -> Vec<String> {
        self.rows[self.held_row]
            .view()
            .map(|view| view.strip.tabs().iter().map(|t| t.id.clone()).collect())
            .unwrap_or_default()
    }

    /// The strip took a tab out itself (its cross) without saying which: `close:{index}` for the app,
    /// which owns the document and may still refuse (an unsaved one) and have the strip rebuilt.
    fn note_strip_close(&mut self, ctx: &mut EventCtx, before: &[String], seen: usize) {
        if self
            .pending_tab_actions
            .iter()
            .skip(seen)
            .any(|(_, a)| matches!(a, Action::Custom(raw) if raw.starts_with("close:")))
        {
            return;
        }
        let after = self.strip_ids();
        if after.len() + 1 != before.len() {
            return;
        }
        let index = before
            .iter()
            .zip(after.iter())
            .position(|(b, a)| b != a)
            .unwrap_or(after.len());
        let action = Action::Custom(format!("close:{index}"));
        self.push_tab_action(action.clone());
        if !self.router.exclusive {
            ctx.emit(action);
        }
    }

    /// A middle-button press and release on the same closable tab closes it (browser and C# editor
    /// tab behaviour). Returns whether the event was the middle button's and is taken.
    fn middle_close(
        &mut self,
        ctx: &mut EventCtx,
        tab_rect: Rect,
        phase: Phase,
        point: Vec2,
    ) -> bool {
        let tab_rect = strip_rect(tab_rect, self.reserve_of(self.held_row));
        let Some(view) = self.rows[self.held_row].view() else {
            return false;
        };
        let hit = view.strip.tab_at(&ctx.font, tab_rect, point);
        let closable = hit.is_some_and(|i| view.strip.tabs().get(i).is_some_and(|t| t.closable));
        match phase {
            Phase::Down => {
                self.middle_press = hit.filter(|_| closable);
                self.middle_press.is_some()
            }
            Phase::Up => match (self.middle_press.take(), hit) {
                (Some(pressed), Some(over)) if pressed == over && closable => {
                    let action = Action::Custom(format!("close:{over}"));
                    self.push_tab_action(action.clone());
                    if !self.router.exclusive {
                        ctx.emit(action);
                    }
                    true
                }
                (Some(_), _) => true,
                (None, _) => false,
            },
            _ => false,
        }
    }

    /// A second click on a tab soon after the first says so with `hex.tab_keep:`. The row is made anew when another tab
    /// comes to the front, so it can't tell by itself.
    fn note_tab_click(&mut self, ctx: &mut EventCtx, tab_rect: Rect, point: Vec2, time: f64) -> Option<String> {
        let tab_rect = strip_rect(tab_rect, self.reserve_of(self.held_row));
        let strip = &self.rows[self.held_row].view()?.strip;
        let index = strip.tab_at(&ctx.font, tab_rect, point)?;
        let id = strip.tabs().get(index)?.id.clone();
        if self.tab_clicks.record_click(&id, time) {
            self.push_tab_action(Action::Custom(format!("hex.tab_keep:{index}")));
        }
        Some(id)
    }

    /// Throws away the strip's own move/tear-off log (the app hears of a move through the
    /// `tab-moved:` action), which would otherwise only grow.
    fn discard_strip_events(&mut self) {
        for view in self.rows.iter_mut().filter_map(TabRow::view) {
            let _ = view.strip.take_tab_events();
        }
    }

    fn forward_to_tabs_ui(&mut self, ctx: &mut EventCtx, tab_rect: Rect, event: &Event) {
        let row = self.held_row;
        let tab_rect = strip_rect(tab_rect, self.reserve_of(row));
        let ids_before = self.strip_ids();
        let seen = self.pending_tab_actions.len();
        let TabRow { ui: tabs_ui, input: tabs_input, .. } = &mut self.rows[row];
        tabs_input.mouse = event.mouse;
        tabs_input.modifiers = event.modifiers;
        tabs_input.push_at(event.time, event.event.clone());
        let tabs_ui = tabs_ui.get_mut();
        let pending = &mut self.pending_tab_actions;
        let captured = &mut self.tabs_captured;
        let exclusive = self.router.exclusive;
        let _ = ctx.forward(tab_rect, |sub| {
            tabs_ui.update(tabs_input, tab_rect, 0.0);
            tabs_input.end_frame();
            for (_id, action) in tabs_ui.drain_actions() {
                let action = normalize_tab_action(action);
                pending.push_back((row, action.clone()));
                if !exclusive {
                    sub.emit(action);
                }
            }
            if tabs_ui.needs_redraw() {
                sub.redraw();
            }
            if tabs_ui.take_smooth_requested() {
                sub.request_smooth();
            }
            if let Some(seconds) = tabs_ui.redraw_after_seconds() {
                sub.redraw_after(seconds);
            }
            *captured = tabs_ui.captured().is_some();
        });
        self.note_strip_close(ctx, &ids_before, seen);
        self.discard_strip_events();
    }

    fn forward_to_center_ui(&mut self, ctx: &mut EventCtx, body_rect: Rect, event: &Event) {
        if self.center_ui.get_mut().is_none() {
            return;
        }
        self.center_input.mouse = event.mouse;
        self.center_input.modifiers = event.modifiers;
        self.center_input.push_at(event.time, event.event.clone());
        let center_ui = self.center_ui.get_mut();
        let center_input = &mut self.center_input;
        let retained_focus = &mut self.retained_center_focus;
        let pending = &mut self.pending_center_actions;
        let router = &mut self.router;
        let captured = &mut self.center_captured;
        let _ = ctx.forward(body_rect, |sub| {
            if let Some(ui) = center_ui.as_mut() {
                ui.update(center_input, body_rect, 0.0);
                center_input.end_frame();
                if let Some(focused) = ui.focused() {
                    *retained_focus = Some(focused);
                }
                for (id, action) in ui.drain_actions() {
                    if router.exclusive {
                        router.push(ActionOrigin::Center, id, action);
                    } else {
                        pending.push_back((id, action.clone()));
                        sub.emit(action);
                    }
                }
                if let Some(text) = ui.take_clipboard() {
                    sub.copy_text(text);
                }
                if ui.needs_redraw() {
                    sub.redraw();
                }
                if ui.take_smooth_requested() {
                    sub.request_smooth();
                }
                if let Some(seconds) = ui.redraw_after_seconds() {
                    sub.redraw_after(seconds);
                }
                *captured = ui.captured().is_some();
            }
        });
    }

    /// Where the tab with this id is now in the row that is held.
    fn place_of_id(&mut self, id: &str) -> Option<usize> {
        self.rows[self.held_row].view()?.strip.tabs().iter().position(|tab| tab.id == id)
    }

    fn pointer_point(event: &Event) -> Option<Vec2> {
        match &event.event {
            InputEvent::Pointer(p) => Some(p.position),
            // What fingers do on a trackpad is for what is under the pointer, like the wheel.
            InputEvent::Scroll(_)
            | InputEvent::Magnify(_)
            | InputEvent::SmartMagnify
            | InputEvent::Rotate(_)
            | InputEvent::Swipe(_) => Some(event.mouse),
            _ => None,
        }
    }

    fn is_pointer_up(event: &Event) -> bool {
        matches!(
            &event.event,
            InputEvent::Pointer(p) if matches!(p.phase, Phase::Up | Phase::Cancel)
        )
    }

    fn is_escape_down(event: &Event) -> bool {
        matches!(
            &event.event,
            InputEvent::Key {
                key: Key::Escape,
                down: true,
                ..
            }
        )
    }

    fn is_keyboard_event(event: &Event) -> bool {
        matches!(
            &event.event,
            InputEvent::Key { .. }
                | InputEvent::Text(_)
                | InputEvent::Composition { .. }
                | InputEvent::Paste(_)
        )
    }

    /// Another window or a question came to the front, or something else that isn't Escape. Nobody said that a number
    /// that is dragged should go back, so its drag ends before the cancel that everything else in the document gets.
    fn keep_dragged_number(&mut self) {
        let Some(center) = self.center_ui.get_mut() else {
            return;
        };
        let Some(held) = center.captured() else {
            return;
        };
        if let Some(code) = center.get_mut::<CodeEditor>(held) {
            code.end_drag();
        } else if let Some(diff) = center.get_mut::<SideBySideDiff>(held) {
            diff.end_drag();
        }
    }

    /// The tabs of one editor group.
    fn paint_tab_row(&self, ctx: &mut Paint<'_>, row: usize) {
        let place = self.tab_rows()[row];
        if place.is_empty() {
            return;
        }
        let (reserve, TabRow { ui, widget, input }) = (self.reserve_of(row), &self.rows[row]);
        let mut ui = ui.borrow_mut();
        if self.theme.is_none() {
            ui.theme = *ctx.theme;
        }
        if let Some(view) = ui.get_mut::<TabStripView>(*widget) {
            view.set_trailing_inset(reserve);
            // The editor's tabs step back while a tool pane or the other group has the keyboard.
            view.set_quiet(!self.center_has_keyboard() || row != self.front_row);
        }
        let full_strip = strip_rect(place, 0.0);
        if ui.viewport() != full_strip {
            ui.update(input, full_strip, 0.0);
        }
        ctx.canvas.clipped(strip_rect(place, reserve), |canvas| ui.draw(canvas, ctx.scale));
    }

    fn cancel_and_emit(&mut self, ctx: &mut EventCtx) {
        let had_external = self.external_drag_active || self.dock_host.is_dragging_pane();
        let had_tab = self.tab_drag_active;
        if !self.takes_back.get() {
            self.keep_dragged_number();
        }
        let _ = self.cancel_active_drag();
        ctx.release();
        if had_tab {
            let action = Action::Custom("hex.tab_drag_cancel".to_owned());
            self.push_tab_action(action.clone());
            ctx.emit(action);
        }
        if had_external {
            ctx.emit(Action::Custom("dock.drag_cancel".to_owned()));
        }
        ctx.redraw();
    }
}

impl Widget for DockWorkbenchHost {
    fn theme_changed(&mut self, theme: &Theme) {
        self.theme = Some(*theme);
        self.dock_host.theme_changed(theme);
        for row in &mut self.rows {
            row.ui.get_mut().set_theme(*theme);
        }
        if let Some(ui) = self.center_ui.get_mut().as_mut() {
            ui.set_theme(*theme);
        }
    }

    fn scale_changed(&mut self, ui_scale: f32, display_scale: f32) {
        self.scales = Some((ui_scale, display_scale));
        self.dock_host.scale_changed(ui_scale, display_scale);
        for row in &mut self.rows {
            row.ui.get_mut().set_scales(ui_scale, display_scale);
        }
        if let Some(ui) = self.center_ui.get_mut().as_mut() {
            ui.set_scales(ui_scale, display_scale);
        }
    }

    fn cursor(&self, bounds: Rect, point: Vec2) -> Option<Cursor> {
        if let Some(pane_id) = self.fullscreen_pane.as_deref() {
            let ui = self.dock_host.ensure_pane_ui(pane_id);
            return Some(ui.cursor());
        }
        match &self.middle_capture {
            Some(MiddleCapture::Center) => {
                if let Some(ui) = self.center_ui.borrow().as_ref() {
                    return Some(ui.cursor());
                }
            }
            Some(MiddleCapture::Pane(id)) if self.pane_captured(id) => {
                return Some(self.dock_host.ensure_pane_ui(id).cursor());
            }
            _ => {}
        }
        if self.dock_host.is_dragging_splitter() {
            return self.dock_host.cursor(bounds, point);
        }
        let (_tab_rect, body_rect) = self.center_rects();
        if !body_rect.is_empty()
            && body_rect.contains(point)
            && self.tab_row_at(point).is_none()
            && let Some(ui) = self.center_ui.borrow().as_ref()
        {
            return Some(ui.cursor());
        }
        self.dock_host.cursor(bounds, point)
    }

    /// True while the nested [`Ui`] that has the keyboard would take Tab in either direction, so the
    /// parent hands Tab / Shift+Tab to [`Self::event`]. There the direction is checked again
    /// ([`Self::takes_tab`]) and a Tab the nested Ui would not take is left unconsumed, which makes
    /// the parent walk its own focus order past this widget.
    fn wants_tab(&self) -> bool {
        self.takes_tab(false) || self.takes_tab(true)
    }

    fn focusable(&self) -> bool {
        true
    }

    fn accepts_text(&self) -> bool {
        self.with_target_ui(Ui::wants_text_input).unwrap_or(false)
    }

    /// The parent's Tab (`reverse`: Shift+Tab) walked onto this widget: puts the nested Ui that has the
    /// keyboard on its first (last when `reverse`) tab stop, so the focus enters the content in
    /// reading order, as the C# compositor does.
    fn focus_entered(&mut self, reverse: bool) {
        let pick = |ui: &mut Ui| {
            let stops = ui.tab_stops();
            let stop = if reverse {
                stops.last().copied()
            } else {
                stops.first().copied()
            };
            if let Some(id) = stop {
                ui.set_focus(Some(id));
            }
        };
        match self.keyboard_target() {
            KeyTarget::Pane(id) => {
                if self.dock_host.has_pane_ui(&id) {
                    let mut ui = self.dock_host.ensure_pane_ui(&id);
                    pick(&mut *ui);
                }
            }
            KeyTarget::Center => {
                if let Some(ui) = self.center_ui.get_mut().as_mut() {
                    pick(&mut *ui);
                    if let Some(focused) = ui.focused() {
                        self.retained_center_focus = Some(focused);
                    }
                }
            }
            KeyTarget::None => {}
        }
    }

    fn accepts_scroll(&self) -> bool {
        true
    }

    fn measure(&self, font: &Font, available: Vec2) -> Vec2 {
        self.dock_host.measure(font, available)
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        if let Some(pane_id) = self.fullscreen_pane.as_deref() {
            ctx.canvas.fill_rect(ctx.bounds, ctx.theme.background);
            let mut ui = self.dock_host.ensure_pane_ui(pane_id);
            if self.theme.is_none() {
                ui.theme = *ctx.theme;
            }
            if ui.viewport() != ctx.bounds {
                ui.update(&self.fullscreen_input, ctx.bounds, 0.0);
            }
            ctx.canvas.clipped(ctx.bounds, |canvas| {
                ui.draw(canvas, ctx.scale);
            });
            return;
        }
        // 1. Paint dock host (tool panels, splitters, floating windows).
        //    This also ensures the dock layout matches `ctx.bounds` after any toggle/resize.
        self.tell_who_has_the_keyboard(ctx.focused);
        self.dock_host.paint(ctx);

        // 2. Paint center tab strip and embedded document UI inside the freshly arranged
        //    center slot. If the slot moved/resized since the last `update` (for example after
        //    toggling the sidebar with Ctrl+B), re-layout each nested UI before drawing so it
        //    never paints at stale coordinates behind the new clip rect.
        let (tab_rect, body_rect) = self.center_rects();
        if !tab_rect.is_empty() {
            ctx.canvas.fill_rect(tab_rect, ctx.theme.surface);
            self.paint_tab_row(ctx, 0);
            if let SecondRow::Beside(at) = self.second_row {
                self.paint_tab_row(ctx, 1);
                // The line between the editors goes on between their tabs.
                let x = tab_rect.x + at - SPLIT_GAP * 0.5 - 0.5;
                ctx.canvas.fill_rect(Rect::new(x, tab_rect.y, 1.0, tab_rect.height), ctx.theme.border);
            }
            let line = Rect::new(
                tab_rect.x,
                (tab_rect.bottom() - 1.0).floor(),
                tab_rect.width,
                1.0,
            );
            ctx.canvas.fill_rect(line, ctx.theme.border);
        }
        if !body_rect.is_empty()
            && let Some(ui) = self.center_ui.borrow_mut().as_mut()
        {
            ctx.canvas.fill_rect(body_rect, ctx.theme.background);
            if self.theme.is_none() {
                ui.theme = *ctx.theme;
            }
            Self::set_center_wrap_hint(
                ui,
                self.center_editor,
                &self.center_wrap_hint_active,
                self.center_wrap_hint(ctx.bounds),
            );
            if ui.viewport() != body_rect {
                ui.update(&self.center_input, body_rect, 0.0);
            }
            ctx.canvas.clipped(body_rect, |canvas| {
                ui.draw(canvas, ctx.scale);
            });
        }
        let below = self.tab_rows()[1];
        if matches!(self.second_row, SecondRow::Below(_)) && !below.is_empty() {
            ctx.canvas.fill_rect(below, ctx.theme.surface);
            self.paint_tab_row(ctx, 1);
            let line = Rect::new(below.x, (below.bottom() - 1.0).floor(), below.width, 1.0);
            ctx.canvas.fill_rect(line, ctx.theme.border);
        }
        if let Some(mark) = self.drop_mark.filter(|_| self.tab_drag_active) {
            ctx.canvas.fill_rect(mark, ctx.theme.accent.with_alpha(0.18));
            ctx.canvas.stroke_rect(mark, 0.0, 1.0, ctx.theme.accent);
        }
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        self.last_bounds = ctx.bounds;
        self.last_modifiers = event.modifiers;
        if let Some(pane_id) = self.fullscreen_pane.clone() {
            self.fullscreen_input.mouse = event.mouse;
            self.fullscreen_input.modifiers = event.modifiers;
            if let InputEvent::Pointer(p) = &event.event {
                self.fullscreen_input.mouse = p.position;
                match p.phase {
                    Phase::Down if ctx.bounds.contains(p.position) => {
                        self.capture_owner = CaptureOwner::Fullscreen;
                        ctx.focus();
                    }
                    Phase::Up | Phase::Cancel => {
                        self.capture_owner = CaptureOwner::None;
                    }
                    _ => {}
                }
            }
            self.fullscreen_input
                .push_at(event.time, event.event.clone());
            let (needs_redraw, smooth, captured) = {
                let mut ui = self.dock_host.ensure_pane_ui(&pane_id);
                ui.update(&self.fullscreen_input, ctx.bounds, 0.0);
                (
                    ui.needs_redraw(),
                    ui.take_smooth_requested(),
                    ui.captured().is_some(),
                )
            };
            self.fullscreen_input.end_frame();
            if smooth {
                ctx.request_smooth();
            }
            if captured {
                ctx.capture();
            } else {
                ctx.release();
            }
            if needs_redraw || captured {
                ctx.consume();
                ctx.redraw();
            }
            return;
        }
        let (_, body_rect) = self.center_rects();
        self.sync_editor_zones(body_rect);
        // What the pointer has left has nothing under it any more.
        self.center_input.modifiers = event.modifiers;
        self.center_input.mouse = event.mouse;
        for row in &mut self.rows {
            row.input.modifiers = event.modifiers;
            row.input.mouse = event.mouse;
        }
        self.note_pane_focus();
        if self.route_middle_capture(ctx, body_rect, event) {
            return;
        }

        // Window/focus loss or Escape cancels any active drag/capture cleanly.
        if matches!(event.event, InputEvent::Focus(false)) {
            if self.is_dragging()
                || self.tabs_captured
                || self.center_captured
                || self.capture_owner != CaptureOwner::None
            {
                self.cancel_and_emit(ctx);
            }
            self.dock_event(ctx, event);
            return;
        }
        if self.is_dragging() && Self::is_escape_down(event) {
            self.cancel_and_emit(ctx);
            ctx.consume();
            return;
        }

        // Route active external pane drags directly through Horizon's DockHost API.
        if self.external_drag_active {
            if let InputEvent::Pointer(p) = &event.event {
                match p.phase {
                    Phase::Move => {
                        let _ = self.dock_host.update_external_pane_drag(p.position);
                        ctx.redraw();
                        ctx.consume();
                        return;
                    }
                    Phase::Up => {
                        let pane_id = self.dock_host.dragging_pane_id().unwrap_or_default();
                        let changed = self.end_external_pane_drag(p.position);
                        self.capture_owner = CaptureOwner::None;
                        ctx.release();
                        if changed {
                            ctx.emit(Action::Custom("dock.layout".to_owned()));
                        }
                        ctx.emit(Action::Custom(format!(
                            "dock.external_drag_end:{pane_id}:{}",
                            u8::from(changed)
                        )));
                        ctx.redraw();
                        ctx.consume();
                        return;
                    }
                    Phase::Cancel => {
                        self.cancel_and_emit(ctx);
                        ctx.consume();
                        return;
                    }
                    Phase::Down => {
                        // Guard against duplicate drags while one is already in flight.
                        ctx.consume();
                        return;
                    }
                }
            }
        }

        // Track active tab tear-off drag (never overlapping an external pane drag).
        if self.tab_drag_active {
            if let InputEvent::Pointer(p) = &event.event {
                match p.phase {
                    Phase::Move => {
                        let action = Action::Custom(format!(
                            "hex.tab_drag_move:{:.1}:{:.1}",
                            p.position.x, p.position.y
                        ));
                        self.push_tab_action(action.clone());
                        ctx.emit(action);
                        ctx.redraw();
                        ctx.consume();
                        return;
                    }
                    Phase::Up => {
                        self.tab_drag_active = false;
                        self.tab_press = None;
                        self.tabs_captured = false;
                        self.capture_owner = CaptureOwner::None;
                        ctx.release();
                        let action = Action::Custom(format!(
                            "hex.tab_drag_drop:{:.1}:{:.1}",
                            p.position.x, p.position.y
                        ));
                        self.push_tab_action(action.clone());
                        ctx.emit(action);
                        self.restore_center_focus_if_retained();
                        ctx.redraw();
                        ctx.consume();
                        return;
                    }
                    Phase::Cancel => {
                        self.cancel_and_emit(ctx);
                        ctx.consume();
                        return;
                    }
                    Phase::Down => {
                        ctx.consume();
                        return;
                    }
                }
            }
        }

        // Explicit pointer capture routing: 100% of Move / Up / Cancel go exclusively to the
        // owner latched on Phase::Down so splitter drags across editor/tabs/panels never drop.
        if let InputEvent::Pointer(p) = &event.event
            && matches!(p.phase, Phase::Move | Phase::Up | Phase::Cancel)
        {
            if self.capture_owner == CaptureOwner::DockChrome
                || self.dock_host.is_dragging_splitter()
                || self.dock_host.is_dragging_pane()
            {
                let ending = matches!(p.phase, Phase::Up | Phase::Cancel);
                self.dock_event(ctx, event);
                if ending {
                    self.capture_owner = CaptureOwner::None;
                    ctx.release();
                } else {
                    self.capture_owner = CaptureOwner::DockChrome;
                    ctx.capture();
                }
                ctx.consume();
                return;
            }
            if matches!(self.capture_owner, CaptureOwner::Fullscreen) {
                if matches!(p.phase, Phase::Up | Phase::Cancel) {
                    self.capture_owner = CaptureOwner::None;
                    ctx.release();
                }
                ctx.consume();
                return;
            }
        }

        // Captured child UI owns follow-up pointer events until release.
        if self.tabs_captured || matches!(self.capture_owner, CaptureOwner::TabStrip(_)) {
            let held = self.tab_rows()[self.held_row];
            if let InputEvent::Pointer(p) = &event.event {
                if p.phase == Phase::Cancel {
                    self.cancel_and_emit(ctx);
                    ctx.consume();
                    return;
                }
                if p.phase == Phase::Move
                    && !self.dock_host.is_dragging_pane()
                    && !self.dock_host.is_dragging_splitter()
                    && let Some((id, origin)) = self.tab_press.clone()
                    && let Some(tab_idx) = self.place_of_id(&id)
                    && !held.is_empty()
                    && ((p.position.y < held.y - TAB_TEAR_THRESHOLD_PX
                        || p.position.y > held.bottom() + TAB_TEAR_THRESHOLD_PX)
                        && (p.position.y - origin.y).abs() >= TAB_TEAR_THRESHOLD_PX
                        || self.tab_row_at(p.position).is_some_and(|row| row != self.held_row))
                {
                    self.tab_drag_active = true;
                    let start = Action::Custom(format!("hex.tab_drag_start:{tab_idx}"));
                    self.push_tab_action(start.clone());
                    ctx.emit(start);
                    let moved = Action::Custom(format!(
                        "hex.tab_drag_move:{:.1}:{:.1}",
                        p.position.x, p.position.y
                    ));
                    self.push_tab_action(moved.clone());
                    ctx.emit(moved);
                    ctx.capture();
                    ctx.redraw();
                    ctx.consume();
                    return;
                }
            }
            self.forward_to_tabs_ui(ctx, held, event);
            if Self::is_pointer_up(event) {
                self.tab_press = None;
                self.tabs_captured = false;
                self.capture_owner = CaptureOwner::None;
                ctx.release();
                self.restore_center_focus_if_retained();
            }
            ctx.consume();
            return;
        }
        if self.center_captured || matches!(self.capture_owner, CaptureOwner::Center(_)) {
            if let InputEvent::Pointer(p) = &event.event
                && p.phase == Phase::Cancel
            {
                self.cancel_and_emit(ctx);
                ctx.consume();
                return;
            }
            self.forward_to_center_ui(ctx, body_rect, event);
            if Self::is_pointer_up(event) {
                self.center_captured = false;
                self.capture_owner = CaptureOwner::None;
                ctx.release();
            }
            ctx.consume();
            return;
        }

        // Route pointer & scroll events to center tab strip or center editor UI when unoccluded.
        if let Some(point) = Self::pointer_point(event) {
            let over_floating = self
                .dock_host
                .workspace()
                .arranged_floating()
                .iter()
                .any(|f| f.window_rect.contains(point));
            if !over_floating {
                if let Some(row) = self.tab_row_at(point) {
                    self.held_row = row;
                    let tab_rect = self.tab_rows()[row];
                    if let InputEvent::Pointer(p) = &event.event
                        && p.button == MouseButton::Middle
                        && matches!(p.phase, Phase::Down | Phase::Up)
                        && self.middle_close(ctx, tab_rect, p.phase, p.position)
                    {
                        ctx.consume();
                        return;
                    }
                    if let InputEvent::Pointer(p) = &event.event
                        && p.phase == Phase::Down
                    {
                        let pressed = if p.button == MouseButton::Left {
                            self.note_tab_click(ctx, tab_rect, p.position, event.time)
                        } else {
                            None
                        };
                        self.forward_to_tabs_ui(ctx, tab_rect, event);
                        // The button on a tab has closed it by now.
                        let place = pressed.as_deref().and_then(|id| self.place_of_id(id));
                        self.tab_press = pressed.filter(|_| place.is_some()).map(|id| (id, p.position));
                        self.capture_owner = CaptureOwner::TabStrip(place.unwrap_or(0));
                        ctx.capture();
                        ctx.consume();
                        return;
                    }
                    self.forward_to_tabs_ui(ctx, tab_rect, event);
                    if self.tabs_captured {
                        ctx.capture();
                    }
                    ctx.consume();
                    return;
                }
                if !body_rect.is_empty()
                    && body_rect.contains(point)
                    && self.center_ui.get_mut().is_some()
                {
                    if matches!(
                        &event.event,
                        InputEvent::Pointer(p) if p.phase == Phase::Down
                    ) {
                        // A press in the document puts the keyboard in the document, even while
                        // a tool pane still holds the dock host's own pane focus.
                        self.kb_region = KbRegion::Center;
                        self.capture_owner = CaptureOwner::Center("center".to_owned());
                        ctx.capture();
                    }
                    self.forward_to_center_ui(ctx, body_rect, event);
                    if self.center_captured {
                        if matches!(&event.event, InputEvent::Pointer(p) if p.phase == Phase::Down && p.button == MouseButton::Middle)
                        {
                            self.middle_capture = Some(MiddleCapture::Center);
                        }
                        ctx.capture();
                    }
                    ctx.consume();
                    return;
                }
            }
        } else if Self::is_keyboard_event(event) {
            match self.route_keyboard(ctx, body_rect, event) {
                KeyRoute::Handled | KeyRoute::Parent => return,
                KeyRoute::ToDock => {}
            }
        }

        let is_pointer_down = matches!(
            &event.event,
            InputEvent::Pointer(p) if p.phase == Phase::Down
        );
        let pressed_in_pane = matches!(
            &event.event,
            InputEvent::Pointer(p) if p.phase == Phase::Down && self.over_tool_pane(p.position)
        );
        if is_pointer_down {
            self.capture_owner = CaptureOwner::DockChrome;
            ctx.capture();
        }
        self.dock_event(ctx, event);
        if pressed_in_pane {
            // The dock host focused the pane that was pressed: keys follow it.
            self.last_focused_pane = self.dock_host.focused_pane_id();
            self.pressed_pane = self.last_focused_pane.clone();
            if let Some(id) = self.last_focused_pane.as_ref() {
                self.kb_region = KbRegion::Pane;
                if matches!(&event.event, InputEvent::Pointer(p) if p.button == MouseButton::Middle)
                    && self.pane_captured(id)
                {
                    self.middle_capture = Some(MiddleCapture::Pane(id.clone()));
                }
            }
        }
    }

    fn tick(&mut self, ctx: &mut EventCtx, dt: f32) {
        self.last_bounds = ctx.bounds;
        self.tell_who_has_the_keyboard(ctx.focused);
        if let Some(pane_id) = self.fullscreen_pane.clone() {
            self.fullscreen_input.modifiers = self.last_modifiers;
            let (actions, needs_redraw, smooth, redraw_after) = {
                let mut ui = self.dock_host.ensure_pane_ui(&pane_id);
                ui.update(&self.fullscreen_input, ctx.bounds, dt);
                let actions: Vec<(WidgetId, Action)> = ui.drain_actions().collect();
                (
                    actions,
                    ui.needs_redraw(),
                    ui.take_smooth_requested(),
                    ui.redraw_after_seconds(),
                )
            };
            self.fullscreen_input.end_frame();
            for (widget, action) in actions {
                self.router
                    .push(ActionOrigin::Pane(pane_id.clone()), widget, action.clone());
                if !self.router.exclusive {
                    ctx.emit(action);
                }
            }
            if needs_redraw {
                ctx.redraw();
            }
            if smooth {
                ctx.request_smooth();
            }
            if let Some(seconds) = redraw_after {
                ctx.redraw_after(seconds);
            }
            return;
        }
        let was_animating = self.dock_host.any_pane_animating();
        self.dock_host.tick(ctx, dt);
        if was_animating || self.dock_host.any_pane_animating() {
            ctx.redraw();
            ctx.request_smooth();
        }
        self.collect_pane_actions();
        self.note_pane_focus();
        let (_, body_rect) = self.center_rects();
        self.sync_editor_zones(body_rect);
        for (row, tab_rect) in self.tab_rows().into_iter().enumerate() {
            if tab_rect.is_empty() {
                continue;
            }
            let reserve = self.reserve_of(row);
            let TabRow { ui: tabs_ui, widget, input } = &mut self.rows[row];
            input.modifiers = self.last_modifiers;
            let tabs_ui = tabs_ui.get_mut();
            if let Some(view) = tabs_ui.get_mut::<TabStripView>(*widget) {
                view.set_trailing_inset(reserve);
            }
            let full_strip = strip_rect(tab_rect, 0.0);
            tabs_ui.update(input, full_strip, dt);
            input.end_frame();
            for (_id, action) in tabs_ui.drain_actions() {
                let action = normalize_tab_action(action);
                self.pending_tab_actions.push_back((row, action.clone()));
                if !self.router.exclusive {
                    ctx.emit(action);
                }
            }
            if tabs_ui.needs_redraw() {
                ctx.redraw();
            }
            if tabs_ui.take_smooth_requested() {
                ctx.request_smooth();
            }
            if let Some(seconds) = tabs_ui.redraw_after_seconds() {
                ctx.redraw_after(seconds);
            }
        }
        self.discard_strip_events();
        let viewport = self.center_wrap_hint(ctx.bounds);
        if let Some(ui) = self.center_ui.get_mut().as_mut() {
            Self::set_center_wrap_hint(
                ui,
                self.center_editor,
                &self.center_wrap_hint_active,
                viewport,
            );
            if !body_rect.is_empty() {
                self.center_input.modifiers = self.last_modifiers;
                ui.update(&self.center_input, body_rect, dt);
                self.center_input.end_frame();
                self.absorb_center_ui(ctx);
            }
        }
        if self
            .middle_capture
            .as_ref()
            .is_some_and(|owner| match owner {
                MiddleCapture::Center => !self.center_captured || body_rect.is_empty(),
                MiddleCapture::Pane(id) => !self.pane_captured(id),
            })
        {
            self.middle_capture = None;
            self.capture_owner = CaptureOwner::None;
            ctx.release();
        }
    }

    fn overlay_bounds(&self, bounds: Rect, viewport: Rect) -> Option<Rect> {
        self.dock_host.overlay_bounds(bounds, viewport)
    }

    fn paint_overlay(&self, ctx: &mut Paint<'_>) {
        self.dock_host.paint_overlay(ctx);
    }
}
