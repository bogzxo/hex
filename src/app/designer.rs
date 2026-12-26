//! Hex IDE application integration for the 2D layout designer: a `.hor` layout shown as a design surface, a
//! hierarchy and an inspector beside (or instead of) its text.
//!
//! Translates the C# Hex layout designer's host side (`HexDesigner` opening a document, `IHexDesignerService`). The
//! designer itself is `crate::designer`; this is only the editor-facing part.
//!
//! The mounted editor stays authoritative, as for `previews.rs`: the designer reads the text of the document held by
//! the mounted editor slot, and writes its edits back into that document as one minimal change in one undo group, so
//! the editor's own undo, dirty mark and language-server sync see an ordinary edit. Nothing here owns or copies an
//! editor widget, and nothing is read from or written to disk.
//!
//! Trust. A layout is shown as data (its text read, nothing run) until the person asks for its code to run in the
//! preview, which needs a trusted workspace and a confirmation each time a tab asks. Input is never forwarded to a
//! preview.
//!
//! The HIDL server is optional. When the layout is open in it (WP-3.9), the designer asks it for what it can do, the
//! layout tree, a preview, the colour swatches and asset thumbnails, which component the caret is in, and has it make
//! its edits (`hidl/designerEdit`, with the document's version). Every question is a request the designer view
//! queues and this file sends, with the Tools route `ExtensionRoute::Document`, and every answer is handed back to the
//! view. The answers are the designer's own events of `tools_state.intelligence.extension_events`: it takes out the
//! ones whose request id it sent and leaves the rest. With no server, or one that refuses, the designer edits the text
//! itself, as it always did.
//!
//! Host wiring (owned by `src/app.rs`):
//! - Declare `mod designer;` and add `designer_state: designer::DesignerState` initialised with
//!   `designer::DesignerState::default()` on `HexApp`. `src/lib.rs` needs `pub mod designer;` (the crate's module).
//! - `update`: after `self.previews_tick(dt)` call `self.designer_tick(dt);`.
//! - `documents_layout` / `sync_editor_visibility`: treat `self.designer_covers_editor()` like
//!   `self.previews_covers_editor()` (the slot is hidden while the designer alone fills the center).
//! - `focus_editor_slot`: `.or(self.designer_focus_target())` next to `previews_focus_target`.
//! - `RunCommand`: try `self.designer_run_command(&cmd)`; add `HexApp::designer_commands()` to the catalog.
//! - `CommandContext::designer_active` (`app/shell.rs`): `self.designer_active()`.
//! - `open_file_at` and tab close need nothing: panes of tabs that are gone are swept by the tick.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use horizon_text::TextPosition;
use horizon_tooling::CustomError;

use horizon::layout::{Fill, Style};
use horizon::prelude::*;
use horizon::ui::editor::CodeEditor;
use horizon::ui::platform::{ConfirmAlertRequest, PlatformDialogs};
use horizon::ui::{Ui, WidgetId};

use crate::bridge::{AppAction, CommandDescriptor};
use crate::designer::arrange::{Align, Spread};
use crate::designer::extras::ViewState;
use crate::designer::{
    DesignerAction, DesignerView, ServiceRequest, Trust, WireError, tree_from_hidl_nodes,
    write_into,
};
use crate::dock::DockWorkbenchHost;
use crate::editor::TabId;
use crate::tools::lsp::RequestId;
use crate::tools::{ExtensionEvent, ExtensionRoute, HIDL_SERVER_NAME};

/// Seconds the layout rests, after a change, before the HIDL server is asked about it.
const IDLE_BEFORE_TREE: f32 = 0.8;
/// How much of the center the code keeps when it is shown beside the designer.
const CODE_SHARE: f32 = 0.45;

/// What a tab with a layout shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    /// The code only; the designer is kept for when it comes back.
    Source,
    Designer,
    SideBySide,
}

impl Mode {
    fn shows_designer(self) -> bool {
        !matches!(self, Self::Source)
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
    last_revision: u64,
    idle: f32,
    asked: bool,
    /// Where the editor's caret was when the designer was last told.
    last_caret: Option<TextPosition>,
    /// The version of the document a save was last looked for at.
    save_probe: Option<u64>,
    /// Whether the folders pictures are looked for in were given to the designer.
    roots_given: bool,
    /// Whether the embedded `hidl lsp` server was already requested for this tab.
    lsp_start_tried: bool,
    /// Tracks transitions from unavailable -> available so we immediately ask `hidl/layoutTree`.
    lsp_was_available: bool,
}

/// Per-instance host state for the designer inside `HexApp`.
///
/// Cheap and side-effect-free: builds no widgets and reads nothing until a layout is first opened in the designer.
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
    Status(String, bool),
    Show { line: usize, column: usize },
    RequestTrust(TabId),
    AskTree(PathBuf),
    Clipboard(String),
    DebugLayout,
    RunLivePreview,
}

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

/// True when `path` belongs to a HIDL project rooted at a `project.hor` ancestor.
/// Standalone layout files outside a project root skip auto-starting `hidl lsp` so they don't
/// flood the status bar with bogus project-wide diagnostics.
fn has_project_hor_ancestor(path: &Path) -> bool {
    path.ancestors()
        .any(|dir| dir.join("project.hor").is_file())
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
        dt: f32,
        crumb_top: f32,
        clean: Option<bool>,
    ) -> Vec<Outcome> {
        let ui = &mut *self.ui;
        let st = &mut *self.state;
        // Reserve CRUMB_H at the top when breadcrumbs are visible so the Designer toolbar never
        // clips under the breadcrumb strip.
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
        if let (View::Designer { id, path }, true) = (view, usable)
            && let Some(pane) = st.panes.get_mut(id)
        {
            let rect = match pane.mode {
                Mode::SideBySide => {
                    let (code, designer) = split(body);
                    code_rect = Some(code);
                    designer
                }
                Mode::Designer | Mode::Source => body,
            };
            if pane.applied != Some(rect) {
                ui.set_style(pane.widget, pane_style(rect));
                pane.applied = Some(rect);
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
                let follows = pane.mode == Mode::SideBySide;
                if let Some(designer) = ui.get_mut::<DesignerView>(pane.widget) {
                    if designer.follow_caret() != follows {
                        designer.set_follow_caret(follows);
                    }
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
                        .is_some_and(DesignerView::is_modified)
                {
                    pane.save_probe = Some(version);
                    if let Some(text) = ui.get::<CodeEditor>(slot).map(|e| e.document().text())
                        && let Some(designer) = ui.get_mut::<DesignerView>(pane.widget)
                    {
                        designer.mark_saved_as(&text);
                    }
                }

                // What was done in the designer reaches the editor, as one change
                let taken = ui.get_mut::<DesignerView>(pane.widget).map(|designer| {
                    let actions = designer.drain_actions();
                    let text = actions
                        .contains(&DesignerAction::TextChanged)
                        .then(|| designer.session().text().to_owned());
                    (actions, text, designer.session().revision(), designer.session().gesture())
                });
                if let Some((actions, text, revision, gesture)) = taken {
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
                            DesignerAction::Status(notice) => {
                                out.push(Outcome::Status(notice.text, notice.is_error))
                            }
                            DesignerAction::CopyText(text) => out.push(Outcome::Clipboard(text)),
                            DesignerAction::DebugLayout => out.push(Outcome::DebugLayout),
                            DesignerAction::RunLivePreview => out.push(Outcome::RunLivePreview),
                        }
                    }

                    // The server is asked about a layout once it has rested
                    if revision != pane.last_revision {
                        pane.last_revision = revision;
                        pane.idle = 0.0;
                        pane.asked = false;
                    } else {
                        pane.idle += dt.max(0.0);
                        if !pane.asked && pane.idle >= IDLE_BEFORE_TREE {
                            pane.asked = true;
                            out.push(Outcome::AskTree(path.clone()));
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

    /// Whether the designer is what the keyboard and the layout commands are about now (`KeyWhen::Designer`).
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
                .is_some_and(|pane| pane.mode == Mode::Designer),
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
                            .map(DesignerView::view_state)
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
    pub(super) fn designer_with_view<R>(&mut self, op: impl FnOnce(&mut DesignerView) -> R) -> Option<R> {
        let View::Designer { id, .. } = self.designer_view() else {
            return None;
        };
        let parts = self.designer_parts()?;
        let widget = parts.state.panes.get(&id)?.widget;
        parts.ui.get_mut::<DesignerView>(widget).map(op)
    }

    // ------------------------------------------------------------------
    // Per frame
    // ------------------------------------------------------------------

    /// Per-frame: places the designer, keeps it and the editor's document in step, asks the HIDL server about a layout
    /// that has rested, and takes in what the server answered. Call after `documents_tick` (the last editor mount).
    pub(super) fn designer_tick(&mut self, dt: f32) {
        if self.designer_state.panes.is_empty() {
            return;
        }
        self.designer_sweep();
        let view = self.designer_view();
        let slot = self.editor_slot;
        let split_editor = self.editor.is_split();
        let crumb_top = if self.outline_crumbs_visible() {
            super::outline::CRUMB_H
        } else {
            0.0
        };
        let clean = match &view {
            View::Designer { id, .. } => self.editor.tab_by_id(*id).map(|(_, tab)| !self.documents_is_unsaved(tab)),
            View::None => None,
        };
        let outcomes = match self.designer_parts() {
            Some(mut parts) => parts.apply(&view, slot, split_editor, dt, crumb_top, clean),
            None => Vec::new(),
        };
        for outcome in outcomes {
            match outcome {
                Outcome::Status(text, is_error) => self.set_status(text, is_error),
                Outcome::Show { line, column } => self.designer_show_source(&view, line, column),
                Outcome::RequestTrust(id) => self.designer_request_trust(id),
                Outcome::Clipboard(text) => self.designer_state.clipboard.push(text),
                // The server is optional: not running, not trusted or not for this document is not worth a message
                Outcome::AskTree(path) => {
                    let _ = self.tools.hidl_layout_tree(&path);
                }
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
    // The HIDL server (WP-3.9)
    // ------------------------------------------------------------------

    /// The most requests of the designer's that are waited for at once. A server that never answers can't pile them up.
    const MAX_INFLIGHT: usize = 128;

    /// Sends what the designer of the active layout wants asked of the HIDL server, and hands the designer what came
    /// back since the last tick.
    fn designer_pump_service(&mut self, view: &View) {
        self.designer_take_service_events();
        let View::Designer { id, path } = view else {
            return;
        };
        let available =
            self.tools.lsp.server_name_of_document(path).as_deref() == Some(HIDL_SERVER_NAME);
        let (should_start_lsp, became_available) = match self.designer_state.panes.get_mut(id) {
            Some(pane) => {
                let start = !available && !pane.lsp_start_tried;
                if start {
                    pane.lsp_start_tried = true;
                }
                let transitioned = available && !pane.lsp_was_available;
                pane.lsp_was_available = available;
                (start, transitioned)
            }
            None => (false, false),
        };
        // Auto-start embedded `<current_exe> hidl lsp` only for `.hor` files inside a
        // `project.hor` root; standalone layout files keep local parsing without bogus errors.
        if should_start_lsp && has_project_hor_ancestor(path) {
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
        // Immediately sync & request `hidl/layoutTree` once `hidl lsp` comes online.
        if became_available {
            self.tools.lsp.flush_document(path);
            let _ = self.tools.hidl_layout_tree(path);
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
            match event {
                // The older typed tree: ids are worked out from the order of the nodes
                ExtensionEvent::LayoutTree {
                    result, version, ..
                } => match result {
                    Ok(nodes) => {
                        let tree = tree_from_hidl_nodes(&nodes, version.map(i64::from));
                        self.designer_deliver_tree(tab, tree, stale);
                    }
                    Err(error) => {
                        self.designer_deliver(tab, &request, Err(wire_error(&error)), stale)
                    }
                },
                ExtensionEvent::Custom { value, .. } => {
                    self.designer_deliver(
                        tab,
                        &request,
                        value.map_err(|error| wire_error(&error)),
                        stale,
                    );
                }
                _ => {}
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

    fn designer_deliver_tree(
        &mut self,
        tab: TabId,
        tree: crate::designer::LayoutTree,
        stale: bool,
    ) {
        let Some(parts) = self.designer_parts() else {
            return;
        };
        let Some(widget) = parts.state.panes.get(&tab).map(|pane| pane.widget) else {
            return;
        };
        if let Some(designer) = parts.ui.get_mut::<DesignerView>(widget) {
            designer.accept_service_tree(tree, stale);
        }
    }

    /// Code the designer copied or cut since the last call, for the host to write to the clipboard
    /// (`c.commands.copy_text(text)`), oldest first.
    #[allow(dead_code)] // called by the host once it flushes the clipboard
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
            && pane.mode == Mode::Designer
        {
            pane.mode = Mode::SideBySide;
            self.layout_dirty = true;
        }
        self.queue.push(AppAction::OpenFileAt {
            path: path.clone(),
            line,
            column,
        });
    }

    /// Runs the layout's code in the preview, if the workspace is trusted and the person says so.
    fn designer_request_trust(&mut self, id: TabId) {
        let place = self.editor.tab_by_id(id).and_then(|(_, tab)| tab.path().map(Path::to_path_buf));
        if let Some(place) = place
            && !self.tools_may_run("The layout", &place, move |app| app.designer_request_trust(id))
        {
            return;
        }
        let name = self
            .editor
            .tab_by_id(id)
            .map_or_else(String::new, |(_, tab)| tab.name().to_owned());
        let request = ConfirmAlertRequest::new(
            "Run this layout's code?",
            format!(
                "The preview will build {name} with the engine, which runs the code in it (scripts, includes from its folder). \
                 Nothing is clicked or typed into the preview.\n\nRun it?"
            ),
        )
        .with_labels("Run", "Keep as data");
        if !PlatformDialogs::confirm_alert(&request) {
            self.set_status("The layout stays shown as data", false);
            return;
        }
        self.designer_set_trust(id, Trust::Trusted);
        self.set_status(format!("Running the code of {name} in the preview"), false);
    }

    fn designer_set_trust(&mut self, id: TabId, trust: Trust) {
        if let Some(parts) = self.designer_parts()
            && let Some(pane) = parts.state.panes.get(&id)
        {
            let widget = pane.widget;
            if let Some(designer) = parts.ui.get_mut::<DesignerView>(widget) {
                designer.set_trust(trust);
            }
        }
    }

    // ------------------------------------------------------------------
    // Commands
    // ------------------------------------------------------------------

    pub(super) fn designer_commands() -> Vec<CommandDescriptor> {
        fn command(
            id: &'static str,
            label: &'static str,
            category: &'static str,
        ) -> CommandDescriptor {
            CommandDescriptor {
                id,
                label,
                category,
                shortcut: "",
                action: AppAction::RunCommand(id.to_owned()),
            }
        }
        vec![
            command("designer.toggle", "View: Toggle Layout Designer", "View"),
            command(
                "designer.side_by_side",
                "View: Layout Designer Beside the Code",
                "View",
            ),
            command("designer.zoom_in", "Layout Designer: Zoom In", "Layout"),
            command("designer.zoom_out", "Layout Designer: Zoom Out", "Layout"),
            command(
                "designer.zoom_fit",
                "Layout Designer: Fit to Window",
                "Layout",
            ),
            command(
                "designer.show_source",
                "Layout Designer: Show Selected in the Code",
                "Layout",
            ),
            command(
                "designer.run_code",
                "Layout Designer: Run the Layout's Code in the Preview",
                "Layout",
            ),
            command(
                "designer.data_only",
                "Layout Designer: Preview without Running Code",
                "Layout",
            ),
            command(
                "designer.hidl_tree",
                "Layout Designer: Reload Layout Tree",
                "Layout",
            ),
            command(
                "designer.debug_layout",
                "Layout Designer: Preview / Debug Layout (F5)",
                "Layout",
            ),
            command(
                "designer.run_jit",
                "Layout Designer: Run Layout Live Preview (Ctrl+F5)",
                "Layout",
            ),
            command(
                "designer.toggle_grid",
                "Layout Designer: Toggle the Snap Grid",
                "Layout",
            ),
            command(
                "designer.toggle_guides",
                "Layout Designer: Toggle Smart Guides",
                "Layout",
            ),
            command(
                "designer.screen_check",
                "Layout Designer: Check All Screen Sizes",
                "Layout",
            ),
            command(
                "designer.rename_locale_key",
                "Layout Designer: Rename a $locale Key Everywhere",
                "Layout",
            ),
            command(
                "designer.cycle_backdrop",
                "Layout Designer: Change Canvas Background",
                "Layout",
            ),
            command(
                "designer.toggle_lock",
                "Layout Designer: Lock or Unlock the Selection",
                "Layout",
            ),
            command(
                "designer.toggle_hide",
                "Layout Designer: Hide or Show the Selection",
                "Layout",
            ),
            command(
                "designer.check_contrast",
                "Layout Designer: Check Text Contrast",
                "Layout",
            ),
            command(
                "designer.align_left",
                "Layout Designer: Align Left",
                "Layout",
            ),
            command(
                "designer.align_right",
                "Layout Designer: Align Right",
                "Layout",
            ),
            command("designer.align_top", "Layout Designer: Align Top", "Layout"),
            command(
                "designer.align_bottom",
                "Layout Designer: Align Bottom",
                "Layout",
            ),
            command(
                "designer.align_center_across",
                "Layout Designer: Align Horizontal Centers",
                "Layout",
            ),
            command(
                "designer.align_center_down",
                "Layout Designer: Align Vertical Centers",
                "Layout",
            ),
            command(
                "designer.distribute_across",
                "Layout Designer: Distribute Horizontally",
                "Layout",
            ),
            command(
                "designer.distribute_down",
                "Layout Designer: Distribute Vertically",
                "Layout",
            ),
        ]
    }

    /// Runs one of [`Self::designer_commands`]. `true` when `cmd` was a designer command.
    pub(super) fn designer_run_command(&mut self, cmd: &str) -> bool {
        match cmd {
            "designer.toggle" => self.designer_change_mode(|mode| match mode {
                Mode::Source => Mode::Designer,
                Mode::Designer | Mode::SideBySide => Mode::Source,
            }),
            "designer.side_by_side" => self.designer_change_mode(|mode| match mode {
                Mode::SideBySide => Mode::Source,
                Mode::Source | Mode::Designer => Mode::SideBySide,
            }),
            "designer.zoom_in" => {
                self.designer_with_view(DesignerView::zoom_in);
            }
            "designer.zoom_out" => {
                self.designer_with_view(DesignerView::zoom_out);
            }
            "designer.zoom_fit" => {
                self.designer_with_view(DesignerView::zoom_fit);
            }
            "designer.show_source" => {
                self.designer_with_view(DesignerView::show_source);
            }
            "designer.run_code" => match self.designer_view() {
                View::Designer { id, .. } => self.designer_request_trust(id),
                View::None => self.set_status("Open a layout in the designer first.", true),
            },
            "designer.data_only" => {
                if let View::Designer { id, .. } = self.designer_view() {
                    self.designer_set_trust(id, Trust::Untrusted);
                    self.set_status("The layout is shown as data; its code is not run", false);
                }
            }
            "designer.hidl_tree" => self.tools_hidl_layout_tree(),
            "designer.debug_layout" => {
                self.queue.push(AppAction::SaveActive);
                self.queue
                    .push(AppAction::RunCommand("debug.start".to_owned()));
            }
            "designer.run_jit" => {
                self.queue.push(AppAction::SaveActive);
                self.queue
                    .push(AppAction::RunCommand("run.without_debugging".to_owned()));
            }
            "designer.toggle_grid" => {
                self.designer_with_view(DesignerView::toggle_grid);
            }
            "designer.toggle_guides" => {
                self.designer_with_view(DesignerView::toggle_smart_guides);
            }
            "designer.screen_check" => {
                self.designer_with_view(DesignerView::screen_check);
            }
            "designer.rename_locale_key" => {
                self.designer_with_view(DesignerView::begin_locale_rename);
            }
            "designer.cycle_backdrop" => {
                self.designer_with_view(DesignerView::cycle_backdrop);
            }
            "designer.toggle_lock" => {
                self.designer_with_view(DesignerView::toggle_lock_selection);
            }
            "designer.toggle_hide" => {
                self.designer_with_view(DesignerView::toggle_hide_selection);
            }
            "designer.check_contrast" => {
                self.designer_with_view(DesignerView::check_contrast);
            }
            "designer.align_left" => self.designer_align(Align::Left),
            "designer.align_right" => self.designer_align(Align::Right),
            "designer.align_top" => self.designer_align(Align::Top),
            "designer.align_bottom" => self.designer_align(Align::Bottom),
            "designer.align_center_across" => self.designer_align(Align::CenterAcross),
            "designer.align_center_down" => self.designer_align(Align::CenterDown),
            "designer.distribute_across" => {
                self.designer_with_view(|view| view.distribute_selection(Spread::Across));
            }
            "designer.distribute_down" => {
                self.designer_with_view(|view| view.distribute_selection(Spread::Down));
            }
            _ => return false,
        }
        true
    }

    fn designer_align(&mut self, how: Align) {
        self.designer_with_view(|view| view.align_selection(how));
    }

    /// Top offset reserved above the Designer so the editor tab row stays visible.
    #[allow(dead_code)] // for `app.rs` layout integration
    pub(super) fn designer_top_offset(&self) -> f32 {
        30.0
    }

    /// Opens the visual Designer for the active `.hor` tab (used by `--view design` startup).
    #[allow(dead_code)] // for `args.rs` / `app.rs` startup wiring
    pub(super) fn designer_open_for_active(&mut self) {
        self.designer_change_mode(|_| Mode::Designer);
    }

    /// Opens the designer for the active layout the first time, then changes how it is shown.
    fn designer_change_mode(&mut self, change: impl FnOnce(Mode) -> Mode) {
        let Some((id, name, path)) = self
            .editor
            .active_tab()
            .filter(|tab| !tab.is_diff())
            .and_then(|tab| {
                tab.path()
                    .filter(|path| is_layout_path(path))
                    .map(|path| (tab.id(), tab.name().to_owned(), path.to_path_buf()))
            })
        else {
            self.set_status("Open a layout (a .hor file) to design it.", true);
            return;
        };
        if self.editor.is_split() {
            self.set_status("Close the split editor to use the designer.", true);
            return;
        }
        if self.mounted_tab != Some(id) {
            self.set_status("The layout is still opening. Try again.", true);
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
            let mut view = DesignerView::open(text, Some(path.clone()), Trust::Untrusted);
            if !parts.state.view_states.contains_key(&path)
                && let Some(state) = load_view_state(&path)
            {
                parts.state.view_states.insert(path.clone(), state);
            }
            if let Some(state) = parts.state.view_states.get(&path) {
                view.apply_view_state(state);
            }
            let is_layout = view.session().is_layout();
            let widget = parts.ui.add(view);
            parts.ui.set_style(widget, fill_both());
            parts.ui.set_visible(widget, false);
            parts.state.panes.insert(
                id,
                Pane {
                    widget,
                    path,
                    mode: Mode::Source,
                    fed: Some(version),
                    fed_by: None,
                    applied: None,
                    last_revision: u64::MAX,
                    idle: 0.0,
                    asked: false,
                    last_caret: None,
                    save_probe: None,
                    roots_given: false,
                    lsp_start_tried: false,
                    lsp_was_available: false,
                },
            );
            if !is_layout {
                self.set_status(
                    format!(
                        "{name} doesn't start with `layout`: the designer has nothing to show yet."
                    ),
                    false,
                );
            }
        }

        let Some(pane) = self.designer_state.panes.get_mut(&id) else {
            return;
        };
        pane.mode = change(pane.mode);
        let mode = pane.mode;
        // Leaving the designer for the code keeps how the canvas was looked at
        if mode == Mode::Source
            && let Some(parts) = self.designer_parts()
            && let Some(pane) = parts.state.panes.get(&id)
            && let Some(state) = parts
                .ui
                .get::<DesignerView>(pane.widget)
                .map(DesignerView::view_state)
        {
            save_view_state(&pane.path.clone(), &state);
        }
        self.layout_dirty = true;
        // The editor slot is hidden while the designer is alone: give it the keyboard back when it is shown again
        self.designer_state.focus_pending = true;
        self.set_status(
            match mode {
                Mode::Source => format!("Code of {name}"),
                Mode::Designer => format!("Designer of {name}"),
                Mode::SideBySide => format!("Designer and code of {name}"),
            },
            false,
        );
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
