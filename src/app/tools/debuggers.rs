//! What F5 does before the program starts: it offers a debugger that is missing and builds what was changed.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError};

use horizon_tooling::RunInTerminal;

use crate::app::shell::{NoticeAction, NoticeSeverity};
use crate::bridge::{AppAction, BottomTab, DiagnosticItem};
use crate::search::normalize_path_key;
use crate::tools::debuggers::{download_for, fetch};
use crate::tools::launch::command_line;
use crate::tools::{HexTask, LaunchConfiguration, TaskGroup, TaskPlan, TaskTerminal};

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
    /// The last build is the one of now, or somebody wants it as it is.
    built: bool,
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

/// What the shell is told, with the variables in front.
fn terminal_command(run: &RunInTerminal, powershell: bool) -> String {
    let (program, arguments) = run.arguments.split_first().expect("the request has a program");
    let mut command = String::new();
    for (name, value) in &run.environment {
        let value = value.as_deref().unwrap_or_default();
        if powershell {
            command += &format!("$env:{name} = '{}'; ", value.replace('\'', "''"));
        } else {
            command += &format!("{name}='{}' ", value.replace('\'', r"'\''"));
        }
    }
    command + &command_line(program, true, arguments, powershell)
}

impl crate::app::HexApp {
    /// Whether F5 has to wait for a build, which it begins. It is called again when that is over.
    pub(super) fn debug_waits(&mut self, config: &LaunchConfiguration) -> bool {
        if std::mem::take(&mut self.tools_state.debuggers.built) {
            return false;
        }
        let powershell = self.terminal_tasks_use_powershell();
        let command = match self.tools.debug_build(config, powershell) {
            Ok(Some(command)) => command,
            Ok(None) => return false,
            Err(refusal) => {
                self.set_status(refusal.to_string(), true);
                return true;
            }
        };
        self.save_all_now();
        let name = format!("Build {}", config.name);
        let plan = self.debug_task(name.clone(), command, config.working_directory.clone(), BUILD_TAB);
        let started = if self.tools.runs_without_trust(config) {
            self.terminal_run_consented_plan(plan)
        } else {
            self.terminal_run_task_plan(plan)
        };
        if !started {
            return true;
        }
        self.set_status(format!("{name}: debugging starts when it is done."), false);
        true
    }

    fn debug_task(&self, name: String, command: String, folder: PathBuf, tab: &str) -> TaskPlan {
        let task = HexTask {
            name,
            command: command.clone(),
            folder: String::new(),
            group: TaskGroup::Custom("debug".to_owned()),
            is_default: false,
            depends_on: String::new(),
            terminal: TaskTerminal::default(),
            root: folder.clone(),
        };
        TaskPlan {
            root_task: task.clone(),
            chain: vec![task],
            tab_id: tab.to_owned(),
            working_folder: folder,
            command_line: command,
        }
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
        let powershell = self.terminal_tasks_use_powershell();
        let command = terminal_command(run, powershell);
        // The program of the last session may still say goodbye in it.
        let _ = self.terminal_with(|terminal| terminal.cancel_task(RUN_TAB));
        let plan = self.debug_task("Debug".to_owned(), command, folder, RUN_TAB);
        let started = self.terminal_run_consented_plan(plan);
        let outcome = if started { Ok(()) } else { Err("There is no terminal for the program.".to_owned()) };
        self.tools.debug.answer_terminal(request, outcome);
    }

    /// Goes on with F5 after a task that it waited for.
    pub(in crate::app) fn debug_task_finished(&mut self, tab: &str, code: i32) {
        match (tab, code) {
            (BUILD_TAB, 0) => {
                self.tools_state.debuggers.built = true;
                self.tools_start_debugging();
            }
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

    /// Offers the missing debugger `adapter`. `false` when Hex doesn't know where to get it.
    pub(super) fn debug_offer_debugger(&mut self, adapter: &str) -> bool {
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
            "debug.last_build" => {
                self.tools_state.debuggers.built = true;
                self.tools_start_debugging();
            }
            PLAY_ANYWAY | RUN_ANYWAY => {
                self.tools_state.debuggers.play_anyway = true;
                if cmd == PLAY_ANYWAY {
                    self.tools_start_debugging();
                } else {
                    self.tools_run_without_debugging();
                }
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
            let powershell = self.terminal_tasks_use_powershell();
            let command = command_line(&python, true, &args, powershell);
            let plan = self.debug_task("Install debugpy".to_owned(), command, folder, INSTALL_TAB);
            // Pressing the button was the consent: the command is Hex's own, not the workspace's.
            self.terminal_run_consented_plan(plan);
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
    use super::*;
    use crate::bridge::Severity;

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
    fn a_terminal_gets_the_variables_in_front_of_the_program() {
        let run = RunInTerminal {
            kind: "integrated".into(),
            title: None,
            working_directory: String::new(),
            arguments: vec!["C:\\a b\\run.exe".into(), "--connect=1".into()],
            environment: vec![("WHO".into(), Some("it's me".into()))],
            shell_interpreted: false,
        };
        let command = terminal_command(&run, true);
        assert!(command.starts_with("$env:WHO = 'it''s me'; & "), "{command}");
        assert!(terminal_command(&run, false).starts_with(r"WHO='it'\''s me' "));
    }
}
