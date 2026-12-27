//! Real `horizon_ui::Widget` views for Hex's Debug sidebar, Problems panel, and Output panel.
//!
//! Backed directly by [`Tools`] snapshots so the app host keeps ownership of layout, window
//! focus, and command routing while these widgets handle painting, hit-testing, scrolling,
//! expansion, filtering, source navigation, and clipboard copy via `EventCtx::copy_text`.
//!
//! None of these widgets spawn processes, launch debuggers, or touch the network.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use glam::Vec2;
use horizon::ui::controls::ListRow;
use horizon_ui::look::parts::{self, Face, Variant};
use horizon_ui::look::State;
use horizon_core::{Color, Rect};
use horizon_graphics::{Canvas, Font};
use horizon_input::{Event, InputEvent, Key, MouseButton, Phase};
use horizon_ui::{Cursor, EventCtx, Paint, Theme, Widget};

use crate::bridge::{AppAction, DiagnosticItem, Severity};
use crate::engine::publish::dialog::wrap;
use horizon_ui::look::parts::fit;
use crate::tools::Tools;
use crate::tools::debug::{
    BreakpointSpec, DapFrame, DapScope, DapState, DapThread, DapVariable, WatchEntry, is_unset, shown_value,
    value_offset,
};
use crate::tools::debug_console::InputLine;
use crate::tools::explain::Explanation;
use crate::tools::output::{
    OutputChannelId, OutputLine, OutputStream, count_diagnostics, extract_problems,
};

const ROW_H: f32 = ListRow::HEIGHT;
/// What stands beside a thread that is a worker.
const WORKER: &str = "WRK";
const HEADER_H: f32 = 28.0;
const FONT_PX: f32 = 12.5;
const SMALL_PX: f32 = 11.0;
const PAD_X: f32 = 8.0;
const EDIT_BAR_H: f32 = 30.0;
const INDENT_W: f32 = 14.0;
const WARN_COLOR: Color = Color {
    r: 0.95,
    g: 0.72,
    b: 0.25,
    a: 1.0,
};
const INFO_COLOR: Color = Color {
    r: 90.0 / 255.0,
    g: 170.0 / 255.0,
    b: 1.0,
    a: 1.0,
};

/// `n` buttons side by side inside `row`.
fn segments(row: Rect, n: usize) -> Vec<Rect> {
    let gap = 4.0;
    let count = n.max(1) as f32;
    let width = ((row.width - 2.0 * PAD_X - gap * (count - 1.0)) / count).max(8.0);
    (0..n)
        .map(|i| {
            Rect::new(
                row.x + PAD_X + i as f32 * (width + gap),
                row.y + 2.0,
                width,
                row.height - 4.0,
            )
        })
        .collect()
}

/// A small text button, as the debug widgets draw them.
fn paint_button(
    canvas: &mut Canvas,
    font: &Font,
    theme: &Theme,
    rect: Rect,
    label: &str,
    enabled: bool,
    hovered: bool,
) {
    let state = State::over(hovered).unless_off(!enabled);
    parts::button(canvas, font, theme, rect, Face::text(label).at(SMALL_PX), Variant::Ghost, state);
}

// ===========================================================================
// Debug Sidebar Widget (mirrors HexDebugging.Side.cs + DawnScene.DebugBar.cs)
// ===========================================================================

/// Strongly typed actions emitted by [`DebugPanel`] for the app host to route to [`Tools`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DebugViewAction {
    ContinueOrPause,
    StepOver,
    StepIn,
    StepOut,
    Restart,
    Stop,
    ToggleHexLocals,
    SelectThread(i32),
    SelectFrame(usize),
    ToggleValue(i32),
    ToggleBreakpointEnabled {
        path: PathBuf,
        line: u32,
    },
    RemoveBreakpoint {
        path: PathBuf,
        line: u32,
    },
    /// Stop where this value changes.
    StopAtChanges {
        reference: i32,
        name: String,
    },
    IgnoreChanges(String),
    /// Stop at such exceptions or let them pass.
    SetExceptionFilter {
        id: String,
        on: bool,
    },
    RemoveWatch(usize),
    OpenLocation {
        path: PathBuf,
        line: usize,
        column: usize,
    },
    CopyCallStack,
    /// Back to the previous line (a HIDL session records its history).
    StepBack,
    /// Back to the previous breakpoint, or the start of the entry.
    ReverseContinue,
    /// Stop at the entry of a tick (`hidl/jumpToTick`).
    JumpToTick(u64),
    /// Ask the adapter again where the session is in time (`hidl/timeline`).
    RefreshTimeline,
    /// Swap the active editor's text into the session stopped on a fault (`hidl/fixAndResume`).
    FixAndResume,
    /// Answer the trapped call with a value and go on (`hidl/patch`).
    PatchFault(String),
    /// End the entry that trapped (`hidl/abandon`).
    AbandonEntry,
    AddWatch(String),
    EditWatch {
        index: usize,
        expression: String,
    },
    ClearWatches,
    /// An empty text removes the condition.
    SetCondition {
        path: PathBuf,
        line: u32,
        text: String,
    },
    /// `5`, `>=5`, `%5`; empty removes the count.
    SetHitCondition {
        path: PathBuf,
        line: u32,
        text: String,
    },
    /// An empty text removes the log message (and the breakpoint stops again).
    SetLogMessage {
        path: PathBuf,
        line: u32,
        text: String,
    },
    EnableAllBreakpoints,
    DisableAllBreakpoints,
    RemoveAllBreakpoints,
    SetVariable {
        reference: i32,
        name: String,
        value: String,
    },
    /// A line typed into the debug console.
    SubmitConsole(String),
    ClearConsole,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum DebugSection {
    Threads,
    CallStack,
    Variables,
    Watch,
    Breakpoints,
    FunctionBreakpoints,
}

#[derive(Debug, Clone)]
enum DebugRow {
    Note(String),
    SectionHeader {
        section: DebugSection,
        title: String,
        badge: String,
        expanded: bool,
    },
    Thread {
        id: i32,
        name: String,
        active: bool,
        /// What a thread of a game does. The threads of other programs have only their names.
        badge: Option<&'static str>,
    },
    Frame {
        index: usize,
        name: String,
        location_label: String,
        active: bool,
        external: bool,
        nav: Option<(PathBuf, usize, usize)>,
    },
    ExternalGroup {
        key: usize,
        count: usize,
        expanded: bool,
    },
    Scope {
        reference: i32,
        name: String,
        expanded: bool,
    },
    Variable {
        parent: i32,
        depth: usize,
        name: String,
        value: String,
        type_name: Option<String>,
        reference: i32,
        expanded: bool,
        /// It was another one at the stop before.
        changed: bool,
    },
    Watch {
        index: usize,
        expression: String,
        value: String,
        is_error: bool,
    },
    Breakpoint {
        path: PathBuf,
        line: u32,
        label: String,
        detail: String,
        enabled: bool,
        verified: bool,
    },
    FunctionBreakpoint {
        name: String,
    },
    /// A value that the debugger stops for when it changes.
    Change {
        id: String,
        name: String,
        on: bool,
    },
    /// Something besides breakpoints that the debugger can stop at.
    ExceptionFilter {
        id: String,
        label: String,
        on: bool,
    },
    /// One line of the fault the session is stopped on.
    Trap {
        text: String,
    },
    /// Fix and resume / patch / abandon, for a session stopped on a fault.
    TrapActions,
    /// Where the session is in time, with the buttons to go back.
    /// Enable all / disable all / remove all.
    BreakpointTools,
    /// Condition / hit count / log message of the selected breakpoint.
    BreakpointEdit {
        path: PathBuf,
        line: u32,
    },
}

/// What the inline input of the panel is editing.
#[derive(Debug, Clone, PartialEq, Eq)]
enum EditTarget {
    NewWatch,
    Watch(usize),
    Condition { path: PathBuf, line: u32 },
    HitCount { path: PathBuf, line: u32 },
    LogMessage { path: PathBuf, line: u32 },
    Variable { parent: i32, name: String },
    Patch,
}

impl EditTarget {
    fn label(&self) -> &'static str {
        match self {
            EditTarget::NewWatch => "Watch",
            EditTarget::Watch(_) => "Watch",
            EditTarget::Condition { .. } => "Condition",
            EditTarget::HitCount { .. } => "Hit count (5, >=5, %5)",
            EditTarget::LogMessage { .. } => "Log message",
            EditTarget::Variable { .. } => "Set value",
            EditTarget::Patch => "Patch with",
        }
    }
}

const FIX: &str = "Fix & resume";
const PATCH: &str = "Patch";
const ABANDON: &str = "Abandon";

/// What can be done about a mistake. A running game takes a script when it is saved, so there is no
/// fixing it from here.
fn trap_buttons(in_game: bool) -> &'static [&'static str] {
    if in_game { &[PATCH, ABANDON] } else { &[FIX, PATCH, ABANDON] }
}

/// What stands at the end of a variable's row while the pointer is on it.
const STOP_AT_CHANGES: &str = "stop at changes";

/// Where in a row, or below one another in all of them.
fn change_button(rows: Rect) -> Rect {
    let wide = 92.0_f32.min(rows.width * 0.4);
    Rect::new(rows.x + rows.width - wide, rows.y, wide, ROW_H)
}

/// Makes `mine` the same as `theirs`, without copying what it already holds.
pub(super) fn copy_if_changed<T: Clone + PartialEq>(mine: &mut Vec<T>, theirs: &[T]) {
    if mine.as_slice() != theirs {
        *mine = theirs.to_vec();
    }
}

/// Where the words of a fault start, and how many lines of them the panel shows. The tooltip has all of it.
const TRAP_X: f32 = 10.0;
const TRAP_LINES: usize = 8;

/// The message of a fault as it was last broken into lines.
#[derive(Default)]
struct TrapLines {
    text: String,
    width: f32,
    lines: Vec<String>,
}

/// Interactive snapshot + widget state for Hex's Debug sidebar (`SidebarView::Tools`).
pub struct DebugPanel {
    icon_font: Font,
    // Synced state from Tools::debug
    state: Option<DapState>,
    threads: Vec<DapThread>,
    active_thread_id: i32,
    frames: Vec<DapFrame>,
    active_frame_index: usize,
    scopes: Vec<DapScope>,
    variables: BTreeMap<i32, Vec<DapVariable>>,
    watches: Vec<WatchEntry>,
    breakpoints: Vec<BreakpointSpec>,
    function_breakpoints: Vec<String>,
    /// Id, name and whether it is on.
    exception_filters: Vec<(String, String, bool)>,
    /// The entity of a game whose script stands still.
    stopped_in: Option<String>,
    /// Number, name and whether it is still watched.
    changes: Vec<(String, String, bool)>,
    workspace_roots: Vec<PathBuf>,
    is_hidl: bool,
    is_game: bool,
    trap: Option<String>,
    trap_lines: RefCell<TrapLines>,

    // Local UI state
    selected_breakpoint: Option<(PathBuf, u32)>,
    editing: Option<(EditTarget, InputLine)>,
    collapsed_sections: HashSet<DebugSection>,
    expanded_external: HashSet<usize>,
    expanded_refs: HashSet<i32>,
    changed_values: HashSet<(i32, usize)>,
    scroll_y: f32,
    hover_row: Option<usize>,
    hover_pos: Vec2,

    // Queued host actions
    view_actions: Vec<DebugViewAction>,
    app_actions: Vec<AppAction>,
}

impl Default for DebugPanel {
    fn default() -> Self {
        Self::new()
    }
}

impl DebugPanel {
    pub fn new() -> Self {
        Self {
            icon_font: crate::theme::Theme::default().icon_font(),
            state: None,
            threads: Vec::new(),
            active_thread_id: 0,
            frames: Vec::new(),
            active_frame_index: 0,
            scopes: Vec::new(),
            variables: BTreeMap::new(),
            watches: Vec::new(),
            breakpoints: Vec::new(),
            function_breakpoints: Vec::new(),
            exception_filters: Vec::new(),
            stopped_in: None,
            changes: Vec::new(),
            workspace_roots: Vec::new(),
            is_hidl: false,
            is_game: false,
            trap: None,
            trap_lines: RefCell::default(),
            selected_breakpoint: None,
            editing: None,
            collapsed_sections: HashSet::new(),
            expanded_external: HashSet::new(),
            expanded_refs: HashSet::new(),
            changed_values: HashSet::new(),
            scroll_y: 0.0,
            hover_row: None,
            hover_pos: Vec2::ZERO,
            view_actions: Vec::new(),
            app_actions: Vec::new(),
        }
    }

    /// Refreshes this widget's snapshot from [`Tools`] without touching any running session.
    pub fn sync_from_tools(&mut self, tools: &Tools) {
        let debug = &tools.debug;
        self.state = debug.state();
        copy_if_changed(&mut self.threads, debug.threads());
        self.active_thread_id = debug.active_thread_id();
        copy_if_changed(&mut self.frames, debug.frames());
        self.active_frame_index = debug.active_frame_index();
        copy_if_changed(&mut self.scopes, debug.scopes());
        copy_if_changed(&mut self.watches, debug.watches());
        let breakpoints = debug.all_breakpoints();
        if !self.breakpoints.iter().eq(breakpoints.iter().copied()) {
            self.breakpoints = breakpoints.into_iter().cloned().collect();
        }
        copy_if_changed(&mut self.function_breakpoints, debug.function_breakpoints());
        let filters = debug.exception_filters();
        self.exception_filters =
            filters.map(|(filter, on)| (filter.id.clone(), filter.label.clone(), on)).collect();
        self.stopped_in = debug.stopped_in().map(|entity| entity.name.clone());
        self.changes = debug.watched_changes();
        copy_if_changed(&mut self.workspace_roots, tools.workspace_roots());
        self.is_hidl = debug.is_hidl();
        self.is_game = debug.is_game();
        self.trap = debug.trap_text();
        if let Some((path, line)) = &self.selected_breakpoint
            && debug.breakpoint_at(path, *line).is_none()
        {
            self.selected_breakpoint = None;
        }

        if self.expanded_refs != *debug.open_values() {
            self.expanded_refs.clone_from(debug.open_values());
        }
        if self.changed_values != *debug.changed_values() {
            self.changed_values.clone_from(debug.changed_values());
        }

        // Sync cached variables for scopes and any expanded variable nodes.
        let mut wanted: Vec<i32> = self
            .scopes
            .iter()
            .map(|scope| scope.reference)
            .chain(self.expanded_refs.iter().copied())
            .filter(|r| *r > 0 && !debug.cached_variables(*r).is_empty())
            .collect();
        wanted.sort_unstable();
        wanted.dedup();
        self.variables
            .retain(|r, _| wanted.binary_search(r).is_ok());
        for r in wanted {
            copy_if_changed(
                self.variables.entry(r).or_default(),
                debug.cached_variables(r),
            );
        }
    }

    pub fn drain_actions(&mut self) -> Vec<DebugViewAction> {
        std::mem::take(&mut self.view_actions)
    }

    pub fn drain_app_actions(&mut self) -> Vec<AppAction> {
        std::mem::take(&mut self.app_actions)
    }

    /// Applies queued UI actions directly against `tools`, returning any `AppAction`s for `HexApp`.
    pub fn apply_to_tools(&mut self, tools: &mut Tools) -> Vec<AppAction> {
        let mut app_out = self.drain_app_actions();
        let actions = self.drain_actions();
        apply_debug_actions(tools, actions, &mut app_out);
        self.sync_from_tools(tools);
        app_out
    }

    pub fn is_debugging(&self) -> bool {
        matches!(
            self.state,
            Some(DapState::Starting | DapState::Running | DapState::Stopped)
        )
    }

    pub fn is_stopped(&self) -> bool {
        self.state == Some(DapState::Stopped)
    }

    fn is_own_code(&self, frame: &DapFrame) -> bool {
        let Some(file) = frame.file.as_deref() else {
            return false;
        };
        if self.workspace_roots.is_empty() {
            return true;
        }
        let lower = file.replace('\\', "/").to_ascii_lowercase();
        self.workspace_roots.iter().any(|root| {
            let r = root
                .to_string_lossy()
                .replace('\\', "/")
                .to_ascii_lowercase();
            let prefix = if r.ends_with('/') { r } else { format!("{r}/") };
            lower.starts_with(&prefix)
        })
    }

    fn draw_chevron(&self, canvas: &mut Canvas, x: f32, y: f32, expanded: bool, ink: Color) {
        let name = if expanded {
            "chevron-down"
        } else {
            "chevron-right"
        };
        if let Some(glyph) = crate::theme::Theme::codicon(name) {
            let mut bytes = [0; 4];
            canvas.text(
                &self.icon_font,
                glyph.encode_utf8(&mut bytes),
                Vec2::new(x, y + (ROW_H - self.icon_font.line_height(SMALL_PX)) * 0.5),
                SMALL_PX,
                ink,
            );
        }
    }

    /// Breaks the message of a fault into lines for a list of `width`. The paint calls it, so a click meets the rows
    /// that were painted.
    fn wrap_trap(&self, font: &Font, width: f32) {
        let mut kept = self.trap_lines.borrow_mut();
        let text = self.trap.as_deref().unwrap_or_default();
        if kept.text == text && kept.width == width {
            return;
        }
        let room = width - TRAP_X - PAD_X;
        let mut lines = wrap(font, text, FONT_PX, room);
        if lines.len() > TRAP_LINES {
            let rest = lines.split_off(TRAP_LINES - 1).join(" ");
            lines.push(rest);
        }
        for line in &mut lines {
            *line = fit(font, line, FONT_PX, room);
        }
        *kept = TrapLines { text: text.to_owned(), width, lines };
    }

    fn build_rows(&self) -> Vec<DebugRow> {
        let mut rows = Vec::new();
        match self.state {
            None | Some(DapState::Ended) => rows.push(DebugRow::Note("Nothing running".into())),
            Some(DapState::Starting) => rows.push(DebugRow::Note("Starting debugger...".into())),
            Some(DapState::Running) => rows.push(DebugRow::Note("Running".into())),
            Some(DapState::Stopped) => {}
        }

        if self.is_stopped() {
            if let Some(trap) = &self.trap {
                let kept = self.trap_lines.borrow();
                if kept.text == *trap {
                    rows.extend(kept.lines.iter().map(|text| DebugRow::Trap { text: text.clone() }));
                } else {
                    rows.push(DebugRow::Trap { text: trap.clone() });
                }
                if self.is_hidl {
                    rows.push(DebugRow::TrapActions);
                }
            }
        }

        // Threads section (only when stopped with threads)
        if self.is_stopped() && !self.threads.is_empty() {
            let expanded = !self.collapsed_sections.contains(&DebugSection::Threads);
            rows.push(DebugRow::SectionHeader {
                section: DebugSection::Threads,
                title: "THREADS".into(),
                badge: self.threads.len().to_string(),
                expanded,
            });
            if expanded {
                for t in &self.threads {
                    rows.push(DebugRow::Thread {
                        id: t.id,
                        name: t.name.clone(),
                        active: t.id == self.active_thread_id,
                        badge: match t.name.as_str() {
                            "Simulation" => Some("SIM"),
                            name if crate::tools::debug::is_worker_thread_name(name) => Some(WORKER),
                            _ => None,
                        },
                    });
                }
            }
        }

        // Call Stack section with external frame collapsing (matching HexDebugging.Side.cs:84-103)
        if self.is_stopped() && !self.frames.is_empty() {
            let expanded = !self.collapsed_sections.contains(&DebugSection::CallStack);
            let badge = if let Some(entity) = &self.stopped_in {
                format!("{} · in {entity}", self.frames.len())
            } else if self.threads.len() > 1 {
                self.threads
                    .iter()
                    .find(|t| t.id == self.active_thread_id)
                    .map_or_else(
                        || self.frames.len().to_string(),
                        |t| format!("{} · {}", self.frames.len(), t.name),
                    )
            } else {
                self.frames.len().to_string()
            };
            rows.push(DebugRow::SectionHeader {
                section: DebugSection::CallStack,
                title: "CALL STACK".into(),
                badge,
                expanded,
            });
            if expanded {
                let mut i = 0;
                while i < self.frames.len() {
                    let mut run = i;
                    while run < self.frames.len() && !self.is_own_code(&self.frames[run]) {
                        run += 1;
                    }
                    if run - i >= 2 {
                        let ext_expanded = self.expanded_external.contains(&i);
                        rows.push(DebugRow::ExternalGroup {
                            key: i,
                            count: run - i,
                            expanded: ext_expanded,
                        });
                        if ext_expanded {
                            for j in i..run {
                                rows.push(self.frame_row(j, true));
                            }
                        }
                        i = run;
                        continue;
                    }
                    rows.push(self.frame_row(i, !self.is_own_code(&self.frames[i])));
                    i += 1;
                }
            }

            // Variables section
            let vars_expanded = !self.collapsed_sections.contains(&DebugSection::Variables);
            rows.push(DebugRow::SectionHeader {
                section: DebugSection::Variables,
                title: "VARIABLES".into(),
                badge: self.scopes.len().to_string(),
                expanded: vars_expanded,
            });
            if vars_expanded {
                for scope in &self.scopes {
                    let s_expanded = self.expanded_refs.contains(&scope.reference);
                    rows.push(DebugRow::Scope {
                        reference: scope.reference,
                        name: scope.name.clone(),
                        expanded: s_expanded,
                    });
                    if s_expanded {
                        self.push_variables(scope.reference, 1, &mut rows);
                    }
                }
            }
        }

        // Watch section
        if !self.watches.is_empty() || self.is_stopped() {
            let expanded = !self.collapsed_sections.contains(&DebugSection::Watch);
            rows.push(DebugRow::SectionHeader {
                section: DebugSection::Watch,
                title: "WATCH".into(),
                badge: self.watches.len().to_string(),
                expanded,
            });
            if expanded {
                if self.watches.is_empty() {
                    rows.push(DebugRow::Note("No watch expressions".into()));
                } else {
                    for (idx, w) in self.watches.iter().enumerate() {
                        let (val, is_err) = if let Some(ref e) = w.error {
                            (e.clone(), true)
                        } else if let Some(ref v) = w.value {
                            (v.clone(), false)
                        } else {
                            ("(not evaluated)".into(), false)
                        };
                        rows.push(DebugRow::Watch {
                            index: idx,
                            expression: w.expression.clone(),
                            value: val,
                            is_error: is_err,
                        });
                    }
                }
            }
        }

        // Breakpoints section
        let bp_expanded = !self.collapsed_sections.contains(&DebugSection::Breakpoints);
        rows.push(DebugRow::SectionHeader {
            section: DebugSection::Breakpoints,
            title: "BREAKPOINTS".into(),
            badge: self.breakpoints.len().to_string(),
            expanded: bp_expanded,
        });
        if bp_expanded {
            if self.breakpoints.is_empty() {
                rows.push(DebugRow::Note("No breakpoints".into()));
            } else {
                rows.push(DebugRow::BreakpointTools);
                for bp in &self.breakpoints {
                    let file_name = bp
                        .path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("file");
                    let label = format!("{file_name}:{}", bp.shown_line().saturating_add(1));
                    let mut tags = Vec::new();
                    if let Some(ref cond) = bp.condition {
                        tags.push(format!("if {cond}"));
                    }
                    if bp.log_message.is_some() {
                        tags.push("log".into());
                    }
                    if bp.hit_condition.is_some() {
                        tags.push("hit".into());
                    }
                    if bp.hits > 0 {
                        tags.push(format!("{}x", bp.hits));
                    }
                    if let Some(ref msg) = bp.message
                        && !bp.verified
                    {
                        tags.push(msg.clone());
                    }
                    rows.push(DebugRow::Breakpoint {
                        path: bp.path.clone(),
                        line: bp.line,
                        label,
                        detail: tags.join(" · "),
                        enabled: bp.enabled,
                        // Until the debugger has answered there is nothing wrong with it, like in the gutter.
                        verified: bp.verified || bp.adapter_id.is_none(),
                    });
                    if self.selected_breakpoint.as_ref() == Some(&(bp.path.clone(), bp.line)) {
                        rows.push(DebugRow::BreakpointEdit {
                            path: bp.path.clone(),
                            line: bp.line,
                        });
                    }
                }
            }
        }

        if bp_expanded {
            for (id, name, on) in &self.changes {
                rows.push(DebugRow::Change { id: id.clone(), name: name.clone(), on: *on });
            }
            for (id, label, on) in &self.exception_filters {
                rows.push(DebugRow::ExceptionFilter { id: id.clone(), label: label.clone(), on: *on });
            }
        }

        // Function breakpoints
        if !self.function_breakpoints.is_empty() {
            let expanded = !self
                .collapsed_sections
                .contains(&DebugSection::FunctionBreakpoints);
            rows.push(DebugRow::SectionHeader {
                section: DebugSection::FunctionBreakpoints,
                title: "FUNCTION BREAKPOINTS".into(),
                badge: self.function_breakpoints.len().to_string(),
                expanded,
            });
            if expanded {
                for name in &self.function_breakpoints {
                    rows.push(DebugRow::FunctionBreakpoint { name: name.clone() });
                }
            }
        }

        rows
    }

    fn frame_row(&self, index: usize, external: bool) -> DebugRow {
        let f = &self.frames[index];
        let location_label = match f.file.as_deref() {
            Some(file) => {
                let name = PathBuf::from(file)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(file)
                    .to_owned();
                format!("{name}:{}", f.line.saturating_add(1))
            }
            None => String::new(),
        };
        let nav = f
            .file
            .as_ref()
            .map(|p| (PathBuf::from(p), f.line as usize, f.column as usize));
        DebugRow::Frame {
            index,
            name: f.name.clone(),
            location_label,
            active: index == self.active_frame_index,
            external,
            nav,
        }
    }

    fn push_variables(&self, reference: i32, depth: usize, out: &mut Vec<DebugRow>) {
        if depth > 6 {
            return;
        }
        let Some(vars) = self.variables.get(&reference) else {
            return;
        };
        for (index, v) in vars.iter().enumerate() {
            let expanded = v.reference > 0 && self.expanded_refs.contains(&v.reference);
            out.push(DebugRow::Variable {
                parent: reference,
                depth,
                name: v.name.clone(),
                value: v.value.clone(),
                type_name: v.type_name.clone(),
                reference: v.reference,
                expanded,
                changed: self.changed_values.contains(&(reference, index)),
            });
            if expanded {
                self.push_variables(v.reference, depth + 1, out);
            }
        }
    }

    fn tree_rect(&self, bounds: Rect) -> Rect {
        let bar = if self.editing.is_some() {
            EDIT_BAR_H
        } else {
            0.0
        };
        Rect::new(
            bounds.x,
            bounds.y,
            bounds.width,
            (bounds.height - bar).max(0.0),
        )
    }

    /// Where the inline input sits, at the bottom of the panel.
    fn edit_rect(bounds: Rect) -> Rect {
        Rect::new(
            bounds.x,
            bounds.y + bounds.height - EDIT_BAR_H,
            bounds.width,
            EDIT_BAR_H,
        )
    }

    fn start_edit(&mut self, target: EditTarget, text: impl Into<String>) {
        self.editing = Some((target, InputLine::with_text(text)));
    }

    /// What a breakpoint says in the field a button edits.
    fn breakpoint_field(&self, path: &PathBuf, line: u32, which: usize) -> String {
        let Some(bp) = self
            .breakpoints
            .iter()
            .find(|b| &b.path == path && b.line == line)
        else {
            return String::new();
        };
        match which {
            0 => bp.condition.clone().unwrap_or_default(),
            1 => bp.hit_condition.map(|count| count.to_string()).unwrap_or_default(),
            2 => bp.log_message.clone().unwrap_or_default(),
            _ => String::new(),
        }
    }

    /// Finishes the inline edit, queueing what it asked for.
    fn commit_edit(&mut self) {
        let Some((target, input)) = self.editing.take() else {
            return;
        };
        let text = input.text;
        let action = match target {
            EditTarget::NewWatch => DebugViewAction::AddWatch(text),
            EditTarget::Watch(index) => DebugViewAction::EditWatch {
                index,
                expression: text,
            },
            EditTarget::Condition { path, line } => {
                DebugViewAction::SetCondition { path, line, text }
            }
            EditTarget::HitCount { path, line } => {
                DebugViewAction::SetHitCondition { path, line, text }
            }
            EditTarget::LogMessage { path, line } => {
                DebugViewAction::SetLogMessage { path, line, text }
            }
            EditTarget::Variable { parent, name } => DebugViewAction::SetVariable {
                reference: parent,
                name,
                value: text,
            },
            EditTarget::Patch => DebugViewAction::PatchFault(text),
        };
        self.view_actions.push(action);
    }

    /// Keys and text while the inline input is open. True when the event was taken.
    fn edit_event(&mut self, ctx: &mut EventCtx, event: &Event) -> bool {
        if self.editing.is_none() {
            return false;
        }
        match &event.event {
            InputEvent::Key {
                key, down: true, ..
            } => {
                match *key {
                    Key::Escape => self.editing = None,
                    Key::Enter | Key::KeypadEnter => self.commit_edit(),
                    other => {
                        if let Some((_, input)) = self.editing.as_mut() {
                            match other {
                                Key::Backspace => input.backspace(),
                                Key::Delete => input.delete(),
                                Key::Left => input.left(),
                                Key::Right => input.right(),
                                Key::Home => input.home(),
                                Key::End => input.end(),
                                _ => {}
                            }
                        }
                    }
                }
                ctx.consume();
                ctx.redraw();
                true
            }
            InputEvent::Text(text) | InputEvent::Paste(text) => {
                if let Some((_, input)) = self.editing.as_mut() {
                    input.insert(text.lines().next().unwrap_or(""));
                }
                ctx.consume();
                ctx.redraw();
                true
            }
            _ => false,
        }
    }
}

impl Widget for DebugPanel {
    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        Vec2::new(available.x.max(220.0), available.y.max(160.0))
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let bounds = ctx.bounds;
        ctx.canvas.fill_rect(bounds, ctx.theme.background);

        let tree = self.tree_rect(bounds);
        self.wrap_trap(ctx.font, tree.width);
        let rows = self.build_rows();
        ctx.canvas.clipped(tree, |c| {
            let mut y = tree.y - self.scroll_y;
            for (idx, row) in rows.iter().enumerate() {
                let row_rect = Rect::new(tree.x, y, tree.width, ROW_H);
                y += ROW_H;
                if row_rect.y + row_rect.height < tree.y || row_rect.y > tree.y + tree.height {
                    continue;
                }
                let is_hovered = self.hover_row == Some(idx);
                let hovered = is_hovered && !matches!(row, DebugRow::Note(_));
                ListRow::paint_state(c, ctx.theme, row_rect, false, hovered);

                match row {
                    DebugRow::Note(text) => {
                        c.text(
                            ctx.font,
                            text,
                            Vec2::new(row_rect.x + PAD_X, row_rect.y + 4.0),
                            SMALL_PX,
                            ctx.theme.muted,
                        );
                    }
                    DebugRow::SectionHeader {
                        title,
                        badge,
                        expanded,
                        ..
                    } => {
                        c.fill_rect(row_rect, ctx.theme.surface.with_alpha(0.65));
                        self.draw_chevron(
                            c,
                            row_rect.x + 5.0,
                            row_rect.y,
                            *expanded,
                            ctx.theme.text,
                        );
                        c.text(
                            ctx.font,
                            title,
                            Vec2::new(row_rect.x + 18.0, row_rect.y + 4.0),
                            SMALL_PX,
                            ctx.theme.text,
                        );
                        let bsz = ctx.font.measure(badge, SMALL_PX);
                        let adds = matches!(
                            row,
                            DebugRow::SectionHeader {
                                section: DebugSection::Watch,
                                ..
                            }
                        );
                        let badge_x = row_rect.x + row_rect.width
                            - bsz.x
                            - PAD_X
                            - if adds { 18.0 } else { 0.0 };
                        c.text(
                            ctx.font,
                            badge,
                            Vec2::new(badge_x, row_rect.y + 4.0),
                            SMALL_PX,
                            ctx.theme.muted,
                        );
                        if adds {
                            c.text(
                                ctx.font,
                                "+",
                                Vec2::new(row_rect.x + row_rect.width - 16.0, row_rect.y + 3.0),
                                FONT_PX,
                                ctx.theme.accent,
                            );
                        }
                    }
                    DebugRow::Thread {
                        name,
                        active,
                        badge,
                        ..
                    } => {
                        let tone = if *badge == Some(WORKER) {
                            ctx.theme.info()
                        } else {
                            ctx.theme.accent
                        };
                        if *active {
                            c.rounded_rect(row_rect, 4.0, tone.with_alpha(0.22));
                            c.fill_rect(
                                Rect::new(row_rect.x, row_rect.y + 2.0, 2.5, ROW_H - 4.0),
                                tone,
                            );
                        }
                        let mut name_x = row_rect.x + 18.0;
                        if let Some(badge_label) = badge {
                            let badge_w = (ctx.font.measure(badge_label, 9.5).x + 10.0).max(28.0);
                            let badge_r = Rect::new(
                                row_rect.x + 8.0,
                                row_rect.y + (ROW_H - 15.0) * 0.5,
                                badge_w,
                                15.0,
                            );
                            c.rounded_rect(
                                badge_r,
                                3.5,
                                tone.with_alpha(if *active { 0.28 } else { 0.16 }),
                            );
                            c.stroke_rect(badge_r, 3.5, 1.0, tone.with_alpha(0.55));
                            let bw = ctx.font.measure(badge_label, 9.5).x;
                            c.text(
                                ctx.font,
                                badge_label,
                                Vec2::new(
                                    badge_r.x + (badge_r.width - bw) * 0.5,
                                    badge_r.y + (badge_r.height - ctx.font.line_height(9.5)) * 0.5,
                                ),
                                9.5,
                                if *active { ctx.theme.text } else { tone },
                            );
                            name_x = badge_r.right() + 7.0;
                        }
                        c.text(
                            ctx.font,
                            name,
                            Vec2::new(name_x, row_rect.y + 3.0),
                            FONT_PX,
                            if *active {
                                ctx.theme.text
                            } else {
                                ctx.theme.muted
                            },
                        );
                        if *active {
                            let tag = "Active";
                            let tsz = ctx.font.measure(tag, SMALL_PX);
                            c.text(
                                ctx.font,
                                tag,
                                Vec2::new(
                                    row_rect.x + row_rect.width - tsz.x - PAD_X,
                                    row_rect.y + 4.0,
                                ),
                                SMALL_PX,
                                tone,
                            );
                        }
                    }
                    DebugRow::ExternalGroup {
                        count, expanded, ..
                    } => {
                        self.draw_chevron(
                            c,
                            row_rect.x + 16.0,
                            row_rect.y,
                            *expanded,
                            ctx.theme.text,
                        );
                        let label = format!("External Code ({count} frames)");
                        c.text(
                            ctx.font,
                            &label,
                            Vec2::new(row_rect.x + 30.0, row_rect.y + 3.0),
                            SMALL_PX,
                            ctx.theme.muted,
                        );
                    }
                    DebugRow::Frame {
                        name,
                        location_label,
                        active,
                        external,
                        ..
                    } => {
                        if *active {
                            c.rounded_rect(row_rect, 4.0, ctx.theme.accent.with_alpha(0.22));
                            c.fill_rect(
                                Rect::new(row_rect.x, row_rect.y + 2.0, 2.5, ROW_H - 4.0),
                                ctx.theme.accent,
                            );
                        }
                        let fg = if *external && !active {
                            ctx.theme.muted
                        } else {
                            ctx.theme.text
                        };
                        c.text(
                            ctx.font,
                            name,
                            Vec2::new(row_rect.x + 18.0, row_rect.y + 3.0),
                            FONT_PX,
                            fg,
                        );
                        if !location_label.is_empty() {
                            let lsz = ctx.font.measure(location_label, SMALL_PX);
                            c.text(
                                ctx.font,
                                location_label,
                                Vec2::new(
                                    row_rect.x + row_rect.width - lsz.x - PAD_X,
                                    row_rect.y + 4.0,
                                ),
                                SMALL_PX,
                                if *active {
                                    ctx.theme.text
                                } else {
                                    ctx.theme.muted
                                },
                            );
                        }
                    }
                    DebugRow::Scope { name, expanded, .. } => {
                        self.draw_chevron(
                            c,
                            row_rect.x + 12.0,
                            row_rect.y,
                            *expanded,
                            ctx.theme.text,
                        );
                        c.text(
                            ctx.font,
                            name,
                            Vec2::new(row_rect.x + 25.0, row_rect.y + 3.0),
                            FONT_PX,
                            ctx.theme.text,
                        );
                    }

                    DebugRow::Variable {
                        depth,
                        name,
                        value,
                        type_name,
                        reference,
                        expanded,
                        changed,
                        ..
                    } => {
                        let x = row_rect.x + 12.0 + (*depth as f32) * INDENT_W;
                        if *reference > 0 {
                            self.draw_chevron(c, x - 11.0, row_rect.y, *expanded, ctx.theme.text);
                        }
                        let name = format!("{name} =");
                        let value_x = x + value_offset(ctx.font, FONT_PX, &name);
                        let (at, plain) = (row_rect.y + 3.0, ctx.theme.text);
                        let unset = is_unset(value, type_name.as_deref());
                        let value = shown_value(value, type_name.as_deref());
                        let muted = ctx.theme.muted;
                        c.text(ctx.font, &name, Vec2::new(x, at), FONT_PX, if unset { muted } else { plain });
                        let color = match (*changed, unset) {
                            (true, _) => ctx.theme.accent,
                            (false, true) => muted,
                            (false, false) => plain,
                        };
                        c.text(ctx.font, value, Vec2::new(value_x, at), FONT_PX, color);
                        if let Some(ty) = type_name.as_deref().filter(|t| !t.is_empty()) {
                            let tw = value_x - x + ctx.font.measure(value, FONT_PX).x;
                            c.text(
                                ctx.font,
                                ty,
                                Vec2::new(x + tw + 8.0, row_rect.y + 4.0),
                                SMALL_PX,
                                ctx.theme.muted,
                            );
                        }
                        if is_hovered && self.is_hidl {
                            let place = change_button(row_rect);
                            c.fill_rect(place, ctx.theme.elevated);
                            let at = Vec2::new(place.x + 6.0, place.y + 4.0);
                            c.text(ctx.font, STOP_AT_CHANGES, at, SMALL_PX, ctx.theme.accent);
                        }
                    }
                    DebugRow::Watch {
                        expression,
                        value,
                        is_error,
                        ..
                    } => {
                        let text = format!("{expression}: {}", shown_value(value, None));
                        c.text(
                            ctx.font,
                            &text,
                            Vec2::new(row_rect.x + 14.0, row_rect.y + 3.0),
                            FONT_PX,
                            if *is_error {
                                ctx.theme.danger
                            } else if is_unset(value, None) {
                                ctx.theme.muted
                            } else {
                                ctx.theme.text
                            },
                        );
                        if is_hovered {
                            c.text(
                                ctx.font,
                                "x",
                                Vec2::new(row_rect.x + row_rect.width - 14.0, row_rect.y + 3.0),
                                SMALL_PX,
                                ctx.theme.muted,
                            );
                        }
                    }
                    DebugRow::Breakpoint {
                        label,
                        detail,
                        enabled,
                        verified,
                        path,
                        line,
                    } => {
                        let selected = self
                            .selected_breakpoint
                            .as_ref()
                            .is_some_and(|(p, l)| p == path && l == line);
                        if selected {
                            c.rounded_rect(row_rect, 4.0, ctx.theme.accent.with_alpha(0.22));
                        }
                        let dot_color = if !enabled {
                            ctx.theme.muted.with_alpha(0.45)
                        } else if *verified || !self.is_debugging() {
                            ctx.theme.danger
                        } else {
                            ctx.theme.muted
                        };
                        c.rounded_rect(
                            Rect::new(row_rect.x + 8.0, row_rect.y + 6.0, 9.0, 9.0),
                            4.5,
                            dot_color,
                        );
                        let fg = if selected || *enabled {
                            ctx.theme.text
                        } else {
                            ctx.theme.muted
                        };
                        c.text(
                            ctx.font,
                            label,
                            Vec2::new(row_rect.x + 22.0, row_rect.y + 3.0),
                            FONT_PX,
                            fg,
                        );
                        if !detail.is_empty() {
                            let dsz = ctx.font.measure(detail, SMALL_PX);
                            c.text(
                                ctx.font,
                                detail,
                                Vec2::new(
                                    row_rect.x + row_rect.width - dsz.x - 22.0,
                                    row_rect.y + 4.0,
                                ),
                                SMALL_PX,
                                ctx.theme.muted,
                            );
                        }
                        if is_hovered {
                            c.text(
                                ctx.font,
                                "x",
                                Vec2::new(row_rect.x + row_rect.width - 14.0, row_rect.y + 3.0),
                                SMALL_PX,
                                ctx.theme.muted,
                            );
                        }
                    }
                    DebugRow::Trap { text } => {
                        c.fill_rect(row_rect, ctx.theme.danger.with_alpha(0.16));
                        c.fill_rect(Rect::new(row_rect.x, row_rect.y, 2.5, ROW_H), ctx.theme.danger);
                        c.text(
                            ctx.font,
                            text,
                            Vec2::new(row_rect.x + TRAP_X, row_rect.y + 3.0),
                            FONT_PX,
                            ctx.theme.danger,
                        );
                    }
                    DebugRow::TrapActions => {
                        let buttons = trap_buttons(self.is_game);
                        for (label, seg) in buttons.iter().zip(segments(row_rect, buttons.len())) {
                            paint_button(
                                c,
                                ctx.font,
                                ctx.theme,
                                seg,
                                label,
                                true,
                                seg.contains(self.hover_pos),
                            );
                        }
                    }
                    DebugRow::BreakpointTools => {
                        let labels = [
                            ("Enable all", true),
                            ("Disable all", true),
                            ("Remove all", true),
                        ];
                        for ((label, on), seg) in labels.iter().zip(segments(row_rect, 3)) {
                            paint_button(
                                c,
                                ctx.font,
                                ctx.theme,
                                seg,
                                label,
                                *on,
                                seg.contains(self.hover_pos),
                            );
                        }
                    }
                    DebugRow::BreakpointEdit { .. } => {
                        let labels = [("Condition", true), ("Hit count", true), ("Log", true)];
                        for ((label, on), seg) in labels.iter().zip(segments(row_rect, 3)) {
                            paint_button(
                                c,
                                ctx.font,
                                ctx.theme,
                                seg,
                                label,
                                *on,
                                seg.contains(self.hover_pos),
                            );
                        }
                    }
                    DebugRow::Change { name, on, .. } => {
                        let (dot, ink) = match on {
                            true => (ctx.theme.danger, ctx.theme.text),
                            false => (ctx.theme.muted.with_alpha(0.45), ctx.theme.muted),
                        };
                        let at = Rect::new(row_rect.x + 8.0, row_rect.y + 6.0, 9.0, 9.0);
                        c.rounded_rect(at, 2.0, dot);
                        let text = match on {
                            true => format!("{name} changes"),
                            false => format!("{name} is gone"),
                        };
                        let place = Vec2::new(row_rect.x + 22.0, row_rect.y + 3.0);
                        c.text(ctx.font, &text, place, FONT_PX, ink);
                        if is_hovered {
                            let at = Vec2::new(row_rect.x + row_rect.width - 14.0, row_rect.y + 3.0);
                            c.text(ctx.font, "x", at, SMALL_PX, ctx.theme.muted);
                        }
                    }
                    DebugRow::ExceptionFilter { label, on, .. } => {
                        let (dot, ink) = match on {
                            true => (ctx.theme.danger, ctx.theme.text),
                            false => (ctx.theme.muted.with_alpha(0.45), ctx.theme.muted),
                        };
                        let at = Rect::new(row_rect.x + 8.0, row_rect.y + 6.0, 9.0, 9.0);
                        c.rounded_rect(at, 2.0, dot);
                        let text = crate::tools::debug::exception_filter_text(label);
                        let place = Vec2::new(row_rect.x + 22.0, row_rect.y + 3.0);
                        c.text(ctx.font, &text, place, FONT_PX, ink);
                    }
                    DebugRow::FunctionBreakpoint { name } => {
                        c.text(
                            ctx.font,
                            &format!("fn {name}"),
                            Vec2::new(row_rect.x + 18.0, row_rect.y + 3.0),
                            FONT_PX,
                            ctx.theme.text,
                        );
                    }
                }
            }
        });

        if let Some((target, input)) = &self.editing {
            let bar = Self::edit_rect(bounds);
            ctx.canvas.fill_rect(bar, ctx.theme.elevated);
            ctx.canvas
                .fill_rect(Rect::new(bar.x, bar.y, bar.width, 1.0), ctx.theme.border);
            let label = format!("{}:", target.label());
            let lsz = ctx.font.measure(&label, SMALL_PX);
            ctx.canvas.text(
                ctx.font,
                &label,
                Vec2::new(bar.x + PAD_X, bar.y + 8.0),
                SMALL_PX,
                ctx.theme.muted,
            );
            let text_x = bar.x + PAD_X + lsz.x + 6.0;
            ctx.canvas.clipped(
                Rect::new(
                    text_x,
                    bar.y,
                    (bar.width - (text_x - bar.x) - PAD_X).max(0.0),
                    bar.height,
                ),
                |c| {
                    c.text(
                        ctx.font,
                        &input.text,
                        Vec2::new(text_x, bar.y + 7.0),
                        FONT_PX,
                        ctx.theme.text,
                    );
                    let caret_x = text_x + ctx.font.measure(&input.text[..input.caret], FONT_PX).x;
                    c.fill_rect(
                        Rect::new(caret_x, bar.y + 6.0, 1.5, bar.height - 12.0),
                        ctx.theme.accent,
                    );
                },
            );
        }
    }

    fn focusable(&self) -> bool {
        true
    }

    fn accepts_scroll(&self) -> bool {
        true
    }

    fn tooltip_at(&self, bounds: Rect, point: Vec2) -> Option<String> {
        let tree = self.tree_rect(bounds);
        if !tree.contains(point) {
            return None;
        }
        let index = ((point.y - tree.y + self.scroll_y) / ROW_H) as usize;
        let toggle = |expanded| if expanded { "Collapse" } else { "Expand" };
        match self.build_rows().get(index)? {
            DebugRow::SectionHeader {
                title,
                expanded,
                section,
                ..
            } => {
                if matches!(section, DebugSection::Watch) && point.x >= tree.right() - 24.0 {
                    Some("Add watch expression".into())
                } else {
                    Some(format!("{} {title}", toggle(*expanded)))
                }
            }
            DebugRow::ExternalGroup { expanded, .. } => {
                Some(format!("{} external frames", toggle(*expanded)))
            }
            DebugRow::Trap { text } if text.ends_with('\u{2026}') => self.trap.clone(),
            DebugRow::Scope { name, expanded, .. }
            | DebugRow::Variable {
                name,
                expanded,
                reference: 1..,
                ..
            } => Some(format!("{} {name}", toggle(*expanded))),
            _ => None,
        }
    }

    fn accepts_text(&self) -> bool {
        self.editing.is_some()
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        if self.edit_event(ctx, event) {
            return;
        }
        let tree = self.tree_rect(ctx.bounds);
        let rows = self.build_rows();

        match &event.event {
            InputEvent::MouseMotion(pos) => {
                self.hover_pos = *pos;
                let before = self.hover_row;
                if tree.contains(*pos) {
                    let idx = ((pos.y - tree.y + self.scroll_y) / ROW_H).floor() as isize;
                    self.hover_row =
                        (idx >= 0 && (idx as usize) < rows.len()).then_some(idx as usize);
                } else {
                    self.hover_row = None;
                }
                if self.hover_row != before {
                    ctx.redraw();
                }
            }
            InputEvent::Scroll(scroll) if tree.contains(event.mouse) => {
                let max_scroll = (rows.len() as f32 * ROW_H - tree.height).max(0.0);
                let delta = scroll.pixels(Vec2::new(tree.width, tree.height)).y;
                self.scroll_y = (self.scroll_y - delta).clamp(0.0, max_scroll);
                ctx.consume();
                ctx.redraw();
            }
            InputEvent::Pointer(ptr)
                if ptr.phase == Phase::Down && ptr.button == MouseButton::Left =>
            {
                let pos = ptr.position;
                if !ctx.bounds.contains(pos) {
                    return;
                }
                ctx.focus();
                ctx.consume();
                if self.editing.is_some() {
                    if Self::edit_rect(ctx.bounds).contains(pos) {
                        return;
                    }
                    self.editing = None;
                }
                if !tree.contains(pos) {
                    return;
                }
                let idx = ((pos.y - tree.y + self.scroll_y) / ROW_H).floor() as isize;
                if idx < 0 || (idx as usize) >= rows.len() {
                    return;
                }
                let row_rect = Rect::new(
                    tree.x,
                    tree.y + idx as f32 * ROW_H - self.scroll_y,
                    tree.width,
                    ROW_H,
                );
                match &rows[idx as usize] {
                    DebugRow::SectionHeader {
                        section: DebugSection::Watch,
                        ..
                    } if pos.x >= tree.x + tree.width - 24.0 => {
                        self.start_edit(EditTarget::NewWatch, "");
                    }
                    DebugRow::SectionHeader { section, .. } => {
                        if !self.collapsed_sections.remove(section) {
                            self.collapsed_sections.insert(*section);
                        }
                    }
                    DebugRow::Trap { .. } => {}
                    DebugRow::TrapActions => {
                        let buttons = trap_buttons(self.is_game);
                        let hit = segments(row_rect, buttons.len()).iter().position(|r| r.contains(pos));
                        match hit.map(|at| buttons[at]) {
                            Some(FIX) => self.view_actions.push(DebugViewAction::FixAndResume),
                            Some(PATCH) => self.start_edit(EditTarget::Patch, ""),
                            Some(ABANDON) => self.view_actions.push(DebugViewAction::AbandonEntry),
                            _ => {}
                        }
                    }
                    DebugRow::BreakpointTools => {
                        match segments(row_rect, 3).iter().position(|r| r.contains(pos)) {
                            Some(0) => self
                                .view_actions
                                .push(DebugViewAction::EnableAllBreakpoints),
                            Some(1) => self
                                .view_actions
                                .push(DebugViewAction::DisableAllBreakpoints),
                            Some(2) => self
                                .view_actions
                                .push(DebugViewAction::RemoveAllBreakpoints),
                            _ => {}
                        }
                    }
                    DebugRow::BreakpointEdit { path, line } => {
                        let hit = segments(row_rect, 3).iter().position(|r| r.contains(pos));
                        if let Some(which) = hit {
                            let prefill = self.breakpoint_field(path, *line, which);
                            let (path, line) = (path.clone(), *line);
                            let target = match which {
                                0 => EditTarget::Condition { path, line },
                                1 => EditTarget::HitCount { path, line },
                                _ => EditTarget::LogMessage { path, line },
                            };
                            self.start_edit(target, prefill);
                        }
                    }
                    DebugRow::ExternalGroup { key, .. } => {
                        if !self.expanded_external.remove(key) {
                            self.expanded_external.insert(*key);
                        }
                    }
                    DebugRow::Thread { id, .. } => {
                        self.active_thread_id = *id;
                        self.view_actions.push(DebugViewAction::SelectThread(*id));
                    }
                    DebugRow::Frame { index, nav, .. } => {
                        self.active_frame_index = *index;
                        self.view_actions.push(DebugViewAction::SelectFrame(*index));
                        if let Some((path, line, column)) = nav {
                            self.app_actions.push(AppAction::OpenFileAt {
                                path: path.clone(),
                                line: *line,
                                column: *column,
                            });
                        }
                    }
                    DebugRow::Scope { reference, .. } => {
                        self.view_actions.push(DebugViewAction::ToggleValue(*reference));
                    }
                    DebugRow::Variable {
                        parent,
                        name,
                        value,
                        ..
                    } if event.modifiers.shift => {
                        self.start_edit(
                            EditTarget::Variable {
                                parent: *parent,
                                name: name.clone(),
                            },
                            value.clone(),
                        );
                    }
                    DebugRow::Variable { parent, name, .. }
                        if self.is_hidl && pos.x >= change_button(tree).x =>
                    {
                        self.view_actions.push(DebugViewAction::StopAtChanges {
                            reference: *parent,
                            name: name.clone(),
                        });
                    }
                    DebugRow::Change { id, .. } => {
                        if pos.x >= tree.x + tree.width - 20.0 {
                            self.view_actions.push(DebugViewAction::IgnoreChanges(id.clone()));
                        }
                    }
                    DebugRow::Variable { reference, .. } if *reference > 0 => {
                        self.view_actions.push(DebugViewAction::ToggleValue(*reference));
                    }
                    DebugRow::Watch {
                        index, expression, ..
                    } => {
                        if pos.x >= tree.x + tree.width - 20.0 {
                            self.view_actions.push(DebugViewAction::RemoveWatch(*index));
                        } else {
                            self.start_edit(EditTarget::Watch(*index), expression.clone());
                        }
                    }
                    DebugRow::ExceptionFilter { id, on, .. } => {
                        self.view_actions.push(DebugViewAction::SetExceptionFilter {
                            id: id.clone(),
                            on: !*on,
                        });
                    }
                    DebugRow::Breakpoint { path, line, .. } => {
                        if pos.x >= tree.x + tree.width - 20.0 {
                            self.view_actions.push(DebugViewAction::RemoveBreakpoint {
                                path: path.clone(),
                                line: *line,
                            });
                        } else if pos.x <= tree.x + 20.0 {
                            self.view_actions
                                .push(DebugViewAction::ToggleBreakpointEnabled {
                                    path: path.clone(),
                                    line: *line,
                                });
                        } else {
                            self.selected_breakpoint = if self.selected_breakpoint.as_ref()
                                == Some(&(path.clone(), *line))
                            {
                                None
                            } else {
                                Some((path.clone(), *line))
                            };
                            let is_it = |bp: &&BreakpointSpec| bp.path == *path && bp.line == *line;
                            let shown = self.breakpoints.iter().find(is_it).map_or(*line, BreakpointSpec::shown_line);
                            let nav = DebugViewAction::OpenLocation {
                                path: path.clone(),
                                line: shown as usize,
                                column: 0,
                            };
                            self.view_actions.push(nav);
                            self.app_actions.push(AppAction::OpenFileAt {
                                path: path.clone(),
                                line: shown as usize,
                                column: 0,
                            });
                        }
                    }
                    _ => {}
                }
                ctx.redraw();
            }
            _ => {}
        }
    }

    fn cursor(&self, _bounds: Rect, point: Vec2) -> Option<Cursor> {
        let _ = point;
        if self.hover_row.is_some() {
            Some(Cursor::Pointer)
        } else {
            None
        }
    }
}

/// Runs what the debug widgets asked for ([`DebugPanel`], the toolbar, the console, the timeline
/// bar, the values pane) against the tools; whatever has to reach the app host (open a file, say
/// something in the status bar, run a command) is pushed to `app_out`.
pub fn apply_debug_actions(
    tools: &mut Tools,
    actions: Vec<DebugViewAction>,
    app_out: &mut Vec<AppAction>,
) {
    fn say(app_out: &mut Vec<AppAction>, text: impl Into<String>, is_error: bool) {
        app_out.push(AppAction::StatusMessage {
            text: text.into(),
            is_error,
        });
    }
    for act in actions {
        match act {
            DebugViewAction::ContinueOrPause => tools.debug.continue_or_pause(),
            DebugViewAction::StepOver => tools.debug.step_over(),
            DebugViewAction::StepIn => tools.debug.step_in(),
            DebugViewAction::StepOut => tools.debug.step_out(),
            // As with their keys: only the app can stop and start a game that is debugged.
            DebugViewAction::Restart => app_out.push(AppAction::RunCommand("debug.restart".to_owned())),
            DebugViewAction::Stop => app_out.push(AppAction::RunCommand("debug.stop".to_owned())),
            DebugViewAction::ToggleHexLocals => {
                let next = !tools.debug.hex_locals();
                tools.debug.set_hex_locals(next);
            }
            DebugViewAction::SelectThread(id) => {
                let _ = tools.debug.select_thread(id);
            }
            DebugViewAction::SelectFrame(idx) => {
                let _ = tools.debug.select_frame(idx);
                if let Some(loc) = tools.debug.active_location() {
                    app_out.push(AppAction::OpenFileAt {
                        path: loc.path,
                        line: loc.line,
                        column: loc.column,
                    });
                }
            }
            DebugViewAction::ToggleValue(reference) => tools.debug.toggle_value(reference),
            DebugViewAction::ToggleBreakpointEnabled { path, line } => {
                if let Some(bp) = tools.debug.breakpoint_at(&path, line) {
                    let next = !bp.enabled;
                    tools.debug.set_breakpoint_enabled(&path, line, next);
                }
            }
            DebugViewAction::RemoveBreakpoint { path, line } => {
                tools.debug.remove_breakpoint(&path, line);
            }
            DebugViewAction::StopAtChanges { reference, name } => {
                tools.debug.stop_at_changes(reference, &name);
            }
            DebugViewAction::IgnoreChanges(id) => tools.debug.ignore_changes(&id),
            DebugViewAction::SetExceptionFilter { id, on } => {
                if let Err(err) = tools.debug.set_exception_filter(&id, on) {
                    say(app_out, err, true);
                }
            }
            DebugViewAction::RemoveWatch(idx) => {
                tools.debug.remove_watch(idx);
            }
            DebugViewAction::OpenLocation { path, line, column } => {
                app_out.push(AppAction::OpenFileAt { path, line, column });
            }
            DebugViewAction::CopyCallStack => {}
            DebugViewAction::StepBack => {
                if !tools.debug.step_back() {
                    let why = tools
                        .debug
                        .reverse_unavailable_reason()
                        .unwrap_or("this debug session cannot step back")
                        .to_owned();
                    say(app_out, why, true);
                }
            }
            DebugViewAction::ReverseContinue => {
                if !tools.debug.reverse_continue() {
                    let why = tools
                        .debug
                        .reverse_unavailable_reason()
                        .unwrap_or("this debug session cannot run backwards")
                        .to_owned();
                    say(app_out, why, true);
                }
            }
            DebugViewAction::JumpToTick(tick) => {
                if tools.debug.jump_to_tick(tick).is_none() {
                    say(app_out, "Only a HIDL debug session can go to a tick.", true);
                }
            }
            DebugViewAction::RefreshTimeline => {
                let _ = tools
                    .debug
                    .request_timeline(0, horizon_tooling::MOST_TIMELINE_PAGE as u32);
            }
            DebugViewAction::FixAndResume => {
                // the text to swap in is the editor's, which the host owns
                app_out.push(AppAction::RunCommand("debug.fix_and_resume".to_owned()));
            }
            DebugViewAction::PatchFault(expression) => {
                if let Err(err) = tools.debug.patch_fault(&expression) {
                    say(app_out, err, true);
                }
            }
            DebugViewAction::AbandonEntry => {
                if let Err(err) = tools.debug.abandon_entry() {
                    say(app_out, err, true);
                }
            }
            DebugViewAction::AddWatch(expression) => {
                let expression = expression.trim();
                if !expression.is_empty() {
                    tools.debug.add_watch(expression);
                }
            }
            DebugViewAction::EditWatch { index, expression } => {
                let expression = expression.trim().to_owned();
                if expression.is_empty() {
                    tools.debug.remove_watch(index);
                } else {
                    tools.debug.edit_watch(index, expression);
                }
            }
            DebugViewAction::ClearWatches => tools.debug.clear_watches(),
            DebugViewAction::SetCondition { path, line, text } => {
                let text = text.trim().to_owned();
                tools.debug.set_breakpoint_condition(
                    &path,
                    line,
                    (!text.is_empty()).then_some(text),
                );
            }
            DebugViewAction::SetHitCondition { path, line, text } => {
                if let Err(err) = tools
                    .debug
                    .set_breakpoint_hit_condition_text(&path, line, &text)
                {
                    say(app_out, err, true);
                }
            }
            DebugViewAction::SetLogMessage { path, line, text } => {
                tools.debug.set_breakpoint_log_message(
                    &path,
                    line,
                    (!text.trim().is_empty()).then_some(text),
                );
            }
            DebugViewAction::EnableAllBreakpoints => tools.debug.set_all_breakpoints_enabled(true),
            DebugViewAction::DisableAllBreakpoints => {
                tools.debug.set_all_breakpoints_enabled(false)
            }
            DebugViewAction::RemoveAllBreakpoints => tools.debug.remove_all_breakpoints(),
            DebugViewAction::SetVariable {
                reference,
                name,
                value,
            } => {
                if let Err(err) = tools.debug.set_variable(reference, &name, &value) {
                    say(app_out, err, true);
                }
            }
            DebugViewAction::SubmitConsole(line) => {
                let more = tools.debug.submit_console(&line, None);
                app_out.extend(more);
            }
            DebugViewAction::ClearConsole => tools.debug.console_mut().clear(),
        }
    }
}

// ===========================================================================
// Problems Panel Widget (diagnostics grouped by file, severity, line, copy)
// ===========================================================================

#[derive(Debug, Clone)]
enum ProblemRow {
    FileHeader {
        path: PathBuf,
        name: String,
        errors: usize,
        warnings: usize,
        perf: usize,
        expanded: bool,
    },
    /// The problem at `index` of the panel's items.
    Item {
        index: usize,
        show_file: bool,
    },
    Empty(&'static str),
}

/// Which filter pill a problem is under.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Category {
    Error,
    Warning,
    /// Performance diagnostics of any non-error severity, information and hints.
    Perf,
}

impl Category {
    fn of(item: &DiagnosticItem) -> Self {
        match item.severity {
            Severity::Error => Self::Error,
            Severity::Warning if !item.is_perf() => Self::Warning,
            _ => Self::Perf,
        }
    }
}

/// Interactive Problems panel widget showing merged LSP + build/task diagnostics.
pub struct ProblemsPanel {
    items: Arc<[DiagnosticItem]>,
    /// `(errors, warnings, performance and information)` of `items`.
    totals: (usize, usize, usize),
    /// The three filter pills' labels, written when the items change and never while painting.
    filter_labels: [String; 3],
    /// The rows as last built; none when the items, a filter or a fold changed since.
    rows: RefCell<Option<Rc<Vec<ProblemRow>>>>,
    show_errors: bool,
    show_warnings: bool,
    /// Performance diagnostics, information and hints.
    show_perf: bool,
    group_by_file: bool,
    collapsed_files: HashSet<PathBuf>,
    selected_index: Option<usize>,
    scroll_y: f32,
    hover_row: Option<usize>,
    hover_btn: Option<usize>,
    clear_requested: bool,
    app_actions: Vec<AppAction>,
    /// What is known about the problem at the same index of `items` (`N2`).
    explanations: Vec<Option<Explanation>>,
    /// The compiler's own words show first.
    raw_first: bool,
    /// The problems switched to the other of the two texts.
    flipped: HashSet<usize>,
    fix_requested: Option<DiagnosticItem>,
}

impl Default for ProblemsPanel {
    fn default() -> Self {
        Self::new()
    }
}

impl ProblemsPanel {
    pub fn new() -> Self {
        Self {
            items: Vec::new().into(),
            totals: (0, 0, 0),
            filter_labels: filter_labels((0, 0, 0)),
            rows: RefCell::new(None),
            show_errors: true,
            show_warnings: true,
            show_perf: true,
            group_by_file: true,
            collapsed_files: HashSet::new(),
            selected_index: None,
            scroll_y: 0.0,
            hover_row: None,
            hover_btn: None,
            clear_requested: false,
            app_actions: Vec::new(),
            explanations: Vec::new(),
            raw_first: false,
            flipped: HashSet::new(),
            fix_requested: None,
        }
    }

    pub fn sync_from_tools(&mut self, tools: &Tools) {
        self.set_diagnostics(tools.all_diagnostics());
    }

    pub fn set_diagnostics(&mut self, items: impl Into<Arc<[DiagnosticItem]>>) {
        self.items = items.into();
        self.totals = (0, 0, 0);
        for item in self.items.iter() {
            match Category::of(item) {
                Category::Error => self.totals.0 += 1,
                Category::Warning => self.totals.1 += 1,
                Category::Perf => self.totals.2 += 1,
            }
        }
        self.filter_labels = filter_labels(self.totals);
        self.rows.take();
        self.explanations.clear();
        self.flipped.clear();
    }

    /// Plain-English explanations for the problems just given to [`Self::set_diagnostics`], in
    /// their order. A row with one shows it, and offers its fix and the raw message.
    pub fn set_explanations(&mut self, explanations: Vec<Option<Explanation>>, raw_first: bool) {
        self.explanations = explanations;
        self.raw_first = raw_first;
    }

    /// The problem whose "Fix it" was pressed since the last call.
    pub fn take_fix_request(&mut self) -> Option<DiagnosticItem> {
        self.fix_requested.take()
    }

    fn explanation(&self, index: usize) -> Option<&Explanation> {
        self.explanations.get(index).and_then(Option::as_ref)
    }

    /// Whether the row of `index` shows the plain explanation rather than the raw message.
    fn shows_plain(&self, index: usize) -> bool {
        self.explanation(index).is_some() && self.raw_first == self.flipped.contains(&index)
    }

    /// The "Fix it" button and the button that switches the text, of an explained row.
    fn row_buttons(row: Rect) -> (Rect, Rect) {
        let switch = Rect::new(
            row.x + row.width - 172.0,
            row.y + 2.0,
            104.0,
            row.height - 4.0,
        );
        let fix = Rect::new(switch.x - 56.0, switch.y, 52.0, switch.height);
        (fix, switch)
    }

    pub fn take_clear_requested(&mut self) -> bool {
        std::mem::take(&mut self.clear_requested)
    }

    pub fn drain_app_actions(&mut self) -> Vec<AppAction> {
        std::mem::take(&mut self.app_actions)
    }

    pub fn counts(&self) -> (usize, usize) {
        count_diagnostics(&self.items)
    }

    pub fn formatted_copy_text(&self) -> String {
        let mut out = String::new();
        for (i, d) in self.filtered_items().iter().enumerate() {
            if i > 0 {
                out.push('\n');
            }
            let sev = d.severity.label();
            out.push_str(&format!(
                "{}:{}:{}: {}: {}",
                d.path.display(),
                d.line + 1,
                d.column + 1,
                sev,
                d.message
            ));
        }
        out
    }

    fn shows(&self, item: &DiagnosticItem) -> bool {
        match Category::of(item) {
            Category::Error => self.show_errors,
            Category::Warning => self.show_warnings,
            Category::Perf => self.show_perf,
        }
    }

    fn filtered_items(&self) -> Vec<&DiagnosticItem> {
        self.items.iter().filter(|d| self.shows(d)).collect()
    }

    fn rows(&self) -> Rc<Vec<ProblemRow>> {
        let mut rows = self.rows.borrow_mut();
        Rc::clone(rows.get_or_insert_with(|| Rc::new(self.build_rows())))
    }

    fn build_rows(&self) -> Vec<ProblemRow> {
        let filtered: Vec<usize> = (0..self.items.len())
            .filter(|&index| self.shows(&self.items[index]))
            .collect();
        if filtered.is_empty() {
            return vec![ProblemRow::Empty(if self.items.is_empty() {
                "No problems have been detected."
            } else {
                "No problems match the active severity filter."
            })];
        }
        let mut rows = Vec::with_capacity(filtered.len());
        if self.group_by_file {
            let mut by_file: BTreeMap<&Path, Vec<usize>> = BTreeMap::new();
            for index in filtered {
                by_file
                    .entry(self.items[index].path.as_path())
                    .or_default()
                    .push(index);
            }
            for (path, group) in by_file {
                let name = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("file")
                    .to_owned();
                let of = |category| {
                    let group = group.iter();
                    group
                        .filter(|index| Category::of(&self.items[**index]) == category)
                        .count()
                };
                let expanded = !self.collapsed_files.contains(path);
                rows.push(ProblemRow::FileHeader {
                    path: path.to_path_buf(),
                    name,
                    errors: of(Category::Error),
                    warnings: of(Category::Warning),
                    perf: of(Category::Perf),
                    expanded,
                });
                if expanded {
                    rows.extend(group.into_iter().map(|index| ProblemRow::Item {
                        index,
                        show_file: false,
                    }));
                }
            }
        } else {
            rows.extend(filtered.into_iter().map(|index| ProblemRow::Item {
                index,
                show_file: true,
            }));
        }
        rows
    }

    /// `(errors, warnings, performance and information)`, as the filter pills count them.
    fn category_counts(&self) -> (usize, usize, usize) {
        self.totals
    }

    /// The toolbar's buttons: where each is, its label and whether it is on.
    fn toolbar_rects(&self, bounds: Rect) -> [(Rect, &str, bool); 6] {
        let [errors, warnings, perf] = &self.filter_labels;
        let grouping = if self.group_by_file {
            "Grouped"
        } else {
            "Flat"
        };
        let specs = [
            (errors.as_str(), self.show_errors),
            (warnings.as_str(), self.show_warnings),
            (perf.as_str(), self.show_perf),
            (grouping, self.group_by_file),
            ("Copy", false),
            ("Clear", false),
        ];
        let mut x = bounds.x + PAD_X;
        let y = bounds.y + 4.0;
        let h = HEADER_H - 8.0;
        specs.map(|(label, active)| {
            let w = label.chars().count() as f32 * 6.8 + 14.0;
            let rect = Rect::new(x, y, w, h);
            x += w + 4.0;
            (rect, label, active)
        })
    }

    fn list_rect(bounds: Rect) -> Rect {
        Rect::new(
            bounds.x,
            bounds.y + HEADER_H,
            bounds.width,
            (bounds.height - HEADER_H).max(0.0),
        )
    }
}

/// The severity filters' labels for `(errors, warnings, performance and information)` counts.
fn filter_labels((errors, warnings, perf): (usize, usize, usize)) -> [String; 3] {
    [
        format!("Errors ({errors})"),
        format!("Warnings ({warnings})"),
        format!("\u{26a1} Perf / Info ({perf})"),
    ]
}

/// Which of `count` rows of [`ROW_H`] are in a list of `height` scrolled down by `scroll`.
fn visible_rows(scroll: f32, height: f32, count: usize) -> std::ops::Range<usize> {
    let first = (scroll / ROW_H).max(0.0) as usize;
    let last = ((scroll + height) / ROW_H).max(0.0) as usize;
    first.min(count)..last.saturating_add(1).min(count)
}

impl Widget for ProblemsPanel {
    fn accepts_scroll(&self) -> bool {
        true
    }

    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        Vec2::new(available.x.max(240.0), available.y.max(120.0))
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let bounds = ctx.bounds;
        ctx.canvas.fill_rect(bounds, ctx.theme.background);

        let bar = Rect::new(bounds.x, bounds.y, bounds.width, HEADER_H);
        ctx.canvas.fill_rect(bar, ctx.theme.surface);
        ctx.canvas.fill_rect(
            Rect::new(bounds.x, bounds.y + HEADER_H - 1.0, bounds.width, 1.0),
            ctx.theme.border,
        );

        let (errors, warnings, perf) = self.category_counts();
        let counts = [errors, warnings, perf];
        for (i, (rect, label, active)) in self.toolbar_rects(bounds).iter().enumerate() {
            let hovered = self.hover_btn == Some(i);
            let nothing = counts.get(i) == Some(&0);
            // A filter that is on is neutral with a border, never an accent fill.
            if hovered || (*active && !nothing) {
                ctx.canvas.rounded_rect(*rect, 3.0, ctx.theme.hover);
            }
            if *active && !nothing {
                ctx.canvas.stroke_rect(*rect, 3.0, 1.0, ctx.theme.border);
            }
            let fg = if nothing || (i < counts.len() && !*active) {
                ctx.theme.muted
            } else {
                match i {
                    0 => ctx.theme.danger,
                    1 => WARN_COLOR,
                    2 => INFO_COLOR,
                    3 => ctx.theme.text,
                    _ => ctx.theme.muted,
                }
            };
            let sz = ctx.font.measure(label, SMALL_PX);
            ctx.canvas.text(
                ctx.font,
                label,
                Vec2::new(
                    rect.x + (rect.width - sz.x) * 0.5,
                    rect.y + (rect.height - sz.y) * 0.5,
                ),
                SMALL_PX,
                fg,
            );
        }

        let rows = self.rows();
        let list = Self::list_rect(bounds);
        ctx.canvas.clipped(list, |c| {
            for idx in visible_rows(self.scroll_y, list.height, rows.len()) {
                let row = &rows[idx];
                let y = list.y - self.scroll_y + idx as f32 * ROW_H;
                let rect = Rect::new(list.x, y, list.width, ROW_H);
                // The "no problems" line is a message, not a row to pick.
                let selectable = !matches!(row, ProblemRow::Empty(_));
                let selected = selectable && self.selected_index == Some(idx);
                let hovered = selectable && self.hover_row == Some(idx);
                ListRow::paint_state(c, ctx.theme, rect, selected, hovered);

                match row {
                    ProblemRow::Empty(msg) => {
                        c.text(
                            ctx.font,
                            msg,
                            Vec2::new(rect.x + PAD_X, rect.y + 4.0),
                            FONT_PX,
                            ctx.theme.muted,
                        );
                    }
                    ProblemRow::FileHeader {
                        name,
                        errors,
                        warnings,
                        perf,
                        expanded,
                        ..
                    } => {
                        let chev = if *expanded { "v" } else { ">" };
                        c.text(
                            ctx.font,
                            chev,
                            Vec2::new(rect.x + 6.0, rect.y + 4.0),
                            SMALL_PX,
                            ctx.theme.muted,
                        );
                        c.text(
                            ctx.font,
                            name,
                            Vec2::new(rect.x + 18.0, rect.y + 3.0),
                            FONT_PX,
                            ctx.theme.text,
                        );
                        let mut badge = format!("{errors}E {warnings}W");
                        if *perf > 0 {
                            badge.push_str(&format!(" {perf}\u{26a1}"));
                        }
                        let bsz = ctx.font.measure(&badge, SMALL_PX);
                        c.text(
                            ctx.font,
                            &badge,
                            Vec2::new(rect.x + rect.width - bsz.x - PAD_X, rect.y + 4.0),
                            SMALL_PX,
                            ctx.theme.muted,
                        );
                    }
                    ProblemRow::Item { index, show_file } => {
                        let item = &self.items[*index];
                        let indent = if *show_file { 10.0 } else { 22.0 };
                        let (glyph, sev_color) = match item.severity {
                            Severity::Error => ("E", ctx.theme.danger),
                            Severity::Warning if item.is_perf() => ("\u{26a1}", WARN_COLOR),
                            Severity::Warning => ("W", WARN_COLOR),
                            Severity::Info | Severity::Hint if item.is_perf() => {
                                ("\u{26a1}", INFO_COLOR)
                            }
                            Severity::Info => ("I", INFO_COLOR),
                            Severity::Hint => ("H", ctx.theme.muted),
                        };
                        c.text(
                            ctx.font,
                            glyph,
                            Vec2::new(rect.x + indent, rect.y + 3.0),
                            SMALL_PX,
                            sev_color,
                        );
                        let message = match self.explanation(*index) {
                            Some(found) if self.shows_plain(*index) => found.plain.as_str(),
                            _ => item.message.as_str(),
                        };
                        let text = if *show_file {
                            let fname = item
                                .path
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("file");
                            Cow::Owned(format!("{message}  [{fname}]"))
                        } else {
                            Cow::Borrowed(message)
                        };
                        c.text(
                            ctx.font,
                            &text,
                            Vec2::new(rect.x + indent + 14.0, rect.y + 3.0),
                            FONT_PX,
                            ctx.theme.text,
                        );
                        let loc = format!("{}:{}", item.line + 1, item.column + 1);
                        let lsz = ctx.font.measure(&loc, SMALL_PX);
                        c.text(
                            ctx.font,
                            &loc,
                            Vec2::new(rect.x + rect.width - lsz.x - PAD_X, rect.y + 4.0),
                            SMALL_PX,
                            ctx.theme.muted,
                        );
                        if let Some(found) = self.explanation(*index)
                            && (self.selected_index == Some(idx) || self.hover_row == Some(idx))
                        {
                            let (fix, switch) = Self::row_buttons(rect);
                            let label = if self.shows_plain(*index) {
                                "Raw message"
                            } else {
                                "Explain"
                            };
                            let buttons = [
                                found.fix.is_some().then_some((fix, "Fix it")),
                                Some((switch, label)),
                            ];
                            for (button, label) in buttons.into_iter().flatten() {
                                c.rounded_rect(button, 3.0, ctx.theme.surface);
                                c.stroke_rect(button, 3.0, 1.0, ctx.theme.border);
                                let size = ctx.font.measure(label, SMALL_PX);
                                c.text(
                                    ctx.font,
                                    label,
                                    Vec2::new(
                                        button.x + (button.width - size.x) * 0.5,
                                        button.y + (button.height - size.y) * 0.5,
                                    ),
                                    SMALL_PX,
                                    ctx.theme.text,
                                );
                            }
                        }
                    }
                }
            }
        });
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        let list = Self::list_rect(ctx.bounds);
        let btns = self.toolbar_rects(ctx.bounds).map(|(rect, ..)| rect);
        let rows = self.rows();

        match &event.event {
            InputEvent::MouseMotion(pos) => {
                let before = (self.hover_btn, self.hover_row);
                self.hover_btn = btns.iter().position(|r| r.contains(*pos));
                if list.contains(*pos) {
                    let idx = ((pos.y - list.y + self.scroll_y) / ROW_H).floor() as isize;
                    self.hover_row = usize::try_from(idx).ok().filter(|&i| {
                        rows.get(i)
                            .is_some_and(|row| !matches!(row, ProblemRow::Empty(_)))
                    });
                } else {
                    self.hover_row = None;
                }
                if (self.hover_btn, self.hover_row) != before {
                    ctx.redraw();
                }
            }
            InputEvent::Scroll(scroll) if list.contains(event.mouse) => {
                let max_scroll = (rows.len() as f32 * ROW_H - list.height).max(0.0);
                let delta = scroll.pixels(Vec2::new(list.width, list.height)).y;
                self.scroll_y = (self.scroll_y - delta).clamp(0.0, max_scroll);
                ctx.consume();
                ctx.redraw();
            }
            InputEvent::Pointer(ptr)
                if ptr.phase == Phase::Down && ptr.button == MouseButton::Left =>
            {
                let pos = ptr.position;
                if !ctx.bounds.contains(pos) {
                    return;
                }
                ctx.focus();
                ctx.consume();
                if let Some(bi) = btns.iter().position(|r| r.contains(pos)) {
                    match bi {
                        0 => self.show_errors = !self.show_errors,
                        1 => self.show_warnings = !self.show_warnings,
                        2 => self.show_perf = !self.show_perf,
                        3 => self.group_by_file = !self.group_by_file,
                        4 => {
                            let text = self.formatted_copy_text();
                            if !text.is_empty() {
                                ctx.copy_text(text);
                            }
                        }
                        5 => self.clear_requested = true,
                        _ => {}
                    }
                    self.rows.take();
                    ctx.redraw();
                    return;
                }
                if !list.contains(pos) {
                    return;
                }
                let idx = ((pos.y - list.y + self.scroll_y) / ROW_H).floor() as isize;
                if idx < 0
                    || rows
                        .get(idx as usize)
                        .is_none_or(|row| matches!(row, ProblemRow::Empty(_)))
                {
                    return;
                }
                self.selected_index = Some(idx as usize);
                if let ProblemRow::Item { index, .. } = rows[idx as usize]
                    && let Some(found) = self.explanation(index)
                {
                    let row = Rect::new(
                        list.x,
                        list.y - self.scroll_y + idx as f32 * ROW_H,
                        list.width,
                        ROW_H,
                    );
                    let (fix, switch) = Self::row_buttons(row);
                    if found.fix.is_some() && fix.contains(pos) {
                        self.fix_requested = Some(self.items[index].clone());
                        ctx.redraw();
                        return;
                    }
                    if switch.contains(pos) {
                        if !self.flipped.remove(&index) {
                            self.flipped.insert(index);
                        }
                        ctx.redraw();
                        return;
                    }
                }
                match &rows[idx as usize] {
                    ProblemRow::FileHeader { path, .. } => {
                        if !self.collapsed_files.remove(path) {
                            self.collapsed_files.insert(path.clone());
                        }
                        self.rows.take();
                    }
                    ProblemRow::Item { index, .. } => {
                        let item = &self.items[*index];
                        self.app_actions.push(AppAction::OpenFileAt {
                            path: item.path.clone(),
                            line: item.line,
                            column: item.column,
                        });
                    }
                    ProblemRow::Empty(_) => {}
                }
                ctx.redraw();
            }
            _ => {}
        }
    }

    fn cursor(&self, _bounds: Rect, _point: Vec2) -> Option<Cursor> {
        if self.hover_btn.is_some() || self.hover_row.is_some() {
            Some(Cursor::Pointer)
        } else {
            None
        }
    }
}

// ===========================================================================
// Output Panel Widget (channel switcher, auto-scroll, copy, clear, link nav)
// ===========================================================================

/// Strongly typed actions emitted by [`OutputPanel`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutputViewAction {
    SelectChannel(OutputChannelId),
    ClearChannel(OutputChannelId),
}

/// Interactive Output panel widget with channel tabs, copy, clear, and file:line jump.
pub struct OutputPanel {
    channels: Vec<OutputChannelId>,
    active: OutputChannelId,
    lines: VecDeque<Arc<OutputLine>>,
    /// The channel `lines` are of.
    shown: Option<OutputChannelId>,
    workspace_root: Option<PathBuf>,
    last_revision: u64,
    auto_scroll: bool,
    scroll_y: f32,
    hover_btn: Option<usize>,
    hover_row: Option<usize>,
    view_actions: Vec<OutputViewAction>,
    app_actions: Vec<AppAction>,
}

impl Default for OutputPanel {
    fn default() -> Self {
        Self::new()
    }
}

impl OutputPanel {
    pub fn new() -> Self {
        Self {
            channels: vec![
                OutputChannelId::Build,
                OutputChannelId::Tasks,
                OutputChannelId::LanguageServers,
                OutputChannelId::Debug,
            ],
            active: OutputChannelId::Build,
            lines: VecDeque::new(),
            shown: None,
            workspace_root: None,
            last_revision: 0,
            auto_scroll: true,
            scroll_y: 0.0,
            hover_btn: None,
            hover_row: None,
            view_actions: Vec::new(),
            app_actions: Vec::new(),
        }
    }

    pub fn sync_from_tools(&mut self, tools: &Tools) {
        // A channel is never taken away, so a new one changes how many there are.
        if self.channels.len() != tools.output.channel_count() || self.shown.is_none() {
            self.channels = tools.output.channel_ids();
        }
        if self.active != *tools.output.active_channel() {
            self.active = tools.output.active_channel().clone();
        }
        if self.workspace_root.as_deref() != tools.workspace_root() {
            self.workspace_root = tools.workspace_root().map(PathBuf::from);
        }
        if self.shown.as_ref() != Some(&self.active) {
            self.shown = Some(self.active.clone());
            self.lines.clear();
            self.last_revision = 0;
        }
        if let Some(ch) = tools.output.channel(&self.active) {
            let rev = ch.revision();
            if rev != self.last_revision {
                // The lines have rising numbers: those that left the channel are at the front, those
                // that came at the back.
                let first = ch.shared_lines().front().map_or(u64::MAX, |line| line.seq);
                while self.lines.front().is_some_and(|line| line.seq < first) {
                    self.lines.pop_front();
                }
                let last = self.lines.back().map_or(0, |line| line.seq);
                let from = ch.shared_lines().partition_point(|line| line.seq <= last);
                self.lines.extend(ch.shared_lines().range(from..).cloned());
                self.last_revision = rev;
                if self.auto_scroll {
                    self.scroll_y = f32::MAX;
                }
            }
        } else {
            self.lines.clear();
        }
    }

    pub fn drain_actions(&mut self) -> Vec<OutputViewAction> {
        std::mem::take(&mut self.view_actions)
    }

    pub fn drain_app_actions(&mut self) -> Vec<AppAction> {
        std::mem::take(&mut self.app_actions)
    }

    pub fn apply_to_tools(&mut self, tools: &mut Tools) -> Vec<AppAction> {
        for act in self.drain_actions() {
            match act {
                OutputViewAction::SelectChannel(id) => {
                    tools.output.set_active_channel(id);
                    self.last_revision = 0;
                }
                OutputViewAction::ClearChannel(id) => {
                    tools.output.clear(&id);
                    self.last_revision = 0;
                }
            }
        }
        self.sync_from_tools(tools);
        self.drain_app_actions()
    }

    pub fn active_text(&self) -> String {
        let mut out = String::new();
        for (i, line) in self.lines.iter().enumerate() {
            if i > 0 {
                out.push('\n');
            }
            out.push_str(&line.text);
        }
        out
    }

    fn header_items(
        &self,
        bounds: Rect,
    ) -> (
        Vec<(Rect, OutputChannelId)>,
        Vec<(Rect, &'static str, bool)>,
    ) {
        let mut tabs = Vec::with_capacity(self.channels.len());
        let mut x = bounds.x + PAD_X;
        let y = bounds.y + 4.0;
        let h = HEADER_H - 8.0;
        for id in &self.channels {
            let label = id.label();
            let w = label.len() as f32 * 6.8 + 14.0;
            tabs.push((Rect::new(x, y, w, h), id.clone()));
            x += w + 3.0;
        }
        let mut right_x = bounds.x + bounds.width - PAD_X;
        let mut right = Vec::with_capacity(3);
        for (label, active) in [
            ("Clear", false),
            ("Copy", false),
            ("Follow", self.auto_scroll),
        ] {
            let w = label.len() as f32 * 6.8 + 12.0;
            right_x -= w;
            right.push((Rect::new(right_x, y, w, h), label, active));
            right_x -= 4.0;
        }
        (tabs, right)
    }

    fn list_rect(bounds: Rect) -> Rect {
        Rect::new(
            bounds.x,
            bounds.y + HEADER_H,
            bounds.width,
            (bounds.height - HEADER_H).max(0.0),
        )
    }
}

impl Widget for OutputPanel {
    fn accepts_scroll(&self) -> bool {
        true
    }

    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        Vec2::new(available.x.max(240.0), available.y.max(120.0))
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let bounds = ctx.bounds;
        ctx.canvas.fill_rect(bounds, ctx.theme.background);

        let bar = Rect::new(bounds.x, bounds.y, bounds.width, HEADER_H);
        ctx.canvas.fill_rect(bar, ctx.theme.surface);
        ctx.canvas.fill_rect(
            Rect::new(bounds.x, bounds.y + HEADER_H - 1.0, bounds.width, 1.0),
            ctx.theme.border,
        );

        let (tabs, right) = self.header_items(bounds);
        for (i, (rect, id)) in tabs.iter().enumerate() {
            let selected = id == &self.active;
            let hovered = self.hover_btn == Some(i);
            if selected {
                ctx.canvas
                    .rounded_rect(*rect, 3.0, ctx.theme.accent.with_alpha(0.24));
            } else if hovered {
                ctx.canvas.rounded_rect(*rect, 3.0, ctx.theme.hover);
            }
            let fg = if selected {
                ctx.theme.text
            } else {
                ctx.theme.muted
            };
            let label = id.label();
            let sz = ctx.font.measure(label, SMALL_PX);
            ctx.canvas.text(
                ctx.font,
                label,
                Vec2::new(
                    rect.x + (rect.width - sz.x) * 0.5,
                    rect.y + (rect.height - sz.y) * 0.5,
                ),
                SMALL_PX,
                fg,
            );
        }

        for (j, (rect, label, active)) in right.iter().enumerate() {
            let idx = tabs.len() + j;
            let hovered = self.hover_btn == Some(idx);
            if *active {
                ctx.canvas
                    .rounded_rect(*rect, 3.0, ctx.theme.accent.with_alpha(0.24));
            } else if hovered {
                ctx.canvas.rounded_rect(*rect, 3.0, ctx.theme.hover);
            }
            // The tint says it's on; the accent as ink on its own tint was 2.4:1.
            let fg = if *active {
                ctx.theme.text
            } else {
                ctx.theme.muted
            };
            let sz = ctx.font.measure(label, SMALL_PX);
            ctx.canvas.text(
                ctx.font,
                label,
                Vec2::new(
                    rect.x + (rect.width - sz.x) * 0.5,
                    rect.y + (rect.height - sz.y) * 0.5,
                ),
                SMALL_PX,
                fg,
            );
        }

        let list = Self::list_rect(bounds);
        let max_scroll = (self.lines.len() as f32 * ROW_H - list.height).max(0.0);
        let scroll = self.scroll_y.clamp(0.0, max_scroll);
        ctx.canvas.clipped(list, |c| {
            if self.lines.is_empty() {
                c.text(
                    ctx.font,
                    "No output yet.",
                    Vec2::new(list.x + PAD_X, list.y + 4.0),
                    FONT_PX,
                    ctx.theme.muted,
                );
                return;
            }
            for idx in visible_rows(scroll, list.height, self.lines.len()) {
                let line = &self.lines[idx];
                let y = list.y - scroll + idx as f32 * ROW_H;
                let rect = Rect::new(list.x, y, list.width, ROW_H);
                if self.hover_row == Some(idx) {
                    c.fill_rect(rect, ctx.theme.hover);
                }
                let color = if line.is_error || line.stream == OutputStream::Stderr {
                    ctx.theme.danger
                } else if line.stream == OutputStream::System {
                    ctx.theme.muted
                } else {
                    ctx.theme.text
                };
                c.text(
                    ctx.font,
                    &line.text,
                    Vec2::new(rect.x + PAD_X, rect.y + 3.0),
                    FONT_PX,
                    color,
                );
            }
        });
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        let list = Self::list_rect(ctx.bounds);
        let (tabs, right) = self.header_items(ctx.bounds);
        let max_scroll = (self.lines.len() as f32 * ROW_H - list.height).max(0.0);

        match &event.event {
            InputEvent::MouseMotion(pos) => {
                let before = (self.hover_btn, self.hover_row);
                self.hover_btn = tabs.iter().position(|(r, _)| r.contains(*pos)).or_else(|| {
                    right
                        .iter()
                        .position(|(r, _, _)| r.contains(*pos))
                        .map(|j| j + tabs.len())
                });
                if list.contains(*pos) {
                    let scroll = self.scroll_y.clamp(0.0, max_scroll);
                    let idx = ((pos.y - list.y + scroll) / ROW_H).floor() as isize;
                    self.hover_row =
                        (idx >= 0 && (idx as usize) < self.lines.len()).then_some(idx as usize);
                } else {
                    self.hover_row = None;
                }
                if (self.hover_btn, self.hover_row) != before {
                    ctx.redraw();
                }
            }
            InputEvent::Scroll(scroll) if list.contains(event.mouse) => {
                let cur = self.scroll_y.clamp(0.0, max_scroll);
                let delta = scroll.pixels(Vec2::new(list.width, list.height)).y;
                self.scroll_y = (cur - delta).clamp(0.0, max_scroll);
                self.auto_scroll = self.scroll_y >= max_scroll - 2.0;
                ctx.consume();
                ctx.redraw();
            }
            InputEvent::Pointer(ptr)
                if ptr.phase == Phase::Down && ptr.button == MouseButton::Left =>
            {
                let pos = ptr.position;
                if !ctx.bounds.contains(pos) {
                    return;
                }
                ctx.focus();
                ctx.consume();
                if let Some(ti) = tabs.iter().position(|(r, _)| r.contains(pos)) {
                    let id = tabs[ti].1.clone();
                    self.active = id.clone();
                    self.view_actions.push(OutputViewAction::SelectChannel(id));
                    ctx.redraw();
                    return;
                }
                if let Some(ri) = right.iter().position(|(r, _, _)| r.contains(pos)) {
                    match ri {
                        0 => self
                            .view_actions
                            .push(OutputViewAction::ClearChannel(self.active.clone())),
                        1 => {
                            let text = self.active_text();
                            if !text.is_empty() {
                                ctx.copy_text(text);
                            }
                        }
                        2 => {
                            self.auto_scroll = !self.auto_scroll;
                            if self.auto_scroll {
                                self.scroll_y = max_scroll;
                            }
                        }
                        _ => {}
                    }
                    ctx.redraw();
                    return;
                }
                if list.contains(pos) {
                    let scroll = self.scroll_y.clamp(0.0, max_scroll);
                    let idx = ((pos.y - list.y + scroll) / ROW_H).floor() as isize;
                    if idx >= 0 && (idx as usize) < self.lines.len() {
                        let line = &self.lines[idx as usize];
                        if let Some(diag) =
                            extract_problems(&line.text, self.workspace_root.as_deref())
                                .into_iter()
                                .next()
                        {
                            self.app_actions.push(AppAction::OpenFileAt {
                                path: diag.path,
                                line: diag.line,
                                column: diag.column,
                            });
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn cursor(&self, _bounds: Rect, _point: Vec2) -> Option<Cursor> {
        if self.hover_btn.is_some() || self.hover_row.is_some() {
            Some(Cursor::Pointer)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn problems_panel_lists_information_under_its_own_filter() {
        let item = |message: &str, severity| DiagnosticItem {
            length: 0,
            path: PathBuf::from("scripts/go.hor"),
            line: 0,
            column: 0,
            message: message.to_owned(),
            severity,
            source: String::new(),
        };
        let mut panel = ProblemsPanel::new();
        panel.set_diagnostics(vec![
            item("unknown name (R001)", Severity::Error),
            item("unused (T021)", Severity::Warning),
            item("serial par map (P005)", Severity::Warning),
            item("boxed access (P001)", Severity::Info),
        ]);
        assert_eq!(panel.category_counts(), (1, 1, 2));
        assert_eq!(panel.counts(), (1, 2));
        assert_eq!(panel.filtered_items().len(), 4);
        panel.show_perf = false;
        assert_eq!(panel.filtered_items().len(), 2);
    }

    #[test]
    fn the_debug_panel_turns_stops_at_errors_off() {
        use crate::tools::debug::UNCAUGHT;
        let mut tools = Tools::new();
        let mut panel = DebugPanel::new();
        for wanted in [true, false, true] {
            panel.sync_from_tools(&tools);
            let rows = panel.build_rows();
            let is_on = rows.iter().find_map(|row| match row {
                DebugRow::ExceptionFilter { id, on, .. } if id == UNCAUGHT => Some(*on),
                _ => None,
            });
            assert_eq!(is_on, Some(wanted));
            let on = !wanted;
            let ask = vec![DebugViewAction::SetExceptionFilter { id: UNCAUGHT.into(), on }];
            apply_debug_actions(&mut tools, ask, &mut Vec::new());
        }
    }

    /// A game was started by the app, so the debugger alone can't start it again.
    #[test]
    fn restart_and_stop_are_left_to_the_app() {
        let mut out = vec![];
        apply_debug_actions(&mut Tools::new(), vec![DebugViewAction::Restart, DebugViewAction::Stop], &mut out);
        let asked = ["debug.restart", "debug.stop"].map(|id| AppAction::RunCommand(id.to_owned()));
        assert_eq!(out, asked);
    }

    /// The dot is there too.
    #[test]
    fn a_breakpoint_is_listed_at_the_line_that_the_debugger_took() {
        let mut spot = BreakpointSpec::new(PathBuf::from("scripts/go.hor"), 59);
        spot.bound_line = 60;
        let label = |spot: &BreakpointSpec| {
            let mut panel = DebugPanel::new();
            panel.breakpoints = vec![spot.clone()];
            let rows = panel.build_rows().into_iter();
            let mut labels = rows.filter_map(|row| if let DebugRow::Breakpoint { label, .. } = row { Some(label) } else { None });
            labels.next().expect("its row")
        };
        assert_eq!(label(&spot), "go.hor:60");
        spot.verified = true;
        assert_eq!(label(&spot), "go.hor:61");
    }

    /// Grey is a breakpoint that the debugger couldn't place, in the list like in the gutter.
    #[test]
    fn a_breakpoint_without_an_answer_yet_is_listed_as_one_that_works() {
        let mut spot = BreakpointSpec::new(PathBuf::from("scripts/go.hor"), 59);
        let works = |spot: &BreakpointSpec| {
            let mut panel = DebugPanel::new();
            panel.breakpoints = vec![spot.clone()];
            let row = panel.build_rows().into_iter().find_map(|row| match row {
                DebugRow::Breakpoint { verified, .. } => Some(verified),
                _ => None,
            });
            row.expect("its row")
        };
        assert!(works(&spot));
        spot.adapter_id = Some(3);
        assert!(!works(&spot));
        spot.verified = true;
        assert!(works(&spot));
    }

    /// A running game takes a script when it is saved, so there is nothing to fix and resume.
    #[test]
    fn a_mistake_in_a_game_offers_only_what_a_game_can_do() {
        let first = |is_game: bool| {
            let mut panel = DebugPanel::new();
            panel.state = Some(DapState::Stopped);
            (panel.is_hidl, panel.is_game) = (true, is_game);
            panel.trap = Some("Division by zero".into());
            let row = panel.build_rows().iter().position(|row| matches!(row, DebugRow::TrapActions)).expect("the buttons");
            let bounds = Rect::new(0.0, 0.0, 400.0, 600.0);
            let tree = panel.tree_rect(bounds);
            let line = Rect::new(tree.x, tree.y + row as f32 * ROW_H, tree.width, ROW_H);
            let mut ctx = EventCtx::new(bounds, bounds, true, true, false, true, Font::ui());
            let position = segments(line, trap_buttons(is_game).len())[0].center();
            let pointer = horizon_input::Pointer::mouse(Phase::Down, position, MouseButton::Left);
            let event = InputEvent::Pointer(pointer);
            let event = Event { time: 0.0, event, modifiers: Default::default(), mouse: position };
            horizon_ui::Widget::event(&mut panel, &mut ctx, &event);
            (panel.drain_actions(), panel.editing.is_some())
        };
        assert_eq!(first(false), (vec![DebugViewAction::FixAndResume], false));
        assert_eq!(first(true), (vec![], true), "the first one asks for the value to go on with");
    }

    /// The message of a fault is what somebody stopped for, so all of it is there in a narrow panel, and the buttons
    /// under it are met where they are painted.
    #[test]
    fn the_message_of_a_fault_is_broken_into_lines() {
        let mut panel = DebugPanel::new();
        panel.state = Some(DapState::Stopped);
        panel.is_hidl = true;
        let message = "Index 13 is out of bounds for a list of length 3, and the list was made in Coin.fixed_tick";
        panel.trap = Some(message.into());
        let font = Font::ui();
        let lines = |panel: &DebugPanel, width: f32| {
            panel.wrap_trap(&font, width);
            let rows = panel.build_rows().into_iter();
            rows.filter_map(|row| if let DebugRow::Trap { text } = row { Some(text) } else { None }).collect::<Vec<_>>()
        };
        for width in [240.0, 320.0, 2000.0] {
            let lines = lines(&panel, width);
            assert_eq!(lines.join(" "), message);
            assert_eq!(lines.len() == 1, width == 2000.0);
            assert!(lines.iter().all(|line| font.measure(line, FONT_PX).x <= width - TRAP_X - PAD_X));
        }
        panel.trap = Some("word ".repeat(400).trim().into());
        let lines = lines(&panel, 240.0);
        assert!(lines.len() == TRAP_LINES && lines[TRAP_LINES - 1].ends_with('\u{2026}'));
    }

    /// While a game stands still nothing else asks for a picture, and what a row offers would never be seen.
    #[test]
    fn the_row_under_the_pointer_is_drawn_again() {
        let mut panel = DebugPanel::new();
        panel.sync_from_tools(&Tools::new());
        let bounds = Rect::new(0.0, 0.0, 400.0, 600.0);
        let row = panel.tree_rect(bounds).min() + Vec2::new(20.0, ROW_H * 0.5);
        let asks = |panel: DebugPanel, at: Vec2| {
            let mut ui = horizon_ui::Ui::new();
            let id = ui.add(panel);
            ui.style_mut(id).unwrap().size = bounds.size();
            let mut input = horizon_input::InputState::default();
            ui.update(&input, bounds, 0.0);
            ui.draw(&mut Canvas::new(), 1.0);
            let before = ui.needs_redraw();
            input.push(InputEvent::moved(at));
            ui.update(&input, bounds, 0.0);
            let shown = ui.get::<DebugPanel>(id).unwrap().hover_row;
            (before, ui.needs_redraw(), shown)
        };
        assert_eq!(asks(panel, row), (false, true, Some(0)));
    }

    #[test]
    fn debug_panel_marks_simulation_and_worker_threads() {
        let mut panel = DebugPanel::new();
        panel.state = Some(DapState::Stopped);
        panel.active_thread_id = 2;
        panel.threads = vec![
            DapThread {
                id: 1,
                name: "Simulation".into(),
            },
            DapThread {
                id: 2,
                name: "Worker #1".into(),
            },
            DapThread {
                id: 3,
                name: "main".into(),
            },
        ];
        panel.frames = vec![DapFrame {
            id: 10,
            name: "generate_chunk".into(),
            file: Some("scripts/WorldGen.hor".into()),
            line: 14,
            column: 0,
            source: None,
            instruction_pointer_reference: None,
        }];
        let rows = panel.build_rows();
        let thread_rows: Vec<(i32, &str, bool, Option<&str>)> = rows
            .iter()
            .filter_map(|row| match row {
                DebugRow::Thread {
                    id,
                    name,
                    active,
                    badge,
                } => Some((*id, name.as_str(), *active, *badge)),
                _ => None,
            })
            .collect();
        assert_eq!(
            thread_rows,
            vec![
                (1, "Simulation", false, Some("SIM")),
                (2, "Worker #1", true, Some("WRK")),
                (3, "main", false, None)
            ]
        );
        let call_stack_badge = rows.iter().find_map(|row| match row {
            DebugRow::SectionHeader {
                section: DebugSection::CallStack,
                badge,
                ..
            } => Some(badge.as_str()),
            _ => None,
        });
        assert_eq!(call_stack_badge, Some("1 · Worker #1"));
    }
}
