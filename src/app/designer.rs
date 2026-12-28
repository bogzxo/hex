//! The designer of layouts in the app: a `.hor` layout as its code, as a design, or as both beside each other, which is one choice at
//! the right end of the tabs. The designer itself is `crate::designer`.
//!
//! The editor has the document. The designer reads its text and writes what it changes back into it as one small change, so undo, the
//! mark of an unsaved file and the language server see an ordinary edit. Nothing here reads or writes the file.
//!
//! A layout of a folder that nobody trusts is drawn from its text and runs nothing. In a trusted one the engine builds it.
//!
//! The designer asks the HIDL server for the parts of the layout, the values of its preview, colors and images, and has it make the
//! changes. It queues its questions, and this file sends them and hands back the answers, which are taken out of
//! `tools_state.intelligence.extension_events` by the ids of their requests.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use horizon_text::TextPosition;
use horizon_tooling::CustomError;

use horizon::layout::{Fill, Style};
use horizon::prelude::*;
use horizon::ui::editor::CodeEditor;
use horizon::ui::{Ui, WidgetId};

use super::ask::Question;
use crate::bridge::{AppAction, CommandDescriptor};
use crate::designer::arrange::{Align, Spread};
use crate::designer::extras::ViewState;
use crate::designer::view::{Command, Designer, Pick, is_in_project};
use crate::designer::{DesignerAction, DesignerView, ServiceRequest, Trust, WireError, write_into};
use crate::dock::DockWorkbenchHost;
use crate::editor::TabId;
use crate::tools::lsp::RequestId;
use crate::tools::{ExtensionEvent, ExtensionRoute, HIDL_SERVER_NAME};

/// How much of the center the code keeps when it is shown beside the designer.
const CODE_SHARE: f32 = 0.45;

/// What a tab with a layout shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mode {
    /// The designer is kept for when it comes back.
    Code,
    /// The code at the left and the design at the right.
    Both,
    Design,
}

impl Mode {
    fn shows_designer(self) -> bool {
        !matches!(self, Self::Code)
    }

    /// The one that the key for the next view goes to.
    pub(super) const fn next(self) -> Self {
        match self {
            Self::Code => Self::Both,
            Self::Both => Self::Design,
            Self::Design => Self::Code,
        }
    }
}

/// One tab's designer.
struct Pane {
    widget: WidgetId,
    /// The layout's file, to keep how it was looked at for when it is opened again.
    path: PathBuf,
    mode: Mode,
    /// The version of the editor's document the designer last read or wrote.
    fed: Option<u64>,
    /// The drag in the designer that wrote it. What the same drag writes next is the same step of undo.
    fed_by: Option<u64>,
    applied: Option<Rect>,
    /// Somebody said that this one layout may run, which is in no folder that is open.
    is_allowed: bool,
    /// Where the editor's caret was when the designer was last told.
    last_caret: Option<TextPosition>,
    /// The version of the document a save was last looked for at.
    save_probe: Option<u64>,
    /// Whether the folders pictures are looked for in were given to the designer.
    roots_given: bool,
    /// Whether the server was started for this tab already.
    lsp_start_tried: bool,
}

/// The designers of the layouts that are open. There are none before the first is shown.
#[derive(Default)]
pub(super) struct DesignerState {
    panes: HashMap<TabId, Pane>,
    slot_rect: Option<Rect>,
    focus_pending: bool,
    /// Requests of the designer's that are out.
    inflight: HashMap<RequestId, (TabId, ServiceRequest)>,
    /// Code the designer copied or cut, waiting for the host to put it on the clipboard.
    clipboard: Vec<String>,
    /// How each layout was last looked at (zoom, pan, grid, guides, locks), by file, for this run.
    view_states: HashMap<PathBuf, ViewState>,
}

/// What the center shows for the active tab.
#[derive(Clone, PartialEq)]
enum View {
    None,
    Designer { id: TabId, path: PathBuf },
}

/// What a frame of the designer wants the app to do, once the center `Ui` is let go of.
enum Outcome {
    Show { line: usize, column: usize },
    RequestTrust(TabId),
    Clipboard(String),
    DebugLayout,
    RunLivePreview,
}

/// The commands of the designer that do what a menu of its own does too.
const COMMANDS: &[(&str, &str, Pick)] = &[
    ("designer.zoom_in", "Layout Designer: Zoom In", Pick::Do(Command::ZoomIn)),
    ("designer.zoom_out", "Layout Designer: Zoom Out", Pick::Do(Command::ZoomOut)),
    ("designer.zoom_fit", "Layout Designer: Fit to Window", Pick::Do(Command::Fit)),
    ("designer.show_source", "Layout Designer: Show Selection in Code", Pick::Do(Command::ShowSource)),
    ("designer.run_code", "Layout Designer: Live Preview", Pick::Do(Command::Trust)),
    ("designer.data_only", "Layout Designer: Static Preview", Pick::Do(Command::TextOnly)),
    ("designer.toggle_grid", "Layout Designer: Toggle Snap to Grid", Pick::Do(Command::Grid)),
    ("designer.toggle_guides", "Layout Designer: Toggle Smart Guides", Pick::Do(Command::Snap)),
    ("designer.screen_check", "Layout Designer: Check All Screen Sizes", Pick::Do(Command::ScreenCheck)),
    ("designer.check_contrast", "Layout Designer: Check Text Contrast", Pick::Do(Command::Contrast)),
    ("designer.check_bindings", "Layout Designer: Check Bindings", Pick::Do(Command::Bindings)),
    ("designer.rename_locale_key", "Layout Designer: Rename Language Key", Pick::Do(Command::RenameKey)),
    ("designer.cycle_backdrop", "Layout Designer: Change Canvas Background", Pick::Do(Command::NextGround)),
    ("designer.select_all", "Layout Designer: Select All", Pick::Do(Command::SelectAll)),
    ("designer.deselect_all", "Layout Designer: Deselect All", Pick::Do(Command::SelectNone)),
    ("designer.group", "Layout Designer: Group in Stack", Pick::Do(Command::GroupStack)),
    ("designer.group_panel", "Layout Designer: Group in Panel", Pick::Do(Command::GroupPanel)),
    ("designer.toggle_lock", "Layout Designer: Toggle Lock", Pick::Do(Command::Lock)),
    ("designer.toggle_hide", "Layout Designer: Toggle Visibility", Pick::Do(Command::Hide)),
    ("designer.unlock_all", "Layout Designer: Unlock All", Pick::Do(Command::UnlockAll)),
    ("designer.show_all_hidden", "Layout Designer: Show All", Pick::Do(Command::ShowAll)),
    ("designer.align_left", "Layout Designer: Align Left", Pick::Align(Align::Left)),
    ("designer.align_right", "Layout Designer: Align Right", Pick::Align(Align::Right)),
    ("designer.align_top", "Layout Designer: Align Top", Pick::Align(Align::Top)),
    ("designer.align_bottom", "Layout Designer: Align Bottom", Pick::Align(Align::Bottom)),
    ("designer.align_center_across", "Layout Designer: Align Horizontal Centers", Pick::Align(Align::CenterAcross)),
    ("designer.align_center_down", "Layout Designer: Align Vertical Centers", Pick::Align(Align::CenterDown)),
    ("designer.distribute_across", "Layout Designer: Distribute Horizontally", Pick::Spread(Spread::Across)),
    ("designer.distribute_down", "Layout Designer: Distribute Vertically", Pick::Spread(Spread::Down)),
];

struct Parts<'a> {
    ui: &'a mut Ui,
    state: &'a mut DesignerState,
    window_body: Rect,
}

fn pane_style(r: Rect) -> Style {
    Style {
        anchor: Origin::TopLeft,
        pivot: Some(Origin::TopLeft),
        position: vec2(r.x, r.y),
        size: vec2(r.width.max(0.0), r.height.max(0.0)),
        fill: Fill::None,
        ..Default::default()
    }
}

fn fill_both() -> Style {
    Style {
        anchor: Origin::TopLeft,
        pivot: Some(Origin::TopLeft),
        fill: Fill::Both,
        ..Default::default()
    }
}

fn set_shown(ui: &mut Ui, id: WidgetId, visible: bool) {
    if ui.is_visible(id) != visible {
        ui.set_visible(id, visible);
    }
}

/// Where the view state of a layout is kept: a file named by a hash of the layout's path, in the app's data folder.
fn view_state_file(path: &Path) -> Option<PathBuf> {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    path.hash(&mut hasher);
    Some(
        super::session::rust_hex_data_dir()?
            .join("designer-views")
            .join(format!("{:016x}.txt", hasher.finish())),
    )
}

/// Writes how a layout was looked at. A folder that can't be written is not worth a message.
fn save_view_state(path: &Path, state: &ViewState) {
    if let Some(file) = view_state_file(path) {
        if let Some(folder) = file.parent() {
            let _ = std::fs::create_dir_all(folder);
        }
        let _ = std::fs::write(file, state.to_text());
    }
}

fn load_view_state(path: &Path) -> Option<ViewState> {
    let text = std::fs::read_to_string(view_state_file(path)?).ok()?;
    Some(ViewState::from_text(&text))
}

fn is_layout_path(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("hor"))
}

/// A failure of one of the designer's requests, as the designer reads it.
fn wire_error(error: &CustomError) -> WireError {
    match error {
        CustomError::Remote(remote) => {
            WireError::from_remote(remote.code, &remote.message, remote.data.as_ref())
        }
        other => WireError::unreachable(other.message()),
    }
}

fn same_path(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// The code's share of the center and the designer's, side by side.
fn split(body: Rect) -> (Rect, Rect) {
    let code = (body.width * CODE_SHARE).floor();
    (
        Rect::new(body.x, body.y, code, body.height),
        Rect::new(
            body.x + code + 1.0,
            body.y,
            (body.width - code - 1.0).max(0.0),
            body.height,
        ),
    )
}

impl Parts<'_> {
    /// Brings the designer widgets in line with `view`: shows the active one where it belongs, keeps it and the
    /// editor's document in step, and gathers what it asks of the app.
    fn apply(
        &mut self,
        view: &View,
        slot: Option<WidgetId>,
        split_editor: bool,
        crumb_top: f32,
        clean: Option<bool>,
        is_trusted: bool,
    ) -> Vec<Outcome> {
        let ui = &mut *self.ui;
        let st = &mut *self.state;
        // Below the breadcrumbs and the other lines above the text.
        let body = Rect::new(
            0.0,
            crumb_top,
            self.window_body.width,
            (self.window_body.height - crumb_top).max(0.0),
        );
        let usable = body.width > 1.0 && body.height > 1.0;
        let mut out = Vec::new();

        let active = match view {
            View::Designer { id, .. } => Some(*id),
            View::None => None,
        };
        for (id, pane) in &st.panes {
            let show = usable && Some(*id) == active && pane.mode.shows_designer();
            set_shown(ui, pane.widget, show);
        }

        let mut code_rect: Option<Rect> = None;
        if let (View::Designer { id, .. }, true) = (view, usable)
            && let Some(pane) = st.panes.get_mut(id)
        {
            let rect = match pane.mode {
                Mode::Both => {
                    let (code, designer) = split(body);
                    code_rect = Some(code);
                    designer
                }
                Mode::Design | Mode::Code => body,
            };
            if pane.applied != Some(rect) {
                ui.set_style(pane.widget, pane_style(rect));
                pane.applied = Some(rect);
            }
            let trust = if is_trusted || pane.is_allowed { Trust::Trusted } else { Trust::Untrusted };
            if ui.get::<DesignerView>(pane.widget).is_some_and(|designer| designer.trust() != trust)
                && let Some(designer) = ui.get_mut::<DesignerView>(pane.widget)
            {
                designer.set_trust(trust);
            }

            if let Some(slot) = slot {
                // What was typed in the editor reaches the designer
                let version = ui.get::<CodeEditor>(slot).map(|e| e.document().version());
                if let Some(version) = version
                    && pane.fed != Some(version)
                    && let Some(text) = ui.get::<CodeEditor>(slot).map(|e| e.document().text())
                {
                    pane.fed = Some(version);
                    if let Some(designer) = ui.get_mut::<DesignerView>(pane.widget) {
                        designer.sync_text(&text);
                    }
                }

                // The caret of the editor reaches the designer, and the designer follows it while the code is beside it
                let version_now = ui.get::<CodeEditor>(slot).map(|e| e.document().version());
                let follows = pane.mode == Mode::Both;
                if ui.get::<DesignerView>(pane.widget).is_some_and(|designer| designer.follow_caret() != follows)
                    && let Some(designer) = ui.get_mut::<DesignerView>(pane.widget)
                {
                    designer.set_follow_caret(follows);
                }
                if follows
                    && let Some(caret) = ui.get::<CodeEditor>(slot).map(|e| e.caret_position())
                    && pane.last_caret != Some(caret)
                {
                    pane.last_caret = Some(caret);
                    if let Some(designer) = ui.get_mut::<DesignerView>(pane.widget) {
                        designer.caret_moved(caret.line, caret.column);
                    }
                }

                // A save of the file: the tab is clean again and holds the code the designer has
                if clean == Some(true)
                    && let Some(version) = version_now
                    && pane.save_probe != Some(version)
                    && ui
                        .get::<DesignerView>(pane.widget)
                        .is_some_and(|designer| designer.is_modified())
                {
                    pane.save_probe = Some(version);
                    if let Some(text) = ui.get::<CodeEditor>(slot).map(|e| e.document().text())
                        && let Some(designer) = ui.get_mut::<DesignerView>(pane.widget)
                    {
                        designer.mark_saved_as(&text);
                    }
                }

                // What was done in the designer reaches the editor, as one change
                let has_some = ui.get::<DesignerView>(pane.widget).is_some_and(|designer| designer.has_actions());
                let designer = if has_some { ui.get_mut::<DesignerView>(pane.widget) } else { None };
                let taken = designer.map(|designer| {
                    let actions = designer.drain_actions();
                    let is_new = actions.contains(&DesignerAction::TextChanged);
                    (actions, is_new.then(|| designer.session().text().to_owned()), designer.session().gesture())
                });
                if let Some((actions, text, gesture)) = taken {
                    if let Some(text) = text
                        && let Some(editor) = ui.get_mut::<CodeEditor>(slot)
                    {
                        let document = editor.document_mut();
                        let goes_on = gesture.is_some() && gesture == pane.fed_by && pane.fed == Some(document.version());
                        write_into(document, &text, goes_on);
                        pane.fed = Some(document.version());
                        pane.fed_by = gesture;
                        // Where the change left the caret is not the person's doing
                        pane.last_caret = Some(document.caret());
                    }
                    for action in actions {
                        match action {
                            DesignerAction::TextChanged => {}
                            DesignerAction::SelectionAt { line, column } => {
                                if let Some(editor) = ui.get_mut::<CodeEditor>(slot) {
                                    let line_text = editor
                                        .document()
                                        .text()
                                        .lines()
                                        .nth(line)
                                        .unwrap_or("")
                                        .to_owned();
                                    let mut column = column.min(line_text.len());
                                    while column > 0 && !line_text.is_char_boundary(column) {
                                        column -= 1;
                                    }
                                    let at = TextPosition::new(line, column);
                                    editor.document_mut().set_caret(at, at);
                                    pane.last_caret = Some(at);
                                }
                            }
                            DesignerAction::ShowSource { line, column } => {
                                out.push(Outcome::Show { line, column })
                            }
                            DesignerAction::RequestTrust => out.push(Outcome::RequestTrust(*id)),
                            DesignerAction::CopyText(text) => out.push(Outcome::Clipboard(text)),
                            DesignerAction::DebugLayout => out.push(Outcome::DebugLayout),
                            DesignerAction::RunLivePreview => out.push(Outcome::RunLivePreview),
                        }
                    }
                }
            }
        }

        // The editor slot, when it is shown beside the designer
        if let Some(slot) = slot {
            match code_rect {
                Some(rect) if usable => {
                    let reset_by_documents =
                        ui.style(slot).is_some_and(|s| matches!(s.fill, Fill::Both));
                    if st.slot_rect != Some(rect) || reset_by_documents {
                        ui.set_style(slot, pane_style(rect));
                        st.slot_rect = Some(rect);
                    }
                }
                _ => {
                    // The split editor owns the slot's style while it is on: leave it alone
                    if st.slot_rect.take().is_some() && !split_editor {
                        let mut style = fill_both();
                        style.margin = Insets::new(0.0, crumb_top, 0.0, 0.0);
                        ui.set_style(slot, style);
                    }
                }
            }
        }
        out
    }
}

impl super::HexApp {
    // ------------------------------------------------------------------
    // Plumbing
    // ------------------------------------------------------------------

    fn designer_parts(&mut self) -> Option<Parts<'_>> {
        let wb_id = self.workbench_host?;
        let wb = self.ui.get_mut::<DockWorkbenchHost>(wb_id)?;
        let window_body = wb.center_rects().1;
        let ui = wb.ensure_center_ui();
        Some(Parts {
            ui,
            state: &mut self.designer_state,
            window_body,
        })
    }

    /// What the center shows for the active tab right now.
    fn designer_view(&self) -> View {
        let Some(tab) = self.editor.active_tab() else {
            return View::None;
        };
        if tab.is_diff() || self.extensions_overlay_active() || self.editor.is_split() {
            return View::None;
        }
        let id = tab.id();
        let shown = self
            .designer_state
            .panes
            .get(&id)
            .is_some_and(|pane| pane.mode.shows_designer());
        match tab.path() {
            Some(path) if shown && self.mounted_tab == Some(id) && is_layout_path(path) => {
                View::Designer {
                    id,
                    path: path.to_path_buf(),
                }
            }
            _ => View::None,
        }
    }

    /// Whether the designer is what the keyboard and the layout commands are about now.
    pub(super) fn designer_active(&self) -> bool {
        matches!(self.designer_view(), View::Designer { .. })
    }

    /// Whether the designer alone fills the center, the editor slot hidden.
    pub(super) fn designer_covers_editor(&self) -> bool {
        match self.designer_view() {
            View::Designer { id, .. } => self
                .designer_state
                .panes
                .get(&id)
                .is_some_and(|pane| pane.mode == Mode::Design),
            View::None => false,
        }
    }

    /// The center widget that should hold the keyboard for the active tab, when it is the designer alone.
    pub(super) fn designer_focus_target(&self) -> Option<WidgetId> {
        match self.designer_view() {
            View::Designer { id, .. } if self.designer_covers_editor() => {
                self.designer_state.panes.get(&id).map(|p| p.widget)
            }
            _ => None,
        }
    }

    /// Lets go of the designers of tabs that are gone (every close path).
    fn designer_sweep(&mut self) {
        let gone: Vec<TabId> = self
            .designer_state
            .panes
            .keys()
            .copied()
            .filter(|id| self.editor.tab_by_id(*id).is_none())
            .collect();
        if gone.is_empty() {
            return;
        }
        match self.designer_parts() {
            Some(parts) => {
                for id in gone {
                    if let Some(pane) = parts.state.panes.remove(&id) {
                        if let Some(state) = parts
                            .ui
                            .get::<DesignerView>(pane.widget)
                            .map(|designer| designer.view_state())
                        {
                            save_view_state(&pane.path, &state);
                            parts.state.view_states.insert(pane.path.clone(), state);
                        }
                        parts.ui.remove(pane.widget);
                    }
                }
            }
            None => {
                for id in gone {
                    self.designer_state.panes.remove(&id);
                }
            }
        }
    }

    /// Runs `op` on the designer of the active tab, if it is shown.
    pub(super) fn designer_with_view<R>(&mut self, op: impl FnOnce(&mut Designer) -> R) -> Option<R> {
        let View::Designer { id, .. } = self.designer_view() else {
            return None;
        };
        let parts = self.designer_parts()?;
        let widget = parts.state.panes.get(&id)?.widget;
        parts.ui.get_mut::<DesignerView>(widget).map(|view| op(view))
    }

    // ------------------------------------------------------------------
    // Per frame
    // ------------------------------------------------------------------

    /// Puts the designer where it belongs, keeps it and the document of the editor in step, and takes its questions to the HIDL server
    /// and the answers back. It comes after `documents_tick`, which mounts the editor.
    pub(super) fn designer_tick(&mut self) {
        if self.designer_state.panes.is_empty() {
            return;
        }
        self.designer_sweep();
        self.designer_take_service_events();
        let view = self.designer_view();
        let slot = self.editor_slot;
        let split_editor = self.editor.is_split();
        let crumb_top = self.outline_text_top();
        let is_trusted = match &view {
            View::Designer { path, .. } => self.designer_is_trusted(path),
            View::None => false,
        };
        let clean = match &view {
            View::Designer { id, .. } => self.editor.tab_by_id(*id).map(|(_, tab)| !self.documents_is_unsaved(tab)),
            View::None => None,
        };
        let outcomes = match self.designer_parts() {
            Some(mut parts) => parts.apply(&view, slot, split_editor, crumb_top, clean, is_trusted),
            None => Vec::new(),
        };
        if matches!(view, View::Designer { .. }) {
            self.documents_follow_typing();
        }
        for outcome in outcomes {
            match outcome {
                Outcome::Show { line, column } => self.designer_show_source(&view, line, column),
                Outcome::RequestTrust(id) => self.designer_request_trust(id),
                Outcome::Clipboard(text) => self.designer_state.clipboard.push(text),
                Outcome::DebugLayout => {
                    self.queue.push(AppAction::SaveActive);
                    self.queue
                        .push(AppAction::RunCommand("debug.start".to_owned()));
                }
                Outcome::RunLivePreview => {
                    self.queue.push(AppAction::SaveActive);
                    self.queue
                        .push(AppAction::RunCommand("run.without_debugging".to_owned()));
                }
            }
        }
        self.designer_pump_service(&view);
        if self.designer_state.focus_pending && view != View::None {
            self.designer_state.focus_pending = false;
            self.focus_editor_slot();
        }
    }

    // ------------------------------------------------------------------
    // The HIDL server
    // ------------------------------------------------------------------

    /// The most requests of the designer's that are waited for at once. A server that never answers can't pile them up.
    const MAX_INFLIGHT: usize = 128;

    /// Sends what the designer of the active layout wants asked of the HIDL server, and hands the designer what came
    /// back since the last tick.
    fn designer_pump_service(&mut self, view: &View) {
        let View::Designer { id, path } = view else {
            return;
        };
        let available =
            self.tools.lsp.server_name_of_document(path).as_deref() == Some(HIDL_SERVER_NAME);
        let should_start_lsp = self.designer_state.panes.get_mut(id).is_some_and(|pane| {
            let is_first = !available && !pane.lsp_start_tried;
            pane.lsp_start_tried |= is_first;
            is_first
        });
        // A layout that is in no project is only read, a server without a project would find errors in it that aren't there.
        if should_start_lsp && is_in_project(path) {
            let root = self
                .primary_root()
                .or_else(|| path.parent().map(Path::to_path_buf))
                .unwrap_or_else(|| PathBuf::from("."));
            let lines = self
                .editor_slot
                .and_then(|slot| {
                    self.designer_parts().and_then(|p| {
                        p.ui.get::<CodeEditor>(slot)
                            .map(|ed| ed.document().text().lines().map(str::to_owned).collect())
                    })
                })
                .unwrap_or_default();
            let _ = self
                .tools
                .lsp
                .start_for_document(&self.tools.catalog, path, &root, lines);
        }
        let needs_roots = self
            .designer_state
            .panes
            .get(id)
            .is_some_and(|pane| !pane.roots_given);
        let roots = if needs_roots {
            Some(self.workspace_folders())
        } else {
            None
        };
        let requests = {
            let Some(parts) = self.designer_parts() else {
                return;
            };
            let Some(pane) = parts.state.panes.get_mut(id) else {
                return;
            };
            let widget = pane.widget;
            if roots.is_some() {
                pane.roots_given = true;
            }
            let has_some = parts.ui.get::<DesignerView>(widget).is_some_and(|designer| designer.has_requests(available));
            if !has_some && roots.is_none() {
                return;
            }
            match parts.ui.get_mut::<DesignerView>(widget) {
                Some(designer) => {
                    if let Some(roots) = roots {
                        designer.set_workspace_roots(roots);
                    }
                    designer.set_service_available(available);
                    designer.take_service_requests()
                }
                None => return,
            }
        };
        if requests.is_empty() {
            return;
        }
        let uri = horizon_tooling::lsp_sync::file_uri(&path.to_string_lossy());
        for request in requests {
            self.designer_send(*id, path, &uri, request);
        }
    }

    /// Makes one request of the designer's against the server the layout is open in.
    fn designer_send(&mut self, tab: TabId, path: &Path, uri: &str, request: ServiceRequest) {
        // What the server answers is about the text it has: send what the editor has first, and name the version
        self.tools.lsp.flush_document(path);
        let version = self.tools.lsp.document_version_of(path).map(i64::from);
        let params = match request.params(uri, version) {
            Ok(params) if params.is_null() => serde_json::json!({}),
            Ok(params) => params,
            Err(why) => {
                self.designer_deliver(tab, &request, Err(WireError::unreachable(why)), false);
                return;
            }
        };
        let route = ExtensionRoute::Document(path.to_path_buf());
        match self
            .tools_extension_request(&route, request.method(), params)
            .into_iter()
            .next()
        {
            Some(Ok(id)) => {
                let inflight = &mut self.designer_state.inflight;
                if inflight.len() >= Self::MAX_INFLIGHT
                    && let Some(oldest) = inflight.keys().min().copied()
                {
                    inflight.remove(&oldest);
                }
                inflight.insert(id, (tab, request));
            }
            Some(Err(refusal)) => {
                self.designer_deliver(
                    tab,
                    &request,
                    Err(WireError::unreachable(refusal.to_string())),
                    false,
                );
            }
            None => self.designer_deliver(
                tab,
                &request,
                Err(WireError::unreachable("no server answered")),
                false,
            ),
        }
    }

    /// Takes the answers to the designer's own requests out of the events of the servers' own requests (and leaves every
    /// other event where it is) and hands them to the designer that asked.
    fn designer_take_service_events(&mut self) {
        if self.designer_state.inflight.is_empty() {
            return;
        }
        let mut mine = Vec::new();
        {
            let events = &mut self.tools_state.intelligence.extension_events;
            let inflight = &self.designer_state.inflight;
            let mut at = 0;
            while at < events.len() {
                if inflight.contains_key(&events[at].id()) {
                    mine.push(events.remove(at));
                } else {
                    at += 1;
                }
            }
        }
        for event in mine {
            let Some((tab, request)) = self.designer_state.inflight.remove(&event.id()) else {
                continue;
            };
            let stale = event.is_stale();
            if let ExtensionEvent::Custom { value, .. } = event {
                self.designer_deliver(tab, &request, value.map_err(|error| wire_error(&error)), stale);
            }
        }
    }

    fn designer_deliver(
        &mut self,
        tab: TabId,
        request: &ServiceRequest,
        reply: Result<serde_json::Value, WireError>,
        stale: bool,
    ) {
        let Some(parts) = self.designer_parts() else {
            return;
        };
        let Some(widget) = parts.state.panes.get(&tab).map(|pane| pane.widget) else {
            return;
        };
        if let Some(designer) = parts.ui.get_mut::<DesignerView>(widget) {
            designer.accept_service_reply(request, reply, stale);
        }
    }

    /// Code the designer copied or cut since the last call, for the host to write to the clipboard
    /// (`c.commands.copy_text(text)`), oldest first.
    pub(super) fn designer_take_clipboard(&mut self) -> Vec<String> {
        std::mem::take(&mut self.designer_state.clipboard)
    }

    /// The file `path` was saved: tells the designer of its tab, so it stops showing the layout as changed. The tick
    /// notices a save by itself (a clean tab with the designer's code in it); this is for a caller that knows sooner.
    pub(super) fn designer_mark_saved(&mut self, path: &Path) {
        let Some(id) = self.designer_state.panes.keys().copied().find(|id| {
            self.editor
                .tab_by_id(*id)
                .and_then(|(_, tab)| tab.path().map(|own| same_path(own, path)))
                == Some(true)
        }) else {
            return;
        };
        let slot = self.editor_slot;
        let Some(parts) = self.designer_parts() else {
            return;
        };
        let Some(widget) = parts.state.panes.get(&id).map(|pane| pane.widget) else {
            return;
        };
        let Some(text) = slot
            .and_then(|slot| parts.ui.get::<CodeEditor>(slot))
            .map(|editor| editor.document().text())
        else {
            return;
        };
        if let Some(designer) = parts.ui.get_mut::<DesignerView>(widget) {
            designer.mark_saved_as(&text);
            // A save keeps how the canvas is looked at too
            save_view_state(path, &designer.view_state());
        }
        // A paused HIDL debug session takes the layout as a fix from `tools_apply_fix_on_save`,
        // which every save goes through. Asking here as well would send the fix twice.
    }

    /// Shows a place of the layout's code: the code comes back if the designer was alone.
    fn designer_show_source(&mut self, view: &View, line: usize, column: usize) {
        let View::Designer { id, path } = view else {
            return;
        };
        if let Some(pane) = self.designer_state.panes.get_mut(id)
            && pane.mode == Mode::Design
        {
            pane.mode = Mode::Both;
            self.layout_dirty = true;
        }
        self.queue.push(AppAction::OpenFileAt {
            path: path.clone(),
            line,
            column,
        });
    }

    /// Whether a layout may run, which is so in a folder that is open and trusted.
    fn designer_is_trusted(&self, path: &Path) -> bool {
        let is_in_the_open_one = self.workspace_folders().iter().any(|folder| path.starts_with(folder));
        is_in_the_open_one && self.tools.untrusted_folder_of(path).is_none()
    }

    /// Asks whether the folder of a layout is to be trusted. One that is in no folder that is open is asked about by itself.
    fn designer_request_trust(&mut self, id: TabId) {
        let Some((name, place)) = self.editor.tab_by_id(id).and_then(|(_, tab)| Some((tab.name().to_owned(), tab.path()?.to_path_buf()))) else {
            return;
        };
        if !self.tools_may_run("The layout", &place, |_| {}) || self.designer_is_trusted(&place) {
            return;
        }
        let question = Question::careful(
            format!("the code of {id:?}"),
            format!("Run code of {name} for the preview?"),
            "The live preview executes the scripts in this layout and in the layouts it includes from its folder.",
            ["Run", "Static Preview"],
        )
        .with_code(place.display().to_string());
        self.ask_if(question, move |app| {
            if let Some(pane) = app.designer_state.panes.get_mut(&id) {
                pane.is_allowed = true;
            }
        });
    }

    // ------------------------------------------------------------------
    // Commands
    // ------------------------------------------------------------------

    pub(super) fn designer_commands() -> Vec<CommandDescriptor> {
        let command = |id: &'static str, label, category| CommandDescriptor {
            id,
            label,
            category,
            shortcut: "",
            action: AppAction::RunCommand(id.to_owned()),
        };
        let mut commands = vec![
            command("designer.toggle", "View: Toggle Layout Designer", "View"),
            command("designer.side_by_side", "View: Layout Designer Beside the Code", "View"),
            command("designer.debug_layout", "Layout Designer: Debug", "Layout"),
            command("designer.run_jit", "Layout Designer: Run without Debugging", "Layout"),
        ];
        commands.extend(COMMANDS.iter().map(|&(id, label, _)| command(id, label, "Layout")));
        commands
    }

    /// Runs one of [`Self::designer_commands`]. `true` when `cmd` was a designer command.
    pub(super) fn designer_run_command(&mut self, cmd: &str) -> bool {
        let run = |app: &mut Self, command: &str| {
            app.queue.push(AppAction::SaveActive);
            app.queue.push(AppAction::RunCommand(command.to_owned()));
        };
        match cmd {
            "designer.toggle" => self.designer_change_mode(|mode| if mode.shows_designer() { Mode::Code } else { Mode::Design }),
            "designer.side_by_side" => self.designer_change_mode(|mode| if mode == Mode::Both { Mode::Code } else { Mode::Both }),
            "designer.debug_layout" => run(self, "debug.start"),
            "designer.run_jit" => run(self, "run.without_debugging"),
            _ => {
                let Some(&(_, _, pick)) = COMMANDS.iter().find(|(id, ..)| *id == cmd) else {
                    return false;
                };
                self.designer_with_view(|designer| designer.does(pick));
            }
        }
        true
    }

    /// How the layout in the active tab is shown, if it is one. In a split editor there is only its code.
    pub(super) fn designer_mode(&self) -> Option<Mode> {
        let tab = self.editor.active_tab().filter(|tab| !tab.is_diff() && !self.editor.is_split())?;
        if let Some(pane) = self.designer_state.panes.get(&tab.id()) {
            return Some(pane.mode);
        }
        let name = tab.path()?.file_name()?.to_str()?;
        name.to_ascii_lowercase().ends_with(".layout.hor").then_some(Mode::Code)
    }

    pub(super) fn designer_show(&mut self, mode: Mode) {
        self.designer_change_mode(|_| mode);
    }

    /// Opens the designer for the active layout the first time, then changes how it is shown.
    fn designer_change_mode(&mut self, change: impl FnOnce(Mode) -> Mode) {
        let Some((id, path)) = self
            .editor
            .active_tab()
            .filter(|tab| !tab.is_diff())
            .and_then(|tab| {
                tab.path()
                    .filter(|path| is_layout_path(path))
                    .map(|path| (tab.id(), path.to_path_buf()))
            })
        else {
            self.set_status("Open a layout file (.hor) first", true);
            return;
        };
        if self.editor.is_split() {
            self.set_status("The designer isn't available in a split editor", true);
            return;
        }
        if self.mounted_tab != Some(id) {
            self.set_status("The layout is still loading", true);
            return;
        }

        if !self.designer_state.panes.contains_key(&id) {
            let slot = self.editor_slot;
            let Some(parts) = self.designer_parts() else {
                return;
            };
            let Some((text, version)) = slot
                .and_then(|slot| parts.ui.get::<CodeEditor>(slot))
                .map(|editor| (editor.document().text(), editor.document().version()))
            else {
                return;
            };
            let mut view = Designer::open(text, Some(path.clone()), Trust::Untrusted);
            if !parts.state.view_states.contains_key(&path)
                && let Some(state) = load_view_state(&path)
            {
                parts.state.view_states.insert(path.clone(), state);
            }
            if let Some(state) = parts.state.view_states.get(&path) {
                view.apply_view_state(state);
            }
            let widget = parts.ui.add(DesignerView::of(view));
            parts.ui.set_style(widget, fill_both());
            parts.ui.set_visible(widget, false);
            parts.state.panes.insert(
                id,
                Pane {
                    widget,
                    path,
                    mode: Mode::Code,
                    fed: Some(version),
                    fed_by: None,
                    applied: None,
                    is_allowed: false,
                    last_caret: None,
                    save_probe: None,
                    roots_given: false,
                    lsp_start_tried: false,
                },
            );
        }

        let Some(pane) = self.designer_state.panes.get_mut(&id) else {
            return;
        };
        pane.mode = change(pane.mode);
        let mode = pane.mode;
        // Leaving the designer for the code keeps how the canvas was looked at
        if mode == Mode::Code
            && let Some(parts) = self.designer_parts()
            && let Some(pane) = parts.state.panes.get(&id)
            && let Some(state) = parts
                .ui
                .get::<DesignerView>(pane.widget)
                .map(|designer| designer.view_state())
        {
            save_view_state(&pane.path.clone(), &state);
        }
        self.layout_dirty = true;
        // The editor slot is hidden while the designer is alone: give it the keyboard back when it is shown again
        self.designer_state.focus_pending = true;
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use crate::app::shortcut_tests::{app, with_a_file};
    use crate::designer::ServiceRequest;
    use crate::editor::TabId;
    use crate::tools::{ExtensionEvent, ExtensionRoute};

    /// Two projects have a HIDL server each, and both count their requests from one. The parts of one layout reached the designer of
    /// the other, and what was added there went to the wrong part.
    #[test]
    fn a_designer_takes_only_the_answers_to_its_own_requests() {
        let (mut window, folder) = with_a_file("two-servers");
        let hex = app(&mut window);
        let asked = ["first", "second"].map(|name| {
            let file = folder.join(name).join("a.txt");
            let server = hex.tools.lsp.open_over_pipes(&file, vec!["word".to_owned()]);
            let mut sent = hex.tools_extension_request(&ExtensionRoute::Document(file), "test/who", serde_json::json!({}));
            (sent.remove(0).expect("it is asked"), server)
        });
        hex.designer_state.inflight.insert(asked[0].0, (TabId(1), ServiceRequest::Preview));
        let until = Instant::now() + Duration::from_secs(20);
        while hex.tools_state.intelligence.extension_events.len() < 2 {
            assert!(Instant::now() < until, "both servers answer");
            for event in hex.tools.poll(0).extensions {
                hex.tools_state.intelligence.push_extension_event(event);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let said = |event: &ExtensionEvent| match event {
            ExtensionEvent::Custom { value: Ok(value), .. } => value.as_str().expect("a text").to_owned(),
            other => panic!("{other:?}"),
        };
        let mut both: Vec<_> = hex.tools_state.intelligence.extension_events.iter().map(said).collect();
        both.sort();
        let number = both[0].split(' ').next().expect("a number").to_owned();
        assert_eq!(both, [format!("{number} first"), format!("{number} second")], "both have the same number");
        hex.designer_take_service_events();
        assert!(hex.designer_state.inflight.is_empty());
        let left: Vec<_> = hex.tools_state.intelligence.extension_events.iter().map(said).collect();
        assert_eq!(left, [format!("{number} second")]);
        drop((window, asked));
        let _ = std::fs::remove_dir_all(folder);
    }
}
