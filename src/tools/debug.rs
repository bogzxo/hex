//! Real DAP debug manager built on `horizon-tooling::DebugSession`.
//!
//! Mirrors C# `Hex.Dawn.HexDebugging` (breakpoints, conditions, hit counts, log points,
//! function breakpoints, exception filters, stepping, threads, call stack, scopes, variables,
//! watch evaluation, modules, disassembly, memory, run-to-cursor, and copy-call-stack).
//!
//! Nothing spawns a debug adapter or target program until the host explicitly calls
//! `launch` or `attach`.

mod kept;
mod values;

pub use kept::KeptStops;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use horizon_text::TextStamp;
use horizon_tooling::{
    AttachOptions, DebugAnswer, DebugBreakpoint, DebugDataBreakpoint, DebugEvaluation, DebugEvent, DebugEventKind,
    DebugEntity, DebugException, DebugFrame, DebugInstructionBreakpoint, DebugModule, DebugScope, DebugSession,
    DebugSource, DebugState, DebugThread, DebugTimeline, DebugVariable, ExceptionFilter,
    HitCondition, HitKind, LaunchOptions, PendingDebugRequest, RunInTerminal, RunInTerminalOutcome, parse_fix, parse_jump,
    parse_timeline,
};
use horizon_tooling::dap_session::{CODELLDB, PYTHON};
use horizon_ui::editor::{BreakpointMark, CodeEditor};
use serde::{Deserialize, Serialize};

use crate::bridge::{AppAction, DocumentLocation};
use crate::tools::catalog::{DebugAdapterSpec, ServerCatalog};
use crate::tools::debug_console::{ConsoleCommand, DebugConsole, console_help, parse_console_line};
use crate::tools::programs::Started;
use crate::tools::ribbon::{MarkKind, Pins, TimeRibbon};
use crate::tools::timeline::TimelineView;

/// File identity for DAP paths, which can arrive under a symlink or junction alias. It is also what an editor opens, so it
/// is written as people write it, without the `\\?\` of Windows that no folder of a project begins with.
pub(crate) fn debug_source_identity(path: &Path) -> PathBuf {
    dunce::canonicalize(path).unwrap_or_else(|_| {
        let mut normalized = PathBuf::new();
        for part in path.components() {
            match part {
                Component::CurDir => {}
                Component::ParentDir => {
                    if matches!(
                        normalized.components().next_back(),
                        Some(Component::Normal(_))
                    ) {
                        normalized.pop();
                    } else if !normalized.has_root() {
                        normalized.push(part.as_os_str());
                    }
                }
                _ => normalized.push(part.as_os_str()),
            }
        }
        normalized
    })
}

pub(crate) fn same_debug_source(left: &Path, right: &Path) -> bool {
    left == right || debug_source_identity(left) == debug_source_identity(right)
}

/// Returns true when a DAP thread name represents an off-thread worker pool lane rather than the
/// main simulation thread.
pub(crate) fn is_worker_thread_name(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    lower.contains("worker")
        || lower.starts_with("pool")
        || lower.contains("thread func")
        || lower.starts_with("job ")
        || lower.starts_with("job#")
}

/// The name of a thread as the panel shows it. CodeLLDB puts its own number and that of the system in front of it, and
/// a thread that was given no name has nothing else.
pub(crate) fn thread_label(name: &str, id: i32) -> String {
    let own = name.trim();
    let (system, own) = match own.split_once(": tid=") {
        Some((number, rest)) if number.bytes().all(|b| b.is_ascii_digit()) => {
            let (system, own) = rest.split_once(' ').unwrap_or((rest, ""));
            (Some(system), own.trim().trim_matches('"'))
        }
        _ => (None, own),
    };
    if own.is_empty() || own == "<No name>" {
        return format!("Thread {}", system.map_or_else(|| id.to_string(), str::to_owned));
    }
    own.to_owned()
}

/// What stands beside the switch for a kind of exception. The debuggers name them each in their own way, as "All",
/// "Raised Exceptions" or "C++: on throw".
pub(crate) fn exception_filter_text(label: &str) -> String {
    let lower = label.to_lowercase();
    if label.contains(':') || lower.contains("exception") || lower.contains("error") {
        return label.to_owned();
    }
    let mut letters = label.chars();
    let first: String = letters.next().into_iter().flat_map(char::to_uppercase).collect();
    format!("{first}{} exceptions", letters.as_str())
}

/// The write that gave a value what it holds, as `hidl/lastWrite` reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CausalWrite {
    pub path: PathBuf,
    /// 0-based, as the editor counts.
    pub line: u32,
    pub column: u32,
    /// The code of the statement that wrote, empty when the adapter did not say.
    pub statement: String,
    pub old_value: String,
    pub new_value: String,
    pub step: u64,
    pub tick: Option<u64>,
    /// The step to ask before for the write before this one.
    pub previous_step: Option<u64>,
}

/// What is known about one "why does this have that value?" question.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WhyOutcome {
    Asking,
    Found(CausalWrite),
    NotFound(String),
}

/// The question that is open now. Asking again replaces it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WhyQuery {
    pub name: String,
    pub outcome: WhyOutcome,
    /// The writes that came after this one in the chain: 0 for the latest write.
    pub depth: u32,
    before_step: Option<u64>,
    request: i64,
}

/// Reads the answer of `hidl/lastWrite`, with either set of field names (`oldValue`/`old`,
/// `statementText`/`statement`). `Err` holds the words to show when there is no write.
pub fn parse_causal_write(body: &serde_json::Value) -> Result<CausalWrite, String> {
    let number = |key: &str| body.get(key).and_then(serde_json::Value::as_u64);
    let text = |keys: [&str; 2]| {
        keys.iter()
            .find_map(|key| body.get(*key).filter(|value| !value.is_null()))
            .map(|value| {
                value
                    .as_str()
                    .map_or_else(|| value.to_string(), str::to_owned)
            })
    };
    let no_write = || {
        body.get("reason")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("No write of this value is recorded.")
            .to_owned()
    };
    if body.get("found").and_then(serde_json::Value::as_bool) == Some(false) {
        return Err(no_write());
    }
    let path = body
        .get("path")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(no_write)?;
    // The adapter counts lines from one; line 0 is generated code with no place in the file
    let line = number("line")
        .and_then(|line| line.checked_sub(1))
        .ok_or_else(no_write)?;
    let step = number("step").ok_or_else(no_write)?;
    Ok(CausalWrite {
        path: PathBuf::from(path),
        line: u32::try_from(line).unwrap_or(u32::MAX),
        column: number("column")
            .and_then(|column| column.checked_sub(1))
            .and_then(|column| u32::try_from(column).ok())
            .unwrap_or(0),
        statement: text(["statementText", "statement"]).unwrap_or_default(),
        old_value: text(["oldValue", "old"]).unwrap_or_else(|| "unset".to_owned()),
        new_value: text(["newValue", "new"]).unwrap_or_else(|| "unset".to_owned()),
        step,
        tick: number("tick"),
        previous_step: number("previousStep"),
    })
}

/// A failed HIDL test that is being watched: the debugger runs a harness that is the test file
/// with a `main` added, and every path and line is shown as the test file's own.
#[derive(Debug, Clone)]
struct WatchedTest {
    original: PathBuf,
    harness: PathBuf,
    function: Option<String>,
    command: PathBuf,
    /// The lines of the original file, past which a frame is in the added `main`.
    lines: u32,
    /// Where a frame in the added `main` is shown: the test's own header.
    header: u32,
}

impl WatchedTest {
    fn to_harness<'a>(&'a self, path: &'a Path) -> &'a Path {
        if same_debug_source(path, &self.original) {
            &self.harness
        } else {
            path
        }
    }

    fn show_frames(&self, frames: &mut [DebugFrame]) {
        for frame in frames {
            if frame
                .file
                .as_deref()
                .is_some_and(|file| same_debug_source(Path::new(file), &self.harness))
            {
                frame.file = Some(self.original.to_string_lossy().into_owned());
                if frame.line >= self.lines {
                    frame.line = self.header;
                    frame.column = 0;
                }
            }
        }
    }
}

/// The `test_*` functions of a HIDL source, with their 0-based header lines.
pub fn hidl_test_functions(source: &str) -> Vec<(u32, &str)> {
    source
        .lines()
        .enumerate()
        .filter_map(|(at, line)| {
            let name = function_header(line)?;
            name.starts_with("test_")
                .then_some((u32::try_from(at).ok()?, name))
        })
        .collect()
}

/// The harness of a test file: its own lines unchanged, with a `main` after them that calls the
/// test and faults where it answers `false`. `None` when there is no such test.
pub fn watch_harness(source: &str, function: Option<&str>) -> Option<String> {
    let tests: Vec<&str> = hidl_test_functions(source)
        .into_iter()
        .map(|(_, name)| name)
        .filter(|name| function.is_none_or(|wanted| wanted == *name))
        .collect();
    if tests.is_empty() {
        return None;
    }
    let mut harness = source.replace("func main(", "func hex_watched_main(");
    if !harness.ends_with('\n') {
        harness.push('\n');
    }
    harness.push_str("\nfunc main(): int {\n    var zero = 0;\n");
    for name in tests {
        harness.push_str("    if (!");
        harness.push_str(name);
        harness.push_str("()) { return 1 / zero; }\n");
    }
    harness.push_str("    return 0;\n}\n");
    Some(harness)
}

/// What one function of a file cost, in counts. Time is not measured, so it is never shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FunctionCost {
    pub name: String,
    /// The 0-based line of the function's header.
    pub line: usize,
    pub runs: u64,
    pub allocations: u64,
    /// Statements run inside the function, which is what the hot spots are ranked by.
    pub statements: u64,
    /// The words above the function, laid out once.
    pub label: String,
}

impl FunctionCost {
    fn new(name: String, line: usize, runs: u64, allocations: u64, statements: u64) -> Self {
        let label = match allocations {
            0 => format!("runs {runs}\u{d7}"),
            1 => format!("runs {runs}\u{d7} \u{b7} 1 allocation"),
            more => format!("runs {runs}\u{d7} \u{b7} {more} allocations"),
        };
        Self {
            name,
            line,
            runs,
            allocations,
            statements,
            label,
        }
    }
}

/// A line without the attributes at its start, such as `@scene(scenes.Level, limit: 90s)`.
pub(crate) fn without_attributes(line: &str) -> &str {
    let mut rest = line.trim_start();
    while let Some(attribute) = rest.strip_prefix('@') {
        let name = attribute.trim_start_matches(|c: char| c.is_alphanumeric() || matches!(c, '_' | '.'));
        rest = match name.strip_prefix('(').map(|inside| inside.split_once(')')) {
            Some(Some((_, after))) => after.trim_start(),
            // It goes on in the next line.
            Some(None) => "",
            None => name.trim_start(),
        };
    }
    rest
}

/// The name a line declares a function with, `None` for any other line.
pub(crate) fn function_header(line: &str) -> Option<&str> {
    let mut words = without_attributes(line)
        .split(|c: char| c.is_whitespace() || c == '(' || c == '<')
        .filter(|word| !word.is_empty())
        .skip_while(|word| matches!(*word, "pub" | "private" | "export" | "async" | "once" | "static" | "extern"));
    matches!(words.next(), Some("func" | "fn" | "def" | "function"))
        .then(|| words.next())
        .flatten()
}

/// Adds up the line counts of a file by function. A function runs from its header to the next
/// one. Its runs are the count of its first statement that ran.
pub fn function_costs(lines: &[String], heat: &[horizon_ui::LineHeat]) -> Vec<FunctionCost> {
    if heat.is_empty() {
        return Vec::new();
    }
    let headers: Vec<(usize, &str)> = lines
        .iter()
        .enumerate()
        .filter_map(|(at, line)| function_header(line).map(|name| (at, name)))
        .collect();
    let mut sorted: Vec<&horizon_ui::LineHeat> = heat.iter().collect();
    sorted.sort_by_key(|row| row.line);
    headers
        .iter()
        .enumerate()
        .filter_map(|(index, &(line, name))| {
            let end = headers
                .get(index + 1)
                .map_or(lines.len(), |&(next, _)| next);
            let from = sorted.partition_point(|row| row.line <= line);
            let body = sorted[from..].iter().take_while(|row| row.line < end);
            let (mut runs, mut allocations, mut statements) = (0, 0u64, 0u64);
            for row in body {
                if runs == 0 {
                    runs = row.count;
                }
                allocations = allocations.saturating_add(row.allocations);
                statements = statements.saturating_add(row.count);
            }
            (runs > 0 || allocations > 0)
                .then(|| FunctionCost::new(name.to_owned(), line, runs, allocations, statements))
        })
        .collect()
}

/// What the HIDL adapter gives as the value of a variable that has none yet.
const UNSET: &str = "not set yet";

/// Whether a variable or watch has no value yet, so that its text is a remark and not a value.
pub fn is_unset(value: &str, type_name: Option<&str>) -> bool {
    value == UNSET && type_name.is_none_or(str::is_empty)
}

/// What the panels write for a value, `not set` for a variable without one.
pub fn shown_value<'a>(value: &'a str, type_name: Option<&str>) -> &'a str {
    if is_unset(value, type_name) { "not set" } else { value }
}

/// How far behind the start of `name =` the value goes. A space at the end of a text has no width of its own.
pub fn value_offset(font: &horizon_graphics::Font, size: f32, name: &str) -> f32 {
    let width = |text: &str| font.measure(text, size).x;
    width(name) + width("= =") - width("==")
}

/// Whether a step overtook the request, so there is no answer and nothing went wrong.
fn overtaken(answer: &DebugAnswer) -> bool {
    matches!(answer, DebugAnswer::Failed(message) if message == "cancelled")
}

/// Reads the answer of `hidl/functionCosts`:
/// `{ "functions": [{ "name", "line", "runs"|"calls", "allocations", "statements"|"total" }] }`.
pub fn parse_function_costs(body: &serde_json::Value) -> Vec<FunctionCost> {
    let Some(rows) = body.get("functions").and_then(serde_json::Value::as_array) else {
        return Vec::new();
    };
    rows.iter()
        .filter_map(|row| {
            let number = |keys: [&str; 2]| {
                keys.iter()
                    .find_map(|key| row.get(*key)?.as_u64())
                    .unwrap_or(0)
            };
            let name = row.get("name")?.as_str()?;
            let line = usize::try_from(row.get("line")?.as_u64()?)
                .ok()?
                .checked_sub(1)?;
            Some(FunctionCost::new(
                name.to_owned(),
                line,
                number(["runs", "calls"]),
                number(["allocations", "allocs"]),
                number(["statements", "total"]),
            ))
        })
        .collect()
}

/// Persisted breakpoint entry (0-based line) kept independent of live debug sessions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BreakpointSpec {
    pub path: PathBuf,
    pub line: u32,
    pub enabled: bool,
    pub condition: Option<String>,
    pub log_message: Option<String>,
    /// Not serialized as raw enum from `horizon-tooling`; stored separately on active session.
    #[serde(skip)]
    pub hit_condition: Option<HitCondition>,
    pub verified: bool,
    pub bound_line: u32,
    pub adapter_id: Option<i32>,
    pub message: Option<String>,
    pub hits: u32,
    /// What the line says, without the space around it. `None` until a document was seen that has it.
    pub text: Option<String>,
}

impl BreakpointSpec {
    pub fn new(path: PathBuf, line: u32) -> Self {
        Self {
            path,
            line,
            enabled: true,
            condition: None,
            log_message: None,
            hit_condition: None,
            verified: false,
            bound_line: line,
            adapter_id: None,
            message: None,
            hits: 0,
            text: None,
        }
    }

    /// The line it is drawn at, which is the one the debugger chose when there is no code at its own.
    pub fn shown_line(&self) -> u32 {
        if self.verified { self.bound_line } else { self.line }
    }

    /// Whether somebody who points at `line` means this one.
    fn is_at(&self, line: u32) -> bool {
        self.line == line || self.shown_line() == line
    }

    pub fn to_dap(&self) -> DebugBreakpoint {
        DebugBreakpoint {
            line: self.line,
            condition: self.condition.clone(),
            hits: self.hit_condition.clone(),
            log_message: self.log_message.clone(),
        }
    }

    /// Converts this breakpoint into a `horizon_ui::editor::BreakpointMark` for the code gutter.
    pub fn gutter_mark(&self) -> BreakpointMark {
        let mut mark = BreakpointMark::PLAIN;
        if self.condition.is_some() || self.hit_condition.is_some() {
            mark = mark | BreakpointMark::CONDITIONAL;
        }
        if self.log_message.is_some() {
            mark = mark | BreakpointMark::LOG;
        }
        if !self.enabled {
            mark = mark | BreakpointMark::DISABLED;
        } else if self.adapter_id.is_some() && !self.verified {
            mark = mark | BreakpointMark::UNBOUND;
        }
        mark
    }
}

/// One watch expression tracked across stop events.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchEntry {
    pub expression: String,
    pub value: Option<String>,
    pub type_name: Option<String>,
    pub error: Option<String>,
    pub variable_ref: i32,
}

/// Launch configuration for restarting or starting a DAP session.
#[derive(Debug, Clone)]
pub struct DebugLaunchConfig {
    pub adapter: DebugAdapterSpec,
    pub options: LaunchOptions,
    pub terminate_on_stop: bool,
}

/// The value under the mouse.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Look {
    pub expression: String,
    id: i64,
    pub answer: LookAnswer,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LookAnswer {
    Asked,
    Is(DebugVariable),
    /// The debugger doesn't know it.
    Unknown,
}

/// Kind of in-flight DAP request tracked by [`DebugManager`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DebugRequestKind {
    Threads,
    SelectThread(i32),
    Scopes(i32),
    Variables(i32),
    Evaluate {
        expression: String,
        watch_index: Option<usize>,
    },
    Console(String),
    /// What the value under the mouse is.
    Look,
    SetVariable,
    /// Whether the debugger can stop when a value of this name changes.
    AskOfChanges(String),
    /// It was told to, or not to any more.
    StopAtChanges,
    SetExpression,
    Modules,
    Source,
    Disassemble,
    Memory,
    GotoTargets,
    Goto,
    RunTo,
    /// `hidl/timeline`.
    Timeline,
    /// `hidl/jumpToTick` to this tick.
    JumpToTick(u64),
    JumpToStep(u64),
    /// `hidl/fixAndResume` with the module at this path.
    FixAndResume(PathBuf),
    /// `hidl/patch` with this expression.
    PatchFault(String),
    /// `hidl/abandon`.
    AbandonEntry,
    /// Any other `hidl/*` request of the adapter's.
    Extension(String),
}

/// What `hidl/fixAndResume` did, for the panel and the console.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FixReport {
    pub path: PathBuf,
    /// The adapter queued the fix for its host, which restores the world and runs the tick again
    /// at its next boundary; otherwise the entry was re-run at once.
    pub pending: bool,
    pub migrated: Option<u64>,
    pub retained: Option<u64>,
}

/// Why a fix was not made, with what the adapter said (a module that does not compile).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FixFailure {
    pub path: PathBuf,
    pub message: String,
}

/// A hit count as VS Code writes it: `5` (exactly the fifth), `>=5` (the fifth and every one after),
/// `>5`, `%5` (every fifth). Empty text is no hit count.
pub fn parse_hit_condition(text: &str) -> Result<Option<HitCondition>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let (kind, digits) = if let Some(rest) = text.strip_prefix(">=") {
        (HitKind::AtLeast, rest)
    } else if let Some(rest) = text.strip_prefix('>') {
        // "> 5" is the sixth hit and every one after
        let count = rest
            .trim()
            .parse::<u32>()
            .map_err(|_| format!("'{text}' is not a hit count (5, >=5 or %5)"))?;
        return Ok(Some(HitCondition {
            kind: HitKind::AtLeast,
            count: count.saturating_add(1),
        }));
    } else if let Some(rest) = text.strip_prefix("==").or_else(|| text.strip_prefix('=')) {
        (HitKind::Equal, rest)
    } else if let Some(rest) = text.strip_prefix('%') {
        (HitKind::MultipleOf, rest)
    } else {
        (HitKind::Equal, text)
    };
    match digits.trim().parse::<u32>() {
        Ok(count) if count > 0 => Ok(Some(HitCondition { kind, count })),
        _ => Err(format!("'{text}' is not a hit count (5, >=5 or %5)")),
    }
}

/// Completed DAP reply ready for the host UI.
#[derive(Debug, Clone)]
pub struct DebugCompleted {
    pub id: i64,
    pub kind: DebugRequestKind,
    pub answer: DebugAnswer,
}

/// Typed events emitted by [`DebugManager::poll`].
#[derive(Debug, Clone)]
pub enum DebugManagerEvent {
    SessionEvent(DebugEvent),
    Response(DebugCompleted),
    BreakpointsUpdated(PathBuf),
    Output { category: String, text: String },
    /// The debugged program wants a terminal. [`DebugManager::answer_terminal`] says whether it got one.
    WantsTerminal(i64, RunInTerminal),
    Failed(String),
}

struct InFlightDebug {
    kind: DebugRequestKind,
    pending: PendingDebugRequest,
}

/// Host-callable DAP coordinator. Cheap and side-effect-free when constructed via `Default`.
pub struct DebugManager {
    session: Option<Arc<DebugSession>>,
    last_launch: Option<DebugLaunchConfig>,
    /// Counts the sessions started, to tell what one reported from the next one's.
    sessions: u64,
    breakpoints: BTreeMap<PathBuf, Vec<BreakpointSpec>>,
    /// The text of each file that its breakpoints were last moved along with.
    followed: HashMap<PathBuf, TextStamp>,
    /// Something that is kept for the project changed and isn't written down yet.
    stops_changed: bool,
    function_breakpoints: Vec<String>,
    /// The filters of the last session, to be chosen from before the next one. Before the first
    /// one those of HIDL are known.
    exception_filters: Vec<ExceptionFilter>,
    /// Which of them somebody turned on or off, by id. The others are as the debugger has them.
    exception_choice: BTreeMap<String, bool>,
    watches: Vec<WatchEntry>,
    threads: Vec<DebugThread>,
    frames: Vec<DebugFrame>,
    scopes: Vec<DebugScope>,
    variables_cache: HashMap<i32, Vec<DebugVariable>>,
    seen: values::SeenValues,
    /// The value under the mouse that was asked for last, and what it is once that was answered.
    look: Option<Look>,
    frame_requests: HashSet<i64>,
    active_thread_id: i32,
    active_frame_index: usize,
    in_flight: Vec<InFlightDebug>,
    just_my_code: bool,
    hex_locals: bool,
    woken: Option<Arc<dyn Fn() + Send + Sync>>,
    timeline_view: TimelineView,
    timeline_total_steps: Option<u64>,
    queued_jump: Option<DebugRequestKind>,
    trap: Option<DebugException>,
    stop_reason: String,
    stopped_in: Option<DebugEntity>,
    /// What the values are called that the debugger stops for when they change, by its number for them.
    change_names: BTreeMap<String, String>,
    console: DebugConsole,
    last_fix: Option<FixReport>,
    last_fix_failure: Option<FixFailure>,
    debug_revision: u64,
    why: Option<WhyQuery>,
    /// What `hidl/functionCosts` last said, with the file it was asked about.
    function_costs: Option<(PathBuf, Vec<FunctionCost>)>,
    costs_request: Option<(i64, PathBuf)>,
    /// The adapter refused `hidl/functionCosts` once: the line counts are used instead.
    costs_unsupported: bool,
    ribbon: TimeRibbon,
    pins: Pins,
    /// Watches that were added only so that a pinned value is evaluated at each stop.
    pin_watches: Vec<String>,
    /// Stops of this run, which stand for positions with an adapter that has no timeline.
    stops: u64,
    first_stop: bool,
    /// Whether the timeline was answered since the last stop, so positions are current.
    position_known: bool,
    /// Marks waiting for the timeline to say where they happened.
    pending_stop_mark: Option<MarkKind>,
    pending_print_mark: bool,
    watched: Option<WatchedTest>,
    /// What started the test host that is debugged, and whether that went on from where it waited.
    runner: Option<(Started, bool)>,
    /// The session looks into the scripts of the game that runs.
    game: bool,
    game_asked: Option<Instant>,
    /// It was said that the game has not answered yet.
    game_missed: bool,
}

/// What to do instead of going back by a line where it isn't possible.
const NOT_IN_A_GAME: &str = "A game goes back by whole ticks and not by lines, with Step Back or along the timeline, while it is held. \
                             How far back it can go is set in Script Execution Settings.";

/// After how long without an answer from the game Hex says that it waits.
const GAME_ANSWERS: Duration = Duration::from_secs(5);

impl Default for DebugManager {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for DebugManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DebugManager")
            .field("active", &self.session.is_some())
            .field("state", &self.state())
            .field("breakpoint_files", &self.breakpoints.len())
            .field("watches", &self.watches.len())
            .field("frames", &self.frames.len())
            .finish()
    }
}

fn fault_text(trap: &DebugException, is_hidl: bool) -> String {
    match trap.message.as_str() {
        "" => trap.type_name.clone(),
        message if is_hidl => message.to_owned(),
        message => format!("{}: {message}", trap.type_name),
    }
}

/// What the debugger of HIDL calls stopping at an error that no script catches. It does so unless told otherwise.
pub(super) const UNCAUGHT: &str = "uncaught";
/// Stopping at an error that a script catches.
const CAUGHT: &str = "caught";

impl DebugManager {
    pub fn new() -> Self {
        Self {
            session: None,
            last_launch: None,
            sessions: 0,
            breakpoints: BTreeMap::new(),
            followed: HashMap::new(),
            stops_changed: false,
            function_breakpoints: Vec::new(),
            exception_filters: vec![
                ExceptionFilter {
                    id: UNCAUGHT.to_owned(),
                    label: "Uncaught Errors".to_owned(),
                    description: "Stop where a script fails and nothing catches the error".to_owned(),
                    default: true,
                },
                ExceptionFilter {
                    id: CAUGHT.to_owned(),
                    label: "Caught Errors".to_owned(),
                    description: "Stop where a script fails, also when it catches the error".to_owned(),
                    default: false,
                },
            ],
            exception_choice: BTreeMap::new(),
            watches: Vec::new(),
            threads: Vec::new(),
            frames: Vec::new(),
            scopes: Vec::new(),
            variables_cache: HashMap::new(),
            seen: values::SeenValues::default(),
            look: None,
            frame_requests: HashSet::new(),
            active_thread_id: 0,
            active_frame_index: 0,
            in_flight: Vec::new(),
            just_my_code: true,
            hex_locals: false,
            woken: None,
            timeline_view: TimelineView::default(),
            timeline_total_steps: None,
            queued_jump: None,
            trap: None,
            stop_reason: String::new(),
            stopped_in: None,
            change_names: BTreeMap::new(),
            console: DebugConsole::new(),
            last_fix: None,
            last_fix_failure: None,
            debug_revision: 0,
            why: None,
            function_costs: None,
            costs_request: None,
            costs_unsupported: false,
            ribbon: TimeRibbon::default(),
            pins: Pins::default(),
            pin_watches: Vec::new(),
            stops: 0,
            first_stop: false,
            position_known: false,
            pending_stop_mark: None,
            pending_print_mark: false,
            watched: None,
            runner: None,
            game: false,
            game_asked: None,
            game_missed: false,
        }
    }

    /// What wakes the window when something comes from another thread.
    pub fn waker(&self) -> Option<Arc<dyn Fn() + Send + Sync>> {
        self.woken.clone()
    }

    pub fn set_woken(&mut self, woken: impl Fn() + Send + Sync + 'static) {
        let cb: Arc<dyn Fn() + Send + Sync> = Arc::new(woken);
        if let Some(ref session) = self.session {
            let inner = Arc::clone(&cb);
            session.set_woken(move || inner());
        }
        self.woken = Some(cb);
    }

    pub fn state(&self) -> Option<DebugState> {
        self.session.as_ref().map(|s| s.state())
    }

    pub fn is_debugging(&self) -> bool {
        matches!(
            self.state(),
            Some(DebugState::Starting | DebugState::Running | DebugState::Stopped)
        )
    }

    pub fn is_stopped(&self) -> bool {
        self.state() == Some(DebugState::Stopped)
    }

    pub fn is_running(&self) -> bool {
        self.state() == Some(DebugState::Running)
    }

    pub fn just_my_code(&self) -> bool {
        self.just_my_code
    }

    pub fn set_just_my_code(&mut self, value: bool) {
        self.just_my_code = value;
    }

    pub fn hex_locals(&self) -> bool {
        self.hex_locals
    }

    pub fn set_hex_locals(&mut self, value: bool) {
        self.hex_locals = value;
    }

    pub fn threads(&self) -> &[DebugThread] {
        &self.threads
    }

    pub fn frames(&self) -> &[DebugFrame] {
        &self.frames
    }

    pub fn scopes(&self) -> &[DebugScope] {
        &self.scopes
    }

    pub fn cached_variables(&self, reference: i32) -> &[DebugVariable] {
        self.variables_cache
            .get(&reference)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// Whether what is behind `reference` has come.
    pub fn is_answered(&self, reference: i32) -> bool {
        self.variables_cache.contains_key(&reference)
    }

    /// Whether the function that is looked at is in this file.
    pub fn is_stopped_in(&self, path: &Path) -> bool {
        let file = self.active_frame().and_then(|frame| frame.file.as_deref());
        self.is_stopped() && file.is_some_and(|file| same_debug_source(Path::new(file), path))
    }

    /// Gives what [`look_at`](Self::look_at) asked about another value.
    pub fn set_looked(&mut self, expression: &str, value: &str) -> Result<(), String> {
        let frame = self.active_frame().map(|frame| frame.id).ok_or("The program is running.")?;
        // Every debugger can change a variable, but only some an expression.
        let mut scopes = self.scopes.iter().map(|scope| scope.reference);
        let scope = scopes.find(|scope| self.cached_variables(*scope).iter().any(|of| of.name == expression));
        match scope {
            Some(scope) => self.set_variable(scope, expression, value).map(drop),
            None => self.set_expression(expression, value, frame).map(drop),
        }
    }

    /// A binding from the visible scopes of the paused frame for this source file.
    pub fn paused_value(&self, path: &Path, name: &str) -> Option<&DebugVariable> {
        if !self.is_stopped_in(path) {
            return None;
        }
        self.scopes
            .iter()
            .flat_map(|scope| self.cached_variables(scope.reference))
            .find(|value| value.name == name)
    }

    fn clear_frame_values(&mut self) {
        self.scopes.clear();
        self.variables_cache.clear();
        self.frame_requests.clear();
        self.seen.frame_changed();
        self.look = None;
    }

    /// What is open in the tree of values, by its number.
    pub fn open_values(&self) -> &HashSet<i32> {
        self.seen.open()
    }

    /// The values that are others than at the stop before, by the number of what holds them and their place in there.
    pub fn changed_values(&self) -> &HashSet<(i32, usize)> {
        self.seen.changed()
    }

    /// Opens or closes a scope or a value, and asks for what is in it. At the next stop it is still open.
    pub fn toggle_value(&mut self, reference: i32) {
        if self.seen.toggle(reference, &self.scopes) && !self.variables_cache.contains_key(&reference) {
            self.request_variables(reference);
        }
    }

    /// Asks what `expression` is in the function that is looked at. [`look`](Self::look) has the answer.
    pub fn look_at(&mut self, expression: &str) -> bool {
        self.look = None;
        let (true, Some(frame)) = (self.is_stopped(), self.active_frame().map(|frame| frame.id)) else {
            return false;
        };
        let Some(session) = self.session.clone() else {
            return false;
        };
        let pending = session.evaluate(expression, frame, "hover");
        let id = pending.id();
        self.frame_requests.insert(id);
        self.look = Some(Look { expression: expression.to_owned(), id, answer: LookAnswer::Asked });
        self.in_flight.push(InFlightDebug { kind: DebugRequestKind::Look, pending });
        true
    }

    pub fn look(&self) -> Option<&Look> {
        self.look.as_ref()
    }

    pub fn end_look(&mut self) {
        self.look = None;
    }

    pub fn active_thread_id(&self) -> i32 {
        self.active_thread_id
    }

    pub fn active_frame_index(&self) -> usize {
        self.active_frame_index
    }

    pub fn active_frame(&self) -> Option<&DebugFrame> {
        self.frames.get(self.active_frame_index)
    }

    /// Location of the currently selected frame for opening/highlighting in the editor.
    pub fn active_location(&self) -> Option<DocumentLocation> {
        let frame = self.active_frame()?;
        let path = PathBuf::from(frame.file.as_ref()?);
        Some(DocumentLocation {
            path,
            line: frame.line as usize,
            column: frame.column as usize,
        })
    }

    /// Formatted call stack text matching C# `HexDebugging.CopyStack.cs`.
    pub fn copy_call_stack(&self) -> String {
        let mut out = String::new();
        for (idx, frame) in self.frames.iter().enumerate() {
            if idx > 0 {
                out.push('\n');
            }
            match frame.file.as_deref() {
                Some(file) if !file.is_empty() => {
                    out.push_str(&format!(
                        "{} at {}:{}:{}",
                        frame.name,
                        file,
                        frame.line.saturating_add(1),
                        frame.column.saturating_add(1)
                    ));
                }
                _ => out.push_str(&frame.name),
            }
        }
        out
    }

    // -----------------------------------------------------------------------
    // Breakpoints (persist across sessions; sync live when active)

    pub fn toggle_breakpoint(&mut self, path: &Path, line: u32) -> bool {
        let entry = self.breakpoints.entry(path.to_path_buf()).or_default();
        let added = if let Some(pos) = entry.iter().position(|b| b.is_at(line)) {
            entry.remove(pos);
            false
        } else {
            entry.push(BreakpointSpec::new(path.to_path_buf(), line));
            entry.sort_by_key(|b| b.line);
            true
        };
        if entry.is_empty() {
            self.breakpoints.remove(path);
        }
        self.sync_file_breakpoints(path);
        added
    }

    pub fn set_breakpoint_enabled(&mut self, path: &Path, line: u32, enabled: bool) -> bool {
        let Some(bp) = self.breakpoint_mut(path, line) else {
            return false;
        };
        bp.enabled = enabled;
        self.sync_file_breakpoints(path);
        true
    }

    pub fn set_breakpoint_condition(
        &mut self,
        path: &Path,
        line: u32,
        condition: Option<String>,
    ) -> bool {
        let Some(bp) = self.breakpoint_mut(path, line) else {
            return false;
        };
        bp.condition = condition.filter(|s| !s.trim().is_empty());
        self.sync_file_breakpoints(path);
        true
    }

    pub fn set_breakpoint_hit_condition(
        &mut self,
        path: &Path,
        line: u32,
        hit_condition: Option<HitCondition>,
    ) -> bool {
        let Some(bp) = self.breakpoint_mut(path, line) else {
            return false;
        };
        bp.hit_condition = hit_condition;
        self.sync_file_breakpoints(path);
        true
    }

    pub fn set_breakpoint_log_message(
        &mut self,
        path: &Path,
        line: u32,
        log_message: Option<String>,
    ) -> bool {
        let Some(bp) = self.breakpoint_mut(path, line) else {
            return false;
        };
        bp.log_message = log_message.filter(|s| !s.is_empty());
        self.sync_file_breakpoints(path);
        true
    }

    pub fn remove_breakpoint(&mut self, path: &Path, line: u32) -> bool {
        let removed = if let Some(list) = self.breakpoints.get_mut(path) {
            let before = list.len();
            list.retain(|b| !b.is_at(line));
            let did = list.len() != before;
            if list.is_empty() {
                self.breakpoints.remove(path);
            }
            did
        } else {
            false
        };
        if removed {
            self.sync_file_breakpoints(path);
        }
        removed
    }

    pub fn clear_file_breakpoints(&mut self, path: &Path) {
        self.breakpoints.remove(path);
        self.sync_file_breakpoints(path);
    }

    pub fn file_breakpoints(&self, path: &Path) -> &[BreakpointSpec] {
        self.breakpoints.get(path).map(Vec::as_slice).unwrap_or(&[])
    }

    pub fn breakpoint_at(&self, path: &Path, line: u32) -> Option<&BreakpointSpec> {
        self.file_breakpoints(path).iter().find(|b| b.is_at(line))
    }

    pub fn all_breakpoints(&self) -> Vec<&BreakpointSpec> {
        self.breakpoints.values().flat_map(|v| v.iter()).collect()
    }

    /// Builds the `line -> BreakpointMark` map expected by `CodeEditor::set_breakpoint_marks`.
    pub fn breakpoint_marks(&self, path: &Path) -> HashMap<usize, BreakpointMark> {
        self.file_breakpoints(path)
            .iter()
            .map(|bp| (bp.shown_line() as usize, bp.gutter_mark()))
            .collect()
    }

    /// Enables breakpoint gutter interaction and pushes current marks for `path` into `editor`.
    pub fn sync_editor_gutter(&self, editor: &mut CodeEditor, path: &Path) {
        editor.set_gutter_interactive(true);
        editor.set_breakpoint_marks(self.breakpoint_marks(path));
    }

    /// Polls `editor.take_gutter_press()`, toggles the breakpoint at that line, and updates marks.
    /// Returns `Some((line, added))` when the user clicked the breakpoint gutter.
    pub fn poll_editor_gutter(
        &mut self,
        editor: &mut CodeEditor,
        path: &Path,
    ) -> Option<(u32, bool)> {
        let line = editor.take_gutter_press()?;
        let line_u32 = line as u32;
        let added = self.toggle_breakpoint(path, line_u32);
        editor.set_breakpoint_marks(self.breakpoint_marks(path));
        Some((line_u32, added))
    }

    pub fn function_breakpoints(&self) -> &[String] {
        &self.function_breakpoints
    }

    pub fn set_function_breakpoints(&mut self, names: Vec<String>) -> Result<(), String> {
        self.function_breakpoints = names;
        self.stops_changed = true;
        if let Some(ref session) = self.session {
            session.set_function_breakpoints(&self.function_breakpoints)?;
        }
        Ok(())
    }

    pub fn toggle_function_breakpoint(&mut self, name: impl Into<String>) -> Result<bool, String> {
        self.stops_changed = true;
        let n = name.into();
        let added = if let Some(pos) = self.function_breakpoints.iter().position(|x| x == &n) {
            self.function_breakpoints.remove(pos);
            false
        } else {
            self.function_breakpoints.push(n);
            true
        };
        if let Some(ref session) = self.session {
            session.set_function_breakpoints(&self.function_breakpoints)?;
        }
        Ok(added)
    }

    /// What the debugger can stop at besides breakpoints, and whether it does.
    pub fn exception_filters(&self) -> impl Iterator<Item = (&ExceptionFilter, bool)> {
        let is_on = |filter: &ExceptionFilter| {
            *self.exception_choice.get(&filter.id).unwrap_or(&filter.default)
        };
        self.exception_filters.iter().map(move |filter| (filter, is_on(filter)))
    }

    /// Stops at such an exception from now on or doesn't, in this session and in the next ones.
    pub fn set_exception_filter(&mut self, id: &str, on: bool) -> Result<(), String> {
        self.exception_choice.insert(id.to_owned(), on);
        self.stops_changed = true;
        // Before it answered it gets the choice with the rest of what it is told then.
        if let Some(session) = self.session.as_ref().filter(|s| !s.exception_filters().is_empty()) {
            let chosen = self.exception_filters().filter(|(_, on)| *on);
            let chosen: Vec<String> = chosen.map(|(filter, _)| filter.id.clone()).collect();
            session.set_exception_breakpoints(&chosen)?;
        }
        Ok(())
    }

    pub fn data_breakpoints(&self) -> Vec<DebugDataBreakpoint> {
        self.session
            .as_ref()
            .map(|s| s.data_breakpoints())
            .unwrap_or_default()
    }

    /// Stops from now on wherever this value changes, `name` within the scope or value `reference`. For the field of
    /// an entity that is where that one entity changes, whichever script does it.
    pub fn stop_at_changes(&mut self, reference: i32, name: &str) {
        let frame = self.active_frame().map_or(0, |frame| frame.id);
        let Some(session) = self.session.clone().filter(|_| self.is_stopped()) else { return };
        let pending = session.data_breakpoint_info(reference, name, frame);
        self.in_flight.push(InFlightDebug {
            kind: DebugRequestKind::AskOfChanges(name.to_owned()),
            pending,
        });
    }

    /// No longer stops when the value of this number changes.
    pub fn ignore_changes(&mut self, data_id: &str) {
        let Some(session) = self.session.clone() else { return };
        let pending = session.remove_data_breakpoint(data_id);
        self.in_flight.push(InFlightDebug { kind: DebugRequestKind::StopAtChanges, pending });
    }

    /// The values the debugger stops for when they change, by its number for them, with their name and whether it
    /// still does. It no longer can for a variable of a function that is over.
    pub fn watched_changes(&self) -> Vec<(String, String, bool)> {
        let name = |point: &DebugDataBreakpoint| {
            self.change_names.get(&point.data_id).unwrap_or(&point.description).clone()
        };
        let points = self.data_breakpoints().into_iter();
        points.map(|point| (point.data_id.clone(), name(&point), point.verified)).collect()
    }

    pub fn instruction_breakpoints(&self) -> Vec<DebugInstructionBreakpoint> {
        self.session
            .as_ref()
            .map(|s| s.instruction_breakpoints())
            .unwrap_or_default()
    }

    pub fn loaded_modules(&self) -> Vec<DebugModule> {
        self.session
            .as_ref()
            .map(|s| s.loaded_modules())
            .unwrap_or_default()
    }

    // -----------------------------------------------------------------------
    // Watch expressions

    pub fn watches(&self) -> &[WatchEntry] {
        &self.watches
    }

    pub fn add_watch(&mut self, expression: impl Into<String>) -> usize {
        let expr = expression.into();
        let idx = self.watches.len();
        self.stops_changed = true;
        self.watches.push(WatchEntry {
            expression: expr,
            value: None,
            type_name: None,
            error: None,
            variable_ref: 0,
        });
        self.evaluate_watch(idx);
        idx
    }

    pub fn remove_watch(&mut self, index: usize) -> Option<WatchEntry> {
        self.stops_changed = true;
        (index < self.watches.len()).then(|| self.watches.remove(index))
    }

    pub fn clear_watches(&mut self) {
        self.watches.clear();
        self.stops_changed = true;
    }

    pub fn refresh_watches(&mut self) {
        let Some(frame_id) = self.active_frame().map(|f| f.id) else {
            return;
        };
        let Some(session) = self.session.clone() else {
            return;
        };
        for (idx, w) in self.watches.iter().enumerate() {
            let pending = session.evaluate(&w.expression, frame_id, "watch");
            self.in_flight.push(InFlightDebug {
                kind: DebugRequestKind::Evaluate {
                    expression: w.expression.clone(),
                    watch_index: Some(idx),
                },
                pending,
            });
        }
    }

    // -----------------------------------------------------------------------
    // Session lifecycle & execution controls (explicit host calls only)

    /// The session at work, for whoever looks into the same program beside the person.
    pub fn session(&self) -> Option<Arc<DebugSession>> {
        self.session.clone()
    }

    /// How often the program has stopped in this session.
    pub fn stops_so_far(&self) -> u64 {
        self.stops
    }

    /// Which session this is, counted from the first one started.
    pub fn session_number(&self) -> u64 {
        self.sessions
    }

    pub fn launch(&mut self, config: DebugLaunchConfig) -> Result<(), String> {
        self.stop();
        self.start(config)
    }

    /// Runs one failed test of a HIDL test file under the debugger. The session records its
    /// history, so it stops at the failure ready to step back. `function` is the failed `test_*`
    /// function, or `None` to run the file's tests until one fails.
    pub fn watch_it_fail(
        &mut self,
        command: PathBuf,
        file: &Path,
        function: Option<&str>,
    ) -> Result<(), String> {
        let source = std::fs::read_to_string(file)
            .map_err(|e| format!("cannot read {}: {e}", file.display()))?;
        let function = function.filter(|name| {
            hidl_test_functions(&source)
                .iter()
                .any(|(_, known)| known == name)
        });
        let harness_text = watch_harness(&source, function)
            .ok_or_else(|| format!("{} has no test_ function to watch", file.display()))?;
        let header = hidl_test_functions(&source)
            .into_iter()
            .find(|(_, name)| function.is_none_or(|wanted| wanted == *name))
            .map_or(0, |(line, _)| line);
        let folder = file.parent().unwrap_or(Path::new(".")).to_path_buf();
        let stem = file
            .file_stem()
            .map(|stem| stem.to_string_lossy().replace('.', "-"))
            .unwrap_or_default();
        // Imports are found from the program's folder, so only a file without any can move away
        let imports = source.lines().any(|line| {
            let line = line.trim_start();
            line.starts_with("import ") || line.starts_with("use ")
        });
        let harness = if imports {
            folder.join(format!(".hex-watch-{stem}.hor"))
        } else {
            let temp = std::env::temp_dir().join("hex-watch");
            std::fs::create_dir_all(&temp).map_err(|e| format!("cannot make {temp:?}: {e}"))?;
            temp.join(format!("{}-{stem}.hor", std::process::id()))
        };
        self.stop();
        std::fs::write(&harness, harness_text)
            .map_err(|e| format!("cannot write {}: {e}", harness.display()))?;
        let mut adapter = crate::tools::hidl::hidl_adapter(command.to_string_lossy());
        adapter.args = crate::tools::hidl::with_embedded_prefix(&command, adapter.args);
        let mut options = LaunchOptions::new(harness.to_string_lossy(), folder.to_string_lossy());
        options.kind = crate::tools::hidl::HIDL_DAP_KIND.to_owned();
        self.watched = Some(WatchedTest {
            original: file.to_path_buf(),
            harness,
            function: function.map(str::to_owned),
            command,
            lines: u32::try_from(source.lines().count()).unwrap_or(u32::MAX),
            header,
        });
        let started = self.start(DebugLaunchConfig {
            adapter,
            options,
            terminate_on_stop: true,
        });
        if started.is_err() {
            self.forget_watched();
        }
        started
    }

    fn forget_watched(&mut self) {
        if let Some(watched) = self.watched.take() {
            // Only ever the harness this session wrote
            let _ = std::fs::remove_file(watched.harness);
        }
    }

    fn start(&mut self, config: DebugLaunchConfig) -> Result<(), String> {
        let session = DebugSession::start(
            &config.adapter.command,
            &config.adapter.args,
            config.terminate_on_stop,
        )
        .map_err(|e| format!("failed to start {}: {e}", config.adapter.command))?;
        let session = Arc::new(session);
        if let Some(ref cb) = self.woken {
            let inner = Arc::clone(cb);
            session.set_woken(move || inner());
        }
        if !self.function_breakpoints.is_empty() {
            session.set_initial_function_breakpoints(&self.function_breakpoints);
        }
        session.choose_exception_filters(self.exception_choice.clone());
        if [CODELLDB, PYTHON].contains(&config.options.kind.as_str()) {
            session.route_reverse_requests(&["runInTerminal"]);
        }
        let initial_bps = self.enabled_dap_breakpoints();
        let mut options = config.options.clone();
        options.just_my_code = self.just_my_code;
        session.launch(options, initial_bps);
        // A watched test is restarted from its file, not from the harness that is removed
        if self.watched.is_none() {
            self.last_launch = Some(config);
        }
        self.sessions += 1;
        self.session = Some(session);
        Ok(())
    }

    /// Says whether the program that wanted a terminal runs in one, or why it doesn't.
    pub fn answer_terminal(&self, request: i64, outcome: Result<(), String>) {
        if let Some(session) = &self.session {
            session.answer_run_in_terminal(request, outcome.map(|()| RunInTerminalOutcome::default()));
        }
    }

    /// The folder the debugged program was started in.
    pub fn launch_folder(&self) -> Option<PathBuf> {
        let folder = self.last_launch.as_ref().map(|launch| launch.options.working_directory.as_str());
        folder.filter(|folder| !folder.is_empty()).map(PathBuf::from)
    }

    pub fn attach(
        &mut self,
        adapter: &DebugAdapterSpec,
        mut options: AttachOptions,
    ) -> Result<(), String> {
        self.stop();
        let session = DebugSession::start(&adapter.command, &adapter.args, false)
            .map_err(|e| format!("failed to start {}: {e}", adapter.command))?;
        let session = Arc::new(session);
        if let Some(ref cb) = self.woken {
            let inner = Arc::clone(cb);
            session.set_woken(move || inner());
        }
        if !self.function_breakpoints.is_empty() {
            session.set_initial_function_breakpoints(&self.function_breakpoints);
        }
        session.choose_exception_filters(self.exception_choice.clone());
        options.just_my_code = self.just_my_code;
        session.attach(options, self.enabled_dap_breakpoints());
        self.sessions += 1;
        self.session = Some(session);
        Ok(())
    }

    /// Puts the debugger on a test host that waits for one. `runner` has started it, and is ended with the session.
    pub fn attach_test(&mut self, adapter: &DebugAdapterSpec, process: u32, runner: Started) -> Result<(), String> {
        let mut options = AttachOptions::new(process);
        options.kind.clone_from(&adapter.dap_kind);
        self.attach(adapter, options)?;
        self.last_launch = None;
        self.runner = Some((runner, false));
        Ok(())
    }

    /// Looks into the scripts of a running game over the link to it. Its breakpoints are those
    /// that are set, and stopping the session lets the game go on.
    pub fn attach_game<R, W>(&mut self, input: R, output: W)
    where
        R: std::io::Read + Send + 'static,
        W: std::io::Write + Send + 'static,
    {
        self.stop();
        let session = Arc::new(DebugSession::over(input, output, None, false));
        if let Some(ref cb) = self.woken {
            let inner = Arc::clone(cb);
            session.set_woken(move || inner());
        }
        if !self.function_breakpoints.is_empty() {
            session.set_initial_function_breakpoints(&self.function_breakpoints);
        }
        session.choose_exception_filters(self.exception_choice.clone());
        let mut options = AttachOptions::new(0);
        options.kind = horizon_tooling::HIDL_KIND.to_owned();
        options.just_my_code = self.just_my_code;
        // On a busy machine a game loads for a long time before it answers. The link ends with it.
        options.patient = true;
        session.attach(options, self.enabled_dap_breakpoints());
        self.sessions += 1;
        self.session = Some(session);
        self.game = true;
        self.game_asked = Some(Instant::now());
        self.game_missed = false;
    }

    /// Whether the session is one with the running game.
    pub fn is_game(&self) -> bool {
        self.game && self.session.is_some()
    }

    /// Whether the session itself keeps the steps that ran, to go back to and to count. A game
    /// tells of its own history over the link instead.
    pub fn keeps_time(&self) -> bool {
        self.is_hidl() && !self.is_game()
    }

    /// Something to say about the wait for the game: once that it has not answered for some time
    /// (`false`), and once that it did after all (`true`).
    pub fn take_news_of_game(&mut self) -> Option<bool> {
        if !self.is_game() {
            return None;
        }
        match self.state()? {
            DebugState::Starting if !self.game_missed => {
                self.game_missed = self.game_asked?.elapsed() > GAME_ANSWERS;
                self.game_missed.then_some(false)
            }
            DebugState::Running | DebugState::Stopped if self.game_missed => {
                self.game_missed = false;
                Some(true)
            }
            _ => None,
        }
    }

    /// Whether the game has kept the debugger waiting so long that it was said.
    pub fn game_is_late(&self) -> bool {
        self.is_game() && self.game_missed
    }

    /// Whether an answer is on its way.
    pub fn is_waiting(&self) -> bool {
        !self.in_flight.is_empty() || self.state() == Some(DebugState::Starting)
    }

    /// How many breakpoints that are on a running script can stop at.
    pub fn script_breakpoints(&self) -> usize {
        let of_files: usize = self
            .breakpoints
            .iter()
            .filter(|(path, _)| {
                path.extension()
                    .is_some_and(|end| end.eq_ignore_ascii_case("hor"))
            })
            .map(|(_, list)| list.iter().filter(|spec| spec.enabled).count())
            .sum();
        of_files + self.function_breakpoints.len()
    }

    /// How many reasons a running script has to stop: its breakpoints, and errors if they are one.
    pub fn script_stops(&self) -> usize {
        let is_on = |filter: &str, usual: bool| *self.exception_choice.get(filter).unwrap_or(&usual);
        self.script_breakpoints() + usize::from(is_on(UNCAUGHT, true) || is_on(CAUGHT, false))
    }

    pub fn restart(&mut self) -> Result<(), String> {
        if let Some(watched) = self.watched.clone() {
            return self.watch_it_fail(
                watched.command,
                &watched.original,
                watched.function.as_deref(),
            );
        }
        let Some(cfg) = self.last_launch.clone() else {
            return Err("no previous debug launch configuration".to_owned());
        };
        self.launch(cfg)
    }

    /// A game that says nothing. It is connected until what is returned is dropped.
    #[cfg(test)]
    pub(crate) fn attach_silent_game(&mut self) -> std::io::PipeWriter {
        let (input, connection) = std::io::pipe().expect("a pipe");
        self.attach_game(input, std::io::sink());
        connection
    }

    /// Whether the session is with a game that stands still, but at no line of a script.
    pub fn is_held_game(&self) -> bool {
        self.is_game() && !self.is_stopped() && self.ribbon.game().is_some_and(|game| game.is_held)
    }

    pub fn continue_or_pause(&mut self) {
        if self.is_held_game() {
            self.ribbon.go_on();
        } else if let Some(ref s) = self.session {
            match s.state() {
                DebugState::Stopped => s.continue_execution(),
                DebugState::Running => s.pause(),
                _ => {}
            }
        }
    }

    pub fn continue_execution(&self) {
        if let Some(ref s) = self.session {
            s.continue_execution();
        }
    }

    pub fn pause(&self) {
        if let Some(ref s) = self.session {
            s.pause();
        }
    }

    pub fn step_over(&self) {
        if let Some(ref s) = self.session {
            s.step_over();
        }
    }

    pub fn step_in(&self) {
        if let Some(ref s) = self.session {
            s.step_in();
        }
    }

    pub fn step_out(&self) {
        if let Some(ref s) = self.session {
            s.step_out();
        }
    }

    pub fn run_to_cursor(&mut self, path: &Path, line: u32) -> Option<i64> {
        let s = self.session.clone()?;
        let pending = s.run_to(&self.adapter_path(path).to_string_lossy(), line);
        let id = pending.id();
        self.in_flight.push(InFlightDebug {
            kind: DebugRequestKind::RunTo,
            pending,
        });
        Some(id)
    }

    pub fn stop(&mut self) {
        let game = self.is_game();
        if let Some(session) = self.take_session() {
            session.stop();
            Self::part_from(session, game);
        }
    }

    /// Forgets the session and gives it out, for the caller to stop and dispose of.
    /// The debug adapter's process, when one was started here.
    pub fn adapter_process(&self) -> Option<u32> {
        self.session
            .as_ref()
            .map(|session| session.process_id())
            .filter(|&id| id != 0)
    }

    pub fn take_session(&mut self) -> Option<Arc<DebugSession>> {
        let session = self.session.take();
        self.clear_runtime_state();
        session
    }

    /// Waits for the last answer of a session that was told to end. That of a game comes over the
    /// link the window reads, so the window can't be what waits for it.
    fn part_from(session: Arc<DebugSession>, game: bool) {
        if !game {
            return session.dispose();
        }
        let _ = std::thread::Builder::new()
            .name("debugger-leaves".to_owned())
            .spawn(move || session.dispose());
    }

    pub fn detach(&mut self) {
        let game = self.is_game();
        if let Some(session) = self.session.take() {
            session.detach_without_terminating();
            Self::part_from(session, game);
        }
        self.clear_runtime_state();
    }

    pub fn select_thread(&mut self, thread_id: i32) -> Option<i64> {
        let s = self.session.clone()?;
        self.clear_frame_values();
        self.frames.clear();
        self.active_frame_index = 0;
        self.active_thread_id = thread_id;
        let pending = s.select_thread(thread_id);
        let id = pending.id();
        self.frame_requests.insert(id);
        self.in_flight.push(InFlightDebug {
            kind: DebugRequestKind::SelectThread(thread_id),
            pending,
        });
        Some(id)
    }

    pub fn select_frame(&mut self, frame_index: usize) -> Option<i64> {
        if frame_index >= self.frames.len() {
            return None;
        }
        self.clear_frame_values();
        self.active_frame_index = frame_index;
        let frame_id = self.frames[frame_index].id;
        self.request_scopes(frame_id)
    }

    pub fn request_threads(&mut self) -> Option<i64> {
        let s = self.session.clone()?;
        let pending = s.threads();
        let id = pending.id();
        self.in_flight.push(InFlightDebug {
            kind: DebugRequestKind::Threads,
            pending,
        });
        Some(id)
    }

    pub fn request_scopes(&mut self, frame_id: i32) -> Option<i64> {
        let s = self.session.clone()?;
        let pending = s.scopes(frame_id);
        let id = pending.id();
        self.frame_requests.insert(id);
        self.in_flight.push(InFlightDebug {
            kind: DebugRequestKind::Scopes(frame_id),
            pending,
        });
        Some(id)
    }

    pub fn request_variables(&mut self, reference: i32) -> Option<i64> {
        if let Some(request) = self.in_flight.iter().find(|request| {
            request.kind == DebugRequestKind::Variables(reference)
                && self.frame_requests.contains(&request.pending.id())
        }) {
            return Some(request.pending.id());
        }
        let s = self.session.clone()?;
        let pending = s.variables(reference, self.hex_locals, None, None, None);
        let id = pending.id();
        self.frame_requests.insert(id);
        self.in_flight.push(InFlightDebug {
            kind: DebugRequestKind::Variables(reference),
            pending,
        });
        Some(id)
    }

    pub fn evaluate(&mut self, expression: &str, frame_id: i32, context: &str) -> Option<i64> {
        let s = self.session.clone()?;
        let pending = s.evaluate(expression, frame_id, context);
        let id = pending.id();
        self.in_flight.push(InFlightDebug {
            kind: DebugRequestKind::Evaluate {
                expression: expression.to_owned(),
                watch_index: None,
            },
            pending,
        });
        Some(id)
    }

    pub fn evaluate_console(&mut self, expression: &str, frame_id: i32) -> Option<i64> {
        let s = self.session.clone()?;
        let pending = s.evaluate_console(expression, frame_id);
        let id = pending.id();
        self.in_flight.push(InFlightDebug {
            kind: DebugRequestKind::Console(expression.to_owned()),
            pending,
        });
        Some(id)
    }

    pub fn set_variable(
        &mut self,
        variables_reference: i32,
        name: &str,
        value: &str,
    ) -> Result<i64, String> {
        let s = self
            .session
            .clone()
            .ok_or_else(|| "no active debug session".to_owned())?;
        let pending = s.set_variable(variables_reference, name, value)?;
        let id = pending.id();
        self.in_flight.push(InFlightDebug {
            kind: DebugRequestKind::SetVariable,
            pending,
        });
        Ok(id)
    }

    pub fn set_expression(
        &mut self,
        expression: &str,
        value: &str,
        frame_id: i32,
    ) -> Result<i64, String> {
        let s = self
            .session
            .clone()
            .ok_or_else(|| "no active debug session".to_owned())?;
        let pending = s.set_expression(expression, value, frame_id)?;
        let id = pending.id();
        self.in_flight.push(InFlightDebug {
            kind: DebugRequestKind::SetExpression,
            pending,
        });
        Ok(id)
    }

    pub fn refresh_modules(&mut self) -> Option<i64> {
        let s = self.session.clone()?;
        let pending = s.refresh_modules()?;
        let id = pending.id();
        self.in_flight.push(InFlightDebug {
            kind: DebugRequestKind::Modules,
            pending,
        });
        Some(id)
    }

    pub fn read_source(&mut self, source: &DebugSource) -> Result<i64, String> {
        let s = self
            .session
            .clone()
            .ok_or_else(|| "no active debug session".to_owned())?;
        let pending = s.read_source(source)?;
        let id = pending.id();
        self.in_flight.push(InFlightDebug {
            kind: DebugRequestKind::Source,
            pending,
        });
        Ok(id)
    }

    pub fn disassemble(&mut self, reference: &str, count: i32) -> Option<i64> {
        let s = self.session.clone()?;
        let pending = s.disassemble(reference, count);
        let id = pending.id();
        self.in_flight.push(InFlightDebug {
            kind: DebugRequestKind::Disassemble,
            pending,
        });
        Some(id)
    }

    pub fn read_memory(&mut self, reference: &str, offset: i64, count: i32) -> Option<i64> {
        let s = self.session.clone()?;
        let pending = s.read_memory(reference, offset, count);
        let id = pending.id();
        self.in_flight.push(InFlightDebug {
            kind: DebugRequestKind::Memory,
            pending,
        });
        Some(id)
    }

    pub fn prepare_goto(&mut self, path: &Path, line: u32) -> Option<i64> {
        let s = self.session.clone()?;
        let pending = s.prepare_goto(&path.to_string_lossy(), line);
        let id = pending.id();
        self.in_flight.push(InFlightDebug {
            kind: DebugRequestKind::GotoTargets,
            pending,
        });
        Some(id)
    }

    // -----------------------------------------------------------------------
    // Time travel, traps and fix-and-resume (DAP `stepBack`/`reverseContinue`, HIDL `hidl/*`)

    /// Whether the adapter is the HIDL one.
    pub fn is_hidl(&self) -> bool {
        self.session.as_ref().is_some_and(|s| s.is_hidl())
    }

    /// Whether [`step_back`](Self::step_back) does something now: the line before in a session that can go back, or the
    /// tick before in a game that is held.
    pub fn can_step_back(&self) -> bool {
        self.game_tick_before().is_some() || self.can_reverse_continue()
    }

    /// The tick before the one a held game is at, if its history has it.
    fn game_tick_before(&self) -> Option<u64> {
        let game = self.ribbon.game().filter(|game| self.is_game() && (game.is_held || self.is_stopped()))?;
        game.tick.checked_sub(1).filter(|&tick| tick >= game.oldest)
    }

    /// Whether the session is stopped and the adapter offers `stepBack`/`reverseContinue`
    /// (`supportsStepBack`). Where the adapter says it cannot go back right now (a patched entry),
    /// [`DebugManager::reverse_unavailable_reason`] says why.
    pub fn can_reverse_continue(&self) -> bool {
        self.session
            .as_ref()
            .is_some_and(|s| s.state() == DebugState::Stopped && s.can_step_back())
    }

    /// Why going back is not possible now, when the adapter said or it is a running game.
    pub fn reverse_unavailable_reason(&self) -> Option<&str> {
        if self.is_game() {
            Some(NOT_IN_A_GAME)
        } else if self.timeline_view.reverse_available {
            None
        } else {
            self.timeline_view.reverse_reason.as_deref()
        }
    }

    /// Back to the previous line, or a held game to the previous tick. Asked only of who can; true when it was.
    pub fn step_back(&mut self) -> bool {
        if let Some(tick) = self.game_tick_before() {
            self.ribbon.aim_engine(tick);
            return true;
        }
        match self.session.as_ref() {
            Some(s) if self.can_reverse_continue() => {
                s.step_back();
                true
            }
            _ => false,
        }
    }

    /// Back to the previous breakpoint, or the start of the entry. True when it was sent.
    pub fn reverse_continue(&self) -> bool {
        match self.session.as_ref() {
            Some(s) if self.can_reverse_continue() => {
                s.reverse_continue();
                true
            }
            _ => false,
        }
    }

    /// What the adapter last said of the session's place in time (`hidl/timeline`).
    pub fn timeline(&self) -> Option<&DebugTimeline> {
        self.timeline_view.timeline.as_ref()
    }

    /// The scrubber's model of [`DebugManager::timeline`].
    pub fn timeline_view(&self) -> &TimelineView {
        &self.timeline_view
    }

    /// Asks the HIDL adapter where the session is in time. `count` is at most 128.
    pub fn request_timeline(&mut self, start: u32, count: u32) -> Option<i64> {
        if !self.keeps_time() {
            return None;
        }
        let s = self.session.clone()?;
        let pending = s.extension_request(
            "hidl/timeline",
            // Without the steps and the heat the adapter answers at once, however long the run.
            serde_json::json!({ "start": start, "count": count, "stepCount": 0, "heatmap": false }),
        );
        let id = pending.id();
        self.in_flight.push(InFlightDebug {
            kind: DebugRequestKind::Timeline,
            pending,
        });
        Some(id)
    }

    /// Stops the HIDL session at the entry of the retained tick nearest at or before `tick`
    /// (`hidl/jumpToTick`). The stop arrives as an event; breakpoints, hit counts and global
    /// watches are kept by the adapter.
    pub fn jump_to_tick(&mut self, tick: u64) -> Option<i64> {
        self.jump(DebugRequestKind::JumpToTick(tick))
    }

    pub fn jump_to_step(&mut self, step: u64) -> Option<i64> {
        self.jump(DebugRequestKind::JumpToStep(step))
    }

    /// In standalone mode the adapter exposes the number of replayable steps in the entry.
    pub fn timeline_total_steps(&self) -> Option<u64> {
        self.timeline_total_steps
    }

    pub fn is_rewound(&self) -> bool {
        self.timeline_total_steps.map_or_else(
            || self.timeline_view.is_rewound(),
            |total| self.timeline_view.step < total,
        )
    }

    fn jump(&mut self, kind: DebugRequestKind) -> Option<i64> {
        if !self.keeps_time() {
            return None;
        }
        if let Some(request) = self.in_flight.iter().find(|request| {
            matches!(
                request.kind,
                DebugRequestKind::JumpToTick(_) | DebugRequestKind::JumpToStep(_)
            )
        }) {
            self.queued_jump = (request.kind != kind).then_some(kind);
            return Some(request.pending.id());
        }
        let session = self.session.as_ref()?;
        let args = match kind {
            DebugRequestKind::JumpToTick(tick) => serde_json::json!({ "tick": tick }),
            DebugRequestKind::JumpToStep(step) => serde_json::json!({ "step": step }),
            _ => return None,
        };
        let pending = session.extension_request("hidl/jumpTo", args);
        let id = pending.id();
        self.in_flight.push(InFlightDebug { kind, pending });
        Some(id)
    }

    /// Whether a HIDL session is stopped on a trap (a fault of the VM), where a fix can be applied.
    pub fn is_trapped(&self) -> bool {
        self.is_hidl() && self.is_stopped() && self.trap.is_some()
    }

    /// The fault the session is stopped on.
    pub fn trap(&self) -> Option<&DebugException> {
        self.trap.as_ref()
    }

    /// The fault in words. HIDL's name of a fault is the value inside the runtime, and its message says the same in a
    /// sentence. Elsewhere the type is what people look an exception up by.
    pub fn trap_text(&self) -> Option<String> {
        self.trap.as_ref().map(|trap| fault_text(trap, self.is_hidl()))
    }

    /// Whether the session stopped for the first time since this was last asked.
    pub fn take_first_stop(&mut self) -> bool {
        std::mem::take(&mut self.first_stop)
    }

    /// The reason the session last stopped (`breakpoint`, `step`, `exception`, `entry`, ...) as the
    /// adapter worded it.
    pub fn stop_reason(&self) -> &str {
        &self.stop_reason
    }

    /// The entity of a running game whose script stands still.
    pub fn stopped_in(&self) -> Option<&DebugEntity> {
        self.stopped_in.as_ref()
    }

    /// Swaps the edited module into the HIDL session stopped on a fault and runs again from the
    /// start of the tick (or entry): `hidl/fixAndResume`. The adapter compiles it first; an error
    /// answers the request and the session stays at the fault with the old code.
    pub fn fix_and_resume(&mut self, path: &Path, source: &str) -> Result<i64, String> {
        if !self.is_hidl() {
            return Err("fix and resume needs a HIDL debug session".to_owned());
        }
        if self.is_game() {
            return Err("Save the script. The running game takes it by itself.".to_owned());
        }
        if !self.is_stopped() {
            return Err("stop the entry before fixing it".to_owned());
        }
        let s = self
            .session
            .clone()
            .ok_or_else(|| "no active debug session".to_owned())?;
        self.last_fix_failure = None;
        // A fix of a watched test replaces the harness, which needs its added `main`
        let pending = match &self.watched {
            Some(watched) if same_debug_source(path, &watched.original) => {
                let harness = watch_harness(source, watched.function.as_deref())
                    .ok_or("the watched test is no longer in the file")?;
                s.fix_and_resume(&watched.harness.to_string_lossy(), &harness)
            }
            _ => s.fix_and_resume(&path.to_string_lossy(), source),
        };
        let id = pending.id();
        self.in_flight.push(InFlightDebug {
            kind: DebugRequestKind::FixAndResume(path.to_path_buf()),
            pending,
        });
        self.console
            .push_info(format!("Fixing {} and resuming...", path.display()));
        Ok(id)
    }

    /// A `.hor` file was saved while a HIDL session is paused: the saved text is the fix. Being
    /// paused is enough, on a fault, at a breakpoint or rewound to an earlier step.
    /// `None` when there is nothing to do (no HIDL session, not paused, not a `.hor` file).
    pub fn fix_on_save(
        &mut self,
        path: &Path,
        text: Option<String>,
    ) -> Option<Result<i64, String>> {
        // A running game takes the saved script by itself.
        if !(self.keeps_time() && self.is_stopped()) {
            return None;
        }
        let is_hor = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("hor"));
        if !is_hor {
            return None;
        }
        let source = match text {
            Some(text) => text,
            None => match std::fs::read_to_string(path) {
                Ok(text) => text,
                Err(error) => return Some(Err(format!("cannot read {}: {error}", path.display()))),
            },
        };
        Some(self.fix_and_resume(path, &source))
    }

    /// `hidl/patch`: the trapped call answers with what the read-only expression comes to, and the
    /// entry goes on. A budget fault cannot be patched.
    pub fn patch_fault(&mut self, expression: &str) -> Result<i64, String> {
        if !self.is_trapped() {
            return Err("the session is not stopped on a runtime error".to_owned());
        }
        let s = self
            .session
            .clone()
            .ok_or_else(|| "no active debug session".to_owned())?;
        let pending = s.patch_fault(expression);
        let id = pending.id();
        self.in_flight.push(InFlightDebug {
            kind: DebugRequestKind::PatchFault(expression.to_owned()),
            pending,
        });
        Ok(id)
    }

    /// `hidl/abandon`: ends the entry that trapped.
    pub fn abandon_entry(&mut self) -> Result<i64, String> {
        if !self.is_trapped() {
            return Err("the session is not stopped on a runtime error".to_owned());
        }
        let s = self
            .session
            .clone()
            .ok_or_else(|| "no active debug session".to_owned())?;
        let pending = s.abandon_entry();
        let id = pending.id();
        self.in_flight.push(InFlightDebug {
            kind: DebugRequestKind::AbandonEntry,
            pending,
        });
        Ok(id)
    }

    /// Requests per-line execution counts and allocation counts (`hidl/heatmap`) for `path`.
    pub fn request_heatmap(&mut self, path: &Path, up_to: Option<u64>) -> Option<i64> {
        if !self.keeps_time() {
            return None;
        }
        let mut args = serde_json::json!({
            "path": self.adapter_path(path).to_string_lossy(),
        });
        if let Some(step) = up_to {
            args["upTo"] = serde_json::json!(step);
        }
        self.extension_request("hidl/heatmap", args).ok()
    }

    /// Any other `hidl/*` request of the HIDL adapter's.
    pub fn extension_request(
        &mut self,
        command: &str,
        arguments: serde_json::Value,
    ) -> Result<i64, String> {
        let s = self
            .session
            .clone()
            .ok_or_else(|| "no active debug session".to_owned())?;
        let pending = s.extension_request(command, arguments);
        let id = pending.id();
        self.in_flight.push(InFlightDebug {
            kind: DebugRequestKind::Extension(command.to_owned()),
            pending,
        });
        Ok(id)
    }

    /// What the last fix did.
    pub fn last_fix(&self) -> Option<&FixReport> {
        self.last_fix.as_ref()
    }

    /// Why the last fix was not taken (the module did not compile, no snapshot was retained).
    pub fn last_fix_failure(&self) -> Option<&FixFailure> {
        self.last_fix_failure.as_ref()
    }

    /// Bumped whenever something the debug widgets paint changed beyond the frames and variables
    /// (the timeline, the trap, the console).
    pub fn view_revision(&self) -> u64 {
        self.debug_revision + self.console.revision()
    }

    // -----------------------------------------------------------------------
    // Why does a value hold what it holds (`hidl/lastWrite`)

    /// The open question and what is known about it.
    pub fn why(&self) -> Option<&WhyQuery> {
        self.why.as_ref()
    }

    pub fn close_why(&mut self) {
        if self.why.take().is_some() {
            self.debug_revision += 1;
        }
    }

    /// Asks which statement last wrote `name` (a local, a global or a path such as `state.hits`).
    /// `Err` says why it cannot be asked now.
    pub fn ask_why(&mut self, name: &str) -> Result<(), String> {
        self.ask_why_from(name, None, 0)
    }

    /// Asks for the write before the one that is shown.
    pub fn ask_why_before(&mut self) -> Result<(), String> {
        let Some(WhyQuery {
            name,
            outcome: WhyOutcome::Found(write),
            depth,
            ..
        }) = &self.why
        else {
            return Err("Ask a value why first.".to_owned());
        };
        let name = name.clone();
        let before = write.previous_step.unwrap_or(write.step);
        let depth = depth + 1;
        self.ask_why_from(&name, Some(before), depth)
    }

    fn ask_why_from(
        &mut self,
        name: &str,
        before_step: Option<u64>,
        depth: u32,
    ) -> Result<(), String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("Ask about a variable's name.".to_owned());
        }
        if !self.is_hidl() {
            return Err("Asking why needs a HIDL debug session.".to_owned());
        }
        if self.is_game() {
            return Err("A running game does not keep what wrote its values.".to_owned());
        }
        if !self.is_stopped() {
            return Err("Pause the program to ask why.".to_owned());
        }
        let session = self
            .session
            .clone()
            .ok_or_else(|| "no active debug session".to_owned())?;
        let mut arguments = serde_json::json!({ "name": name });
        if let Some(frame) = self.active_frame() {
            arguments["frameId"] = serde_json::json!(frame.id);
        }
        if let Some(step) = before_step {
            arguments["beforeStep"] = serde_json::json!(step);
        }
        let pending = session.extension_request("hidl/lastWrite", arguments);
        self.why = Some(WhyQuery {
            name: name.to_owned(),
            outcome: WhyOutcome::Asking,
            depth,
            before_step,
            request: pending.id(),
        });
        self.in_flight.push(InFlightDebug {
            kind: DebugRequestKind::Extension("hidl/lastWrite".to_owned()),
            pending,
        });
        self.debug_revision += 1;
        Ok(())
    }

    /// Goes back to the step that wrote the value and returns where its statement is, for the
    /// editor to open.
    pub fn jump_to_why_write(&mut self) -> Option<DocumentLocation> {
        let WhyOutcome::Found(write) = &self.why.as_ref()?.outcome else {
            return None;
        };
        let location = DocumentLocation {
            path: write.path.clone(),
            line: write.line as usize,
            column: write.column as usize,
        };
        let (step, tick) = (write.step, write.tick);
        let other_tick = self.timeline_total_steps.is_none()
            && tick.is_some_and(|tick| tick != self.timeline_view.current);
        match tick.filter(|_| other_tick) {
            Some(tick) => self.jump_to_tick(tick),
            None => self.jump_to_step(step),
        };
        self.close_why();
        Some(location)
    }

    fn take_why_answer(&mut self, request: i64, answer: Result<&serde_json::Value, &str>) {
        let Some(why) = self.why.as_mut().filter(|why| why.request == request) else {
            return;
        };
        why.outcome = match answer.map_err(str::to_owned).and_then(parse_causal_write) {
            // An adapter that does not know `beforeStep` answers with the same write again
            Ok(write) if why.before_step.is_some_and(|before| write.step >= before) => {
                WhyOutcome::NotFound("No earlier change is recorded.".to_owned())
            }
            Ok(mut write) => {
                if let Some(watched) = &self.watched
                    && same_debug_source(&write.path, &watched.harness)
                {
                    write.path = watched.original.clone();
                }
                WhyOutcome::Found(write)
            }
            Err(message) => WhyOutcome::NotFound(message),
        };
        self.debug_revision += 1;
    }

    // -----------------------------------------------------------------------
    // What functions cost (`hidl/functionCosts`)

    /// Asks the adapter what the functions of `path` cost. Does nothing once the adapter has
    /// refused, or while a request is on its way.
    pub fn request_function_costs(&mut self, path: &Path) {
        if self.costs_unsupported || self.costs_request.is_some() || !self.keeps_time() {
            return;
        }
        if let Ok(id) = self.extension_request(
            "hidl/functionCosts",
            serde_json::json!({ "path": self.adapter_path(path).to_string_lossy() }),
        ) {
            self.costs_request = Some((id, path.to_path_buf()));
        }
    }

    /// The adapter's own function costs of `path`, `None` when it did not say.
    pub fn function_costs_of(&self, path: &Path) -> Option<&[FunctionCost]> {
        self.function_costs
            .as_ref()
            .filter(|(own, rows)| !rows.is_empty() && same_debug_source(own, path))
            .map(|(_, rows)| rows.as_slice())
    }

    // -----------------------------------------------------------------------
    // The time ribbon and the pinned values

    pub fn ribbon(&self) -> &TimeRibbon {
        &self.ribbon
    }

    /// For the host of a running game: it adds key presses and takes the tick a drag asked for.
    pub fn ribbon_mut(&mut self) -> &mut TimeRibbon {
        &mut self.ribbon
    }

    /// Where the session is in history: the step of a standalone script, else the tick.
    pub fn history_position(&self) -> u64 {
        if self.timeline_total_steps.is_some() {
            self.timeline_view.step
        } else {
            self.timeline_view.current
        }
    }

    pub fn pins(&self) -> &Pins {
        &self.pins
    }

    /// For the host of a running game, which records the values the game sends.
    pub fn pins_mut(&mut self) -> &mut Pins {
        &mut self.pins
    }

    /// Pins `name` so that its history is drawn. It is watched too, for a path such as
    /// `velocity.y` to be evaluated at every stop.
    pub fn pin_value(&mut self, name: &str) -> bool {
        let name = name.trim();
        if !self.pins.pin(name) {
            return false;
        }
        if !self.watches.iter().any(|watch| watch.expression == name) {
            self.pin_watches.push(name.to_owned());
            self.add_watch(name);
        }
        self.sample_pins();
        self.debug_revision += 1;
        true
    }

    pub fn unpin_value(&mut self, name: &str) -> bool {
        if !self.pins.unpin(name) {
            return false;
        }
        if let Some(at) = self.pin_watches.iter().position(|own| own == name) {
            self.pin_watches.remove(at);
            if let Some(watch) = self.watches.iter().position(|w| w.expression == name) {
                self.remove_watch(watch);
            }
        }
        self.debug_revision += 1;
        true
    }

    fn sample_pins(&mut self) {
        // The values of a game come with its own ticks.
        if self.pins.is_empty() || !self.is_stopped() || self.is_game() {
            return;
        }
        let position = if !self.is_hidl() {
            self.stops
        } else if self.position_known {
            self.history_position()
        } else {
            return;
        };
        let watches = &self.watches;
        let scopes = &self.scopes;
        let variables = &self.variables_cache;
        self.pins.record(position, |name| {
            watches
                .iter()
                .find(|watch| watch.expression == name)
                .and_then(|watch| watch.value.as_deref())
                .or_else(|| {
                    scopes
                        .iter()
                        .filter_map(|scope| variables.get(&scope.reference))
                        .flatten()
                        .find(|variable| variable.name == name)
                        .map(|variable| variable.value.as_str())
                })
        });
    }

    /// Puts the marks that waited for a position on the ribbon.
    fn place_pending_marks(&mut self) {
        let position = self.history_position();
        if let Some(kind) = self.pending_stop_mark.take() {
            self.ribbon.push(kind, position);
        }
        if std::mem::take(&mut self.pending_print_mark) {
            self.ribbon.push(MarkKind::Print, position);
        }
    }

    // -----------------------------------------------------------------------
    // The Debug Console (REPL)

    pub fn console(&self) -> &DebugConsole {
        &self.console
    }

    pub fn console_mut(&mut self) -> &mut DebugConsole {
        &mut self.console
    }

    /// Runs a line typed in the console: an expression is evaluated in the selected frame, a line
    /// that starts with a colon is one of the console's commands (`:help` lists them). What comes
    /// back is written into the log by [`DebugManager::poll`]. `active_file` is the file `:fix`
    /// takes when it is not given one.
    pub fn submit_console(&mut self, line: &str, active_file: Option<&Path>) -> Vec<AppAction> {
        let mut actions = Vec::new();
        let Some(command) = parse_console_line(line) else {
            return actions;
        };
        self.console.record_history(line);
        if !matches!(command, ConsoleCommand::Clear) {
            self.console.push_input(line.trim());
        }
        match command {
            ConsoleCommand::Evaluate(expression) => {
                let frame = self.active_frame().map(|f| f.id);
                match (frame, self.is_stopped()) {
                    (Some(frame_id), true) => {
                        let _ = self.evaluate_console(&expression, frame_id);
                    }
                    _ => self.console.push_error(
                        "The program is not stopped. An expression is evaluated in the frame it is stopped in.",
                    ),
                }
            }
            ConsoleCommand::Clear => self.console.clear(),
            ConsoleCommand::Help => {
                for text in console_help() {
                    self.console.push_info(text);
                }
            }
            ConsoleCommand::StepBack => {
                if !self.step_back() {
                    self.say_cannot_go_back();
                }
            }
            ConsoleCommand::ReverseContinue => {
                if !self.reverse_continue() {
                    self.say_cannot_go_back();
                }
            }
            ConsoleCommand::Timeline => {
                if self.request_timeline(0, 64).is_none() {
                    self.console
                        .push_error("The timeline needs a HIDL debug session.");
                }
            }
            ConsoleCommand::JumpToTick(tick) => {
                if self.jump_to_tick(tick).is_none() {
                    self.console
                        .push_error("Going to a tick needs a HIDL debug session.");
                }
            }
            ConsoleCommand::Patch(expression) => {
                if let Err(error) = self.patch_fault(&expression) {
                    self.console.push_error(error);
                }
            }
            ConsoleCommand::Abandon => {
                if let Err(error) = self.abandon_entry() {
                    self.console.push_error(error);
                }
            }
            ConsoleCommand::Fix(path) => {
                let target = path
                    .map(PathBuf::from)
                    .or_else(|| active_file.map(Path::to_path_buf));
                match target {
                    Some(path) => match std::fs::read_to_string(&path) {
                        Ok(source) => {
                            if let Err(error) = self.fix_and_resume(&path, &source) {
                                self.console.push_error(error);
                            }
                        }
                        Err(error) => self
                            .console
                            .push_error(format!("cannot read {}: {error}", path.display())),
                    },
                    None => self.console.push_error(":fix needs a file"),
                }
            }
            ConsoleCommand::Watch(expression) => {
                let index = self.add_watch(expression.clone());
                self.console.push_info(format!("Watching {expression}"));
                self.evaluate_watch(index);
            }
            ConsoleCommand::Values => {
                actions.push(AppAction::RunCommand("hidl.live_values".into()))
            }
            ConsoleCommand::Unknown(word) => self.console.push_error(format!(
                "Unknown console command ':{word}'. :help lists them."
            )),
        }
        actions
    }

    fn say_cannot_go_back(&mut self) {
        let why = if !self.is_stopped() {
            "The program is not stopped.".to_owned()
        } else if self.is_game() {
            NOT_IN_A_GAME.to_owned()
        } else if self.session.as_ref().is_some_and(|s| !s.can_step_back()) {
            "This debugger cannot step backwards.".to_owned()
        } else {
            self.reverse_unavailable_reason().map_or_else(
                || "Going back is not possible here.".to_owned(),
                str::to_owned,
            )
        };
        self.console.push_error(why);
    }

    // -----------------------------------------------------------------------
    // Breakpoint editing helpers (hit counts as text, bulk edits)

    /// Sets a breakpoint's hit count from what is typed (`5`, `>=5`, `%5`; empty removes it).
    pub fn set_breakpoint_hit_condition_text(
        &mut self,
        path: &Path,
        line: u32,
        text: &str,
    ) -> Result<bool, String> {
        let parsed = parse_hit_condition(text)?;
        Ok(self.set_breakpoint_hit_condition(path, line, parsed))
    }

    /// Enables or disables every breakpoint.
    pub fn set_all_breakpoints_enabled(&mut self, enabled: bool) {
        let paths: Vec<PathBuf> = self.breakpoints.keys().cloned().collect();
        for path in paths {
            if let Some(list) = self.breakpoints.get_mut(&path) {
                for bp in list.iter_mut() {
                    bp.enabled = enabled;
                }
            }
            self.sync_file_breakpoints(&path);
        }
    }

    /// Removes every line breakpoint.
    pub fn remove_all_breakpoints(&mut self) {
        let paths: Vec<PathBuf> = self.breakpoints.keys().cloned().collect();
        self.breakpoints.clear();
        for path in paths {
            self.sync_file_breakpoints(&path);
        }
    }

    pub fn breakpoint_count(&self) -> usize {
        self.breakpoints.values().map(Vec::len).sum()
    }

    /// Replaces the expression of a watch and evaluates it again.
    pub fn edit_watch(&mut self, index: usize, expression: impl Into<String>) -> bool {
        let Some(watch) = self.watches.get_mut(index) else {
            return false;
        };
        watch.expression = expression.into();
        self.stops_changed = true;
        watch.value = None;
        watch.type_name = None;
        watch.error = None;
        watch.variable_ref = 0;
        self.evaluate_watch(index);
        true
    }

    /// Evaluates one watch in the selected frame, when the program is stopped.
    pub fn evaluate_watch(&mut self, index: usize) {
        let Some(frame_id) = self.active_frame().map(|f| f.id) else {
            return;
        };
        let Some(session) = self.session.clone() else {
            return;
        };
        let Some(watch) = self.watches.get(index) else {
            return;
        };
        let expression = watch.expression.clone();
        let pending = session.evaluate(&expression, frame_id, "watch");
        self.in_flight.push(InFlightDebug {
            kind: DebugRequestKind::Evaluate {
                expression,
                watch_index: Some(index),
            },
            pending,
        });
    }

    /// Helper resolving the appropriate `DebugAdapterSpec` for a file path from `catalog`.
    pub fn adapter_for_file<'a>(
        catalog: &'a ServerCatalog,
        path: &Path,
    ) -> Option<&'a DebugAdapterSpec> {
        catalog.adapter_for_path(path)
    }

    /// Drains all DAP events and completed async replies without blocking.
    pub fn poll(&mut self) -> Vec<DebugManagerEvent> {
        let mut events = Vec::new();
        let mut refresh_on_stop = false;

        if let Some(session) = self.session.clone() {
            let filters = session.exception_filters();
            if !filters.is_empty() && filters != self.exception_filters {
                self.exception_filters = filters;
                self.debug_revision += 1;
            }
            while let Some(request) = session.take_reverse_request() {
                match request.run_in_terminal() {
                    Ok(run) => events.push(DebugManagerEvent::WantsTerminal(request.seq, run)),
                    Err(why_not) => _ = session.answer_reverse_request(request.seq, Err(why_not)),
                }
            }
            while let Some(ev) = session.take_event() {
                match ev.kind {
                    // A test host stops by itself once a debugger is there, in code whose source isn't here.
                    DebugEventKind::Stopped
                        if self.runner.as_mut().is_some_and(|(_, went_on)| !std::mem::replace(went_on, true))
                            && !ev.frames.iter().take(3).any(|frame| frame.file.as_deref().is_some_and(|file| Path::new(file).is_file())) =>
                    {
                        session.continue_execution();
                    }
                    DebugEventKind::Stopped => {
                        let mut ev = ev;
                        if let Some(watched) = &self.watched {
                            watched.show_frames(&mut ev.frames);
                        }
                        self.frames = ev.frames.clone();
                        self.active_frame_index = 0;
                        self.active_thread_id = session.selected_thread();
                        self.clear_frame_values();
                        self.seen.stopped();
                        self.trap = ev.exception.clone();
                        self.stop_reason = ev.text.clone();
                        self.stopped_in = ev.entity.clone();
                        self.debug_revision += 1;
                        self.why = None;
                        self.stops += 1;
                        self.first_stop |= self.stops == 1;
                        self.position_known = false;
                        self.pending_stop_mark = if self.trap.is_some() {
                            Some(MarkKind::Crash)
                        } else if ev.text.contains("breakpoint") {
                            Some(MarkKind::Breakpoint)
                        } else {
                            None
                        };
                        if let Some(text) = self.trap_text() {
                            self.console.push_error(format!("Stopped on a runtime error: {text}"));
                        }
                        refresh_on_stop = true;
                        // A debugger that took a breakpoint as it was asked for says nothing of it, nor how often one with a condition is met.
                        for path in self.breakpoints.keys().cloned().collect::<Vec<_>>() {
                            self.refresh_breakpoint_statuses(&session, &path);
                        }
                        events.push(DebugManagerEvent::SessionEvent(ev));
                    }
                    DebugEventKind::Continued => {
                        self.frames.clear();
                        self.clear_frame_values();
                        self.trap = None;
                        self.stopped_in = None;
                        self.why = None;
                        self.position_known = false;
                        self.debug_revision += 1;
                        events.push(DebugManagerEvent::SessionEvent(ev));
                    }
                    DebugEventKind::Output => {
                        if let Some((cat, text)) = ev.output() {
                            if cat == "stdout" {
                                self.pending_print_mark = true;
                            }
                            self.console.push_output(text);
                            events.push(DebugManagerEvent::Output {
                                category: cat.to_owned(),
                                text: text.to_owned(),
                            });
                        }
                        events.push(DebugManagerEvent::SessionEvent(ev));
                    }
                    DebugEventKind::BreakpointsChanged => {
                        let paths: Vec<PathBuf> = self.breakpoints.keys().cloned().collect();
                        for p in paths {
                            self.refresh_breakpoint_statuses(&session, &p);
                            events.push(DebugManagerEvent::BreakpointsUpdated(p));
                        }
                        events.push(DebugManagerEvent::SessionEvent(ev));
                    }
                    DebugEventKind::Ended => {
                        events.push(DebugManagerEvent::SessionEvent(ev));
                        self.clear_runtime_state();
                    }
                }
            }
            if let Some(err) = session.failed() {
                // Report failure exactly once and tear down the broken DAP session so it never
                // loops every frame.
                events.push(DebugManagerEvent::Failed(err));
                self.session = None;
                session.stop();
                Self::part_from(session.clone(), self.game);
                self.clear_runtime_state();
            }
        }

        if refresh_on_stop && self.is_stopped() {
            if let Some(frame_id) = self.active_frame().map(|f| f.id) {
                let _ = self.request_scopes(frame_id);
            }
            let _ = self.request_threads();
            self.refresh_watches();
            if self.is_hidl() {
                let _ = self.request_timeline(0, 128);
            }
        }

        let mut remaining = Vec::with_capacity(self.in_flight.len());
        let mut to_watch = None;
        let mut load_scopes = None;
        let mut load_variables = Vec::new();
        let mut why_answer = None;
        let mut values_answered = false;
        let mut timeline_answered = false;
        let mut reloaded = false;
        let mut set = false;
        let stopped = self.is_stopped();
        for req in self.in_flight.drain(..) {
            if let Some(answer) = req.pending.try_take() {
                let current_frame = self.frame_requests.remove(&req.pending.id()) && stopped;
                match (&req.kind, &answer) {
                    (DebugRequestKind::Threads, DebugAnswer::Threads(list)) => {
                        self.threads = list
                            .iter()
                            .map(|thread| DebugThread { id: thread.id, name: thread_label(&thread.name, thread.id) })
                            .collect();
                    }
                    (
                        DebugRequestKind::SelectThread(_),
                        DebugAnswer::ThreadSelected(Some(frames)),
                    ) if current_frame => {
                        self.frames = frames.clone();
                        if let Some(watched) = &self.watched {
                            watched.show_frames(&mut self.frames);
                        }
                        self.active_frame_index = 0;
                        load_scopes = self.frames.first().map(|frame| frame.id);
                    }
                    (DebugRequestKind::Scopes(_), DebugAnswer::Scopes(scopes)) if current_frame => {
                        self.scopes = scopes.clone();
                        // Two things of a game that run the same function are told apart by their names.
                        let whose = self.stopped_in.as_ref().map_or("", |entity| entity.name.as_str());
                        let function = self.frames.get(self.active_frame_index);
                        let function = function.map_or("", |frame| frame.name.as_str());
                        self.seen.scopes(&format!("{whose}\n{function}"), scopes);
                        load_variables.extend(
                            scopes
                                .iter()
                                .map(|scope| scope.reference)
                                .filter(|&id| id > 0),
                        );
                    }
                    (DebugRequestKind::Variables(reference), DebugAnswer::Variables(vars))
                        if current_frame =>
                    {
                        let open = self.seen.values(*reference, vars);
                        load_variables.extend(open.iter().filter(|child| !self.variables_cache.contains_key(*child)));
                        self.variables_cache.insert(*reference, vars.clone());
                        values_answered = true;
                    }
                    (
                        DebugRequestKind::Evaluate {
                            watch_index: Some(idx),
                            ..
                        },
                        DebugAnswer::Evaluated(eval),
                    ) => {
                        if let Some(w) = self.watches.get_mut(*idx) {
                            w.value = eval.value.as_ref().map(|v| v.value.clone());
                            w.type_name = eval.value.as_ref().and_then(|v| v.type_name.clone());
                            w.variable_ref = eval.value.as_ref().map(|v| v.reference).unwrap_or(0);
                            w.error = eval.error.clone();
                        }
                        values_answered = true;
                    }
                    (DebugRequestKind::Look, answer) => {
                        if let Some(look) = self.look.as_mut().filter(|look| look.id == req.pending.id()) {
                            look.answer = match answer {
                                DebugAnswer::Evaluated(DebugEvaluation { value: Some(value), error: None }) => {
                                    if value.reference > 0 {
                                        self.seen.root(&look.expression, value.reference);
                                        load_variables.push(value.reference);
                                    }
                                    LookAnswer::Is(value.clone())
                                }
                                _ => LookAnswer::Unknown,
                            };
                        }
                    }
                    (
                        DebugRequestKind::SetVariable | DebugRequestKind::SetExpression,
                        DebugAnswer::Failed(message),
                    ) => self.console.push_error(format!("Not changed: {message}")),
                    (DebugRequestKind::SetVariable | DebugRequestKind::SetExpression, _) => set = true,
                    (DebugRequestKind::AskOfChanges(name), answer) => match answer {
                        DebugAnswer::DataBreakpointInfo(Some(info)) if info.data_id.is_some() => {
                            to_watch = Some((name.clone(), info.clone()));
                        }
                        DebugAnswer::Failed(why) => {
                            self.console.push_error(format!("{name} can't be watched: {why}"));
                        }
                        _ => self.console.push_error(format!("{name} can't be watched.")),
                    },
                    (DebugRequestKind::StopAtChanges, _) => self.debug_revision += 1,
                    (DebugRequestKind::Timeline, DebugAnswer::Custom { body, .. }) => {
                        let timeline = parse_timeline(body);
                        self.timeline_total_steps =
                            if body.get("unit").and_then(|unit| unit.as_str()) == Some("step") {
                                body.get("totalSteps").and_then(|steps| steps.as_u64())
                            } else {
                                None
                            };
                        let scrubbing = self.timeline_view.scrubbing;
                        self.timeline_view = TimelineView::from_timeline(&timeline);
                        self.timeline_view.scrubbing = scrubbing;
                        self.debug_revision += 1;
                        timeline_answered = true;
                    }
                    (DebugRequestKind::Console(_), DebugAnswer::Console(text)) => {
                        self.console.push_result(text.clone());
                    }
                    (DebugRequestKind::JumpToTick(asked), DebugAnswer::Custom { body, .. }) => {
                        let landed = parse_jump(body).map_or(*asked, |jump| jump.tick);
                        self.timeline_view.scrubbing = None;
                        self.console.push_info(if landed == *asked {
                            format!("Going to the entry of tick {landed}")
                        } else {
                            format!("Going to tick {landed}, the nearest retained one to {asked}")
                        });
                        self.debug_revision += 1;
                    }
                    (DebugRequestKind::JumpToStep(step), DebugAnswer::Custom { body, .. }) => {
                        let landed = body
                            .get("step")
                            .and_then(|value| value.as_u64())
                            .unwrap_or(*step);
                        self.timeline_view.step = landed;
                        self.debug_revision += 1;
                    }
                    (DebugRequestKind::FixAndResume(path), DebugAnswer::Custom { body, .. }) => {
                        let fix = parse_fix(body);
                        self.console.push_info(if fix.pending {
                            format!(
                                "{} fixed; the host re-runs the tick at its next boundary.",
                                path.display()
                            )
                        } else {
                            format!(
                                "{} fixed; running again from the start of the entry.",
                                path.display()
                            )
                        });
                        self.last_fix = Some(FixReport {
                            path: path.clone(),
                            pending: fix.pending,
                            migrated: fix.migrated,
                            retained: fix.retained,
                        });
                        self.last_fix_failure = None;
                        self.debug_revision += 1;
                        reloaded = true;
                    }
                    (DebugRequestKind::PatchFault(expression), DebugAnswer::Custom { .. }) => {
                        self.console
                            .push_info(format!("Continued with {expression} in place of the error."));
                    }
                    (DebugRequestKind::AbandonEntry, DebugAnswer::Custom { .. }) => {
                        self.console.push_info("Entry abandoned.");
                    }
                    (DebugRequestKind::FixAndResume(path), DebugAnswer::Failed(message)) => {
                        self.console.push_error(format!("Not fixed: {message}"));
                        self.last_fix_failure = Some(FixFailure {
                            path: path.clone(),
                            message: message.clone(),
                        });
                        self.debug_revision += 1;
                    }
                    (DebugRequestKind::Extension(command), DebugAnswer::Custom { body, .. })
                        if command == "hidl/lastWrite" =>
                    {
                        why_answer = Some((req.pending.id(), Ok(body.clone())));
                    }
                    (DebugRequestKind::Extension(command), DebugAnswer::Failed(message))
                        if command == "hidl/lastWrite" =>
                    {
                        why_answer = Some((req.pending.id(), Err(message.clone())));
                    }
                    (DebugRequestKind::Extension(command), answer)
                        if command == "hidl/functionCosts" =>
                    {
                        if let Some((_, path)) = self
                            .costs_request
                            .take()
                            .filter(|(id, _)| *id == req.pending.id())
                        {
                            match answer {
                                DebugAnswer::Custom { body, .. } => {
                                    self.function_costs = Some((path, parse_function_costs(body)));
                                }
                                // The next stop asks again.
                                answer if overtaken(answer) => {}
                                _ => self.costs_unsupported = true,
                            }
                            self.debug_revision += 1;
                        }
                    }
                    (DebugRequestKind::Timeline | DebugRequestKind::Extension(_), answer)
                        if overtaken(answer) => {}
                    (
                        DebugRequestKind::JumpToTick(_)
                        | DebugRequestKind::JumpToStep(_)
                        | DebugRequestKind::PatchFault(_)
                        | DebugRequestKind::AbandonEntry
                        | DebugRequestKind::Extension(_)
                        | DebugRequestKind::Timeline,
                        DebugAnswer::Failed(message),
                    ) => {
                        self.console.push_error(message.clone());
                        self.timeline_view.scrubbing = None;
                        self.debug_revision += 1;
                    }
                    (
                        DebugRequestKind::Console(_)
                        | DebugRequestKind::Evaluate {
                            watch_index: None, ..
                        },
                        DebugAnswer::Failed(message),
                    ) => {
                        self.console.push_error(message.clone());
                    }
                    (DebugRequestKind::Extension(command), DebugAnswer::Custom { body, .. }) => {
                        if command != "hidl/heatmap" {
                            self.console.push_info(format!("{command}: {body}"));
                        }
                    }
                    _ => {}
                }
                events.push(DebugManagerEvent::Response(DebugCompleted {
                    id: req.pending.id(),
                    kind: req.kind,
                    answer,
                }));
            } else {
                remaining.push(req);
            }
        }
        self.in_flight = remaining;
        if let Some((name, info)) = to_watch
            && let Some(session) = self.session.clone()
        {
            let whose = self.stopped_in.as_ref().map(|entity| format!(" in {}", entity.name));
            if let Some(id) = &info.data_id {
                self.change_names.insert(id.clone(), name + whose.as_deref().unwrap_or_default());
            }
            let pending = session.add_data_breakpoint(&info, "write");
            self.in_flight.push(InFlightDebug { kind: DebugRequestKind::StopAtChanges, pending });
        }
        if let Some((request, answer)) = why_answer {
            self.take_why_answer(request, answer.as_ref().map_err(String::as_str));
        }
        if timeline_answered {
            self.position_known = true;
            self.place_pending_marks();
        }
        if set && stopped {
            // Other values can hang on the one that was changed.
            load_variables.extend(self.variables_cache.keys());
            self.refresh_watches();
            if let Some(look) = self.look.take() {
                self.look_at(&look.expression);
            }
        }
        if reloaded {
            let position = self.history_position();
            self.ribbon.push(MarkKind::Reload, position);
        }
        if values_answered || timeline_answered {
            self.sample_pins();
        }
        if !self.in_flight.iter().any(|request| {
            matches!(
                request.kind,
                DebugRequestKind::JumpToStep(_) | DebugRequestKind::JumpToTick(_)
            )
        }) && let Some(target) = self.queued_jump.take()
        {
            self.jump(target);
        }
        if let Some(frame) = load_scopes {
            self.request_scopes(frame);
        }
        for reference in load_variables {
            self.request_variables(reference);
        }

        events
    }

    /// The name the adapter knows a file by: the harness for a watched test.
    fn adapter_path<'a>(&'a self, path: &'a Path) -> &'a Path {
        self.watched
            .as_ref()
            .map_or(path, |watched| watched.to_harness(path))
    }

    fn breakpoint_mut(&mut self, path: &Path, line: u32) -> Option<&mut BreakpointSpec> {
        self.breakpoints
            .get_mut(path)?
            .iter_mut()
            .find(|b| b.is_at(line))
    }

    fn enabled_dap_breakpoints(&self) -> Vec<(String, Vec<DebugBreakpoint>)> {
        self.breakpoints
            .iter()
            .map(|(path, list)| {
                let enabled: Vec<DebugBreakpoint> = list
                    .iter()
                    .filter(|b| b.enabled)
                    .map(BreakpointSpec::to_dap)
                    .collect();
                (
                    self.adapter_path(path).to_string_lossy().into_owned(),
                    enabled,
                )
            })
            .filter(|(_, list)| !list.is_empty())
            .collect()
    }

    fn sync_file_breakpoints(&mut self, path: &Path) {
        self.stops_changed = true;
        let Some(session) = self.session.clone() else {
            return;
        };
        let enabled: Vec<DebugBreakpoint> = self
            .file_breakpoints(path)
            .iter()
            .filter(|b| b.enabled)
            .map(BreakpointSpec::to_dap)
            .collect();
        session.set_breakpoints(&self.adapter_path(path).to_string_lossy(), enabled);
    }

    fn refresh_breakpoint_statuses(&mut self, session: &DebugSession, path: &Path) {
        let file_str = self.adapter_path(path).to_string_lossy().into_owned();
        if let Some(list) = self.breakpoints.get_mut(path) {
            for bp in list.iter_mut() {
                if let Some(status) = session.breakpoint_status(&file_str, bp.line) {
                    bp.verified = status.verified;
                    bp.bound_line = status.bound_line;
                    bp.adapter_id = Some(status.id);
                    bp.message = status.message;
                }
                bp.hits = session.hits_of(&file_str, bp.line);
            }
        }
    }

    fn clear_runtime_state(&mut self) {
        self.forget_watched();
        self.runner = None;
        self.threads.clear();
        self.frames.clear();
        self.clear_frame_values();
        self.seen.ended();
        self.in_flight.clear();
        self.active_thread_id = 0;
        self.active_frame_index = 0;
        self.trap = None;
        self.stopped_in = None;
        self.change_names.clear();
        self.stop_reason.clear();
        self.timeline_view = TimelineView::default();
        self.timeline_total_steps = None;
        self.queued_jump = None;
        self.why = None;
        self.function_costs = None;
        self.costs_request = None;
        self.costs_unsupported = false;
        // What a game recorded is still its history when the debugger leaves it.
        if !std::mem::take(&mut self.game) {
            self.ribbon.clear();
            self.pins.clear_history();
        }
        self.stops = 0;
        self.first_stop = false;
        self.position_known = false;
        self.pending_stop_mark = None;
        self.pending_print_mark = false;
        self.debug_revision += 1;
        for list in self.breakpoints.values_mut() {
            for bp in list.iter_mut() {
                bp.verified = false;
                bp.bound_line = bp.line;
                bp.adapter_id = None;
                bp.message = None;
                bp.hits = 0;
            }
        }
    }
}

/// Re-exported DAP payload types for convenience.
pub use horizon_tooling::{
    AttachOptions as DapAttachOptions, DebugAnswer as DapAnswer, DebugEvaluation as DapEvaluation,
    DebugEvent as DapEvent, DebugEventKind as DapEventKind, DebugFrame as DapFrame,
    DebugFunctionBreakpoint as DapFunctionBreakpoint, DebugModule as DapModule,
    DebugScope as DapScope, DebugSource as DapSource, DebugState as DapState,
    DebugThread as DapThread, DebugVariable as DapVariable, ExceptionFilter as DapExceptionFilter,
    HitCondition as DapHitCondition, LaunchOptions as DapLaunchOptions,
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::ribbon::GameTime;

    #[test]
    fn a_fault_is_told_without_the_inside_of_the_runtime() {
        let fault = |type_name: &str, message: &str| DebugException {
            type_name: type_name.into(),
            message: message.into(),
            stack_trace: None,
            unhandled: true,
        };
        let of_hidl = fault("Bounds { index: 13, length: 3 }", "Index 13 is out of bounds");
        assert_eq!(fault_text(&of_hidl, true), "Index 13 is out of bounds");
        assert_eq!(fault_text(&fault("ValueError", "no number"), false), "ValueError: no number");
        assert_eq!(fault_text(&fault("KeyboardInterrupt", ""), false), "KeyboardInterrupt");
    }

    #[test]
    fn a_game_goes_back_by_ticks_while_it_is_held() {
        let mut debug = DebugManager::new();
        let _connection = debug.attach_silent_game();
        assert!(!debug.step_back(), "it says nothing of a history");
        assert!(debug.reverse_unavailable_reason().is_some_and(|why| why.contains("Script Execution Settings")));

        let mut game = GameTime { oldest: 40, tick: 41, is_held: false };
        debug.ribbon_mut().set_game(Some(game));
        assert!(!debug.step_back() && !debug.is_held_game(), "it runs");
        game.is_held = true;
        debug.ribbon_mut().set_game(Some(game));
        assert!(debug.can_step_back() && !debug.can_reverse_continue() && debug.step_back());
        assert_eq!(debug.ribbon_mut().take_engine_target(), Some(40));
        // Continue is for the host of the game then, the debugger holds nothing.
        debug.continue_or_pause();
        assert!(debug.ribbon_mut().take_goes_on() && !debug.ribbon_mut().take_goes_on());

        debug.ribbon_mut().set_game(Some(GameTime { tick: 40, ..game }));
        assert!(!debug.step_back(), "there is no tick before the oldest one");
    }

    #[cfg(unix)]
    #[test]
    fn dap_path_matches_a_tab_opened_through_a_symlink() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("hex-debug-path-{}-{unique}", std::process::id()));
        std::fs::create_dir_all(root.join("source")).unwrap();
        std::fs::write(root.join("source/test.hor"), "let answer = 42;").unwrap();
        std::os::unix::fs::symlink(root.join("source"), root.join("alias")).unwrap();
        let matches =
            same_debug_source(&root.join("alias/test.hor"), &root.join("source/test.hor"));
        std::fs::remove_dir_all(root).unwrap();
        assert!(matches);
    }

    #[test]
    fn a_file_the_debugger_shows_is_named_as_the_project_names_it() {
        let folder = std::env::temp_dir().join(format!("hex-debug-source-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("scripts")).unwrap();
        let file = folder.join("scripts").join("Fault.hor");
        std::fs::write(&file, "").unwrap();
        let shown = debug_source_identity(&folder.join("scripts/../scripts/Fault.hor"));
        assert!(!shown.to_string_lossy().starts_with(r"\\?\"), "{shown:?}");
        assert_eq!(shown, debug_source_identity(&folder).join("scripts").join("Fault.hor"));
        assert!(same_debug_source(&file, &shown));
        let _ = std::fs::remove_file(&file);
        let _ = std::fs::remove_dir(folder.join("scripts"));
        let _ = std::fs::remove_dir(folder);
    }

    #[test]
    fn dap_path_normalizes_when_the_source_is_unavailable() {
        assert_eq!(
            debug_source_identity(Path::new(
                "missing-debug-root/.././missing-debug-source.hor"
            )),
            PathBuf::from("missing-debug-source.hor"),
        );
    }

    #[test]
    fn the_watch_harness_keeps_the_file_lines_and_calls_the_failed_test() {
        let source =
            "var total = 0;\nfunc test_one(): bool => true;\nfunc test_two(): bool => false;\n";
        let harness = watch_harness(source, Some("test_two")).expect("a harness");
        assert!(harness.starts_with(source));
        assert!(harness.contains("if (!test_two()) { return 1 / zero; }"));
        assert!(!harness.contains("!test_one()"));
        assert_eq!(watch_harness("var x = 1;", None), None);
    }

    #[test]
    fn reads_a_causal_write_in_both_shapes() {
        let write = parse_causal_write(&serde_json::json!({
            "found": true, "path": "a.hor", "line": 41, "old": "6", "new": "-4",
            "statement": "hp -= damage;", "step": 9, "tick": 812
        }))
        .expect("a write");
        assert_eq!((write.line, write.step, write.tick), (40, 9, Some(812)));
        assert_eq!(write.old_value, "6");
        assert_eq!(write.previous_step, None);
        let newer = parse_causal_write(&serde_json::json!({
            "path": "a.hor", "line": 2, "column": 5, "oldValue": 1, "newValue": 2,
            "step": 4, "previousStep": 3, "statementText": "x = 2;"
        }))
        .expect("a write");
        assert_eq!((newer.column, newer.previous_step), (4, Some(3)));
        assert_eq!(newer.new_value, "2");
        assert!(parse_causal_write(&serde_json::json!({ "found": false })).is_err());
    }

    #[test]
    fn an_answer_overtaken_by_a_step_is_not_an_error() {
        assert!(overtaken(&DebugAnswer::Failed("cancelled".into())));
        assert!(!overtaken(&DebugAnswer::Failed("unknown request".into())));
    }

    #[test]
    fn a_variable_without_a_value_is_told_from_a_text_that_says_so() {
        assert!(is_unset("not set yet", None));
        assert!(is_unset("not set yet", Some("")));
        assert!(!is_unset("not set yet", Some("text")));
        assert!(!is_unset("2", Some("int")));
        assert_eq!(shown_value("not set yet", None), "not set");
        assert_eq!(shown_value("not set yet", Some("text")), "not set yet");
    }

    #[test]
    fn adds_line_counts_up_by_function() {
        let lines: Vec<String> = "func a(): int {\n  let x = 1;\n  x\n}\nonce async func b() {\n  a();\n}"
            .lines()
            .map(str::to_owned)
            .collect();
        let row = |line, count, allocations| horizon_ui::LineHeat {
            line,
            count,
            allocations,
            ..Default::default()
        };
        let costs = function_costs(&lines, &[row(5, 1, 0), row(1, 60, 12), row(2, 60, 0)]);
        assert_eq!(costs.len(), 2);
        assert_eq!(costs[0].label, "runs 60\u{d7} \u{b7} 12 allocations");
        assert_eq!((costs[1].name.as_str(), costs[1].runs), ("b", 1));
    }

    #[test]
    fn threads_and_exceptions_have_names_for_people() {
        for (name, shown) in [
            ("Simulation", "Simulation"),
            ("1: tid=38592 \"main\"", "main"),
            ("3: tid=34288 \"\"", "Thread 34288"),
            ("3: tid=34288", "Thread 34288"),
            ("<No name>", "Thread 7"),
            ("", "Thread 7"),
            ("Reader: tid=4 is mine", "Reader: tid=4 is mine"),
        ] {
            assert_eq!(thread_label(name, 7), shown, "{name}");
        }
        for (label, shown) in [
            ("Uncaught Errors", "Uncaught Errors"),
            ("all", "All exceptions"),
            ("user-unhandled", "User-unhandled exceptions"),
            ("Raised Exceptions", "Raised Exceptions"),
            ("C++: on throw", "C++: on throw"),
        ] {
            assert_eq!(exception_filter_text(label), shown);
        }
    }

    #[test]
    fn classifies_simulation_vs_worker_threads() {
        assert!(!is_worker_thread_name("Simulation"));
        assert!(!is_worker_thread_name("Main Thread"));
        assert!(is_worker_thread_name("Worker #1"));
        assert!(is_worker_thread_name("worker-2 (generate_chunk)"));
        assert!(is_worker_thread_name("Pool 3"));
    }
}
