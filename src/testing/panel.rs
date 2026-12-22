//! The Test Explorer widget (C# `HexTestExplorer.Rows.cs`, `.Search.cs`): a toolbar of Codicon
//! buttons (Run All, Run Failed, Run Selected, Refresh, Collapse All, Stop), a filter input, the
//! tree of projects, suites and tests with pass, fail, running and skipped icons and a duration
//! readout, and under it the selected test's failure message and its stack with every
//! `file:line` a click that opens the file.
//!
//! A real `horizon_ui::Widget`, painted like the Problems panel next to it. It owns no process:
//! it is handed [`ProjectView`]s ([`super::TestController::snapshot`]) and says what was asked
//! as [`TestPanelAction`]s the host drains.

use std::collections::HashSet;
use std::path::PathBuf;
use std::time::Duration;

use glam::Vec2;
use horizon_core::{Color, Rect};
use horizon_graphics::{Canvas, Font, TextOptions};
use horizon_input::{Event, InputEvent, Key, MouseButton, Phase};
use horizon_ui::{Action, Cursor, EventCtx, Paint, Widget};

use super::model::{StackFrame, TestKind, TestOutcome, format_duration};
use crate::theme::icon_char;

/// The `Action::Custom` the panel emits when it has [`TestPanelAction`]s to drain.
pub const ACTION_ID: &str = "test-explorer";

const ROW_H: f32 = 22.0;
const HEADER_H: f32 = horizon_ui::theme::ThemeMetrics::PANE_HEADER_H;
const FILTER_H: f32 = 28.0;
const BUTTON: f32 = 28.0;
const FONT_PX: f32 = 12.5;
const SMALL_PX: f32 = 11.0;
const ICON_PX: f32 = 14.0;
const PAD_X: f32 = 8.0;
const INDENT: f32 = 14.0;
/// Two presses on the same row this close are a double press.
const DOUBLE_PRESS: f64 = 0.45;
const DETAIL_MAX_H: f32 = 190.0;
const DETAIL_LINE_H: f32 = 17.0;

// ---------------------------------------------------------------------------------------------
// What the controller hands the panel
// ---------------------------------------------------------------------------------------------

/// One case of a theory (or one framework's run of a test).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaseView {
    pub name: String,
    pub outcome: TestOutcome,
    pub duration: Option<Duration>,
    pub message: String,
    pub frames: Vec<StackFrame>,
}

/// One test row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestView {
    pub key: String,
    pub full_name: String,
    pub name: String,
    pub outcome: TestOutcome,
    /// A run going has still to say how it came out; the row keeps its last outcome with a clock.
    pub running: bool,
    pub duration: Option<Duration>,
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

/// A test project.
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
    /// Debug this failed HIDL test file with its history recorded, to stop at the failure.
    WatchItFail {
        path: PathBuf,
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

// ---------------------------------------------------------------------------------------------
// Rows
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Status {
    NotRun,
    Passed,
    Failed,
    Skipped,
    Running,
}

impl Status {
    fn of(outcome: TestOutcome, running: bool) -> Self {
        if running {
            return Self::Running;
        }
        match outcome {
            TestOutcome::NotRun => Self::NotRun,
            TestOutcome::Passed => Self::Passed,
            TestOutcome::Failed => Self::Failed,
            TestOutcome::Skipped => Self::Skipped,
        }
    }

    const fn icon(self) -> &'static str {
        match self {
            Self::NotRun => "circle_large_outline",
            Self::Passed => "pass",
            Self::Failed => "error",
            Self::Skipped => "circle_slash",
            Self::Running => "clock",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Target {
    Project(usize),
    Suite(usize, usize),
    Test(usize, usize, usize),
    Case(usize, usize, usize, usize),
    Empty,
}

#[derive(Debug, Clone)]
struct Row {
    key: String,
    depth: usize,
    target: Target,
    label: String,
    detail: String,
    icon: &'static str,
    status: Status,
    /// `None` for a leaf, otherwise whether its children are shown.
    expanded: Option<bool>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Tally {
    total: usize,
    passed: usize,
    failed: usize,
    skipped: usize,
    running: usize,
}

impl Tally {
    fn add_test(&mut self, test: &TestView) {
        self.total += 1;
        if test.running {
            self.running += 1;
        }
        match test.outcome {
            TestOutcome::Passed => self.passed += 1,
            TestOutcome::Failed => self.failed += 1,
            TestOutcome::Skipped => self.skipped += 1,
            TestOutcome::NotRun => {}
        }
    }

    fn status(&self) -> Status {
        if self.failed > 0 {
            Status::Failed
        } else if self.running > 0 {
            Status::Running
        } else if self.total > 0 && self.passed == self.total {
            Status::Passed
        } else if self.total > 0 && self.passed + self.skipped == self.total && self.passed > 0 {
            Status::Passed
        } else if self.total > 0 && self.skipped == self.total {
            Status::Skipped
        } else {
            Status::NotRun
        }
    }
}

/// What the controller says about itself, for the buttons.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PanelStatus {
    pub running: bool,
    pub discovering: bool,
    pub discovered: bool,
    pub any_failed: bool,
    pub running_what: String,
}

/// Buttons of the toolbar, left to right.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Button {
    RunAll,
    RunFailed,
    RunSelected,
    Refresh,
    CollapseAll,
    Stop,
}

/// The Test Explorer.
pub struct TestExplorerPanel {
    projects: Vec<ProjectView>,
    status: PanelStatus,
    filter: String,
    filter_focus: bool,
    /// Caret in the filter, in characters.
    filter_caret: usize,
    /// Nodes (project, suite, test with cases) the user shut.
    collapsed: HashSet<String>,
    /// Projects already seen, so a big first load starts with its suites shut.
    seen_projects: HashSet<String>,
    selected: Option<String>,
    rows: Vec<Row>,
    tally: Tally,
    scroll_y: f32,
    detail_scroll: f32,
    scroll_ease: horizon_ui::motion::ScrollEase,
    detail_ease: horizon_ui::motion::ScrollEase,
    hover_row: Option<usize>,
    hover_button: Option<usize>,
    hover_frame: Option<usize>,
    last_press: Option<(String, f64)>,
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
            filter: String::new(),
            filter_focus: false,
            filter_caret: 0,
            collapsed: HashSet::new(),
            seen_projects: HashSet::new(),
            selected: None,
            rows: Vec::new(),
            tally: Tally::default(),
            scroll_y: 0.0,
            detail_scroll: 0.0,
            scroll_ease: horizon_ui::motion::ScrollEase::new(),
            detail_ease: horizon_ui::motion::ScrollEase::new(),
            hover_row: None,
            hover_button: None,
            hover_frame: None,
            last_press: None,
            actions: Vec::new(),
        }
    }

    /// Takes the controller's latest view of the tests.
    pub fn set_data(&mut self, projects: Vec<ProjectView>, status: PanelStatus) {
        for project in &projects {
            if self.seen_projects.insert(project.id.clone()) {
                let tests: usize = project.suites.iter().map(|s| s.tests.len()).sum();
                if tests > 150 {
                    for suite in &project.suites {
                        self.collapsed.insert(suite.key.clone());
                    }
                }
            }
        }
        self.projects = projects;
        self.status = status;
        self.rebuild();
    }

    /// The counts the status line of the explorer shows: (total, passed, failed, skipped).
    #[must_use]
    pub fn counts(&self) -> (usize, usize, usize, usize) {
        (
            self.tally.total,
            self.tally.passed,
            self.tally.failed,
            self.tally.skipped,
        )
    }

    /// What was asked since last drained.
    pub fn drain_actions(&mut self) -> Vec<TestPanelAction> {
        std::mem::take(&mut self.actions)
    }

    /// The filter text.
    #[must_use]
    pub fn filter(&self) -> &str {
        &self.filter
    }

    /// Puts the keyboard in the filter input (`Ctrl+F` of the explorer).
    pub fn focus_filter(&mut self) {
        self.filter_focus = true;
        self.filter_caret = self.filter.chars().count();
    }

    pub fn set_filter(&mut self, text: &str) {
        self.filter = text.to_owned();
        self.filter_caret = self.filter.chars().count();
        self.rebuild();
    }

    pub fn collapse_all(&mut self) {
        for project in &self.projects {
            self.collapsed.insert(project.id.clone());
            for suite in &project.suites {
                self.collapsed.insert(suite.key.clone());
            }
        }
        self.scroll_y = 0.0;
        self.rebuild();
    }

    pub fn expand_all(&mut self) {
        self.collapsed.clear();
        self.rebuild();
    }

    /// The run of the selected row, `None` when nothing is selected.
    #[must_use]
    pub fn selected_run(&self, debug: bool) -> Option<TestPanelAction> {
        let row = self
            .rows
            .iter()
            .find(|r| Some(&r.key) == self.selected.as_ref())?;
        let (project, names, what) = match row.target {
            Target::Project(p) => {
                let project = self.projects.get(p)?;
                (project.id.clone(), None, project.name.clone())
            }
            Target::Suite(p, s) => {
                let project = self.projects.get(p)?;
                let suite = project.suites.get(s)?;
                let names = suite.tests.iter().map(|t| t.full_name.clone()).collect();
                (project.id.clone(), Some(names), suite.name.clone())
            }
            Target::Test(p, s, t) | Target::Case(p, s, t, _) => {
                let project = self.projects.get(p)?;
                let test = project.suites.get(s)?.tests.get(t)?;
                (
                    project.id.clone(),
                    Some(vec![test.full_name.clone()]),
                    test.name.clone(),
                )
            }
            Target::Empty => return None,
        };
        Some(if debug {
            TestPanelAction::Debug {
                project,
                names,
                what,
            }
        } else {
            TestPanelAction::Run {
                project,
                names,
                what,
            }
        })
    }

    // -----------------------------------------------------------------------------------------
    // Rows
    // -----------------------------------------------------------------------------------------

    fn matches(&self, text: &str) -> bool {
        self.filter.is_empty() || text.to_lowercase().contains(&self.filter.to_lowercase())
    }

    fn rebuild(&mut self) {
        let filtering = !self.filter.is_empty();
        let mut rows = Vec::new();
        let mut tally = Tally::default();
        for (pi, project) in self.projects.iter().enumerate() {
            let project_matches = self.matches(&project.name);
            let mut project_tally = Tally::default();
            let mut suite_rows: Vec<Row> = Vec::new();
            let project_open = filtering || !self.collapsed.contains(&project.id);
            for (si, suite) in project.suites.iter().enumerate() {
                let suite_matches = project_matches || self.matches(&suite.name);
                let mut suite_tally = Tally::default();
                let mut test_rows: Vec<Row> = Vec::new();
                let suite_open = filtering || !self.collapsed.contains(&suite.key);
                for (ti, test) in suite.tests.iter().enumerate() {
                    suite_tally.add_test(test);
                    if !(suite_matches || self.matches(&test.name) || self.matches(&test.full_name))
                    {
                        continue;
                    }
                    let has_cases = !test.cases.is_empty();
                    let test_open = has_cases && (filtering || !self.collapsed.contains(&test.key));
                    test_rows.push(Row {
                        key: test.key.clone(),
                        depth: 2,
                        target: Target::Test(pi, si, ti),
                        label: test.name.clone(),
                        detail: test.duration.map(format_duration).unwrap_or_default(),
                        icon: "",
                        status: Status::of(test.outcome, test.running),
                        expanded: has_cases.then_some(test_open),
                    });
                    if test_open {
                        for (ci, case) in test.cases.iter().enumerate() {
                            test_rows.push(Row {
                                key: format!("{}\u{1f}case\u{1f}{ci}", test.key),
                                depth: 3,
                                target: Target::Case(pi, si, ti, ci),
                                label: if case.name.is_empty() {
                                    test.name.clone()
                                } else {
                                    case.name.clone()
                                },
                                detail: case.duration.map(format_duration).unwrap_or_default(),
                                icon: "",
                                status: Status::of(case.outcome, false),
                                expanded: None,
                            });
                        }
                    }
                }
                project_tally.total += suite_tally.total;
                project_tally.passed += suite_tally.passed;
                project_tally.failed += suite_tally.failed;
                project_tally.skipped += suite_tally.skipped;
                project_tally.running += suite_tally.running;
                if test_rows.is_empty() {
                    continue;
                }
                suite_rows.push(Row {
                    key: suite.key.clone(),
                    depth: 1,
                    target: Target::Suite(pi, si),
                    label: suite.name.clone(),
                    detail: tally_text(&suite_tally),
                    icon: "symbol_namespace",
                    status: suite_tally.status(),
                    expanded: Some(suite_open),
                });
                if suite_open {
                    suite_rows.append(&mut test_rows);
                }
            }
            tally.total += project_tally.total;
            tally.passed += project_tally.passed;
            tally.failed += project_tally.failed;
            tally.skipped += project_tally.skipped;
            tally.running += project_tally.running;
            if suite_rows.is_empty() && filtering {
                continue;
            }
            rows.push(Row {
                key: project.id.clone(),
                depth: 0,
                target: Target::Project(pi),
                label: project.name.clone(),
                detail: format!("{}  {}", project.kind.label(), tally_text(&project_tally)),
                icon: project.kind.icon(),
                status: if project.running {
                    Status::Running
                } else {
                    project_tally.status()
                },
                expanded: Some(project_open),
            });
            if project_open {
                rows.append(&mut suite_rows);
            }
        }
        if rows.is_empty() {
            let text = if filtering {
                "No test matches the filter."
            } else if self.status.discovering {
                "Looking for tests..."
            } else if self.status.discovered {
                "No tests were found. Rust #[test], .NET [Fact], Python test_* and HIDL *.test.hidl are looked for."
            } else {
                "Press Refresh to look for the tests of this workspace."
            };
            rows.push(Row {
                key: String::new(),
                depth: 0,
                target: Target::Empty,
                label: text.to_owned(),
                detail: String::new(),
                icon: "",
                status: Status::NotRun,
                expanded: None,
            });
        }
        self.rows = rows;
        self.tally = tally;
        if self
            .selected
            .as_ref()
            .is_some_and(|key| !self.rows.iter().any(|r| &r.key == key))
        {
            self.selected = None;
        }
        let max = self.max_scroll_estimate();
        self.scroll_y = self.scroll_y.clamp(0.0, max);
    }

    fn max_scroll_estimate(&self) -> f32 {
        (self.rows.len() as f32 * ROW_H - 120.0).max(0.0)
    }

    // -----------------------------------------------------------------------------------------
    // Geometry
    // -----------------------------------------------------------------------------------------

    fn buttons(&self) -> Vec<(Button, &'static str, &'static str, bool)> {
        let idle = !self.status.running;
        let mut list = vec![
            (Button::RunAll, "run_all", "Run All Tests (Ctrl+R A)", idle),
            (
                Button::RunFailed,
                "run_errors",
                "Run Failed Tests",
                idle && self.tally.failed > 0,
            ),
            (
                Button::RunSelected,
                "play",
                "Run Selected (Enter)",
                idle && self.selected.is_some(),
            ),
            (
                Button::Refresh,
                "refresh",
                "Refresh Tests (F5)",
                !self.status.discovering,
            ),
            (Button::CollapseAll, "collapse_all", "Collapse All", true),
        ];
        if self.status.running {
            list.push((Button::Stop, "debug_stop", "Stop the run", true));
        }
        list
    }

    fn button_rects(&self, bounds: Rect) -> Vec<Rect> {
        if bounds.width < 220.0 {
            return Vec::new();
        }
        let count = self.buttons().len();
        let mut x = bounds.right() - 8.0;
        let mut out = Vec::with_capacity(count);
        for _ in 0..count {
            x -= BUTTON;
            out.push(Rect::new(
                x,
                bounds.y + (HEADER_H - BUTTON) * 0.5,
                BUTTON,
                BUTTON,
            ));
            x -= 2.0;
        }
        out.reverse();
        out
    }

    fn filter_rect(bounds: Rect) -> Rect {
        Rect::new(
            bounds.x + 6.0,
            bounds.y + HEADER_H + 1.0,
            (bounds.width - 12.0).max(0.0),
            FILTER_H - 4.0,
        )
    }

    fn detail_height(&self, bounds: Rect) -> f32 {
        if self.detail_lines_estimate() == 0 {
            return 0.0;
        }
        (bounds.height * 0.42).clamp(80.0, DETAIL_MAX_H)
    }

    fn tree_rect(&self, bounds: Rect) -> Rect {
        let top = bounds.y + HEADER_H + FILTER_H;
        let detail = self.detail_height(bounds);
        Rect::new(
            bounds.x,
            top,
            bounds.width,
            (bounds.height - HEADER_H - FILTER_H - detail).max(0.0),
        )
    }

    fn detail_rect(&self, bounds: Rect) -> Rect {
        let h = self.detail_height(bounds);
        Rect::new(bounds.x, bounds.y + bounds.height - h, bounds.width, h)
    }

    /// The selected row's failure, when it has something to say.
    fn selected_detail(&self) -> Option<Detail> {
        let row = self
            .rows
            .iter()
            .find(|r| Some(&r.key) == self.selected.as_ref())?;
        match row.target {
            Target::Test(p, s, t) => {
                let test = self.projects.get(p)?.suites.get(s)?.tests.get(t)?;
                if test.message.is_empty()
                    && test.frames.is_empty()
                    && test.outcome != TestOutcome::Failed
                {
                    return None;
                }
                Some(Detail {
                    title: format!("{}  {}", outcome_word(test.outcome), test.name),
                    failed: test.outcome == TestOutcome::Failed,
                    message: test.message.clone(),
                    frames: test.frames.clone(),
                    source: test.file.clone().map(|f| (f, test.line)),
                })
            }
            Target::Case(p, s, t, c) => {
                let test = self.projects.get(p)?.suites.get(s)?.tests.get(t)?;
                let case = test.cases.get(c)?;
                Some(Detail {
                    title: format!("{}  {}{}", outcome_word(case.outcome), test.name, case.name),
                    failed: case.outcome == TestOutcome::Failed,
                    message: case.message.clone(),
                    frames: case.frames.clone(),
                    source: test.file.clone().map(|f| (f, test.line)),
                })
            }
            _ => None,
        }
    }

    fn detail_lines_estimate(&self) -> usize {
        self.selected_detail().map_or(0, |d| {
            1 + d
                .message
                .lines()
                .count()
                .max(usize::from(!d.message.is_empty()))
                + d.frames.len()
        })
    }

    /// The detail laid out for `width`: wrapped message lines, then the frames.
    fn detail_layout(&self, font: &Font, width: f32) -> Option<(Detail, Vec<String>)> {
        let detail = self.selected_detail()?;
        let room = (width - 2.0 * PAD_X).max(40.0);
        let mut lines = Vec::new();
        for raw in detail.message.lines() {
            wrap_into(font, raw, SMALL_PX, room, &mut lines);
        }
        Some((detail, lines))
    }

    // -----------------------------------------------------------------------------------------
    // Painting helpers
    // -----------------------------------------------------------------------------------------

    fn status_color(status: Status, ctx_theme: &horizon_ui::Theme) -> Color {
        match status {
            Status::Passed => ctx_theme.success,
            Status::Failed => ctx_theme.danger,
            Status::Skipped => WARN,
            Status::Running => ctx_theme.accent,
            Status::NotRun => ctx_theme.muted,
        }
    }

    /// The file of the failed HIDL test a row stands for.
    fn watchable(&self, index: usize) -> Option<&PathBuf> {
        let (p, s, t) = match self.rows.get(index)?.target {
            Target::Test(p, s, t) | Target::Case(p, s, t, _) => (p, s, t),
            _ => return None,
        };
        let project = self.projects.get(p)?;
        let test = project.suites.get(s)?.tests.get(t)?;
        (project.kind == TestKind::Hidl && test.outcome == TestOutcome::Failed)
            .then_some(test.file.as_ref())
            .flatten()
    }

    fn row_at(&self, tree: Rect, point: Vec2) -> Option<usize> {
        if !tree.contains(point) {
            return None;
        }
        let index = ((point.y - tree.y + self.scroll_y) / ROW_H).floor();
        (index >= 0.0 && (index as usize) < self.rows.len()).then_some(index as usize)
    }

    fn toggle(&mut self, key: &str) {
        if !self.collapsed.remove(key) {
            self.collapsed.insert(key.to_owned());
        }
        self.rebuild();
    }

    /// Opens what a row stands for: its test's source.
    fn open_row(&mut self, index: usize) {
        let Some(row) = self.rows.get(index) else {
            return;
        };
        let (p, s, t) = match row.target {
            Target::Test(p, s, t) | Target::Case(p, s, t, _) => (p, s, t),
            _ => return,
        };
        if let Some(test) = self
            .projects
            .get(p)
            .and_then(|pr| pr.suites.get(s))
            .and_then(|su| su.tests.get(t))
            && let Some(path) = &test.file
        {
            self.actions.push(TestPanelAction::Open {
                path: path.clone(),
                line: test.line.max(1),
            });
        }
    }

    fn press_button(&mut self, button: Button, ctx: &mut EventCtx) {
        match button {
            Button::RunAll => self.actions.push(TestPanelAction::RunAll),
            Button::RunFailed => self.actions.push(TestPanelAction::RunFailed),
            Button::RunSelected => {
                if let Some(action) = self.selected_run(false) {
                    self.actions.push(action);
                }
            }
            Button::Refresh => self.actions.push(TestPanelAction::Refresh),
            Button::CollapseAll => self.collapse_all(),
            Button::Stop => self.actions.push(TestPanelAction::Cancel),
        }
        ctx.redraw();
    }

    fn move_selection(&mut self, delta: isize) {
        if self.rows.is_empty() {
            return;
        }
        let current = self
            .rows
            .iter()
            .position(|r| Some(&r.key) == self.selected.as_ref())
            .map_or(
                if delta > 0 {
                    -1
                } else {
                    self.rows.len() as isize
                },
                |i| i as isize,
            );
        let next = (current + delta).clamp(0, self.rows.len() as isize - 1) as usize;
        if self.rows[next].target != Target::Empty {
            self.selected = Some(self.rows[next].key.clone());
            self.detail_scroll = 0.0;
            // Keeps the row in view.
            let top = next as f32 * ROW_H;
            if top < self.scroll_y {
                self.scroll_y = top;
            } else if top + ROW_H > self.scroll_y + 120.0 && self.rows.len() > 6 {
                // The tree height is only known while painting; a scroll event corrects it.
                self.scroll_y = self.scroll_y.max(top - 100.0);
            }
        }
    }

    fn filter_key(&mut self, key: Key) -> bool {
        let chars: Vec<char> = self.filter.chars().collect();
        match key {
            Key::Escape => {
                if self.filter.is_empty() {
                    self.filter_focus = false;
                } else {
                    self.filter.clear();
                    self.filter_caret = 0;
                    self.rebuild();
                }
            }
            Key::Enter | Key::KeypadEnter | Key::Down => self.filter_focus = false,
            Key::Backspace if self.filter_caret > 0 => {
                let mut next = chars;
                next.remove(self.filter_caret - 1);
                self.filter = next.into_iter().collect();
                self.filter_caret -= 1;
                self.rebuild();
            }
            Key::Delete if self.filter_caret < chars.len() => {
                let mut next = chars;
                next.remove(self.filter_caret);
                self.filter = next.into_iter().collect();
                self.rebuild();
            }
            Key::Left => self.filter_caret = self.filter_caret.saturating_sub(1),
            Key::Right => self.filter_caret = (self.filter_caret + 1).min(chars.len()),
            Key::Home => self.filter_caret = 0,
            Key::End => self.filter_caret = chars.len(),
            _ => return false,
        }
        true
    }

    fn filter_insert(&mut self, text: &str) {
        let clean: String = text.chars().filter(|c| !c.is_control()).collect();
        if clean.is_empty() {
            return;
        }
        let mut chars: Vec<char> = self.filter.chars().collect();
        let at = self.filter_caret.min(chars.len());
        for (i, c) in clean.chars().enumerate() {
            chars.insert(at + i, c);
        }
        self.filter_caret = at + clean.chars().count();
        self.filter = chars.into_iter().collect();
        self.rebuild();
    }

    fn tree_key(&mut self, key: Key, control: bool) -> bool {
        match key {
            Key::Up => self.move_selection(-1),
            Key::Down => self.move_selection(1),
            Key::Home => {
                self.selected = self
                    .rows
                    .first()
                    .map(|r| r.key.clone())
                    .filter(|k| !k.is_empty());
                self.scroll_y = 0.0;
            }
            Key::End => {
                self.selected = self
                    .rows
                    .last()
                    .map(|r| r.key.clone())
                    .filter(|k| !k.is_empty());
                self.scroll_y = self.max_scroll_estimate();
            }
            Key::Left | Key::Right => {
                let want_open = key == Key::Right;
                let found = self
                    .rows
                    .iter()
                    .find(|r| Some(&r.key) == self.selected.as_ref())
                    .map(|r| (r.key.clone(), r.expanded));
                if let Some((row_key, Some(open))) = found
                    && open != want_open
                {
                    self.toggle(&row_key);
                } else if !want_open {
                    // Left on a leaf (or a shut node) goes to the row above that is less deep.
                    let index = self
                        .rows
                        .iter()
                        .position(|r| Some(&r.key) == self.selected.as_ref());
                    if let Some(index) = index {
                        let depth = self.rows[index].depth;
                        if let Some(parent) =
                            self.rows[..index].iter().rev().find(|r| r.depth < depth)
                        {
                            self.selected = Some(parent.key.clone());
                        }
                    }
                }
            }
            Key::Enter | Key::KeypadEnter => {
                if let Some(action) = self.selected_run(control) {
                    self.actions.push(action);
                }
            }
            Key::F5 => self.actions.push(TestPanelAction::Refresh),
            _ => return false,
        }
        true
    }
}

#[derive(Debug, Clone)]
struct Detail {
    title: String,
    failed: bool,
    message: String,
    frames: Vec<StackFrame>,
    source: Option<(PathBuf, usize)>,
}

const WARN: Color = Color {
    r: 0.90,
    g: 0.72,
    b: 0.28,
    a: 1.0,
};

fn outcome_word(outcome: TestOutcome) -> &'static str {
    match outcome {
        TestOutcome::Passed => "Passed",
        TestOutcome::Failed => "Failed",
        TestOutcome::Skipped => "Skipped",
        TestOutcome::NotRun => "Not run",
    }
}

fn tally_text(tally: &Tally) -> String {
    if tally.total == 0 {
        return String::new();
    }
    if tally.failed > 0 {
        format!("{} failed / {}", tally.failed, tally.total)
    } else if tally.passed > 0 {
        format!("{} / {}", tally.passed, tally.total)
    } else {
        format!("{}", tally.total)
    }
}

/// `text` cut with an ellipsis so it is no wider than `room`.
fn fit(font: &Font, text: &str, px: f32, room: f32) -> String {
    if room <= 0.0 {
        return String::new();
    }
    if font.measure(text, px).x <= room {
        return text.to_owned();
    }
    let mut out = String::new();
    for c in text.chars() {
        out.push(c);
        if font.measure(&out, px).x > room - 8.0 {
            out.pop();
            out.push('\u{2026}');
            break;
        }
    }
    out
}

/// `text` wrapped on spaces (and mid-word when a word is too wide) into lines of `room`.
fn wrap_into(font: &Font, text: &str, px: f32, room: f32, out: &mut Vec<String>) {
    if text.trim().is_empty() {
        out.push(String::new());
        return;
    }
    let mut line = String::new();
    for word in text.split_inclusive(' ') {
        let candidate = format!("{line}{word}");
        if font.measure(candidate.trim_end(), px).x <= room || line.is_empty() {
            line = candidate;
            // A single word wider than the room is broken by characters.
            while font.measure(line.trim_end(), px).x > room && line.chars().count() > 1 {
                let mut cut = String::new();
                let mut rest = String::new();
                let mut over = false;
                for c in line.chars() {
                    if !over {
                        cut.push(c);
                        if font.measure(&cut, px).x > room {
                            cut.pop();
                            rest.push(c);
                            over = true;
                        }
                    } else {
                        rest.push(c);
                    }
                }
                if cut.is_empty() {
                    break;
                }
                out.push(cut);
                line = rest;
            }
        } else {
            out.push(line.trim_end().to_owned());
            line = word.to_owned();
        }
    }
    if !line.is_empty() {
        out.push(line.trim_end().to_owned());
    }
}

fn draw_icon(canvas: &mut Canvas, name: &str, rect: Rect, color: Color, scale: f32) {
    let Some(ch) = icon_char(name) else {
        return;
    };
    let mut buf = [0u8; 4];
    let glyph = ch.encode_utf8(&mut buf);
    let px = rect.width.min(rect.height).max(1.0);
    let icons = Font::icons();
    let layout = icons.layout_shared(glyph, px, &TextOptions::default());
    let pos = rect.min() + (rect.size() - layout.size) * 0.5;
    canvas.draw_text(&icons, &layout, pos, px, scale.max(1.0), color);
}

impl Widget for TestExplorerPanel {
    fn context_menu_at(&self, bounds: Rect, point: Vec2) -> Vec<horizon_ui::ContextMenuEntry> {
        self.row_at(self.tree_rect(bounds), point)
            .filter(|&index| self.watchable(index).is_some())
            .map(|index| {
                vec![
                    horizon_ui::ContextMenuEntry::new(
                        format!("watch-it-fail:{index}"),
                        "Watch It Fail",
                    )
                    .with_icon("debug-step-back"),
                ]
            })
            .unwrap_or_default()
    }

    fn on_context_menu_action(&mut self, id: &str, ctx: &mut EventCtx) -> bool {
        let Some(path) = id
            .strip_prefix("watch-it-fail:")
            .and_then(|index| index.parse().ok())
            .and_then(|index| self.watchable(index))
            .cloned()
        else {
            return false;
        };
        self.actions.push(TestPanelAction::WatchItFail { path });
        ctx.emit(Action::Custom(ACTION_ID.into()));
        ctx.redraw();
        true
    }

    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        Vec2::new(available.x.max(220.0), available.y.max(160.0))
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let bounds = ctx.bounds;
        let theme = ctx.theme;
        let scale = ctx.scale;
        ctx.canvas.fill_rect(bounds, theme.background);

        // Unified 36 px PaneHeader: 15 px semibold elided title + 28×28 right-aligned buttons + hairline.
        let bar = Rect::new(bounds.x, bounds.y, bounds.width, HEADER_H);
        ctx.canvas.fill_rect(bar, theme.surface);
        ctx.canvas.fill_rect(
            Rect::new(bounds.x, bounds.y + HEADER_H - 1.0, bounds.width, 1.0),
            theme.hairline(),
        );
        let buttons = self.buttons();
        let rects = self.button_rects(bounds);
        let right_limit = rects
            .first()
            .map(|r| r.x - 8.0)
            .unwrap_or(bounds.right() - 8.0);
        let title_font = ctx.font.semibold();
        let title_room = (right_limit - (bounds.x + 14.0)).max(0.0);
        let title = fit(&title_font, "Testing", 15.0, title_room);
        ctx.canvas.text(
            &title_font,
            &title,
            Vec2::new(
                bounds.x + 14.0,
                (bar.y + (bar.height - title_font.line_height(15.0)) * 0.5).round(),
            ),
            15.0,
            theme.text,
        );
        for (i, ((button, icon, _, enabled), rect)) in buttons.iter().zip(&rects).enumerate() {
            if self.hover_button == Some(i) && *enabled {
                ctx.canvas.rounded_rect(*rect, 6.0, theme.hover);
            }
            let tint = match (*button, *enabled) {
                (_, false) => theme.muted.with_alpha(0.45),
                (Button::RunAll | Button::RunSelected, true) => theme.success,
                (Button::RunFailed | Button::Stop, true) => theme.danger,
                (_, true) => theme.text_dim(),
            };
            let inner = Rect::new(
                rect.x + 6.0,
                rect.y + 6.0,
                rect.width - 12.0,
                rect.height - 12.0,
            );
            draw_icon(ctx.canvas, icon, inner, tint, scale);
        }

        // Filter
        let filter = Self::filter_rect(bounds);
        ctx.canvas.rounded_rect(filter, 4.0, theme.surface);
        ctx.canvas.stroke_rect(
            filter,
            4.0,
            1.0,
            if self.filter_focus {
                theme.accent
            } else {
                theme.border
            },
        );
        draw_icon(
            ctx.canvas,
            "search",
            Rect::new(
                filter.x + 6.0,
                filter.y + (filter.height - 12.0) * 0.5,
                12.0,
                12.0,
            ),
            theme.muted,
            scale,
        );
        let text_x = filter.x + 24.0;
        let text_y = filter.y + (filter.height - FONT_PX * 1.25) * 0.5;
        if self.filter.is_empty() && !self.filter_focus {
            ctx.canvas.text(
                ctx.font,
                "Filter tests",
                Vec2::new(text_x, text_y),
                FONT_PX,
                theme.muted,
            );
        } else {
            let shown = fit(ctx.font, &self.filter, FONT_PX, filter.width - 34.0);
            ctx.canvas.text(
                ctx.font,
                &shown,
                Vec2::new(text_x, text_y),
                FONT_PX,
                theme.text,
            );
            if self.filter_focus {
                let before: String = self.filter.chars().take(self.filter_caret).collect();
                let cx = text_x + ctx.font.measure(&before, FONT_PX).x;
                ctx.canvas.fill_rect(
                    Rect::new(
                        cx.min(filter.right() - 6.0),
                        filter.y + 5.0,
                        1.0,
                        filter.height - 10.0,
                    ),
                    theme.text,
                );
            }
        }

        // Tree
        let tree = self.tree_rect(bounds);
        let font = ctx.font;
        ctx.canvas.clipped(tree, |c| {
            for (index, row) in self.rows.iter().enumerate() {
                let y = tree.y + index as f32 * ROW_H - self.scroll_y;
                if y + ROW_H < tree.y || y > tree.bottom() {
                    continue;
                }
                let rect = Rect::new(tree.x, y, tree.width, ROW_H);
                if row.target == Target::Empty {
                    let cx = tree.x + tree.width * 0.5;
                    let cy = tree.y + (tree.height * 0.42).max(56.0).min(tree.height - 40.0);
                    draw_icon(
                        c,
                        "beaker",
                        Rect::new(cx - 16.0, cy - 46.0, 32.0, 32.0),
                        theme.text_dim().with_alpha(0.65),
                        scale,
                    );
                    let title_font = font.semibold();
                    let title = "No tests discovered";
                    let tw = title_font.measure(title, 15.0).x;
                    c.text(
                        &title_font,
                        title,
                        Vec2::new((cx - tw * 0.5).round(), (cy - 4.0).round()),
                        15.0,
                        theme.text,
                    );
                    let room = (tree.width - 2.0 * 20.0).max(40.0);
                    let mut lines = Vec::new();
                    wrap_into(font, &row.label, FONT_PX, room, &mut lines);
                    for (n, line) in lines.iter().enumerate() {
                        let lw = font.measure(line, FONT_PX).x;
                        c.text(
                            font,
                            line,
                            Vec2::new(
                                (cx - lw * 0.5).round(),
                                (cy + 20.0 + n as f32 * 18.0).round(),
                            ),
                            FONT_PX,
                            theme.text_dim(),
                        );
                    }
                    continue;
                }
                let selected = self.selected.as_deref() == Some(row.key.as_str());
                if selected {
                    c.fill_rect(rect, theme.selection);
                } else if self.hover_row == Some(index) {
                    c.fill_rect(rect, theme.hover);
                }
                let mut x = rect.x + PAD_X + row.depth as f32 * INDENT;
                match row.expanded {
                    Some(open) => draw_icon(
                        c,
                        if open {
                            "chevron_down"
                        } else {
                            "chevron_right"
                        },
                        Rect::new(x, rect.y + (ROW_H - 12.0) * 0.5, 12.0, 12.0),
                        theme.muted,
                        scale,
                    ),
                    None => {}
                }
                x += 16.0;
                // A project or suite's own icon first, then the status icon.
                if !row.icon.is_empty() {
                    draw_icon(
                        c,
                        row.icon,
                        Rect::new(x, rect.y + (ROW_H - ICON_PX) * 0.5, ICON_PX, ICON_PX),
                        theme.muted,
                        scale,
                    );
                    x += ICON_PX + 4.0;
                }
                draw_icon(
                    c,
                    row.status.icon(),
                    Rect::new(x, rect.y + (ROW_H - ICON_PX) * 0.5, ICON_PX, ICON_PX),
                    Self::status_color(row.status, theme),
                    scale,
                );
                x += ICON_PX + 6.0;

                let detail_w = if row.detail.is_empty() {
                    0.0
                } else {
                    font.measure(&row.detail, SMALL_PX).x + PAD_X * 2.0
                };
                let label_room = (rect.right() - x - detail_w).max(20.0);
                let label = fit(font, &row.label, FONT_PX, label_room);
                let label_color = if row.status == Status::Failed && row.depth >= 2 {
                    theme.danger
                } else {
                    theme.text
                };
                c.text(
                    font,
                    &label,
                    Vec2::new(x, rect.y + 3.5),
                    FONT_PX,
                    label_color,
                );
                if !row.detail.is_empty() {
                    let size = font.measure(&row.detail, SMALL_PX);
                    c.text(
                        font,
                        &row.detail,
                        Vec2::new(
                            rect.right() - size.x - PAD_X,
                            rect.y + (ROW_H - size.y) * 0.5,
                        ),
                        SMALL_PX,
                        theme.muted,
                    );
                }
            }
        });

        // Failure message and stack
        if let Some((detail, lines)) = self.detail_layout(ctx.font, bounds.width) {
            let area = self.detail_rect(bounds);
            ctx.canvas.fill_rect(area, theme.surface);
            ctx.canvas
                .fill_rect(Rect::new(area.x, area.y, area.width, 1.0), theme.border);
            let head = Rect::new(area.x, area.y + 1.0, area.width, DETAIL_LINE_H + 6.0);
            let color = if detail.failed {
                theme.danger
            } else {
                theme.text
            };
            ctx.canvas.text(
                ctx.font,
                &fit(ctx.font, &detail.title, FONT_PX, area.width - 2.0 * PAD_X),
                Vec2::new(head.x + PAD_X, head.y + 4.0),
                FONT_PX,
                color,
            );
            let body = Rect::new(
                area.x,
                head.bottom(),
                area.width,
                (area.height - head.height - 1.0).max(0.0),
            );
            let font = ctx.font;
            ctx.canvas.clipped(body, |c| {
                let mut y = body.y - self.detail_scroll + 2.0;
                for line in &lines {
                    c.text(
                        font,
                        line,
                        Vec2::new(body.x + PAD_X, y),
                        SMALL_PX,
                        theme.text,
                    );
                    y += DETAIL_LINE_H;
                }
                if !lines.is_empty() && !detail.frames.is_empty() {
                    y += 4.0;
                }
                for (i, frame) in detail.frames.iter().enumerate() {
                    let clickable = frame.file.is_some() && frame.line > 0;
                    let hot = clickable && self.hover_frame == Some(i);
                    let tint = if hot {
                        theme.accent
                    } else if clickable {
                        theme.accent.with_alpha(0.8)
                    } else {
                        theme.muted
                    };
                    let text = fit(font, &frame.text, SMALL_PX, body.width - 2.0 * PAD_X);
                    c.text(font, &text, Vec2::new(body.x + PAD_X, y), SMALL_PX, tint);
                    if hot {
                        let width = font.measure(&text, SMALL_PX).x;
                        c.fill_rect(
                            Rect::new(body.x + PAD_X, y + SMALL_PX + 2.0, width, 1.0),
                            tint,
                        );
                    }
                    y += DETAIL_LINE_H;
                }
                if let Some((path, line)) = &detail.source
                    && detail.frames.is_empty()
                {
                    let name = path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("source");
                    c.text(
                        font,
                        &format!("{name}:{line}"),
                        Vec2::new(body.x + PAD_X, y + 4.0),
                        SMALL_PX,
                        theme.muted,
                    );
                }
            });
        }
    }

    fn focusable(&self) -> bool {
        true
    }

    fn accepts_scroll(&self) -> bool {
        true
    }

    fn accepts_text(&self) -> bool {
        self.filter_focus
    }

    fn tick(&mut self, ctx: &mut EventCtx, dt: f32) {
        if self.scroll_ease.needs_frame() {
            let next = self.scroll_ease.step(self.scroll_y, dt, 1.0);
            if (next - self.scroll_y).abs() > 0.05 {
                self.scroll_y = next;
                ctx.redraw();
            }
            if self.scroll_ease.take_needs_frame() {
                ctx.redraw();
            }
        }
        if self.detail_ease.needs_frame() {
            let next = self.detail_ease.step(self.detail_scroll, dt, 1.0);
            if (next - self.detail_scroll).abs() > 0.05 {
                self.detail_scroll = next;
                ctx.redraw();
            }
            if self.detail_ease.take_needs_frame() {
                ctx.redraw();
            }
        }
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        self.handle_event(ctx, event);
        if !self.actions.is_empty() {
            ctx.emit(Action::Custom(ACTION_ID.to_owned()));
        }
    }

    fn cursor(&self, _bounds: Rect, point: Vec2) -> Option<Cursor> {
        if self.hover_button.is_some() || self.hover_row.is_some() || self.hover_frame.is_some() {
            return Some(Cursor::Pointer);
        }
        let _ = point;
        None
    }
}

/// The frame under `point` in the detail's body, given how many wrapped message lines precede
/// the frames.
fn frame_at(
    area: &Rect,
    scroll: f32,
    message_lines: usize,
    frames: usize,
    point: Vec2,
) -> Option<usize> {
    if area.height <= 0.0 || !area.contains(point) {
        return None;
    }
    let body_top = area.y + 1.0 + DETAIL_LINE_H + 6.0;
    if point.y < body_top {
        return None;
    }
    let gap = if message_lines > 0 && frames > 0 {
        4.0
    } else {
        0.0
    };
    let y = point.y - body_top + scroll - 2.0 - message_lines as f32 * DETAIL_LINE_H - gap;
    if y < 0.0 {
        return None;
    }
    let index = (y / DETAIL_LINE_H).floor() as usize;
    (index < frames).then_some(index)
}

impl TestExplorerPanel {
    fn handle_event(&mut self, ctx: &mut EventCtx, event: &Event) {
        let bounds = ctx.bounds;
        let tree = self.tree_rect(bounds);
        let detail_area = self.detail_rect(bounds);
        let rects = self.button_rects(bounds);
        let filter = Self::filter_rect(bounds);
        let layout = self
            .detail_layout(&ctx.font, bounds.width)
            .map(|(d, lines)| (d, lines.len()));

        match &event.event {
            InputEvent::MouseMotion(pos) => {
                self.hover_button = rects.iter().position(|r| r.contains(*pos));
                self.hover_row = self.row_at(tree, *pos);
                self.hover_frame = layout.as_ref().and_then(|(detail, lines)| {
                    frame_at(
                        &detail_area,
                        self.detail_scroll,
                        *lines,
                        detail.frames.len(),
                        *pos,
                    )
                });
            }
            InputEvent::Scroll(scroll) => {
                let delta = scroll.pixels(Vec2::new(bounds.width, bounds.height)).y;
                let immediate = scroll.unit != horizon_input::ScrollUnit::Lines;
                if tree.contains(event.mouse) {
                    let max = (self.rows.len() as f32 * ROW_H - tree.height).max(0.0);
                    if immediate {
                        self.scroll_y = (self.scroll_y - delta).clamp(0.0, max);
                        self.scroll_ease.stop();
                    } else {
                        self.scroll_ease.wheel(self.scroll_y, -delta, max);
                        ctx.request_smooth();
                    }
                    ctx.consume();
                    ctx.redraw();
                } else if detail_area.height > 0.0
                    && detail_area.contains(event.mouse)
                    && let Some((detail, lines)) = &layout
                {
                    let content = (*lines + detail.frames.len()) as f32 * DETAIL_LINE_H + 8.0;
                    let max = (content - (detail_area.height - DETAIL_LINE_H - 8.0)).max(0.0);
                    if immediate {
                        self.detail_scroll = (self.detail_scroll - delta).clamp(0.0, max);
                        self.detail_ease.stop();
                    } else {
                        self.detail_ease.wheel(self.detail_scroll, -delta, max);
                        ctx.request_smooth();
                    }
                    ctx.consume();
                    ctx.redraw();
                }
            }
            InputEvent::Pointer(ptr)
                if ptr.phase == Phase::Down && ptr.button == MouseButton::Left =>
            {
                let pos = ptr.position;
                if !bounds.contains(pos) {
                    self.filter_focus = false;
                    return;
                }
                ctx.focus();
                ctx.consume();
                if let Some(i) = rects.iter().position(|r| r.contains(pos)) {
                    self.filter_focus = false;
                    let buttons = self.buttons();
                    if let Some((button, _, _, true)) = buttons.get(i) {
                        self.press_button(*button, ctx);
                    }
                    return;
                }
                if filter.contains(pos) {
                    self.filter_focus = true;
                    self.filter_caret = self.filter.chars().count();
                    ctx.redraw();
                    return;
                }
                self.filter_focus = false;
                if detail_area.height > 0.0 && detail_area.contains(pos) {
                    if let Some((detail, lines)) = &layout
                        && let Some(i) = frame_at(
                            &detail_area,
                            self.detail_scroll,
                            *lines,
                            detail.frames.len(),
                            pos,
                        )
                        && let Some(frame) = detail.frames.get(i)
                        && let Some(path) = &frame.file
                        && frame.line > 0
                    {
                        self.actions.push(TestPanelAction::Open {
                            path: path.clone(),
                            line: frame.line,
                        });
                    }
                    ctx.redraw();
                    return;
                }
                let Some(index) = self.row_at(tree, pos) else {
                    return;
                };
                let row = self.rows[index].clone();
                if row.target == Target::Empty {
                    return;
                }
                self.detail_scroll = 0.0;
                self.selected = Some(row.key.clone());
                let double = self
                    .last_press
                    .as_ref()
                    .is_some_and(|(key, at)| key == &row.key && event.time - at < DOUBLE_PRESS);
                self.last_press = Some((row.key.clone(), event.time));
                let chevron_end = tree.x + PAD_X + row.depth as f32 * INDENT + 16.0;
                match row.expanded {
                    Some(_) if pos.x < chevron_end || double => self.toggle(&row.key),
                    _ => {}
                }
                if double && row.expanded.is_none() {
                    if let Some(action) = self.selected_run(false) {
                        self.actions.push(action);
                    }
                } else if row.expanded.is_none() || matches!(row.target, Target::Test(..)) {
                    self.open_row(index);
                }
                ctx.redraw();
            }
            InputEvent::Key {
                key, down: true, ..
            } => {
                let handled = if self.filter_focus {
                    self.filter_key(*key)
                } else {
                    self.tree_key(*key, event.modifiers.control)
                };
                if handled {
                    ctx.consume();
                    ctx.redraw();
                }
            }
            InputEvent::Text(text) | InputEvent::Paste(text) if self.filter_focus => {
                self.filter_insert(text);
                ctx.consume();
                ctx.redraw();
            }
            _ => {}
        }
    }
}
