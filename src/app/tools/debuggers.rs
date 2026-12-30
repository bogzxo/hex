//! What F5 does before the program starts: it offers a debugger that is missing and builds what was changed.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use horizon_tooling::{LanguageServer, RunInTerminal};

use crate::app::convert_all::{CONVERT_ALL, CONVERT_ALL_SAYS, is_old_field};
use crate::app::shell::{NoticeAction, NoticeSeverity};
use crate::app::terminal::ProgramRun;
use crate::bridge::{AppAction, BottomTab, DiagnosticItem};
use crate::search::normalize_path_key;
use crate::tools::debuggers::{DebuggerDownload, download_for, fetch};
use crate::tools::{LaunchConfiguration, LaunchRefusal};
use crate::tools::catalog::ProjectKind;
use crate::tools::java::{self, Prepared, Wanted};
use crate::tools::launch::{ProgramCall, asks_where, said_where};
use crate::tools::programs;

/// Begins the commands that install a debugger, in front of the name of its adapter.
const INSTALL: &str = "debug.install_debugger.";
const PYTHON: &str = "debugpy";
const PLAY_ANYWAY: &str = "debug.play_anyway";
const RUN_ANYWAY: &str = "debug.run_anyway";
/// What the terminal calls the two tasks that F5 waits for.
const BUILD_TAB: &str = "debug\nbuild";
const INSTALL_TAB: &str = "debug\ninstall";
/// The one with the program that is debugged.
const RUN_TAB: &str = "debug\nrun";

/// What a Python said that was asked for debugpy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HasDebugpy {
    Yes,
    No,
    /// It is slow or stuck. The debugger gets to say so.
    NoAnswer,
}

/// F5 that waits for a Python.
#[derive(Debug)]
struct AskedPython {
    python: String,
    /// The configuration that is debugged then.
    config: String,
    answer: Receiver<HasDebugpy>,
}

/// F5 that waits for the place where a build has put its program.
#[derive(Debug)]
struct AskedWhere {
    config: LaunchConfiguration,
    /// What is said in front of the reason if nothing starts then.
    news: String,
    answer: Receiver<Result<PathBuf, String>>,
}

/// F5 that waits for the language server of Java, which builds the program. Letting go of it ends the questions.
#[derive(Debug)]
struct AskedJava {
    config: LaunchConfiguration,
    /// Those that were built before it.
    built: Vec<String>,
    answer: Receiver<Result<Prepared, String>>,
    stop: Arc<AtomicBool>,
}

impl Drop for AskedJava {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Asks Cargo or MSBuild, which takes up to some seconds.
fn where_it_is(config: &LaunchConfiguration, call: ProgramCall) -> Result<PathBuf, String> {
    const PATIENCE: Duration = Duration::from_secs(120);
    let mut command = horizon_tooling::process::hidden(&call.program);
    command.args(&call.arguments).current_dir(&config.working_directory);
    let line = call.plain_line(cfg!(windows));
    let said = programs::ask(command, PATIENCE).ok_or_else(|| format!("{line} gave no answer"))?;
    said_where(config, &said.out).ok_or_else(|| {
        let all = format!("{}\n{}", said.err, said.out);
        let why = all.lines().map(str::trim).find(|line| line.contains("error")).unwrap_or("no path in the output").to_owned();
        format!("{line}: {why}")
    })
}

/// Starts `python`, which takes a while the first time, so never on the window's thread.
fn has_debugpy(python: &str) -> HasDebugpy {
    const PATIENCE: Duration = Duration::from_secs(5);
    let mut command = horizon_tooling::process::hidden(python);
    command
        .args(["-c", "import importlib.util, sys; sys.exit(0 if importlib.util.find_spec('debugpy') else 3)"])
        .current_dir(std::env::temp_dir())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let Ok(mut child) = command.spawn() else {
        return HasDebugpy::No;
    };
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return HasDebugpy::Yes,
            Ok(Some(_)) => return HasDebugpy::No,
            Ok(None) if started.elapsed() < PATIENCE => std::thread::sleep(Duration::from_millis(5)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return HasDebugpy::NoAnswer;
            }
        }
    }
}

#[derive(Debug, Default)]
pub(in crate::app) struct DebuggersState {
    asked_python: Option<AskedPython>,
    asked_where: Option<AskedWhere>,
    asked_java: Option<AskedJava>,
    fetching: Option<Receiver<Result<PathBuf, String>>>,
    /// The Python that debugpy goes into.
    python: Option<String>,
    /// The configuration that is built at the moment, or was the last time.
    building: Option<String>,
    /// The one that a missing debugger was offered for, if it wants to be debugged with it at once.
    offered_for: Option<String>,
    /// The same for the debugger that is being installed.
    installs_for: Option<String>,
    /// Those whose builds are debugged as they are.
    built: Vec<String>,
    /// Those that were built before the one that is built now, for a start of several programs.
    built_before: Vec<String>,
    /// Somebody was told of the errors and plays all the same.
    play_anyway: bool,
}

/// The errors in the scripts of the game in `root`. Scenes, prefabs and the like have a second dot in their names, and
/// a game starts with a mistake in one of them.
fn script_errors(problems: Vec<DiagnosticItem>, root: &Path) -> Vec<DiagnosticItem> {
    let root = normalize_path_key(root);
    let is_inside = |path: &Path| normalize_path_key(path).strip_prefix(&root).is_some_and(|rest| rest.starts_with(['/', '\\']));
    // The player reads scenes itself and says what is wrong in them, but one with old fields can be converted before.
    let stops = |problem: &DiagnosticItem| problem.is_error() && (is_script(&problem.path) || is_old_field(problem));
    problems.into_iter().filter(|problem| stops(problem) && is_inside(&problem.path)).collect()
}

fn is_script(path: &Path) -> bool {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    name.strip_suffix(".hor").is_some_and(|stem| !stem.contains('.'))
}

fn offer_of(download: &DebuggerDownload) -> String {
    format!("The debugger for {} isn't installed. Hex can download {}.", download.what, download.says())
}

impl crate::app::HexApp {
    /// Whether F5 has to wait for a build, which it begins. It goes on when that is over. `built` is what was built
    /// last, or what somebody wants to debug as it is.
    pub(super) fn debug_waits(&mut self, config: &LaunchConfiguration, built: &[String]) -> bool {
        if built.contains(&config.id) {
            return false;
        }
        if config.kind == ProjectKind::Java {
            return self.debug_ask_java(config, built);
        }
        let call = match self.tools.debug_build(config) {
            Ok(Some(call)) => call,
            Ok(None) => return false,
            Err(refusal) => {
                self.set_status(refusal.to_string(), true);
                return true;
            }
        };
        self.tools_start_goes_on();
        self.save_all_now();
        let name = format!("Build {}", config.name);
        let run = ProgramRun { call, environment: Vec::new() };
        let consented = self.tools.runs_without_trust(config);
        // Debugging goes on after the build also if somebody had to say first that it may run.
        let (asked_for, before) = (config.clone(), built.to_vec());
        let again = move |app: &mut Self| {
            app.debug_waits(&asked_for, &before);
        };
        let folder = config.working_directory.clone();
        if self.from_the_beginning(again, |app| app.terminal_run_program(name.clone(), run, folder, BUILD_TAB, consented)) {
            self.tools_state.debuggers.building = Some(config.id.clone());
            self.tools_state.debuggers.built_before = built.to_vec();
            self.set_status(format!("Building {name}. Debugging starts after the build."), false);
        }
        true
    }

    /// Debugs what was built, unless something else runs or F5 would mean something else by now. `news` is said in front
    /// of the reason.
    fn debug_the_build(&mut self, news: &str) {
        let Some(built) = self.tools_state.debuggers.building.clone() else {
            return;
        };
        if !self.debug_may_go_on(&built, news) {
            return;
        }
        // The build that failed may have left the program of the one before, whose place is known.
        let is_last_one = news.is_empty();
        let config = self.debug_chosen_one().and_then(|config| config.parts().find(|part| part.id == built).cloned());
        let config = config.filter(|config| !(is_last_one && self.tools.knows_built(config)));
        if let Some((config, call)) = config.and_then(|config| Some((config.clone(), asks_where(&config)?))) {
            self.debug_ask_where(config, call, news);
            return;
        }
        self.debug_built(built);
    }

    fn debug_built(&mut self, built: String) {
        let state = &mut self.tools_state.debuggers;
        state.building = None;
        state.built = std::mem::take(&mut state.built_before);
        state.built.push(built);
        self.tools_start_debugging();
    }

    fn debug_ask_where(&mut self, config: LaunchConfiguration, call: ProgramCall, news: &str) {
        let (says, answer) = channel();
        let (asked, woken) = (config.clone(), self.tools.debug.waker());
        std::thread::spawn(move || {
            let _ = says.send(where_it_is(&asked, call));
            if let Some(woken) = woken {
                woken();
            }
        });
        self.tools_state.debuggers.asked_where = Some(AskedWhere { config, news: news.to_owned(), answer });
        self.set_status("Locating the build output...", false);
    }

    /// Lets the language server of Java build the program and say how it starts. The first time it reads the project before.
    fn debug_ask_java(&mut self, config: &LaunchConfiguration, built: &[String]) -> bool {
        let server = match self.debug_java_server(&config.working_directory) {
            Ok(server) => server,
            Err(refusal) => {
                self.tools_launch_refused(refusal, false);
                return true;
            }
        };
        self.tools_start_goes_on();
        self.save_all_now();
        let (says, answer) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let (is_stopped, woken) = (Arc::clone(&stop), self.tools.debug.waker());
        let wanted = Wanted::of(config, self.editor.active_path().map(Path::to_path_buf));
        self.set_status(if server.has_loaded() { format!("Building {}. Debugging starts after the build.", config.name) } else { format!("Loading {}. Debugging starts when the Java language server is ready.", config.name) }, false);
        std::thread::spawn(move || {
            let _ = says.send(java::prepare(&server, &wanted, &|| is_stopped.load(Ordering::Relaxed)));
            if let Some(woken) = woken {
                woken();
            }
        });
        self.tools_state.debuggers.asked_java = Some(AskedJava { config: config.clone(), built: built.to_vec(), answer, stop });
        true
    }

    /// The language server of Java for `folder` with its debugger, which may have come after the server was started.
    pub(in crate::app) fn debug_java_server(&mut self, folder: &Path) -> Result<Arc<LanguageServer>, LaunchRefusal> {
        if self.tools_java_misses_debugger() {
            self.tools_restart_servers_of(java::LANGUAGE);
        }
        self.tools.java_server(folder)
    }

    /// Whether a language server of Java runs without the debugger that is there by now.
    pub(super) fn tools_java_misses_debugger(&self) -> bool {
        self.tools.lsp.runs_without(java::LANGUAGE, java::has_debugger) && self.tools.resolve_adapter(java::DEBUGGER).is_ok()
    }

    /// Whether F5 waited for the language server of Java, which it doesn't any more.
    pub(super) fn debug_stop_waiting(&mut self) -> bool {
        self.tools_state.debuggers.asked_java.take().is_some()
    }

    /// Goes on with F5 when the program in Java is built.
    pub(super) fn debug_poll_java(&mut self) {
        let Some(asked) = &self.tools_state.debuggers.asked_java else { return };
        let said = match asked.answer.try_recv() {
            Ok(said) => said,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("The question was interrupted.".to_owned()),
        };
        let Some(asked) = self.tools_state.debuggers.asked_java.take() else { return };
        match said {
            Ok(prepared) => {
                self.tools.note_prepared(&asked.config, prepared);
                if self.debug_may_go_on(&asked.config.id, "Build finished") {
                    self.tools_state.debuggers.built_before.clone_from(&asked.built);
                    self.debug_built(asked.config.id.clone());
                }
            }
            Err(why) => {
                self.set_status("Debugging not started", false);
                let show = NoticeAction::new("Show Problems", AppAction::RevealBottomTab(BottomTab::Problems));
                self.tools_say_refused(NoticeSeverity::Error, format!("Can't debug {}. {why}", asked.config.name), vec![show]);
            }
        }
    }

    /// Goes on with F5 when it is known where the program is.
    pub(super) fn debug_poll_where(&mut self) {
        let Some(asked) = &self.tools_state.debuggers.asked_where else {
            return;
        };
        let said = match asked.answer.try_recv() {
            Ok(said) => said,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("the question was interrupted".to_owned()),
        };
        let Some(AskedWhere { config, news, .. }) = self.tools_state.debuggers.asked_where.take() else {
            return;
        };
        match said {
            Ok(place) => {
                self.tools.note_built(&config, place);
                if self.debug_may_go_on(&config.id, &news) {
                    self.debug_built(config.id);
                }
            }
            Err(why) => {
                self.set_status("Debugging not started", false);
                self.tools_say_refused(NoticeSeverity::Error, format!("Can't find the program of {}. {why}", config.name), Vec::new());
            }
        }
    }

    /// Whether F5 can go on with `asked`, which it had to wait for. Otherwise this says why nothing starts, with `news`
    /// in front.
    fn debug_may_go_on(&mut self, asked: &str, news: &str) -> bool {
        let why = if self.tools.debug.is_debugging() || self.engine_has_child() {
            "Build result ignored, another session is running"
        } else if !self.debug_chosen_one().is_some_and(|config| config.parts().any(|part| part.id == asked)) {
            "Build result ignored, the launch configuration has changed"
        } else {
            return true;
        };
        self.shell_notify(NoticeSeverity::Info, format!("{news} {why}").trim(), Vec::new());
        false
    }

    /// The last builds, which F5 doesn't have to do again. They count for one start.
    pub(super) fn debug_take_built(&mut self) -> Vec<String> {
        std::mem::take(&mut self.tools_state.debuggers.built)
    }

    /// A game whose scripts have errors ends before its first picture. This shows the first error instead of starting
    /// one, and offers to play all the same.
    pub(super) fn debug_errors_stop_the_game(&mut self, root: &Path, debugged: bool) -> bool {
        if std::mem::take(&mut self.tools_state.debuggers.play_anyway) {
            return false;
        }
        let errors = script_errors(self.tools.all_diagnostics(), root);
        let can_convert = errors.iter().any(is_old_field);
        let Some(first) = errors.first() else {
            return false;
        };
        let name = first.path.file_name().unwrap_or_default().to_string_lossy();
        let more = match errors.len() - 1 {
            0 => String::new(),
            1 => " 1 more error.".to_owned(),
            more => format!(" {more} more errors."),
        };
        let text = format!(
            "Can't start the game, {} in {name}, line {}: {}.{more}",
            if is_script(&first.path) { "script error" } else { "error" },
            first.line + 1,
            first.message.trim_end_matches('.')
        );
        let again = if debugged { PLAY_ANYWAY } else { RUN_ANYWAY };
        let mut actions = vec![
            NoticeAction::new("Show Problems", AppAction::RevealBottomTab(BottomTab::Problems)),
            NoticeAction::new("Play Anyway", AppAction::RunCommand(again.to_owned())),
        ];
        if can_convert {
            actions.insert(0, NoticeAction::new(CONVERT_ALL_SAYS, AppAction::RunCommand(CONVERT_ALL.to_owned())));
        }
        let (path, line, column) = (first.path.clone(), first.line, first.column);
        self.tools_say_refused(NoticeSeverity::Error, text, actions);
        self.queue.push(AppAction::OpenFileAt { path, line, column });
        true
    }

    /// Gives the debugged program a terminal, where it can also ask for something.
    pub(in crate::app) fn debug_open_terminal(&mut self, request: i64, run: &RunInTerminal) {
        let asked = Some(PathBuf::from(&run.working_directory)).filter(|folder| folder.is_dir());
        let folder = asked.or_else(|| self.tools.debug.launch_folder()).or_else(|| self.primary_root());
        let folder = folder.unwrap_or_else(std::env::temp_dir);
        // The program of the last session may still say goodbye in it.
        let _ = self.terminal_with(|terminal| terminal.cancel_task(RUN_TAB));
        let (program, arguments) = run.arguments.split_first().expect("the request has a program");
        let run = ProgramRun {
            call: ProgramCall { program: program.clone(), arguments: arguments.to_vec() },
            environment: run.environment.clone(),
        };
        let started = self.terminal_run_program("Debug".to_owned(), run, folder, RUN_TAB, true);
        let outcome = if started { Ok(()) } else { Err("No terminal available for the program".to_owned()) };
        self.tools.debug.answer_terminal(request, outcome);
    }

    /// Goes on with F5 after a task that it waited for.
    pub(in crate::app) fn debug_task_finished(&mut self, tab: &str, code: i32) {
        match (tab, code) {
            (BUILD_TAB, 0) => self.debug_the_build("Build finished"),
            (INSTALL_TAB, 0) => self.debug_installed(),
            // Stopped by hand: whoever did it knows.
            (BUILD_TAB | INSTALL_TAB, -1) => {}
            (BUILD_TAB, _) => self.tools_say_refused(
                NoticeSeverity::Error,
                "Build failed, debugging not started".to_owned(),
                vec![
                    NoticeAction::new("Show Problems", AppAction::RevealBottomTab(BottomTab::Problems)),
                    NoticeAction::new(
                        "Debug Last Build",
                        AppAction::RunCommand("debug.last_build".to_owned()),
                    ),
                ],
            ),
            (INSTALL_TAB, _) => self.shell_notify(
                NoticeSeverity::Error,
                "Can't install the debugger. See the terminal for details.",
                Vec::new(),
            ),
            _ => {}
        }
    }

    /// Offers the missing debugger `adapter`. `false` when Hex doesn't know where to get it, and when the settings name
    /// another one, which would still be missing afterwards.
    pub(super) fn debug_offer_debugger(&mut self, adapter: &str) -> bool {
        if self.tools.has_debug_adapter_path(adapter) {
            return false;
        }
        let Some(download) = download_for(adapter) else {
            return false;
        };
        self.debug_offer(offer_of(&download), download.title, adapter);
        true
    }

    /// Offers a missing debugger on a card that says `why` and starts nothing. `false` when there is none to offer.
    pub(in crate::app) fn debug_offers(&mut self, adapter: &str, why: &str) -> bool {
        if self.tools.has_debug_adapter_path(adapter) {
            return false;
        }
        let Some(download) = download_for(adapter) else { return false };
        let command = AppAction::RunCommand(format!("{INSTALL}{adapter}"));
        let install = NoticeAction::new(format!("Install {}", download.title), command);
        self.shell_notify(NoticeSeverity::Info, format!("{why} {}", offer_of(&download)), vec![install]);
        true
    }

    /// Whether F5 on a script waits until `python` has said whether it has debugpy. It is asked only then, and a yes is
    /// remembered.
    pub(super) fn debug_asks_python(&mut self, python: &str, config: &str) -> bool {
        if self.tools_state.python_with_debugpy.as_deref() == Some(python) {
            return false;
        }
        let (says, answer) = channel();
        let (program, woken) = (python.to_owned(), self.tools.debug.waker());
        std::thread::spawn(move || {
            let _ = says.send(has_debugpy(&program));
            if let Some(woken) = woken {
                woken();
            }
        });
        self.tools_state.debuggers.asked_python =
            Some(AskedPython { python: python.to_owned(), config: config.to_owned(), answer });
        self.set_status("Checking for debugpy...", false);
        true
    }

    /// Goes on with F5 when Python has answered.
    pub(super) fn debug_poll_python(&mut self) {
        let Some(asked) = &self.tools_state.debuggers.asked_python else {
            return;
        };
        let said = match asked.answer.try_recv() {
            Ok(said) => said,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => HasDebugpy::NoAnswer,
        };
        let Some(asked) = self.tools_state.debuggers.asked_python.take() else {
            return;
        };
        if !self.debug_may_go_on(&asked.config, "") {
            self.set_status("Canceled", false);
            return;
        }
        if said == HasDebugpy::No {
            self.debug_offer_debugpy(asked.python);
            return;
        }
        self.tools_state.python_with_debugpy = Some(asked.python);
        self.tools_start_debugging();
        if said == HasDebugpy::NoAnswer {
            self.tools_state.python_with_debugpy = None;
        }
    }

    /// The same for a Python without debugpy.
    pub(super) fn debug_offer_debugpy(&mut self, python: String) {
        self.tools_state.debuggers.python = Some(python);
        self.debug_offer(
            "debugpy isn't installed in this Python environment. Hex can install it with \"pip install debugpy\".".to_owned(),
            PYTHON,
            PYTHON,
        );
    }

    /// Without a breakpoint there is little to debug, so the program runs, and the offer stands beside it.
    fn debug_offer(&mut self, text: String, title: &str, adapter: &str) {
        if self.tools.debug.breakpoint_count() == 0 && self.tools_run_without_debugging() {
            let install = NoticeAction::new(
                format!("Install {title}"),
                AppAction::RunCommand(format!("{INSTALL}{adapter}")),
            );
            self.shell_notify(NoticeSeverity::Warning, text, vec![install]);
            self.tools_state.debuggers.offered_for = None;
            return;
        }
        self.tools_state.debuggers.offered_for = self.debug_chosen();
        self.set_status("Not started: debugger missing", false);
        self.tools_say_refused(
            NoticeSeverity::Warning,
            text,
            vec![
                NoticeAction::new(
                    format!("Install {title} and Debug"),
                    AppAction::RunCommand(format!("{INSTALL}{adapter}")),
                ),
                NoticeAction::new(
                    "Run Without Debugging",
                    AppAction::RunCommand("run.without_debugging".to_owned()),
                ),
            ],
        );
    }

    /// The commands behind the buttons above.
    pub(super) fn debug_run_command(&mut self, cmd: &str) -> bool {
        match cmd {
            "debug.last_build" => self.debug_the_build(""),
            PLAY_ANYWAY | RUN_ANYWAY => {
                self.tools_state.debuggers.play_anyway = true;
                if cmd == PLAY_ANYWAY {
                    self.tools_start_debugging();
                } else {
                    self.tools_run_without_debugging();
                }
                // It counts for this start only, also when there is no game any more.
                self.tools_state.debuggers.play_anyway = false;
            }
            _ => {
                let Some(adapter) = cmd.strip_prefix(INSTALL) else {
                    return false;
                };
                self.debug_install(adapter);
            }
        }
        true
    }

    fn debug_install(&mut self, adapter: &str) {
        if adapter == PYTHON {
            let folder = self.primary_root().unwrap_or_else(std::env::temp_dir);
            let python = self.tools_state.debuggers.python.clone().unwrap_or_else(|| self.tools.python_for(&folder).program);
            let args = ["-m", "pip", "install", "debugpy"].map(str::to_owned);
            let run = ProgramRun {
                call: ProgramCall { program: python, arguments: args.to_vec() },
                environment: Vec::new(),
            };
            // Pressing the button was the consent: the command is Hex's own, not the workspace's.
            if self.terminal_run_program("Install debugpy".to_owned(), run, folder, INSTALL_TAB, true) {
                self.tools_state.debuggers.installs_for = self.tools_state.debuggers.offered_for.take();
            }
            return;
        }
        if self.tools_state.debuggers.fetching.is_some() {
            self.set_status("Debugger download already in progress", false);
            return;
        }
        let Some(download) = download_for(adapter) else {
            return;
        };
        self.set_status(format!("Downloading {} ({})...", download.title, download.size), false);
        self.tools_state.debuggers.installs_for = self.tools_state.debuggers.offered_for.take();
        let woken = self.tools.debug.waker();
        self.tools_state.debuggers.fetching = Some(fetch(download, move || {
            if let Some(woken) = woken {
                woken();
            }
        }));
    }

    /// F5 goes on where it stopped to ask. What ran without the debugger isn't started again.
    fn debug_installed(&mut self) {
        self.set_status("Debugger installed. Press F5 to start debugging.", false);
        let asked = self.tools_state.debuggers.installs_for.take();
        if asked.is_some_and(|asked| self.debug_may_go_on(&asked, "Debugger installed")) {
            self.tools_start_debugging();
        }
    }

    /// Takes a debugger that was fetched and goes on with F5.
    pub(super) fn debug_poll_install(&mut self) {
        let Some(fetching) = &self.tools_state.debuggers.fetching else {
            return;
        };
        let came = match fetching.try_recv() {
            Ok(came) => came,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("download interrupted".to_owned()),
        };
        self.tools_state.debuggers.fetching = None;
        match came {
            Ok(_) => {
                // A server that runs already loads its debugger when it starts again, and one that came with it has files to serve.
                if self.tools_java_misses_debugger() {
                    self.tools_restart_servers_of(java::LANGUAGE);
                }
                self.tools_look_again();
                self.debug_installed();
            }
            Err(why) => {
                self.set_status("Debugger not installed", false);
                self.shell_notify(
                    NoticeSeverity::Error,
                    format!("Can't install the debugger: {why}"),
                    Vec::new(),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use horizon_terminal::profiles::TerminalProfile;

    use super::*;
    use crate::HexApp;
    use crate::app::shortcut_tests::{app, with_a_file};
    use crate::app::typing_tests::Window;
    use crate::bridge::Severity;
    use crate::tools::{HexTask, TaskGroup, TaskPlan, TaskTerminal};

    /// The debugger of a program that doesn't answer is waited for three seconds. The window doesn't stand still for it, and what
    /// is started meanwhile begins after it.
    #[test]
    fn the_window_goes_on_while_a_program_ends_and_the_next_start_waits_for_it() {
        let (mut window, folder) = with_a_file("leaving");
        let run = |window: &mut Window, command: &str| {
            app(window).dispatch(AppAction::RunCommand(command.to_owned()));
            window.frame();
        };
        app(&mut window).tools.trust_workspace(false);
        let _program = app(&mut window).tools.debug.attach_silent_program();
        run(&mut window, "debug.stop");
        let hex = app(&mut window);
        assert!(!hex.tools.debug.is_debugging() && hex.tools.debug.is_leaving(), "it ends beside the window");
        run(&mut window, "run.without_debugging");
        assert_eq!(app(&mut window).status.message, "The previous program is still exiting.");
        assert!(app(&mut window).tools_state.waits.is_some());
        run(&mut window, "debug.stop");
        assert!(app(&mut window).tools_state.waits.is_none(), "Shift+F5 takes the start back");

        // What waits begins once the program is gone. Here it is refused, since nothing may run in this folder.
        run(&mut window, "run.without_debugging");
        let end = std::time::Instant::now() + std::time::Duration::from_secs(50);
        while app(&mut window).tools_state.waits.is_some() {
            assert!(std::time::Instant::now() < end, "the start waits for ever");
            window.frame();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(!app(&mut window).tools.debug.is_leaving(), "it waited for the end");

        // There is nothing to start again, so the session goes on.
        let _another = app(&mut window).tools.debug.attach_silent_program();
        run(&mut window, "debug.restart");
        let hex = app(&mut window);
        assert!(hex.tools.debug.is_debugging() && hex.status.message_is_error, "{}", hex.status.message);
        drop(window);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn only_an_error_in_a_script_of_the_game_keeps_it_from_starting() {
        let root = Path::new("game");
        let problem = |path: &str, severity| DiagnosticItem {
            path: PathBuf::from(path),
            line: 0,
            column: 0,
            length: 0,
            message: path.to_owned(),
            severity,
            source: String::new(),
        };
        let problems = vec![
            problem("game/scripts/walk.hor", Severity::Warning),
            problem("game/scenes/first.scene.hor", Severity::Error),
            problem("games/scripts/walk.hor", Severity::Error),
            problem("game/notes.py", Severity::Error),
            problem("game/scripts/jump.hor", Severity::Error),
        ];
        let kept = script_errors(problems, root);
        assert_eq!(kept.iter().map(|one| one.message.as_str()).collect::<Vec<_>>(), ["game/scripts/jump.hor"]);
    }

    #[test]
    fn a_build_only_starts_what_was_built() {
        let (mut window, folder) = with_a_file("built");
        let other = folder.join("project/other.rs");
        std::fs::write(&other, "fn main() {}\n").expect("a file");
        let app_ = app(&mut window);
        // So that nothing is compiled or run here.
        app_.tools.trust_workspace(false);
        let first = app_.debug_chosen().expect("the file in front");
        app_.tools_state.debuggers.building = Some(first.clone());
        app_.open_file_at(other, None, None);
        window.frame();
        let app_ = app(&mut window);
        assert_ne!(app_.debug_chosen().as_ref(), Some(&first));
        app_.debug_task_finished(BUILD_TAB, 0);
        assert!(!app_.tools.debug.is_debugging());
        assert!(app_.shell_said().contains("Build result ignored"), "{}", app_.shell_said());
        assert!(app_.debug_take_built().is_empty(), "the next F5 builds the other one");

        // The button after a failed build says nothing of one that is done, and works when the file is back.
        app_.debug_run_command("debug.last_build");
        assert_eq!(app_.shell_said().matches("Build finished").count(), 1, "{}", app_.shell_said());
        assert_eq!(app_.tools_state.debuggers.building, Some(first.clone()));
        app_.open_file_at(folder.join("project/main.rs"), None, None);
        window.frame();
        let app_ = app(&mut window);
        app_.debug_run_command("debug.last_build");
        assert_eq!(app_.tools_state.debuggers.building, None, "it went on");

        // What was built counts for one start, also for one that is refused.
        app_.tools_state.debuggers.built = vec![first];
        app_.tools_start_debugging();
        assert!(app_.debug_take_built().is_empty());
        drop(window);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn an_installed_debugger_only_starts_what_it_was_offered_for() {
        let (mut window, folder) = with_a_file("installed");
        let (file, other) = (folder.join("project/main.rs"), folder.join("project/other.rs"));
        std::fs::write(&other, "fn main() {}\n").expect("a file");
        let app_ = app(&mut window);
        app_.tools.trust_workspace(false);
        app_.tools.debug.toggle_breakpoint(&file, 0);
        app_.debug_offer("Missing.".to_owned(), "it", "lldb-dap");
        let asked = app_.tools_state.debuggers.offered_for.clone();
        assert_eq!(asked, app_.debug_chosen());
        assert!(asked.is_some());

        app_.tools_state.debuggers.installs_for = asked;
        app_.open_file_at(other, None, None);
        window.frame();
        let app_ = app(&mut window);
        app_.debug_task_finished(INSTALL_TAB, 0);
        assert!(app_.shell_said().contains("the launch configuration has changed"), "{}", app_.shell_said());

        assert!(app_.tools_state.debuggers.installs_for.is_none());
        drop(window);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_build_that_is_done_leaves_a_running_session_alone() {
        let (mut window, folder) = with_a_file("session");
        let app_ = app(&mut window);
        app_.tools.trust_workspace(false);
        let (input, _adapter) = std::io::pipe().expect("a pipe");
        app_.tools.debug.attach_game(input, std::io::sink());
        assert!(app_.tools.debug.is_debugging());
        let built = app_.debug_chosen();
        assert!(built.is_some());
        app_.tools_state.debuggers.building = built.clone();
        app_.debug_task_finished(BUILD_TAB, 0);
        assert!(app_.tools.debug.is_debugging(), "the session goes on");
        assert!(app_.shell_said().contains("is running"), "{}", app_.shell_said());
        assert_eq!(app_.tools_state.debuggers.building, built, "it can still be started");
        drop(window);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn python_is_asked_for_its_debugger_beside_the_window() {
        let (mut window, folder) = with_a_file("asked-python");
        let (file, other) = (folder.join("project/main.rs"), folder.join("project/other.rs"));
        std::fs::write(&other, "fn main() {}\n").expect("a file");
        let app_ = app(&mut window);
        // So that nothing is compiled or run here.
        app_.tools.trust_workspace(false);
        app_.tools.debug.toggle_breakpoint(&file, 0);
        let chosen = app_.debug_chosen().expect("the file in front");
        let answered = |window: &mut Window| {
            let since = Instant::now();
            while app(window).tools_state.debuggers.asked_python.is_some() {
                assert!(since.elapsed() < Duration::from_secs(60), "no answer");
                window.frame();
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        assert!(app_.debug_asks_python("there-is-no-such-python", &chosen), "F5 waits");
        answered(&mut window);
        let app_ = app(&mut window);
        assert!(app_.shell_said().contains("debugpy isn't installed in this Python environment"), "{}", app_.shell_said());

        // Something else is in front when the answer comes.
        assert!(app_.debug_asks_python("there-is-no-such-python", &chosen));
        app_.open_file_at(other, None, None);
        answered(&mut window);
        let app_ = app(&mut window);
        assert!(app_.shell_said().contains("the launch configuration has changed"), "{}", app_.shell_said());
        assert_eq!(app_.shell_said().matches("debugpy isn't installed in this Python environment").count(), 1, "{}", app_.shell_said());

        app_.tools_state.python_with_debugpy = Some("python".to_owned());
        assert!(!app_.debug_asks_python("python", &chosen), "it has said so before");
        drop(window);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn of_several_programs_one_is_chosen_and_stays_chosen() {
        let (mut window, folder) = with_a_file("several-programs");
        let root = folder.join("project");
        std::fs::create_dir_all(root.join("src/bin")).expect("a folder");
        std::fs::write(root.join("src/bin/shop.rs"), "fn main() {}\n").expect("a file");
        std::fs::write(root.join("src/bin/till.rs"), "fn main() {}\n").expect("a file");
        let manifest = root.join("Cargo.toml");
        std::fs::write(&manifest, "[package]\nname = \"shop\"\n").expect("a file");
        // So that nothing is compiled or run here.
        app(&mut window).tools.trust_workspace(false);
        app(&mut window).open_file_at(manifest, None, None);
        window.frame();
        app(&mut window).tools_start_debugging();
        window.frame();
        assert_eq!(app(&mut window).dawn_picker_rows(), ["shop", "till"]);
        window.types("till");
        window.key(horizon_input::Key::Enter, None);
        window.frame();
        let chosen = app(&mut window).tools.selected_launch().map(str::to_owned).expect("it is chosen");
        assert!(chosen.ends_with("Cargo.toml#till"), "{chosen}");
        assert_eq!(app(&mut window).debug_chosen(), Some(chosen));
        drop(window);
        let _ = std::fs::remove_dir_all(folder);
    }

    /// A build that says where the program is goes on with F5, and one that doesn't says why.
    #[test]
    fn the_answer_about_a_built_program_is_waited_for_beside_the_window() {
        let (mut window, folder) = with_a_file("asked-where");
        let app_ = app(&mut window);
        app_.tools.trust_workspace(false);
        let config = app_.debug_chosen_one().expect("the file in front");
        let call = ProgramCall { program: "there-is-no-such-cargo".to_owned(), arguments: Vec::new() };
        app_.tools_state.debuggers.building = Some(config.id.clone());
        app_.debug_ask_where(config, call, "Build finished");
        let since = Instant::now();
        while app(&mut window).tools_state.debuggers.asked_where.is_some() {
            assert!(since.elapsed() < Duration::from_secs(60), "no answer");
            window.frame();
            std::thread::sleep(Duration::from_millis(5));
        }
        let said = app(&mut window).shell_said();
        assert!(said.contains("Can't find the program of main.rs. there-is-no-such-cargo gave no answer"), "{said}");
        drop(window);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_wrong_path_in_the_settings_offers_no_download() {
        let (mut window, folder) = with_a_file("wrong-path");
        let app_ = app(&mut window);
        app_.tools.set_debug_adapter_path("netcoredbg", "missing.exe");
        assert!(!app_.debug_offer_debugger("netcoredbg"));
        drop(window);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_file_runs_whatever_the_usual_shell_is() {
        let (mut window, folder) = with_a_file("own-shell");
        let app_ = app(&mut window);
        use_a_broken_shell(app_);
        let made = folder.join("it's made.txt");
        let source = if cfg!(windows) {
            format!("Set-Content -LiteralPath '{}' done", made.display().to_string().replace('\'', "''"))
        } else {
            format!("echo done > '{}'", made.display().to_string().replace('\'', r"'\''"))
        };
        let task = HexTask {
            name: "Run".into(),
            command: source.clone(),
            folder: String::new(),
            group: TaskGroup::Run,
            is_default: false,
            depends_on: String::new(),
            terminal: TaskTerminal::Panel,
            root: folder.clone(),
        };
        let plan = TaskPlan {
            root_task: task.clone(),
            chain: vec![task],
            tab_id: "own".into(),
            working_folder: folder.clone(),
            command_line: source,
        };
        assert!(app_.terminal_run_own_plan(plan, true));
        wait_for(&mut window, &made, "done");
        drop(window);
        let _ = std::fs::remove_dir_all(folder);
    }

    fn use_a_broken_shell(app: &mut HexApp) {
        app.terminal_with(|terminal| {
            terminal.profiles_mut().add(TerminalProfile::new("Broken", "there-is-no-such-shell"));
            terminal.profiles_mut().set_default(Some("Broken"));
        });
    }

    fn wait_for(window: &mut Window, file: &Path, text: &str) {
        let since = Instant::now();
        while !std::fs::read_to_string(file).is_ok_and(|said| said.trim_end() == text) {
            assert!(since.elapsed() < Duration::from_secs(60), "{:?}", std::fs::read_to_string(file));
            window.frame();
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Where the program of the test below writes what it was started with.
    const GIVEN: &str = "HEX_TEST_GIVEN";

    #[test]
    fn a_program_that_says_what_it_was_given() {
        if let Some(file) = std::env::var_os(GIVEN) {
            let given: Vec<String> = std::env::args().skip(1).collect();
            let path = if std::env::var_os("PATH").is_some() { "a path" } else { "no path" };
            std::fs::write(file, format!("{}\n{path}", given.join("\n"))).expect("what was given");
        }
    }

    #[test]
    fn a_debugged_program_starts_whatever_the_usual_shell_is() {
        let (mut window, folder) = with_a_file("terminal");
        let app_ = app(&mut window);
        use_a_broken_shell(app_);
        let place = folder.join("a b");
        std::fs::create_dir_all(&place).expect("a folder");
        let given = place.join("given.txt");
        let test = "app::tools::debuggers::tests::a_program_that_says_what_it_was_given";
        let arguments = [test, "--exact", "--skip", "it's \"a\" b & $c"].map(str::to_owned);
        let program = std::env::current_exe().expect("this program").to_string_lossy().into_owned();
        app_.debug_open_terminal(
            1,
            &RunInTerminal {
                kind: "integrated".into(),
                title: None,
                working_directory: place.to_string_lossy().into_owned(),
                arguments: std::iter::once(program).chain(arguments.clone()).collect(),
                environment: vec![(GIVEN.into(), Some(given.to_string_lossy().into_owned())), ("PATH".into(), None)],
                shell_interpreted: false,
            },
        );
        wait_for(&mut window, &given, &format!("{}\nno path", arguments.join("\n")));
        drop(window);
        let _ = std::fs::remove_dir_all(folder);
    }
}
