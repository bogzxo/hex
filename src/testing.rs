//! Test Explorer (C# `Hex.Dawn/Tests/HexTestExplorer*.cs`): finds the tests of the workspace by
//! reading its source, runs them with the tool of their language on background threads, reads the
//! results back and keeps every test's last outcome, duration, failure message and clickable stack.
//!
//! [`TestController`] is the model and the only thing that starts processes, and only when the
//! user asks (a run, Refresh, the explorer shown). [`TestExplorerPanel`] is the widget.
//! `src/app/testing.rs` joins the two to `HexApp`.
//!
//! Nothing here blocks the UI thread: discovery and every run are threads that talk through
//! channels drained by [`TestController::poll`] once a frame.

pub mod debugged;
pub mod discover;
pub mod go;
pub mod hidl;
pub mod java;
pub mod javascript;
pub mod junit;
pub mod model;
pub mod native;
pub mod panel;
pub mod runners;

use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

pub use model::{
    CaseResult, RunRequest, StackFrame, TestCase, TestKind, TestNotice, TestOutcome, TestProject,
    TestResult, format_duration, test_key, without_arguments,
};
pub use panel::{CaseView, ProjectView, SuiteView, TestExplorerPanel, TestPanelAction, TestView};

use runners::{OutputParser, ParsedResult, PlannedCommand};

use crate::tools::python::Pythons;

/// How a repeat of the last run is made.
#[derive(Debug, Clone, PartialEq, Eq)]
enum LastRun {
    All,
    Failed,
    Request(RunRequest),
}

/// Somebody waits for a run to end, such as an agent.
#[derive(Debug, Clone)]
pub struct Order {
    /// Ends this run and no other.
    pub stop: Arc<AtomicBool>,
    pub done: Sender<RunDone>,
}

/// How a run went that somebody waited for. When it couldn't even begin, `why` has the reason.
#[derive(Debug, Clone, Default)]
pub struct RunDone {
    pub what: String,
    /// Each test that ran, with the project's name for it.
    pub results: Vec<(TestCase, CaseResult)>,
    /// The end of what the commands have said.
    pub output: Vec<String>,
    pub exit: Option<i32>,
    pub why: Option<String>,
    pub took: Duration,
}

/// So many lines of the output are kept for the one who waits.
const MOST_KEPT: usize = 600;

/// A run that waits for the one before it.
struct Queued {
    request: RunRequest,
    order: Option<Order>,
}

impl From<RunRequest> for Queued {
    fn from(request: RunRequest) -> Self {
        Self { request, order: None }
    }
}

enum RunMsg {
    Line(String),
    Result(ParsedResult),
    Done {
        exit: Option<i32>,
        error: Option<String>,
    },
}

struct ActiveRun {
    rx: Receiver<RunMsg>,
    cancel: Arc<AtomicBool>,
    request: RunRequest,
    project: String,
    kind: TestKind,
    started: Instant,
    passed: usize,
    failed: usize,
    skipped: usize,
    cancelled: bool,
    /// The keys the run was waiting on, dropped when it ends without having said anything.
    waiting: HashSet<String>,
    order: Option<Order>,
    /// The names of the tests that have a result, in the order they came, and the output, both for `order`.
    seen: Vec<String>,
    said: VecDeque<String>,
}

/// What the explorer knows: the projects found, how each test came out, and the run going.
#[derive(Default)]
pub struct TestController {
    roots: Vec<PathBuf>,
    projects: Vec<TestProject>,
    results: HashMap<String, Vec<CaseResult>>,
    last_receipt: Option<crate::agentic::receipts::RunReceipt>,
    waiting: HashSet<String>,
    generation: u64,
    discovering: bool,
    discovered: bool,
    rediscover: bool,
    discover_rx: Option<Receiver<(u64, Vec<TestProject>)>>,
    queue: VecDeque<Queued>,
    active: Option<ActiveRun>,
    last_run: Option<LastRun>,
    /// Since when tests are running.
    began: Option<Instant>,
    /// How long the last run took, all its projects together, and when it was over.
    ended: Option<(Duration, Instant)>,
    notices: Vec<TestNotice>,
    output: Vec<String>,
    revision: u64,
    /// Which Python runs the tests of a folder. The window keeps it up to date.
    pub pythons: Pythons,
}

impl TestController {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    // -----------------------------------------------------------------------------------------
    // State
    // -----------------------------------------------------------------------------------------

    /// Counts up on every change a view needs to redraw for.
    #[must_use]
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    #[must_use]
    pub const fn is_discovering(&self) -> bool {
        self.discovering
    }

    #[must_use]
    pub const fn is_discovered(&self) -> bool {
        self.discovered
    }

    /// Whether the tests are known and nobody asked to look again. While tests run nobody looks.
    #[must_use]
    pub const fn is_settled(&self) -> bool {
        self.discovered && !self.discovering && (!self.rediscover || self.active.is_some())
    }

    #[must_use]
    pub fn is_running(&self) -> bool {
        self.active.is_some() || !self.queue.is_empty()
    }

    #[must_use]
    pub fn has_last_run(&self) -> bool {
        self.last_run.is_some()
    }

    #[must_use]
    pub fn projects(&self) -> &[TestProject] {
        &self.projects
    }

    #[must_use]
    pub fn roots(&self) -> &[PathBuf] {
        &self.roots
    }

    /// Whether a test came out failed last time.
    #[must_use]
    pub fn any_failed(&self) -> bool {
        self.results.values().any(|cases| {
            cases
                .iter()
                .any(|c| c.result.outcome == TestOutcome::Failed)
        })
    }

    /// How many tests passed and how many failed, of those that ran.
    #[must_use]
    pub fn ran(&self) -> (usize, usize) {
        let mut ran = (0, 0);
        for cases in self.results.values() {
            let has = |outcome| cases.iter().any(|case| case.result.outcome == outcome);
            if has(TestOutcome::Failed) {
                ran.1 += 1;
            } else if has(TestOutcome::Passed) {
                ran.0 += 1;
            }
        }
        ran
    }

    /// The notices (each said once) since last asked.
    pub fn take_notices(&mut self) -> Vec<TestNotice> {
        std::mem::take(&mut self.notices)
    }

    /// The command lines and output of the runs since last asked, for the Output panel.
    pub fn take_output(&mut self) -> Vec<String> {
        std::mem::take(&mut self.output)
    }

    fn bump(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }

    fn say(&mut self, text: impl Into<String>, is_error: bool) {
        self.notices.push(TestNotice::say(text, is_error));
    }

    /// The workspace changed: everything about the old one is let go (C# `WorkspaceChanged`).
    pub fn set_roots(&mut self, roots: Vec<PathBuf>) {
        if self.roots == roots {
            return;
        }
        self.cancel();
        self.generation += 1;
        self.roots = roots;
        self.projects.clear();
        self.results.clear();
        self.waiting.clear();
        self.queue.clear();
        self.last_run = None;
        (self.began, self.ended) = (None, None);
        self.discovering = false;
        self.discovered = false;
        self.discover_rx = None;
        self.bump();
    }

    // -----------------------------------------------------------------------------------------
    // Discovery
    // -----------------------------------------------------------------------------------------

    /// Finds the tests again, on a thread of its own. Does nothing while a discovery is going.
    pub fn discover(&mut self) {
        if self.discovering {
            self.rediscover = true;
            return;
        }
        self.discovering = true;
        self.rediscover = false;
        let generation = self.generation;
        let roots = self.roots.clone();
        let (tx, rx) = crate::answers::channel();
        self.discover_rx = Some(rx);
        let spawned = thread::Builder::new()
            .name("hex test discovery".to_owned())
            .spawn(move || {
                let projects = discover::discover_projects(&roots);
                let _ = tx.send((generation, projects));
            });
        if spawned.is_err() {
            self.discovering = false;
            self.discover_rx = None;
            self.say("Can't start test discovery: no thread available", true);
        }
        self.bump();
    }

    /// A source file was saved: tests are looked for again when it is one that can hold them.
    pub fn file_saved(&mut self, path: &Path) {
        if !self.discovered {
            return;
        }
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let relevant = ["rs", "cs", "py", "hor", "go", "d", "java", "cpp", "cc", "cxx", "c"].iter().any(|ext| {
            path.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case(ext))
        }) || javascript::may_have_tests(path)
            || ["cargo.toml", "package.json", "cmakelists.txt"].contains(&name.as_str())
            || name.ends_with(".csproj");
        if relevant && self.roots.iter().any(|root| path.starts_with(root)) {
            self.rediscover = true;
        }
    }

    // -----------------------------------------------------------------------------------------
    // Running
    // -----------------------------------------------------------------------------------------

    /// Ctrl+R A: every test of every test project, one project after the other.
    pub fn run_all(&mut self) {
        self.last_run = Some(LastRun::All);
        let requests: Vec<RunRequest> = self
            .projects
            .iter()
            .map(|p| RunRequest {
                project: p.id.clone(),
                names: None,
                what: format!("All tests in {}", p.name),
                debug: false,
            })
            .collect();
        if requests.is_empty() {
            self.say("No tests found in this workspace", true);
            return;
        }
        self.queue.extend(requests.into_iter().map(Queued::from));
        self.bump();
    }

    /// The tests that failed last time, a request for each project.
    #[must_use]
    pub fn failed(&self) -> Vec<RunRequest> {
        let mut requests = Vec::new();
        for project in &self.projects {
            let names: Vec<String> = project
                .tests
                .iter()
                .filter(|t| {
                    self.results
                        .get(&test_key(&project.id, &t.full_name))
                        .is_some_and(|cases| {
                            cases
                                .iter()
                                .any(|c| c.result.outcome == TestOutcome::Failed)
                        })
                })
                .map(|t| t.full_name.clone())
                .collect();
            if !names.is_empty() {
                requests.push(RunRequest {
                    project: project.id.clone(),
                    names: Some(names),
                    what: format!("Failed tests in {}", project.name),
                    debug: false,
                });
            }
        }
        requests
    }

    /// The tests that failed last time again.
    pub fn run_failed(&mut self) {
        self.last_run = Some(LastRun::Failed);
        let requests = self.failed();
        if requests.is_empty() {
            self.say("No failed tests", false);
            return;
        }
        self.queue.extend(requests.into_iter().map(Queued::from));
        self.bump();
    }

    /// Runs the tests of one request (and remembers it for Repeat Last Run).
    pub fn run(&mut self, request: RunRequest) {
        self.last_run = Some(LastRun::Request(request.clone()));
        self.queue.push_back(request.into());
        self.bump();
    }

    /// As [`Self::run`], for somebody who waits for the result.
    pub fn run_for(&mut self, request: RunRequest, order: Order) {
        self.last_run = Some(LastRun::Request(request.clone()));
        self.queue.push_back(Queued { request, order: Some(order) });
        self.bump();
    }

    /// Ctrl+R L. False when there is nothing to repeat.
    pub fn repeat_last(&mut self) -> bool {
        match self.last_run.clone() {
            None => false,
            Some(LastRun::All) => {
                self.run_all();
                true
            }
            Some(LastRun::Failed) => {
                self.run_failed();
                true
            }
            Some(LastRun::Request(request)) => {
                self.run(request);
                true
            }
        }
    }

    /// Stops the run going and drops the ones waiting. What ran so far keeps its results.
    pub fn cancel(&mut self) {
        self.queue.clear();
        if let Some(run) = &mut self.active {
            run.cancelled = true;
            run.cancel.store(true, Ordering::SeqCst);
        }
    }

    fn start(&mut self, queued: Queued) {
        let Queued { request, order } = queued;
        if order.as_ref().is_some_and(|order| order.stop.load(Ordering::SeqCst)) {
            return;
        }
        if let Err(why) = self.begin(request, order.clone()) {
            self.say(why.clone(), true);
            if let Some(order) = order {
                let _ = order.done.send(RunDone { why: Some(why), ..RunDone::default() });
            }
        }
    }

    /// Starts a run, or says why it can't.
    fn begin(&mut self, request: RunRequest, order: Option<Order>) -> Result<(), String> {
        let project = self.projects.iter().find(|p| p.id == request.project).cloned();
        let project = project.ok_or("Test project not found. Refresh Tests updates the list.")?;
        let reports = std::env::temp_dir().join("hex-tests");
        let _ = std::fs::create_dir_all(&reports);
        let python = if project.kind == TestKind::Python {
            self.pythons.for_place(&project.root).path().map(|path| path.to_string_lossy().into_owned())
        } else {
            None
        };
        if project.kind == TestKind::Python && python.is_none() {
            return Err("Python is required to run these tests".to_owned());
        }
        // One that failed is asked for again to see whether it fails still, so it gets the values that it failed with.
        let seeds = request.names.iter().flatten().filter_map(|name| Some((name.clone(), self.seed_of(&project.id, name)?))).collect();
        let commands = runners::plan(&project, request.names.as_deref(), &seeds, &reports, python.as_deref())?;

        let covered: Vec<&TestCase> = match &request.names {
            None => project.tests.iter().collect(),
            Some(names) => project
                .tests
                .iter()
                .filter(|t| {
                    names.iter().any(|n| {
                        without_arguments(n) == t.full_name || t.full_name.starts_with(n.as_str())
                    })
                })
                .collect(),
        };
        let waiting: HashSet<String> = covered
            .into_iter()
            .map(|t| test_key(&project.id, &t.full_name))
            .collect();
        self.waiting.extend(waiting.iter().cloned());

        let (tx, rx) = crate::answers::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&cancel);
        let worker_project = project.clone();
        let names = request.names.clone();
        let spawned = thread::Builder::new()
            .name("hex test run".to_owned())
            .spawn(move || {
                execute(
                    &worker_project,
                    names.as_deref(),
                    commands,
                    python.as_deref(),
                    &tx,
                    &flag,
                );
            });
        if spawned.is_err() {
            for key in &waiting {
                self.waiting.remove(key);
            }
            return Err("Can't start the test run: no thread available".to_owned());
        }
        // Until now it said that it looks for them, and a build can take a minute.
        self.say("Running tests...".to_owned(), false);
        self.output.push(format!("--- Tests: {} ---", request.what));
        self.active = Some(ActiveRun {
            rx,
            cancel,
            project: project.id.clone(),
            kind: project.kind,
            request,
            started: Instant::now(),
            passed: 0,
            failed: 0,
            skipped: 0,
            cancelled: false,
            waiting,
            order,
            seen: Vec::new(),
            said: VecDeque::new(),
        });
        self.bump();
        Ok(())
    }

    // -----------------------------------------------------------------------------------------
    // Per frame
    // -----------------------------------------------------------------------------------------

    /// Takes in what the threads have said, starts the next run in the queue. Cheap when idle.
    pub fn poll(&mut self) {
        self.poll_discovery();
        let is_unwanted = |order: &Option<Order>| order.as_ref().is_some_and(|order| order.stop.load(Ordering::SeqCst));
        if let Some(run) = self.active.as_mut().filter(|run| !run.cancelled && is_unwanted(&run.order)) {
            run.cancelled = true;
            run.cancel.store(true, Ordering::SeqCst);
        }
        self.poll_run();
        if self.active.is_none()
            && let Some(queued) = self.queue.pop_front()
        {
            self.start(queued);
        }
        match (self.is_running(), self.began) {
            (true, None) => self.began = Some(Instant::now()),
            (false, Some(began)) => {
                self.began = None;
                self.ended = Some((began.elapsed(), Instant::now()));
                self.bump();
            }
            _ => {}
        }
        if self.rediscover && !self.discovering && self.active.is_none() {
            self.discover();
        }
    }

    /// How long the last run took and when it was over.
    #[must_use]
    pub const fn last_ended(&self) -> Option<(Duration, Instant)> {
        self.ended
    }

    fn poll_discovery(&mut self) {
        let Some(rx) = &self.discover_rx else {
            return;
        };
        match rx.try_recv() {
            Ok((generation, projects)) => {
                self.discover_rx = None;
                self.discovering = false;
                if generation != self.generation {
                    // The workspace changed while it was looking.
                    self.discover();
                    return;
                }
                self.projects = projects;
                self.discovered = true;
                let known: HashSet<String> = self
                    .projects
                    .iter()
                    .flat_map(|p| p.tests.iter().map(|t| test_key(&p.id, &t.full_name)))
                    .collect();
                self.results.retain(|key, _| known.contains(key));
                self.bump();
            }
            Err(mpsc::TryRecvError::Empty) => {}
            Err(mpsc::TryRecvError::Disconnected) => {
                self.discover_rx = None;
                self.discovering = false;
                self.say("Test discovery failed", true);
                self.bump();
            }
        }
    }

    fn poll_run(&mut self) {
        let mut messages = Vec::new();
        let mut finished = None;
        if let Some(run) = &self.active {
            loop {
                match run.rx.try_recv() {
                    Ok(RunMsg::Done { exit, error }) => {
                        finished = Some((exit, error));
                        break;
                    }
                    Ok(message) => messages.push(message),
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        finished =
                            Some((None, Some("The test run ended unexpectedly".to_owned())));
                        break;
                    }
                }
                if messages.len() > 4000 {
                    break;
                }
            }
        }
        if messages.is_empty() && finished.is_none() {
            return;
        }
        for message in messages {
            match message {
                RunMsg::Line(line) => {
                    if let Some(run) = self.active.as_mut().filter(|run| run.order.is_some()) {
                        if run.said.len() == MOST_KEPT {
                            run.said.pop_front();
                        }
                        run.said.push_back(line.clone());
                    }
                    self.output.push(line);
                }
                RunMsg::Result(parsed) => self.apply_result(parsed),
                RunMsg::Done { .. } => {}
            }
        }
        if let Some((exit, error)) = finished {
            self.finish_run(exit, error);
        }
        self.bump();
    }

    /// The last test run seen to its end.
    #[must_use]
    pub const fn last_receipt(&self) -> Option<crate::agentic::receipts::RunReceipt> {
        self.last_receipt
    }

    // -----------------------------------------------------------------------------------------
    // Evidence beside the code
    // -----------------------------------------------------------------------------------------

    /// How the tests of `file` came out, by the 0-based line of each test's header in `lines`.
    /// Tests that did not run are left out, so a mark is always backed by a run.
    #[must_use]
    pub fn file_marks(&self, file: &Path, lines: &[String]) -> Vec<FileTestMark> {
        let mut marks = Vec::new();
        for project in &self.projects {
            for test in &project.tests {
                if !test.file.as_deref().is_some_and(|f| same_path(f, file)) {
                    continue;
                }
                let key = test_key(&project.id, &test.full_name);
                let Some(cases) = self.results.get(&key) else {
                    continue;
                };
                let failed = cases
                    .iter()
                    .find(|c| c.result.outcome == TestOutcome::Failed);
                let passed = cases
                    .iter()
                    .any(|c| c.result.outcome == TestOutcome::Passed);
                if failed.is_none() && !passed {
                    continue;
                }
                let Some(line) = header_in(project, test, lines) else {
                    continue;
                };
                marks.push(FileTestMark {
                    line,
                    passed: failed.is_none(),
                    summary: failed.map(|c| failure_summary(&c.result.message)).unwrap_or_default(),
                });
            }
        }
        marks
    }

    /// What is known of the failed test whose header is nearest at or above `line`: the header's
    /// line and the words of the failure.
    #[must_use]
    pub fn failure_report(
        &self,
        file: &Path,
        lines: &[String],
        line: usize,
    ) -> Option<(usize, String)> {
        let mut nearest: Option<(usize, String)> = None;
        for project in &self.projects {
            for test in &project.tests {
                if !test.file.as_deref().is_some_and(|f| same_path(f, file)) {
                    continue;
                }
                let Some(case) = self
                    .results
                    .get(&test_key(&project.id, &test.full_name))
                    .and_then(|cases| {
                        cases
                            .iter()
                            .find(|c| c.result.outcome == TestOutcome::Failed)
                    })
                else {
                    continue;
                };
                let Some(header) = header_in(project, test, lines).filter(|&header| header <= line) else {
                    continue;
                };
                if nearest.as_ref().is_some_and(|(at, _)| *at > header) {
                    continue;
                }
                let mut text = format!("{} failed\n\n{}", test.full_name, case.result.message);
                if !case.result.frames.is_empty() {
                    text.push('\n');
                    for frame in &case.result.frames {
                        text.push('\n');
                        text.push_str(&frame.text);
                    }
                }
                nearest = Some((header, text));
            }
        }
        nearest
    }

    /// What made up the values that a test failed with when it ran last.
    #[must_use]
    pub fn seed_of(&self, project: &str, full_name: &str) -> Option<u64> {
        let cases = self.results.get(&test_key(project, full_name))?;
        cases.iter().find(|case| case.result.outcome == TestOutcome::Failed)?.result.seed
    }

    /// What debugs the first failed test of a HIDL script.
    #[must_use]
    pub fn hidl_failure(&self, file: &Path) -> Option<RunRequest> {
        let failed = |project: &TestProject, test: &TestCase| {
            let cases = self.results.get(&test_key(&project.id, &test.full_name));
            cases.is_some_and(|cases| cases.iter().any(|case| case.result.outcome == TestOutcome::Failed))
        };
        self.projects.iter().filter(|project| project.kind == TestKind::Hidl).find_map(|project| {
            let test = project.tests.iter().find(|test| test.file.as_deref().is_some_and(|f| same_path(f, file)) && failed(project, test))?;
            Some(RunRequest { project: project.id.clone(), names: Some(vec![test.full_name.clone()]), what: test.name.clone(), debug: true })
        })
    }

    fn apply_result(&mut self, parsed: ParsedResult) {
        let Some(run) = &self.active else {
            return;
        };
        let project_id = run.project.clone();
        let kind = run.kind;
        let Some(index) = self.projects.iter().position(|p| p.id == project_id) else {
            return;
        };
        let base = self.resolve_name(index, kind, &parsed.name);
        let key = test_key(&project_id, &base);
        if self.waiting.remove(&key) {
            self.results.remove(&key);
        }
        if let Some(run) = &mut self.active {
            // Whoever runs one test of a file hears of the others that they were skipped.
            if parsed.result.outcome == TestOutcome::Skipped && run.request.names.is_some() && !run.waiting.contains(&key) && !run.seen.contains(&base) {
                return;
            }
            run.waiting.remove(&key);
            if run.order.is_some() && !run.seen.contains(&base) {
                run.seen.push(base.clone());
            }
        }
        let outcome = parsed.result.outcome;
        // The outcome that counts for the summary: set when the case is new or changed outcome.
        let mut counted = Some(outcome);
        let cases = self.results.entry(key).or_default();
        match cases.iter_mut().find(|c| c.name == parsed.name) {
            // A later line about the same test (a failure's text) fills in what the first lacked.
            Some(existing) => {
                if existing.result.outcome == outcome {
                    counted = None;
                    if parsed.result.duration.is_some() {
                        existing.result.duration = parsed.result.duration;
                    }
                    existing.result.ticks = parsed.result.ticks.or(existing.result.ticks);
                    (existing.result.cases, existing.result.seed) = (parsed.result.cases, parsed.result.seed);
                    if !parsed.result.message.is_empty() {
                        existing.result.message = parsed.result.message;
                    }
                    if !parsed.result.frames.is_empty() {
                        existing.result.frames = parsed.result.frames;
                    }
                    if !parsed.result.printed.is_empty() {
                        existing.result.printed = parsed.result.printed;
                    }
                } else {
                    existing.result = parsed.result;
                }
            }
            None => cases.push(CaseResult {
                name: parsed.name,
                result: parsed.result,
            }),
        }
        if let (Some(run), Some(outcome)) = (&mut self.active, counted) {
            match outcome {
                TestOutcome::Passed => run.passed += 1,
                TestOutcome::Failed => run.failed += 1,
                TestOutcome::Skipped => run.skipped += 1,
                TestOutcome::NotRun => {}
            }
        }
    }

    /// The test a reported name is of, a new one when the source scan did not find it (C#
    /// `DotnetTests.Reconcile`).
    fn resolve_name(&mut self, index: usize, kind: TestKind, reported: &str) -> String {
        let project = &mut self.projects[index];
        let base = match kind {
            TestKind::Dotnet => without_arguments(reported).to_owned(),
            TestKind::Java => Some(java::without_values(reported)).filter(|name| !name.ends_with('.')).unwrap_or(reported).to_owned(),
            // `TestAdds/two` is a part of `TestAdds`.
            TestKind::Go => match reported.split_once("::") {
                Some((folder, test)) => format!("{folder}::{}", test.split('/').next().unwrap_or(test)),
                None => reported.to_owned(),
            },
            TestKind::JavaScript if !project.tests.iter().any(|test| test.full_name == reported) => {
                javascript::case_of(reported, &project.tests).map_or_else(|| reported.to_owned(), |test| test.full_name.clone())
            }
            TestKind::Python => {
                if reported.contains("::") {
                    reported.to_owned()
                } else {
                    let known: Vec<String> =
                        project.tests.iter().map(|t| t.full_name.clone()).collect();
                    OutputParser::unittest_to_node(reported, &known)
                        .unwrap_or_else(|| reported.to_owned())
                }
            }
            _ => reported.to_owned(),
        };
        if project.tests.iter().any(|t| t.full_name == base) {
            return base;
        }
        // Rust names of integration tests carry no file; match the one that ends the same.
        if kind == TestKind::Rust
            && let Some(found) = project.tests.iter().find(|t| {
                base.ends_with(&format!("::{}", t.full_name))
                    || t.full_name.ends_with(&format!("::{base}"))
            })
        {
            return found.full_name.clone();
        }
        let (suite, name) = match kind {
            TestKind::Dotnet | TestKind::Java | TestKind::CTest => base.rsplit_once('.').unwrap_or(("", base.as_str())),
            // Anything may stand in a sentence.
            TestKind::Hidl => base.split_once("::").unwrap_or(("", base.as_str())),
            _ => base.rsplit_once("::").unwrap_or(("", base.as_str())),
        };
        let (suite, name) = (suite.to_owned(), name.to_owned());
        project.tests.push(TestCase {
            full_name: base.clone(),
            suite,
            name,
            scene: None,
            file: None,
            line: 0,
        });
        base
    }

    fn finish_run(&mut self, exit: Option<i32>, error: Option<String>) {
        let Some(run) = self.active.take() else {
            return;
        };
        // Whatever the run was waiting on and never said anything about is no longer asserted.
        for key in &run.waiting {
            self.waiting.remove(key);
            if !run.cancelled {
                self.results.remove(key);
            }
        }
        if let Some(order) = &run.order {
            let project = self.projects.iter().find(|project| project.id == run.project);
            let of = |base: &String| {
                let test = project?.tests.iter().find(|test| test.full_name == *base)?;
                let cases = self.results.get(&test_key(&run.project, base))?;
                Some(cases.iter().map(|case| (test.clone(), case.clone())).collect::<Vec<_>>())
            };
            let _ = order.done.send(RunDone {
                what: run.request.what.clone(),
                results: run.seen.iter().filter_map(of).flatten().collect(),
                output: run.said.iter().cloned().collect(),
                exit,
                why: error.clone().or_else(|| run.cancelled.then(|| "The test run was stopped.".to_owned())),
                took: run.started.elapsed(),
            });
        }
        let what = &run.request.what;
        let took = format_duration(run.started.elapsed());
        let total = run.passed + run.failed + run.skipped;
        if let Some(error) = error {
            self.say(error, true);
        } else if run.cancelled {
            self.say(format!("{what}: stopped after {total} tests"), false);
        } else if total == 0 {
            if exit == Some(0) {
                self.say(format!("{what}: no tests ran"), false);
            } else {
                self.say(
                    format!(
                        "{what}: no tests ran, the build or the test command failed. See Output."
                    ),
                    true,
                );
            }
        } else {
            self.say(
                format!(
                    "{what}: {} passed, {} failed, {} skipped ({took})",
                    run.passed, run.failed, run.skipped
                ),
                run.failed > 0,
            );
        }
        if !run.cancelled && total > 0 {
            let started = std::time::SystemTime::now()
                .checked_sub(run.started.elapsed())
                .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
            self.last_receipt = Some(crate::agentic::receipts::RunReceipt {
                started,
                passed: Some(run.passed),
                failed: run.failed,
            });
        }
        self.bump();
    }

    // -----------------------------------------------------------------------------------------
    // Caret to test
    // -----------------------------------------------------------------------------------------

    /// The tests the caret (1-based `line`) is in: the test whose declaration is the last at or
    /// above it, else every test of the file. `None` when the file holds no tests (C#
    /// `TestsHere`).
    #[must_use]
    pub fn tests_at(&self, file: &Path, line: usize) -> Option<RunRequest> {
        for project in &self.projects {
            let mut in_file: Vec<&TestCase> = project
                .tests
                .iter()
                .filter(|t| t.file.as_deref().is_some_and(|f| same_path(f, file)))
                .collect();
            if in_file.is_empty() {
                continue;
            }
            in_file.sort_by_key(|t| t.line);
            let at = in_file.iter().rev().find(|t| t.line <= line);
            let (names, what) = match at {
                Some(test) => (vec![test.full_name.clone()], test.name.clone()),
                None => (
                    in_file.iter().map(|t| t.full_name.clone()).collect(),
                    file.file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("file")
                        .to_owned(),
                ),
            };
            return Some(RunRequest {
                project: project.id.clone(),
                names: Some(names),
                what,
                debug: false,
            });
        }
        None
    }

    /// The project (id, working folder, kind) a request is of.
    #[must_use]
    pub fn project_of(&self, request: &RunRequest) -> Option<&TestProject> {
        self.projects.iter().find(|p| p.id == request.project)
    }

    // -----------------------------------------------------------------------------------------
    // View model
    // -----------------------------------------------------------------------------------------

    /// What the explorer draws: every project, its suites and tests with how they came out.
    #[must_use]
    pub fn snapshot(&self) -> Vec<ProjectView> {
        let running_project = self.active.as_ref().map(|r| r.project.as_str());
        self.projects
            .iter()
            .map(|project| {
                let mut suites: Vec<SuiteView> = Vec::new();
                for test in &project.tests {
                    let key = test_key(&project.id, &test.full_name);
                    let view = self.view_of(&key, test, self.waiting.contains(&key));
                    match suites.iter_mut().find(|s| s.name == test.suite) {
                        Some(suite) => suite.tests.push(view),
                        None => suites.push(SuiteView {
                            key: format!("{}\u{1f}suite\u{1f}{}", project.id, test.suite),
                            name: test.suite.clone(),
                            tests: vec![view],
                        }),
                    }
                }
                ProjectView {
                    id: project.id.clone(),
                    name: project.name.clone(),
                    kind: project.kind,
                    running: running_project == Some(project.id.as_str()),
                    suites,
                }
            })
            .collect()
    }

    fn view_of(&self, key: &str, test: &TestCase, waiting: bool) -> TestView {
        let cases = self.results.get(key).map_or(&[][..], Vec::as_slice);
        let outcome = if cases
            .iter()
            .any(|c| c.result.outcome == TestOutcome::Failed)
        {
            TestOutcome::Failed
        } else if cases
            .iter()
            .any(|c| c.result.outcome == TestOutcome::Passed)
        {
            TestOutcome::Passed
        } else if cases
            .iter()
            .any(|c| c.result.outcome == TestOutcome::Skipped)
        {
            TestOutcome::Skipped
        } else {
            TestOutcome::NotRun
        };
        let duration = cases
            .iter()
            .filter_map(|c| c.result.duration)
            .fold(None, |sum: Option<Duration>, d| {
                Some(sum.unwrap_or_default() + d)
            });
        let worst = cases
            .iter()
            .find(|c| c.result.outcome == TestOutcome::Failed)
            .or_else(|| cases.first());
        TestView {
            key: key.to_owned(),
            full_name: test.full_name.clone(),
            name: test.name.clone(),
            scene: test.scene.clone(),
            outcome,
            running: waiting,
            duration,
            ticks: worst.and_then(|c| c.result.ticks),
            message: worst.map(|c| c.result.message.clone()).unwrap_or_default(),
            frames: worst.map(|c| c.result.frames.clone()).unwrap_or_default(),
            file: test.file.clone(),
            line: test.line,
            cases: if cases.len() > 1 || cases.iter().any(|c| c.name != test.full_name) {
                cases
                    .iter()
                    .map(|c| CaseView {
                        name: c
                            .name
                            .strip_prefix(&test.full_name)
                            .unwrap_or(&c.name)
                            .to_owned(),
                        outcome: c.result.outcome,
                        duration: c.result.duration,
                        message: c.result.message.clone(),
                        frames: c.result.frames.clone(),
                    })
                    .collect()
            } else {
                Vec::new()
            },
        }
    }
}

/// How one test of a file came out, for a mark beside its header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileTestMark {
    /// 0-based.
    pub line: usize,
    pub passed: bool,
    /// The failure in a few words, empty for a pass.
    pub summary: String,
}

/// The line where a test begins now, 0-based. Those of HIDL are found again by their names while somebody writes above them.
fn header_in(project: &TestProject, test: &TestCase, lines: &[String]) -> Option<usize> {
    match project.kind {
        TestKind::Hidl => lines.iter().position(|line| crate::tools::debug::function_header(line) == Some(test.name.as_str())),
        _ => test.line.checked_sub(1),
    }
}

/// A failure message as `expected X · got Y` where it says both, else its first line.
#[must_use]
pub fn failure_summary(message: &str) -> String {
    const MOST: usize = 72;
    let short = |text: &str| {
        let text = text.trim().trim_matches([',', '`', '.']);
        match text.char_indices().nth(MOST) {
            Some((cut, _)) => format!("{}\u{2026}", &text[..cut]),
            None => text.to_owned(),
        }
    };
    let after = |label: &str| {
        message.lines().find_map(|line| {
            let line = line.trim_start();
            line.get(..label.len())
                .filter(|start| start.eq_ignore_ascii_case(label))
                .map(|_| &line[label.len()..])
        })
    };
    // xunit and friends
    if let (Some(expected), Some(got)) =
        (after("expected:"), after("actual:").or(after("but was:")))
    {
        return format!("expected {} \u{b7} got {}", short(expected), short(got));
    }
    // Rust's assert_eq, which does not say which side was expected
    if let (Some(left), Some(right)) = (after("left:"), after("right:")) {
        return format!("left {} \u{b7} right {}", short(left), short(right));
    }
    let first = message
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("failed");
    // pytest's `assert got == expected`
    if let Some((got, expected)) = first
        .strip_prefix("assert ")
        .and_then(|rest| rest.split_once(" == "))
    {
        return format!("expected {} \u{b7} got {}", short(expected), short(got));
    }
    // `expected 120, got 118`
    if let Some((expected, got)) = first
        .strip_prefix("expected ")
        .and_then(|rest| rest.split_once("got "))
    {
        return format!("expected {} \u{b7} got {}", short(expected), short(got));
    }
    short(first)
}

fn same_path(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| p.to_string_lossy().replace('\\', "/").to_ascii_lowercase();
    norm(a) == norm(b)
}

// ---------------------------------------------------------------------------------------------
// The worker thread of a run
// ---------------------------------------------------------------------------------------------

fn execute(
    project: &TestProject,
    names: Option<&[String]>,
    commands: Vec<PlannedCommand>,
    python: Option<&str>,
    tx: &crate::answers::Teller<RunMsg>,
    cancel: &Arc<AtomicBool>,
) {
    let mut last_exit = None;
    let mut error = None;
    let mut commands = commands;
    let mut unittest = false;
    let mut index = 0;
    while index < commands.len() {
        if cancel.load(Ordering::SeqCst) {
            break;
        }
        let command = commands[index].clone();
        index += 1;
        let _ = tx.send(RunMsg::Line(format!("> {}", command.display())));
        match run_command(&command, project, unittest, tx, cancel) {
            Ok((exit, no_pytest)) => {
                last_exit = exit;
                if command.is_needed && exit != Some(0) {
                    break;
                }
                if no_pytest
                    && !unittest
                    && let Some(python) = python
                {
                    let _ = tx.send(RunMsg::Line(
                        "pytest isn't installed, using unittest".to_owned(),
                    ));
                    unittest = true;
                    commands.push(runners::plan_unittest(project, names, python));
                }
            }
            Err(message) => {
                error = Some(message);
                break;
            }
        }
    }
    let _ = tx.send(RunMsg::Done {
        exit: last_exit,
        error,
    });
}

/// Runs one command, forwarding its lines and the results they hold. Returns its exit code and
/// whether it said pytest is missing.
fn run_command(
    command: &PlannedCommand,
    project: &TestProject,
    unittest: bool,
    tx: &crate::answers::Teller<RunMsg>,
    cancel: &Arc<AtomicBool>,
) -> Result<(Option<i32>, bool), String> {
    // Windows doesn't start a script such as `mvn.cmd` by its short name.
    let program = crate::tools::catalog::locate_on_path(&command.program).unwrap_or_else(|| PathBuf::from(&command.program));
    let begun = std::time::SystemTime::now();
    let mut process = horizon_tooling::process::hidden(program);
    process
        .args(&command.args)
        .current_dir(&command.cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("NO_COLOR", "1")
        .env("CARGO_TERM_COLOR", "never")
        .env("DOTNET_NOLOGO", "1")
        .env("DOTNET_CLI_UI_LANGUAGE", "en")
        .env("PYTHONUNBUFFERED", "1")
        .env("PYTHONIOENCODING", "utf-8");
    let mut started = crate::tools::programs::start(process).map_err(|e| format!("Can't start {}: {e}", command.program))?;

    let (line_tx, line_rx) = mpsc::channel::<String>();
    if let Some(out) = started.child.stdout.take() {
        let tx = line_tx.clone();
        thread::spawn(move || read_lines(out, &tx));
    }
    if let Some(err) = started.child.stderr.take() {
        let tx = line_tx.clone();
        thread::spawn(move || read_lines(err, &tx));
    }
    drop(line_tx);

    let kind = project.kind;
    let mut parser = OutputParser::new(kind, &command.cwd, unittest);
    let mut no_pytest = false;
    let mut killed = false;
    let mut last_words = crate::tools::programs::LastWords::default();
    loop {
        match line_rx.recv_timeout(Duration::from_millis(50)) {
            Ok(line) => {
                last_words.heard();
                if kind == TestKind::Python && line.contains("No module named pytest") {
                    no_pytest = true;
                }
                for parsed in parser.feed(&line) {
                    let _ = tx.send(RunMsg::Result(parsed));
                }
                if let Some(line) = parser.shown(line) {
                    let _ = tx.send(RunMsg::Line(line));
                }
            }
            Err(RecvTimeoutError::Timeout) if matches!(started.child.try_wait(), Ok(Some(_))) && last_words.are_over() => break,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        if cancel.load(Ordering::SeqCst) && !killed {
            killed = true;
            started.end();
        }
    }
    let exit = started.child.wait().ok().and_then(|status| status.code());
    if !killed {
        started.let_go();
    }
    let reported = command.report.iter().flat_map(|report| report.take(project, begun));
    for parsed in parser.finish(exit, &project.tests).into_iter().chain(reported) {
        let _ = tx.send(RunMsg::Result(parsed));
    }
    Ok((exit, no_pytest))
}

fn read_lines(source: impl std::io::Read, tx: &Sender<String>) {
    let reader = BufReader::new(source);
    for line in reader.split(b'\n') {
        let Ok(bytes) = line else {
            break;
        };
        let text = String::from_utf8_lossy(&bytes)
            .trim_end_matches('\r')
            .to_owned();
        if tx.send(text).is_err() {
            break;
        }
    }
}

#[cfg(test)]
mod evidence_tests {
    use super::*;

    /// The real `hidl` runs them, and the engine plays those that have a scene.
    #[test]
    fn the_tests_of_a_game_run_from_the_list() {
        crate::app::session_tests::built("horizon-player");
        let root = std::env::temp_dir().join(format!("hex-game-tests-{}", std::process::id()));
        for (file, text) in [
            ("project.hor", "project { name: \"Doors\", namespace: Doors, version: 1.0.0, entry_scene: \"scenes/Level.scene.hor\" }\n"),
            ("scenes/Level.scene.hor", "scene 2d\nentity Gate { Door door {} }\n"),
            ("scripts/Door.hor", "namespace Doors;\nbehaviour Door {\n    var is_open: bool = false;\n    on tick(dt) { this.is_open = true; }\n}\n"),
            ("scripts/Tests.hor", "namespace Doors;\ntest \"one and one\" { assert 1 + 1 == 2; }\n\n@scene(scenes.Level)\ntest \"the gate opens\" {\n    await 1s;\n    assert scene.Gate.door.is_open;\n}\n\n@scene(scenes.Level)\ntest \"the gate stays shut\" {\n    await 1s;\n    if scene.Gate.door.is_open { throw \"the gate is open\"; }\n}\n\ntest \"a sum stays small\" (a: int in 0 to 9000, b: int in 0 to 9000) { assert a + b < 9000; }\n"),
        ] {
            let path = root.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let mut tests = TestController::new();
        tests.set_roots(vec![root.clone()]);
        tests.discover();
        let until_done = |tests: &mut TestController| {
            let end = Instant::now() + Duration::from_secs(50);
            loop {
                tests.poll();
                if tests.is_discovered() && !tests.is_running() {
                    return tests.take_output().join("\n");
                }
                assert!(Instant::now() < end, "{}", tests.take_output().join("\n"));
                thread::sleep(Duration::from_millis(5));
            }
        };
        until_done(&mut tests);
        tests.run_all();
        let said = until_done(&mut tests);
        assert!(tests.take_notices().iter().any(|notice| notice.text == "Running tests..."), "the status line still says that they are looked for");
        let how = |tests: &TestController, name: &str| {
            let key = test_key(&tests.projects[0].id, &format!("scripts/Tests.hor::{name}"));
            tests.results.get(&key).map(|cases| cases[0].result.clone())
        };
        let outcome = |name: &str| how(&tests, name).map(|result| result.outcome);
        assert_eq!(outcome("one and one"), Some(TestOutcome::Passed), "{said}");
        assert_eq!(outcome("the gate opens"), Some(TestOutcome::Passed), "{said}");
        let small = how(&tests, "a sum stays small").expect("a result");
        assert!(small.outcome == TestOutcome::Failed && small.seed.is_some() && small.message.contains("given: "), "{small:?}");
        let shut = how(&tests, "the gate stays shut").expect("a result");
        assert_eq!((shut.outcome, shut.message.as_str()), (TestOutcome::Failed, "the gate is open"), "{said}");
        assert_eq!((shut.frames[0].file.as_deref(), shut.frames[0].line), (Some(root.join("scripts/Tests.hor").as_path()), 13));

        let project = tests.projects[0].id.clone();
        let names = Some(vec!["scripts/Tests.hor::the gate opens".to_owned()]);
        tests.run(RunRequest { project: project.clone(), names, what: "one".to_owned(), debug: false });
        let said = until_done(&mut tests);
        assert!(said.contains("ok scripts/Tests.hor the gate opens in ") && said.contains("1 passed, 0 failed, 0 skipped"), "{said}");
        let names = Some(vec!["scripts/Tests.hor::a sum stays small".to_owned()]);
        tests.run(RunRequest { project, names, what: "one".to_owned(), debug: false });
        until_done(&mut tests);
        let again = how(&tests, "a sum stays small").expect("a result");
        assert_eq!((again.seed, again.message), (small.seed, small.message), "it gets the same values again");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn failures_are_said_as_expected_and_got() {
        let both = "expected 120 \u{b7} got 118";
        assert_eq!(failure_summary("Expected: 120\nActual:   118"), both);
        assert_eq!(failure_summary("assert 118 == 120"), both);
        assert_eq!(failure_summary("expected 120, got 118"), both);
        assert_eq!(
            failure_summary("assertion failed\n  left: 1\n right: 2"),
            "left 1 \u{b7} right 2"
        );
        assert_eq!(failure_summary("returned false"), "returned false");
    }
}
