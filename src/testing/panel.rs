//! The view Tests of the side panel, after sheet 10 of the look: how many passed and failed, what failed with what it said, and
//! below it all others by how they came out.
//!
//! It owns no process. The host hands it [`ProjectView`]s ([`super::TestController::snapshot`]) and takes what was asked from
//! [`TestExplorerPanel::drain_actions`].

use super::model::{StackFrame, TestKind, TestOutcome, format_duration};
use horizon_ui::look::parts::{self, Face, Variant};
use horizon_ui::look::{Icon, State, corner, height, icon, line, space, text};
use crate::words::counted;
use glam::Vec2;
use horizon_core::Rect;
use horizon_graphics::{Canvas, Font};
use horizon_input::{Event, InputEvent, Key, Modifiers, MouseButton, Phase, ScrollUnit};
use horizon_ui::settings::LineEdit;
use horizon_ui::{Action, ContextMenuEntry, Cursor, EventCtx, Paint, Theme, Widget};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

/// The `Action::Custom` the panel emits when it has [`TestPanelAction`]s to drain.
pub const ACTION_ID: &str = "test-explorer";

const ROW: f32 = 28.0;
/// The line with the name of a part.
const PART: f32 = height::STRIP;
/// A field, and a button below what a test said.
const FIELD: f32 = 26.0;
/// How many passed and how many failed, as a bar.
const BAR: f32 = 6.0;
/// From the edges to what is written.
const SIDE: f32 = 12.0;
/// What is in a group is moved so far to the right.
const INDENT: f32 = 16.0;
/// So many tests are seen at once and need no field to find one.
const FEW: usize = 12;
/// With more tests than this the groups are folded until somebody opens one.
const MANY: usize = 150;
/// So many lines of a failure are shown, the output has all of them.
const MOST_LINES: usize = 60;
const MOST_FRAMES: usize = 20;
/// How soon a second click on a test has to follow the first, in seconds.
const DOUBLE_CLICK_SECS: f64 = 0.5;

static WORDS: LazyLock<Font> = LazyLock::new(Font::ui);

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

// --- Rows ---

/// The tests by how they came out, what failed first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Failed,
    Passed,
    Skipped,
    NotRun,
}

impl Part {
    const ALL: [Self; 4] = [Self::Failed, Self::Passed, Self::Skipped, Self::NotRun];

    const fn of(outcome: TestOutcome) -> Self {
        match outcome {
            TestOutcome::Failed => Self::Failed,
            TestOutcome::Passed => Self::Passed,
            TestOutcome::Skipped => Self::Skipped,
            TestOutcome::NotRun => Self::NotRun,
        }
    }

    const fn name(self) -> &'static str {
        match self {
            Self::Failed => "Failed",
            Self::Passed => "Passed",
            Self::Skipped => "Skipped",
            Self::NotRun => "Not Run",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Target {
    Part(Part),
    Project(usize),
    Suite(usize, usize),
    Test(usize, usize, usize),
    Case(usize, usize, usize, usize),
}

#[derive(Debug, Clone)]
struct Row {
    /// It stays the same while a test goes from one part to another.
    key: String,
    target: Target,
    depth: usize,
    label: String,
    /// Said more quietly behind the name.
    beside: String,
    /// At the right.
    says: String,
    outcome: TestOutcome,
    running: bool,
    /// `None` for what holds nothing.
    is_open: Option<bool>,
    /// Where it begins in the list, without what the chosen test said.
    y: f32,
}

impl Row {
    const fn high(&self) -> f32 {
        if matches!(self.target, Target::Part(_)) { PART } else { ROW }
    }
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

/// What can be done with the chosen test, below what it said.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Does {
    Debug,
    Again,
}

impl Does {
    const fn name(self) -> &'static str {
        match self {
            Self::Debug => "Debug",
            Self::Again => "Run Again",
        }
    }
}

/// What the chosen test said, as it stands below its name.
#[derive(Debug, Default)]
struct Told {
    failed: bool,
    lines: Vec<String>,
    /// The file and line, and how far the game had come.
    place: String,
    at: Option<(PathBuf, usize)>,
    /// The calls that led there, if there is more than that place.
    frames: Vec<StackFrame>,
    does: Vec<Does>,
}

impl Told {
    fn line() -> f32 {
        WORDS.line_height(text::SIDE).ceil() + space::HAIR
    }

    fn high(&self) -> f32 {
        let lines = self.lines.len() + usize::from(!self.place.is_empty()) + self.frames.len();
        space::TIGHT + lines as f32 * Self::line() + space::NEAR + FIELD + space::GAP
    }

    fn place_at(&self, area: Rect, line: usize) -> Rect {
        Rect::new(area.x, area.y + space::TIGHT + line as f32 * Self::line(), area.width, Self::line())
    }

    fn buttons(&self, area: Rect) -> Vec<(Does, Rect)> {
        let mut x = area.x;
        let y = area.bottom() - space::GAP - FIELD;
        let place = |does: &Does| {
            let wide = parts::button_width(&WORDS, Face::text(does.name()), Variant::Secondary);
            let place = Rect::new(x, y, wide, FIELD);
            x += wide + space::NEAR;
            (*does, place)
        };
        self.does.iter().map(place).collect()
    }
}

/// What the pointer is on in the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Under {
    Row(usize),
    /// The sign that runs the row it stands in.
    Play(usize),
    /// The place where the chosen test failed.
    Place,
    Frame(usize),
    Does(Does),
}

/// What can be pressed in the head.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Press {
    All,
    Failed,
    Stop,
}

impl Press {
    const fn face(self) -> Face<'static> {
        match self {
            Self::All => Face::text("All").with_icon(Icon::PLAY),
            Self::Failed => Face::text("Failed"),
            Self::Stop => Face::text("Stop").with_icon(Icon::STOP),
        }
    }

    const fn weight(self) -> Variant {
        match self {
            Self::All => Variant::Go,
            Self::Failed | Self::Stop => Variant::Secondary,
        }
    }
}

/// Where everything is. It is made anew for each frame and each press.
struct Places {
    head: Rect,
    buttons: Vec<(Press, Rect)>,
    bar: Option<Rect>,
    /// How many passed and failed, or that there are none.
    says: Rect,
    filter: Option<Rect>,
    list: Rect,
}

pub struct TestExplorerPanel {
    projects: Vec<ProjectView>,
    status: PanelStatus,
    tally: Tally,
    /// How long ago the last run was over, in words.
    ago: String,
    filter: LineEdit,
    /// The keyboard is in the field above the list.
    is_filtering: bool,
    /// The pointer marks text in that field.
    is_marking: bool,
    /// What somebody folded or opened, by the key of its row. Everything else is as [`Self::is_open`] says.
    folds: HashMap<String, bool>,
    /// Everything but what failed was folded at once.
    all_folded: bool,
    rows: Vec<Row>,
    selected: Option<String>,
    scroll_y: f32,
    scroll_ease: horizon_ui::motion::ScrollEase,
    pointer: Option<Vec2>,
    last_click: Option<(String, f64)>,
    /// What the chosen test said, for the width it was wrapped to.
    told: RefCell<Option<(f32, Option<Rc<Told>>)>>,
    actions: Vec<TestPanelAction>,
}

impl Default for TestExplorerPanel {
    fn default() -> Self {
        Self::new()
    }
}

impl TestExplorerPanel {
    #[must_use]
    pub fn new() -> Self {
        Self {
            projects: Vec::new(),
            status: PanelStatus::default(),
            tally: Tally::default(),
            ago: String::new(),
            filter: LineEdit::new(""),
            is_filtering: false,
            is_marking: false,
            folds: HashMap::new(),
            all_folded: false,
            rows: Vec::new(),
            selected: None,
            scroll_y: 0.0,
            scroll_ease: horizon_ui::motion::ScrollEase::new(),
            pointer: None,
            last_click: None,
            told: RefCell::new(None),
            actions: Vec::new(),
        }
    }

    /// Takes the controller's latest view of the tests.
    pub fn set_data(&mut self, projects: Vec<ProjectView>, status: PanelStatus) {
        let is_over = self.status.running && !status.running;
        (self.projects, self.status) = (projects, status);
        self.rebuild();
        // What went wrong is told at once, unless somebody looks at another test.
        if is_over && self.selected.is_none() {
            let failed = self.rows.iter().find(|row| row.outcome == TestOutcome::Failed && matches!(row.target, Target::Test(..)));
            self.selected = failed.map(|row| row.key.clone());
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
        self.filter.text()
    }

    /// Puts the text cursor into the field above the list. The host still has to give the panel the keyboard.
    pub fn focus_filter(&mut self) {
        self.is_filtering = true;
        self.filter.select_all();
    }

    pub fn collapse_all(&mut self) {
        self.folds.clear();
        self.all_folded = true;
        self.scroll_y = 0.0;
        self.rebuild();
    }

    /// The run of the selected row, `None` when nothing is selected.
    #[must_use]
    pub fn selected_run(&self, debug: bool) -> Option<TestPanelAction> {
        self.run_of(self.selected_row()?, debug)
    }

    fn run_of(&self, row: usize, debug: bool) -> Option<TestPanelAction> {
        let (project, names, what) = match self.rows.get(row)?.target {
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
        let (Target::Test(p, s, t) | Target::Case(p, s, t, _)) = self.rows.get(row)?.target else {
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

    fn test(&self, project: usize, suite: usize, test: usize) -> Option<&TestView> {
        self.projects.get(project)?.suites.get(suite)?.tests.get(test)
    }

    fn selected_row(&self) -> Option<usize> {
        let selected = self.selected.as_ref()?;
        self.rows.iter().position(|row| row.key == *selected)
    }

    // --- The list ---

    /// Whether a group in a part, or the part itself, shows what it holds.
    fn is_open(&self, key: &str, part: Part, is_part: bool) -> bool {
        if !self.filter.is_empty() {
            return true;
        }
        let usual = part == Part::Failed || !self.all_folded && (is_part || self.tally.total <= MANY);
        self.folds.get(key).copied().unwrap_or(usual)
    }

    fn rebuild(&mut self) {
        let before = self.first_in_view();
        self.tally = Tally::of(&self.projects);
        let wanted = self.filter.text().to_lowercase();
        let has = |said: &str| wanted.is_empty() || said.to_lowercase().contains(&wanted);
        let has_tests = |project: &&ProjectView| project.suites.iter().any(|suite| !suite.tests.is_empty());
        // A group is only there where it tells two things apart.
        let several_projects = self.projects.iter().filter(has_tests).nth(1).is_some();
        let several_suites = |project: &ProjectView| project.suites.len() > 1;

        let mut rows: Vec<Row> = Vec::new();
        for part in Part::ALL {
            let part_key = format!("\u{1f}{}", part.name());
            let part_is_open = self.is_open(&part_key, part, true);
            // What failed stands there at once, with where it is beside it.
            let grouped = part != Part::Failed;
            let head = rows.len();
            let (mut count, mut took) = (0, Duration::ZERO);
            let group = |target: Target, key: String, depth: usize, (label, beside): (String, String), is_open: bool| Row {
                key,
                target,
                depth,
                label,
                beside,
                says: String::new(),
                outcome: TestOutcome::NotRun,
                running: false,
                is_open: Some(is_open),
                y: 0.0,
            };
            rows.push(group(Target::Part(part), part_key.clone(), 0, (part.name().to_owned(), String::new()), part_is_open));
            for (p, project) in self.projects.iter().enumerate() {
                let project_has = has(&project.name);
                let (project_row, project_first) = (rows.len(), count);
                let mut project_is_open = part_is_open;
                let mut depth = 0;
                if grouped && several_projects {
                    let key = format!("{part_key}\u{1f}{}", project.id);
                    let is_open = self.is_open(&key, part, false);
                    let label = (project.name.clone(), project.kind.label().to_owned());
                    if part_is_open {
                        rows.push(group(Target::Project(p), key, 0, label, is_open));
                    }
                    project_is_open &= is_open;
                    depth = 1;
                }
                for (s, suite) in project.suites.iter().enumerate() {
                    let suite_has = project_has || has(&suite.name);
                    let (suite_row, suite_first) = (rows.len(), count);
                    let mut suite_is_open = project_is_open;
                    let mut depth = depth;
                    if grouped && several_suites(project) {
                        let key = format!("{part_key}\u{1f}{}", suite.key);
                        let is_open = self.is_open(&key, part, false);
                        if project_is_open {
                            rows.push(group(Target::Suite(p, s), key, depth, suite_label(project, suite), is_open));
                        }
                        suite_is_open &= is_open;
                        depth += 1;
                    }
                    for (t, test) in suite.tests.iter().enumerate() {
                        if Part::of(test.outcome) != part || !(suite_has || has(&test.name) || has(&test.full_name)) {
                            continue;
                        }
                        count += 1;
                        took += test.duration.unwrap_or_default();
                        if !suite_is_open {
                            continue;
                        }
                        let is_open = !test.cases.is_empty() && self.is_open(&test.key, part, false);
                        let where_it_is = !grouped && (several_projects || several_suites(project));
                        rows.push(Row {
                            key: test.key.clone(),
                            target: Target::Test(p, s, t),
                            depth,
                            label: shown_name(project.kind, &test.name).to_owned(),
                            beside: if where_it_is { suite_label(project, suite).0 } else { String::new() },
                            says: test.duration.map(format_duration).unwrap_or_default(),
                            outcome: test.outcome,
                            running: test.running,
                            is_open: (!test.cases.is_empty()).then_some(is_open),
                            y: 0.0,
                        });
                        let cases = test.cases.iter().enumerate().filter(|_| is_open);
                        rows.extend(cases.map(|(c, case)| Row {
                            key: format!("{}\u{1f}case\u{1f}{c}", test.key),
                            target: Target::Case(p, s, t, c),
                            depth: depth + 1,
                            label: if case.name.is_empty() { test.name.clone() } else { case.name.clone() },
                            beside: String::new(),
                            says: case.duration.map(format_duration).unwrap_or_default(),
                            outcome: case.outcome,
                            running: false,
                            is_open: None,
                            y: 0.0,
                        }));
                    }
                    finish_group(&mut rows, suite_row, count - suite_first, |target| target == Target::Suite(p, s));
                }
                finish_group(&mut rows, project_row, count - project_first, |target| target == Target::Project(p));
            }
            if count == 0 {
                rows.truncate(head);
                continue;
            }
            rows[head].says = match part {
                Part::Passed if took >= Duration::from_millis(1) => format!("{count} in {}", format_duration(took)),
                _ => count.to_string(),
            };
        }
        let mut y = 0.0;
        for row in &mut rows {
            row.y = y;
            y += row.high();
        }
        self.rows = rows;
        *self.told.borrow_mut() = None;
        if self.selected_row().is_none() {
            self.selected = None;
        }
        // What somebody reads stays where it is when tests come in above it.
        if let Some((key, offset)) = before
            && let Some(row) = self.rows.iter().find(|row| row.key == key)
        {
            self.scroll_y = row.y + offset;
            self.scroll_ease.stop();
        }
    }

    /// The row at the upper edge and how far the list is beyond where it begins. `None` at the very top, which stays the top.
    fn first_in_view(&self) -> Option<(String, f32)> {
        if self.scroll_y <= 0.0 {
            return None;
        }
        let at = self.rows.partition_point(|row| row.y <= self.scroll_y).checked_sub(1)?;
        Some((self.rows[at].key.clone(), self.scroll_y - self.rows[at].y))
    }

    fn toggle(&mut self, row: usize) {
        let Some((key, is_open)) = self.rows.get(row).and_then(|row| Some((row.key.clone(), row.is_open?))) else {
            return;
        };
        self.folds.insert(key, !is_open);
        self.rebuild();
    }

    fn choose(&mut self, row: usize) {
        self.selected = self.rows.get(row).map(|row| row.key.clone());
        *self.told.borrow_mut() = None;
    }

    // --- What the chosen test said ---

    fn told(&self, list: Rect) -> Option<(usize, Rc<Told>)> {
        let row = self.selected_row()?;
        let wide = self.told_area(list, row, 0.0).width;
        let mut kept = self.told.borrow_mut();
        if kept.as_ref().is_none_or(|(width, _)| *width != wide) {
            *kept = Some((wide, self.tell(row, wide).map(Rc::new)));
        }
        let told = kept.as_ref().and_then(|(_, told)| told.clone())?;
        Some((row, told))
    }

    fn tell(&self, row: usize, wide: f32) -> Option<Told> {
        let (Target::Test(p, s, t) | Target::Case(p, s, t, _)) = self.rows[row].target else {
            return None;
        };
        let test = self.test(p, s, t)?;
        let case = if let Target::Case(.., c) = self.rows[row].target { test.cases.get(c) } else { None };
        let (outcome, message, frames) =
            case.map_or((test.outcome, &test.message, &test.frames), |case| (case.outcome, &case.message, &case.frames));
        let failed = outcome == TestOutcome::Failed;
        if !failed && message.trim().is_empty() {
            return None;
        }
        let mut lines: Vec<String> = Vec::new();
        for said in message.trim_end().lines() {
            let said = said.trim_end();
            if said.is_empty() {
                lines.push(String::new());
            }
            lines.extend(WORDS.wrap(said, text::SIDE, wide.max(40.0)).into_iter().map(|part| said[part].to_owned()));
        }
        if lines.len() > MOST_LINES {
            let more = lines.len() - MOST_LINES;
            lines.truncate(MOST_LINES);
            lines.push(format!("{} more in the output", counted(more, "line")));
        }

        let leads = |frame: &&StackFrame| frame.file.is_some() && frame.line > 0;
        let from_frame = frames.iter().find(leads).and_then(|frame| Some((frame.file.clone()?, frame.line)));
        let at = from_frame.or_else(|| Some((test.file.clone()?, test.line.max(1))));
        let mut place = at.as_ref().map_or_else(String::new, |(file, line)| format!("{}, line {line}", file_name(file)));
        if let Some(ticks) = test.ticks.filter(|_| case.is_none()) {
            place += &format!("{}after {}", if place.is_empty() { "" } else { ", " }, counted(ticks as usize, "tick"));
        }
        if let Some(scene) = &test.scene {
            place += &format!(" in {scene}");
        }
        // A single place is said already.
        let frames = if frames.len() > 1 { frames.iter().take(MOST_FRAMES).cloned().collect() } else { Vec::new() };
        let mut does = Vec::new();
        if self.debug_of(row).is_some() {
            does.push(Does::Debug);
        }
        does.push(Does::Again);
        Some(Told { failed, lines, place, at, frames, does })
    }

    // --- Where everything is ---

    fn places(&self, bounds: Rect) -> Places {
        let head = Rect::new(bounds.x, bounds.y, bounds.width, height::HEAD);
        let mut line = Rect::new(head.x, head.y, (head.width - space::NEAR).max(0.0), head.height);
        // From the right.
        let shown: &[Press] = match (self.status.running, self.tally.failed > 0) {
            (true, _) => &[Press::Stop],
            (false, true) => &[Press::Failed, Press::All],
            (false, false) => &[Press::All],
        };
        let mut buttons = Vec::with_capacity(shown.len());
        for press in shown {
            buttons.push((*press, parts::at_end(&mut line, parts::button_width(&WORDS, press.face(), press.weight()))));
            line.width += space::GAP - space::TIGHT;
        }

        let (left, wide) = (bounds.x + SIDE, (bounds.width - SIDE * 2.0).max(40.0));
        let mut y = head.bottom() + space::TIGHT;
        let has_run = self.status.running || self.tally.ran() > 0;
        let bar = has_run.then(|| Rect::new(left, y, wide, BAR));
        if has_run {
            y += BAR;
        }
        let high = match self.empty_text() {
            Some(said) => WORDS.wrap(said, text::SIDE, wide).len() as f32 * Told::line() + space::INNER * 2.0,
            None if has_run => ROW,
            None => 0.0,
        };
        let says = Rect::new(left, y, wide, high);
        y = says.bottom();
        let is_long = self.tally.total > FEW || self.is_filtering || !self.filter.is_empty();
        let filter = is_long.then(|| Rect::new(left, y + space::HAIR, wide, FIELD));
        if let Some(filter) = filter {
            y = filter.bottom();
        }
        y += space::NEAR;
        let list = Rect::new(bounds.x, y, bounds.width, (bounds.bottom() - y).max(0.0));
        Places { head, buttons, bar, says, filter, list }
    }

    /// Why there is no test in the list.
    fn empty_text(&self) -> Option<&'static str> {
        if !self.rows.is_empty() {
            return None;
        }
        Some(if !self.filter.is_empty() {
            "No test has that in its name."
        } else if self.status.discovering {
            "Looking for tests..."
        } else if self.status.discovered {
            "No tests were found. Hex looks for test_* in HIDL and Python, #[test] in Rust and [Fact] in .NET."
        } else {
            "Nobody has looked for the tests of this project yet. All finds them and runs them."
        })
    }

    /// How high the list is with what the chosen test said.
    fn whole(&self, told: Option<&(usize, Rc<Told>)>) -> f32 {
        self.rows.last().map_or(0.0, |row| row.y + row.high()) + told.map_or(0.0, |(_, told)| told.high()) + space::GAP
    }

    fn most_scroll(&self, list: Rect, told: Option<&(usize, Rc<Told>)>) -> f32 {
        (self.whole(told) - list.height).max(0.0)
    }

    /// Where a row stands, `told` is what the chosen test above it may have said.
    fn row_place(&self, list: Rect, row: usize, told: Option<&(usize, Rc<Told>)>) -> Rect {
        let below = told.filter(|(chosen, _)| row > *chosen).map_or(0.0, |(_, told)| told.high());
        let scroll = self.scroll_y.clamp(0.0, self.most_scroll(list, told));
        Rect::new(list.x, list.y + self.rows[row].y + below - scroll, list.width, self.rows[row].high())
    }

    /// Where the name in a row begins.
    fn name_x(list: Rect, depth: usize) -> f32 {
        list.x + SIDE + icon::ARROW + space::NEAR + depth as f32 * INDENT + icon::USUAL + space::NEAR
    }

    /// Below the name of the chosen test.
    fn told_area(&self, list: Rect, row: usize, top: f32) -> Rect {
        let x = Self::name_x(list, self.rows[row].depth);
        Rect::new(x, top, (list.right() - SIDE - x).max(40.0), 0.0)
    }

    fn told_place(&self, list: Rect, told: &(usize, Rc<Told>)) -> Rect {
        let top = self.row_place(list, told.0, Some(told)).bottom();
        Rect { height: told.1.high(), ..self.told_area(list, told.0, top) }
    }

    /// The sign at the right of a row that runs it.
    fn play_place(area: Rect) -> Rect {
        Rect::new(area.right() - FIELD - space::NEAR, area.y + (area.height - FIELD) * 0.5, FIELD, FIELD)
    }

    fn can_play(&self, row: usize) -> bool {
        !self.status.running && !matches!(self.rows[row].target, Target::Part(_) | Target::Case(..))
    }

    fn under(&self, list: Rect, point: Vec2) -> Option<Under> {
        if !list.contains(point) {
            return None;
        }
        let told = self.told(list);
        if let Some(chosen) = &told {
            let (area, told) = (self.told_place(list, chosen), &chosen.1);
            if point.y >= area.y && point.y < area.bottom() {
                if let Some((does, _)) = told.buttons(area).into_iter().find(|(_, place)| place.contains(point)) {
                    return Some(Under::Does(does));
                }
                let at = told.lines.len();
                if told.at.is_some() && !told.place.is_empty() && told.place_at(area, at).contains(point) {
                    return Some(Under::Place);
                }
                let first = at + usize::from(!told.place.is_empty());
                let on = |frame: &usize| told.place_at(area, first + frame).contains(point);
                let leads = |frame: &usize| told.frames[*frame].file.is_some() && told.frames[*frame].line > 0;
                return (0..told.frames.len()).find(on).filter(leads).map(Under::Frame);
            }
        }
        let row = (0..self.rows.len()).find(|row| self.row_place(list, *row, told.as_ref()).contains(point))?;
        let is_on_play = self.can_play(row) && Self::play_place(self.row_place(list, row, told.as_ref())).contains(point);
        Some(if is_on_play { Under::Play(row) } else { Under::Row(row) })
    }

    /// Scrolls the list so that the chosen row is in sight, with as much of what it said as there is room for.
    fn reveal(&mut self, list: Rect) {
        let told = self.told(list);
        let Some(row) = self.selected_row() else { return };
        let (top, most) = (self.rows[row].y, self.most_scroll(list, told.as_ref()));
        let high = self.rows[row].high() + told.map_or(0.0, |(_, told)| told.high());
        let least = (top + high.min(list.height) - list.height).max(0.0);
        self.scroll_ease.stop();
        self.scroll_y = self.scroll_y.max(least).min(top).clamp(0.0, most);
    }

    // --- Painting ---

    fn paint_counts(&self, canvas: &mut Canvas, t: &Theme, places: &Places) {
        let area = places.says;
        if let Some(said) = self.empty_text() {
            for (at, part) in WORDS.wrap(said, text::SIDE, area.width).into_iter().enumerate() {
                let y = area.y + space::INNER + at as f32 * Told::line();
                parts::word(canvas, &WORDS, Rect::new(area.x, y, area.width, Told::line()), &said[part], text::SIDE, t.quiet());
            }
            return;
        }
        let Some(bar) = places.bar else { return };
        canvas.rounded_rect(bar, BAR * 0.5, t.filled());
        let counts = [(self.tally.passed, "passed", t.go()), (self.tally.failed, "failed", t.wrong()), (self.tally.skipped, "skipped", t.quiet())];
        let (mut x, mut end) = (bar.x, area.x);
        for (count, word, ink) in counts.into_iter().filter(|(count, ..)| *count > 0) {
            // What failed is seen among thousands that passed.
            let wide = (bar.width * count as f32 / self.tally.total.max(1) as f32).max(BAR);
            let gap = if x > bar.x { space::HAIR } else { 0.0 };
            canvas.rounded_rect(Rect::new(x + gap, bar.y, (wide - gap).min(bar.right() - x - gap).max(0.0), bar.height), BAR * 0.5, ink);
            x += wide;
            if end > area.x {
                end = parts::word(canvas, &WORDS, Rect::new(end, area.y, area.right() - end, area.height), ", ", text::NAME, t.quiet());
                end += space::TIGHT;
            }
            let room = Rect::new(end, area.y, (area.right() - end).max(0.0), area.height);
            end = parts::word(canvas, &WORDS, room, &format!("{count} {word}"), text::NAME, ink);
        }
        // At the right as much as there is room for.
        let room = Rect::new(end + space::GAP, area.y, (area.right() - end - space::GAP).max(0.0), area.height);
        let took = self.status.ended.map(|(took, _)| format_duration(took)).unwrap_or_default();
        let says = match (self.status.running, self.ago.is_empty()) {
            (true, _) => vec![format!("{} to go", counted(self.tally.running, "test")), format!("{} to go", self.tally.running)],
            (false, true) => vec![took],
            (false, false) => vec![format!("{took}, {}", self.ago), took],
        };
        let fits = says.iter().find(|said| WORDS.measure(said, text::SIDE).x <= room.width);
        if let Some(said) = fits {
            parts::word_at_end(canvas, &WORDS, room, said, text::SIDE, t.quiet());
        }
    }

    fn paint_filter(&self, canvas: &mut Canvas, t: &Theme, area: Rect, has_keyboard: bool) {
        if has_keyboard {
            parts::field(canvas, t, area, true, State::Rest);
            parts::ring(canvas, t, area, corner::FIELD);
            let sign = Rect::new(area.x + space::NEAR, area.y, icon::USUAL, area.height);
            parts::sign(canvas, sign, Icon::SEARCH, icon::USUAL, t.quiet());
            parts::typed(canvas, &WORDS, t, Self::filter_room(area), &self.filter, "Filter tests", self.filter.scroll);
            return;
        }
        parts::search(canvas, &WORDS, t, area, (self.filter.text(), "Filter tests", false), self.pointer);
    }

    /// Where the text of the filter stands.
    fn filter_room(area: Rect) -> Rect {
        let x = area.x + space::NEAR + icon::USUAL + space::NEAR;
        Rect::new(x, area.y, (area.right() - space::NEAR - x).max(8.0), area.height)
    }

    fn paint_row(&self, canvas: &mut Canvas, t: &Theme, row: usize, area: Rect, under: Option<Under>) {
        let shown = &self.rows[row];
        let is_over = matches!(under, Some(Under::Row(on) | Under::Play(on)) if on == row);
        let is_chosen = self.selected.as_deref() == Some(shown.key.as_str());
        let glow = if is_over { 1.0 } else { 0.0 };
        if let Target::Part(_) = shown.target {
            if row > 0 {
                parts::rule(canvas, t, area.x, area.y, area.width);
            }
            let place = Rect::new(area.x + space::TIGHT, area.y + space::TIGHT, area.width - space::TIGHT * 2.0, area.height - space::TIGHT * 2.0);
            parts::row(canvas, t, place, is_chosen, glow);
            let words = Rect::new(area.x + SIDE, area.y, area.width - SIDE * 2.0, area.height);
            parts::part(canvas, &WORDS, t, words, &shown.label, &shown.says, shown.is_open == Some(true));
            return;
        }
        parts::row(canvas, t, Rect::new(area.x + space::TIGHT, area.y, area.width - space::TIGHT * 2.0, area.height), is_chosen, glow);
        let name_x = Self::name_x(area, shown.depth);
        let sign = Rect::new(name_x - space::NEAR - icon::USUAL, area.y, icon::USUAL, area.height);
        if let Some(is_open) = shown.is_open {
            let place = Rect::new(sign.x - space::TIGHT - icon::ARROW, area.y, icon::ARROW, area.height);
            // A group has no result of its own, its arrow stands where a test has its sign.
            let is_group = !matches!(shown.target, Target::Test(..));
            parts::fold(canvas, t, if is_group { Rect { x: sign.x + space::HAIR, ..place } } else { place }, is_open);
        }
        if shown.running {
            parts::codicon(canvas, sign, "clock", icon::USUAL, t.held());
        } else {
            match shown.outcome {
                TestOutcome::Passed => parts::sign(canvas, sign, Icon::CHECK, icon::USUAL, t.go()),
                TestOutcome::Failed => parts::sign(canvas, sign, Icon::ERROR, icon::USUAL, t.wrong()),
                TestOutcome::Skipped => parts::sign(canvas, sign, Icon::DASH, icon::USUAL, t.quiet()),
                TestOutcome::NotRun => {}
            }
        }
        let mut room = Rect::new(name_x, area.y, (area.right() - SIDE - name_x).max(0.0), area.height);
        if is_over && self.can_play(row) {
            let place = Self::play_place(area);
            let state = State::over(under == Some(Under::Play(row)));
            parts::button(canvas, &WORDS, t, place, Face::icon(Icon::PLAY), Variant::Ghost, state);
            room.width = (place.x - space::NEAR - room.x).max(0.0);
        } else if !shown.says.is_empty() {
            let start = parts::word_at_end(canvas, &WORDS, room, &shown.says, text::SIDE, t.quiet());
            room.width = (start - space::GAP - room.x).max(0.0);
        }
        let ink = if is_chosen { t.chosen_ink() } else { t.ink() };
        let end = parts::word(canvas, &WORDS, room, &shown.label, text::NAME, ink);
        let rest = Rect::new(end + space::INNER, room.y, (room.right() - end - space::INNER).max(0.0), room.height);
        // Of a word that is cut to its first letters nobody has anything.
        if !shown.beside.is_empty() && rest.width > space::APART {
            parts::word(canvas, &WORDS, rest, &shown.beside, text::SIDE, t.quiet());
        }
    }

    fn paint_told(&self, canvas: &mut Canvas, t: &Theme, area: Rect, told: &Told, under: Option<Under>) {
        let ink = if told.failed { t.wrong() } else { t.ink() };
        for (at, said) in told.lines.iter().enumerate() {
            parts::word(canvas, &WORDS, told.place_at(area, at), said, text::SIDE, ink);
        }
        let mut at = told.lines.len();
        let mut leads = |canvas: &mut Canvas, said: &str, is_link: bool, is_over: bool| {
            let place = told.place_at(area, at);
            at += 1;
            let end = parts::word(canvas, &WORDS, place, said, text::SIDE, if is_link && is_over { t.ink() } else { t.quiet() });
            if is_link && is_over {
                canvas.fill_rect(Rect::new(place.x, place.bottom() - line::MARK, end - place.x, line::THIN), t.quiet());
            }
        };
        if !told.place.is_empty() {
            leads(canvas, &told.place, told.at.is_some(), under == Some(Under::Place));
        }
        for (frame, said) in told.frames.iter().enumerate() {
            leads(canvas, &said.text, said.file.is_some() && said.line > 0, under == Some(Under::Frame(frame)));
        }
        for (does, place) in told.buttons(area) {
            let state = State::over(under == Some(Under::Does(does))).unless_off(self.status.running);
            parts::button(canvas, &WORDS, t, place, Face::text(does.name()), Variant::Secondary, state);
        }
    }

    fn paint_list(&self, canvas: &mut Canvas, t: &Theme, list: Rect) {
        let told = self.told(list);
        let under = self.pointer.and_then(|point| self.under(list, point));
        canvas.clipped(list, |canvas| {
            for row in 0..self.rows.len() {
                let area = self.row_place(list, row, told.as_ref());
                if area.y >= list.bottom() {
                    break;
                }
                if area.bottom() > list.y {
                    self.paint_row(canvas, t, row, area, under);
                }
            }
            if let Some(chosen) = &told {
                self.paint_told(canvas, t, self.told_place(list, chosen), &chosen.1, under);
            }
        });
    }

    // --- What is pressed ---

    /// Without any test there is nothing to run, once they were looked for.
    fn is_off(&self, press: Press) -> bool {
        press == Press::All && self.tally.total == 0 && (self.status.discovered || self.status.discovering)
    }

    fn press(&mut self, press: Press) {
        self.actions.push(match press {
            Press::All => TestPanelAction::RunAll,
            Press::Failed => TestPanelAction::RunFailed,
            Press::Stop => TestPanelAction::Cancel,
        });
    }

    fn does(&mut self, row: usize, does: Does) {
        if self.status.running {
            return;
        }
        let action = match does {
            Does::Debug => self.debug_of(row),
            Does::Again => self.run_of(row, false),
        };
        self.actions.extend(action);
    }

    /// Opens the test of a row in its file.
    fn open(&mut self, row: usize) {
        let Some(Target::Test(p, s, t) | Target::Case(p, s, t, _)) = self.rows.get(row).map(|row| row.target) else {
            return;
        };
        let test = self.test(p, s, t);
        let action = test.and_then(|test| Some(TestPanelAction::Open { path: test.file.clone()?, line: test.line.max(1) }));
        self.actions.extend(action);
    }

    fn pressed(&mut self, ctx: &mut EventCtx, places: &Places, point: Vec2, event: &Event) {
        if let Some((press, _)) = places.buttons.iter().find(|(_, area)| area.contains(point)) {
            if !self.is_off(*press) {
                self.press(*press);
            }
            return;
        }
        if let Some(area) = places.filter.filter(|area| area.contains(point)) {
            if !self.is_filtering && !self.filter.is_empty() && point.x > area.right() - area.height {
                self.filter.set_text(String::new());
                return self.rebuild();
            }
            let selects = event.modifiers.shift && self.is_filtering;
            self.is_filtering = true;
            self.filter.move_to(self.filter.place_at(&WORDS, text::NAME, point.x - Self::filter_room(area).x), selects);
            self.is_marking = true;
            ctx.capture();
            return;
        }
        self.is_filtering = false;
        let told = self.told(places.list);
        match self.under(places.list, point) {
            Some(Under::Does(does)) => {
                if let Some((row, _)) = told {
                    self.does(row, does);
                }
            }
            Some(Under::Place) => {
                let at = told.and_then(|(_, told)| told.at.clone());
                self.actions.extend(at.map(|(path, line)| TestPanelAction::Open { path, line }));
            }
            Some(Under::Frame(frame)) => {
                let frame = told.and_then(|(_, told)| told.frames.get(frame).cloned());
                self.actions.extend(frame.and_then(|frame| Some(TestPanelAction::Open { path: frame.file?, line: frame.line })));
            }
            Some(Under::Play(row)) => {
                self.choose(row);
                self.does(row, Does::Again);
            }
            Some(Under::Row(row)) => {
                self.choose(row);
                let key = self.rows[row].key.clone();
                let before = self.last_click.replace((key.clone(), event.time));
                let is_double = before.is_some_and(|(last, at)| last == key && event.time - at < DOUBLE_CLICK_SECS);
                match (self.rows[row].target, is_double) {
                    (Target::Part(_) | Target::Project(_) | Target::Suite(..), _) => self.toggle(row),
                    (Target::Test(..) | Target::Case(..), true) => self.does(row, Does::Again),
                    (Target::Test(..), false) if self.rows[row].is_open.is_some() && point.x < Self::name_x(places.list, self.rows[row].depth) => {
                        self.toggle(row);
                    }
                    (Target::Test(..) | Target::Case(..), false) => self.open(row),
                }
            }
            None => {}
        }
    }

    fn moved(&mut self, ctx: &mut EventCtx, places: &Places, point: Vec2) {
        if self.is_marking && let Some(area) = places.filter {
            let room = Self::filter_room(area);
            self.filter.move_to(self.filter.place_at(&WORDS, text::NAME, point.x - room.x), true);
            self.filter.keep_caret_in(&WORDS, text::NAME, room.width);
            ctx.redraw();
            return;
        }
        // Drawn again only when something else is under it.
        let under = |panel: &Self| {
            let point = panel.pointer?;
            let button = places.buttons.iter().position(|(_, area)| area.contains(point));
            let filter = places.filter.filter(|area| area.contains(point)).map(|area| point.x > area.right() - area.height);
            Some((button, filter, panel.under(places.list, point)))
        };
        let before = under(self);
        self.pointer = ctx.bounds.contains(point).then_some(point);
        if under(self) != before {
            ctx.redraw();
        }
    }

    /// Goes to the next row, or to the one before.
    fn step(&mut self, list: Rect, forward: bool) {
        let last = self.rows.len().saturating_sub(1);
        let to = match (self.selected_row(), forward) {
            (None, _) => 0,
            (Some(row), true) => (row + 1).min(last),
            (Some(row), false) => row.saturating_sub(1),
        };
        self.choose(to);
        self.reveal(list);
    }

    fn filter_changed(&mut self) {
        self.scroll_y = 0.0;
        self.rebuild();
    }

    fn insert(&mut self, places: &Places, typed: &str) {
        self.filter.insert(typed);
        if let Some(area) = places.filter {
            self.filter.keep_caret_in(&WORDS, text::NAME, Self::filter_room(area).width);
        }
        self.filter_changed();
    }

    fn filter_key(&mut self, ctx: &mut EventCtx, places: &Places, key: Key, mods: Modifiers) -> bool {
        match key {
            Key::Escape if self.filter.is_empty() => self.is_filtering = false,
            Key::Escape => {
                self.filter.set_text(String::new());
                self.filter_changed();
            }
            Key::Enter | Key::KeypadEnter | Key::Down => {
                self.is_filtering = false;
                if self.selected.is_none() {
                    self.step(places.list, true);
                }
            }
            Key::C | Key::X if mods.primary() => {
                let marked = self.filter.selected_text().to_owned();
                if !marked.is_empty() {
                    ctx.copy_text(marked);
                    if key == Key::X {
                        self.insert(places, "");
                    }
                }
            }
            _ => {
                let before = self.filter.text().to_owned();
                if !self.filter.key(key, mods) {
                    return false;
                }
                if let Some(area) = places.filter {
                    self.filter.keep_caret_in(&WORDS, text::NAME, Self::filter_room(area).width);
                }
                if self.filter.text() != before {
                    self.filter_changed();
                }
            }
        }
        true
    }

    fn list_key(&mut self, ctx: &mut EventCtx, places: &Places, key: Key, mods: Modifiers) -> bool {
        let row = self.selected_row();
        match key {
            Key::Up if places.filter.is_some() && row.is_none_or(|row| row == 0) => self.focus_filter(),
            Key::Up => self.step(places.list, false),
            Key::Down => self.step(places.list, true),
            Key::Home | Key::End if !self.rows.is_empty() => {
                self.choose(if key == Key::Home { 0 } else { self.rows.len() - 1 });
                self.reveal(places.list);
            }
            Key::Left | Key::Right => {
                let Some(row) = row else { return true };
                match self.rows[row].is_open {
                    Some(is_open) if is_open != (key == Key::Right) => self.toggle(row),
                    // From what is in a group to the group, and from there to its part.
                    _ if key == Key::Left => {
                        let holds = |above: &Row| match (above.target, self.rows[row].target) {
                            (Target::Part(_), of) => !matches!(of, Target::Part(_)),
                            (_, Target::Part(_)) => false,
                            _ => above.is_open.is_some() && above.depth < self.rows[row].depth,
                        };
                        if let Some(above) = self.rows[..row].iter().rposition(holds) {
                            self.choose(above);
                            self.reveal(places.list);
                        }
                    }
                    _ => {}
                }
            }
            Key::Enter | Key::KeypadEnter | Key::Space => match row {
                Some(row) if matches!(self.rows[row].target, Target::Part(_)) => self.toggle(row),
                Some(row) if key != Key::Space => {
                    // One that the debugger can't run says so to whoever asks for it with the keys.
                    let action = if mods.primary() { self.debug_of(row).or_else(|| self.run_of(row, true)) } else { self.run_of(row, false) };
                    self.actions.extend(action.filter(|_| !self.status.running));
                }
                _ => return row.is_some(),
            },
            Key::C if mods.primary() => match row.and_then(|row| self.failure(row)) {
                Some(said) => ctx.copy_text(said),
                None => return false,
            },
            Key::F5 => self.actions.push(TestPanelAction::Refresh),
            _ => return false,
        }
        true
    }

    /// What a test said when it failed, with the calls that led there.
    fn failure(&self, row: usize) -> Option<String> {
        let (Target::Test(p, s, t) | Target::Case(p, s, t, _)) = self.rows.get(row)?.target else {
            return None;
        };
        let test = self.test(p, s, t)?;
        let case = if let Target::Case(.., c) = self.rows[row].target { test.cases.get(c) } else { None };
        let (message, frames) = case.map_or((&test.message, &test.frames), |case| (&case.message, &case.frames));
        let said: Vec<&str> = std::iter::once(message.trim_end()).chain(frames.iter().map(|frame| frame.text.as_str())).filter(|said| !said.is_empty()).collect();
        (!said.is_empty()).then(|| format!("{}\n{}", test.full_name, said.join("\n")))
    }
}

/// The count of a group goes to its row, and one without any test isn't shown.
fn finish_group(rows: &mut Vec<Row>, at: usize, count: usize, is_it: impl Fn(Target) -> bool) {
    if rows.get(at).is_some_and(|row| is_it(row.target)) {
        if count == 0 {
            rows.truncate(at);
        } else {
            rows[at].says = count.to_string();
        }
    }
}

/// The name without what each test of a language begins with.
fn shown_name(kind: TestKind, name: &str) -> &str {
    match kind {
        TestKind::Hidl | TestKind::Python => name.strip_prefix("test_").filter(|rest| !rest.is_empty()).unwrap_or(name),
        _ => name,
    }
}

/// How a group is called: a script by its file with the folder beside it, everything else as its language calls it.
fn suite_label(project: &ProjectView, suite: &SuiteView) -> (String, String) {
    let (name, folder) = match project.kind {
        TestKind::Hidl | TestKind::Python | TestKind::JavaScript | TestKind::Go | TestKind::D => suite.name.rsplit_once(['/', '\\']).map_or((suite.name.as_str(), ""), |(folder, name)| (name, folder)),
        TestKind::Rust | TestKind::Dotnet | TestKind::Java | TestKind::CTest => (suite.name.as_str(), ""),
    };
    // The tests that stand at the top of a crate are in no module.
    let name = if name.is_empty() || name == "." { project.name.as_str() } else { name };
    (name.to_owned(), folder.to_owned())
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

impl Widget for TestExplorerPanel {
    fn context_menu_at(&self, bounds: Rect, point: Vec2) -> Vec<ContextMenuEntry> {
        let list = self.places(bounds).list;
        let row = match self.under(list, point) {
            Some(Under::Row(row) | Under::Play(row)) => Some(row),
            Some(Under::Does(_) | Under::Place | Under::Frame(_)) => self.selected_row(),
            None => None,
        };
        let idle = !self.status.running;
        let mut entries = Vec::new();
        if let Some(row) = row {
            let mut entry = |id: &str, label: &str, key: &str, enabled: bool| {
                entries.push(ContextMenuEntry::new(format!("{id}:{row}"), label).with_shortcut(key).with_enabled(enabled));
            };
            if self.run_of(row, false).is_some() {
                entry("run", "Run", "Enter", idle);
            }
            if self.debug_of(row).is_some() {
                entry("debug", "Debug", "Ctrl+Enter", idle);
            }
            if let Target::Test(p, s, t) | Target::Case(p, s, t, _) = self.rows[row].target
                && self.test(p, s, t).is_some_and(|test| test.file.is_some())
            {
                entry("open", "Go to Test", "", true);
            }
            if self.failure(row).is_some() {
                entry("copy", "Copy Failure", "Ctrl+C", true);
            }
        }
        let has_more = !entries.is_empty();
        entries.push(ContextMenuEntry::new("refresh:0", "Refresh Tests").with_shortcut("F5").with_separator_before(has_more));
        entries.push(ContextMenuEntry::new("collapse:0", "Collapse All"));
        entries
    }

    fn on_context_menu_action(&mut self, id: &str, ctx: &mut EventCtx) -> bool {
        let Some((does, row)) = id.split_once(':').and_then(|(does, row)| Some((does, row.parse::<usize>().ok()?))) else {
            return false;
        };
        match does {
            "run" => self.does(row, Does::Again),
            "debug" => self.does(row, Does::Debug),
            "open" => self.open(row),
            "copy" => {
                if let Some(said) = self.failure(row) {
                    ctx.copy_text(said);
                }
            }
            "refresh" => self.actions.push(TestPanelAction::Refresh),
            "collapse" => self.collapse_all(),
            _ => return false,
        }
        if !self.actions.is_empty() {
            ctx.emit(Action::Custom(ACTION_ID.into()));
        }
        ctx.redraw();
        true
    }

    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        Vec2::new(available.x.max(220.0), available.y.max(160.0))
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let places = self.places(ctx.bounds);
        ctx.canvas.fill_rect(ctx.bounds, ctx.theme.panel());
        let end = places.buttons.iter().map(|(_, area)| area.x).fold(places.head.right(), f32::min) - space::INNER;
        parts::head(ctx.canvas, ctx.theme, places.head, "Tests", end);
        let (t, has_keyboard) = (ctx.theme, ctx.focused);
        let canvas = &mut *ctx.canvas;
        for (press, area) in &places.buttons {
            let state = State::over(self.pointer.is_some_and(|point| area.contains(point))).unless_off(self.is_off(*press));
            parts::button(canvas, &WORDS, t, *area, press.face(), press.weight(), state);
        }
        self.paint_counts(canvas, t, &places);
        if let Some(area) = places.filter {
            self.paint_filter(canvas, t, area, has_keyboard && self.is_filtering);
        }
        if !self.rows.is_empty() {
            parts::rule(canvas, t, places.list.x, places.list.y - line::THIN, places.list.width);
            self.paint_list(canvas, t, places.list);
        }
    }

    fn focusable(&self) -> bool {
        true
    }

    fn accepts_scroll(&self) -> bool {
        true
    }

    fn accepts_text(&self) -> bool {
        self.is_filtering
    }

    fn tooltip_at(&self, bounds: Rect, point: Vec2) -> Option<String> {
        let places = self.places(bounds);
        if let Some((press, _)) = places.buttons.iter().find(|(_, area)| area.contains(point)) {
            return Some(match press {
                Press::All if self.status.keys.is_empty() => "Run all tests".to_owned(),
                Press::All => format!("Run all tests ({})", self.status.keys),
                Press::Failed => "Run those that failed".to_owned(),
                Press::Stop => "Stop the run, what is done keeps its result".to_owned(),
            });
        }
        match self.under(places.list, point)? {
            Under::Row(row) => match self.rows[row].target {
                Target::Test(p, s, t) => {
                    let test = self.test(p, s, t)?;
                    Some(test.scene.as_ref().map_or_else(|| test.full_name.clone(), |scene| format!("{} in {scene}", test.full_name)))
                }
                Target::Suite(p, s) => Some(self.projects.get(p)?.suites.get(s)?.name.clone()).filter(|name| !name.is_empty()),
                _ => None,
            },
            Under::Play(_) => Some("Run (Enter)".to_owned()),
            Under::Does(Does::Debug) => {
                let action = self.debug_of(self.selected_row()?)?;
                let is_watched = matches!(action, TestPanelAction::WatchItFail { .. });
                Some(if is_watched { "Runs it to the line where it fails, from there you can step back" } else { "Runs it in the debugger" }.to_owned())
            }
            Under::Does(Does::Again) | Under::Place | Under::Frame(_) => None,
        }
    }

    fn tick(&mut self, ctx: &mut EventCtx, dt: f32) {
        if self.scroll_ease.needs_frame() || self.scroll_ease.goal.is_some() {
            let list = self.places(ctx.bounds).list;
            let most = self.most_scroll(list, self.told(list).as_ref());
            self.scroll_ease.clamp(most);
            self.scroll_ease.take_needs_frame();
            let next = self.scroll_ease.step(self.scroll_y, dt, 1.0).clamp(0.0, most);
            if next != self.scroll_y {
                self.scroll_y = next;
                ctx.redraw();
            }
            if self.scroll_ease.needs_frame() || self.scroll_ease.goal.is_some() {
                ctx.request_smooth();
            }
        }
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        let places = self.places(ctx.bounds);
        match &event.event {
            InputEvent::MouseMotion(point) => self.moved(ctx, &places, *point),
            InputEvent::Scroll(scroll) if places.list.contains(event.mouse) => {
                let most = self.most_scroll(places.list, self.told(places.list).as_ref());
                self.scroll_y = self.scroll_y.min(most);
                if scroll.unit == ScrollUnit::Lines {
                    self.scroll_ease.wheel(self.scroll_y, -scroll.delta.y * 3.0 * ROW, most);
                    ctx.request_smooth();
                } else {
                    let delta = scroll.pixels(places.list.size()).y;
                    self.scroll_y = (self.scroll_y - delta).clamp(0.0, most);
                    self.scroll_ease.stop();
                    ctx.redraw();
                }
                ctx.consume();
            }
            InputEvent::Pointer(pointer) => match pointer.phase {
                Phase::Move => self.moved(ctx, &places, pointer.position),
                Phase::Down if pointer.button == MouseButton::Left && ctx.bounds.contains(pointer.position) => {
                    ctx.focus();
                    ctx.consume();
                    ctx.redraw();
                    self.pressed(ctx, &places, pointer.position, event);
                }
                Phase::Up | Phase::Cancel if std::mem::take(&mut self.is_marking) => ctx.release(),
                _ => {}
            },
            InputEvent::Text(typed) | InputEvent::Paste(typed) if ctx.focused && self.is_filtering => {
                let typed: String = typed.chars().filter(|c| !c.is_control()).collect();
                if !typed.is_empty() {
                    self.insert(&places, &typed);
                    ctx.consume();
                    ctx.redraw();
                }
            }
            InputEvent::Key { key, down: true, .. } if ctx.focused => {
                let is_taken = if self.is_filtering {
                    self.filter_key(ctx, &places, *key, event.modifiers)
                } else {
                    self.list_key(ctx, &places, *key, event.modifiers)
                };
                if is_taken {
                    ctx.consume();
                    ctx.redraw();
                }
            }
            _ => {}
        }
        if !self.actions.is_empty() {
            ctx.emit(Action::Custom(ACTION_ID.to_owned()));
        }
    }

    fn cursor(&self, bounds: Rect, point: Vec2) -> Option<Cursor> {
        let places = self.places(bounds);
        if self.is_marking || places.filter.is_some_and(|area| area.contains(point)) {
            return Some(Cursor::Text);
        }
        let can_press = places.buttons.iter().any(|(_, area)| area.contains(point)) || self.under(places.list, point).is_some();
        bounds.contains(point).then_some(if can_press { Cursor::Pointer } else { Cursor::Default })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use horizon_input::{InputState, Pointer};
    use horizon_ui::{Ui, WidgetId};

    struct Shown {
        ui: Ui,
        input: InputState,
        id: WidgetId,
        area: Rect,
    }

    impl Shown {
        fn new(projects: Vec<ProjectView>, running: bool) -> Self {
            let mut ui = Ui::new();
            let id = ui.add(TestExplorerPanel::new());
            let mut shown = Self { ui, input: InputState::default(), id, area: Rect::new(0.0, 0.0, 372.0, 700.0) };
            shown.frame();
            shown.ui.set_focus(Some(id));
            shown.told(projects, running);
            shown
        }

        fn told(&mut self, projects: Vec<ProjectView>, running: bool) {
            let ended = (!running).then(|| (Duration::from_millis(12_800), Instant::now()));
            let status = PanelStatus { running, discovering: false, discovered: true, ended, keys: "Ctrl+R A".to_owned() };
            self.panel().set_data(projects, status);
            self.frame();
        }

        fn panel(&mut self) -> &mut TestExplorerPanel {
            self.ui.get_mut(self.id).expect("the panel")
        }

        fn places(&mut self) -> Places {
            let area = self.area;
            self.panel().places(area)
        }

        fn frame(&mut self) {
            self.ui.update(&self.input, self.area, 0.016);
            self.input.end_frame();
            self.ui.draw(&mut Canvas::new(), 1.0);
        }

        fn key(&mut self, key: Key) {
            self.input.push(InputEvent::key(key, true));
            self.input.push(InputEvent::key(key, false));
            self.frame();
        }

        fn click(&mut self, point: Vec2) -> Vec<TestPanelAction> {
            for phase in [Phase::Down, Phase::Up] {
                self.input.push(InputEvent::Pointer(Pointer::mouse(phase, point, MouseButton::Left)));
                self.frame();
            }
            self.panel().drain_actions()
        }

        /// The rows as they read, one that is chosen with a star before it.
        fn reads(&mut self) -> Vec<String> {
            let panel = self.panel();
            let read = |row: &Row| {
                let star = if panel.selected.as_ref() == Some(&row.key) { "*" } else { "" };
                let said = [row.label.as_str(), &row.beside, &row.says];
                format!("{star}{}{}", "  ".repeat(row.depth), said.into_iter().filter(|said| !said.is_empty()).collect::<Vec<_>>().join(" | "))
            };
            panel.rows.iter().map(read).collect()
        }

        fn row(&mut self, label: &str) -> Vec2 {
            let list = self.places().list;
            let panel = self.panel();
            let row = panel.rows.iter().position(|row| row.label == label).expect("a row");
            panel.row_place(list, row, panel.told(list).as_ref()).center()
        }
    }

    fn test(suite: &str, name: &str, outcome: TestOutcome) -> TestView {
        let failed = outcome == TestOutcome::Failed;
        let file = PathBuf::from(suite);
        let frame = StackFrame { text: format!("{suite}:19"), file: Some(file.clone()), line: 19 };
        TestView {
            key: format!("game {suite} {name}"),
            full_name: format!("{suite}::{name}"),
            name: name.to_owned(),
            scene: None,
            outcome,
            running: false,
            duration: (outcome != TestOutcome::NotRun).then(|| Duration::from_millis(400)),
            ticks: None,
            message: if failed { "coins is 0, not 1".to_owned() } else { String::new() },
            frames: if failed { vec![frame] } else { Vec::new() },
            file: Some(file),
            line: 4,
            cases: Vec::new(),
        }
    }

    fn project(suites: &[(&str, &[(&str, TestOutcome)])]) -> ProjectView {
        let suite = |(name, tests): &(&str, &[(&str, TestOutcome)])| SuiteView {
            key: format!("game suite {name}"),
            name: (*name).to_owned(),
            tests: tests.iter().map(|(test_name, outcome)| test(name, test_name, *outcome)).collect(),
        };
        ProjectView { id: "game".to_owned(), name: "game".to_owned(), kind: TestKind::Hidl, running: false, suites: suites.iter().map(suite).collect() }
    }

    use TestOutcome::{Failed, NotRun, Passed, Skipped};

    const DOORS: &str = "scripts/Doors.hor";

    #[test]
    fn what_failed_stands_first_with_what_it_said() {
        let one = project(&[(DOORS, &[("test_open", Passed), ("test_shut", Failed), ("test_lock", Skipped), ("test_key", NotRun)])]);
        let mut shown = Shown::new(vec![one.clone()], true);
        shown.told(vec![one], false);
        let all = ["Failed | 1", "*shut | 400 ms", "Passed | 1 in 400 ms", "open | 400 ms", "Skipped | 1", "lock | 400 ms", "Not Run | 1", "key"];
        assert_eq!(shown.reads(), all, "one file needs no row of its own");

        let list = shown.places().list;
        let (row, told) = shown.panel().told(list).expect("the reason");
        assert_eq!((row, told.lines.as_slice(), told.place.as_str()), (1, &["coins is 0, not 1".to_owned()][..], "Doors.hor, line 19"));
        assert_eq!(told.does, [Does::Debug, Does::Again]);
        assert!(told.frames.is_empty(), "the place is said once");
    }

    #[test]
    fn a_test_in_a_scene_says_how_far_the_game_came_and_has_no_debugger() {
        let mut one = project(&[(DOORS, &[("test_shut", Failed)])]);
        let test = &mut one.suites[0].tests[0];
        (test.scene, test.ticks) = (Some("scenes.Level".to_owned()), Some(384));
        let mut shown = Shown::new(vec![one.clone()], true);
        shown.told(vec![one], false);
        let list = shown.places().list;
        let (_, told) = shown.panel().told(list).expect("the reason");
        assert_eq!(told.place, "Doors.hor, line 19, after 384 ticks in scenes.Level");
        assert_eq!(told.does, [Does::Again]);
    }

    #[test]
    fn a_test_goes_to_the_part_of_its_result_and_stays_chosen() {
        let mut shown = Shown::new(vec![project(&[(DOORS, &[("test_open", Passed), ("test_shut", Failed)])])], true);
        shown.told(vec![project(&[(DOORS, &[("test_open", Passed), ("test_shut", Failed)])])], false);
        assert_eq!(shown.reads()[1], "*shut | 400 ms");
        shown.told(vec![project(&[(DOORS, &[("test_open", Passed), ("test_shut", Passed)])])], false);
        assert_eq!(shown.reads(), ["Passed | 2 in 800 ms", "open | 400 ms", "*shut | 400 ms"]);
    }

    #[test]
    fn files_have_a_row_only_where_there_are_several() {
        let two = project(&[(DOORS, &[("test_open", Passed), ("test_shut", Failed)]), ("scripts/ui/Bar.hor", &[("test_full", Passed)])]);
        let mut shown = Shown::new(vec![two], false);
        let expected = [
            "Failed | 1",
            "shut | Doors.hor | 400 ms",
            "Passed | 2 in 800 ms",
            "Doors.hor | scripts | 1",
            "  open | 400 ms",
            "Bar.hor | scripts/ui | 1",
            "  full | 400 ms",
        ];
        assert_eq!(shown.reads(), expected);

        // A fold holds while the results change.
        let on = shown.row("Bar.hor");
        shown.click(on);
        assert_eq!(shown.reads().len(), 6);
        shown.panel().collapse_all();
        assert_eq!(shown.reads(), ["Failed | 1", "shut | Doors.hor | 400 ms", "Passed | 2 in 800 ms"], "what failed stays open");
    }

    #[test]
    fn the_filter_finds_a_test_in_what_is_folded() {
        let names: Vec<(String, TestOutcome)> = (0..20).map(|at| (format!("test_{at}_of_many"), Passed)).collect();
        let tests: Vec<(&str, TestOutcome)> = names.iter().map(|(name, outcome)| (name.as_str(), *outcome)).collect();
        let mut shown = Shown::new(vec![project(&[(DOORS, &tests), ("Bar.hor", &[("test_full", Passed)])])], false);
        assert!(shown.places().filter.is_some(), "so many need a field");
        shown.panel().collapse_all();
        shown.panel().focus_filter();
        shown.input.push(InputEvent::Text("17_".to_owned()));
        shown.frame();
        assert_eq!(shown.reads(), ["Passed | 1 in 400 ms", "Doors.hor | scripts | 1", "  17_of_many | 400 ms"]);
        shown.input.push(InputEvent::Text("x".to_owned()));
        shown.frame();
        assert!(shown.reads().is_empty() && shown.panel().empty_text().is_some());
        shown.key(Key::Escape);
        assert_eq!(shown.panel().filter(), "");
    }

    #[test]
    fn what_is_pressed_is_done() {
        let one = project(&[(DOORS, &[("test_open", Passed), ("test_shut", Failed)])]);
        let mut shown = Shown::new(vec![one.clone()], true);
        let stop = shown.places().buttons[0];
        assert_eq!((stop.0, shown.click(stop.1.center())), (Press::Stop, vec![TestPanelAction::Cancel]));

        shown.told(vec![one], false);
        for (press, area) in shown.places().buttons {
            let asked = if press == Press::All { TestPanelAction::RunAll } else { TestPanelAction::RunFailed };
            assert_eq!(shown.click(area.center()), [asked]);
        }
        let list = shown.places().list;
        let panel = shown.panel();
        let chosen = panel.told(list).expect("what failed is chosen");
        let area = panel.told_place(list, &chosen);
        let (buttons, place) = (chosen.1.buttons(area), chosen.1.place_at(area, chosen.1.lines.len()));
        let watch = TestPanelAction::WatchItFail { path: DOORS.into(), function: "test_shut".to_owned() };
        assert_eq!(shown.click(buttons[0].1.center()), [watch]);
        let run = TestPanelAction::Run { project: "game".to_owned(), names: Some(vec![format!("{DOORS}::test_shut")]), what: "test_shut".to_owned() };
        assert_eq!(shown.click(buttons[1].1.center()), [run.clone()]);
        assert_eq!(shown.click(Vec2::new(place.x + 4.0, place.center().y)), [TestPanelAction::Open { path: DOORS.into(), line: 19 }]);
        shown.key(Key::Enter);
        assert_eq!(shown.panel().drain_actions(), [run]);

        let open = shown.row("open");
        assert_eq!(shown.click(open), [TestPanelAction::Open { path: DOORS.into(), line: 4 }]);
        assert_eq!(shown.reads().iter().find(|row| row.starts_with('*')).map(String::as_str), Some("*open | 400 ms"));
    }

    #[test]
    fn what_somebody_reads_stays_when_tests_come_in_above() {
        let names: Vec<String> = (0..60).map(|at| format!("test_{at}")).collect();
        let with = |failed: usize| {
            let tests: Vec<_> = names.iter().enumerate().map(|(at, name)| (name.as_str(), if at < failed { Failed } else { Passed })).collect();
            vec![project(&[(DOORS, &tests)])]
        };
        let mut shown = Shown::new(with(0), true);
        shown.panel().scroll_y = PART + ROW * 20.0 + 5.0;
        let before = shown.row("40").y;
        shown.told(with(5), true);
        assert_eq!(shown.row("40").y, before);
    }

    #[test]
    fn nothing_lies_over_anything_else() {
        let many: Vec<(&str, TestOutcome)> = vec![("test_a_name_that_is_much_longer_than_any_panel_is_wide", Failed); 14];
        for (projects, running) in [
            (Vec::new(), false),
            (vec![project(&[(DOORS, &many)])], false),
            (vec![project(&[(DOORS, &many)])], true),
            (vec![project(&[(DOORS, &[("test_key", NotRun)])])], false),
        ] {
            for wide in [220.0, 372.0, 700.0] {
                let mut shown = Shown::new(projects.clone(), true);
                shown.told(projects.clone(), running);
                shown.area = Rect::new(0.0, 0.0, wide, 500.0);
                shown.frame();
                let places = shown.places();
                let mut parts: Vec<Rect> = places.buttons.iter().map(|(_, area)| *area).collect();
                parts.extend(places.bar.into_iter().chain(places.filter).chain([places.says, places.list]).filter(|area| area.height > 0.0));
                for (at, area) in parts.iter().enumerate() {
                    assert!(area.x >= 0.0 && area.right() <= wide && area.bottom() <= 500.0, "{area:?} at {wide}");
                    for other in &parts[at + 1..] {
                        let is_apart = area.right() <= other.x || other.right() <= area.x || area.bottom() <= other.y || other.bottom() <= area.y;
                        assert!(is_apart, "{area:?} and {other:?} at {wide}");
                    }
                }
                let panel = shown.panel();
                if let Some(chosen) = panel.told(places.list) {
                    let area = panel.told_place(places.list, &chosen);
                    let buttons = chosen.1.buttons(area);
                    let lines = chosen.1.lines.len() + usize::from(!chosen.1.place.is_empty());
                    assert!(buttons.iter().all(|(_, button)| button.right() <= wide && button.bottom() <= area.bottom()), "{buttons:?} at {wide}");
                    assert!(chosen.1.place_at(area, lines - 1).bottom() <= buttons[0].1.y);
                }
            }
        }
    }
}
