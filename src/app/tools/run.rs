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

use horizon_ui::commands::Choice;

use crate::app::dawn_extras::DawnPick;
use crate::bridge::{AppAction, BottomTab, SidebarView};
use crate::app::session::rust_hex_data_dir;
use crate::tools::arguments;
use crate::tools::debug::DebugLaunchConfig;
use crate::tools::lifecycle::{DocumentLifecycleOutcome, ServerSelection};
use crate::tools::launch::RunSource;
use crate::tools::output::{OutputChannelId, OutputStream};
use crate::tools::catalog::Does;
use crate::tools::{HidlSource, LaunchConfiguration, LaunchRefusal, ProjectKind};
use crate::words::counted;

use super::super::HexApp;
use super::super::shell::{NoticeAction, NoticeSeverity, Words};

/// Begin the commands that choose what F5 and Ctrl+F5 start and start it at once, in front of its id.
pub(super) const DEBUG_THIS: &str = "run.debug_target:";
pub(super) const RUN_THIS: &str = "run.run_target:";

/// What a question about a language server has in it.
const SERVER: &str = "language server";

/// What begins once the program that was debugged before is gone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::app) enum Waits {
    Debug,
    Run,
    /// The last launch once more.
    Again,
}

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

/// What the user was asked to trust, and what goes on after a yes.
pub(in crate::app) struct AfterTrust {
    /// The words of the card.
    pub(in crate::app) said: String,
    folders: Vec<PathBuf>,
    then: Box<dyn FnOnce(&mut HexApp)>,
}

impl std::fmt::Debug for AfterTrust {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("AfterTrust").field("folders", &self.folders).finish_non_exhaustive()
    }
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
    pub(in crate::app) fn tools_debug_or_continue(&mut self) {
        if self.tools.debug.is_stopped() || self.tools.debug.is_held_game() {
            self.tools.debug.continue_or_pause();
            self.tools_state.debug_panel_dirty = true;
            return;
        }
        // Who plays again has no use for the last words of the game before.
        if self.engine_is_ending() {
            self.tools_stop_debugging();
        }
        if self.engine_has_child() {
            self.set_status(self.with_keys("The game is already running. {keys} stops it.", "debug.stop"), false);
            return;
        }
        // The game before was stopped, and its debugger only hasn't heard of it yet.
        if self.tools.debug.is_game() {
            self.tools.debug.stop();
        }
        if self.tools.debug.is_running() {
            self.set_status(self.with_keys("A debug session is already running. {keys} stops it.", "debug.stop"), false);
            return;
        }
        if self.tools.debug.is_debugging() {
            self.set_status("The debug session is still starting", false);
            return;
        }
        if !self.tools_waits_for_the_last(Waits::Debug) {
            self.tools_start_debugging();
        }
    }

    /// Whether the program that was debugged before is still ending, so that `what` begins once it is gone. Until then its file can't
    /// be written by a compiler and its port is taken.
    pub(super) fn tools_waits_for_the_last(&mut self, what: Waits) -> bool {
        if !self.tools.debug.is_leaving() {
            return false;
        }
        self.tools_state.waits = Some(what);
        self.set_status("The previous program is still exiting.", false);
        true
    }

    /// Every frame. The end of a session wakes the window.
    pub(super) fn tools_start_what_waits(&mut self) {
        if self.tools_state.waits.is_none() || self.tools.debug.is_leaving() {
            return;
        }
        match self.tools_state.waits.take() {
            Some(Waits::Debug) => self.tools_start_debugging(),
            Some(Waits::Run) => drop(self.tools_run_without_debugging()),
            Some(Waits::Again) => self.tools_launch_again(),
            None => {}
        }
    }

    /// Ensures the bottom `Output` tab is visible without toggling it closed if already open.
    pub(in crate::app) fn ensure_bottom_output(&mut self) {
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

    /// The call stack and the variables come up at the first stop of a run. Whoever goes to another view after that
    /// isn't taken back at every step, and a mode that hid the panels stays as it is.
    pub(super) fn tools_show_debug_panel(&mut self) {
        let wanted = self.settings.borrow().debug_open_panel;
        if wanted && !self.engine_active() && !self.dawn_chrome_hidden() && !self.sidebar_shows(SidebarView::Tools) {
            self.reveal_sidebar_view(SidebarView::Tools);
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
        if self.extensions_start_open_one() {
            return;
        }
        if let Some(root) = self.game_2d_root() {
            self.save_all_now();
            if self.debug_errors_stop_the_game(&root, true) {
                return;
            }
            self.tools_start_goes_on();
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
        if chosen.as_ref().is_ok_and(|config| self.tools_asks_arguments(config, Waits::Debug)) {
            return;
        }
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
                if unbuilt && chosen.is_ok_and(|config| config.parts().any(|part| self.debug_waits(part, &built))) {
                    return;
                }
                self.tools_launch_refused(refusal, false);
                return;
            }
        };
        let adapters = plan.launch.beside.iter().map(|(_, launch)| launch).chain([&plan.launch]);
        for (part, launch) in plan.configuration.parts().zip(adapters) {
            if part.kind == ProjectKind::Python && self.debug_asks_python(&launch.adapter.command, &part.id) {
                return;
            }
        }
        if plan.configuration.parts().any(|part| self.debug_waits(part, &built)) {
            return;
        }
        self.tools_start_goes_on();
        if self.editor.active_path().is_some() {
            self.save_all_now();
        }
        let mut plan = plan;
        if let Err(why) = plan.launch.keep_page(rust_hex_data_dir(), "page") {
            self.set_status(why, true);
            return;
        }
        let name = plan.configuration.name.clone();
        let adapter = plan.launch.adapter.display_name.clone();
        let begun = self.tools.start_debugging(plan);
        self.tools_debugging_began(&name, &adapter, begun);
    }

    /// Debugs a test that is built already.
    pub(in crate::app) fn tools_debug_test(&mut self, name: &str, launch: DebugLaunchConfig) {
        let adapter = launch.adapter.display_name.clone();
        let begun = self.tools.debug_test(name, launch);
        self.tools_debugging_began(name, &adapter, begun);
    }

    /// Says what became of the start of a session, and shows where it goes on.
    pub(in crate::app) fn tools_debugging_began(&mut self, name: &str, adapter: &str, begun: Result<(), String>) {
        match begun {
            Ok(()) => {
                self.set_status(
                    format!("Starting {adapter} for {name}..."),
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
    }

    /// The configuration F5 means now.
    pub(super) fn debug_chosen(&mut self) -> Option<String> {
        self.debug_chosen_one().map(|config| config.id)
    }

    pub(super) fn debug_chosen_one(&mut self) -> Option<LaunchConfiguration> {
        self.tools_refresh_launch_summary();
        let active = self.active_or_scratch_hidl_path();
        self.tools.chosen_launch(self.tools_state.project_summary.as_ref(), active.as_deref()).ok()
    }

    /// Shift+F5: unconditionally stops any active/starting/errored DAP session or running game.
    /// A game whose scripts are debugged may reach a breakpoint in what it ends with first.
    pub(in crate::app) fn tools_stop_debugging(&mut self) {
        if self.engine_let_end() {
            return;
        }
        let mut stopped_any = self.tools_state.waits.take().is_some();
        stopped_any |= self.debug_stop_waiting();
        stopped_any |= self.tools.stop_pages();
        if self.tools.debug.is_debugging() {
            self.tools.debug.stop();
            self.tools.output.append_line(
                OutputChannelId::Debug,
                "Debug session stopped",
                OutputStream::System,
                false,
            );
            self.tools_state.debug_panel_dirty = true;
            stopped_any = true;
        }
        if self.engine_has_child() {
            self.engine_stop(true);
            stopped_any = true;
        }
        if stopped_any {
            self.set_status("Stopped", false);
        } else {
            self.set_status("No debug session or game to stop", false);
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
            "The game is connected to the debugger. Breakpoints are active."
        } else {
            "Waiting for the game to connect to the debugger. Breakpoints are inactive until then."
        };
        self.tools
            .output
            .append_line(OutputChannelId::Debug, said, OutputStream::System, true);
        self.set_status(said, false);
        self.tools_state.debug_panel_dirty = true;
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
            self.set_status("No debug session to detach from", false);
            return;
        }
        self.tools.debug.detach();
        self.tools_state.debug_panel_dirty = true;
        self.set_status("Debugger detached, the program continues to run", false);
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
            if !self.tools_waits_for_the_last(Waits::Debug) {
                self.tools_start_debugging();
            }
            return;
        }
        // What can't be started again goes on, and is told why. A test that is watched knows by itself how it begins again, and has
        // neither a port nor a program that is built.
        if self.tools.can_launch_again() {
            self.tools.debug.stop();
            self.tools_state.debug_panel_dirty = true;
            if self.tools_waits_for_the_last(Waits::Again) {
                return;
            }
        }
        self.tools_launch_again();
    }

    fn tools_launch_again(&mut self) {
        match self.tools.restart_debugging() {
            Ok(()) => self.set_status("Restarting the debug session", false),
            Err(error) => self.set_status(error, true),
        }
        self.tools_state.debug_panel_dirty = true;
    }

    /// Ctrl+F5: the selected configuration run without the debugger, in the terminal (or
    /// `horizon-player.exe` for 2D Engine game projects). Returns whether it was handed over.
    pub(super) fn tools_run_without_debugging(&mut self) -> bool {
        if self.extensions_start_open_one() {
            return true;
        }
        if let Some(root) = self.game_2d_root() {
            self.save_all_now();
            if self.debug_errors_stop_the_game(&root, false) {
                return false;
            }
            self.tools_start_goes_on();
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
            Err(LaunchRefusal::Unsupported(why)) => {
                let page = self.debug_chosen_one().filter(LaunchConfiguration::is_served);
                let Some(page) = page else {
                    self.tools_launch_refused(LaunchRefusal::Unsupported(why), true);
                    return false;
                };
                return self.tools_show_page(&page);
            }
            Err(refusal) => {
                self.tools_launch_refused(refusal, true);
                return false;
            }
        };
        let asked = plan.configuration.as_ref().filter(|_| !matches!(plan.source, RunSource::RunTask(_)));
        if asked.is_some_and(|config| self.tools_asks_arguments(config, Waits::Run)) {
            return false;
        }
        self.tools_start_goes_on();
        if self.editor.active_path().is_some() {
            self.save_all_now();
        }
        let own = plan.configuration.as_ref().filter(|config| matches!(plan.source, RunSource::ProjectCommand) && !config.beside.is_empty());
        match own.map_or(Ok(Vec::new()), |config| self.tools.plans_beside(config, cfg!(windows))) {
            Ok(others) => {
                for other in others {
                    self.tools.note_run_plan(&other);
                    self.terminal_run_own_plan(other.task, false);
                }
            }
            Err(refusal) => {
                self.tools_launch_refused(refusal, true);
                return false;
            }
        }
        self.tools.note_run_plan(&plan);
        let name = plan.task.root_task.name.clone();
        // The terminal host starts the process and says why when it cannot.
        let started = if matches!(plan.source, RunSource::RunTask(_)) {
            self.terminal_run_task_plan(plan.task)
        } else {
            self.terminal_run_own_plan(plan.task, plan.consented)
        };
        if started {
            self.set_status(format!("Running {name} in the terminal"), false);
        }
        started
    }

    /// Shows a page that Hex serves in the browser of the person.
    fn tools_show_page(&mut self, page: &LaunchConfiguration) -> bool {
        self.save_all_now();
        match self.tools.serve_page(page) {
            Ok(url) => {
                self.address_open(&url);
                true
            }
            Err(why) => {
                self.set_status(why, true);
                false
            }
        }
    }

    /// `debug.trust_workspace_and_run`: trusts the folders that were asked about, and goes on with what waited for it.
    pub(super) fn tools_trust_and_run(&mut self) {
        let Some(waits) = self.tools_state.after_trust.take() else {
            self.tools_trust_workspace();
            return self.tools_debug_or_continue();
        };
        self.shell_take_back(&[waits.said]);
        self.tools_trust(&waits.folders);
        (waits.then)(self);
    }

    /// Whether `doing` may start now, as it can run code that lies in `place`. If not, a card says so, and its button
    /// gives the trust and goes on with `then`. What lies outside of the open folders is one file that the user opened
    /// and said to run, so nobody asks again.
    pub(in crate::app) fn tools_may_run(
        &mut self,
        doing: &str,
        place: &Path,
        then: impl FnOnce(&mut Self) + 'static,
    ) -> bool {
        let Some(folder) = self.tools.untrusted_folder_of(place) else { return true };
        self.tools_ask_for_trust(doing, vec![folder], then);
        false
    }

    /// Asks once whether the code in `folders` may run. A new question takes the place of the one before.
    pub(in crate::app) fn tools_ask_for_trust(
        &mut self,
        doing: &str,
        folders: Vec<PathBuf>,
        then: impl FnOnce(&mut Self) + 'static,
    ) {
        let named: Vec<String> = folders.iter().map(|folder| folder.display().to_string()).collect();
        let words = Words {
            title: format!("{doing} executes code from {}", if named.len() == 1 { "this folder" } else { "these folders" }),
            place: named.join("\n"),
            reason: "Only trust code from a source you know. Nothing has been started yet.".to_owned(),
        };
        let said = words.text();
        let asked = self.tools_state.after_trust.as_ref().is_some_and(|before| before.said == said);
        if !asked {
            self.tools_forget_trust_question();
        }
        self.tools_state.after_trust = Some(AfterTrust { said: said.clone(), folders, then: Box::new(then) });
        self.tools_state.debug_panel_dirty = true;
        self.set_status(format!("{doing} is blocked until you trust this folder"), false);
        let label = if doing.contains(SERVER) { "Trust and Start" } else { "Trust and Run" };
        let yes = NoticeAction::new(label, AppAction::RunCommand("debug.trust_workspace_and_run".to_owned()));
        if !asked {
            let not_now = AppAction::RunCommand("debug.trust_not_now".to_owned());
            self.shell_ask_for_trust(words, yes, not_now);
        }
    }

    /// Nobody has to answer any more whether a folder is trusted.
    pub(super) fn tools_forget_trust_question(&mut self) {
        if let Some(waits) = self.tools_state.after_trust.take() {
            self.shell_take_back(&[waits.said]);
        }
    }

    /// Says why nothing was started, on a card whose buttons lead on. It stays until one is pressed or a start works.
    pub(in crate::app) fn tools_say_refused(&mut self, severity: NoticeSeverity, text: String, actions: Vec<NoticeAction>) {
        if self.tools_state.refused.as_ref() != Some(&text) {
            self.tools_start_goes_on();
        }
        self.tools_state.refused = Some(text.clone());
        self.shell_ask(severity, text, actions, None);
    }

    /// Nothing stands in the way of a start any more, so the card about the one before goes.
    pub(in crate::app) fn tools_start_goes_on(&mut self) {
        if let Some(said) = self.tools_state.refused.take() {
            self.shell_take_back(&[said]);
        }
    }

    /// Says why nothing started, in the status line and in Output, and does the one helpful
    /// thing that follows from it. `plain_run` is Ctrl+F5, as opposed to F5.
    pub(super) fn tools_launch_refused(&mut self, refusal: LaunchRefusal, plain_run: bool) {
        if matches!(&refusal, LaunchRefusal::NotTrusted) {
            let folders = self.tools.workspace_roots().to_vec();
            self.tools_ask_for_trust("The program", folders, move |app| {
                if plain_run {
                    app.tools_run_without_debugging();
                } else {
                    app.tools_debug_or_continue();
                }
            });
            return;
        }
        let unsaved = matches!(&refusal, LaunchRefusal::NoTarget)
            && self.editor.active_tab().is_some_and(|t| t.path().is_none());
        let text = if unsaved {
            self.with_keys("Save this file first ({keys}). The file extension determines how to run it.", "file.save")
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
        match refusal {
            LaunchRefusal::Ambiguous(_) => {
                self.tools_pick_launch(plain_run);
                return;
            }
            LaunchRefusal::AdapterMissing { id, .. } if !plain_run && self.debug_offer_debugger(&id) => {
                return;
            }
            LaunchRefusal::AdapterMissing { .. } if !plain_run => {
                self.ensure_bottom_output();
                self.set_status("Not started: debug adapter missing", false);
                self.tools_say_refused(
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
    pub(in crate::app) fn tools_refresh_launch_summary(&mut self) {
        if let Some(root) = self.tools.workspace_root().map(Path::to_path_buf) {
            self.tools_state.project_summary = Some(self.tools.discover_project(&root));
        }
    }

    // -----------------------------------------------------------------------------------------
    // Launch configuration selection

    /// Asks which of several programs is meant. The chosen one starts, and it is the one of this folder from then on.
    fn tools_pick_launch(&mut self, plain_run: bool) {
        let active = self.editor.active_path().map(Path::to_path_buf);
        let all = self.tools.launch_configurations(self.tools_state.project_summary.as_ref(), active.as_deref());
        let runs = all.iter().any(|config| config.does == Does::Run);
        let root = self.tools.workspace_root();
        let command = if plain_run { RUN_THIS } else { DEBUG_THIS };
        let row = |config: &LaunchConfiguration| {
            let mut row = Choice::new("", config.name.clone());
            row.detail = config.says(root);
            row.icon = "play".to_owned();
            (row, DawnPick::Run(format!("{command}{}", config.id)))
        };
        let rows = all.iter().filter(|config| !runs || config.does == Does::Run).map(row).collect();
        self.dawn_pick("Select what to start", rows);
    }

    /// Asks for the arguments of a program that does little without them, once for each program. `then` starts after the answer.
    fn tools_asks_arguments(&mut self, config: &LaunchConfiguration, then: Waits) -> bool {
        // Whether the folder is trusted at all is the first question.
        let asks = self.tools.wants_arguments(config) && self.tools.is_workspace_trusted();
        if asks {
            self.terminal_ask_for_arguments(config.id.clone(), &config.name, String::new(), Some(then));
        }
        asks
    }

    /// `run.arguments`: changes the arguments of what F5 starts.
    pub(super) fn tools_change_arguments(&mut self) {
        let Some(config) = self.debug_chosen_one() else {
            self.set_status("Nothing here can be started, or several programs can. Select one under Run > Launch Configuration.", true);
            return;
        };
        if config.does != Does::Run {
            self.set_status(format!("{} isn't a program, so it takes no arguments", config.name), true);
            return;
        }
        let now = self.tools.launch_arguments().get(&config.id).map(|words| arguments::join(words)).unwrap_or_default();
        self.terminal_ask_for_arguments(config.id, &config.name, now, None);
    }

    /// Keeps the arguments for the project and starts what waited for them.
    pub(in crate::app) fn tools_arguments_typed(&mut self, id: String, typed: &str, then: Option<Waits>) {
        self.tools.set_launch_arguments(id, arguments::split(typed));
        self.stops_note_launch();
        match then {
            Some(Waits::Run) => _ = self.tools_run_without_debugging(),
            Some(_) => self.tools_start_debugging(),
            None => self.set_status("Program arguments saved. The next start uses them.", false),
        }
    }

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
                "Launch configurations (run.select_target:N selects one, run.select_target cycles):",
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
            self.set_status("Unknown launch configuration. Run \"Show Launch Configurations\" for a list.", true);
            return;
        };
        let config = configs[index].clone();
        self.tools.select_launch(Some(config.id.clone()));
        self.stops_note_launch();
        let root = self.tools.workspace_root().map(Path::to_path_buf);
        self.set_status(
            format!("Launch configuration: {}", config.label(root.as_deref())),
            false,
        );
        self.tools_state.debug_panel_dirty = true;
    }

    // -----------------------------------------------------------------------------------------
    // Trust

    /// The explicit trust action for the open folders. Grants what is gated on trust: language servers, debugging, tests,
    /// agents and everything else that runs code of a folder. Extensions are trusted one by one and are not changed by it.
    pub(super) fn tools_trust_workspace(&mut self) {
        let folders = self.tools.workspace_roots().to_vec();
        if folders.is_empty() {
            self.set_status("Open a folder first. For single files, Hex asks before running them.", false);
            return;
        }
        if self.tools.is_workspace_trusted() {
            self.set_status("This workspace is already trusted", false);
            return;
        }
        self.tools_forget_trust_question();
        self.tools_trust(&folders);
    }

    /// The user said yes to `folders`. The servers of the open files start.
    pub(in crate::app) fn tools_trust(&mut self, folders: &[PathBuf]) {
        for folder in folders {
            self.tools.policy.set_trust(folder, true);
            self.tools.output.append_line(
                OutputChannelId::LanguageServers,
                format!("{} is now trusted. Language servers can start and its code can run.", folder.display()),
                OutputStream::System,
                false,
            );
        }
        self.tools_state.debug_panel_dirty = true;
        self.settings_files_keep_trust();
        crate::tools::shell_help::trust(&self.tools.policy.trusted_folders);
        let paths: Vec<PathBuf> = self.editor.open_paths();
        for path in paths {
            self.tools_on_document_opened(&path);
        }
        self.set_status("Workspace trusted. Language servers, debugging and running are enabled. \"Revoke Workspace Trust\" reverts this.", false);
    }

    /// Takes the trust back: stops the debug session and the servers that only trust let start.
    pub(in crate::app) fn tools_untrust_workspace(&mut self) {
        self.tools.trust_workspace(false);
        self.settings_files_keep_trust();
        crate::tools::shell_help::trust(&self.tools.policy.trusted_folders);
        self.tools_forget_trust_question();
        self.tools.debug.stop();
        let running = self.tools.lsp.running_servers().into_iter();
        let stopping: Vec<String> = running
            .filter(|it| it.name != crate::tools::hidl::HIDL_SERVER_NAME && !self.tools.policy.trusts(&it.root))
            .map(|it| it.key)
            .collect();
        let count = stopping.len();
        for key in stopping {
            self.tools.lsp.stop_server(&key);
        }
        self.tools.output.append_line(
            OutputChannelId::LanguageServers,
            format!("Workspace trust revoked. The debug session and {} were stopped.", counted(count, "language server")),
            OutputStream::System,
            false,
        );
        self.set_status("Workspace trust revoked", false);
    }

    // -----------------------------------------------------------------------------------------
    // Language server of the file on screen

    /// Starts the language server for the file on screen on request. In a folder that isn't trusted the user is asked
    /// first, as servers run code of the project. A disabled server stays disabled.
    pub(super) fn tools_start_language_server(&mut self) {
        let Some(path) = self.editor.active_path().map(Path::to_path_buf) else {
            self.set_status("Open a file to start its language server", false);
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
            self.set_status("The active file isn't open in the editor", true);
            return;
        };
        if let Some(name) = self.tools.lsp.server_name_of_document(&path) {
            self.set_status(
                format!("The {} is already running for this file", self.tools_server_title(&name)),
                false,
            );
            return;
        }
        match self
            .tools
            .select_server_for_document(&path, Some(lang.as_str()))
        {
            ServerSelection::NoServer => {
                self.set_status("No language server for this file type", false);
                return;
            }
            ServerSelection::Disabled { server_name } => {
                self.set_status(
                    format!("The {} is turned off in Settings", self.tools_server_title(&server_name)),
                    true,
                );
                return;
            }
            ServerSelection::Selected { spec, trusted: false, root, .. } => {
                return self.tools_ask_for_server(&spec.name, root);
            }
            ServerSelection::Selected { .. } => {}
        }
        let outcome = self
            .tools
            .on_document_opened(&path, || lines, Some(lang.as_str()), true);
        self.tools_record_outcomes(vec![outcome.clone()]);
        match outcome {
            DocumentLifecycleOutcome::Started { server_name, .. } => {
                self.set_status(format!("Started the {}", self.tools_server_title(&server_name)), false);
            }
            DocumentLifecycleOutcome::Missing(_) => {}
            DocumentLifecycleOutcome::Asking { server_name } => {
                self.set_status(format!("Searching for the {}...", self.tools_server_title(&server_name)), false);
            }
            DocumentLifecycleOutcome::MissingAlreadyNotified { server_name, .. } => {
                self.set_status(
                    format!("The {} isn't installed. See Output > Language Servers.", self.tools_server_title(&server_name)),
                    true,
                );
            }
            _ => self.set_status(
                "No language server started for this file. See Output > Language Servers.",
                true,
            ),
        }
    }

    /// Asks before a server starts in `root`, which isn't trusted. After a yes the open files get theirs.
    pub(super) fn tools_ask_for_server(&mut self, server: &str, root: PathBuf) {
        // The folder around it may be the open one, then the yes is for that.
        let folder = self.tools.untrusted_folder_of(&root).unwrap_or(root);
        self.tools_ask_for_trust(&format!("The {}", self.tools_server_title(server)), vec![folder], |_| {});
    }

    /// A server as people know it with its program, `Rust language server (rust-analyzer)`.
    pub(in crate::app) fn tools_server_title(&self, server: &str) -> String {
        let name = self.tools_server_name(server);
        if self.tools.catalog.server(server).is_none() { name } else { format!("{name} ({})", self.tools_server_program(server)) }
    }

    /// A server as people know it, `Rust language server`.
    pub(in crate::app) fn tools_server_name(&self, server: &str) -> String {
        let Some(spec) = self.tools.catalog.server(server) else { return format!("{SERVER} {server}") };
        let language = self.editor.name_of_language(&spec.language_id).unwrap_or_else(|| server.to_owned());
        format!("{language} {SERVER}")
    }

    /// The program of a server, `rust-analyzer`.
    pub(in crate::app) fn tools_server_program(&self, server: &str) -> String {
        let catalog = &self.tools.catalog;
        let command = catalog.server(server).map_or(server, |spec| catalog.command_for(spec));
        Path::new(command).file_stem().unwrap_or_default().to_string_lossy().into_owned()
    }

    /// Stops the language server serving the file on screen.
    pub(super) fn tools_stop_language_server(&mut self) {
        let Some(path) = self.editor.active_path().map(Path::to_path_buf) else {
            self.set_status("Open a file to stop its language server", false);
            return;
        };
        match self.tools.lsp.server_key_of_document(&path) {
            Some(key) => {
                self.tools.lsp.stop_server(&key);
                self.tools.output.append_line(
                    OutputChannelId::LanguageServers,
                    format!("Language server '{key}' stopped by command."),
                    OutputStream::System,
                    false,
                );
                self.set_status(format!("Language server '{key}' stopped"), false);
            }
            None => self.set_status("No language server running for this file", false),
        }
    }

    // -----------------------------------------------------------------------------------------
    // Status report

    /// Writes trust, running servers, HIDL, debug adapters and the selected run target to the
    /// Language Servers output channel. Reads files and PATH only; starts nothing.
    pub(super) fn tools_show_status(&mut self) {
        self.tools_refresh_launch_summary();
        let mut lines: Vec<String> = Vec::new();
        lines.push(format!(
            "Workspace trust: {}",
            if self.tools.is_workspace_trusted() {
                "trusted"
            } else {
                "not trusted (language servers, tests, F5 and all other code execution require confirmation)"
            }
        ));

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
                "Language server '{}' ({}): {state}, {}, root {}",
                server.name,
                server.language_id,
                counted(server.document_count, "document"),
                server.root.display()
            ));
        }

        let hidl = self.tools.hidl_status();
        lines.push(match (&hidl.binary, &hidl.source) {
            (Some(path), Some(source)) => format!(
                "HIDL: {} ({}). Built in: language server `hidl lsp --stdio`, debug adapter `hidl debug`, compiler `hidl build`.",
                path.display(),
                match source {
                    HidlSource::Configured => "set in Settings",
                    HidlSource::Bundled => "built in",
                    HidlSource::Path => "from PATH",
                }
            ),
            _ => match &hidl.configured {
                Some(set) => format!("HIDL: configured path '{set}' doesn't exist. Language support and debugging for .hor files are unavailable."),
                None => "HIDL: unavailable (Hex executable not found)".to_owned(),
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
            Ok(config) => lines.push(format!("Launch configuration: {}", config.label(root.as_deref()))),
            Err(refusal) => lines.push(format!("Launch configuration: {refusal}")),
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
        self.queue
            .push(AppAction::RevealBottomTab(BottomTab::Output));
    }
}
