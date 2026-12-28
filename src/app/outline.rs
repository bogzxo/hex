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
//! The outline is a part of the Explorer below its tree, see `sections.rs`.

mod panel;

use std::path::Path;
use std::sync::mpsc::{Receiver, TryRecvError};

use horizon::prelude::*;
use horizon_core::Insets;
use horizon_layout::{Fill, Style};
use horizon_syntax::SyntaxKind;
use horizon_ui::{Action, WidgetId};

use super::sections::Part;
use super::HexApp;
use self::panel::{Item, LEAVE, Order};
pub(super) use self::panel::OutlinePanel;
use crate::editor::{Crumb, CrumbKind, CrumbTarget, EditorTab, OutlineCrumb, TabId};
use horizon_ui::look::files::kind_of;
use crate::bridge::SidebarView;
use horizon_ui::controls::Breadcrumbs;
use horizon_ui::look::{height, space};
use horizon_ui::theme::Tone;
use crate::tools::output::count_diagnostics;
use crate::words::counted;
use crate::search::{SymbolEntry, SymbolKind, first_document_symbols};

/// How long the typing has to stop before the outline is worked out again.
const SETTLE_SECS: f32 = 0.3;
/// Height of the breadcrumbs row, in the UI's units.
pub(super) const CRUMB_H: f32 = height::CHIP + space::NEAR;
/// What the list is cut to, so a generated file does not make a list of a hundred thousand rows.
const MOST_ITEMS: usize = 3000;
/// Longer files show their outline a moment after their text.
const LONG_LINES: usize = 20_000;
/// The declarations of a longer file are read on a thread.
const READ_AT_ONCE: usize = 2_000;

/// The breadcrumbs of one editor group, and what a press on each of its words is for.
#[derive(Default)]
struct CrumbBar {
    row: Option<WidgetId>,
    targets: Vec<CrumbTarget>,
    key: String,
    /// The tab that the declarations are of, and they themselves.
    tab: Option<TabId>,
    outline: Vec<OutlineCrumb>,
    /// Where the row was last placed.
    placed: Option<Rect>,
}

/// Per-instance state of the outline and the breadcrumbs. [`Default`] is cheap and does no I/O.
#[derive(Default)]
pub(super) struct OutlineState {
    tab: Option<TabId>,
    version: u64,
    settle: f32,
    dirty: bool,
    caret_line: usize,
    /// One row for each editor group. Without a split only the first is there.
    crumbs: [CrumbBar; 2],
    crumbs_shown: bool,
    /// The room above the text as it is laid out.
    slot_margin: f32,
    crumb_probe: Option<CrumbProbe>,
    reading: Option<Reading>,
}

/// The declarations of a long file on their way from a thread, and which text they are of.
struct Reading {
    tab: TabId,
    version: u64,
    symbols: Receiver<Vec<SymbolEntry>>,
}

/// Where the language of a tab's text is seen, its file or only its name.
fn from_path(tab: &EditorTab) -> &Path {
    tab.path().unwrap_or_else(|| Path::new(tab.name()))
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

/// The icon of a kind of declaration, and the color its name has in the code.
pub(super) const fn sign_of(kind: SymbolKind) -> (&'static str, SyntaxKind) {
    match kind {
        SymbolKind::Class => ("symbol-class", SyntaxKind::Class),
        SymbolKind::Interface | SymbolKind::Trait => ("symbol-interface", SyntaxKind::Interface),
        SymbolKind::Struct => ("symbol-struct", SyntaxKind::Struct),
        SymbolKind::Enum => ("symbol-enum", SyntaxKind::Enum),
        SymbolKind::Function | SymbolKind::Method => ("symbol-method", SyntaxKind::Call),
        SymbolKind::Property => ("symbol-property", SyntaxKind::Property),
        SymbolKind::Field => ("symbol-field", SyntaxKind::Property),
        SymbolKind::Constant => ("symbol-constant", SyntaxKind::Constant),
        SymbolKind::Variable => ("symbol-variable", SyntaxKind::Name),
        SymbolKind::Module => ("symbol-module", SyntaxKind::Type),
        SymbolKind::Entity => ("symbol-object", SyntaxKind::Class),
        SymbolKind::Event => ("symbol-event", SyntaxKind::Call),
        SymbolKind::Implementation => ("symbol-structure", SyntaxKind::Type),
        SymbolKind::Other => ("symbol-misc", SyntaxKind::Name),
    }
}

impl HexApp {
    /* ---------------------------------------------------------------------------------------- */
    /* Build                                                                                    */
    /* ---------------------------------------------------------------------------------------- */

    /// What the caret is in, for the line that the outline is folded into.
    pub(super) fn outline_says(&self) -> String {
        self.outline_read(|outline| outline.followed().map(|item| item.name.clone())).flatten().unwrap_or_default()
    }

    pub(super) fn outline_panel(&self) -> Option<WidgetId> {
        self.sections_body(Part::Outline)
    }

    fn outline_read<R>(&self, read: impl FnOnce(&OutlinePanel) -> R) -> Option<R> {
        let id = self.outline_panel()?;
        self.read_sidebar_ui(|ui| ui.get::<OutlinePanel>(id).map(read)).flatten()
    }

    fn outline_with<R>(&mut self, does: impl FnOnce(&mut OutlinePanel) -> R) -> Option<R> {
        let id = self.outline_panel()?;
        self.with_sidebar_ui(|ui| ui.get_mut::<OutlinePanel>(id).map(does)).flatten()
    }

    /* ---------------------------------------------------------------------------------------- */
    /* Show / hide                                                                              */
    /* ---------------------------------------------------------------------------------------- */

    /// `Ctrl+Shift+O`: opens the outline below the Explorer, or folds it.
    pub(super) fn outline_toggle(&mut self) {
        if self.sections_shows(Part::Outline) {
            self.sections_open(Part::Outline, false);
            self.focus_center();
            return;
        }
        self.reveal_sidebar_view(SidebarView::Explorer);
        self.sections_open(Part::Outline, true);
        // What it is about is on its way with the next frame, and a name can be typed before.
        self.sections_tick();
        self.outline_take_keyboard();
    }

    /// A name can be typed at once.
    pub(super) fn outline_take_keyboard(&mut self) {
        self.sidebar_take_keyboard(self.outline_panel());
        self.outline_with(|outline| outline.take_keyboard());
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
        let symbols = match settled {
            true if crumbs_wanted => self.outline_read_symbols(id, version),
            true => Some(Vec::new()),
            false => self.outline_symbols_read(id, version),
        };
        let settled = symbols.is_some();
        if let Some(symbols) = symbols {
            self.outline_set_items(symbols);
        }

        if caret_moved || settled {
            self.outline_follow();
        }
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

    /// The declarations of the active document. Those of a long one come later, see
    /// [`outline_symbols_read`](Self::outline_symbols_read).
    fn outline_read_symbols(&mut self, id: TabId, version: u64) -> Option<Vec<SymbolEntry>> {
        self.outline_state.reading = None;
        let read = self.read_active_editor(|tab, widget| {
            let (from, name) = (from_path(tab), tab.name());
            let document = widget.document();
            if document.line_count() <= READ_AT_ONCE {
                return Ok(first_document_symbols(from, name, document.lines(), MOST_ITEMS));
            }
            let (from, name, text) = (from.to_path_buf(), name.to_owned(), document.text());
            let (answer, symbols) = crate::answers::channel();
            let work = move || {
                let lines: Vec<&str> = text.split('\n').collect();
                // Nobody listens any more when the text changed in the meantime.
                let _ = answer.send(first_document_symbols(&from, &name, &lines, MOST_ITEMS));
            };
            match std::thread::Builder::new().name("outline".to_owned()).spawn(work) {
                Ok(_) => Err(symbols),
                Err(_) => Ok(first_document_symbols(from_path(tab), tab.name(), document.lines(), MOST_ITEMS)),
            }
        });
        match read? {
            Ok(symbols) => Some(symbols),
            Err(symbols) => {
                self.outline_state.reading = Some(Reading { tab: id, version, symbols });
                None
            }
        }
    }

    /// The declarations from the thread, once they are there. Those of an older text are thrown away.
    fn outline_symbols_read(&mut self, id: TabId, version: u64) -> Option<Vec<SymbolEntry>> {
        drop(self.outline_state.reading.take_if(|reading| (reading.tab, reading.version) != (id, version)));
        let symbols = self.outline_state.reading.as_ref()?.symbols.try_recv();
        if matches!(symbols, Err(TryRecvError::Empty)) {
            return None;
        }
        self.outline_state.reading = None;
        symbols.ok()
    }

    /// The side bar is there now, and the outline in it is empty.
    pub(super) fn outline_read_again(&mut self) {
        (self.outline_state.dirty, self.outline_state.settle) = (true, SETTLE_SECS);
    }

    fn outline_forget(&mut self) {
        self.outline_state.crumb_probe = None;
        self.outline_state.reading = None;
        if self.outline_state.tab.take().is_some() || self.outline_read(|outline| outline.items().is_empty()) == Some(false) {
            self.outline_with(|outline| {
                outline.set_items(Vec::new());
                outline.follow(None);
            });
        }
    }

    fn outline_set_items(&mut self, symbols: Vec<SymbolEntry>) {
        let group = self.editor.group_in_use();
        let depth = |symbol: &SymbolEntry| usize::from(!symbol.container.is_empty());
        let crumb = |symbol: &SymbolEntry| OutlineCrumb {
            name: symbol.name.clone(),
            line: symbol.line,
            column: symbol.column,
            depth: depth(symbol),
        };
        let st = &mut self.outline_state;
        st.crumbs[group].tab = st.tab;
        st.crumbs[group].outline = symbols.iter().map(crumb).collect();
        let items = symbols.into_iter().map(|symbol| Item {
            depth: depth(&symbol),
            name: symbol.name,
            line: symbol.line,
            column: symbol.column,
            kind: symbol.kind,
        });
        let items = items.collect();
        self.outline_with(|outline| outline.set_items(items));
    }

    /// The declaration the caret is in.
    fn outline_follow(&mut self) {
        let caret = self.outline_state.caret_line;
        let follow = |outline: &OutlinePanel| outline.items().iter().rposition(|item| item.line <= caret);
        if let Some(follow) = self.outline_read(follow) {
            self.outline_with(|outline| outline.follow(follow));
        }
    }

    /* ---------------------------------------------------------------------------------------- */
    /* Actions                                                                                  */
    /* ---------------------------------------------------------------------------------------- */

    /// What the outline in the side bar asks. `true` when `widget` is it.
    pub(super) fn outline_handle_pane_action(&mut self, widget: WidgetId, action: &Action) -> bool {
        if self.outline_panel() != Some(widget) {
            return false;
        }
        match action {
            Action::Selected(at) => {
                let place = self.outline_read(|outline| outline.items().get(*at).map(|item| (item.line, item.column)));
                if let Some((line, column)) = place.flatten() {
                    self.outline_go(line, column);
                }
            }
            Action::Custom(asks) if asks == LEAVE => self.focus_center(),
            _ => {}
        }
        true
    }

    /// Puts the caret on a declaration and gives the editor the keyboard.
    fn outline_go(&mut self, line: usize, column: usize) {
        self.with_editor(|ed| ed.go_to_position(line, column));
        self.mount_active_editor();
        self.focus_center();
    }

    /// Clicks on the breadcrumbs (top-level Ui). `true` when `widget` is one of the rows.
    pub(super) fn outline_handle_action(&mut self, widget: WidgetId, action: &Action) -> bool {
        let Some(group) = self.outline_state.crumbs.iter().position(|bar| bar.row == Some(widget)) else {
            return false;
        };
        if let Action::Selected(at) = action {
            let target = self.outline_state.crumbs[group].targets.get(*at).cloned().unwrap_or(CrumbTarget::None);
            // What is said of a file is done in the editor that shows it.
            if target != CrumbTarget::None
                && group != self.editor.group_in_use()
                && let Some(tab) = self.editor.shown_in_group(group)
            {
                self.documents_show_in(group, tab);
            }
            match target {
                CrumbTarget::RevealFile => {
                    // The explorer, shown (never toggled away), with the file selected in it.
                    self.reveal_sidebar_view(SidebarView::Explorer);
                    self.workspace_reveal_active_file();
                }
                CrumbTarget::Symbol { line, column } => self.outline_go(line, column),
                CrumbTarget::None => {}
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
                let order = match cmd {
                    "dawn.outline_sort_name" => Order::Name,
                    "dawn.outline_sort_kind" => Order::Kind,
                    _ => Order::Position,
                };
                self.outline_with(|outline| outline.set_order(order));
                if !self.sections_shows(Part::Outline) {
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
    }

    /// Gives the rows the words for the documents on show when they changed, and shows or hides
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
            self.outline_say_at_end(group);
        }
        self.outline_show_crumbs(true);
    }

    /// Says at the end of the row how much is wrong in the file of the group, and where nothing is, how often the declaration the
    /// caret is in is used.
    pub(super) fn outline_say_at_end(&mut self, group: usize) {
        let Some(row) = self.outline_state.crumbs[group].row else { return };
        let tab = self.editor.shown_in_group(group).and_then(|id| self.editor.tab_by_id(id));
        let path = tab.and_then(|(_, tab)| tab.path());
        let here = self.editor.shared_diagnostics().iter().filter(|item| path == Some(&*item.path)).cloned();
        let says = match count_diagnostics(&here.collect::<Vec<_>>()) {
            (0, 0) => (self.outline_uses(group, path).unwrap_or_default().to_owned(), Tone::Neutral),
            (0, warnings) => (counted(warnings, "warning"), Tone::Warning),
            (errors, _) => (counted(errors, "error"), Tone::Danger),
        };
        // Only to look at it doesn't draw anything again.
        if self.ui.get::<Breadcrumbs>(row).is_some_and(|row| row.says() != (&*says.0, says.1))
            && let Some(row) = self.ui.get_mut::<Breadcrumbs>(row)
        {
            row.say(says.0, says.1);
        }
    }

    /// "2 references" for the last name of the row, once the language server has said that above its line.
    fn outline_uses(&self, group: usize, path: Option<&Path>) -> Option<&str> {
        let Some(CrumbTarget::Symbol { line, .. }) = self.outline_state.crumbs[group].targets.last() else {
            return None;
        };
        let known = self.tools_state.extras.lenses.as_ref().filter(|known| !known.stale && known.path.as_deref() == path)?;
        let uses = |lens: &&horizon_tooling::CodeLens| lens.line as usize == *line && lens.title.contains("reference");
        known.items.iter().find(uses).map(|lens| lens.title.as_str())
    }

    /// Puts the crumbs of a group there, unless they are the ones that are there.
    fn outline_set_crumbs(&mut self, group: usize, crumbs: &[Crumb]) {
        let key = crumbs
            .iter()
            .map(|c| format!("{:?}:{}", c.kind, c.text))
            .collect::<Vec<_>>()
            .join("\u{1}");
        // The folders are one word. A declaration can be in another line now although all words are the same.
        let folders = crumbs.iter().take_while(|crumb| crumb.kind == CrumbKind::Folder).count();
        let targets = crumbs.iter().skip(folders.saturating_sub(1)).map(|crumb| crumb.target.clone());
        self.outline_state.crumbs[group].targets = targets.collect();
        if key != self.outline_state.crumbs[group].key {
            self.outline_build_crumbs(group, crumbs);
            self.outline_state.crumbs[group].key = key;
            self.layout_dirty = true;
        }
    }

    fn outline_build_crumbs(&mut self, group: usize, crumbs: &[Crumb]) {
        // The folders are one place, and a press of it shows the file in the Explorer.
        let folders = crumbs.iter().take_while(|crumb| crumb.kind == CrumbKind::Folder).count();
        let way = crumbs[..folders].iter().map(|crumb| &*crumb.text).collect::<Vec<_>>().join(" / ");
        let rest = crumbs[folders..].iter().map(|crumb| match crumb.kind {
            CrumbKind::File => kind_of(Path::new(&crumb.text)).1,
            _ => &*crumb.text,
        });
        let words = Some(way.as_str()).filter(|way| !way.is_empty()).into_iter().chain(rest);
        let bar = &mut self.outline_state.crumbs[group];
        let row = *bar.row.get_or_insert_with(|| self.ui.add(Breadcrumbs::new().bar()));
        bar.placed = None;
        if let Some(row) = self.ui.get_mut::<Breadcrumbs>(row) {
            row.set(words);
        }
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

    /// The room above the text: the breadcrumbs row when it shows and the line that says what is missing.
    fn outline_editor_top(&self, crumbs: bool) -> f32 {
        let crumbs = if crumbs { CRUMB_H } else { 0.0 };
        crumbs + self.guidance_bar_height()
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
        let place = bar.placed.unwrap_or(Rect::ZERO);
        let texts: Vec<_> = bar.key.split('\u{1}').filter_map(|crumb| Some(crumb.split_once(':')?.1)).collect();
        (if place.is_empty() { String::new() } else { texts.join(" > ") }, place)
    }

    /// Places the breadcrumbs of a group in `row`, or puts them away when there is none.
    fn outline_place_crumbs(&mut self, group: usize, row: Rect) {
        let bar = &mut self.outline_state.crumbs[group];
        if bar.placed.replace(row) == Some(row) {
            return;
        }
        if let Some(id) = bar.row {
            self.ui.set_visible(id, !row.is_empty());
            let style = Style {
                anchor: Origin::TopLeft,
                pivot: Some(Origin::TopLeft),
                position: row.min(),
                size: row.size(),
                ..Style::default()
            };
            self.ui.set_style(id, style);
            self.ui.set_z(id, 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::{Breadcrumbs, Tone};
    use crate::app::panel_tests::with_an_edge;
    use crate::app::shortcut_tests::{app, with_a_file};
    use crate::app::typing_tests::Window;
    use crate::bridge::{DiagnosticItem, Severity};

    /// The last name in a long file is at the lower edge and not below it.
    #[test]
    fn the_list_of_the_outline_ends_at_the_status_bar() {
        for scale in [1.0, 2.0] {
            let (mut window, folder, edge) = with_an_edge("outline-end", scale);
            // A part is only as high as its lines, so there have to be many.
            let many: String = (0..80).map(|number| format!("fn number_{number}() {{}}\n")).collect();
            app(&mut window).with_mounted_editor(|code| code.document_mut().set_text(many));
            app(&mut window).outline_toggle();
            let end = Instant::now() + Duration::from_secs(20);
            let names = |window: &mut Window| app(window).outline_read(|outline| outline.items().len()).unwrap_or(0);
            while names(&mut window) < 80 {
                assert!(Instant::now() < end, "{} names", names(&mut window));
                window.frame();
                std::thread::sleep(Duration::from_millis(5));
            }
            window.frame();
            window.comes_to_rest();
            let hex = app(&mut window);
            let list = hex.outline_panel().expect("the outline");
            let place = hex.with_sidebar_ui(|ui| ui.bounds(list)).flatten().expect("its place");
            assert!(place.height > 100.0, "it has no room, {place:?}");
            assert!(place.bottom() <= edge + 0.5, "it goes to {}, the edge is at {edge}, scale {scale}", place.bottom());
            drop(window);
            let _ = std::fs::remove_dir_all(folder);
        }
    }

    /// A long file has its declarations read on a thread, and those of the text from before an edit are never shown.
    #[test]
    fn the_outline_of_a_long_file_comes_from_a_thread() {
        let (mut window, folder) = with_a_file("outline-long");
        let hex = app(&mut window);
        let many: String = (0..super::READ_AT_ONCE + 10).map(|number| format!("fn number_{number}() {{}}\n")).collect();
        hex.with_mounted_editor(|code| code.document_mut().set_text(many));
        let place = |hex: &mut crate::HexApp| {
            hex.read_active_editor(|tab, code| (tab.id(), code.document().version())).expect("the file")
        };
        let (tab, version) = place(hex);
        assert!(hex.outline_read_symbols(tab, version).is_none(), "it isn't read on this thread");
        hex.with_mounted_editor(|code| code.insert_text("fn first() {}\n"));
        let (tab, changed) = place(hex);
        assert!(hex.outline_symbols_read(tab, changed).is_none() && hex.outline_state.reading.is_none(), "the text is another one");

        assert!(hex.outline_read_symbols(tab, changed).is_none());
        let end = Instant::now() + Duration::from_secs(20);
        let symbols = loop {
            if let Some(symbols) = hex.outline_symbols_read(tab, changed) {
                break symbols;
            }
            assert!(hex.outline_state.reading.is_some() && Instant::now() < end, "the thread says nothing");
            std::thread::sleep(Duration::from_millis(5));
        };
        assert_eq!(symbols.len(), super::READ_AT_ONCE + 11);
        assert!(symbols.iter().any(|symbol| symbol.name == "first"));
        drop(window);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn the_row_says_how_often_the_declaration_is_used_and_what_is_wrong_before_that() {
        let (mut window, folder) = with_a_file("outline-uses");
        let file = folder.join("project/main.rs");
        app(&mut window).open_file_at(file.clone(), Some(2), Some(5));
        window.frame();
        app(&mut window).intelligence_answer_lenses(&[0]);
        let said = |window: &mut Window| {
            let hex = app(window);
            let row = hex.outline_state.crumbs[hex.editor.group_in_use()].row?;
            let (says, tone) = hex.ui.get::<Breadcrumbs>(row)?.says();
            Some((says.to_owned(), tone))
        };
        let end = Instant::now() + Duration::from_secs(20);
        while said(&mut window) != Some(("2 references".to_owned(), Tone::Neutral)) {
            assert!(Instant::now() < end, "{:?}, {:?}", said(&mut window), app(&mut window).outline_crumbs_of(0));
            window.frame();
            std::thread::sleep(Duration::from_millis(5));
        }
        let wrong = DiagnosticItem {
            path: file,
            line: 1,
            column: 4,
            length: 3,
            message: "nothing is called one".to_owned(),
            severity: Severity::Error,
            source: String::new(),
        };
        let hex = app(&mut window);
        hex.with_editor(|ed| ed.set_shared_diagnostics(vec![wrong].into()));
        hex.outline_say_at_end(hex.editor.group_in_use());
        assert_eq!(said(&mut window), Some(("1 error".to_owned(), Tone::Danger)));
        let _ = std::fs::remove_dir_all(folder);
    }
}
