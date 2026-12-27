//! One test under the debugger of the window (`Ctrl+R Ctrl+T`), in every language that has a debugger here.
//!
//! The test is built first, on a thread of its own, and the session begins when that is done.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use horizon_tooling::LaunchOptions;

use crate::app::HexApp;
use crate::engine::publish::{Target, locate_player};
use crate::testing::debugged::{self, Ready};
use crate::testing::{RunRequest, TestCase, TestKind, TestProject};
use crate::tools::LaunchRefusal;
use crate::tools::catalog::DebugAdapterSpec;
use crate::tools::debug::DebugLaunchConfig;
use crate::tools::hidl::HIDL_DAP_KIND;

/// A test that is made ready for the debugger. Letting go of it ends its build.
pub(super) struct Readying {
    test: TestCase,
    said: Receiver<Result<Ready, String>>,
    stop: Arc<AtomicBool>,
}

impl Drop for Readying {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// The player as the debugger of the scripts in one of its scenes.
fn player() -> Result<DebugAdapterSpec, String> {
    let player = locate_player(Target::Standalone).map_err(|why| format!("The program that runs games isn't here. {why}"))?;
    Ok(DebugAdapterSpec {
        id: "horizon-player".to_owned(),
        display_name: "Horizon Player".to_owned(),
        dap_kind: HIDL_DAP_KIND.to_owned(),
        command: player.to_string_lossy().into_owned(),
        args: Vec::new(),
        extensions: Vec::new(),
        install_hint: String::new(),
    })
}

impl HexApp {
    pub(super) fn testing_debug(&mut self, request: &RunRequest) {
        let Some(project) = self.testing_state.controller.project_of(request) else {
            self.set_status("That test project is gone, Refresh finds the tests again.", true);
            return;
        };
        let test = match request.names.as_deref() {
            Some([name]) => project.tests.iter().find(|test| test.full_name == *name).cloned(),
            _ => None,
        };
        let project = TestProject { tests: Vec::new(), ..project.clone() };
        let Some(test) = test else {
            self.set_status("Hex debugs one test at a time. Put the caret into one, or pick one in the list.", true);
            return;
        };
        if self.tools_debug_session_active() {
            self.set_status("The debugger is at work already. Stop it first (Shift+F5).", true);
            return;
        }
        self.save_all_now();
        if project.kind == TestKind::Hidl
            && test.scene.is_none()
            && let Some(file) = &test.file
        {
            self.testing_watch_it_fail(file, &test.name);
            return;
        }
        let (says, said) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let (is_stopped, woken, wanted) = (Arc::clone(&stop), self.tools.debug.waker(), test.clone());
        std::thread::spawn(move || {
            let _ = says.send(debugged::ready(&project, &wanted, &|| is_stopped.load(Ordering::Relaxed)));
            if let Some(woken) = woken {
                woken();
            }
        });
        self.set_status(format!("Making {} ready for the debugger...", test.name), false);
        self.testing_state.readying = Some(Readying { test, said, stop });
    }

    /// Begins the session when the test is ready.
    pub(super) fn testing_poll_debugging(&mut self) {
        let Some(readying) = &self.testing_state.readying else { return };
        let ready = match readying.said.try_recv() {
            Ok(ready) => ready,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("Something went wrong while the test was built.".to_owned()),
        };
        let test = readying.test.clone();
        self.testing_state.readying = None;
        let begun = match ready {
            _ if self.tools_debug_session_active() => Err(format!("Something else is debugged by now, so {} wasn't started.", test.name)),
            Ok(ready) => self.testing_begin_session(&test, ready),
            Err(why) => Err(why),
        };
        let Err(why) = begun else { return };
        let mut lines = why.lines();
        self.set_status(lines.next().unwrap_or_default(), true);
        let rest: Vec<String> = lines.map(str::to_owned).collect();
        if !rest.is_empty() {
            self.log_output(why.lines().next().unwrap_or_default());
            rest.into_iter().for_each(|line| self.log_output(line));
            self.ensure_bottom_output();
        }
    }

    fn testing_begin_session(&mut self, test: &TestCase, ready: Ready) -> Result<(), String> {
        let name = &test.name;
        match ready {
            Ready::Script(harness) => {
                let file = harness.original.clone();
                drop(harness);
                self.testing_watch_it_fail(&file, name);
            }
            Ready::Program { adapter, mut options } => {
                let Some(mut adapter) = self.testing_debugger(adapter)? else { return Ok(()) };
                options.kind.clone_from(&adapter.dap_kind);
                if let Some(python) = &options.interpreter {
                    // debugpy is a part of the Python that has it, and that is the one the tests run with.
                    adapter.command.clone_from(python);
                }
                self.tools_debug_test(name, DebugLaunchConfig { adapter, options, terminate_on_stop: true });
            }
            Ready::Scene { root, scene, test } => {
                let mut adapter = player()?;
                let folder = dunce::simplified(&root).to_string_lossy().into_owned();
                adapter.args = ["--project", &folder, "--scene", &scene, "--scene-test", &test, "--dap"].map(str::to_owned).to_vec();
                let mut options = LaunchOptions::new(scene, folder);
                options.kind = HIDL_DAP_KIND.to_owned();
                self.tools_debug_test(name, DebugLaunchConfig { adapter, options, terminate_on_stop: true });
            }
            Ready::Waits { adapter, process, runner } => {
                let Some(adapter) = self.testing_debugger(adapter)? else { return Ok(()) };
                let begun = self.tools.debug_waiting_test(name, &adapter, process, runner);
                self.tools_debugging_began(name, &adapter.display_name, begun);
            }
        }
        Ok(())
    }

    /// The debugger of this name, or nothing when a card offers to get it.
    fn testing_debugger(&mut self, id: &str) -> Result<Option<DebugAdapterSpec>, String> {
        match self.tools.resolve_adapter(id) {
            Ok(adapter) => Ok(Some(adapter)),
            Err(LaunchRefusal::AdapterMissing { id, .. }) if self.debug_offers(&id, "The test is ready, but not what debugs it.") => {
                self.set_status("The test wasn't started, because its debugger is missing.", false);
                Ok(None)
            }
            Err(refusal) => Err(refusal.to_string()),
        }
    }
}
