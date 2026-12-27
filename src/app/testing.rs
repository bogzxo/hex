//! Host integration for `crate::testing` inside `HexApp` (C# `HexTestExplorer`): the Test menu,
//! `Ctrl+R A` / `Ctrl+R T` / `Ctrl+R Ctrl+T` / `Ctrl+R L`, Run Failed, Refresh, and the explorer
//! panel in the side bar.
//!
//! Solely owns `src/app/testing.rs`. Per-instance state lives in [`TestingState`] (cheap
//! `Default`, no thread, no process and no I/O until the user asks for tests).
//!
//! # Hooks for `app.rs`, `menus.rs` and the palette (all `pub(super)` on `HexApp`)
//! - `mod testing;` next to the other `mod` lines of `app.rs`, and
//!   `testing_state: testing::TestingState` in `HexApp` (+ `testing_state: Default::default()`).
//! - `all_commands.extend(HexApp::testing_commands());` in `HexApp::new`.
//! - `AppAction::RunCommand(cmd)`: try `self.testing_run_command(&cmd)` first.
//! - once per frame in `update`: `self.testing_poll(dt);`
//! - in `drain_ui_actions`: `if self.testing_handle_ui_action(widget, &action) { continue; }`
//! - at the end of `sync_sidebar_visibility`: `self.testing_sync_sidebar_visibility();`
//! - the menu rule for the Test items: `self.testing_command_available(id)`.
//! - a saved file: `self.testing_file_saved(&path)`; the workspace closing: `self.testing_reset()`.
//! - `tools` takes the debugger handoff of `Ctrl+R Ctrl+T` with `self.testing_take_debug_request()`.

use std::path::{Path, PathBuf};

use horizon_core::Origin;
use horizon_layout::{Fill, Style};
use horizon_ui::{Action, WidgetId};

use crate::bridge::{AppAction, CommandDescriptor, SidebarView};
use crate::testing::panel::{ACTION_ID, PanelStatus};
use crate::testing::{
    FileTestMark, RunRequest, TestController, TestExplorerPanel, TestKind, TestPanelAction, runners,
};

/// How often the workspace folders are looked at to see the workspace changed.
const ROOTS_POLL_SECONDS: f32 = 0.6;

/// What waits for the first discovery to be done.
#[derive(Debug, Clone, PartialEq, Eq)]
enum AfterDiscovery {
    RunAll,
    RunHere,
    DebugHere,
    RunFailed,
}

/// The debugger's way into a test run: the command `Ctrl+R Ctrl+T` would have run, for `tools` to
/// start under the debug adapter of `kind` (C# `HexDebugging.Tests`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct TestDebugRequest {
    pub(super) kind: TestKind,
    pub(super) program: String,
    pub(super) args: Vec<String>,
    pub(super) cwd: PathBuf,
    /// The tests (by full name), `None` for the whole project.
    pub(super) names: Option<Vec<String>>,
    pub(super) what: String,
}

/// Per-instance host state for the Test Explorer (add `testing_state: TestingState` to `HexApp`).
#[derive(Default)]
pub(super) struct TestingState {
    controller: TestController,
    /// The explorer widget, mounted on first use in the side bar's pane.
    pub(super) panel: Option<WidgetId>,
    /// The explorer is what the side bar shows.
    explorer_shown: bool,
    /// The side bar view the explorer was shown over, to notice another one was picked.
    shown_over: Option<SidebarView>,
    seen_revision: Option<u64>,
    /// How long ago the last run was over, as the panel says it.
    ago: String,
    /// How many tests passed and failed, and the revision this was counted at.
    ran: (u64, (usize, usize)),
    roots_wait: f32,
    after_discovery: Option<AfterDiscovery>,
    debug_request: Option<TestDebugRequest>,
}

#[allow(dead_code)] // wired into `app.rs` by the host (see the hooks above)
impl super::HexApp {
    // ---------------------------------------------------------------------------------------
    // Commands
    // ---------------------------------------------------------------------------------------

    /// The Test commands for the palette and the menus (`AppAction::RunCommand(id)`).
    pub(super) fn testing_commands() -> Vec<CommandDescriptor> {
        fn command(
            id: &'static str,
            label: &'static str,
            shortcut: &'static str,
        ) -> CommandDescriptor {
            CommandDescriptor {
                id,
                label,
                category: "Test",
                shortcut,
                action: AppAction::RunCommand(id.to_owned()),
            }
        }
        vec![
            command("test.run_all", "Test: Run All Tests", "Ctrl+R A"),
            command("test.run_here", "Test: Run Tests in Context", "Ctrl+R T"),
            command(
                "test.debug_context",
                "Test: Debug Tests in Context",
                "Ctrl+R Ctrl+T",
            ),
            command("test.run_failed", "Test: Run Failed Tests", ""),
            command("test.watch_it_fail", "Test: Debug Failed Test", ""),
            command("test.repeat", "Test: Rerun Last Run", "Ctrl+R L"),
            command("test.refresh", "Test: Refresh Tests", ""),
            command("test.cancel", "Test: Stop the Test Run", ""),
            command("test.explorer", "Test: Show Test Explorer", "Ctrl+E T"),
            command("test.filter", "Test: Filter Tests", ""),
            command("test.collapse_all", "Test: Collapse All", ""),
        ]
    }

    /// Whether a Test menu item or palette entry can run now (the menu's `Rule`).
    pub(super) fn testing_command_available(&self, id: &str) -> bool {
        let controller = &self.testing_state.controller;
        let idle = !controller.is_running();
        match id {
            "test.run_all" => idle && self.primary_root().is_some(),
            "test.refresh" => self.primary_root().is_some(),
            "test.explorer" | "test.filter" | "test.collapse_all" => true,
            "test.run_here" | "test.run_context" | "test.debug_context" | "test.debug_here" => {
                idle && self.editor.active_path().is_some()
            }
            "test.run_failed" => idle && controller.any_failed(),
            "test.watch_it_fail" => self
                .editor
                .active_path()
                .is_some_and(|path| controller.hidl_failure(path).is_some()),
            "test.repeat" => idle && controller.has_last_run(),
            "test.cancel" => controller.is_running(),
            _ => false,
        }
    }

    /// Runs a Test command by id. True when `id` was one of them.
    pub(super) fn testing_run_command(&mut self, id: &str) -> bool {
        match id {
            "test.run_all" => self.testing_run_all(),
            "test.run_here" | "test.run_context" => self.testing_run_here(false),
            "test.debug_context" | "test.debug_here" => self.testing_run_here(true),
            "test.run_failed" => self.testing_run_failed(),
            "test.watch_it_fail" => {
                let path = self.editor.active_path().map(Path::to_path_buf);
                match path.and_then(|path| Some((self.testing_state.controller.hidl_failure(&path)?, path))) {
                    Some((function, path)) => self.testing_watch_it_fail(&path, &function),
                    None => self.set_status("This file has no failed HIDL test to debug.", true),
                }
            }
            "test.repeat" => {
                if !self.testing_may_run(|app| _ = app.testing_run_command("test.repeat")) {
                    return true;
                }
                if !self.testing_state.controller.repeat_last() {
                    self.set_status("There is no test run to repeat yet.", true);
                }
            }
            "test.refresh" => self.testing_refresh(),
            "test.cancel" => {
                self.testing_state.controller.cancel();
            }
            "test.explorer" => self.testing_show_explorer(),
            "test.filter" => {
                self.testing_show_explorer();
                self.testing_with_panel(TestExplorerPanel::focus_filter);
                self.sidebar_take_keyboard(self.testing_state.panel);
            }
            "test.collapse_all" => {
                self.testing_with_panel(TestExplorerPanel::collapse_all);
            }
            _ => return false,
        }
        true
    }

    /// `Ctrl+R A`.
    fn testing_run_all(&mut self) {
        if !self.testing_may_run(Self::testing_run_all) {
            return;
        }
        if !self.testing_ready(AfterDiscovery::RunAll) {
            return;
        }
        self.testing_state.controller.run_all();
    }

    /// `Ctrl+R T` (or the debugger's `Ctrl+R Ctrl+T`): the test the caret is in, else the class's
    /// or the file's.
    fn testing_run_here(&mut self, debug: bool) {
        let pending = if debug {
            AfterDiscovery::DebugHere
        } else {
            AfterDiscovery::RunHere
        };
        if !self.testing_ready(pending) {
            return;
        }
        let Some(path) = self.editor.active_path().map(Path::to_path_buf) else {
            self.testing_run_selected(debug, "Open a test file to run the tests in it.");
            return;
        };
        let caret = self.with_editor(|ed| ed.status_info().line);
        let line = self.tools_read_code(|_, code| under_attributes(code.document().lines(), caret)).unwrap_or(caret);
        match self.testing_state.controller.tests_at(&path, line) {
            Some(mut request) => {
                request.debug = debug;
                self.testing_start(request);
            }
            None => self.testing_run_selected(debug, "The file on screen has no tests."),
        }
    }

    /// The row picked in the explorer, when the file on screen has no tests (C# `PickedRow`).
    fn testing_run_selected(&mut self, debug: bool, otherwise: &str) {
        let picked = self
            .testing_with_panel(|panel| panel.selected_run(debug))
            .flatten();
        match picked {
            Some(action) => self.testing_apply_panel_action(action),
            None => self.set_status(otherwise, true),
        }
    }

    /// Debugs a failed HIDL test with its history recorded, so it stops at the failure and can
    /// be stepped back from there. It runs the workspace's code, so it needs a trusted folder.
    fn testing_watch_it_fail(&mut self, file: &Path, function: &str) {
        let again = (file.to_owned(), function.to_owned());
        if !self.testing_may_run(move |app| app.testing_watch_it_fail(&again.0, &again.1)) {
            return;
        }
        let Some(hidl) = crate::tools::hidl::resolve_hidl_binary(None) else {
            self.set_status("hidl was not found, so the test cannot be debugged.", true);
            return;
        };
        match self
            .tools
            .debug
            .watch_it_fail(hidl, file, Some(function))
        {
            Ok(()) => self.set_status("Running the failed test under the debugger...", false),
            Err(error) => self.set_status(error, true),
        }
    }

    /// The test marks of the file in `lines`, for the editor's gutter and summaries.
    pub(super) fn testing_file_marks(&self, file: &Path, lines: &[String]) -> Vec<FileTestMark> {
        self.testing_state.controller.file_marks(file, lines)
    }

    pub(super) fn testing_failure_report(
        &self,
        file: &Path,
        lines: &[String],
        line: usize,
    ) -> Option<(usize, String)> {
        self.testing_state
            .controller
            .failure_report(file, lines, line)
    }

    /// The last test run Hex watched to its end, to hold an agent's claim against.
    pub(super) fn testing_last_receipt(&self) -> Option<crate::agentic::receipts::RunReceipt> {
        self.testing_state.controller.last_receipt()
    }

    /// Changes whenever a test result does.
    pub(super) fn testing_revision(&self) -> u64 {
        self.testing_state.controller.revision()
    }

    /// Tests are code of the open folders, and building them runs more of it.
    fn testing_may_run(&mut self, then: impl FnOnce(&mut Self) + 'static) -> bool {
        let folders: Vec<PathBuf> =
            self.tools.workspace_roots().iter().filter(|root| !self.tools.policy.trusts(root)).cloned().collect();
        if !folders.is_empty() {
            self.tools_ask_for_trust("The test run", folders, then);
            return false;
        }
        true
    }

    fn testing_run_failed(&mut self) {
        if !self.testing_may_run(Self::testing_run_failed) {
            return;
        }
        if !self.testing_ready(AfterDiscovery::RunFailed) {
            return;
        }
        self.testing_state.controller.run_failed();
    }

    /// Refresh: the tests are looked for again. Shows the explorer so the answer is seen.
    fn testing_refresh(&mut self) {
        self.testing_sync_roots(true);
        self.testing_state.controller.discover();
    }

    /// True when the tests are known. Otherwise they are looked for and `then` happens once found.
    fn testing_ready(&mut self, then: AfterDiscovery) -> bool {
        self.testing_sync_roots(true);
        let controller = &mut self.testing_state.controller;
        if controller.is_discovered() {
            return true;
        }
        self.testing_state.after_discovery = Some(then);
        if !self.testing_state.controller.is_discovering() {
            self.testing_state.controller.discover();
        }
        self.set_status("Looking for tests...", false);
        false
    }

    /// A request run, or handed to the debugger when it asks for that.
    fn testing_start(&mut self, request: RunRequest) {
        let again = request.clone();
        if !self.testing_may_run(move |app| app.testing_start(again)) {
            return;
        }
        if request.debug {
            self.testing_hand_to_debugger(request);
        } else {
            self.testing_state.controller.run(request);
        }
    }

    fn testing_hand_to_debugger(&mut self, request: RunRequest) {
        let Some(project) = self.testing_state.controller.project_of(&request).cloned() else {
            self.set_status(
                "That test project is gone, Refresh finds the tests again.",
                true,
            );
            return;
        };
        let python = runners::find_python();
        let trx = std::env::temp_dir().join("hex-tests");
        let plan = runners::plan(&project, request.names.as_deref(), &trx, python.as_deref());
        let Some(command) = plan.into_iter().next() else {
            return;
        };
        self.set_status(format!("Debugging {}...", request.what), false);
        self.testing_state.debug_request = Some(TestDebugRequest {
            kind: project.kind,
            program: command.program,
            args: command.args,
            cwd: command.cwd,
            names: request.names,
            what: request.what,
        });
    }

    /// The debugger handoff of the last `Ctrl+R Ctrl+T`, taken once by `tools`.
    #[allow(dead_code)] // for `tools`
    pub(super) fn testing_take_debug_request(&mut self) -> Option<TestDebugRequest> {
        self.testing_state.debug_request.take()
    }

    // ---------------------------------------------------------------------------------------
    // Workspace and files
    // ---------------------------------------------------------------------------------------

    /// The workspace folders the tests are looked for under, followed when they change.
    fn testing_sync_roots(&mut self, now: bool) {
        if !now && self.testing_state.roots_wait > 0.0 {
            return;
        }
        self.testing_state.roots_wait = ROOTS_POLL_SECONDS;
        let roots = self.workspace_folders();
        self.testing_state.controller.set_roots(roots);
    }

    /// The workspace was closed: the tests of the old one are let go.
    #[allow(dead_code)] // for the host's workspace close
    pub(super) fn testing_reset(&mut self) {
        self.testing_state.controller.set_roots(Vec::new());
        self.testing_state.after_discovery = None;
    }

    /// A file was saved: a test added or renamed shows up without asking.
    #[allow(dead_code)] // for the host's save
    pub(super) fn testing_file_saved(&mut self, path: &Path) {
        self.testing_state.controller.file_saved(path);
        // the same save is what reruns a watched terminal command
        self.terminal_rerun_on_save(path);
    }

    // ---------------------------------------------------------------------------------------
    // The explorer panel
    // ---------------------------------------------------------------------------------------

    /// Mounts the explorer in the side bar's pane the first time (hidden until shown).
    pub(super) fn testing_mount_panel(&mut self) -> Option<WidgetId> {
        if self.testing_state.panel.is_some() {
            return self.testing_state.panel;
        }
        let id = self.with_sidebar_ui(|pane_ui| {
            let id = pane_ui.add(TestExplorerPanel::new());
            pane_ui.set_style(
                id,
                Style {
                    anchor: Origin::TopLeft,
                    pivot: Some(Origin::TopLeft),
                    fill: Fill::Both,
                    ..Style::default()
                },
            );
            pane_ui.set_visible(id, false);
            let _ =
                pane_ui.set_visual_property(id, "slide", horizon::ui::VisualValue::Text("left"));
            id
        })?;
        self.testing_state.panel = Some(id);
        self.testing_state.seen_revision = None;
        Some(id)
    }

    /// `f` on the mounted explorer, `None` while it is not mounted.
    fn testing_with_panel<R>(&mut self, f: impl FnOnce(&mut TestExplorerPanel) -> R) -> Option<R> {
        let id = self.testing_state.panel?;
        self.with_sidebar_ui(|pane_ui| pane_ui.get_mut::<TestExplorerPanel>(id).map(f))
            .flatten()
    }

    /// Whether the explorer is what the side bar shows.
    #[allow(dead_code)] // for the host's activity rail
    pub(super) fn testing_explorer_visible(&self) -> bool {
        self.testing_state.explorer_shown && self.sidebar_visible
    }

    /// Shows the explorer in the side bar (`Ctrl+E T`), its tests found the first time.
    pub(super) fn testing_show_explorer(&mut self) {
        if self.testing_mount_panel().is_none() {
            return;
        }
        self.testing_sync_roots(true);
        self.testing_state.explorer_shown = true;
        self.testing_state.shown_over = Some(self.sidebar_view);
        self.sidebar_visible = true;
        self.dock.show_sidebar();
        self.sync_sidebar_visibility();
        self.testing_sync_sidebar_visibility();
        self.testing_state.seen_revision = None;
        let controller = &mut self.testing_state.controller;
        if !controller.is_discovered() && !controller.is_discovering() {
            controller.discover();
        }
        self.layout_dirty = true;
    }

    /// Hides the explorer (another side bar view was picked).
    pub(super) fn testing_hide_explorer(&mut self) {
        self.testing_state.explorer_shown = false;
        self.testing_apply_visibility(false);
    }

    /// Call at the end of `sync_sidebar_visibility`: the explorer covers the five views while it
    /// is shown, and goes away when another view is picked.
    pub(super) fn testing_sync_sidebar_visibility(&mut self) {
        if self.testing_state.explorer_shown
            && self.testing_state.shown_over != Some(self.sidebar_view)
        {
            self.testing_state.explorer_shown = false;
        }
        let shown = self.testing_state.explorer_shown;
        self.testing_apply_visibility(shown);
    }

    /// Whether any test has been found in the workspace.
    pub(super) fn testing_found_tests(&self) -> bool {
        self.testing_state
            .controller
            .projects()
            .iter()
            .any(|project| !project.tests.is_empty())
    }

    /// Whether the Test Explorer is currently shown inside the primary sidebar.
    pub(super) fn testing_sidebar_active(&self) -> bool {
        self.testing_state.explorer_shown && self.sidebar_visible
    }

    fn testing_apply_visibility(&mut self, shown: bool) {
        let Some(panel) = self.testing_state.panel else {
            return;
        };
        let others = [
            self.explorer_panel,
            self.search_panel,
            self.vcs_panel,
            self.debug_panel,
        ];
        self.with_sidebar_ui(|pane_ui| {
            pane_ui.set_visible(panel, shown);
            if shown {
                for widget in others.into_iter().flatten() {
                    pane_ui.set_visible(widget, false);
                }
            }
        });
        if let Some(wb_id) = self.workbench_host
            && let Some(wb) = self.ui.get_mut::<crate::dock::DockWorkbenchHost>(wb_id)
        {
            self.dock.sync_workbench_host(wb);
        }
    }

    // ---------------------------------------------------------------------------------------
    // Per frame
    // ---------------------------------------------------------------------------------------

    /// Once per frame: follows the workspace, takes in what the discovery and run threads said,
    /// says it (status line, Output panel) and keeps the explorer's rows current. Cheap when idle.
    pub(super) fn testing_poll(&mut self, dt: f32) {
        self.testing_state.roots_wait = (self.testing_state.roots_wait - dt).max(0.0);
        if self.testing_state.panel.is_some() || self.testing_state.controller.is_discovered() {
            self.testing_sync_roots(false);
        }
        self.testing_state.controller.poll();
        let revision = self.testing_state.controller.revision();
        if self.testing_state.ran.0 != revision {
            self.testing_state.ran = (revision, self.testing_state.controller.ran());
        }

        for notice in self.testing_state.controller.take_notices() {
            self.set_status(notice.text, notice.is_error);
        }
        let output = self.testing_state.controller.take_output();
        if !output.is_empty() {
            for line in output {
                self.log_output(line);
            }
        }

        // What waited for the first discovery.
        let controller = &self.testing_state.controller;
        if controller.is_discovered() && !controller.is_discovering() {
            if let Some(then) = self.testing_state.after_discovery.take() {
                match then {
                    AfterDiscovery::RunAll => self.testing_run_all(),
                    AfterDiscovery::RunHere => self.testing_run_here(false),
                    AfterDiscovery::DebugHere => self.testing_run_here(true),
                    AfterDiscovery::RunFailed => self.testing_run_failed(),
                }
            }
        }

        self.testing_refresh_panel();
        self.testing_refresh_ago();
    }

    /// How many tests passed and how many failed, of those that ran.
    pub(super) const fn testing_ran(&self) -> (usize, usize) {
        self.testing_state.ran.1
    }

    /// A run is there that can be repeated.
    pub(super) fn testing_has_run(&self) -> bool {
        self.testing_state.controller.has_last_run()
    }

    /// The panel says how long ago the last run was over, which changes once a minute.
    fn testing_refresh_ago(&mut self) {
        if !self.testing_explorer_visible() {
            return;
        }
        let ended = self.testing_state.controller.last_ended();
        let ago = ended.map(|(_, at)| crate::testing::panel::ago(at.elapsed())).unwrap_or_default();
        if self.testing_state.ago != ago && self.testing_with_panel(|panel| panel.set_ago(ago.clone())).is_some() {
            self.testing_state.ago = ago;
        }
    }

    /// The panel gets the controller's view whenever it changed.
    fn testing_refresh_panel(&mut self) {
        let revision = self.testing_state.controller.revision();
        if self.testing_state.seen_revision == Some(revision) {
            return;
        }
        let Some(panel_id) = self.testing_state.panel else {
            return;
        };
        let controller = &self.testing_state.controller;
        let projects = controller.snapshot();
        let status = PanelStatus {
            running: controller.is_running(),
            discovering: controller.is_discovering(),
            discovered: controller.is_discovered(),
            ended: controller.last_ended(),
            keys: self.keybindings.borrow().shortcut_of("test.run_all").map(crate::settings::keys_shown).unwrap_or_default(),
        };
        let updated = self
            .with_sidebar_ui(|pane_ui| {
                pane_ui
                    .get_mut::<TestExplorerPanel>(panel_id)
                    .map(|panel| panel.set_data(projects, status))
                    .is_some()
            })
            .unwrap_or(false);
        if updated {
            self.testing_state.seen_revision = Some(revision);
            self.ui.request_redraw();
        }
    }

    /// The explorer emitted [`ACTION_ID`]: what it asked is done. True when `widget` is it.
    pub(super) fn testing_handle_ui_action(&mut self, widget: WidgetId, action: &Action) -> bool {
        if self.testing_state.panel != Some(widget) {
            return false;
        }
        if !matches!(action, Action::Custom(name) if name == ACTION_ID) {
            return false;
        }
        let actions = self
            .testing_with_panel(TestExplorerPanel::drain_actions)
            .unwrap_or_default();
        for asked in actions {
            self.testing_apply_panel_action(asked);
        }
        true
    }

    fn testing_apply_panel_action(&mut self, action: TestPanelAction) {
        match action {
            TestPanelAction::RunAll => self.testing_run_all(),
            TestPanelAction::RunFailed => self.testing_run_failed(),
            TestPanelAction::WatchItFail { path, function } => self.testing_watch_it_fail(&path, &function),
            TestPanelAction::Refresh => self.testing_refresh(),
            TestPanelAction::Cancel => self.testing_state.controller.cancel(),
            TestPanelAction::Run {
                project,
                names,
                what,
            } => self.testing_start(RunRequest {
                project,
                names,
                what,
                debug: false,
            }),
            TestPanelAction::Debug {
                project,
                names,
                what,
            } => self.testing_start(RunRequest {
                project,
                names,
                what,
                debug: true,
            }),
            TestPanelAction::Open { path, line } => {
                self.queue.push(AppAction::OpenFileAt {
                    path,
                    line: line.saturating_sub(1),
                    column: 0,
                });
            }
        }
    }
}

/// The line of the function that the attribute in `line` belongs to, or `line` itself. Both count from 1.
fn under_attributes(lines: &[String], line: usize) -> usize {
    let text = |at: usize| lines.get(at - 1).map_or("", |line| line.trim_start());
    let is_attribute = |at: usize| ["@", "#[", "["].iter().any(|start| text(at).starts_with(start));
    let has_function = |at: usize| crate::tools::debug::function_header(text(at)).is_some();
    let mut at = line.max(1);
    while is_attribute(at) && !has_function(at) {
        at += 1;
    }
    at
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_attribute_belongs_to_the_test_below_it() {
        let lines = "func test_a(): bool => true;\n@scene(scenes.Level)\n@slow\nfunc test_b(): bool => true;\n@scene(scenes.Level) func test_c(): bool => true;\n#[test]\nfn d() {}\n@end";
        let lines: Vec<String> = lines.lines().map(str::to_owned).collect();
        let found: Vec<_> = (1..=9).map(|line| super::under_attributes(&lines, line)).collect();
        assert_eq!(found, [1, 4, 4, 4, 5, 7, 7, 9, 9]);
        assert_eq!(super::under_attributes(&[], 0), 1);
    }

    #[test]
    fn the_test_menu_reaches_the_test_explorer() {
        let mut app = crate::HexApp::new(crate::app::args::LaunchOptions::default());
        app.build_ui();
        assert!(!app.testing_sidebar_active());
        app.dispatch(crate::bridge::AppAction::RunCommand(
            "test.explorer".to_owned(),
        ));
        assert!(app.sidebar_visible && app.testing_sidebar_active());
    }
}
