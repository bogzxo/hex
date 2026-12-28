//! The view Tests of the side panel, after sheet 10 of the look: how many passed and failed, what failed with what it said, and
//! below it all others by how they came out.
//!
//! It owns no process. The host hands it [`ProjectView`]s ([`super::TestController::snapshot`]) and takes what was asked from
//! [`TestExplorer::drain_actions`].

mod rows;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use horizon_input::{Key, Modifiers};
use horizon_ui::controls::{Share, ShareBar, Tool};
use horizon_ui::lists::{BelowText, LineBelow, Taken};
use horizon_ui::look::{Icon, Variant};
use horizon_ui::menus::MenuEntries;
use horizon_ui::theme::Tone;
use horizon_ui::view::{Asks, Field, Parts, Rows, Said, Spot, View, ViewModel};
use horizon_ui::{Action, EventCtx};

use super::model::{StackFrame, TestKind, TestOutcome, format_duration};
use crate::settings::keys_shown;
use crate::words::counted;
use rows::{Folds, Part, Row, Target, TestLines};

/// The `Action::Custom` the panel emits when it has [`TestPanelAction`]s to drain.
pub const ACTION_ID: &str = "test-explorer";

/// So many tests are seen at once and need no field to find one.
const FEW: usize = 12;
/// With more tests than this the groups are folded until somebody opens one.
const MANY: usize = 150;
/// So many of the calls that led to a failure are shown, the output has all of them.
const MOST_FRAMES: usize = 20;

// The parts of the view.
const HEAD: &str = "head";
const COUNTS: &str = "counts";
const NONE: &str = "none";
const FILTER: &str = "filter";
const LINE: &str = "line";
const LIST: &str = "list";

// The buttons.
const ALL: &str = "all";
const FAILED: &str = "failed";
const STOP: &str = "stop";
const DEBUG: &str = "debug";
const AGAIN: &str = "again";

// --- What the controller hands the panel ---

/// One case of a test that runs with several values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaseView {
    pub name: String,
    pub outcome: TestOutcome,
    pub duration: Option<Duration>,
    pub message: String,
    pub frames: Vec<StackFrame>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestView {
    pub key: String,
    pub full_name: String,
    pub name: String,
    /// The scene it plays in. The debugger alone can't run such a test, it needs the engine.
    pub scene: Option<String>,
    pub outcome: TestOutcome,
    /// A run has still to say how it came out. Until then it stays where its last outcome put it.
    pub running: bool,
    pub duration: Option<Duration>,
    pub ticks: Option<u64>,
    pub message: String,
    pub frames: Vec<StackFrame>,
    pub file: Option<PathBuf>,
    pub line: usize,
    pub cases: Vec<CaseView>,
}

/// A namespace, class, module or file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SuiteView {
    pub key: String,
    pub name: String,
    pub tests: Vec<TestView>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectView {
    pub id: String,
    pub name: String,
    pub kind: TestKind,
    pub running: bool,
    pub suites: Vec<SuiteView>,
}

/// What the panel asks of the host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TestPanelAction {
    RunAll,
    RunFailed,
    Refresh,
    Cancel,
    /// Debug this failed HIDL test with its history recorded, to stop at the failure.
    WatchItFail {
        path: PathBuf,
        function: String,
    },
    /// Run these tests (`None` for the whole project).
    Run {
        project: String,
        names: Option<Vec<String>>,
        what: String,
    },
    Debug {
        project: String,
        names: Option<Vec<String>>,
        what: String,
    },
    /// Open a file at a 1-based line.
    Open {
        path: PathBuf,
        line: usize,
    },
}

/// What the controller says about itself.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PanelStatus {
    pub running: bool,
    pub discovering: bool,
    pub discovered: bool,
    /// How long the last run took and when it was over.
    pub ended: Option<(Duration, Instant)>,
    /// The keys that run all tests.
    pub keys: String,
}

/// How many tests there are, all of them, whatever the filter leaves.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Tally {
    total: usize,
    passed: usize,
    failed: usize,
    skipped: usize,
    running: usize,
}

impl Tally {
    fn of(projects: &[ProjectView]) -> Self {
        let mut tally = Self::default();
        for test in projects.iter().flat_map(|project| &project.suites).flat_map(|suite| &suite.tests) {
            tally.total += 1;
            tally.running += usize::from(test.running);
            match test.outcome {
                TestOutcome::Passed => tally.passed += 1,
                TestOutcome::Failed => tally.failed += 1,
                TestOutcome::Skipped => tally.skipped += 1,
                TestOutcome::NotRun => {}
            }
        }
        tally
    }

    const fn ran(self) -> usize {
        self.passed + self.failed + self.skipped
    }
}

/// The tests of the open folders as a view.
pub type TestExplorerPanel = View<TestExplorer>;

/// Where a text below the chosen test leads, a file and a line that counts from 1.
type Lead = (PathBuf, usize);

/// What the panel shows and does.
#[derive(Default)]
pub struct TestExplorer {
    projects: Rc<[ProjectView]>,
    status: PanelStatus,
    tally: Tally,
    /// How long ago the last run was over, in words.
    ago: String,
    filter: String,
    /// The keyboard is in the field above the list.
    is_filtering: bool,
    /// What somebody folded or opened, by the key of its row. Everything else is as [`Folds`] says.
    folds: HashMap<String, bool>,
    /// Everything but what failed was folded at once.
    all_folded: bool,
    lines: Rc<TestLines>,
    /// The key of the chosen row, which goes along when its test comes into another part.
    selected: Option<String>,
    chosen: Option<usize>,
    /// What the chosen test said, and where each of its texts leads.
    told: Option<(LineBelow, Vec<Option<Lead>>)>,
    actions: Vec<TestPanelAction>,
    asks: Asks,
}

impl TestExplorer {
    /// Takes the controller's latest view of the tests.
    pub fn set_data(&mut self, projects: Vec<ProjectView>, status: PanelStatus) {
        let is_over = self.status.running && !status.running;
        (self.projects, self.status) = (projects.into(), status);
        self.rebuild();
        // What went wrong is told at once, unless somebody looks at another test.
        if is_over && self.selected.is_none() {
            let failed = |row: &Row| row.outcome == TestOutcome::Failed && matches!(row.target, Target::Test(..));
            self.choose(self.lines.rows.iter().position(failed));
        }
    }

    /// How long ago the last run was over, for as long as the host doesn't say it again.
    pub fn set_ago(&mut self, ago: String) {
        self.ago = ago;
    }

    /// What was asked since last drained.
    pub fn drain_actions(&mut self) -> Vec<TestPanelAction> {
        std::mem::take(&mut self.actions)
    }

    #[must_use]
    pub fn filter(&self) -> &str {
        &self.filter
    }

    /// Puts the text cursor into the field above the list. The host still has to give the panel the keyboard.
    pub fn focus_filter(&mut self) {
        self.is_filtering = true;
        self.asks.keyboard(FILTER);
    }

    pub fn collapse_all(&mut self) {
        self.folds.clear();
        self.all_folded = true;
        self.asks.top(LIST);
        self.rebuild();
    }

    /// The run of the selected row, `None` when nothing is selected.
    #[must_use]
    pub fn selected_run(&self, debug: bool) -> Option<TestPanelAction> {
        self.run_of(self.chosen?, debug)
    }

    fn row(&self, at: usize) -> Option<&Row> {
        self.lines.rows.get(at)
    }

    fn test(&self, project: usize, suite: usize, test: usize) -> Option<&TestView> {
        self.projects.get(project)?.suites.get(suite)?.tests.get(test)
    }

    fn run_of(&self, row: usize, debug: bool) -> Option<TestPanelAction> {
        let (project, names, what) = match self.row(row)?.target {
            Target::Part(Part::Failed) if !debug => return Some(TestPanelAction::RunFailed),
            Target::Part(_) => return None,
            Target::Project(p) => {
                let project = self.projects.get(p)?;
                (project.id.clone(), None, project.name.clone())
            }
            Target::Suite(p, s) => {
                let project = self.projects.get(p)?;
                let suite = project.suites.get(s)?;
                let names = suite.tests.iter().map(|test| test.full_name.clone()).collect();
                (project.id.clone(), Some(names), suite.name.clone())
            }
            Target::Test(p, s, t) | Target::Case(p, s, t, _) => {
                let test = self.test(p, s, t)?;
                (self.projects.get(p)?.id.clone(), Some(vec![test.full_name.clone()]), test.name.clone())
            }
        };
        Some(if debug { TestPanelAction::Debug { project, names, what } } else { TestPanelAction::Run { project, names, what } })
    }

    /// The debugger for a row with a test. One of HIDL that failed is stopped at the failure, one in a scene can't be debugged.
    fn debug_of(&self, row: usize) -> Option<TestPanelAction> {
        let (Target::Test(p, s, t) | Target::Case(p, s, t, _)) = self.row(row)?.target else {
            return None;
        };
        let (kind, test) = (self.projects.get(p)?.kind, self.test(p, s, t)?);
        if kind == TestKind::Hidl && test.scene.is_some() {
            return None;
        }
        if kind == TestKind::Hidl && test.outcome == TestOutcome::Failed {
            return Some(TestPanelAction::WatchItFail { path: test.file.clone()?, function: test.name.clone() });
        }
        self.run_of(row, true)
    }

    // --- The list ---

    fn rebuild(&mut self) {
        self.tally = Tally::of(&self.projects);
        let folds = Folds {
            of: &self.folds,
            all_folded: self.all_folded,
            is_large: self.tally.total > MANY,
            is_filtered: !self.filter.is_empty(),
        };
        self.lines = Rc::new(TestLines::of(&self.projects, &self.filter, &folds, self.status.running));
        let selected = self.selected.take();
        self.choose(selected.and_then(|key| self.lines.rows.iter().position(|row| row.key == key)));
    }

    fn toggle(&mut self, row: usize) {
        let Some((key, is_open)) = self.row(row).and_then(|row| Some((row.key.clone(), row.is_open?))) else {
            return;
        };
        self.folds.insert(key, !is_open);
        self.rebuild();
    }

    fn choose(&mut self, row: Option<usize>) {
        self.chosen = row;
        self.selected = row.and_then(|row| Some(self.row(row)?.key.clone()));
        self.told = row.and_then(|row| self.tell(row));
    }

    /// What a test said, `None` for one that passed and said nothing.
    fn tell(&self, row: usize) -> Option<(LineBelow, Vec<Option<Lead>>)> {
        let target = self.row(row)?.target;
        let (Target::Test(p, s, t) | Target::Case(p, s, t, _)) = target else {
            return None;
        };
        let test = self.test(p, s, t)?;
        let case = if let Target::Case(.., c) = target { test.cases.get(c) } else { None };
        let (outcome, message, frames) =
            case.map_or((test.outcome, &test.message, &test.frames), |case| (case.outcome, &case.message, &case.frames));
        let failed = outcome == TestOutcome::Failed;
        let message = message.trim_end();
        if !failed && message.is_empty() {
            return None;
        }
        let mut texts = Vec::new();
        if !message.is_empty() {
            texts.push((BelowText::new(message, failed.then_some(Tone::Danger)), None));
        }
        let leads = |says: String, lead: Option<Lead>| {
            let text = if lead.is_some() { BelowText::link(says) } else { BelowText::new(says, Some(Tone::Neutral)) };
            (text, lead)
        };
        let of_frame = |frame: &StackFrame| Some((frame.file.clone()?, frame.line)).filter(|(_, line)| *line > 0);
        let at = frames.iter().find_map(of_frame).or_else(|| Some((test.file.clone()?, test.line.max(1))));
        let mut place = at.as_ref().map_or_else(String::new, |(file, line)| format!("{}, line {line}", file_name(file)));
        if let Some(ticks) = test.ticks.filter(|_| case.is_none()) {
            place += &format!("{}after {}", if place.is_empty() { "" } else { ", " }, counted(ticks as usize, "tick"));
        }
        if let Some(scene) = &test.scene {
            place += &format!(" in {scene}");
        }
        if !place.is_empty() {
            texts.push(leads(place, at));
        }
        // A single place is said already.
        if frames.len() > 1 {
            texts.extend(frames.iter().take(MOST_FRAMES).map(|frame| leads(frame.text.clone(), of_frame(frame))));
        }
        let why_not = if self.status.running { "The tests are running" } else { "" };
        let mut tools = Vec::new();
        if let Some(action) = self.debug_of(row) {
            let is_watched = matches!(action, TestPanelAction::WatchItFail { .. });
            let tip = if is_watched { "Runs it to the line where it fails, from there you can step back" } else { "Runs it in the debugger" };
            tools.push(Tool::new(DEBUG, "Debug").with_tip(tip));
        }
        tools.push(Tool::new(AGAIN, "Run Again"));
        let tools = tools.into_iter().map(|tool| tool.with_variant(Variant::Secondary).off_because(why_not)).collect();
        let (texts, leads) = texts.into_iter().unzip();
        Some((LineBelow { texts, rest: "in the output".to_owned(), tools }, leads))
    }

    /// What a test said when it failed, with the calls that led there.
    fn failure(&self, row: usize) -> Option<String> {
        let target = self.row(row)?.target;
        let (Target::Test(p, s, t) | Target::Case(p, s, t, _)) = target else {
            return None;
        };
        let test = self.test(p, s, t)?;
        let case = if let Target::Case(.., c) = target { test.cases.get(c) } else { None };
        let (message, frames) = case.map_or((&test.message, &test.frames), |case| (&case.message, &case.frames));
        let said: Vec<&str> = std::iter::once(message.trim_end()).chain(frames.iter().map(|frame| frame.text.as_str())).filter(|said| !said.is_empty()).collect();
        (!said.is_empty()).then(|| format!("{}\n{}", test.full_name, said.join("\n")))
    }

    /// Why there is no test in the list.
    fn empty_text(&self) -> Option<String> {
        if !self.lines.rows.is_empty() {
            return None;
        }
        Some(if !self.filter.is_empty() {
            "No test has that in its name.".to_owned()
        } else if self.status.discovering {
            "Looking for tests...".to_owned()
        } else if self.status.discovered {
            format!("No tests were found. Hex looks for {}.", what_is_found())
        } else {
            "Nobody has looked for the tests of this project yet. All finds them and runs them.".to_owned()
        })
    }

    fn head(&self) -> Vec<Tool> {
        if self.status.running {
            let stop = Tool::new(STOP, "Stop").with_icon(Some(Icon::STOP)).with_variant(Variant::Secondary);
            return vec![stop.with_tip("Stop the run, what is done keeps its result")];
        }
        let keys = &self.status.keys;
        let tip = if keys.is_empty() { "Run all tests".to_owned() } else { format!("Run all tests ({keys})") };
        // Without any test there is nothing to run, once they were looked for.
        let why_not = match (self.tally.total, self.status.discovering, self.status.discovered) {
            (0, true, _) => "Hex is looking for the tests",
            (0, _, true) => "This project has no tests",
            _ => "",
        };
        let mut tools = vec![Tool::new(ALL, "All").with_icon(Some(Icon::PLAY)).with_variant(Variant::Go).with_tip(tip).off_because(why_not)];
        if self.tally.failed > 0 {
            tools.push(Tool::new(FAILED, "Failed").with_variant(Variant::Secondary).with_tip("Run those that failed"));
        }
        tools
    }

    /// How many passed and how many failed.
    fn counts(&self) -> ShareBar {
        let of = [(self.tally.passed, "passed", Tone::Success), (self.tally.failed, "failed", Tone::Danger), (self.tally.skipped, "skipped", Tone::Neutral)];
        let took = self.status.ended.map(|(took, _)| format_duration(took)).unwrap_or_default();
        let notes = match (self.status.running, self.ago.is_empty()) {
            (true, _) => vec![format!("{} to go", counted(self.tally.running, "test")), format!("{} to go", self.tally.running)],
            (false, true) => vec![took],
            (false, false) => vec![format!("{took}, {}", self.ago), took],
        };
        ShareBar {
            shares: of.into_iter().map(|(count, word, tone)| Share::new(count as f32, tone, format!("{count} {word}"))).collect(),
            whole: self.tally.total as f32,
            notes,
        }
    }

    // --- What is asked ---

    fn runs(&mut self, row: usize, debug: bool) {
        if self.status.running {
            return;
        }
        let action = if debug { self.debug_of(row) } else { self.run_of(row, false) };
        self.actions.extend(action);
    }

    /// Opens the test of a row in its file.
    fn open(&mut self, row: usize) {
        let Some(Target::Test(p, s, t) | Target::Case(p, s, t, _)) = self.row(row).map(|row| row.target) else {
            return;
        };
        let test = self.test(p, s, t);
        let action = test.and_then(|test| Some(TestPanelAction::Open { path: test.file.clone()?, line: test.line.max(1) }));
        self.actions.extend(action);
    }

    fn took(&mut self, row: usize, how: Taken) {
        self.choose(Some(row));
        let Some(target) = self.row(row).map(|row| row.target) else { return };
        let is_group = matches!(target, Target::Part(_) | Target::Project(_) | Target::Suite(..));
        match how {
            Taken::Pressed | Taken::Twice if is_group => self.toggle(row),
            Taken::Pressed | Taken::Also | Taken::UpTo => self.open(row),
            Taken::Twice | Taken::Entered => self.runs(row, false),
            Taken::Beside if !self.status.running => {
                // One that the debugger can't run says so to whoever asks for it with the keys.
                let action = self.debug_of(row).or_else(|| self.run_of(row, true));
                self.actions.extend(action);
            }
            Taken::Beside => {}
        }
    }

    fn pressed(&mut self, id: &str) {
        match (id, self.chosen) {
            (ALL, _) => self.actions.push(TestPanelAction::RunAll),
            (FAILED, _) => self.actions.push(TestPanelAction::RunFailed),
            (STOP, _) => self.actions.push(TestPanelAction::Cancel),
            (DEBUG, Some(row)) => self.runs(row, true),
            (AGAIN, Some(row)) => self.runs(row, false),
            _ => {}
        }
    }

    /// Tells the host that there is something to do.
    fn say(&self, ctx: &mut EventCtx) {
        if !self.actions.is_empty() {
            ctx.emit(Action::Custom(ACTION_ID.to_owned()));
        }
    }
}

/// What an entry of a menu does, with the row it is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    Run(usize),
    Debug(usize),
    Open(usize),
    Copy(usize),
    Refresh,
    CollapseAll,
}

impl ViewModel for TestExplorer {
    type Pick = Pick;

    fn build(&self, parts: &mut Parts) {
        parts.head(HEAD, "Tests", self.head());
        let empty = self.empty_text();
        if self.status.running || self.tally.ran() > 0 {
            parts.shares(COUNTS, self.counts());
        }
        if self.tally.total > FEW || self.is_filtering || !self.filter.is_empty() {
            parts.field(FILTER, Field { hint: "Filter tests", is_search: true, ..Field::new(&self.filter) });
        }
        match empty {
            Some(says) => parts.words(NONE, says, Tone::Neutral),
            None => parts.rule(LINE),
        }
        let below = self.told.as_ref().map(|(below, _)| below.clone());
        parts.list(LIST, Rows::new(Rc::clone(&self.lines) as Rc<_>).chosen(self.chosen).below(below).heads_apart());
    }

    fn heard(&mut self, part: &'static str, said: Said, ctx: &mut EventCtx) {
        match (part, said) {
            (FILTER, Said::Typed(text)) => {
                self.filter = text;
                self.asks.top(LIST);
                self.rebuild();
            }
            (FILTER, Said::Entered) => {
                if self.chosen.is_none() && !self.lines.rows.is_empty() {
                    self.choose(Some(0));
                }
                self.asks.keyboard(LIST);
            }
            (LIST, Said::Chose(row)) => self.choose(row),
            (LIST, Said::Took(row, how)) => self.took(row, how),
            (LIST, Said::Switched(row)) => self.toggle(row),
            (LIST, Said::Tool(row, _)) => {
                self.choose(Some(row));
                self.runs(row, false);
            }
            (LIST, Said::Linked(text)) => {
                let lead = self.told.as_ref().and_then(|(_, leads)| leads.get(text)?.clone());
                self.actions.extend(lead.map(|(path, line)| TestPanelAction::Open { path, line }));
            }
            (_, Said::Pressed(id)) => self.pressed(&id),
            _ => {}
        }
        self.say(ctx);
    }

    fn asks(&mut self) -> &mut Asks {
        &mut self.asks
    }

    fn key(&mut self, spot: Spot, key: Key, mods: Modifiers, ctx: &mut EventCtx) -> bool {
        match (spot, key) {
            (Spot::Field(_), Key::Escape) if self.filter.is_empty() => {
                self.is_filtering = false;
                self.asks.keyboard(LIST);
            }
            (Spot::Field(_), Key::Escape) => {
                self.filter.clear();
                self.rebuild();
            }
            (Spot::List(_), Key::C) if mods.primary() => match self.chosen.and_then(|row| self.failure(row)) {
                Some(said) => ctx.copy_text(said),
                None => return false,
            },
            (Spot::List(_) | Spot::Bar(_), Key::F5) if mods == Modifiers::default() => self.actions.push(TestPanelAction::Refresh),
            _ => return false,
        }
        self.say(ctx);
        true
    }

    fn reached(&mut self, spot: Spot) {
        self.is_filtering = matches!(spot, Spot::Field(_));
    }

    fn menu(&self, part: &'static str, at: Option<usize>) -> MenuEntries<Pick> {
        let mut menu = MenuEntries::new();
        if let Some(row) = at.filter(|_| part == LIST) {
            let idle = !self.status.running;
            let mut entry = |label: &str, keys: &str, enabled: bool, pick: Pick| {
                let entry = menu.add(label, pick);
                (entry.shortcut, entry.enabled) = (keys_shown(keys), enabled);
            };
            if self.run_of(row, false).is_some() {
                entry("Run", "Enter", idle, Pick::Run(row));
            }
            if self.debug_of(row).is_some() {
                entry("Debug", "Ctrl+Enter", idle, Pick::Debug(row));
            }
            if let Some(Target::Test(p, s, t) | Target::Case(p, s, t, _)) = self.row(row).map(|row| row.target)
                && self.test(p, s, t).is_some_and(|test| test.file.is_some())
            {
                entry("Go to Test", "", true, Pick::Open(row));
            }
            if self.failure(row).is_some() {
                entry("Copy Failure", "Ctrl+C", true, Pick::Copy(row));
            }
            menu.add_separator();
        }
        menu.add("Refresh Tests", Pick::Refresh).shortcut = keys_shown("F5");
        menu.add("Collapse All", Pick::CollapseAll);
        menu
    }

    fn picked(&mut self, pick: Pick, ctx: &mut EventCtx) {
        match pick {
            Pick::Run(row) => self.runs(row, false),
            Pick::Debug(row) => self.runs(row, true),
            Pick::Open(row) => self.open(row),
            Pick::Copy(row) => {
                if let Some(said) = self.failure(row) {
                    ctx.copy_text(said);
                }
            }
            Pick::Refresh => self.actions.push(TestPanelAction::Refresh),
            Pick::CollapseAll => self.collapse_all(),
        }
        self.say(ctx);
    }

    fn tip(&self, _list: &'static str, row: usize) -> Option<String> {
        match self.row(row)?.target {
            Target::Test(p, s, t) => {
                let test = self.test(p, s, t)?;
                Some(test.scene.as_ref().map_or_else(|| test.full_name.clone(), |scene| format!("{} in {scene}", test.full_name)))
            }
            Target::Suite(p, s) => Some(self.projects.get(p)?.suites.get(s)?.name.clone()).filter(|name| !name.is_empty()),
            _ => None,
        }
    }
}

/// What a test looks like in each language that Hex finds tests of, those that look the same said together, such as "test_* in HIDL
/// and Python, #[test] in Rust and [Fact] in .NET".
fn what_is_found() -> String {
    let mut found: Vec<(&str, Vec<&str>)> = Vec::new();
    for kind in TestKind::all() {
        match found.iter_mut().find(|(mark, _)| *mark == kind.mark()) {
            Some((_, languages)) => languages.push(kind.label()),
            None => found.push((kind.mark(), vec![kind.label()])),
        }
    }
    let said: Vec<String> = found.iter().map(|(mark, languages)| format!("{mark} in {}", listed(languages))).collect();
    listed(&said)
}

/// `a`, `a and b`, `a, b and c`.
fn listed(words: &[impl AsRef<str>]) -> String {
    let words: Vec<&str> = words.iter().map(AsRef::as_ref).collect();
    match words.split_last() {
        Some((last, before)) if !before.is_empty() => format!("{} and {last}", before.join(", ")),
        Some((last, _)) => (*last).to_owned(),
        None => String::new(),
    }
}

fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |name| name.to_string_lossy().into_owned())
}

/// `just now`, `5 min ago`, `2 h ago`.
#[must_use]
pub fn ago(since: Duration) -> String {
    match since.as_secs() {
        0..60 => "just now".to_owned(),
        seconds @ 60..3600 => format!("{} min ago", seconds / 60),
        seconds => format!("{} h ago", seconds / 3600),
    }
}
