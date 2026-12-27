//! Structure / Outline / Toolbox (`Ctrl+Shift+O`, C# `explorer.ShowOutline`) and the breadcrumbs
//! row under the tab strip (C# `DawnScene.Tabs.UpdateCrumbs`).
//!
//! * The outline is the live symbol list of the active document: a filter box, three sorts
//!   (position, name, kind), the row the caret is in highlighted, a click that moves the caret
//!   there. It is read again a moment after the typing stops (C# `OUTLINE_SETTLE_MS`), never on
//!   every key.
//! * The breadcrumbs are `Editor::active_breadcrumbs` drawn as flat buttons: folders from the
//!   workspace folder down (a click reveals the file), the file, then the declarations the caret
//!   is inside of (a click puts the caret there).
//!
//! The outline is an overlay on the side bar, not a `SidebarView` of its own, so no exhaustive
//! match on `SidebarView` elsewhere (dock layout, session) is touched: while it is shown the
//! other panes of the side bar are hidden, and choosing any rail view hides it again.

use std::path::Path;

use horizon::prelude::*;
use horizon_core::Insets;
use horizon_layout::{Fill, Style};
use horizon_ui::controls::{Button, TextBox};
use horizon_ui::{Action, WidgetId};

mod crumb_piece;
mod symbol_list;

use self::crumb_piece::{CrumbGround, CrumbPiece, CrumbSeparator};
use self::symbol_list::{OutlineKeys, OutlineList, SymbolRow};
use super::HexApp;
use crate::editor::{Crumb, CrumbKind, CrumbTarget, EditorTab, OutlineCrumb, TabId};
use crate::look::files::kind_of;
use crate::look::{Tone, height, space};
use crate::tools::output::count_diagnostics;
use crate::words::counted;
use crate::search::{SymbolKind, first_document_symbols};

/// How long the typing has to stop before the outline is worked out again.
const SETTLE_SECS: f32 = 0.3;
/// Height of the breadcrumbs row, in the UI's units.
pub(super) const CRUMB_H: f32 = 28.0;
/// Room before the first crumb.
const CRUMB_LEFT: f32 = space::EDGE - space::HAIR;
const CRUMB_PAD_Y: f32 = (CRUMB_H - height::CHIP) * 0.5;
/// Room the unified pane header, filter box and the sort buttons take at the top of the outline.
const HEADER_H: f32 = 102.0;
/// What the list is cut to, so a generated file does not make a list of a hundred thousand rows.
const MOST_ITEMS: usize = 3000;
/// Longer files show their outline a moment after their text.
const LONG_LINES: usize = 20_000;

/// How the outline is ordered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum OutlineSort {
    /// As written in the file, members under what holds them.
    #[default]
    Position,
    /// Alphabetical, flat.
    Name,
    /// Grouped by kind, alphabetical inside a kind.
    Kind,
}

impl OutlineSort {
    const ALL: [Self; 3] = [Self::Position, Self::Name, Self::Kind];

    const fn label(self) -> &'static str {
        match self {
            Self::Position => "Position",
            Self::Name => "Name",
            Self::Kind => "Kind",
        }
    }
}

/// One declaration of the active document.
#[derive(Debug, Clone)]
struct OutlineItem {
    name: String,
    line: usize,
    column: usize,
    depth: usize,
    kind: SymbolKind,
}

/// The widgets of the outline pane, all in the side bar's Ui.
#[derive(Debug, Clone, Copy)]
struct Widgets {
    root: WidgetId,
    filter: WidgetId,
    list: WidgetId,
    sorts: [WidgetId; 3],
}

/// One button or separator of the breadcrumbs row.
#[derive(Clone)]
struct Piece {
    id: WidgetId,
    target: Option<CrumbTarget>,
    width: f32,
}

/// The breadcrumbs of one editor group: a background and the pieces, rebuilt when the crumbs change.
#[derive(Default)]
struct CrumbBar {
    background: Option<WidgetId>,
    pieces: Vec<Piece>,
    key: String,
    /// The tab that the declarations are of, and they themselves.
    tab: Option<TabId>,
    outline: Vec<OutlineCrumb>,
    /// What the row was last placed for: where, and how much of it.
    placed: Option<(Rect, usize)>,
}

/// Per-instance state of the outline and the breadcrumbs. [`Default`] is cheap and does no I/O.
#[derive(Default)]
pub(super) struct OutlineState {
    /// Whether the outline is what the side bar shows.
    pub(super) shown: bool,
    widgets: Option<Widgets>,
    sort: OutlineSort,
    filter: String,
    tab: Option<TabId>,
    version: u64,
    settle: f32,
    dirty: bool,
    items: Vec<OutlineItem>,
    /// Indices into `items`, in display order.
    rows: Vec<usize>,
    rows_stale: bool,
    follow: Option<usize>,
    caret_line: usize,
    /// One row for each editor group. Without a split only the first is there.
    crumbs: [CrumbBar; 2],
    crumbs_shown: bool,
    /// The room above the text as it is laid out.
    slot_margin: f32,
    crumb_probe: Option<CrumbProbe>,
}

/// What the breadcrumbs were last read for.
#[derive(PartialEq)]
struct CrumbProbe {
    tab: TabId,
    version: u64,
    caret_line: usize,
    eligible: bool,
    possible: bool,
    group: usize,
    /// The tab that the other group shows, and its name.
    beside: Option<(TabId, String)>,
    /// Which list of problems it was.
    problems: usize,
}

fn contains_ci(text: &str, query: &str) -> bool {
    query.is_empty() || text.to_lowercase().contains(&query.to_lowercase())
}

impl HexApp {
    /* ---------------------------------------------------------------------------------------- */
    /* Build                                                                                    */
    /* ---------------------------------------------------------------------------------------- */

    /// Makes the outline pane in the side bar (hidden until asked for). Called once by `build_ui`
    /// after the other side bar panes.
    pub(super) fn outline_build(&mut self) {
        if self.outline_state.widgets.is_some() {
            return;
        }
        let current_sort = self.outline_state.sort;
        let built = self.with_sidebar_ui(|ui| {
            let root = ui.add(OutlineKeys);
            ui.set_style(
                root,
                Style {
                    anchor: Origin::TopLeft,
                    pivot: Some(Origin::TopLeft),
                    fill: Fill::Both,
                    ..Style::default()
                },
            );
            let header = ui.add_child(root, horizon_ui::panels::PaneHeader::new("Outline"));
            ui.set_style(
                header,
                Style {
                    anchor: Origin::TopLeft,
                    pivot: Some(Origin::TopLeft),
                    position: vec2(0.0, 0.0),
                    fill: Fill::Horizontal,
                    size: vec2(0.0, horizon_ui::theme::ThemeMetrics::PANE_HEADER_H),
                    ..Style::default()
                },
            );
            let mut filter = TextBox::new("").with_clear_on_escape(true);
            filter.placeholder = "Filter symbols".to_owned();
            let filter = ui.add_child(root, filter);
            ui.set_style(
                filter,
                Style {
                    anchor: Origin::TopLeft,
                    pivot: Some(Origin::TopLeft),
                    position: vec2(0.0, 44.0),
                    fill: Fill::Horizontal,
                    size: vec2(0.0, 26.0),
                    margin: Insets::new(8.0, 0.0, 8.0, 0.0),
                    ..Style::default()
                },
            );
            let mut sorts = [filter; 3];
            for (i, sort) in OutlineSort::ALL.into_iter().enumerate() {
                let mut button = Button::new(sort.label());
                button.set_flat(true);
                button.set_selected(sort == current_sort);
                let id = ui.add_child(root, button);
                ui.set_style(
                    id,
                    Style {
                        anchor: Origin::TopLeft,
                        pivot: Some(Origin::TopLeft),
                        position: vec2(8.0 + i as f32 * 70.0, 74.0),
                        size: vec2(66.0, 22.0),
                        ..Style::default()
                    },
                );
                sorts[i] = id;
            }
            let list = ui.add_child(root, OutlineList::new());
            ui.set_style(list, super::below_header(HEADER_H));
            ui.set_visible(root, false);
            // Put away or brought back, the pane slides with the side bar as `Horizon.UI`'s drawers do.
            let _ = ui.set_visual_property(root, "slide", horizon::ui::VisualValue::Text("left"));
            Widgets {
                root,
                filter,
                list,
                sorts,
            }
        });
        self.outline_state.widgets = built;
    }

    /* ---------------------------------------------------------------------------------------- */
    /* Show / hide                                                                              */
    /* ---------------------------------------------------------------------------------------- */

    /// `Ctrl+Shift+O`: shows the outline in the side bar, or closes the side bar when it is what
    /// it already shows.
    pub(super) fn outline_toggle(&mut self) {
        if self.outline_state.shown && self.sidebar_visible {
            self.outline_state.shown = false;
            self.sidebar_visible = false;
            self.focus_center();
        } else {
            self.outline_state.shown = true;
            self.sidebar_visible = true;
            self.outline_state.rows_stale = true;
            self.outline_state.dirty = true;
            self.outline_state.settle = SETTLE_SECS;
        }
        self.dock
            .set_tool_panel_visible(crate::dock::SIDEBAR_ID, self.sidebar_visible);
        self.sync_sidebar_visibility();
        if self.outline_state.shown {
            self.outline_take_keyboard();
        }
        self.layout_dirty = true;
    }

    /// A name can be typed at once.
    pub(super) fn outline_take_keyboard(&mut self) {
        let filter = self.outline_state.widgets.map(|widgets| widgets.filter);
        self.sidebar_take_keyboard(filter);
        self.with_sidebar_ui(|ui| {
            if let Some(filter) = filter.and_then(|id| ui.get_mut::<TextBox>(id)) {
                filter.select_all();
            }
        });
    }

    /// A rail view or another way of showing the side bar was chosen: the outline gives way.
    pub(super) fn outline_hide(&mut self) {
        if self.outline_state.shown {
            self.outline_state.shown = false;
            self.sync_sidebar_visibility();
        }
    }

    /// Shows the outline pane and hides it from `sync_sidebar_visibility`'s point of view: called
    /// by it with the visibility the other panes ended up with. Returns whether the outline is
    /// what the side bar shows, so the caller hides the other panes.
    pub(super) fn outline_covers_sidebar(&self) -> bool {
        self.outline_state.shown && self.sidebar_visible
    }

    #[allow(dead_code)]
    pub(super) fn outline_crumbs_visible(&self) -> bool {
        self.outline_state.crumbs_shown
    }

    /// Puts the outline pane's visibility right (called by `sync_sidebar_visibility`).
    pub(super) fn outline_sync_visibility(&mut self) {
        let Some(widgets) = self.outline_state.widgets else {
            return;
        };
        let shown = self.outline_state.shown;
        self.with_sidebar_ui(|ui| ui.set_visible(widgets.root, shown));
    }

    /* ---------------------------------------------------------------------------------------- */
    /* Per frame                                                                                */
    /* ---------------------------------------------------------------------------------------- */

    /// Keeps the outline and the breadcrumbs in step with the active document. Call once per
    /// frame, between `sync_status_bar` and `mount_active_editor`: the editor is unmounted only
    /// when the declarations or the breadcrumbs have to be read again.
    pub(super) fn outline_tick(&mut self, dt: f32) {
        let probe = self.read_active_editor(|tab, widget| {
            (
                tab.id(),
                widget.document().version(),
                widget.caret_position().line,
                !tab.is_diff() && !tab.is_placeholder(),
                widget.document().line_count() > LONG_LINES,
            )
        });
        let Some((id, version, caret_line, eligible, long)) = probe else {
            self.outline_forget();
            self.outline_sync_crumbs(false);
            return;
        };

        let crumbs_wanted = eligible;
        let st = &mut self.outline_state;
        let tab_changed = st.tab != Some(id);
        if tab_changed {
            st.tab = Some(id);
            st.version = version;
            st.dirty = true;
            // Opening a long file fills its frame already.
            st.settle = if long { 0.0 } else { SETTLE_SECS };
        } else if st.version != version {
            st.version = version;
            st.dirty = true;
            st.settle = 0.0;
        } else if st.dirty {
            st.settle += dt;
        }
        let caret_moved = st.caret_line != caret_line;
        st.caret_line = caret_line;

        let settled = st.dirty && st.settle >= SETTLE_SECS;
        if settled {
            st.dirty = false;
        }
        if settled {
            if crumbs_wanted {
                let symbols = self.read_active_editor(|tab, widget| {
                    let from = tab.path().unwrap_or_else(|| Path::new(tab.name()));
                    let lines = widget.document().lines();
                    first_document_symbols(from, tab.name(), lines, MOST_ITEMS)
                });
                self.outline_set_items(symbols.unwrap_or_default());
            } else {
                self.outline_set_items(Vec::new());
            }
        }

        if caret_moved || settled {
            self.outline_follow();
        }
        self.outline_sync_list();
        self.outline_sync_rail();
        // With two editors in view each says which file it has, whatever that is.
        let eligible = eligible || self.editor.is_split();
        let group = self.editor.group_in_use();
        let beside = self.editor.shown_in_group(1 - group).and_then(|id| self.editor.tab_by_id(id));
        let probe = CrumbProbe {
            tab: id,
            version,
            caret_line,
            eligible,
            possible: eligible && self.outline_crumbs_possible(),
            group,
            beside: beside.map(|(_, tab)| (tab.id(), tab.name().to_owned())),
            problems: self.editor.shared_diagnostics().as_ptr() as usize,
        };
        if settled || self.outline_state.crumb_probe.as_ref() != Some(&probe) {
            self.outline_state.crumb_probe = Some(probe);
            self.outline_sync_crumbs(eligible);
        }
    }

    fn outline_forget(&mut self) {
        let st = &mut self.outline_state;
        st.crumb_probe = None;
        if st.tab.take().is_some() || !st.items.is_empty() {
            st.items.clear();
            st.rows.clear();
            st.follow = None;
            st.rows_stale = true;
        }
    }

    fn outline_set_items(&mut self, symbols: Vec<crate::search::SymbolEntry>) {
        let group = self.editor.group_in_use();
        let st = &mut self.outline_state;
        st.items = symbols
            .into_iter()
            .map(|s| OutlineItem {
                depth: usize::from(!s.container.is_empty()),
                name: s.name,
                line: s.line,
                column: s.column,
                kind: s.kind,
            })
            .collect();
        st.crumbs[group].tab = st.tab;
        st.crumbs[group].outline = st
            .items
            .iter()
            .map(|it| OutlineCrumb {
                name: it.name.clone(),
                line: it.line,
                column: it.column,
                depth: it.depth,
            })
            .collect();
        st.rows_stale = true;
    }

    /// The row of the declaration the caret is in.
    fn outline_follow(&mut self) {
        let st = &mut self.outline_state;
        let follow = st.items.iter().rposition(|it| it.line <= st.caret_line);
        if st.follow != follow {
            st.follow = follow;
            st.rows_stale = true;
        }
    }

    /// Display order of the items under the current filter and sort.
    fn outline_rows(&self) -> Vec<usize> {
        let st = &self.outline_state;
        let mut rows: Vec<usize> = (0..st.items.len())
            .filter(|&i| contains_ci(&st.items[i].name, &st.filter))
            .collect();
        match st.sort {
            OutlineSort::Position => {}
            OutlineSort::Name => rows.sort_by_cached_key(|&i| st.items[i].name.to_lowercase()),
            OutlineSort::Kind => rows.sort_by_cached_key(|&i| {
                (st.items[i].kind.label(), st.items[i].name.to_lowercase())
            }),
        }
        rows
    }

    /// Rebuilds the list rows when what they show changed, and moves the highlight to the row of
    /// the caret.
    fn outline_sync_list(&mut self) {
        let Some(widgets) = self.outline_state.widgets else {
            return;
        };
        if !self.outline_state.shown || !self.outline_state.rows_stale {
            return;
        }
        self.outline_state.rows_stale = false;
        let rows = self.outline_rows();
        let flat = self.outline_state.sort != OutlineSort::Position;
        let display_rows: Vec<SymbolRow> = rows
            .iter()
            .map(|&i| {
                let it = &self.outline_state.items[i];
                let is_impl = it.name.starts_with("impl ") || it.name == "impl";
                SymbolRow {
                    name: it.name.clone(),
                    kind: it.kind,
                    kind_label: if is_impl { "impl" } else { it.kind.label() },
                    depth: if flat { 0 } else { it.depth },
                    is_impl,
                }
            })
            .collect();
        let follow_row = self
            .outline_state
            .follow
            .and_then(|f| rows.iter().position(|&i| i == f));
        let filtered = !self.outline_state.filter.is_empty();
        let sort_active = self.outline_state.sort;
        self.outline_state.rows = rows;
        self.with_sidebar_ui(|ui| {
            for (i, sort) in OutlineSort::ALL.into_iter().enumerate() {
                if let Some(btn) = ui.get_mut::<Button>(widgets.sorts[i]) {
                    btn.set_selected(sort == sort_active);
                }
            }
            if let Some(view) = ui.get_mut::<OutlineList>(widgets.list) {
                view.set_rows(display_rows);
                // Of the names that are left the first is lit, for Enter.
                if let Some(row) = if filtered { Some(0) } else { follow_row } {
                    view.select_only(row);
                }
            }
        });
    }

    /// Marks the rail's Structure button as selected while the outline is what the side bar shows.
    fn outline_sync_rail(&mut self) {
        let on = self.outline_state.shown && self.sidebar_visible;
        for &(id, widget) in &self.activity_extra {
            let want = match id {
                "structure" => on,
                "extensions" => self.extensions_is_open(),
                _ => continue,
            };
            crate::look::choose(&mut self.ui, widget, want);
        }
    }

    /* ---------------------------------------------------------------------------------------- */
    /* Actions                                                                                  */
    /* ---------------------------------------------------------------------------------------- */

    /// Actions of the outline pane's widgets (the side bar's Ui). `true` when `widget` is one.
    pub(super) fn outline_handle_pane_action(&mut self, widget: WidgetId, action: &Action) -> bool {
        let Some(widgets) = self.outline_state.widgets else {
            return false;
        };
        if widget == widgets.filter {
            if matches!(action, Action::Changed | Action::Submitted(_)) {
                let text = self
                    .with_sidebar_ui(|ui| {
                        ui.get::<TextBox>(widgets.filter)
                            .map(|t| t.text().to_owned())
                    })
                    .flatten()
                    .unwrap_or_default();
                if text != self.outline_state.filter {
                    self.outline_state.filter = text;
                    self.outline_state.rows_stale = true;
                }
            }
            if matches!(action, Action::Submitted(_)) {
                self.outline_sync_list();
                let lit =
                    self.with_sidebar_ui(|ui| ui.get::<OutlineList>(widgets.list)?.selected());
                self.outline_go_to_row(lit.flatten());
            }
            return true;
        }
        if let Some(i) = widgets.sorts.iter().position(|&s| s == widget) {
            if matches!(action, Action::Pressed) {
                self.outline_state.sort = OutlineSort::ALL[i];
                self.outline_state.rows_stale = true;
            }
            return true;
        }
        if widget == widgets.list {
            if let Action::Selected(row) = action {
                self.outline_go_to_row(Some(*row));
            }
            return true;
        }
        if widget != widgets.root {
            return false;
        }
        if let Action::Custom(key) = action {
            let down = match key.as_str() {
                OutlineKeys::DOWN => true,
                OutlineKeys::UP => false,
                _ => {
                    self.focus_center();
                    return true;
                }
            };
            self.with_sidebar_ui(|ui| {
                if let Some(list) = ui.get_mut::<OutlineList>(widgets.list) {
                    list.step(down);
                }
            });
        }
        true
    }

    fn outline_go_to_row(&mut self, row: Option<usize>) {
        let st = &self.outline_state;
        let item = row.and_then(|row| st.items.get(*st.rows.get(row)?));
        if let Some((line, column)) = item.map(|it| (it.line, it.column)) {
            self.outline_go(line, column);
        }
    }

    /// Puts the caret on a declaration and gives the editor the keyboard.
    fn outline_go(&mut self, line: usize, column: usize) {
        self.with_editor(|ed| ed.go_to_position(line, column));
        self.mount_active_editor();
        self.focus_center();
    }

    /// Clicks on the breadcrumbs row (top-level Ui). `true` when `widget` is one of its pieces.
    pub(super) fn outline_handle_action(&mut self, widget: WidgetId, action: &Action) -> bool {
        let rows = self.outline_state.crumbs.iter().enumerate();
        let pressed = rows.flat_map(|(group, row)| row.pieces.iter().map(move |piece| (group, piece)));
        let Some((group, target)) =
            pressed.into_iter().find(|(_, piece)| piece.id == widget).map(|(group, piece)| (group, piece.target.clone()))
        else {
            return false;
        };
        if matches!(action, Action::Pressed) {
            // What is said of a file is done in the editor that shows it.
            if target.is_some()
                && group != self.editor.group_in_use()
                && let Some(tab) = self.editor.shown_in_group(group)
            {
                self.documents_show_in(group, tab);
            }
            match target {
                Some(CrumbTarget::RevealFile) => {
                    // The explorer, shown (never toggled away), with the file selected in it.
                    self.outline_state.shown = false;
                    self.sidebar_view = crate::bridge::SidebarView::Explorer;
                    self.sidebar_visible = true;
                    self.dock
                        .set_tool_panel_visible(crate::dock::SIDEBAR_ID, true);
                    self.sync_sidebar_visibility();
                    self.layout_dirty = true;
                    self.workspace_reveal_active_file();
                }
                Some(CrumbTarget::Symbol { line, column }) => self.outline_go(line, column),
                Some(CrumbTarget::None) | None => {}
            }
        }
        true
    }

    /// `dawn.outline` and the rail's Structure button. `true` when `cmd` is one of the outline's.
    pub(super) fn outline_run_command(&mut self, cmd: &str) -> bool {
        match cmd {
            "dawn.outline" => {
                self.outline_toggle();
                true
            }
            "dawn.outline_sort_position" | "dawn.outline_sort_name" | "dawn.outline_sort_kind" => {
                self.outline_state.sort = match cmd {
                    "dawn.outline_sort_name" => OutlineSort::Name,
                    "dawn.outline_sort_kind" => OutlineSort::Kind,
                    _ => OutlineSort::Position,
                };
                self.outline_state.rows_stale = true;
                if !self.outline_state.shown {
                    self.outline_toggle();
                }
                true
            }
            _ => false,
        }
    }

    /* ---------------------------------------------------------------------------------------- */
    /* Breadcrumbs                                                                              */
    /* ---------------------------------------------------------------------------------------- */

    /// Whether the breadcrumbs have a place: over a text, and over both editors of a split.
    fn outline_crumbs_possible(&self) -> bool {
        self.editor
            .active_tab()
            .is_some_and(|tab| (!tab.is_diff() && !tab.is_placeholder()) || self.editor.is_split())
            && self.settings.borrow().breadcrumbs
            && !self.designer_covers_editor()
            && !self.dawn_chrome_hidden()
            && !self.mode_covers_workbench()
            // Somebody new to Hex sees them later, but which of two editors has which file isn't left for later.
            && (self.editor.is_split() || self.guidance_is_visible(super::reveal::Feature::Breadcrumbs))
    }

    /// Builds the pieces for the active document's crumbs when they changed, and shows or hides
    /// the row. `eligible` is whether there is a document to show them for.
    fn outline_sync_crumbs(&mut self, eligible: bool) {
        let possible = eligible && self.outline_crumbs_possible();
        if possible != self.outline_state.crumbs_shown && self.documents_text_stays() {
            // Looked at again in the next frame, until the button is up.
            self.outline_state.crumb_probe = None;
            return;
        }
        if !possible {
            self.outline_show_crumbs(false);
            return;
        }
        let roots = self.nav_roots();
        // The breadcrumbs are read from the tab, so its widget has to be back in it.
        self.unmount_active_editor();
        let here = self.editor.group_in_use();
        let front = self.editor.active_tab().map(EditorTab::id);
        let bars = &self.outline_state.crumbs;
        let outline = if bars[here].tab == front { bars[here].outline.as_slice() } else { &[] };
        let crumbs = self.editor.active_breadcrumbs(&roots, outline);
        self.outline_set_crumbs(here, &crumbs);
        // The other group's caret stays where it is, so what is said of its place is still right. Another file there is
        // named without one.
        let beside = self.editor.shown_in_group(1 - here).filter(|_| self.editor.is_split());
        let tab = beside.and_then(|id| self.editor.tab_by_id(id)).map(|(_, tab)| tab);
        // The caret of a second view isn't in the tab, where only the one with the text is.
        let bar = &self.outline_state.crumbs[1 - here];
        let is_named = tab.is_some_and(|tab| self.editor.is_twin() && bar.tab == beside && bar.key.contains(tab.name()));
        let crumbs = tab.filter(|_| !is_named).map(|tab| {
            let outline = if bar.tab == beside { bar.outline.as_slice() } else { &[] };
            tab.breadcrumbs(&roots, outline)
        });
        if !is_named {
            self.outline_set_crumbs(1 - here, &crumbs.unwrap_or_default());
        }
        for group in [0, 1] {
            self.outline_say_problems(group);
        }
        self.outline_show_crumbs(true);
    }

    /// Says at the end of the row how much is wrong in the file of the group.
    fn outline_say_problems(&mut self, group: usize) {
        let Some(ground) = self.outline_state.crumbs[group].background else { return };
        let tab = self.editor.shown_in_group(group).and_then(|id| self.editor.tab_by_id(id));
        let path = tab.and_then(|(_, tab)| tab.path());
        let here = self.editor.shared_diagnostics().iter().filter(|item| path == Some(&*item.path)).cloned();
        let says = match count_diagnostics(&here.collect::<Vec<_>>()) {
            (0, 0) => Default::default(),
            (0, warnings) => (counted(warnings, "warning"), Tone::Held),
            (errors, _) => (counted(errors, "error"), Tone::Wrong),
        };
        // Only to look at it doesn't draw anything again.
        if self.ui.get::<CrumbGround>(ground).is_some_and(|ground| ground.says != says)
            && let Some(ground) = self.ui.get_mut::<CrumbGround>(ground)
        {
            ground.says = says;
        }
    }

    /// Puts the crumbs of a group there, unless they are the ones that are there.
    fn outline_set_crumbs(&mut self, group: usize, crumbs: &[Crumb]) {
        let key = crumbs
            .iter()
            .map(|c| format!("{:?}:{}", c.kind, c.text))
            .collect::<Vec<_>>()
            .join("\u{1}");
        if key != self.outline_state.crumbs[group].key {
            self.outline_build_crumbs(group, crumbs);
            self.outline_state.crumbs[group].key = key;
            self.layout_dirty = true;
        }
    }

    fn outline_build_crumbs(&mut self, group: usize, crumbs: &[Crumb]) {
        let old: Vec<WidgetId> = self.outline_state.crumbs[group].pieces.drain(..).map(|piece| piece.id).collect();
        for id in old {
            self.ui.remove(id);
        }
        if self.outline_state.crumbs[group].background.is_none() {
            let background = self.ui.add(CrumbGround::default());
            self.outline_state.crumbs[group].background = Some(background);
        }
        let font = self.ui.font.clone();
        // The folders are one place, and a press of it shows the file in the Explorer.
        let folders = crumbs.iter().take_while(|crumb| crumb.kind == CrumbKind::Folder).count();
        let way = crumbs[..folders].iter().map(|crumb| &*crumb.text).collect::<Vec<_>>().join(" / ");
        let way = (!way.is_empty()).then(|| (way.as_str(), Some(crumbs[0].target.clone())));
        let rest = crumbs[folders..].iter().map(|crumb| match crumb.kind {
            CrumbKind::File => (kind_of(Path::new(&crumb.text)).1, None),
            _ => (&*crumb.text, Some(crumb.target.clone())),
        });
        let words: Vec<_> = way.into_iter().chain(rest).collect();
        let last = words.len().saturating_sub(1);
        for (at, (text, target)) in words.into_iter().enumerate() {
            let piece = CrumbPiece::new(text, at == last);
            let width = piece.width(&font);
            let id = self.ui.add(piece);
            let pieces = &mut self.outline_state.crumbs[group].pieces;
            pieces.push(Piece { id, target, width });
            if at != last {
                pieces.push(Piece { id: self.ui.add(CrumbSeparator), target: None, width: CrumbSeparator::WIDE });
            }
        }
        self.outline_state.crumbs[group].placed = None;
    }

    fn outline_show_crumbs(&mut self, shown: bool) {
        if self.outline_state.crumbs_shown != shown {
            self.outline_state.crumbs_shown = shown;
            for group in [0, 1] {
                self.outline_place_crumbs(group, Rect::ZERO);
            }
            self.layout_dirty = true;
        }
        let top = self.outline_editor_top(shown);
        if (self.outline_state.slot_margin - top).abs() > 0.01 {
            self.outline_state.slot_margin = top;
            self.outline_set_slot_margin(top);
        }
    }

    /// The room above the text: the breadcrumbs row when it shows and the time ribbon under it.
    fn outline_editor_top(&self, crumbs: bool) -> f32 {
        let crumbs = if crumbs { CRUMB_H } else { 0.0 };
        crumbs + self.tools_ribbon_height() + self.guidance_bar_height()
    }

    /// The room above the text as it is laid out now.
    pub(super) fn outline_text_top(&self) -> f32 {
        self.outline_state.slot_margin
    }

    /// The height of the breadcrumbs row, nothing while it is away.
    pub(super) fn outline_crumbs_height(&self) -> f32 {
        if self.outline_state.crumbs_shown {
            CRUMB_H
        } else {
            0.0
        }
    }

    /// Keeps the editor slot's top inset, even after `documents_mount` styled the slot again.
    fn outline_keep_slot_margin(&mut self, top: f32) {
        let current = self
            .editor_slot
            .and_then(|slot| {
                self.read_center_ui(|ui| ui.style(slot).filter(|s| s.fill != Fill::None).map(|s| s.margin.top))
                    .flatten()
            })
            .unwrap_or(self.outline_state.slot_margin);
        if (current - top).abs() > 0.01 {
            self.outline_state.slot_margin = top;
            self.outline_set_slot_margin(top);
        }
    }

    /// The editor, its split pane and the diff viewer start under the rows above them.
    fn outline_set_slot_margin(&mut self, top: f32) {
        let slots = [
            self.editor_slot,
            self.documents_secondary_slot(),
            self.documents_diff_slot(),
        ];
        if slots[0].is_none() {
            return;
        }
        self.with_center_ui(|ui| {
            for slot in slots.into_iter().flatten() {
                // A pane with a place of its own is put below the rows by whoever gives it that place.
                if let Some(style) = ui.style_mut(slot).filter(|style| style.fill != Fill::None) {
                    style.margin = Insets::new(
                        style.margin.left,
                        top,
                        style.margin.right,
                        style.margin.bottom,
                    );
                }
            }
        });
        self.layout_dirty = true;
    }

    /// Places the breadcrumbs at the top of each editor. Call from `fit_layout` with the centre body rectangle.
    pub(super) fn outline_layout_crumbs(&mut self, body: Rect) {
        let shown = self.outline_state.crumbs_shown && !body.is_empty();
        let top = if body.is_empty() { 0.0 } else { self.outline_editor_top(shown) };
        self.outline_keep_slot_margin(top);
        for group in [0, 1] {
            let place = self.documents_group_place(group);
            let is_there = shown && !place.is_empty();
            let row = Rect::new(body.x + place.x, body.y + place.y, place.width, CRUMB_H);
            self.outline_place_crumbs(group, if is_there { row } else { Rect::ZERO });
        }
    }

    /// What the breadcrumbs of a group say and where they are, empty while they aren't there.
    #[cfg(test)]
    pub(super) fn outline_crumbs_of(&self, group: usize) -> (String, Rect) {
        let bar = &self.outline_state.crumbs[group];
        let place = bar.placed.map_or(Rect::ZERO, |(place, _)| place);
        let texts: Vec<_> = bar.key.split('\u{1}').filter_map(|crumb| Some(crumb.split_once(':')?.1)).collect();
        (if place.is_empty() { String::new() } else { texts.join(" > ") }, place)
    }

    /// Places the breadcrumbs of a group in `row`, or puts them away when there is none.
    fn outline_place_crumbs(&mut self, group: usize, row: Rect) {
        let bar = &mut self.outline_state.crumbs[group];
        let key = (row, bar.pieces.len());
        if bar.placed.replace(key) == Some(key) {
            return;
        }
        let at = |x: f32, y: f32, size: Vec2| Style {
            anchor: Origin::TopLeft,
            pivot: Some(Origin::TopLeft),
            position: vec2(x, y),
            size,
            ..Style::default()
        };
        if let Some(background) = bar.background {
            self.ui.set_visible(background, !row.is_empty());
            self.ui.set_style(background, at(row.x, row.y, vec2(row.width, CRUMB_H)));
            self.ui.set_z(background, 1);
        }
        let mut x = row.x + CRUMB_LEFT;
        for Piece { id, width, .. } in &bar.pieces {
            let fits = !row.is_empty() && x + width <= row.right();
            self.ui.set_visible(*id, fits);
            if fits {
                self.ui.set_style(*id, at(x, row.y + CRUMB_PAD_Y, vec2(*width, CRUMB_H - CRUMB_PAD_Y * 2.0)));
                self.ui.set_z(*id, 2);
                x += width;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::app::panel_tests::with_an_edge;
    use crate::app::shortcut_tests::app;

    /// The last name in a long file is at the lower edge and not below it.
    #[test]
    fn the_list_of_the_outline_ends_at_the_status_bar() {
        for scale in [1.0, 2.0] {
            let (mut window, folder, edge) = with_an_edge("outline-end", scale);
            app(&mut window).outline_toggle();
            window.frame();
            window.comes_to_rest();
            let hex = app(&mut window);
            let list = hex.outline_state.widgets.as_ref().expect("the outline").list;
            let place = hex.with_sidebar_ui(|ui| ui.bounds(list)).flatten().expect("its place");
            assert!(place.height > 100.0, "it has no room, {place:?}");
            assert!(place.bottom() <= edge + 0.5, "it goes to {}, the edge is at {edge}, scale {scale}", place.bottom());
            drop(window);
            let _ = std::fs::remove_dir_all(folder);
        }
    }
}
