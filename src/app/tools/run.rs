//! Run, debug, trust and language-server controls of the Run menu and the palette.
//!
//! - F5 / `run.start` / `debug.continue`: goes on from where the session stopped, or starts the
//!   selected launch configuration under its debug adapter (`HexDebugging.DebugOrContinue`).
//! - Ctrl+F5 / `run.without_debugging`: hands the run to the terminal host as a task plan
//!   (`DawnScene.RunWithoutDebugging`).
//! - `debug.stop`, `debug.restart`.
//! - `run.select_target[:N|:id]`, `run.show_targets`: the launch configuration F5 acts on.
//! - `tools.trust_workspace`, `tools.untrust_workspace`: the explicit workspace trust action.
//! - `tools.start_language_server`, `tools.stop_language_server`: explicit control over the
//!   language server of the file on screen.
//! - `tools.show_status`: what is trusted, running, found and missing.
//!
//! Nothing here starts on its own: every entry point is a command the user picked or a key they
//! pressed. Debug adapters are started by [`crate::tools::Tools::start_debugging`] only after a
//! plan that passed the trust gate; a start is reported as a start, and "live" only when the
//! session says so.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::bridge::{AppAction, BottomTab, SidebarView};
use crate::tools::lifecycle::{DocumentLifecycleOutcome, ServerSelection};
use crate::tools::launch::RunSource;
use crate::tools::output::{OutputChannelId, OutputStream};
use crate::tools::{HidlSource, LaunchRefusal, ProjectKind};

use super::super::shell::{NoticeAction, NoticeSeverity};

/// A running game, as the debugger knows it.
#[derive(Debug, Clone, Copy)]
pub(in crate::app) struct DebuggedGame {
    /// Its process.
    id: u32,
    /// The reasons to stop there were when the debugger was last in it.
    stops: usize,
    /// It does nothing until the debugger has come.
    waits: bool,
}

impl super::super::HexApp {
    // -----------------------------------------------------------------------------------------
    // F5 and friends

    /// Returns the workspace root when `project.hor` declares a non-empty `entry_scene` (a 2D
    /// Engine game project that runs in `horizon-player.exe`, never standalone CLI `hidl dap`).
    fn game_2d_root(&self) -> Option<PathBuf> {
        let root = self.primary_root()?;
        crate::engine::publish::entry_scene(&root).map(|_| root)
    }

    /// F5: goes on from a stop, or starts debugging.
    pub(super) fn tools_debug_or_continue(&mut self) {
        if self.tools.debug.is_stopped() {
            self.tools.debug.continue_or_pause();
            self.tools_state.debug_panel_dirty = true;
            return;
        }
        // Who plays again has no use for the last words of the game before.
        if self.engine_is_ending() {
            self.tools_stop_debugging();
        }
        if self.engine_has_child() {
            self.set_status("The game is already running (Shift+F5 stops it).", false);
            return;
        }
        // The game before was stopped, and its debugger only hasn't heard of it yet.
        if self.tools.debug.is_game() {
            self.tools.debug.stop();
        }
        if self.tools.debug.is_running() {
            self.set_status(
                "A debug session is already running (Shift+F5 stops it).",
                false,
            );
            return;
        }
        if self.tools.debug.is_debugging() {
            self.set_status("The debug session is still starting.", false);
            return;
        }
        self.tools_start_debugging();
    }

    /// Ensures the bottom `Output` tab is visible without toggling it closed if already open.
    fn ensure_bottom_output(&mut self) {
        if !(self.bottom_visible && self.bottom_tab == BottomTab::Output) {
            self.queue
                .push(AppAction::RevealBottomTab(BottomTab::Output));
        }
    }

    /// Ensures the sidebar `Tools` view is visible without toggling it closed if already open.
    fn ensure_sidebar_tools(&mut self) {
        if !(self.sidebar_visible && self.sidebar_view == SidebarView::Tools) {
            self.queue
                .push(AppAction::RevealSidebarView(SidebarView::Tools));
        }
    }

    /// Returns the active document path, or materializes an unsaved/untitled `.hor` scratchpad
    /// buffer into a temporary `.hor` file so `F5` / `Ctrl+F5` run it immediately.
    fn active_or_scratch_hidl_path(&mut self) -> Option<PathBuf> {
        if let Some(path) = self.editor.active_path() {
            return Some(path.to_path_buf());
        }
        let text = self.with_editor(|ed| {
            let tab = ed.active_tab()?;
            let is_hidl = tab.language_id().eq_ignore_ascii_case("hidl")
                || tab.path().is_none()
                    && tab.document().lines().iter().take(8).any(|l| {
                        let t = l.trim_start();
                        t.starts_with("#define") || t.starts_with("let ") || t.starts_with("fn ")
                    });
            is_hidl.then(|| tab.document().text())
        })?;
        let scratch = std::env::temp_dir().join("hex_scratch_run.hor");
        std::fs::write(&scratch, text).ok()?;
        Some(scratch)
    }

    /// Plans and starts debugging of the selected configuration. Saves the code first, as the
    /// C# does, and routes 2D Engine game projects (`entry_scene` in `project.hor`) directly to
    /// `horizon-player.exe` instead of CLI `hidl dap`.
    pub(in crate::app) fn tools_start_debugging(&mut self) {
        // It counts for this start, whatever becomes of it.
        let built = self.debug_take_built();
        if let Some(root) = self.game_2d_root() {
            self.save_all_now();
            if self.debug_errors_stop_the_game(&root, true) {
                return;
            }
            self.engine_enter();
            self.engine_run();
            return;
        }
        self.tools_refresh_launch_summary();
        let active = self.active_or_scratch_hidl_path();
        let chosen = self
            .tools
            .chosen_launch(self.tools_state.project_summary.as_ref(), active.as_deref());
        let single_file = match &chosen {
            // No debugger for this one (a C file, a Rust file on its own): F5 still runs it.
            Ok(config) if config.adapter_id.is_none() => {
                self.tools_run_without_debugging();
                return;
            }
            Ok(config) => config.is_single_file(),
            Err(_) => false,
        };
        let planned = self
            .tools
            .plan_debug(self.tools_state.project_summary.as_ref(), active.as_deref());
        let plan = match planned {
            Ok(plan) => plan,
            // The run finds its own interpreter, or says what to install.
            Err(LaunchRefusal::AdapterMissing { id, .. })
                if single_file && crate::tools::debuggers::download_for(&id).is_none() =>
            {
                self.tools_run_without_debugging();
                return;
            }
            Err(refusal) => {
                let unbuilt = matches!(refusal, LaunchRefusal::NotBuilt { .. });
                if unbuilt && chosen.is_ok_and(|config| self.debug_waits(&config, built.as_deref())) {
                    return;
                }
                self.tools_launch_refused(refusal, false);
                return;
            }
        };
        if plan.configuration.kind == ProjectKind::Python
            && !self.tools_python_has_debugpy(&plan.launch.adapter.command)
        {
            self.debug_offer_debugpy(plan.launch.adapter.command);
            return;
        }
        if self.debug_waits(&plan.configuration, built.as_deref()) {
            return;
        }
        if self.editor.active_path().is_some() {
            self.save_all_now();
        }
        let name = plan.configuration.name.clone();
        let adapter = plan.launch.adapter.display_name.clone();
        match self.tools.start_debugging(plan) {
            Ok(()) => {
                self.set_status(
                    format!("Starting {adapter} for {name}; the session is live once it confirms."),
                    false,
                );
                self.ensure_bottom_output();
                self.ensure_sidebar_tools();
            }
            Err(error) => {
                self.set_status(error, true);
                self.ensure_bottom_output();
            }
        }
        self.tools_state.debug_panel_dirty = true;
        self.tools_state.output_panel_dirty = true;
    }

    /// The configuration F5 means now.
    pub(super) fn debug_chosen(&mut self) -> Option<String> {
        self.tools_refresh_launch_summary();
        let active = self.active_or_scratch_hidl_path();
        let chosen = self.tools.chosen_launch(self.tools_state.project_summary.as_ref(), active.as_deref());
        chosen.ok().map(|config| config.id)
    }

    /// Whether `python` can import debugpy. Asked only when the user pressed F5 on a script, and
    /// a yes is remembered. Python itself is slow or stuck: the adapter gets to say so.
    fn tools_python_has_debugpy(&mut self, python: &str) -> bool {
        const PATIENCE: std::time::Duration = std::time::Duration::from_secs(2);
        if self.tools_state.python_with_debugpy.as_deref() == Some(python) {
            return true;
        }
        let mut cmd = horizon_tooling::process::hidden(python);
        cmd.args([
            "-c",
            "import importlib.util, sys; sys.exit(0 if importlib.util.find_spec('debugpy') else 3)",
        ])
        .current_dir(std::env::temp_dir())
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
        let Ok(mut child) = cmd.spawn() else {
            return false;
        };
        let started = std::time::Instant::now();
        let found = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status.success(),
                Ok(None) if started.elapsed() < PATIENCE => {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return true;
                }
            }
        };
        if found {
            self.tools_state.python_with_debugpy = Some(python.to_owned());
        }
        found
    }

    /// Shift+F5: unconditionally stops any active/starting/errored DAP session or running game.
    /// A game whose scripts are debugged may reach a breakpoint in what it ends with first.
    pub(in crate::app) fn tools_stop_debugging(&mut self) {
        if self.engine_let_end() {
            return;
        }
        let mut stopped_any = false;
        if self.tools.debug.is_debugging() {
            self.tools.debug.stop();
            self.tools.output.append_line(
                OutputChannelId::Debug,
                "Debug session stopped.",
                OutputStream::System,
                false,
            );
            self.tools_state.debug_panel_dirty = true;
            self.tools_state.output_panel_dirty = true;
            stopped_any = true;
        }
        if self.engine_has_child() {
            self.engine_stop(true);
            stopped_any = true;
        }
        if stopped_any {
            self.set_status("Stopped.", false);
        } else {
            self.set_status("No active debug session or running game to stop.", false);
        }
    }

    /// Looks into the scripts of the running game as soon as they have a reason to stop, a breakpoint
    /// or that faults are one. That is from the start of the game, or from the moment another reason
    /// comes if it was started without the debugger. Asked every frame.
    pub(super) fn tools_follow_game(&mut self) {
        let Some(id) = self.engine_child_id() else {
            self.tools_state.debugged_game = None;
            return;
        };
        let stops = self.tools.debug.script_stops();
        let undebugged = self.engine_state.undebugged;
        let game = match &mut self.tools_state.debugged_game {
            Some(game) if game.id == id => game,
            other => other.insert(DebuggedGame {
                id,
                stops,
                // It was started to wait for the debugger, so one has to come, whatever happens to
                // the breakpoints until then.
                waits: stops > 0 && !undebugged,
            }),
        };
        if self.tools.debug.is_debugging() {
            game.stops = stops;
            if let Some(answered) = self.tools.debug.take_news_of_game() {
                self.tools_say_of_game(answered);
            }
            return;
        }
        // Whoever left the game to itself is asked for again with the next reason to stop.
        if !game.waits && stops <= game.stops {
            game.stops = stops;
            return;
        }
        let Some((input, output)) = self.engine_debugger() else {
            return;
        };
        self.tools.debug.attach_game(input, output);
        self.tools_state.debugged_game = Some(DebuggedGame {
            id,
            stops,
            waits: false,
        });
        self.tools_state.debug_panel_dirty = true;
    }

    /// The game stands still for the debugger only for so long by itself, so waiting for it holds
    /// nothing up.
    fn tools_say_of_game(&mut self, answered: bool) {
        let said = if answered {
            "The game answered. It stops from now on where it should."
        } else {
            "Still waiting for the game to answer the debugger. It stops nowhere until it does."
        };
        self.tools
            .output
            .append_line(OutputChannelId::Debug, said, OutputStream::System, true);
        self.set_status(said, false);
        self.tools_state.debug_panel_dirty = true;
        self.tools_state.output_panel_dirty = true;
    }

    /// The longest to wait for a word from a game whose scripts are looked into. Nothing it says
    /// wakes the window by itself.
    pub(in crate::app) fn tools_game_delay(&self) -> Duration {
        let debug = &self.tools.debug;
        if !debug.is_game() {
            Duration::MAX
        } else if debug.is_waiting() && !debug.game_is_late() {
            Duration::from_millis(8)
        } else if debug.is_stopped() {
            Duration::MAX
        } else {
            Duration::from_millis(33)
        }
    }

    /// `debug.detach`: the program goes on without the debugger.
    pub(super) fn tools_detach_debugger(&mut self) {
        if !self.tools.debug.is_debugging() {
            self.set_status("No debug session to leave.", false);
            return;
        }
        self.tools.debug.detach();
        self.tools_state.debug_panel_dirty = true;
        self.set_status("The program goes on without the debugger.", false);
    }

    /// Ctrl+Shift+F5: the last launch again, or a first start when nothing ran yet.
    pub(super) fn tools_restart_debugging(&mut self) {
        if self.tools.debug.is_game() || self.engine_has_child() {
            self.tools.debug.stop();
            self.engine_stop(false);
            self.save_all_now();
            self.engine_enter();
            self.engine_run_again();
            return;
        }
        if !self.tools.debug.is_debugging() {
            self.tools_start_debugging();
            return;
        }
        match self.tools.restart_debugging() {
            Ok(()) => self.set_status("Restarting the debug session.", false),
            Err(error) => self.set_status(error, true),
        }
        self.tools_state.debug_panel_dirty = true;
        self.tools_state.output_panel_dirty = true;
    }

    /// Ctrl+F5: the selected configuration run without the debugger, in the terminal (or
    /// `horizon-player.exe` for 2D Engine game projects). Returns whether it was handed over.
    pub(super) fn tools_run_without_debugging(&mut self) -> bool {
        if let Some(root) = self.game_2d_root() {
            self.save_all_now();
            if self.debug_errors_stop_the_game(&root, false) {
                return false;
            }
            self.engine_enter();
            self.engine_run_undebugged();
            return true;
        }
        self.tools_refresh_launch_summary();
        let active = self.active_or_scratch_hidl_path();
        let planned = self.tools.plan_run(
            self.tools_state.project_summary.as_ref(),
            active.as_deref(),
            cfg!(windows),
        );
        let plan = match planned {
            Ok(plan) => plan,
            Err(refusal) => {
                self.tools_launch_refused(refusal, true);
                return false;
            }
        };
        if self.editor.active_path().is_some() {
            self.save_all_now();
        }
        self.tools.note_run_plan(&plan);
        self.tools_state.output_panel_dirty = true;
        let name = plan.task.root_task.name.clone();
        // The terminal host starts the process and says why when it cannot.
        let started = if matches!(plan.source, RunSource::RunTask(_)) {
            self.terminal_run_task_plan(plan.task)
        } else {
            self.terminal_run_own_plan(plan.task, plan.consented)
        };
        if started {
            self.set_status(format!("{name}: running in the terminal."), false);
        }
        started
    }

    /// `debug.trust_workspace_and_run`: trusts the workspace and goes on with what was refused, the
    /// plain run or the debug session.
    pub(super) fn tools_trust_and_run(&mut self) {
        self.tools_trust_workspace();
        if std::mem::take(&mut self.tools_state.refused_plain_run) {
            self.tools_run_without_debugging();
        } else {
            self.tools_debug_or_continue();
        }
    }

    /// Says why nothing started, in the status line and in Output, and does the one helpful
    /// thing that follows from it. `plain_run` is Ctrl+F5, as opposed to F5.
    fn tools_launch_refused(&mut self, refusal: LaunchRefusal, plain_run: bool) {
        if matches!(&refusal, LaunchRefusal::NotTrusted) {
            self.tools_state.refused_plain_run = plain_run;
            self.tools_state.debug_trust_needed = true;
            self.tools_state.debug_panel_dirty = true;
            self.set_status("Not run: this workspace is not trusted yet.", false);
            // Said once, where the answer is one click away.
            self.shell_notify(
                NoticeSeverity::Warning,
                "This workspace is not trusted yet, so nothing was run. Trust it only if you trust \
                 the code in it.",
                vec![NoticeAction::new(
                    "Trust & Run",
                    AppAction::RunCommand("debug.trust_workspace_and_run".to_owned()),
                )],
            );
            return;
        }
        let unsaved = matches!(&refusal, LaunchRefusal::NoTarget)
            && self.editor.active_tab().is_some_and(|t| t.path().is_none());
        let text = if unsaved {
            "Save this file first (Ctrl+S): its extension says how to run it.".to_owned()
        } else {
            refusal.to_string()
        };
        self.tools.output.set_active_channel(OutputChannelId::Debug);
        self.tools.output.append_line(
            OutputChannelId::Debug,
            text.clone(),
            OutputStream::Stderr,
            true,
        );
        self.tools_state.output_panel_dirty = true;
        match refusal {
            LaunchRefusal::Ambiguous(_) => self.tools_list_launch_targets(),
            LaunchRefusal::AdapterMissing { id, .. } if !plain_run && self.debug_offer_debugger(&id) => {
                return;
            }
            LaunchRefusal::AdapterMissing { .. } if !plain_run => {
                self.ensure_bottom_output();
                self.set_status("Not started: the debug adapter is missing.", false);
                self.shell_notify(
                    NoticeSeverity::Error,
                    text,
                    vec![NoticeAction::new(
                        "Run Without Debugging",
                        AppAction::RunCommand("run.without_debugging".to_owned()),
                    )],
                );
                return;
            }
            _ => {}
        }
        self.set_status(text, true);
        self.ensure_bottom_output();
    }

    /// Reads what the open folder holds and which tools are installed, for a command that needs it.
    pub(super) fn tools_refresh_launch_summary(&mut self) {
        if let Some(root) = self.tools.workspace_root().map(Path::to_path_buf) {
            self.tools_state.project_summary = Some(self.tools.discover_project(&root));
        }
    }

    // -----------------------------------------------------------------------------------------
    // Launch configuration selection

    /// Lists what F5 can act on in the Debug output channel, the selected one marked.
    pub(super) fn tools_list_launch_targets(&mut self) {
        self.tools_refresh_launch_summary();
        let active = self.editor.active_path().map(Path::to_path_buf);
        let configs = self
            .tools
            .launch_configurations(self.tools_state.project_summary.as_ref(), active.as_deref());
        let root = self.tools.workspace_root().map(Path::to_path_buf);
        let chosen = self
            .tools
            .chosen_launch(self.tools_state.project_summary.as_ref(), active.as_deref())
            .ok()
            .map(|c| c.id);
        self.tools.output.set_active_channel(OutputChannelId::Debug);
        if configs.is_empty() {
            self.tools.output.append_line(
                OutputChannelId::Debug,
                LaunchRefusal::NoTarget.to_string(),
                OutputStream::System,
                false,
            );
        } else {
            self.tools.output.append_line(
                OutputChannelId::Debug,
                "Run targets (run.select_target:N picks one; plain run.select_target steps to the next):",
                OutputStream::System,
                false,
            );
            for (index, config) in configs.iter().enumerate() {
                let mark = if chosen.as_deref() == Some(config.id.as_str()) {
                    "*"
                } else {
                    " "
                };
                self.tools.output.append_line(
                    OutputChannelId::Debug,
                    format!("{mark} {}. {}", index + 1, config.label(root.as_deref())),
                    OutputStream::System,
                    false,
                );
            }
        }
        self.tools_state.output_panel_dirty = true;
        self.queue
            .push(AppAction::RevealBottomTab(BottomTab::Output));
    }

    /// `run.select_target`, `run.select_target:3`, `run.select_target:<id>`.
    pub(super) fn tools_select_launch(&mut self, argument: Option<&str>) {
        self.tools_refresh_launch_summary();
        let active = self.editor.active_path().map(Path::to_path_buf);
        let configs = self
            .tools
            .launch_configurations(self.tools_state.project_summary.as_ref(), active.as_deref());
        if configs.is_empty() {
            self.set_status(LaunchRefusal::NoTarget.to_string(), true);
            return;
        }
        let current = self.tools.selected_launch().map(str::to_owned);
        let index = match argument {
            Some(arg) => match arg.parse::<usize>() {
                Ok(n) if (1..=configs.len()).contains(&n) => Some(n - 1),
                Ok(_) => None,
                Err(_) => configs.iter().position(|c| c.id == arg),
            },
            None => Some(
                current
                    .and_then(|id| configs.iter().position(|c| c.id == id))
                    .map(|i| (i + 1) % configs.len())
                    .unwrap_or(0),
            ),
        };
        let Some(index) = index else {
            self.set_status("No such run target. Show Run Targets lists them.", true);
            return;
        };
        let config = configs[index].clone();
        self.tools.select_launch(Some(config.id.clone()));
        let root = self.tools.workspace_root().map(Path::to_path_buf);
        self.set_status(
            format!("Run target: {}", config.label(root.as_deref())),
            false,
        );
        self.tools_state.debug_panel_dirty = true;
    }

    // -----------------------------------------------------------------------------------------
    // Trust

    /// The explicit workspace trust action. Grants what `tools` gates on trust: starting language
    /// servers, debugging, running. The extensions host keeps its own switch in the Extensions
    /// manager and is not changed by granting. Persisting `tools.policy.workspace_trusted` is the
    /// settings owner's.
    pub(super) fn tools_trust_workspace(&mut self) {
        if self.tools.policy.workspace_trusted {
            self.set_status("This workspace is already trusted.", false);
            return;
        }
        self.tools.trust_workspace(true);
        self.tools_state.debug_trust_needed = false;
        self.tools_state.debug_panel_dirty = true;
        self.tools.output.append_line(
            OutputChannelId::LanguageServers,
            "Workspace trusted by explicit command: language servers may start, and F5 / Ctrl+F5 may run workspace code.",
            OutputStream::System,
            false,
        );
        let paths: Vec<PathBuf> = self.with_editor(|ed| {
            ed.tabs()
                .iter()
                .filter_map(|t| t.path().map(Path::to_path_buf))
                .collect()
        });
        for path in paths {
            self.tools_on_document_opened(&path);
        }
        self.tools_state.output_panel_dirty = true;
        self.set_status(
            "Workspace trusted: language servers, debugging and running are allowed. Revoke Workspace Trust undoes it.",
            false,
        );
    }

    /// Takes workspace trust back: stops the debug session and the servers that only trust let
    /// start. The extensions host trust is revoked with it.
    pub(super) fn tools_untrust_workspace(&mut self) {
        self.tools.trust_workspace(false);
        self.extensions.set_workspace_trusted(false);
        self.tools.debug.stop();
        let stopping: Vec<String> = self
            .tools
            .lsp
            .running_servers()
            .into_iter()
            .filter(|s| !self.tools.policy.can_start(&s.name))
            .map(|s| s.key)
            .collect();
        let count = stopping.len();
        for key in stopping {
            self.tools.lsp.stop_server(&key);
        }
        self.tools.output.append_line(
            OutputChannelId::LanguageServers,
            format!(
                "Workspace trust revoked; stopped the debug session and {count} language server(s)."
            ),
            OutputStream::System,
            false,
        );
        self.tools_state.debug_panel_dirty = true;
        self.tools_state.output_panel_dirty = true;
        self.set_status("Workspace trust revoked.", false);
    }

    // -----------------------------------------------------------------------------------------
    // Language server of the file on screen

    /// Starts the language server for the file on screen on request. In an untrusted workspace
    /// this is the user's explicit opt-in for that one server. A disabled server stays disabled.
    pub(super) fn tools_start_language_server(&mut self) {
        let Some(path) = self.editor.active_path().map(Path::to_path_buf) else {
            self.set_status("Open a file to start its language server.", false);
            return;
        };
        let info = self.with_editor(|ed| {
            let tab = ed
                .tabs()
                .iter()
                .find(|t| t.path() == Some(path.as_path()))?;
            Some((tab.document().lines().to_vec(), tab.language_id()))
        });
        let Some((lines, lang)) = info else {
            self.set_status("The file on screen is not open in the editor.", true);
            return;
        };
        if let Some(name) = self.tools.lsp.server_name_of_document(&path) {
            self.set_status(
                format!("Language server '{name}' is already running for this file."),
                false,
            );
            return;
        }
        match self
            .tools
            .select_server_for_document(&path, Some(lang.as_str()))
        {
            ServerSelection::NoServer => {
                self.tools_notify_no_server(&path, "starting a language server");
                return;
            }
            ServerSelection::Disabled { server_name } => {
                self.set_status(
                    format!("Language server '{server_name}' is turned off in settings."),
                    true,
                );
                return;
            }
            ServerSelection::Selected { spec, trusted, .. } => {
                if !trusted {
                    self.tools.opt_in_server(&spec.name);
                    self.tools.output.append_line(
                        OutputChannelId::LanguageServers,
                        format!("Opted in to '{}' by explicit command.", spec.name),
                        OutputStream::System,
                        false,
                    );
                }
            }
        }
        let outcome = self
            .tools
            .on_document_opened(&path, || lines, Some(lang.as_str()), true);
        self.tools_record_outcomes(vec![outcome.clone()]);
        match outcome {
            DocumentLifecycleOutcome::Started { server_name, .. } => {
                self.set_status(format!("Started language server '{server_name}'."), false);
            }
            DocumentLifecycleOutcome::Missing(_) | DocumentLifecycleOutcome::Failed { .. } => {}
            DocumentLifecycleOutcome::Asking { server_name } => {
                self.set_status(format!("Looking for language server '{server_name}'\u{2026}"), false);
            }
            DocumentLifecycleOutcome::MissingAlreadyNotified { server_name, .. } => {
                self.set_status(
                    format!("Language server '{server_name}' is not installed; see Output > Language Servers."),
                    true,
                );
            }
            _ => self.set_status(
                "No language server was started for this file; see Output > Language Servers.",
                true,
            ),
        }
        self.tools_state.output_panel_dirty = true;
    }

    /// Stops the language server serving the file on screen.
    pub(super) fn tools_stop_language_server(&mut self) {
        let Some(path) = self.editor.active_path().map(Path::to_path_buf) else {
            self.set_status("Open a file to stop its language server.", false);
            return;
        };
        match self.tools.lsp.server_key_of_document(&path) {
            Some(key) => {
                self.tools.lsp.stop_server(&key);
                self.tools.output.append_line(
                    OutputChannelId::LanguageServers,
                    format!("Stopped language server '{key}' by explicit command."),
                    OutputStream::System,
                    false,
                );
                self.tools_state.output_panel_dirty = true;
                self.set_status(format!("Stopped language server '{key}'."), false);
            }
            None => self.set_status("No language server is running for this file.", false),
        }
    }

    // -----------------------------------------------------------------------------------------
    // Status report

    /// Writes trust, running servers, HIDL, debug adapters and the selected run target to the
    /// Language Servers output channel. Reads files and PATH only; starts nothing.
    /// Builds a standalone executable from the active `.hor` file or `project.hor` via the
    /// embedded HIDL packager (`<hex-ide> hidl build <input> -o <stem>.exe`), requiring zero
    /// external `hidl.exe`, `cargo.exe`, or `rustc.exe`.
    pub(super) fn tools_hidl_build_exe(&mut self) {
        let Some(input) = self
            .editor
            .active_path()
            .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("hor")))
            .map(Path::to_path_buf)
            .or_else(|| {
                self.primary_root()
                    .map(|r| r.join("project.hor"))
                    .filter(|p| p.is_file())
            })
        else {
            // No `.hor` open yet: the Build Center has a Browse… to pick the target
            self.hidl_build_open();
            return;
        };
        let Some(hidl_bin) = crate::tools::hidl::resolve_hidl_binary(None) else {
            self.set_status(
                "Could not locate standalone hidl executable for HIDL build",
                true,
            );
            return;
        };
        let out_dir = input
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let stem = if input.file_name().is_some_and(|n| n == "project.hor") {
            out_dir
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("app")
        } else {
            input.file_stem().and_then(|s| s.to_str()).unwrap_or("app")
        };
        let ext = if cfg!(windows) { ".exe" } else { "" };
        let output = out_dir.join(format!("{stem}{ext}"));
        let started = std::time::Instant::now();
        let mut cmd = horizon_tooling::process::hidden(&hidl_bin);
        cmd.arg("build").arg(&input).arg("-o").arg(&output);
        cmd.env("HIDL_RUNNER_STUB", &hidl_bin);
        match cmd.output() {
            Ok(res) if res.status.success() => {
                let ms = started.elapsed().as_millis();
                self.set_status(
                    format!("Built standalone {} in {ms} ms", output.display()),
                    false,
                );
            }
            Ok(res) => {
                let err = String::from_utf8_lossy(&res.stderr).trim().to_owned();
                self.set_status(
                    format!(
                        "HIDL build failed: {}",
                        if err.is_empty() {
                            res.status.to_string()
                        } else {
                            err
                        }
                    ),
                    true,
                );
            }
            Err(err) => {
                self.set_status(format!("Failed to run embedded HIDL build: {err}"), true);
            }
        }
    }

    pub(super) fn tools_show_status(&mut self) {
        self.tools_refresh_launch_summary();
        let mut lines: Vec<String> = Vec::new();
        let policy = &self.tools.policy;
        lines.push(format!(
            "Workspace trust: {}",
            if policy.workspace_trusted {
                "trusted"
            } else {
                "NOT trusted (servers and F5 / Ctrl+F5 need Trust Workspace or a per-server opt-in)"
            }
        ));
        if !policy.trusted_servers.is_empty() {
            lines.push(format!(
                "Servers opted in: {}",
                policy
                    .trusted_servers
                    .iter()
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }

        let running = self.tools.lsp.running_servers();
        if running.is_empty() {
            lines.push("Language servers running: none".to_owned());
        }
        for server in running {
            let state = match &server.failure {
                Some(why) => format!("failed: {why}"),
                None if server.is_ready => "ready".to_owned(),
                None => format!("{:?}", server.state),
            };
            lines.push(format!(
                "Language server '{}' ({}): {state}, {} document(s), root {}",
                server.name,
                server.language_id,
                server.document_count,
                server.root.display()
            ));
        }

        let hidl = self.tools.hidl_status();
        lines.push(match (&hidl.binary, &hidl.source) {
            (Some(path), Some(source)) => format!(
                "HIDL: {} ({}). Language server `hidl lsp --stdio`, debug adapter `hidl debug`, and `hidl build` are built in.",
                path.display(),
                match source {
                    HidlSource::Configured => "set in settings",
                    HidlSource::Bundled => "built into Hex",
                    HidlSource::Path => "found on PATH",
                }
            ),
            _ => match &hidl.configured {
                Some(set) => format!("HIDL: the configured path '{set}' does not exist; neither .hor language support nor HIDL debugging can start."),
                None => "HIDL: unavailable (could not locate running Hex executable).".to_owned(),
            },
        });

        for (name, located, hint) in self.tools.adapter_report() {
            lines.push(match located {
                Some(path) => format!("Debug adapter {name}: {}", path.display()),
                None => format!("Debug adapter {name}: not found. {hint}"),
            });
        }

        self.tools_refresh_launch_summary();
        let active = self.editor.active_path().map(Path::to_path_buf);
        let root = self.tools.workspace_root().map(Path::to_path_buf);
        match self
            .tools
            .chosen_launch(self.tools_state.project_summary.as_ref(), active.as_deref())
        {
            Ok(config) => lines.push(format!("Run target: {}", config.label(root.as_deref()))),
            Err(refusal) => lines.push(format!("Run target: {refusal}")),
        }
        lines.push(match self.tools.debug.state() {
            Some(state) => format!("Debug session: {state:?}"),
            None => "Debug session: none".to_owned(),
        });

        self.tools
            .output
            .set_active_channel(OutputChannelId::LanguageServers);
        for line in lines {
            self.tools.output.append_line(
                OutputChannelId::LanguageServers,
                line,
                OutputStream::System,
                false,
            );
        }
        self.tools_state.output_panel_dirty = true;
        self.queue
            .push(AppAction::RevealBottomTab(BottomTab::Output));
    }
}
