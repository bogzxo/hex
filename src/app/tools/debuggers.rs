//! What F5 does before the program starts: it offers a debugger that is missing and builds what was changed.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError};

use horizon_tooling::RunInTerminal;

use crate::app::shell::{NoticeAction, NoticeSeverity};
use crate::app::terminal::ProgramRun;
use crate::bridge::{AppAction, BottomTab, DiagnosticItem};
use crate::search::normalize_path_key;
use crate::tools::debuggers::{download_for, fetch};
use crate::tools::LaunchConfiguration;
use crate::tools::launch::ProgramCall;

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

#[derive(Debug, Default)]
pub(in crate::app) struct DebuggersState {
    fetching: Option<Receiver<Result<PathBuf, String>>>,
    /// The Python that debugpy goes into.
    python: Option<String>,
    /// The configuration that is built at the moment, or was the last time.
    building: Option<String>,
    /// The one whose build is debugged as it is.
    built: Option<String>,
    /// Somebody was told of the errors and plays all the same.
    play_anyway: bool,
}

/// The errors in the scripts of the game in `root`. Scenes, prefabs and the like have a second dot in their names, and
/// a game starts with a mistake in one of them.
fn script_errors(problems: Vec<DiagnosticItem>, root: &Path) -> Vec<DiagnosticItem> {
    let root = normalize_path_key(root);
    let is_script = |path: &Path| {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        name.strip_suffix(".hor").is_some_and(|stem| !stem.contains('.'))
            && normalize_path_key(path).strip_prefix(&root).is_some_and(|rest| rest.starts_with(['/', '\\']))
    };
    problems.into_iter().filter(|problem| problem.is_error() && is_script(&problem.path)).collect()
}

impl crate::app::HexApp {
    /// Whether F5 has to wait for a build, which it begins. It goes on when that is over. `built` is what was built
    /// last, or what somebody wants to debug as it is.
    pub(super) fn debug_waits(&mut self, config: &LaunchConfiguration, built: Option<&str>) -> bool {
        if built == Some(config.id.as_str()) {
            return false;
        }
        let call = match self.tools.debug_build(config) {
            Ok(Some(call)) => call,
            Ok(None) => return false,
            Err(refusal) => {
                self.set_status(refusal.to_string(), true);
                return true;
            }
        };
        self.save_all_now();
        let name = format!("Build {}", config.name);
        let run = ProgramRun { call, environment: Vec::new() };
        let consented = self.tools.runs_without_trust(config);
        if self.terminal_run_program(name.clone(), run, config.working_directory.clone(), BUILD_TAB, consented) {
            self.tools_state.debuggers.building = Some(config.id.clone());
            self.set_status(format!("{name}: debugging starts when it is done."), false);
        }
        true
    }

    /// Debugs what was built, unless F5 would mean something else by now.
    fn debug_the_build(&mut self) {
        let Some(built) = self.tools_state.debuggers.building.take() else {
            return;
        };
        if self.debug_chosen().as_deref() != Some(built.as_str()) {
            let text = "The build is done. F5 would debug something else by now, so nothing was started.";
            self.shell_notify(NoticeSeverity::Info, text, Vec::new());
            return;
        }
        self.tools_state.debuggers.built = Some(built);
        self.tools_start_debugging();
    }

    /// The last build, which F5 doesn't have to do again. It counts for one start.
    pub(super) fn debug_take_built(&mut self) -> Option<String> {
        self.tools_state.debuggers.built.take()
    }

    /// A game whose scripts have errors ends before its first picture. This shows the first error instead of starting
    /// one, and offers to play all the same.
    pub(super) fn debug_errors_stop_the_game(&mut self, root: &Path, debugged: bool) -> bool {
        if std::mem::take(&mut self.tools_state.debuggers.play_anyway) {
            return false;
        }
        let errors = script_errors(self.tools.all_diagnostics(), root);
        let Some(first) = errors.first() else {
            return false;
        };
        let name = first.path.file_name().unwrap_or_default().to_string_lossy();
        let more = match errors.len() - 1 {
            0 => String::new(),
            1 => " There is one more error.".to_owned(),
            more => format!(" There are {more} more errors."),
        };
        let text = format!(
            "The game can't start because of an error in {name}, line {}: {}.{more}",
            first.line + 1,
            first.message.trim_end_matches('.')
        );
        let again = if debugged { PLAY_ANYWAY } else { RUN_ANYWAY };
        let actions = vec![
            NoticeAction::new("Show Problems", AppAction::RevealBottomTab(BottomTab::Problems)),
            NoticeAction::new("Play Anyway", AppAction::RunCommand(again.to_owned())),
        ];
        let (path, line, column) = (first.path.clone(), first.line, first.column);
        self.shell_notify(NoticeSeverity::Error, text, actions);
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
        let environment = run.environment.iter();
        let run = ProgramRun {
            call: ProgramCall { program: program.clone(), arguments: arguments.to_vec() },
            environment: environment.map(|(name, value)| (name.clone(), value.clone().unwrap_or_default())).collect(),
        };
        let started = self.terminal_run_program("Debug".to_owned(), run, folder, RUN_TAB, true);
        let outcome = if started { Ok(()) } else { Err("There is no terminal for the program.".to_owned()) };
        self.tools.debug.answer_terminal(request, outcome);
    }

    /// Goes on with F5 after a task that it waited for.
    pub(in crate::app) fn debug_task_finished(&mut self, tab: &str, code: i32) {
        match (tab, code) {
            (BUILD_TAB, 0) => self.debug_the_build(),
            (INSTALL_TAB, 0) => self.debug_installed(),
            // Stopped by hand: whoever did it knows.
            (BUILD_TAB | INSTALL_TAB, -1) => {}
            (BUILD_TAB, _) => self.shell_notify(
                NoticeSeverity::Error,
                "The build failed, so nothing was started.",
                vec![
                    NoticeAction::new("Show Problems", AppAction::RevealBottomTab(BottomTab::Problems)),
                    NoticeAction::new(
                        "Debug the Last Build",
                        AppAction::RunCommand("debug.last_build".to_owned()),
                    ),
                ],
            ),
            (INSTALL_TAB, _) => self.shell_notify(
                NoticeSeverity::Error,
                "The debugger could not be installed. The terminal says why.",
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
        let what = if adapter == "netcoredbg" { "C#" } else { "Rust, C and C++" };
        self.debug_offer(
            format!(
                "Hex has no debugger for {what} yet. It can get {} from GitHub ({}).",
                download.title, download.size
            ),
            download.title,
            adapter,
        );
        true
    }

    /// The same for a Python without debugpy.
    pub(super) fn debug_offer_debugpy(&mut self, python: String) {
        self.tools_state.debuggers.python = Some(python);
        self.debug_offer(
            "This Python has no debugger yet. Hex can install it with \"pip install debugpy\".".to_owned(),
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
            self.shell_notify(NoticeSeverity::Info, text, vec![install]);
            return;
        }
        self.set_status("Not started: the debugger is missing.", false);
        self.shell_notify(
            NoticeSeverity::Warning,
            text,
            vec![
                NoticeAction::new(
                    format!("Install {title} & Debug"),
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
            "debug.last_build" => self.debug_the_build(),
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
            let python = self.tools_state.debuggers.python.clone().unwrap_or_else(|| "python".to_owned());
            let folder = self.primary_root().unwrap_or_else(std::env::temp_dir);
            let args = ["-m", "pip", "install", "debugpy"].map(str::to_owned);
            let run = ProgramRun {
                call: ProgramCall { program: python, arguments: args.to_vec() },
                environment: Vec::new(),
            };
            // Pressing the button was the consent: the command is Hex's own, not the workspace's.
            self.terminal_run_program("Install debugpy".to_owned(), run, folder, INSTALL_TAB, true);
            return;
        }
        if self.tools_state.debuggers.fetching.is_some() {
            return;
        }
        let Some(download) = download_for(adapter) else {
            return;
        };
        self.set_status(format!("Downloading {} ({})...", download.title, download.size), false);
        let woken = self.tools.debug.waker();
        self.tools_state.debuggers.fetching = Some(fetch(download, move || {
            if let Some(woken) = woken {
                woken();
            }
        }));
    }

    /// With a breakpoint F5 goes on where it stopped to ask. Without one the program ran already.
    fn debug_installed(&mut self) {
        self.set_status("The debugger is installed. F5 uses it from now on.", false);
        if self.tools.debug.breakpoint_count() > 0 {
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
            Err(TryRecvError::Disconnected) => Err("the download ended".to_owned()),
        };
        self.tools_state.debuggers.fetching = None;
        match came {
            Ok(_) => {
                self.debug_installed();
            }
            Err(why) => {
                self.set_status("The debugger was not installed.", false);
                self.shell_notify(
                    NoticeSeverity::Error,
                    format!("The debugger could not be installed: {why}"),
                    Vec::new(),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use horizon_terminal::profiles::TerminalProfile;

    use super::*;
    use crate::HexApp;
    use crate::app::shortcut_tests::{app, with_a_file};
    use crate::app::typing_tests::Window;
    use crate::bridge::Severity;
    use crate::tools::{HexTask, TaskGroup, TaskPlan, TaskTerminal};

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
        assert!(app_.shell_said().contains("nothing was started"), "{}", app_.shell_said());
        assert_eq!(app_.debug_take_built(), None, "the next F5 builds the other one");

        // What was built counts for one start, also for one that is refused.
        app_.tools_state.debuggers.built = Some(first);
        app_.tools_start_debugging();
        assert_eq!(app_.debug_take_built(), None);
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
            std::fs::write(file, given.join("\n")).expect("what was given");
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
                environment: vec![(GIVEN.into(), Some(given.to_string_lossy().into_owned())), ("GONE".into(), None)],
                shell_interpreted: false,
            },
        );
        wait_for(&mut window, &given, &arguments.join("\n"));
        drop(window);
        let _ = std::fs::remove_dir_all(folder);
    }
}
