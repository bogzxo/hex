//! The rows of the tests: by how they came out, and below that by their project and their file where there are several.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::Duration;

use horizon_ui::lists::{LineSign, LineSource, LineTool, ListLine};
use horizon_ui::look::{Icon, Ink};
use horizon_ui::theme::Tone;

use super::{ProjectView, SuiteView, TestView};
use crate::testing::model::{TestKind, TestOutcome, format_duration};

/// The tests by how they came out, what failed first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Part {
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
pub(super) enum Target {
    Part(Part),
    Project(usize),
    Suite(usize, usize),
    Test(usize, usize, usize),
    Case(usize, usize, usize, usize),
}

#[derive(Debug, Clone)]
pub(super) struct Row {
    /// It stays the same while a test goes from one part to another.
    pub(super) key: String,
    pub(super) target: Target,
    pub(super) depth: usize,
    pub(super) label: String,
    /// Said more quietly behind the name.
    pub(super) beside: String,
    /// At the right.
    pub(super) says: String,
    pub(super) outcome: TestOutcome,
    pub(super) running: bool,
    /// `None` for what holds nothing.
    pub(super) is_open: Option<bool>,
}

impl Row {
    fn group(target: Target, key: String, depth: usize, (label, beside): (String, String), is_open: bool) -> Self {
        Self {
            key,
            target,
            depth,
            label,
            beside,
            says: String::new(),
            outcome: TestOutcome::NotRun,
            running: false,
            is_open: Some(is_open),
        }
    }

    const fn is_part(&self) -> bool {
        matches!(self.target, Target::Part(_))
    }
}

/// What is open and what is folded.
pub(super) struct Folds<'a> {
    /// What somebody folded or opened, by the key of its row.
    pub(super) of: &'a HashMap<String, bool>,
    /// Everything but what failed was folded at once.
    pub(super) all_folded: bool,
    /// There are so many tests that the groups are folded until somebody opens one.
    pub(super) is_large: bool,
    /// Whoever looks for something sees it, wherever it is.
    pub(super) is_filtered: bool,
}

impl Folds<'_> {
    /// Whether a group in a part, or the part itself, shows what it holds.
    fn is_open(&self, key: &str, part: Part, is_part: bool) -> bool {
        if self.is_filtered {
            return true;
        }
        let usual = part == Part::Failed || !self.all_folded && (is_part || !self.is_large);
        self.of.get(key).copied().unwrap_or(usual)
    }
}

/// All rows that are open, as the lines of a list.
#[derive(Default)]
pub(super) struct TestLines {
    pub(super) rows: Vec<Row>,
    /// Some test holds cases, so the names of all leave room for an arrow.
    has_cases: bool,
    is_running: bool,
}

impl TestLines {
    pub(super) fn of(projects: &[ProjectView], filter: &str, folds: &Folds, is_running: bool) -> Self {
        let wanted = filter.to_lowercase();
        let has = |said: &str| wanted.is_empty() || said.to_lowercase().contains(&wanted);
        let has_tests = |project: &&ProjectView| project.suites.iter().any(|suite| !suite.tests.is_empty());
        // A group is only there where it tells two things apart.
        let several_projects = projects.iter().filter(has_tests).nth(1).is_some();
        let several_suites = |project: &ProjectView| project.suites.len() > 1;

        let mut rows: Vec<Row> = Vec::new();
        for part in Part::ALL {
            let part_key = format!("\u{1f}{}", part.name());
            let part_is_open = folds.is_open(&part_key, part, true);
            // What failed stands there at once, with where it is beside it.
            let grouped = part != Part::Failed;
            let head = rows.len();
            let (mut count, mut took) = (0, Duration::ZERO);
            rows.push(Row::group(Target::Part(part), part_key.clone(), 0, (part.name().to_owned(), String::new()), part_is_open));
            for (p, project) in projects.iter().enumerate() {
                let project_has = has(&project.name);
                let (project_row, project_first) = (rows.len(), count);
                let mut project_is_open = part_is_open;
                let mut depth = 0;
                if grouped && several_projects {
                    let key = format!("{part_key}\u{1f}{}", project.id);
                    let is_open = folds.is_open(&key, part, false);
                    let label = (project.name.clone(), project.kind.label().to_owned());
                    if part_is_open {
                        rows.push(Row::group(Target::Project(p), key, 1, label, is_open));
                    }
                    project_is_open &= is_open;
                    depth = 2;
                }
                for (s, suite) in project.suites.iter().enumerate() {
                    let suite_has = project_has || has(&suite.name);
                    let (suite_row, suite_first) = (rows.len(), count);
                    let mut suite_is_open = project_is_open;
                    let mut depth = depth;
                    if grouped && several_suites(project) {
                        // It has an arrow as the head of its part has one, so it stands further in than that.
                        depth = depth.max(1);
                        let key = format!("{part_key}\u{1f}{}", suite.key);
                        let is_open = folds.is_open(&key, part, false);
                        if project_is_open {
                            rows.push(Row::group(Target::Suite(p, s), key, depth, suite_label(project, suite), is_open));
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
                        let is_open = !test.cases.is_empty() && folds.is_open(&test.key, part, false);
                        let where_it_is = !grouped && (several_projects || several_suites(project));
                        let beside = if where_it_is { suite_label(project, suite).0 } else { String::new() };
                        rows.push(test_row(Target::Test(p, s, t), test, project.kind, depth, beside, is_open));
                        if is_open {
                            rows.extend(cases(test, (p, s, t), depth + 1));
                        }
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
        let has_cases = rows.iter().any(|row| matches!(row.target, Target::Test(..)) && row.is_open.is_some());
        Self { rows, has_cases, is_running }
    }

    /// Whether a row can be run by itself.
    fn can_run(&self, row: &Row) -> bool {
        !self.is_running && !matches!(row.target, Target::Part(_) | Target::Case(..))
    }
}

fn test_row(target: Target, test: &TestView, kind: TestKind, depth: usize, beside: String, is_open: bool) -> Row {
    Row {
        key: test.key.clone(),
        target,
        depth,
        label: shown_name(kind, &test.name).to_owned(),
        beside,
        says: test.duration.map(format_duration).unwrap_or_default(),
        outcome: test.outcome,
        running: test.running,
        is_open: (!test.cases.is_empty()).then_some(is_open),
    }
}

fn cases(test: &TestView, (p, s, t): (usize, usize, usize), depth: usize) -> impl Iterator<Item = Row> {
    test.cases.iter().enumerate().map(move |(c, case)| Row {
        key: format!("{}\u{1f}case\u{1f}{c}", test.key),
        target: Target::Case(p, s, t, c),
        depth,
        label: if case.name.is_empty() { test.name.clone() } else { case.name.clone() },
        beside: String::new(),
        says: case.duration.map(format_duration).unwrap_or_default(),
        outcome: case.outcome,
        running: false,
        is_open: None,
    })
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
        TestKind::Python => name.strip_prefix("test_").filter(|rest| !rest.is_empty()).unwrap_or(name),
        _ => name,
    }
}

/// How a group is called: a script by its file with the folder beside it, everything else as its language calls it.
fn suite_label(project: &ProjectView, suite: &SuiteView) -> (String, String) {
    let (name, folder) = match project.kind {
        TestKind::Hidl | TestKind::Python | TestKind::JavaScript | TestKind::Go | TestKind::D => {
            suite.name.rsplit_once(['/', '\\']).map_or((suite.name.as_str(), ""), |(folder, name)| (name, folder))
        }
        TestKind::Rust | TestKind::Dotnet | TestKind::Java | TestKind::CTest => (suite.name.as_str(), ""),
    };
    // The tests that stand at the top of a crate are in no module.
    let name = if name.is_empty() || name == "." { project.name.as_str() } else { name };
    (name.to_owned(), folder.to_owned())
}

impl LineSource for TestLines {
    fn count(&self) -> usize {
        self.rows.len()
    }

    fn is_head(&self, at: usize) -> bool {
        self.rows[at].is_part()
    }

    fn line(&self, at: usize) -> ListLine {
        let row = &self.rows[at];
        let says = if row.says.is_empty() { Vec::new() } else { vec![(row.says.clone(), Tone::Neutral)] };
        let line = ListLine {
            name: row.label.clone(),
            note: row.beside.clone(),
            says,
            depth: row.depth,
            opens: row.is_open,
            is_head: row.is_part(),
            tools: if self.can_run(row) { vec![LineTool::new(Icon::PLAY, "Run (Enter)")] } else { Vec::new() },
            ..ListLine::default()
        };
        if !matches!(row.target, Target::Test(..) | Target::Case(..)) {
            return line;
        }
        let (icon, tone) = match row.outcome {
            _ if row.running => (Icon::CLOCK, Tone::Warning),
            TestOutcome::Passed => (Icon::CHECK, Tone::Success),
            TestOutcome::Failed => (Icon::ERROR, Tone::Danger),
            TestOutcome::Skipped => (Icon::DASH, Tone::Neutral),
            TestOutcome::NotRun => (Icon::RING, Tone::Neutral),
        };
        ListLine { sign: Some(LineSign::Icon(icon, Ink::Tone(tone))), keeps_room: self.has_cases, ..line }
    }

    fn id(&self, at: usize) -> Option<u64> {
        let mut hasher = DefaultHasher::new();
        self.rows.get(at)?.key.hash(&mut hasher);
        Some(hasher.finish())
    }

    /// From what is in a group to the group, and from there to its part.
    fn parent(&self, at: usize) -> Option<usize> {
        let row = self.rows.get(at).filter(|row| !row.is_part())?;
        let holds = |above: &Row| above.is_part() || above.is_open.is_some() && above.depth < row.depth;
        self.rows[..at].iter().rposition(holds)
    }
}
