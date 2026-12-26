//! What a running program paints over the code on screen: the execution heat of the lines and the
//! values of the paused frame's variables.
//!
//! The heat comes from the HIDL debug adapter while it is paused, or from a game that runs in the
//! Engine workspace. The values come from the scopes of the selected frame.
//! [`super::super::HexApp::tools_sync_active_editor_gutter`] puts both on the editor.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use glam::Vec2;
use horizon_core::Rect;
use horizon_text::TextPosition;
use horizon_ui::editor::CodeEditor;
use horizon_ui::{InlineLineValue, LineHeat, Ui};

use crate::bridge::AppAction;
use crate::testing::FileTestMark;
use crate::tools::debug::{
    FunctionCost, debug_source_identity, function_costs, is_unset, same_debug_source,
};
use crate::tools::debug_ui::{CausalAction, CausalLayer, TestDot, ValueZone};
use crate::vcs::line_diff;

/// How far above the paused line a variable is looked for.
const MOST_LINES_ABOVE: usize = 400;
/// The longest value shown beside the code, in characters.
const MOST_VALUE_CHARS: usize = 48;
/// The most files of a running game whose heat is kept.
const MOST_GAME_FILES: usize = 256;

/// The heatmap request that is current. An answer to any other one is about another file or step.
#[derive(Debug, Default)]
pub(in crate::app) struct HeatRequest {
    /// The file, the number of the stop and the step the last request was about.
    asked: Option<(PathBuf, u64, Option<u64>)>,
    id: Option<i64>,
    /// Counts the stops, so that stopping at the same step again asks again.
    stops: u64,
}

impl HeatRequest {
    /// The session stopped or was moved to another step.
    pub(super) fn note_stop(&mut self) {
        self.stops += 1;
    }

    /// Whether `id` is the request that is waited for. It is no longer waited for afterwards.
    pub(super) fn take(&mut self, id: i64) -> bool {
        let ours = self.id == Some(id);
        if ours {
            self.id = None;
        }
        ours
    }
}

/// What stands between two values written on the same line.
const VALUE_SEPARATOR: &str = "  \u{b7}  ";
/// The most values the editor writes on one line.
const VALUES_PER_LINE: usize = 3;
/// How long function costs stand before they are counted again, in milliseconds.
const COSTS_EVERY_MS: u64 = 1000;

/// What has to stay the same for the places of the values beside the code to stay the same.
#[derive(Debug, Clone, Copy, PartialEq)]
struct PlacesKey {
    tab: u64,
    bounds: Rect,
    scroll: Vec2,
    version: u64,
    font_size: f32,
    values: u64,
}

/// What the debugger and the tests have to show beside the code, kept between frames so that a
/// frame where nothing changed costs nothing.
#[derive(Debug, Default)]
pub(in crate::app) struct Evidence {
    /// The values of the paused frame, as they are written beside the code.
    live: Vec<InlineLineValue>,
    /// What each function cost, beside its header.
    costs: Vec<InlineLineValue>,
    costs_path: Option<PathBuf>,
    costs_at_ms: u64,
    /// The failures of the file's tests.
    tests: Vec<InlineLineValue>,
    marks: Vec<FileTestMark>,
    /// The file, test revision and text version the marks were made for.
    tests_seen: Option<(PathBuf, u64, u64)>,
    /// One of the lists above changed and the editor has not been told.
    stale: bool,
    /// Counts the changes of the lists.
    changes: u64,
    /// The debugger and pin revisions the causal layer was last given.
    causal_seen: Option<(u64, u64)>,
    places_seen: Option<PlacesKey>,
    /// The layer is on screen.
    shown: bool,
    /// The function `Next Hot Spot` went to last, by its place in the ranking.
    hot: Option<usize>,
}

/// What the variables of the paused program were, to mark the ones that changed.
#[derive(Debug, Default)]
pub(in crate::app) struct LiveValues {
    /// The file, frame and permission the values on screen were made for.
    seen: Option<(PathBuf, usize, bool)>,
    /// Values by `function/variable`: at the stops before this one, and at this one.
    previous: HashMap<String, String>,
    current: HashMap<String, String>,
}

impl LiveValues {
    pub(super) fn note_stop(&mut self) {
        self.previous.extend(self.current.drain());
    }

    pub(super) fn reset(&mut self) {
        self.previous.clear();
        self.current.clear();
        self.seen = None;
    }
}

/// The line heat a running program reported, the game's or the debugger's, by
/// [`debug_source_identity`] of the script.
#[derive(Debug, Default)]
pub(in crate::app) struct FileHeat {
    files: HashMap<PathBuf, ScriptHeat>,
}

/// One script's counts, kept on their lines while the buffer is edited.
#[derive(Debug, Default)]
struct ScriptHeat {
    /// The script as the game has it, which is what its line numbers count.
    ran: Vec<String>,
    /// Where each line of `ran` is in the buffer now, `None` for one that was changed or taken
    /// out. Empty while the buffer matches `ran`.
    moved: Vec<Option<usize>>,
    /// As the game reported them.
    rows: Vec<LineHeat>,
    /// `rows` on the buffer's lines.
    shown: Vec<LineHeat>,
}

impl ScriptHeat {
    fn place(&mut self) {
        let moved = &self.moved;
        self.shown.clear();
        self.shown.extend(self.rows.iter().filter_map(|row| {
            if moved.is_empty() {
                return Some(*row);
            }
            let line = moved.get(row.line).copied().flatten()?;
            Some(LineHeat { line, ..*row })
        }));
    }

    fn follow(&mut self, buffer: &[String]) {
        self.moved = moved_lines(&self.ran, buffer);
        self.place();
    }
}

/// Where each line of `from` is in `to`. Empty when the two are the same.
fn moved_lines(from: &[String], to: &[String]) -> Vec<Option<usize>> {
    if from == to {
        return Vec::new();
    }
    let hunks = line_diff::diff(&line_diff::as_strs(from), &line_diff::as_strs(to));
    let mut hunks = hunks.iter().peekable();
    let mut moved = Vec::with_capacity(from.len());
    let mut new = 0;
    while moved.len() < from.len() {
        if let Some(hunk) = hunks.next_if(|hunk| hunk.old_start == moved.len()) {
            moved.extend(std::iter::repeat_n(None, hunk.old_count));
            new = hunk.new_start + hunk.new_count;
        } else {
            moved.push(Some(new));
            new += 1;
        }
    }
    moved
}

impl FileHeat {
    pub(super) fn of(&self, path: &Path) -> Option<&Vec<LineHeat>> {
        if self.files.is_empty() {
            return None;
        }
        self.files
            .get(&debug_source_identity(path))
            .map(|script| &script.shown)
    }

    /// Takes the counts of one script. `script` gives its text as the program has it, the first
    /// time the program speaks of it.
    fn take(&mut self, path: &Path, rows: Vec<LineHeat>, script: impl FnOnce() -> ScriptHeat) {
        let kept = self
            .files
            .entry(debug_source_identity(path))
            .or_insert_with(script);
        kept.rows = rows;
        kept.place();
    }

    /// Whether any script has counts.
    pub(super) fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// The buffer of `path` changed. Returns whether it has counts to move.
    pub(super) fn follow(&mut self, path: &Path, buffer: &[String]) -> bool {
        if self.files.is_empty() {
            return false;
        }
        match self.files.get_mut(&debug_source_identity(path)) {
            Some(script) => {
                script.follow(buffer);
                true
            }
            None => false,
        }
    }

    /// The program now has `text` for `path`, so what it reports next counts those lines.
    pub(in crate::app) fn reloaded(&mut self, path: &Path, text: &str) {
        if self.files.is_empty() {
            return;
        }
        if let Some(script) = self.files.get_mut(&debug_source_identity(path)) {
            let text = line_diff::lines(text);
            // Until the program counts anew, its last counts stand on the same lines of the new text.
            script.moved = moved_lines(&script.ran, &text);
            script.place();
            script.rows.clone_from(&script.shown);
            script.ran = text;
            script.moved.clear();
        }
    }
}

fn is_hor(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("hor"))
}

/// Whether `name` appears in the code of `line` as a whole identifier. Line comments don't count.
fn mentions(line: &str, name: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    let code = line.split("//").next().unwrap_or(line);
    let word = |c: char| c.is_alphanumeric() || c == '_';
    code.match_indices(name).any(|(at, _)| {
        let before = code[..at].chars().next_back();
        let after = code[at + name.len()..].chars().next();
        !before.is_some_and(word) && !after.is_some_and(word)
    })
}

/// Whether `line` opens a function, so that nothing above it is in the paused frame.
fn opens_function(line: &str) -> bool {
    line.split_whitespace()
        .take(4)
        .any(|token| matches!(token, "func" | "fn" | "def" | "function"))
}

/// The line each name is shown on: the nearest one at or above `paused_at` that mentions it, down
/// from the head of its function. `None` for a name that is not found.
fn lines_of_names(lines: &[String], paused_at: usize, names: &[&str]) -> Vec<Option<usize>> {
    let mut found = vec![None; names.len()];
    if lines.is_empty() {
        return found;
    }
    let last = paused_at.min(lines.len() - 1);
    let mut left = names.len();
    for at in (last.saturating_sub(MOST_LINES_ABOVE)..=last).rev() {
        for (slot, name) in found.iter_mut().zip(names) {
            if slot.is_none() && mentions(&lines[at], name) {
                *slot = Some(at);
                left -= 1;
            }
        }
        if left == 0 || opens_function(&lines[at]) {
            break;
        }
    }
    found
}

/// `name = value` on one line, cut to a length that leaves room for the next one.
fn value_text(name: &str, value: &str) -> String {
    let flat = value.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= MOST_VALUE_CHARS {
        return format!("{name} = {flat}");
    }
    let cut: String = flat.chars().take(MOST_VALUE_CHARS - 1).collect();
    format!("{name} = {cut}\u{2026}")
}

impl super::super::HexApp {
    /// Brings the heat and the values up to date with the session, the selected frame and the
    /// file on screen. Call every frame. `changed` says that the debugger reported something.
    pub(super) fn tools_refresh_debug_overlays(&mut self, changed: bool) {
        self.tools_request_heat();
        self.tools_refresh_live_values(changed);
        self.tools_refresh_costs();
        self.tools_refresh_test_marks();
        self.tools_compose_line_values();
        self.tools_sync_causal_layer();
    }

    /// Asks the paused HIDL session for the heat of the file on screen, once for every stop, step
    /// and file. The stopped file comes on screen by itself, so it gets its heat too.
    fn tools_request_heat(&mut self) {
        let debug = &mut self.tools.debug;
        let extras = &mut self.tools_state.extras;
        // Counting it can take the adapter a moment, so only while somebody looks at it. It is asked for as soon as
        // the heat is shown again.
        if !(extras.heatmap.enabled && debug.keeps_time() && debug.is_stopped()) {
            extras.heat_request.asked = None;
            return;
        }
        let Some(active) = self.editor.active_path().filter(|path| is_hor(path)) else {
            return;
        };
        let up_to = debug.is_rewound().then_some(debug.timeline_view().step);
        let stops = extras.heat_request.stops;
        if extras
            .heat_request
            .asked
            .as_ref()
            .is_some_and(|(path, stop, step)| path == active && *stop == stops && *step == up_to)
        {
            return;
        }
        extras.heat_request.asked = Some((active.to_path_buf(), stops, up_to));
        if extras.heatmap.path.as_deref() != Some(active) {
            extras.heatmap.path = Some(active.to_path_buf());
            extras.heatmap.dirty = true;
        }
        extras.heat_request.id = debug.request_heatmap(active, up_to);
        debug.request_function_costs(active);
    }

    /// Puts the variables of the selected frame beside the code they come from, and takes them
    /// away as soon as the program runs on.
    fn tools_refresh_live_values(&mut self, changed: bool) {
        let debug = &self.tools.debug;
        let wanted =
            debug.is_stopped() && (!debug.is_hidl() || self.settings.borrow().hidl_live_values);
        let frame = debug.active_frame_index();
        let Some(active) = self.editor.active_path() else {
            return;
        };
        let same = self
            .tools_state
            .extras
            .live_values
            .seen
            .as_ref()
            .is_some_and(|(path, index, was)| path == active && *index == frame && *was == wanted);
        if same && !changed {
            return;
        }
        let active = active.to_path_buf();
        let values = if wanted {
            self.tools_live_values(&active)
        } else {
            Vec::new()
        };
        let extras = &mut self.tools_state.extras;
        extras.live_values.seen = Some((active, frame, wanted));
        if extras.evidence.live != values {
            extras.evidence.live = values;
            extras.evidence.stale = true;
        }
    }

    /// `f` on the editor of the file on screen, without touching the layout.
    pub(in crate::app) fn tools_read_code<R>(&self, f: impl FnOnce(&Ui, &CodeEditor) -> R) -> Option<R> {
        let tab = self.editor.active_tab()?.id();
        if self.mounted_tab != Some(tab) {
            return None;
        }
        let slot = self.editor_slot?;
        self.read_center_ui(|ui| ui.get::<CodeEditor>(slot).map(|code| f(ui, code)))
            .flatten()
    }

    /// The costs of the functions of `path`: what the adapter counted, else what the line heat
    /// of the debugger or of a running game adds up to.
    fn tools_function_costs(&self, path: &Path) -> Vec<FunctionCost> {
        if let Some(rows) = self.tools.debug.function_costs_of(path) {
            return rows.to_vec();
        }
        let extras = &self.tools_state.extras;
        let hits = extras.line_heat(path);
        let Some(hits) = hits else {
            return Vec::new();
        };
        self.tools_read_code(|_, code| function_costs(code.document().lines(), hits))
            .unwrap_or_default()
    }

    /// Counts the costs again, at most once a second, while the heatmap is on.
    fn tools_refresh_costs(&mut self) {
        let active = self
            .editor
            .active_path()
            .filter(|path| is_hor(path) && self.tools_state.extras.heatmap.enabled);
        let evidence = &self.tools_state.extras.evidence;
        let Some(active) = active else {
            if !evidence.costs.is_empty() {
                let evidence = &mut self.tools_state.extras.evidence;
                evidence.costs.clear();
                evidence.costs_path = None;
                evidence.stale = true;
            }
            return;
        };
        let now = self.now_ms();
        if evidence.costs_path.as_deref() == Some(active)
            && now.saturating_sub(evidence.costs_at_ms) < COSTS_EVERY_MS
        {
            return;
        }
        let active = active.to_path_buf();
        let costs: Vec<InlineLineValue> = self
            .tools_function_costs(&active)
            .into_iter()
            .map(|cost| InlineLineValue {
                line: cost.line,
                text: cost.label,
                changed: false,
            })
            .collect();
        let evidence = &mut self.tools_state.extras.evidence;
        evidence.costs_at_ms = now;
        evidence.costs_path = Some(active);
        if evidence.costs != costs {
            evidence.costs = costs;
            evidence.stale = true;
        }
    }

    /// Takes over how the tests of the file on screen came out, when a result or its text
    /// changed.
    fn tools_refresh_test_marks(&mut self) {
        let revision = self.testing_revision();
        let version = self.tools_read_code(|_, code| code.document().version());
        let evidence = &self.tools_state.extras.evidence;
        let (Some(active), Some(version)) = (self.editor.active_path(), version) else {
            return;
        };
        if evidence
            .tests_seen
            .as_ref()
            .is_some_and(|(path, seen, text)| {
                path == active && *seen == revision && *text == version
            })
        {
            return;
        }
        let active = active.to_path_buf();
        let marks = self
            .tools_read_code(|_, code| self.testing_file_marks(&active, code.document().lines()))
            .unwrap_or_default();
        let evidence = &mut self.tools_state.extras.evidence;
        evidence.tests_seen = Some((active, revision, version));
        if evidence.marks == marks {
            return;
        }
        evidence.tests = marks
            .iter()
            .filter(|mark| !mark.passed)
            .map(|mark| InlineLineValue {
                line: mark.line,
                text: format!("\u{d7} {}", mark.summary),
                changed: true,
            })
            .collect();
        evidence.marks = marks;
        evidence.stale = true;
    }

    /// Puts values, costs and failures together for the editor, when one of them changed.
    fn tools_compose_line_values(&mut self) {
        let extras = &mut self.tools_state.extras;
        let evidence = &mut extras.evidence;
        if !evidence.stale {
            return;
        }
        evidence.stale = false;
        evidence.changes += 1;
        let mut all =
            Vec::with_capacity(evidence.live.len() + evidence.costs.len() + evidence.tests.len());
        all.extend_from_slice(&evidence.live);
        all.extend_from_slice(&evidence.costs);
        all.extend_from_slice(&evidence.tests);
        all.sort_by_key(|value| value.line);
        if extras.heatmap.line_values != all {
            extras.heatmap.line_values = all;
            extras.heatmap.dirty = true;
        }
    }

    /// Does what was pressed on the causal layer, then keeps its card, pins and places current.
    fn tools_sync_causal_layer(&mut self) {
        // A new window mounts the bottom pane without the debugger's widgets, and this layer and
        // the history ribbon are among them. Mount them once there is something to show.
        if self.tools_state.panel_ids.causal.is_none()
            && (self.tools.debug.why().is_some()
                || !self.tools.debug.pins().is_empty()
                || !self.tools_state.extras.evidence.marks.is_empty()
                || self.engine_history().is_some())
        {
            self.ensure_bottom_mounted();
        }
        let Some(layer_id) = self.tools_state.panel_ids.causal else {
            return;
        };
        let pressed = self
            .read_center_ui(|ui| {
                ui.get::<CausalLayer>(layer_id)
                    .is_some_and(CausalLayer::has_actions)
            })
            .unwrap_or(false);
        if pressed {
            let actions = self
                .with_center_ui(|ui| {
                    ui.get_mut::<CausalLayer>(layer_id)
                        .map(CausalLayer::drain_actions)
                        .unwrap_or_default()
                })
                .unwrap_or_default();
            for action in actions {
                self.tools_causal_action(action);
            }
        }

        let layer_empty = self
            .read_center_ui(|ui| {
                ui.get::<CausalLayer>(layer_id)
                    .is_none_or(CausalLayer::is_empty)
            })
            .unwrap_or(true);
        let debug = &self.tools.debug;
        let seen = (debug.view_revision(), debug.pins().revision());
        let nothing_to_say = debug.why().is_none() && debug.pins().is_empty();
        if self.tools_state.extras.evidence.causal_seen != Some(seen)
            && !(nothing_to_say && layer_empty)
        {
            self.tools_state.extras.evidence.causal_seen = Some(seen);
            let Some(wb_id) = self.workbench_host else {
                return;
            };
            if let Some(wb) = self.ui.get_mut::<crate::dock::DockWorkbenchHost>(wb_id)
                && let Some(layer) = wb.ensure_center_ui().get_mut::<CausalLayer>(layer_id)
            {
                layer.sync(&self.tools.debug);
            }
            self.ui.request_redraw();
        }
        self.tools_place_evidence(layer_id);
        let shown = self
            .read_center_ui(|ui| {
                ui.get::<CausalLayer>(layer_id)
                    .is_some_and(|layer| !layer.is_empty())
            })
            .unwrap_or(false);
        if self.tools_state.extras.evidence.shown != shown {
            self.tools_state.extras.evidence.shown = shown;
            self.with_center_ui(|ui| ui.set_visible(layer_id, shown));
            self.ui.request_redraw();
        }
    }

    /// Finds where the values and the test marks are on screen, after the editor scrolled, moved
    /// or changed.
    fn tools_place_evidence(&mut self, layer_id: horizon_ui::WidgetId) {
        let Some(slot) = self.editor_slot else {
            return;
        };
        let tab = self.editor.active_tab().map(|tab| tab.id());
        let changes = self.tools_state.extras.evidence.changes;
        let key = self
            .tools_read_code(|ui, code| {
                ui.bounds(slot).map(|bounds| PlacesKey {
                    tab: tab.map_or(0, |tab| tab.0),
                    bounds,
                    scroll: code.scroll_offset(),
                    version: code.document().version(),
                    font_size: code.font_size(),
                    values: changes,
                })
            })
            .flatten();
        if self.tools_state.extras.evidence.places_seen == key {
            return;
        }
        self.tools_state.extras.evidence.places_seen = key;
        let evidence = &self.tools_state.extras.evidence;
        let (zones, dots) = key
            .and_then(|key| {
                self.tools_read_code(|ui, code| {
                    (
                        value_zones(ui, code, key.bounds, &evidence.live),
                        test_dots(ui, code, key.bounds, &evidence.marks),
                    )
                })
            })
            .unwrap_or_default();
        self.with_center_ui(|ui| {
            if let Some(layer) = ui.get_mut::<CausalLayer>(layer_id) {
                layer.set_zones(zones);
                layer.set_dots(dots);
            }
        });
        self.ui.request_redraw();
    }

    fn tools_causal_action(&mut self, action: CausalAction) {
        match action {
            CausalAction::Ask(name) => {
                if let Err(why_not) = self.tools.debug.ask_why(&name) {
                    self.set_status(why_not, true);
                }
            }
            CausalAction::Earlier => {
                if let Err(why_not) = self.tools.debug.ask_why_before() {
                    self.set_status(why_not, true);
                }
            }
            CausalAction::Jump => self.tools_jump_to_why(),
            CausalAction::Close => self.tools.debug.close_why(),
            CausalAction::Pin(name) => self.tools_pin_value(&name),
            CausalAction::Unpin(name) => {
                self.tools.debug.unpin_value(&name);
            }
            CausalAction::GoTo(position) => {
                if self.tools.debug.timeline_total_steps().is_some() {
                    self.tools.debug.jump_to_step(position);
                } else {
                    self.tools.debug.jump_to_tick(position);
                    self.tools.debug.ribbon_mut().aim_engine(position);
                }
            }
        }
        self.tools_state.debug_panel_dirty = true;
    }

    /// Goes to the statement the open question found, at the moment it ran.
    pub(super) fn tools_jump_to_why(&mut self) {
        match self.tools.debug.jump_to_why_write() {
            Some(location) => self.queue.push(AppAction::OpenFileAt {
                path: location.path,
                line: location.line,
                column: location.column,
            }),
            None => self.set_status("Ask why a value is like this first.", false),
        }
    }

    pub(super) fn tools_pin_value(&mut self, name: &str) {
        if !self.tools.debug.pin_value(name) {
            self.set_status(
                format!("'{name}' is already pinned, or the pins are full."),
                false,
            );
        }
    }

    /// Goes to the next of the functions that ran the most statements, the busiest first.
    pub(super) fn tools_next_hot_spot(&mut self) {
        let Some(path) = self.editor.active_path().map(Path::to_path_buf) else {
            return;
        };
        let mut costs = self.tools_function_costs(&path);
        if costs.is_empty() {
            self.set_status(
                "No costs yet: debug a HIDL program or run a game with the heatmap on.",
                false,
            );
            return;
        }
        costs.sort_by(|a, b| b.statements.cmp(&a.statements).then(a.line.cmp(&b.line)));
        let next = self
            .tools_state
            .extras
            .evidence
            .hot
            .map_or(0, |last| (last + 1) % costs.len())
            .min(costs.len() - 1);
        self.tools_state.extras.evidence.hot = Some(next);
        let cost = &costs[next];
        self.set_status(format!("{}: {}", cost.name, cost.label), false);
        self.queue.push(AppAction::OpenFileAt {
            path,
            line: cost.line,
            column: 0,
        });
    }

    fn tools_live_values(&mut self, active: &Path) -> Vec<InlineLineValue> {
        let debug = &self.tools.debug;
        let Some(location) = debug
            .active_location()
            .filter(|location| same_debug_source(&location.path, active))
        else {
            return Vec::new();
        };
        let function = debug
            .active_frame()
            .map(|frame| frame.name.clone())
            .unwrap_or_default();
        let mut variables: Vec<(String, String)> = Vec::new();
        for scope in debug.scopes() {
            // Only what belongs to the function: the rest has no place in its code
            let kind = scope.name.to_ascii_lowercase();
            if ["global", "module", "static", "register"]
                .iter()
                .any(|word| kind.contains(word))
            {
                continue;
            }
            for variable in debug.cached_variables(scope.reference) {
                // `this` is in most lines of a method and says nothing beside them.
                if variable.name == "this"
                    || is_unset(&variable.value, variable.type_name.as_deref())
                {
                    continue;
                }
                if !variables.iter().any(|(name, _)| *name == variable.name) {
                    variables.push((variable.name.clone(), variable.value.clone()));
                }
            }
        }
        if variables.is_empty() {
            return Vec::new();
        }
        let places = self.read_active_editor(|_, widget| {
            let names: Vec<&str> = variables.iter().map(|(name, _)| name.as_str()).collect();
            lines_of_names(widget.document().lines(), location.line, &names)
        });
        // Reading a tab that was not mounted took the mounted one away
        self.mount_active_editor();
        let Some(places) = places else {
            return Vec::new();
        };
        let live = &mut self.tools_state.extras.live_values;
        let mut shown = Vec::new();
        for ((name, value), line) in variables.into_iter().zip(places) {
            let key = format!("{function}/{name}");
            let changed = live
                .previous
                .get(&key)
                .is_some_and(|before| *before != value);
            if let Some(line) = line {
                shown.push(InlineLineValue {
                    line,
                    text: value_text(&name, &value),
                    changed,
                });
            }
            live.current.insert(key, value);
        }
        shown.sort_by_key(|value| value.line);
        shown
    }

    /// Keeps the line heat a running game reported. The paths are the game's own, relative to
    /// its project folder or absolute.
    pub(in crate::app) fn tools_take_game_heat(&mut self, rows: Vec<(String, LineHeat)>) {
        let root = self.primary_root();
        let mut by_name: HashMap<String, Vec<LineHeat>> = HashMap::new();
        for (path, heat) in rows {
            if by_name.len() < MOST_GAME_FILES || by_name.contains_key(&path) {
                by_name.entry(path).or_default().push(heat);
            }
        }
        let files: HashMap<PathBuf, (String, Vec<LineHeat>)> = by_name
            .into_iter()
            .map(|(name, heat)| {
                let path = PathBuf::from(&name);
                let path = match &root {
                    Some(root) if path.is_relative() => root.join(path),
                    _ => path,
                };
                (debug_source_identity(&path), (name, heat))
            })
            .collect();
        // Nothing at all is a new run, so the texts of the one before go too.
        if files.is_empty() {
            let game = &mut self.tools_state.extras.game_heat;
            if !game.files.is_empty() {
                game.files.clear();
                self.tools_state.extras.heatmap.dirty = true;
            }
            return;
        }
        for (path, (name, _)) in &files {
            if !self.tools_state.extras.game_heat.files.contains_key(path) {
                // Better no counts than some on the wrong lines.
                let Some(text) = self.engine_script_as_run(name, path) else { continue };
                let script = self.tools_script_as_run(path, &text);
                self.tools_state
                    .extras
                    .game_heat
                    .files
                    .insert(path.clone(), script);
            }
        }
        let extras = &mut self.tools_state.extras;
        for (path, script) in &mut extras.game_heat.files {
            let rows = files.get(path).map_or(&[][..], |(_, rows)| rows.as_slice());
            if script.rows != rows {
                script.rows.clear();
                script.rows.extend_from_slice(rows);
                script.place();
                extras.heatmap.dirty = true;
            }
        }
    }

    /// The running game has taken `text` for the script at `path`. Its counts stay with their lines, also in an open
    /// buffer that has been edited since.
    pub(in crate::app) fn tools_game_runs(&mut self, path: &Path, text: &str) {
        if self.tools_state.extras.game_heat.is_empty() {
            return;
        }
        self.tools_state.extras.game_heat.reloaded(path, text);
        if let Some((open, buffer)) = self.documents_edit_snapshot()
            && debug_source_identity(&open) == debug_source_identity(path)
        {
            self.tools_state.extras.game_heat.follow(path, &buffer);
        }
        self.tools_state.extras.heatmap.dirty = true;
    }

    /// The counts of the script at `path`, which the program runs as `text`. An open buffer with edits of its own is
    /// followed from there.
    fn tools_script_as_run(&mut self, path: &Path, text: &str) -> ScriptHeat {
        let mut script = ScriptHeat { ran: line_diff::lines(text), ..ScriptHeat::default() };
        if let Some((open, buffer)) = self.documents_edit_snapshot()
            && debug_source_identity(&open) == path
        {
            script.follow(&buffer);
        }
        script
    }

    /// Keeps the line heat the debugger answered with for `path`. A new session runs the
    /// scripts as they are now, so the counts and texts of the one before go.
    pub(in crate::app) fn tools_take_debug_heat(&mut self, path: &Path, rows: Vec<LineHeat>) {
        let session = self.tools.debug.session_number();
        if self.tools_state.extras.debug_heat_session != session {
            self.tools_state.extras.debug_heat = FileHeat::default();
            self.tools_state.extras.debug_heat_session = session;
        }
        let new = self.tools_state.extras.debug_heat.of(path).is_none();
        let script = new.then(|| {
            let text = std::fs::read_to_string(path).unwrap_or_default();
            self.tools_script_as_run(&debug_source_identity(path), &text)
        });
        self.tools_state
            .extras
            .debug_heat
            .take(path, rows, || script.unwrap_or_default());
        self.tools_state.extras.heatmap.dirty = true;
        self.tools_state.last_gutter_path = None;
    }

    /// `F7`: shows or hides the execution heat of the lines.
    pub(super) fn tools_toggle_heatmap(&mut self) {
        let on = self.tools_state.extras.heatmap.toggle();
        self.tools_state.last_gutter_path = None;
        self.tools_state.debug_panel_dirty = true;
        self.tools_sync_active_editor_gutter();
        let has_heat = !self.tools_state.extras.debug_heat.is_empty()
            || !self.tools_state.extras.game_heat.is_empty();
        self.set_status(
            match (on, has_heat) {
                (true, true) => "Execution heatmap shown",
                (true, false) => {
                    "Execution heatmap on: it fills in when a HIDL program is debugged or a game runs"
                }
                (false, _) => "Execution heatmap hidden",
            },
            false,
        );
    }

    /// What `F7` does other than the preview, which it has in Markdown. While something is debugged and in HIDL it is
    /// the execution heatmap, and in other code the next place of the symbol at the caret.
    pub(in crate::app) fn tools_f7_command(&self) -> Option<&'static str> {
        let path = self.editor.active_path();
        if self.tools_debug_session_active() || path.is_some_and(is_hor) {
            return Some("hidl.toggle_heatmap");
        }
        path.is_some_and(|path| !crate::preview::is_markdown_path(path)).then_some("edit.next_symbol_highlight")
    }
}

/// Where the editor writes the values of the paused frame, so they can be pressed.
fn value_zones(
    ui: &Ui,
    code: &CodeEditor,
    bounds: Rect,
    values: &[InlineLineValue],
) -> Vec<ValueZone> {
    let lines = code.document().lines();
    let px = (code.font_size() - 1.5).max(10.0);
    let height = ui.font.line_height(code.font_size());
    let separator = ui.font.measure(VALUE_SEPARATOR, px).x;
    let mut zones = Vec::new();
    for on_line in values.chunk_by(|a, b| a.line == b.line) {
        let line = on_line[0].line;
        let Some(text) = lines.get(line) else {
            continue;
        };
        let end = TextPosition::new(line, text.len());
        let Some(end) = code.position_screen_pos(bounds, &ui.font, end) else {
            continue;
        };
        if end.y < bounds.y || end.y - height > bounds.bottom() {
            continue;
        }
        let mut x = end.x + 10.0;
        let budget = x + (bounds.right() - x).max(0.0) * 0.4;
        for value in on_line.iter().take(VALUES_PER_LINE) {
            let width = ui.font.measure(&value.text, px).x;
            let Some((name, _)) = value.text.split_once(" = ") else {
                continue;
            };
            if x + width > budget {
                break;
            }
            zones.push(ValueZone {
                rect: Rect::new(x, end.y - height, width, height),
                name: name.to_owned(),
            });
            x += width + separator;
        }
    }
    zones
}

/// The places in the margin of the marks of the tests that ran.
fn test_dots(ui: &Ui, code: &CodeEditor, bounds: Rect, marks: &[FileTestMark]) -> Vec<TestDot> {
    let height = ui.font.line_height(code.font_size());
    marks
        .iter()
        .filter_map(|mark| {
            let at = TextPosition::new(mark.line, 0);
            let at = code.position_screen_pos(bounds, &ui.font, at)?;
            (at.y >= bounds.y + height && at.y <= bounds.bottom()).then_some(TestDot {
                at: Vec2::new(bounds.x + 7.0, at.y - height * 0.5),
                passed: mark.passed,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(code: &str) -> Vec<String> {
        code.lines().map(str::to_owned).collect()
    }

    #[test]
    fn a_pinned_value_shows_its_panel_beside_the_code() {
        let folder = std::env::temp_dir().join(format!("hex-pins-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder");
        let file = folder.join("note.hor");
        std::fs::write(&file, "var coyote = 0;\n").expect("a script");
        let mut app = crate::app::HexApp::new(crate::app::LaunchOptions::default());
        app.session_startup(Some(folder.join("data")), None, None);
        app.build_ui();
        app.open_file_at(file, None, None);
        app.tools_pin_value("coyote");
        app.tools_refresh_debug_overlays(false);
        let layer = app
            .tools_state
            .panel_ids
            .causal
            .expect("the layer is mounted");
        let shown = app
            .read_center_ui(|ui| {
                ui.get::<CausalLayer>(layer)
                    .map(|found| (found.is_empty(), ui.is_visible(layer)))
            })
            .flatten();
        assert_eq!(shown, Some((false, true)));
        std::fs::remove_file(folder.join("note.hor")).expect("own file");
    }

    #[test]
    fn game_counts_move_with_their_lines_and_leave_changed_ones() {
        let lines = |code: &str| code.lines().map(str::to_owned).collect::<Vec<_>>();
        let mut script = ScriptHeat {
            ran: lines("one\ntwo\nthree\nfour"),
            ..ScriptHeat::default()
        };
        script.rows = vec![
            LineHeat::new(0, 1, 0),
            LineHeat::new(1, 2, 0),
            LineHeat::new(3, 4, 0),
        ];
        let at = |script: &ScriptHeat| {
            script
                .shown
                .iter()
                .map(|row| (row.line, row.count))
                .collect::<Vec<_>>()
        };
        script.place();
        assert_eq!(at(&script), [(0, 1), (1, 2), (3, 4)]);

        script.follow(&lines("added\none\ntwo, changed\nthree\nfour"));
        assert_eq!(at(&script), [(1, 1), (4, 4)]);

        script.follow(&lines("one\nfour"));
        assert_eq!(at(&script), [(0, 1), (1, 4)]);

        // Undone, every count is back where it was.
        script.follow(&lines("one\ntwo\nthree\nfour"));
        assert_eq!(at(&script), [(0, 1), (1, 2), (3, 4)]);
    }

    #[test]
    fn a_running_games_counts_survive_an_edit_and_a_save() {
        let folder = std::env::temp_dir().join(format!("hex-heat-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder");
        let file = folder.join("note.hor");
        std::fs::write(&file, "var a = 0;\nvar b = 0;\n").expect("a script");
        let mut app = crate::app::HexApp::new(crate::app::LaunchOptions::default());
        app.session_startup(Some(folder.join("data")), None, None);
        app.build_ui();
        app.open_file_at(file.clone(), None, None);
        let rows = vec![(file.to_string_lossy().into_owned(), LineHeat::new(1, 7, 0))];
        app.tools_take_game_heat(rows.clone());

        app.with_editor(|editor| editor.insert_text("// top\n"));
        let (path, lines) = app.documents_edit_snapshot().expect("the script");
        app.tools_on_document_edited(&path, lines);
        app.tools_on_document_saved(&path, None);
        // The game still runs the old text and says the same again.
        app.tools_take_game_heat(rows);
        let shown = app.tools_state.extras.game_heat.of(&file).expect("kept");
        assert_eq!((shown[0].line, shown[0].count), (2, 7));
        std::fs::remove_file(folder.join("note.hor")).expect("own file");
    }

    #[test]
    fn counts_go_along_when_the_game_takes_a_new_text_and_not_before() {
        let folder = std::env::temp_dir().join(format!("hex-heat-taken-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder");
        let file = folder.join("note.hor");
        std::fs::write(&file, "var a = 0;\nvar b = 0;\n").expect("a script");
        let mut app = crate::app::HexApp::new(crate::app::LaunchOptions::default());
        app.session_startup(Some(folder.join("data")), None, None);
        app.build_ui();
        app.open_file_at(file.clone(), None, None);
        let name = file.to_string_lossy().into_owned();
        let shown = |app: &crate::app::HexApp| {
            let rows = app.tools_state.extras.game_heat.of(&file).expect("counts");
            rows.iter().map(|row| (row.line, row.count)).collect::<Vec<_>>()
        };
        let edited = |app: &mut crate::app::HexApp, text: &str| {
            app.with_editor(|editor| editor.insert_text(text));
            let (path, lines) = app.documents_edit_snapshot().expect("the script");
            app.tools_on_document_edited(&path, lines);
        };
        app.tools_take_game_heat(vec![(name.clone(), LineHeat::new(1, 7, 0))]);
        // Saved, but the game refuses it and goes on counting the lines of the old text.
        edited(&mut app, "// top\n");
        app.tools_on_document_saved(&file, None);
        app.tools_take_game_heat(vec![(name.clone(), LineHeat::new(1, 8, 0))]);
        assert_eq!(shown(&app), [(2, 8)]);
        // Edited on before the game took it.
        edited(&mut app, "// more\n");
        app.tools_game_runs(&file, "// top\nvar a = 0;\nvar b = 0;\n");
        assert_eq!(shown(&app), [(3, 8)], "the last count stays with its line");
        app.tools_take_game_heat(vec![(name, LineHeat::new(2, 9, 0))]);
        assert_eq!(shown(&app), [(3, 9)]);
        std::fs::remove_file(folder.join("note.hor")).expect("own file");
    }

    #[test]
    fn the_debuggers_counts_move_with_their_lines_through_edits_and_a_save() {
        let folder = std::env::temp_dir().join(format!("hex-debug-heat-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder");
        let file = folder.join("paused.hor");
        std::fs::write(&file, "var a = 0;\nvar b = 0;\n").expect("a script");
        let mut app = crate::app::HexApp::new(crate::app::LaunchOptions::default());
        app.session_startup(Some(folder.join("data")), None, None);
        app.build_ui();
        app.open_file_at(file.clone(), None, None);
        let shown = |app: &crate::app::HexApp| {
            app.tools_state
                .extras
                .line_heat(&file)
                .expect("counts")
                .iter()
                .map(|row| (row.line, row.count))
                .collect::<Vec<_>>()
        };
        let edited = |app: &mut crate::app::HexApp| {
            let (path, lines) = app.documents_edit_snapshot().expect("the script");
            app.tools_on_document_edited(&path, lines);
        };
        let answer = vec![LineHeat::new(0, 3, 0), LineHeat::new(1, 7, 0)];
        app.tools_take_debug_heat(&file, answer.clone());
        assert_eq!(shown(&app), [(0, 3), (1, 7)]);

        app.with_editor(|editor| editor.insert_text("// top\n"));
        edited(&mut app);
        assert_eq!(shown(&app), [(1, 3), (2, 7)]);
        app.tools_on_document_saved(&file, None);
        // The program still runs the text it was started with and says the same again.
        app.tools_take_debug_heat(&file, answer);
        assert_eq!(shown(&app), [(1, 3), (2, 7)]);

        app.with_editor(|editor| editor.undo());
        edited(&mut app);
        assert_eq!(shown(&app), [(0, 3), (1, 7)]);
        std::fs::remove_file(folder.join("paused.hor")).expect("own file");
    }

    #[test]
    fn a_value_sits_on_the_nearest_mention_in_its_function() {
        let code = lines(
            "func other(): int {\n    let stride = 1;\n}\n\nfunc main(batch: Batch): int {\n    let stride = 2; // clipped\n    let share = stride;\n    share\n}",
        );
        assert_eq!(
            lines_of_names(&code, 7, &["stride", "batch", "share", "clipped", "other"]),
            [Some(6), Some(4), Some(7), None, None]
        );
        // The paused line can be past the end when the file was edited
        assert_eq!(lines_of_names(&code, 900, &["share"]), [Some(7)]);
        assert_eq!(lines_of_names(&[], 3, &["share"]), [None]);
    }

    #[test]
    fn only_whole_identifiers_count() {
        assert!(mentions("let total = total_steps;", "total"));
        assert!(!mentions("let grand_total = 1;", "total"));
        assert!(!mentions("run(); // total", "total"));
        assert!(mentions("größe + total", "total"));
    }

    #[test]
    fn long_and_multiline_values_stay_on_one_short_line() {
        assert_eq!(value_text("a", "{\n  x: 1\n}"), "a = { x: 1 }");
        let long = value_text("a", &"é".repeat(200));
        assert_eq!(long.chars().count(), "a = ".len() + MOST_VALUE_CHARS);
        assert!(long.ends_with('\u{2026}'));
    }

    #[test]
    fn only_the_current_heat_request_is_taken() {
        let mut request = HeatRequest {
            id: Some(7),
            ..HeatRequest::default()
        };
        assert!(!request.take(6));
        assert!(request.take(7));
        assert!(!request.take(7));
    }
}
