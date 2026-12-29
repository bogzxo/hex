//! The lines of the panel, and what each of them stands for.

use std::collections::HashSet;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};

use horizon_ui::lists::{LineSource, LineTool, LineValue, ListLine};
use horizon_ui::look::Icon;
use horizon_ui::theme::Tone;

use super::seen::{Seen, Start};
use crate::tools::debug::{BreakpointSpec, DapVariable, StopField, exception_filter_text, is_unset, shown_value};
use crate::words::counted;

/// So deep the values of values are shown.
const DEEPEST: usize = 24;
/// So many frames of other people's code in a row are folded.
const MANY_OUTSIDE: usize = 2;

/// A part of the panel that folds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Part {
    Starts,
    Changed,
    Variables,
    Watch,
    Threads,
    Stack,
    Stops,
}

impl Part {
    const fn name(self) -> &'static str {
        match self {
            Self::Starts => "Launch Configuration",
            Self::Changed => "Changed Since Last Break",
            Self::Variables => "Variables",
            Self::Watch => "Watch",
            Self::Threads => "Threads",
            Self::Stack => "Call Stack",
            Self::Stops => "Breakpoints",
        }
    }
}

/// What a line stands for.
#[derive(Debug, Clone)]
pub(super) enum Row {
    Head(Part),
    /// A line that only says something.
    Note,
    /// Something that can be started, by its number.
    Start(usize),
    Change { name: String },
    /// Locals, globals and the like, below the values of the function.
    Scope { name: String, reference: i32 },
    Variable { way: String, holder: i32, value: DapVariable },
    Watch { index: usize, expression: String, value: String },
    /// The line where a new expression is typed.
    NewWatch,
    Thread(i32),
    Frame(usize),
    /// Frames of other people's code, by the first one.
    Outside(usize),
    Stop { path: PathBuf, line: u32, shown: u32, is_on: bool },
    Watched { id: String },
    Filter { id: String, is_on: bool },
    Function,
}

impl Row {
    /// What it is, the same at another stop, where the debugger has other numbers for its values. `None` for one that only says
    /// something.
    pub fn id(&self) -> Option<u64> {
        let mut of = DefaultHasher::new();
        std::mem::discriminant(self).hash(&mut of);
        match self {
            Self::Head(part) => part.hash(&mut of),
            Self::Start(at) | Self::Outside(at) | Self::Frame(at) => at.hash(&mut of),
            Self::Change { name } | Self::Scope { name, .. } => name.hash(&mut of),
            Self::Variable { way, .. } => way.hash(&mut of),
            Self::Watch { index, expression, .. } => (index, expression).hash(&mut of),
            Self::NewWatch => {}
            Self::Thread(id) => id.hash(&mut of),
            Self::Stop { path, line, .. } => (path, line).hash(&mut of),
            Self::Watched { id } | Self::Filter { id, .. } => id.hash(&mut of),
            Self::Note | Self::Function => return None,
        }
        Some(of.finish())
    }
}

/// What an icon at the end of a line does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Tool {
    AddWatch,
    Edit,
    Remove,
    StopAtChanges,
    AllOn,
    AllOff,
    RemoveAll,
}

impl Tool {
    fn line(self, tip: &str) -> LineTool {
        let icon = match self {
            Self::AddWatch => Icon::ADD,
            Self::Edit => Icon::EDIT,
            Self::Remove => Icon::CLOSE,
            Self::StopAtChanges => Icon::STOP_POINT,
            Self::AllOn | Self::AllOff => Icon::DEBUG,
            Self::RemoveAll => Icon::TRASH,
        };
        LineTool::new(icon, tip)
    }
}

/// The lines with what each stands for and what its icons do.
#[derive(Default)]
pub(super) struct Lines {
    pub rows: Vec<Row>,
    pub tools: Vec<Vec<Tool>>,
    ids: Vec<Option<u64>>,
    lines: Vec<ListLine>,
}

impl Lines {
    pub fn of(seen: &Seen, starts: &[Start], folds: &Folds) -> Self {
        let mut lines = Maker { seen, folds, made: Self::default() };
        if !seen.is_debugging() {
            lines.starts(starts);
        }
        if seen.is_stopped() {
            lines.changes();
            lines.variables();
        }
        if seen.is_stopped() || !seen.watches.is_empty() || folds.adds_watch {
            lines.watches();
        }
        if seen.is_stopped() {
            lines.threads();
            lines.stack();
        }
        lines.stops();
        lines.made
    }

    /// Where the row is that has this [`Row::id`].
    pub fn place_of(&self, id: u64) -> Option<usize> {
        self.ids.iter().position(|own| *own == Some(id))
    }
}

impl LineSource for Lines {
    fn count(&self) -> usize {
        self.lines.len()
    }

    fn line(&self, at: usize) -> ListLine {
        self.lines.line(at)
    }

    fn is_head(&self, at: usize) -> bool {
        self.lines.is_head(at)
    }

    fn id(&self, at: usize) -> Option<u64> {
        *self.ids.get(at)?
    }

    fn parent(&self, at: usize) -> Option<usize> {
        self.lines.parent(at)
    }
}

/// What is folded and open in the panel itself.
#[derive(Debug, Default)]
pub(super) struct Folds {
    /// The parts whose state somebody changed.
    pub parts: HashSet<Part>,
    pub outside: HashSet<usize>,
    /// Somebody types a new expression.
    pub adds_watch: bool,
}

/// `PlayerController` for a script, `main.rs` for others.
pub(super) fn title(path: &Path) -> String {
    let is_script = path.extension().is_some_and(|end| end.eq_ignore_ascii_case("hor"));
    let name = if is_script { path.file_stem() } else { path.file_name() };
    name.map_or_else(|| path.display().to_string(), |name| name.to_string_lossy().into_owned())
}

fn numbered(line: u32) -> String {
    format!("line {}", line.saturating_add(1))
}

struct Maker<'a> {
    seen: &'a Seen,
    folds: &'a Folds,
    made: Lines,
}

impl Maker<'_> {
    fn add(&mut self, row: Row, line: ListLine) {
        self.add_with(row, line, &[]);
    }

    fn add_with(&mut self, row: Row, mut line: ListLine, tools: &[(Tool, &str)]) {
        line.tools = tools.iter().map(|(tool, tip)| tool.line(tip)).collect();
        let made = &mut self.made;
        made.ids.push(row.id());
        made.rows.push(row);
        made.tools.push(tools.iter().map(|(tool, _)| *tool).collect());
        made.lines.push(line);
    }

    /// The line with the name of a part. True when what is in it is to be shown.
    fn head(&mut self, part: Part, says: String, tone: Tone, tools: &[(Tool, &str)]) -> bool {
        let is_open = !self.folds.parts.contains(&part);
        let says = if says.is_empty() { Vec::new() } else { vec![(says, tone)] };
        let line = ListLine { name: part.name().into(), says, opens: Some(is_open), is_head: true, ..ListLine::default() };
        self.add_with(Row::Head(part), line, tools);
        is_open
    }

    fn note(&mut self, says: &str) {
        let line = ListLine { name: says.into(), is_quiet: true, keeps_room: true, ..ListLine::default() };
        self.add(Row::Note, line);
    }

    fn starts(&mut self, starts: &[Start]) {
        // With one thing to start there is nothing to choose.
        if starts.len() < 2 {
            return;
        }
        let chosen = starts.iter().find(|start| start.is_chosen).map(|start| start.name.clone());
        if !self.head(Part::Starts, chosen.unwrap_or_default(), Tone::Neutral, &[]) {
            return;
        }
        for (at, start) in starts.iter().enumerate() {
            let point = if start.is_chosen { (Tone::Success, true) } else { (Tone::Neutral, false) };
            let line =
                ListLine { name: start.name.clone(), note: start.says.clone(), point: Some(point), ..ListLine::default() };
            self.add(Row::Start(at), line);
        }
    }

    fn changes(&mut self) {
        let seen = self.seen;
        if seen.changes.is_empty() || !self.head(Part::Changed, seen.changes.len().to_string(), Tone::Neutral, &[]) {
            return;
        }
        for change in &seen.changes {
            let line = ListLine {
                name: change.name.clone(),
                point: Some((Tone::Warning, true)),
                value: Some(LineValue { before: shown_value(&change.before, None).into(), ..LineValue::new(shown_value(&change.now, None)) }),
                ..ListLine::default()
            };
            self.add(Row::Change { name: change.name.clone() }, line);
        }
    }

    fn variables(&mut self) {
        let seen = self.seen;
        let Some((own, others)) = seen.scopes.split_first() else {
            return;
        };
        let many = seen.variables.get(&own.reference).map_or(0, Vec::len);
        if !self.head(Part::Variables, many.to_string(), Tone::Neutral, &[]) {
            return;
        }
        // The first scope is the function's own, and what is in it needs no name above it.
        self.values(own.reference, &own.name, 0);
        for scope in others {
            let is_open = seen.open.contains(&scope.reference);
            let line = ListLine { name: scope.name.clone(), opens: Some(is_open), is_quiet: true, ..ListLine::default() };
            self.add(Row::Scope { name: scope.name.clone(), reference: scope.reference }, line);
            if is_open {
                self.values(scope.reference, &scope.name, 1);
            }
        }
    }

    fn values(&mut self, holder: i32, way: &str, depth: usize) {
        let seen = self.seen;
        let Some(values) = seen.variables.get(&holder).filter(|_| depth < DEEPEST) else {
            return;
        };
        let tools: &[(Tool, &str)] = if seen.is_hidl {
            &[(Tool::StopAtChanges, "Break when the value changes"), (Tool::Edit, "Set value (F2)")]
        } else {
            &[(Tool::Edit, "Set value (F2)")]
        };
        for (at, value) in values.iter().enumerate() {
            let is_open = value.reference > 0 && seen.open.contains(&value.reference);
            let kind = value.type_name.as_deref();
            let is_unset = is_unset(&value.value, kind);
            let tone = match (seen.changed.contains(&(holder, at)), is_unset) {
                (true, _) => Some(Tone::Warning),
                (false, true) => Some(Tone::Neutral),
                (false, false) => None,
            };
            let line = ListLine {
                name: value.name.clone(),
                note: kind.unwrap_or_default().to_owned(),
                depth,
                opens: (value.reference > 0).then_some(is_open),
                keeps_room: true,
                is_quiet: is_unset,
                value: Some(LineValue { tone, ..LineValue::new(shown_value(&value.value, kind)) }),
                ..ListLine::default()
            };
            // Two of one name are there when an inner block has its own.
            let way = format!("{way}\n{at}\n{}", value.name);
            self.add_with(Row::Variable { way: way.clone(), holder, value: value.clone() }, line, tools);
            if is_open {
                self.values(value.reference, &way, depth + 1);
            }
        }
    }

    fn watches(&mut self) {
        let seen = self.seen;
        let says = if seen.watches.is_empty() { String::new() } else { seen.watches.len().to_string() };
        let is_open = self.head(Part::Watch, says, Tone::Neutral, &[(Tool::AddWatch, "Add watch expression")]);
        if !is_open {
            return;
        }
        for (index, watch) in seen.watches.iter().enumerate() {
            let (value, tone) = match (&watch.error, &watch.value) {
                (Some(error), _) => (error.clone(), Some(Tone::Danger)),
                (None, Some(value)) if is_unset(value, None) => (shown_value(value, None).to_owned(), Some(Tone::Neutral)),
                (None, Some(value)) => (value.clone(), None),
                (None, None) => (String::new(), None),
            };
            let line = ListLine {
                name: watch.expression.clone(),
                keeps_room: true,
                value: Some(LineValue { tone, ..LineValue::new(value.clone()) }),
                ..ListLine::default()
            };
            let row = Row::Watch { index, expression: watch.expression.clone(), value };
            self.add_with(row, line, &[(Tool::Edit, "Edit expression (F2)"), (Tool::Remove, "Remove")]);
        }
        if seen.watches.is_empty() || self.folds.adds_watch {
            let line =
                ListLine { name: "Add watch expression...".into(), is_quiet: true, keeps_room: true, ..ListLine::default() };
            self.add(Row::NewWatch, line);
        }
    }

    /// Only a program with several of them has something to choose from.
    fn threads(&mut self) {
        let seen = self.seen;
        if seen.threads.len() < 2 {
            return;
        }
        let active = seen.threads.iter().find(|thread| thread.id == seen.thread);
        let says = active.map(|thread| thread.name.clone()).unwrap_or_default();
        if !self.head(Part::Threads, says, Tone::Neutral, &[]) {
            return;
        }
        for thread in &seen.threads {
            let is_active = thread.id == seen.thread;
            let line = ListLine {
                name: thread.name.clone(),
                point: is_active.then_some((Tone::Warning, true)),
                keeps_room: true,
                ..ListLine::default()
            };
            self.add(Row::Thread(thread.id), line);
        }
    }

    fn stack(&mut self) {
        let seen = self.seen;
        if seen.frames.is_empty() {
            return;
        }
        let says = seen.entity.as_ref().map_or_else(|| seen.frames.len().to_string(), |entity| format!("in {entity}"));
        if !self.head(Part::Stack, says, Tone::Neutral, &[]) {
            return;
        }
        let mut at = 0;
        while at < seen.frames.len() {
            let outside = seen.own[at..].iter().take_while(|is_own| !**is_own).count();
            if outside < MANY_OUTSIDE {
                self.frame(at, 0);
                at += 1;
                continue;
            }
            let is_open = self.folds.outside.contains(&at);
            let line = ListLine {
                name: "External code".into(),
                says: vec![(counted(outside, "frame"), Tone::Neutral)],
                opens: Some(is_open),
                is_quiet: true,
                ..ListLine::default()
            };
            self.add(Row::Outside(at), line);
            for inner in (at..at + outside).filter(|&inner| is_open || inner == seen.frame) {
                self.frame(inner, 1);
            }
            at += outside;
        }
    }

    fn frame(&mut self, at: usize, depth: usize) {
        let seen = self.seen;
        let frame = &seen.frames[at];
        let is_active = at == seen.frame;
        let tone = if is_active { Tone::Warning } else { Tone::Neutral };
        let file = frame.file.as_deref();
        let line = ListLine {
            name: frame.name.clone(),
            note: file.map(|file| title(Path::new(file))).or_else(|| frame.source.as_ref()?.origin.clone()).unwrap_or_default(),
            says: file.map(|_| (numbered(frame.line), tone)).into_iter().collect(),
            depth,
            keeps_room: true,
            is_quiet: !is_active && !seen.own[at],
            ..ListLine::default()
        };
        self.add(Row::Frame(at), line);
    }

    fn stops(&mut self) {
        let seen = self.seen;
        let on = seen.stops.iter().filter(|stop| stop.enabled).count() + seen.functions.len();
        let off = seen.stops.len() + seen.functions.len() - on;
        let says = match (on, off) {
            (0, 0) => String::new(),
            (on, 0) => format!("{on} on"),
            (on, off) => format!("{on} enabled, {off} disabled"),
        };
        let all = if off > 0 { (Tool::AllOn, "Enable all breakpoints") } else { (Tool::AllOff, "Disable all breakpoints") };
        let tools = [all, (Tool::RemoveAll, "Remove all breakpoints")];
        let tools = if seen.stops.is_empty() { &tools[..0] } else { &tools[..] };
        if !self.head(Part::Stops, says, Tone::Neutral, tools) {
            return;
        }
        if seen.stops.is_empty() && seen.functions.is_empty() {
            self.note("Press F9 to add a breakpoint at the cursor");
        }
        for stop in &seen.stops {
            self.stop(stop);
        }
        for name in &seen.functions {
            let line = ListLine { name: name.clone(), note: "function".into(), point: Some((Tone::Danger, true)), ..ListLine::default() };
            self.add(Row::Function, line);
        }
        for (id, name, is_on) in &seen.watched {
            let (point, note) = if *is_on { ((Tone::Danger, true), "changes") } else { ((Tone::Neutral, false), "no longer available") };
            let line =
                ListLine { name: name.clone(), note: note.into(), point: Some(point), is_quiet: !is_on, ..ListLine::default() };
            self.add_with(Row::Watched { id: id.clone() }, line, &[(Tool::Remove, "Remove")]);
        }
        for (id, label, is_on) in &seen.filters {
            let point = if *is_on { (Tone::Danger, true) } else { (Tone::Neutral, false) };
            let name = exception_filter_text(label);
            let line = ListLine { name, point: Some(point), is_quiet: !is_on, ..ListLine::default() };
            self.add(Row::Filter { id: id.clone(), is_on: *is_on }, line);
        }
    }

    fn stop(&mut self, stop: &BreakpointSpec) {
        // Until the debugger has answered there is nothing wrong with it, like in the gutter.
        let is_placed = stop.verified || stop.adapter_id.is_none() || !self.seen.is_debugging();
        let point = match (stop.enabled, is_placed) {
            (true, true) => (Tone::Danger, true),
            (true, false) => (Tone::Neutral, true),
            (false, _) => (Tone::Neutral, false),
        };
        let shown = stop.shown_line();
        let line = ListLine {
            name: title(&stop.path),
            note: stop_note(stop),
            says: vec![(numbered(shown), Tone::Neutral)],
            point: Some(point),
            is_quiet: !stop.enabled,
            ..ListLine::default()
        };
        let row = Row::Stop { path: stop.path.clone(), line: stop.line, shown, is_on: stop.enabled };
        self.add_with(row, line, &[(Tool::Edit, "Edit condition (F2)"), (Tool::Remove, "Remove")]);
    }
}

/// When a breakpoint stops, how often it was met, and what is wrong with it.
fn stop_note(stop: &BreakpointSpec) -> String {
    let mut says = Vec::new();
    if let Some(condition) = &stop.condition {
        says.push(condition.clone());
    }
    if stop.hit_condition.is_some() {
        says.push(format!("hit count {}", StopField::Count.text_in(stop)));
    }
    if let Some(message) = &stop.log_message {
        says.push(format!("logs \"{message}\""));
    }
    if stop.hits > 0 {
        says.push(format!("hit {}", counted(stop.hits as usize, "time")));
    }
    if let Some(message) = stop.message.as_ref().filter(|_| !stop.verified) {
        says.push(message.clone());
    }
    says.join(", ")
}
