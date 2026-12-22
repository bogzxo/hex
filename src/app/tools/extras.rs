//! Host glue for the debugger's richer surfaces and the extended LSP results: the floating debug
//! toolbar, the time-travel scrubber, the debug console, the HIDL values pane and the task picker
//! (mounting them, feeding them from [`Tools`] and applying what they ask for), fix-and-resume
//! from the editor, the new `debug.*`, `hidl.*`, `lsp.*` and `tasks.*` commands, and what the
//! servers answered to colors, links, inline values, semantic tokens and resolve requests.
//!
//! Nothing here starts a process unasked: a task runs only when the user picks it.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use glam::Vec2;
use horizon::layout::{Fill, Style};
use horizon::prelude::*;
use horizon::ui::WidgetId;
use horizon_tooling::{
    Answer, CodeAction, ColorInformation, CompletionDocumentation, DocumentLink, InlineValue,
    RawColorPresentation, RequestId, SemanticSpan,
};

use crate::app::outline::CRUMB_H;
use crate::bridge::AppAction;
use crate::dock::DockWorkbenchHost;
use crate::tools::debug::DapState;
use crate::tools::debug_ui::{CausalLayer, DataTipAction, DataTipCard, PeekAction, PeekCard};
use crate::tools::lsp::{LspCompleted, LspRequestKind};
use crate::tools::output::{OutputChannelId, OutputStream};
use crate::tools::tasks::TaskGroup;
use crate::tools::{
    DebugConsolePanel, DebugToolbar, HidlValuesPanel, LspExtra, RUN_COMMAND_PREFIX,
    TaskPickerPanel, TimelineBar, is_watch, task_for_run_command,
};

/// The height of the bottom pane's tab strip the bottom widgets sit under.
const TAB_STRIP_H: f32 = 32.0;
const SIDEBAR_TIMELINE_H: f32 = 40.0;
/// The height of the time ribbon at the top of the editor area.
const TIME_RIBBON_H: f32 = 40.0;
/// The space between the breadcrumb bar and the floating debug toolbar under it.
const TOOLBAR_GAP: f32 = 8.0;
/// Lines of inline values asked for each side of the line the debugger stopped on.
const INLINE_VALUE_CONTEXT: u32 = 12;
/// The most resolved lens titles kept.
const MAX_LENS_TITLES: usize = 64;

/// Where the widgets of this module are mounted (set by [`super::super::HexApp::tools_mount_debug_widgets`]).
#[derive(Debug, Default, Clone, Copy)]
pub(in crate::app) struct PanelIds {
    pub(in crate::app) toolbar: Option<WidgetId>,
    pub(in crate::app) timeline: Option<WidgetId>,
    /// The layer over the code with the *Why?* card, the pinned values and the test marks.
    pub(super) causal: Option<WidgetId>,
    sidebar_toolbar: Option<WidgetId>,
    sidebar_timeline: Option<WidgetId>,
    pub(in crate::app) datatip: Option<WidgetId>,
    pub(in crate::app) peek: Option<WidgetId>,
    pub(in crate::app) console: Option<WidgetId>,
    pub(in crate::app) values: Option<WidgetId>,
    pub(in crate::app) picker: Option<WidgetId>,
    pub(in crate::app) last_toolbar_visible: Option<bool>,
    /// The running game's history the time ribbon was last given.
    engine_range: Option<(u64, u64, u64)>,
    pub(in crate::app) last_timeline_visible: Option<bool>,
}

/// An answer about one file, with whether the file changed after it was asked.
#[derive(Debug, Clone)]
pub(in crate::app) struct FileAnswer<T> {
    pub(in crate::app) path: Option<PathBuf>,
    pub(in crate::app) stale: bool,
    pub(in crate::app) items: Vec<T>,
}

/// F7 gutter execution heatmap & inline value snapshot cached per file using `horizon_ui`'s
/// real `LineHeat`, `ExecutionMarkerKind`, and `InlineLineValue` types.
/// Stays dimmed as the "last run" heatmap after completion until toggled off or the buffer edits.
#[derive(Debug, Clone)]
pub(in crate::app) struct HeatmapState {
    pub(in crate::app) enabled: bool,
    pub(in crate::app) path: Option<PathBuf>,
    pub(in crate::app) dimmed_last_run: bool,
    pub(in crate::app) marker: Option<(usize, horizon_ui::ExecutionMarkerKind)>,
    pub(in crate::app) line_values: Vec<horizon_ui::InlineLineValue>,
    pub(in crate::app) dirty: bool,
}

impl Default for HeatmapState {
    fn default() -> Self {
        Self {
            enabled: true,
            path: None,
            dimmed_last_run: false,
            marker: None,
            line_values: Vec::new(),
            dirty: false,
        }
    }
}

impl HeatmapState {
    /// Toggles the F7 execution heatmap overlay on/off.
    pub(in crate::app) fn toggle(&mut self) -> bool {
        self.enabled = !self.enabled;
        self.dirty = true;
        self.enabled
    }

    /// Clears what the paused program showed beside the inspected file when it is saved. The line
    /// heat stays and moves with its lines.
    pub(in crate::app) fn clear_if_path(&mut self, path: &Path) {
        if self
            .path
            .as_deref()
            .is_some_and(|own| crate::tools::debug::same_debug_source(own, path))
        {
            self.marker = None;
            self.line_values.clear();
            self.dimmed_last_run = false;
            self.dirty = true;
        }
    }
}

impl ExtrasState {
    /// The line heat of `path`: the debugger's first, else what a running game reported.
    pub(in crate::app) fn line_heat(&self, path: &Path) -> Option<&Vec<horizon_ui::LineHeat>> {
        self.debug_heat
            .of(path)
            .filter(|rows| !rows.is_empty())
            .or_else(|| self.game_heat.of(path))
    }
}

/// Parses a `hidl/heatmap` custom DAP response JSON body into `horizon_ui::LineHeat` entries.
///
/// Accepts:
/// - `{ "files": { "<path>": [[line, total, upToCurrent, allocs, allocsUpToCurrent, workerHits], ...] } }`
/// - `{ "lines": [...] }` or a top-level array `[...]`
/// - 2..=6 element arrays `[line, total, up_to_current?, allocs?, allocs_up_to_current?, worker_hits?]`
/// - object entries `{ "line", "count"|"total"|"upToCurrent", "allocations"|"allocs", "workerHits"|"workerUpToCurrent"|"worker" }`
///
/// HIDL counts lines from one and the editor from zero, so every line comes out one lower.
pub(in crate::app) fn parse_hidl_heatmap(body: &str) -> Vec<horizon_ui::LineHeat> {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    parse_hidl_heatmap_value(&val)
}

/// The editor's zero-based line of a line number HIDL counts from one. `None` for line 0, which
/// is generated code without a place in the file.
fn editor_line(number: &serde_json::Value) -> Option<usize> {
    usize::try_from(number.as_u64()?).ok()?.checked_sub(1)
}

/// [`parse_hidl_heatmap`] of a body that is JSON already.
pub(in crate::app) fn parse_hidl_heatmap_value(
    val: &serde_json::Value,
) -> Vec<horizon_ui::LineHeat> {
    let parse_entry = |item: &serde_json::Value| -> Option<horizon_ui::LineHeat> {
        if let Some(tuple) = item.as_array() {
            let line = editor_line(tuple.first()?)?;
            let total = tuple
                .get(1)
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0);
            let up_to_current = tuple.get(2).and_then(serde_json::Value::as_u64);
            let allocs = tuple
                .get(3)
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0);
            let allocs_up_to_current = tuple.get(4).and_then(serde_json::Value::as_u64);
            let worker_hits = tuple
                .get(5)
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0);
            let count = up_to_current.unwrap_or(total);
            let allocations = allocs_up_to_current.unwrap_or(allocs);
            return (count > 0 || allocations > 0 || total > 0 || worker_hits > 0).then_some(
                horizon_ui::LineHeat {
                    line,
                    count,
                    allocations,
                    ..Default::default()
                }
                .with_worker_hits(worker_hits),
            );
        }
        let line = editor_line(item.get("line")?)?;
        let count = item
            .get("upToCurrent")
            .or_else(|| item.get("count"))
            .or_else(|| item.get("total"))
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        let allocations = item
            .get("allocationsUpToCurrent")
            .or_else(|| item.get("allocations"))
            .or_else(|| item.get("allocs"))
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        let worker_hits = item
            .get("workerHits")
            .or_else(|| item.get("workerUpToCurrent"))
            .or_else(|| item.get("worker"))
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        (count > 0 || allocations > 0 || worker_hits > 0).then_some(
            horizon_ui::LineHeat {
                line,
                count,
                allocations,
                ..Default::default()
            }
            .with_worker_hits(worker_hits),
        )
    };
    if let Some(files) = val.get("files").and_then(serde_json::Value::as_object) {
        return files
            .values()
            .filter_map(serde_json::Value::as_array)
            .flat_map(|rows| rows.iter())
            .filter_map(parse_entry)
            .collect();
    }
    let arr = val
        .get("lines")
        .and_then(serde_json::Value::as_array)
        .or_else(|| val.as_array());
    let Some(items) = arr else {
        return Vec::new();
    };
    items.iter().filter_map(parse_entry).collect()
}

/// What the extended LSP requests answered, kept for the editor to draw (swatches, links, inline
/// values, semantic highlighting) and for the popups that resolve more of an item.
#[derive(Debug, Default)]
pub(in crate::app) struct ExtrasState {
    pub(in crate::app) colors: Option<FileAnswer<ColorInformation>>,
    pub(in crate::app) color_presentations: Vec<RawColorPresentation>,
    pub(in crate::app) links: Option<FileAnswer<DocumentLink>>,
    pub(in crate::app) inline_values: Option<FileAnswer<InlineValue>>,
    /// F7 HIDL execution heatmap & inline values cache (adapter hook for `CodeEditor`).
    pub(in crate::app) heatmap: HeatmapState,
    /// The heatmap answer that is waited for.
    pub(super) heat_request: super::overlays::HeatRequest,
    /// The variables the paused program had, to mark what changed.
    pub(super) live_values: super::overlays::LiveValues,
    /// Values, costs and test results beside the code.
    pub(super) evidence: super::overlays::Evidence,
    /// When the test task that is running was started.
    test_task_started: Option<SystemTime>,
    /// The line heat of a game that runs in the Engine workspace.
    pub(in crate::app) game_heat: super::overlays::FileHeat,
    /// The line heat the debugger answered with, and the session it is of.
    pub(in crate::app) debug_heat: super::overlays::FileHeat,
    pub(super) debug_heat_session: u64,
    /// The code lenses of the last file asked, with the titles that were resolved for them.
    pub(in crate::app) lenses: Option<FileAnswer<horizon_tooling::CodeLens>>,
    /// The semantic spans of the last file asked (the server's encoding of columns).
    pub(in crate::app) semantic: Option<(PathBuf, Vec<SemanticSpan>)>,
    /// A delta did not fit what was kept: ask again for the whole file.
    pub(in crate::app) semantic_wants_full: bool,
    /// The documentation `completionItem/resolve` gave the item last asked about.
    pub(in crate::app) resolved_completion: Option<CompletionDocumentation>,
    /// The action `codeAction/resolve` completed (with its edit).
    pub(in crate::app) resolved_action: Option<CodeAction>,
    /// What `codeLens/resolve` said, by the request that asked.
    pub(in crate::app) lens_titles: Vec<(RequestId, Option<String>)>,
    /// The last resolved link.
    pub(in crate::app) resolved_link: Option<DocumentLink>,
}

impl ExtrasState {
    /// Takes the title a lens resolved to, once its request was answered.
    pub(in crate::app) fn take_lens_title(&mut self, id: RequestId) -> Option<Option<String>> {
        let at = self
            .lens_titles
            .iter()
            .position(|(asked, _)| *asked == id)?;
        Some(self.lens_titles.remove(at).1)
    }

    fn keep_lens_title(&mut self, id: RequestId, title: Option<String>) {
        if self.lens_titles.len() >= MAX_LENS_TITLES {
            self.lens_titles.remove(0);
        }
        self.lens_titles.push((id, title));
    }

    fn absorb(&mut self, extra: LspExtra) {
        match extra {
            LspExtra::Colors {
                path,
                stale,
                result: Ok(items),
            } => self.colors = Some(FileAnswer { path, stale, items }),
            LspExtra::ColorPresentations {
                result: Ok(items), ..
            } => self.color_presentations = items,
            LspExtra::Links {
                path,
                stale,
                result: Ok(items),
            } => self.links = Some(FileAnswer { path, stale, items }),
            LspExtra::LinkResolved {
                result: Ok(link), ..
            } => self.resolved_link = link,
            LspExtra::InlineValues {
                path,
                stale,
                result: Ok(items),
            } => self.inline_values = Some(FileAnswer { path, stale, items }),
            // live values and capabilities live in `Tools`; errors are shown by the caller
            _ => {}
        }
    }

    /// Forgets what was answered about a file that went away or was edited.
    pub(in crate::app) fn forget_file(&mut self, path: &Path) {
        let is = |p: &Option<PathBuf>| p.as_deref() == Some(path);
        if self.colors.as_ref().is_some_and(|a| is(&a.path)) {
            self.colors = None;
        }
        if self.links.as_ref().is_some_and(|a| is(&a.path)) {
            self.links = None;
        }
        if self.inline_values.as_ref().is_some_and(|a| is(&a.path)) {
            self.inline_values = None;
        }
        if self.lenses.as_ref().is_some_and(|a| is(&a.path)) {
            self.lenses = None;
        }
        if self.semantic.as_ref().is_some_and(|(p, _)| p == path) {
            self.semantic = None;
        }
    }
}

/// Which bottom widget [`super::super::HexApp::tools_show_bottom_widget`] brings up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::app) enum BottomWidget {
    Console,
    Values,
    Picker,
}

impl super::super::HexApp {
    // -----------------------------------------------------------------------
    // Mounting and per-frame sync

    /// Adds the debug toolbar and the time-travel scrubber to the editor area and the debug
    /// console, the HIDL values pane and the task picker to the bottom pane, all hidden until
    /// asked for. Call once, after the panes exist (next to where `ProblemsPanel` and `OutputPanel`
    /// are mounted). Does nothing the second time.
    pub(in crate::app) fn tools_mount_debug_widgets(&mut self) {
        if self.tools_state.panel_ids.console.is_some() {
            return;
        }
        let icon_font = self.theme.icon_font();
        let center = self.with_center_ui(|ui| {
            let mut tb = DebugToolbar::new();
            tb.set_icon_font(icon_font.clone());
            let toolbar = ui.add(tb);
            ui.set_style(
                toolbar,
                Style {
                    anchor: Origin::Top,
                    pivot: Some(Origin::Top),
                    position: vec2(0.0, CRUMB_H + TOOLBAR_GAP),
                    ..Default::default()
                },
            );
            ui.set_visible(toolbar, false);
            let timeline = ui.add(TimelineBar::new());
            ui.set_style(
                timeline,
                Style {
                    anchor: Origin::Top,
                    pivot: Some(Origin::Top),
                    position: vec2(0.0, CRUMB_H),
                    fill: Fill::Horizontal,
                    size: vec2(0.0, TIME_RIBBON_H),
                    ..Default::default()
                },
            );
            ui.set_visible(timeline, false);
            let causal = ui.add(CausalLayer::new());
            ui.set_style(
                causal,
                Style {
                    anchor: Origin::TopLeft,
                    pivot: Some(Origin::TopLeft),
                    fill: Fill::Both,
                    ..Default::default()
                },
            );
            ui.set_z(causal, 1);
            ui.set_visible(causal, false);
            let mut dt = DataTipCard::new();
            dt.set_icon_font(icon_font.clone());
            let datatip = ui.add(dt);
            ui.set_style(
                datatip,
                Style {
                    anchor: Origin::TopLeft,
                    pivot: Some(Origin::TopLeft),
                    fill: Fill::Both,
                    ..Default::default()
                },
            );
            ui.set_visible(datatip, false);
            let mut pk = PeekCard::new();
            pk.set_icon_font(icon_font.clone());
            let peek = ui.add(pk);
            ui.set_style(
                peek,
                Style {
                    anchor: Origin::TopLeft,
                    pivot: Some(Origin::TopLeft),
                    fill: Fill::Both,
                    ..Default::default()
                },
            );
            ui.set_visible(peek, false);
            (toolbar, timeline, datatip, peek, causal)
        });
        let sidebar = self.with_sidebar_ui(|ui| {
            let toolbar = ui.add(DebugToolbar::sidebar(icon_font.clone()));
            let timeline = ui.add(TimelineBar::new());
            for (widget, anchor, height) in [
                (toolbar, Origin::TopLeft, 36.0),
                (timeline, Origin::BottomLeft, SIDEBAR_TIMELINE_H),
            ] {
                ui.set_style(
                    widget,
                    Style {
                        anchor,
                        pivot: Some(anchor),
                        fill: Fill::Horizontal,
                        size: vec2(0.0, height),
                        ..Style::default()
                    },
                );
                ui.set_z(widget, 1);
                ui.set_visible(widget, false);
            }
            (toolbar, timeline)
        });
        if let Some((toolbar, timeline)) = sidebar {
            self.tools_state.panel_ids.sidebar_toolbar = Some(toolbar);
            self.tools_state.panel_ids.sidebar_timeline = Some(timeline);
        }
        let bottom = self.with_bottom_ui(|ui| {
            let console = ui.add(DebugConsolePanel::new());
            let mut values = HidlValuesPanel::new();
            values.set_icon_font(icon_font);
            let values = ui.add(values);
            let picker = ui.add(TaskPickerPanel::new());
            for w in [console, values, picker] {
                ui.set_style(
                    w,
                    Style {
                        anchor: Origin::TopLeft,
                        pivot: Some(Origin::TopLeft),
                        position: vec2(0.0, TAB_STRIP_H),
                        fill: Fill::Both,
                        ..Default::default()
                    },
                );
                ui.set_visible(w, false);
            }
            (console, values, picker)
        });
        if let Some((toolbar, timeline, datatip, peek, causal)) = center {
            self.tools_state.panel_ids.causal = Some(causal);
            self.tools_state.panel_ids.toolbar = Some(toolbar);
            self.tools_state.panel_ids.timeline = Some(timeline);
            self.tools_state.panel_ids.datatip = Some(datatip);
            self.tools_state.panel_ids.peek = Some(peek);
        }
        if let Some((console, values, picker)) = bottom {
            self.tools_state.panel_ids.console = Some(console);
            self.tools_state.panel_ids.values = Some(values);
            self.tools_state.panel_ids.picker = Some(picker);
        }
    }

    /// Closes `DataTipCard` or `PeekCard` on `Escape` when open.
    pub(in crate::app) fn tools_close_cards_escape(&mut self) -> bool {
        if self.tools.debug.why().is_some() {
            self.tools.debug.close_why();
            return true;
        }
        let datatip = self.tools_state.panel_ids.datatip;
        let peek = self.tools_state.panel_ids.peek;
        self.with_center_ui(|ui| {
            if let Some(id) = datatip
                && ui.is_visible(id)
            {
                ui.set_visible(id, false);
                return true;
            }
            if let Some(id) = peek
                && let Some(card) = ui.get_mut::<PeekCard>(id)
                && card.is_open()
            {
                card.clear();
                ui.set_visible(id, false);
                return true;
            }
            false
        })
        .unwrap_or(false)
    }

    /// Drains actions emitted by `DataTipCard` and `PeekCard`.
    pub(in crate::app) fn tools_poll_cards(&mut self) {
        let datatip = self.tools_state.panel_ids.datatip;
        let peek = self.tools_state.panel_ids.peek;
        let Some((dt_actions, pk_actions)) = self.with_center_ui(|ui| {
            let dt_actions = datatip
                .and_then(|id| ui.get_mut::<DataTipCard>(id))
                .map(DataTipCard::drain_actions)
                .unwrap_or_default();
            let pk_actions = peek
                .and_then(|id| ui.get_mut::<PeekCard>(id))
                .map(PeekCard::drain_actions)
                .unwrap_or_default();
            (dt_actions, pk_actions)
        }) else {
            return;
        };
        for act in dt_actions {
            match act {
                DataTipAction::Close => {
                    if let Some(id) = datatip {
                        let _ = self.with_center_ui(|ui| ui.set_visible(id, false));
                    }
                }
                DataTipAction::Expand(var_ref) => {
                    let _ = self.tools.debug.request_variables(var_ref);
                }
                DataTipAction::PinWatch(expr) => {
                    self.tools.debug.add_watch(&expr);
                    self.tools_state.debug_panel_dirty = true;
                }
                DataTipAction::WhyDidChange(expr) => {
                    if let Err(why_not) = self.tools.debug.ask_why(&expr) {
                        self.set_status(why_not, true);
                    }
                    self.tools_state.debug_panel_dirty = true;
                }
                DataTipAction::SetValue {
                    name,
                    value,
                    variables_reference,
                } => {
                    let _ = self
                        .tools
                        .debug
                        .set_variable(variables_reference, &name, &value);
                    self.tools_state.debug_panel_dirty = true;
                }
            }
        }
        for act in pk_actions {
            match act {
                PeekAction::Close => {
                    if let Some(id) = peek {
                        let _ = self.with_center_ui(|ui| {
                            if let Some(card) = ui.get_mut::<PeekCard>(id) {
                                card.clear();
                            }
                            ui.set_visible(id, false);
                        });
                    }
                }
                PeekAction::Open(loc) => {
                    let path = std::path::PathBuf::from(&loc.path);
                    self.queue.push(AppAction::OpenFileAt {
                        path,
                        line: loc.line,
                        column: loc.column,
                    });
                    if let Some(id) = peek {
                        let _ = self.with_center_ui(|ui| {
                            if let Some(card) = ui.get_mut::<PeekCard>(id) {
                                card.clear();
                            }
                            ui.set_visible(id, false);
                        });
                    }
                }
            }
        }
    }

    /// Shows one of the bottom widgets of this module (and hides the others of it). The host's
    /// own tab switching must hide the terminal, Problems and Output while it is shown, and call
    /// [`Self::tools_hide_bottom_widgets`] when one of its tabs is chosen again.
    pub(super) fn tools_show_bottom_widget(&mut self, which: BottomWidget) -> bool {
        let ids = self.tools_state.panel_ids;
        let chosen = match which {
            BottomWidget::Console => ids.console,
            BottomWidget::Values => ids.values,
            BottomWidget::Picker => ids.picker,
        };
        let Some(chosen) = chosen else {
            return false;
        };
        let host_widgets = [self.terminal_panel, self.problems_panel, self.output_panel];
        self.with_bottom_ui(|ui| {
            for id in host_widgets.into_iter().flatten() {
                ui.set_visible(id, false);
            }
            for id in [ids.console, ids.values, ids.picker].into_iter().flatten() {
                ui.set_visible(id, id == chosen);
            }
        });
        self.tools_state.debug_panel_dirty = true;
        true
    }

    /// Hides the bottom widgets of this module (the host shows its own tab again).
    pub(in crate::app) fn tools_hide_bottom_widgets(&mut self) {
        let ids = self.tools_state.panel_ids;
        self.with_bottom_ui(|ui| {
            for id in [ids.console, ids.values, ids.picker].into_iter().flatten() {
                ui.set_visible(id, false);
            }
        });
    }

    fn tools_poll_debug_sidebar(&mut self, actions: &mut Vec<AppAction>) -> bool {
        let ids = self.tools_state.panel_ids;
        let (Some(workbench), Some(panel), Some(toolbar), Some(timeline)) = (
            self.workbench_host,
            self.debug_panel,
            ids.sidebar_toolbar,
            ids.sidebar_timeline,
        ) else {
            return false;
        };
        let Some(wb) = self.ui.get_mut::<DockWorkbenchHost>(workbench) else {
            return false;
        };
        let mut sidebar = wb.dock_host.ensure_pane_ui(crate::dock::SIDEBAR_ID);
        let visible = self.sidebar_visible && sidebar.is_visible(panel);
        let needs_trust = !self.tools.policy.workspace_trusted
            && (self.tools.workspace_root().is_some() || self.tools_state.debug_trust_needed);

        if let Some(bar) = sidebar.get_mut::<DebugToolbar>(toolbar) {
            actions.extend(bar.apply_to_tools(&mut self.tools));
            bar.set_sidebar_state(needs_trust, self.tools_state.extras.heatmap.enabled);
        }
        let mut timeline_visible = false;
        if let Some(bar) = sidebar.get_mut::<TimelineBar>(timeline) {
            actions.extend(bar.apply_to_tools(&mut self.tools));
            timeline_visible = visible && bar.is_relevant();
        }
        for (id, show) in [(toolbar, visible), (timeline, timeline_visible)] {
            if sidebar.is_visible(id) != show {
                sidebar.set_visible(id, show);
            }
        }
        let header = DebugToolbar::sidebar_height(sidebar.viewport().width, needs_trust);
        if sidebar
            .style(toolbar)
            .is_some_and(|style| style.size.y != header)
            && let Some(style) = sidebar.style_mut(toolbar)
        {
            style.size.y = header;
        }
        let margin = horizon_core::Insets::new(
            0.0,
            header,
            0.0,
            if timeline_visible {
                SIDEBAR_TIMELINE_H
            } else {
                0.0
            },
        );
        if sidebar
            .style(panel)
            .is_some_and(|style| style.margin != margin)
            && let Some(style) = sidebar.style_mut(panel)
        {
            style.margin = margin;
        }
        timeline_visible
    }

    /// The height the time ribbon takes at the top of the editor area, nothing while it is away.
    pub(in crate::app) fn tools_ribbon_height(&self) -> f32 {
        if self.tools_state.panel_ids.last_timeline_visible == Some(true) {
            TIME_RIBBON_H
        } else {
            0.0
        }
    }

    /// Per-frame: feeds the mounted widgets from the tools, applies what they asked for, and shows
    /// the toolbar and the scrubber while they are of use. Call from `tools_poll` after the
    /// debugger panel step. Cheap while nothing is mounted.
    pub(super) fn tools_poll_debug_widgets(&mut self, dirty: bool) {
        let ids = self.tools_state.panel_ids;
        if ids.toolbar.is_none() && ids.console.is_none() {
            return;
        }
        // A running game without a debug session has its own history on the ribbon.
        let engine_range = if self.tools.debug.is_debugging() {
            None
        } else {
            self.engine_history()
        };
        let engine_moved = engine_range != ids.engine_range;
        self.tools_state.panel_ids.engine_range = engine_range;
        let should_sync = dirty || self.tools.debug.is_debugging() || engine_moved;
        let mut actions: Vec<AppAction> = Vec::new();
        let sidebar_timeline_visible = self.tools_poll_debug_sidebar(&mut actions);

        // the center: toolbar and scrubber
        // The breadcrumb bar covers the top of the editor area, so the time ribbon goes under it
        // and the toolbar under the ribbon
        let under_crumbs = if self.outline_crumbs_visible() {
            CRUMB_H
        } else {
            0.0
        };
        let ribbon = if ids.last_timeline_visible == Some(true) {
            TIME_RIBBON_H
        } else {
            0.0
        };
        let highest = TOOLBAR_GAP + under_crumbs + ribbon + self.guidance_bar_height();
        let mut drag = None;
        let mut toolbar_visible = None;
        let mut timeline_visible = None;
        let mut ribbon_met = false;
        if let Some(wb_id) = self.workbench_host
            && let Some(wb) = self.ui.get_mut::<DockWorkbenchHost>(wb_id)
        {
            let center = wb.ensure_center_ui();
            if let Some(id) = ids.toolbar
                && let Some(bar) = center.get_mut::<DebugToolbar>(id)
            {
                let bar_actions = bar.apply_to_tools(&mut self.tools);
                let sync_bar = should_sync || !bar_actions.is_empty();
                actions.extend(bar_actions);
                if sync_bar {
                    bar.sync_from_tools(&self.tools);
                    bar.set_sidebar_state(false, self.tools_state.extras.heatmap.enabled);
                    toolbar_visible = Some(bar.is_visible());
                }
                let moved = bar.take_drag();
                if moved != Vec2::ZERO {
                    drag = Some(moved);
                }
            }
            if let Some(id) = ids.timeline
                && let Some(bar) = center.get_mut::<TimelineBar>(id)
            {
                if engine_moved {
                    bar.show_engine(engine_range);
                }
                let bar_actions = bar.apply_to_tools(&mut self.tools);
                let sync_bar = should_sync || !bar_actions.is_empty();
                actions.extend(bar_actions);
                if sync_bar {
                    bar.sync_from_tools(&self.tools);
                    timeline_visible = Some(bar.is_relevant() && !sidebar_timeline_visible);
                    ribbon_met |= bar.is_relevant();
                }
            }
            if let Some(id) = ids.toolbar {
                if let Some(visible) = toolbar_visible
                    && self.tools_state.panel_ids.last_toolbar_visible != Some(visible)
                {
                    center.set_visible(id, visible);
                    self.tools_state.panel_ids.last_toolbar_visible = Some(visible);
                }
                let moved = drag.unwrap_or(Vec2::ZERO);
                let too_high = center
                    .style(id)
                    .is_some_and(|style| style.position.y + moved.y < highest);
                if (moved != Vec2::ZERO || too_high)
                    && let Some(style) = center.style_mut(id)
                {
                    style.position += moved;
                    style.position.y = style.position.y.max(highest);
                }
            }
            if let Some(id) = ids.timeline
                && center
                    .style(id)
                    .is_some_and(|style| style.position.y != under_crumbs)
                && let Some(style) = center.style_mut(id)
            {
                style.position.y = under_crumbs;
            }
            if let (Some(id), Some(visible)) = (ids.timeline, timeline_visible)
                && self.tools_state.panel_ids.last_timeline_visible != Some(visible)
            {
                center.set_visible(id, visible);
                self.tools_state.panel_ids.last_timeline_visible = Some(visible);
            }
        }

        // The first time the ribbon has something to show, it says what it is for.
        if ribbon_met {
            self.guidance_reveal(crate::app::reveal::Feature::TimeRibbon);
        }

        // the bottom: console, values, picker
        if let Some(wb_id) = self.workbench_host
            && let Some(wb) = self.ui.get_mut::<DockWorkbenchHost>(wb_id)
        {
            let mut bottom = wb.dock_host.ensure_pane_ui(crate::dock::BOTTOM_ID);
            if let Some(id) = ids.console
                && let Some(panel) = bottom.get_mut::<DebugConsolePanel>(id)
            {
                let panel_actions = panel.apply_to_tools(&mut self.tools);
                let sync_panel = should_sync || !panel_actions.is_empty();
                actions.extend(panel_actions);
                if sync_panel {
                    panel.sync_from_tools(&self.tools);
                }
            }
            if let Some(id) = ids.values
                && let Some(panel) = bottom.get_mut::<HidlValuesPanel>(id)
            {
                let panel_actions = panel.apply_to_tools(&mut self.tools);
                let sync_panel = should_sync || !panel_actions.is_empty();
                actions.extend(panel_actions);
                if sync_panel {
                    panel.sync_from_tools(&self.tools);
                }
            }
            if let Some(id) = ids.picker
                && let Some(panel) = bottom.get_mut::<TaskPickerPanel>(id)
            {
                actions.extend(panel.drain_app_actions());
            }
        }

        if !actions.is_empty() {
            self.tools_state.debug_panel_dirty = true;
            self.tools_state.last_gutter_path = None;
            self.queue.extend(actions);
        }
    }

    // -----------------------------------------------------------------------
    // Fix and resume

    /// Swaps the active editor's text into the HIDL session that is stopped on a fault
    /// (`hidl/fixAndResume`). The adapter compiles it first; an error leaves the session at the
    /// fault with the old code.
    pub(super) fn tools_debug_fix_and_resume(&mut self) {
        let Some(path) = self.editor.active_path().map(Path::to_path_buf) else {
            self.set_status("Open the file that holds the fix first", true);
            return;
        };
        let text = self.with_editor(|ed| {
            let tab = ed
                .tabs()
                .iter()
                .find(|t| t.path() == Some(path.as_path()))?;
            Some(tab.document().lines().to_vec().join("\n"))
        });
        let Some(text) = text else {
            self.set_status("The active file is not open", true);
            return;
        };
        match self.tools.debug.fix_and_resume(&path, &text) {
            Ok(_) => self.set_status("Applying the fix to the stopped session...", false),
            Err(err) => self.set_status(err, true),
        }
        self.tools_state.debug_panel_dirty = true;
    }

    /// A file was saved: while a HIDL session is paused, a saved `.hor` file is the fix, unless
    /// the `hidl_fix_on_save` setting is off.
    pub(super) fn tools_apply_fix_on_save(&mut self, path: &Path, text: Option<String>) {
        self.tools_state.extras.forget_file(path);
        if !self.settings.borrow().hidl_fix_on_save {
            return;
        }
        let actions = self.tools.on_saved_apply_fix(path, text);
        if !actions.is_empty() {
            self.tools_state.debug_panel_dirty = true;
            self.queue.extend(actions);
        }
    }

    // -----------------------------------------------------------------------
    // Commands

    /// The commands of this module. `true` when `cmd_id` was one of them.
    pub(super) fn tools_handle_extra_command(&mut self, cmd_id: &str) -> bool {
        // commands that carry their argument after a colon
        for prefix in [
            "debug.jump_to_tick:",
            "debug.patch_fault:",
            "debug.add_watch:",
        ] {
            if cmd_id.starts_with(prefix) {
                let loc = self.active_location();
                let actions = self.tools.dispatch_command(cmd_id, loc.as_ref());
                self.queue.extend(actions);
                self.tools_state.debug_panel_dirty = true;
                return true;
            }
        }
        if cmd_id.starts_with(RUN_COMMAND_PREFIX) {
            self.tools_run_task_by_command(cmd_id);
            return true;
        }
        let norm = crate::tools::Tools::normalize_command_id(cmd_id);
        match norm {
            "debug.step_back"
            | "debug.reverse_continue"
            | "debug.timeline"
            | "debug.abandon_entry"
            | "debug.clear_watches"
            | "debug.enable_all_breakpoints"
            | "debug.disable_all_breakpoints"
            | "debug.remove_all_breakpoints"
            | "hidl.live_values"
            | "hidl.capabilities"
            | "lsp.document_colors"
            | "lsp.document_links" => {
                let loc = self.active_location();
                let actions = self.tools.dispatch_command(norm, loc.as_ref());
                self.queue.extend(actions);
                self.tools_state.debug_panel_dirty = true;
                if norm.ends_with("_breakpoints") {
                    self.tools_state.last_gutter_path = None;
                    self.tools_sync_active_editor_gutter();
                }
                true
            }
            "debug.fix_and_resume" => {
                self.tools_debug_fix_and_resume();
                true
            }
            "debug.patch_fault" => {
                self.set_status(
                    "Patch with a value from the debug console: :patch <expression>",
                    false,
                );
                self.tools_show_bottom_widget(BottomWidget::Console);
                true
            }
            "debug.add_watch" => {
                self.set_status(
                    "Add a watch with + in the debug sidebar, or in the console: :watch <expression>",
                    false,
                );
                self.queue.push(AppAction::ShowSidebarView(
                    crate::bridge::SidebarView::Tools,
                ));
                true
            }
            "debug.show_console" | "hidl.console" => {
                if !self.tools_show_bottom_widget(BottomWidget::Console) {
                    self.set_status("The debug console is not mounted yet", true);
                }
                true
            }
            "hidl.values" => {
                self.tools.refresh_hidl_values();
                if self.settings.borrow().hidl_live_values {
                    let _ = self.tools.hidl_live_values(None);
                }
                if !self.tools_show_bottom_widget(BottomWidget::Values) {
                    self.set_status("The HIDL values pane is not mounted yet", true);
                }
                true
            }
            "hidl.step_back" => {
                self.tools.debug.step_back();
                true
            }
            "hidl.reverse_continue" => {
                self.tools.debug.reverse_continue();
                true
            }
            "hidl.fix_and_resume" => {
                self.queue
                    .push(AppAction::RunCommand("debug.fix_and_resume".to_owned()));
                true
            }
            "hidl.replay_record" => {
                self.tools_hidl_replay(false);
                true
            }
            "hidl.replay_verify" => {
                self.tools_hidl_replay(true);
                true
            }
            "hidl.toggle_heatmap" => {
                self.tools_toggle_heatmap();
                true
            }
            "hidl.toggle_live_values" => {
                let next = {
                    let mut s = self.settings.borrow_mut();
                    s.hidl_live_values = !s.hidl_live_values;
                    s.hidl_live_values
                };
                if next {
                    let _ = self.tools.hidl_live_values(None);
                }
                self.set_status(
                    if next {
                        "HIDL inline live values enabled"
                    } else {
                        "HIDL inline live values disabled"
                    },
                    false,
                );
                true
            }
            "lsp.semantic_tokens" => {
                self.tools_request_semantic_tokens();
                true
            }
            "lsp.set_up" => {
                self.tools_open_server_setup();
                true
            }
            "lsp.inline_values" => {
                if self
                    .tools
                    .request_inline_values_at_stop(INLINE_VALUE_CONTEXT)
                    .is_none()
                {
                    self.set_status(
                        "Inline values need a stopped debugger and a server that offers them",
                        false,
                    );
                }
                true
            }
            "debug.why" => {
                match self.tools_word_at_caret() {
                    Some(name) => {
                        if let Err(why_not) = self.tools.debug.ask_why(&name) {
                            self.set_status(why_not, true);
                        }
                    }
                    None => self.set_status("Put the caret on a variable first", false),
                }
                true
            }
            "debug.why_back" => {
                if let Err(why_not) = self.tools.debug.ask_why_before() {
                    self.set_status(why_not, true);
                }
                true
            }
            "debug.why_jump" => {
                self.tools_jump_to_why();
                true
            }
            "debug.close_why" => {
                self.tools.debug.close_why();
                true
            }
            "debug.pin_value" => {
                match self.tools_word_at_caret() {
                    Some(name) => self.tools_pin_value(&name),
                    None => self.set_status("Put the caret on a variable first", false),
                }
                true
            }
            "debug.next_hot_spot" => {
                self.tools_next_hot_spot();
                true
            }
            "tasks.run_test_task" => {
                self.tools_run_group_task(TaskGroup::Test, "test");
                true
            }
            "tasks.run_watch_task" => {
                self.tools_run_watch_task();
                true
            }
            _ => false,
        }
    }

    /// The variable or path (`state.hits`) the caret is in or just after.
    fn tools_word_at_caret(&mut self) -> Option<String> {
        self.with_mounted_editor(|code| {
            let document = code.document();
            let caret = document.caret();
            let line = document.lines().get(caret.line)?;
            word_around(line, caret.column).map(str::to_owned)
        })
        .flatten()
    }

    /// Asks for the semantic tokens of the active file.
    pub(super) fn tools_request_semantic_tokens(&mut self) {
        let Some(path) = self.editor.active_path().map(Path::to_path_buf) else {
            return;
        };
        let line_count = self.with_editor(|ed| {
            ed.tabs()
                .iter()
                .find(|t| t.path() == Some(path.as_path()))
                .map_or(0, |t| t.document().lines().len())
        });
        let count = u32::try_from(line_count).unwrap_or(u32::MAX);
        self.tools_state.extras.semantic_wants_full = false;
        if self.tools.request_semantic_tokens(&path, count).is_none() {
            self.tools_notify_no_server(&path, "semantic highlighting");
        }
    }

    // -----------------------------------------------------------------------
    // Tasks

    /// Refreshes the task list into the picker and shows it. `false` when it is not mounted (the
    /// caller then lists the tasks in the Output panel).
    pub(super) fn tools_show_task_picker(&mut self) -> bool {
        let Some(id) = self.tools_state.panel_ids.picker else {
            return false;
        };
        let active = self.editor.active_path().map(Path::to_path_buf);
        let tasks = self.tools.refresh_tasks(active.as_deref(), None);
        let mut set = false;
        if let Some(wb_id) = self.workbench_host
            && let Some(wb) = self.ui.get_mut::<DockWorkbenchHost>(wb_id)
        {
            let mut bottom = wb.dock_host.ensure_pane_ui(crate::dock::BOTTOM_ID);
            if let Some(panel) = bottom.get_mut::<TaskPickerPanel>(id) {
                panel.set_tasks(&tasks, &self.tools.tasks);
                set = true;
            }
        }
        if !set {
            return false;
        }
        self.tools_show_bottom_widget(BottomWidget::Picker)
    }

    /// Runs the task a `tasks.run:<tab id>` command names, dependencies first.
    pub(super) fn tools_run_task_by_command(&mut self, cmd_id: &str) {
        let active = self.editor.active_path().map(Path::to_path_buf);
        let tasks = self.tools.refresh_tasks(active.as_deref(), None);
        let Some(task) = task_for_run_command(cmd_id, &tasks).cloned() else {
            self.set_status("That task is no longer in tasks.hor", true);
            return;
        };
        match self.tools.tasks.build_plan(&tasks, &task, cfg!(windows)) {
            Ok(plan) => {
                self.tools_hide_bottom_widgets();
                self.terminal_run_task_plan(plan);
            }
            Err(err) => {
                self.tools.output.append_line(
                    OutputChannelId::Tasks,
                    format!("Task '{}' could not be planned: {err}", task.name),
                    OutputStream::Stderr,
                    true,
                );
                self.tools_state.output_panel_dirty = true;
                self.set_status(err, true);
            }
        }
    }

    /// Runs the default task of a group (`Test`), or says there is none.
    fn tools_run_group_task(&mut self, group: TaskGroup, word: &str) {
        let active = self.editor.active_path().map(Path::to_path_buf);
        match self
            .tools
            .plan_default_task(&group, active.as_deref(), cfg!(windows))
        {
            Ok(Some(plan)) => {
                if word == "test" {
                    self.tools_state.extras.test_task_started = Some(SystemTime::now());
                }
                self.terminal_run_task_plan(plan);
            }
            Ok(None) => self.set_status(format!("No {word} task in tasks.hor"), false),
            Err(err) => self.set_status(err, true),
        }
    }

    /// Runs the first task that watches (a `watch` group, or a command like `dotnet watch`).
    fn tools_run_watch_task(&mut self) {
        let active = self.editor.active_path().map(Path::to_path_buf);
        let tasks = self.tools.refresh_tasks(active.as_deref(), None);
        let Some(task) = tasks
            .iter()
            .find(|t| is_watch(t) && t.is_default)
            .or_else(|| tasks.iter().find(|t| is_watch(t)))
            .cloned()
        else {
            self.set_status("No watch task in tasks.hor", false);
            return;
        };
        match self.tools.tasks.build_plan(&tasks, &task, cfg!(windows)) {
            Ok(plan) => {
                self.terminal_run_task_plan(plan);
            }
            Err(err) => self.set_status(err, true),
        }
    }

    /// A task or build ended with `output`: reads the problems that need the end of the run (the
    /// linker's, the .NET SDK's) into the Problems list. Call from `terminal_task_finished`.
    pub(in crate::app) fn tools_task_output_finished(&mut self, output: &str, exit_code: i32) {
        let built = self.editor.active_path().map(Path::to_path_buf);
        self.tools
            .ingest_build_finished(output, exit_code, built.as_deref());
        self.diagnostics_dirty = true;
        if let Some(started) = self.tools_state.extras.test_task_started.take() {
            self.agentic_note_test_task(started, exit_code);
        }
    }

    // -----------------------------------------------------------------------
    // Answers

    /// Takes an extension event as one of the extended results; returns `true` when it was one
    /// (the caller then still shows the event's summary).
    pub(super) fn tools_absorb_extension_event(
        &mut self,
        event: &crate::tools::ExtensionEvent,
    ) -> bool {
        let Some(extra) = self.tools.note_extension_event(event) else {
            return false;
        };
        self.tools_state.debug_panel_dirty = true;
        self.tools_state.extras.absorb(extra);
        true
    }

    /// Handles the answers of the extended requests. `true` when `done` was one.
    pub(super) fn tools_handle_extra_response(&mut self, done: &LspCompleted) -> bool {
        match (&done.kind, &done.answer) {
            (LspRequestKind::SemanticTokens, Answer::Semantic(Some(spans))) => {
                if let Some(path) = &done.path {
                    self.tools_state.extras.semantic = Some((path.clone(), spans.clone()));
                }
                true
            }
            (LspRequestKind::SemanticTokens, Answer::Semantic(None)) => {
                self.tools_state.extras.semantic_wants_full = true;
                true
            }
            (LspRequestKind::ResolveCompletion, Answer::CompletionResolved(doc)) => {
                self.tools_state.extras.resolved_completion = doc.clone();
                true
            }
            (LspRequestKind::ResolveCodeAction, Answer::ActionResolved(action)) => {
                self.tools_state.extras.resolved_action = action.clone();
                true
            }
            (LspRequestKind::ResolveCodeLens, Answer::LensTitle(title)) => {
                self.tools_state
                    .extras
                    .keep_lens_title(done.id, title.clone());
                true
            }
            (
                LspRequestKind::SemanticTokens
                | LspRequestKind::ResolveCompletion
                | LspRequestKind::ResolveCodeAction
                | LspRequestKind::ResolveCodeLens,
                Answer::Failed(_),
            ) => true,
            _ => false,
        }
    }

    /// Runs deterministic HIDL replay (`hidl replay record|verify`) on the active
    /// `.hor` file, streaming output to the HIDL/Debug output channel and showing a toast.
    fn tools_hidl_replay(&mut self, verify: bool) {
        let Some(path) = self
            .editor
            .active_path()
            .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("hor")))
            .map(Path::to_path_buf)
        else {
            self.set_status("Open a .hor file first to run HIDL replay", true);
            return;
        };
        let Some(hidl_bin) = crate::tools::hidl::resolve_hidl_binary(None) else {
            self.set_status(
                "Could not locate standalone hidl executable for HIDL replay",
                true,
            );
            return;
        };
        let recording = path.with_extension("replay");
        let mut cmd = std::process::Command::new(&hidl_bin);
        cmd.arg("replay");
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        if verify {
            if !recording.is_file() {
                self.set_status(
                    format!(
                        "No replay recording found at {} (run HIDL: Replay Record first)",
                        recording.display()
                    ),
                    true,
                );
                return;
            }
            cmd.arg("verify").arg(&recording).arg(&path);
        } else {
            cmd.arg("record").arg("--out").arg(&recording).arg(&path);
        }
        let started = std::time::Instant::now();
        match cmd.output() {
            Ok(out) => {
                let ms = started.elapsed().as_millis();
                let stdout = String::from_utf8_lossy(&out.stdout);
                let stderr = String::from_utf8_lossy(&out.stderr);
                if !stdout.trim().is_empty() {
                    self.tools.output.append_line(
                        crate::tools::output::OutputChannelId::LanguageServers,
                        stdout.trim().to_owned(),
                        crate::tools::output::OutputStream::Stdout,
                        false,
                    );
                }
                if !stderr.trim().is_empty() {
                    self.tools.output.append_line(
                        crate::tools::output::OutputChannelId::LanguageServers,
                        stderr.trim().to_owned(),
                        crate::tools::output::OutputStream::Stderr,
                        !out.status.success(),
                    );
                }
                self.tools_state.output_panel_dirty = true;
                if out.status.success() {
                    let msg = if verify {
                        format!("HIDL replay verified in {ms} ms: {}", recording.display())
                    } else {
                        format!("HIDL replay recorded in {ms} ms: {}", recording.display())
                    };
                    self.set_status(msg, false);
                } else {
                    self.set_status(
                        format!(
                            "HIDL replay {} failed: {}",
                            if verify { "verify" } else { "record" },
                            stderr.trim()
                        ),
                        true,
                    );
                }
            }
            Err(err) => self.set_status(format!("Failed to launch HIDL replay: {err}"), true),
        }
    }

    /// Whether the debug session is running, for the toolbar's visibility in a host that wants to
    /// decide itself.
    pub(in crate::app) fn tools_debug_session_active(&self) -> bool {
        matches!(
            self.tools.debug.state(),
            Some(DapState::Starting | DapState::Running | DapState::Stopped)
        )
    }
}

/// The identifier, dots included, around the byte `at` of `line`.
fn word_around(line: &str, at: usize) -> Option<&str> {
    let part = |c: char| c.is_alphanumeric() || c == '_' || c == '.';
    let start = line.get(..at)?.rfind(|c| !part(c)).map_or(0, |i| {
        i + line[i..].chars().next().map_or(1, char::len_utf8)
    });
    let end = line[at..].find(|c| !part(c)).map_or(line.len(), |i| at + i);
    let word = line[start..end].trim_matches('.');
    word.chars()
        .next()
        .is_some_and(|c| !c.is_ascii_digit())
        .then_some(word)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_hidl_heatmap_supports_legacy_tuples_and_worker_hits() {
        let legacy = parse_hidl_heatmap("[[4, 12], [7, 10, 6, 3, 2]]");
        assert_eq!(legacy.len(), 2);
        assert_eq!(
            legacy[0],
            horizon_ui::LineHeat {
                line: 3,
                count: 12,
                allocations: 0,
                ..Default::default()
            }
            .with_worker_hits(0)
        );
        assert_eq!(
            legacy[1],
            horizon_ui::LineHeat {
                line: 6,
                count: 6,
                allocations: 2,
                ..Default::default()
            }
            .with_worker_hits(0)
        );

        let with_workers = parse_hidl_heatmap(
            r#"{
                "files": {
                    "scripts/WorldGen.hor": [
                        [10, 20, 15, 4, 2, 9],
                        [12, 0, 0, 0, 0, 5]
                    ]
                }
            }"#,
        );
        assert_eq!(with_workers.len(), 2);
        assert_eq!(
            with_workers[0],
            horizon_ui::LineHeat {
                line: 9,
                count: 15,
                allocations: 2,
                ..Default::default()
            }
            .with_worker_hits(9)
        );
        assert_eq!(
            with_workers[1],
            horizon_ui::LineHeat {
                line: 11,
                count: 0,
                allocations: 0,
                ..Default::default()
            }
            .with_worker_hits(5)
        );

        let objects = parse_hidl_heatmap(
            r#"{
                "lines": [
                    { "line": 3, "total": 8, "allocs": 1, "workerHits": 14 },
                    { "line": 9, "worker": 3 }
                ]
            }"#,
        );
        assert_eq!(objects.len(), 2);
        assert_eq!(
            objects[0],
            horizon_ui::LineHeat {
                line: 2,
                count: 8,
                allocations: 1,
                ..Default::default()
            }
            .with_worker_hits(14)
        );
        assert_eq!(
            objects[1],
            horizon_ui::LineHeat {
                line: 8,
                count: 0,
                allocations: 0,
                ..Default::default()
            }
            .with_worker_hits(3)
        );

        assert!(parse_hidl_heatmap("not json").is_empty());
        // Line 0 is generated code: it has no line in the editor
        assert!(parse_hidl_heatmap(r#"[[0, 4], { "line": 0, "total": 2 }]"#).is_empty());
    }
}
