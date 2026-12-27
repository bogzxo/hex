//! Host integration for [`crate::hidl_build`]: floating `HidlBuildCenterWindow` (`880×620`)
//! running embedded `<current_exe> hidl ...` pipelines on a background thread so the 120 FPS UI
//! never freezes.
//!
//! # Wiring Checklist for Slot 1
//! ```ignore
//! // lib.rs:  pub mod hidl_build;
//! // app.rs:  mod hidl_build;
//! // field:   hidl_build_state: hidl_build::HidlBuildState,  // Default::default()
//! // update(): self.hidl_build_poll();
//! // run_host_command(): if self.hidl_build_handle_command(cmd) { return true; }
//! // Escape:  if self.hidl_build_escape() { return; }
//! // command catalog: crate::app::hidl_build::hidl_build_commands()
//! ```

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{self, Receiver};
use std::time::Instant;

use horizon::ui::{FloatingWindow, WindowSize};

use super::windows::{Mounted, mount_window};
use crate::bridge::{AppAction, CommandDescriptor};
use crate::script_runs::Place;
use crate::hidl_build::{
    BuildArtifact, BuildCenterEvent, BuildCenterSnapshot, BuildStageRow,
    HidlBuildCenterWindow, PreFlightGates, StageStatus,
};

pub(super) fn hidl_build_commands() -> Vec<CommandDescriptor> {
    vec![CommandDescriptor {
        id: "hidl.build_center",
        label: "HIDL: Build Center...",
        category: "HIDL",
        shortcut: "",
        action: AppAction::RunCommand("hidl.build_center".into()),
    }]
}

enum WorkerMsg {
    Stage(usize, StageStatus),
    Log(String),
    Done(Option<BuildArtifact>),
}

#[derive(Default)]
pub(super) struct HidlBuildState {
    window: Option<Mounted>,
    dirty: bool,
    gates: PreFlightGates,
    input_path: String,
    output_path: String,
    stages: Vec<BuildStageRow>,
    log_lines: Vec<String>,
    artifact: Option<BuildArtifact>,
    worker: Option<Receiver<WorkerMsg>>,
    pending_clipboard: Vec<String>,
}

impl super::HexApp {
    #[allow(dead_code)]
    pub(super) fn hidl_build_take_clipboard(&mut self) -> Vec<String> {
        std::mem::take(&mut self.hidl_build_state.pending_clipboard)
    }

    pub(super) fn hidl_build_handle_command(&mut self, cmd: &str) -> bool {
        if cmd == "hidl.build_center" {
            self.hidl_build_open();
            return true;
        }
        false
    }

    pub(super) fn hidl_build_open(&mut self) {
        if self.hidl_build_state.stages.is_empty() {
            self.hidl_build_state.stages = BuildStageRow::default_stages();
        }
        if let Some(p) = self.hidl_build_default_input() {
            let input_str = p.display().to_string();
            if self.hidl_build_state.input_path != input_str {
                self.hidl_build_state.input_path = input_str;
                self.hidl_build_state.output_path = Self::hidl_build_default_output(&p);
            }
        }
        let window = match self.hidl_build_state.window {
            Some(window) => window,
            None => {
                let mut center = HidlBuildCenterWindow::new();
                center.set_icon_font(self.theme.icon_font());
                let frame = FloatingWindow::new("HIDL Build Center")
                    .with_icon("package")
                    .with_size(WindowSize::Large)
                    .with_height(crate::hidl_build::DEFAULT_H)
                    .with_body_padding(0.0)
                    .with_resizable(glam::vec2(640.0, 460.0));
                let window = mount_window(&mut self.ui, frame, center);
                self.hidl_build_state.window = Some(window);
                window
            }
        };
        self.hidl_build_state.dirty = true;
        self.window_show(window);
        self.hidl_build_sync();
    }

    /// The project's values for finished builds changed, which it shows.
    pub(super) fn hidl_build_values_changed(&mut self) {
        self.hidl_build_state.dirty = true;
    }

    /// Whether the Build Center is open.
    pub(super) fn hidl_build_is_open(&self) -> bool {
        self.hidl_build_state
            .window
            .is_some_and(|window| self.window_is_open(window))
    }

    pub(super) fn hidl_build_close(&mut self) {
        if let Some(window) = self.hidl_build_state.window {
            self.window_hide(window);
        }
        self.focus_editor_slot();
    }

    pub(super) fn hidl_build_poll(&mut self) {
        if let Some(rx) = self.hidl_build_state.worker.take() {
            let mut keep = true;
            loop {
                match rx.try_recv() {
                    Ok(WorkerMsg::Stage(idx, status)) => {
                        if let Some(row) = self.hidl_build_state.stages.get_mut(idx) {
                            row.status = status;
                        }
                        self.hidl_build_state.dirty = true;
                    }
                    Ok(WorkerMsg::Log(line)) => {
                        self.hidl_build_state.log_lines.push(line);
                        self.hidl_build_state.dirty = true;
                    }
                    Ok(WorkerMsg::Done(artifact)) => {
                        keep = false;
                        if let Some(art) = &artifact {
                            self.set_status(
                                format!("Built {} in {} ms", art.output_path, art.elapsed_ms),
                                false,
                            );
                        }
                        self.hidl_build_state.artifact = artifact;
                        self.hidl_build_state.dirty = true;
                        break;
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        keep = false;
                        self.hidl_build_state.dirty = true;
                        break;
                    }
                }
            }
            if keep {
                self.hidl_build_state.worker = Some(rx);
            }
        }

        let Some(id) = self.hidl_build_state.window.map(|window| window.body) else {
            return;
        };
        let events = self
            .ui
            .get_mut::<HidlBuildCenterWindow>(id)
            .map(HidlBuildCenterWindow::take_events)
            .unwrap_or_default();
        for ev in events {
            match ev {
                BuildCenterEvent::OpenSettings => self.script_runs_open(Place::Build),
                BuildCenterEvent::ToggleGate(name) => {
                    match name {
                        "check" => self.hidl_build_state.gates.static_check ^= true,
                        "tests" => self.hidl_build_state.gates.run_tests ^= true,
                        _ => {}
                    }
                    self.hidl_build_state.dirty = true;
                }
                BuildCenterEvent::BrowseTarget => self.hidl_build_browse_target(),
                BuildCenterEvent::StartBuild => self.hidl_build_start(),
                BuildCenterEvent::RunArtifact => {
                    self.hidl_build_run_artifact();
                }
                BuildCenterEvent::DebugArtifact => {
                    let path = PathBuf::from(&self.hidl_build_state.input_path);
                    self.hidl_build_close();
                    self.queue.push(AppAction::OpenFileAt {
                        path,
                        line: 0,
                        column: 0,
                    });
                    self.queue
                        .push(AppAction::RunCommand("debug.continue".into()));
                }
                BuildCenterEvent::RevealArtifact => {
                    if let Some(art) = &self.hidl_build_state.artifact {
                        let p = Path::new(&art.output_path);
                        #[cfg(windows)]
                        {
                            let _ = Command::new("explorer")
                                .arg(format!("/select,{}", p.display()))
                                .spawn();
                        }
                        #[cfg(not(windows))]
                        if let Some(parent) = p.parent() {
                            let _ = Command::new("xdg-open").arg(parent).spawn();
                        }
                    }
                }
                BuildCenterEvent::CopyArtifactInfo => {
                    if let Some(art) = &self.hidl_build_state.artifact {
                        let text = format!("{} (SHA256: {})", art.output_path, art.sha256);
                        self.hidl_build_state.pending_clipboard.push(text.clone());
                        self.set_status(format!("Copied: {text}"), false);
                    }
                }
            }
        }
        if self.hidl_build_state.dirty && self.hidl_build_is_open() {
            self.hidl_build_sync();
        }
    }

    /// The Build Center's `Browse...`: a native picker for the `.hor` file or `project.hor` to build,
    /// starting in the workspace; the output path follows the pick.
    fn hidl_build_browse_target(&mut self) {
        use horizon::ui::dialogs::FileFilter;
        use horizon::ui::file_browser::FileDialogRequest;
        use horizon::ui::platform::PlatformDialogs;

        let current = PathBuf::from(&self.hidl_build_state.input_path);
        let start = current
            .parent()
            .filter(|p| p.is_dir())
            .map(Path::to_path_buf)
            .or_else(|| self.primary_root())
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        let req = FileDialogRequest::open("Pick the .hor file or project.hor to build", start)
            .with_filters(vec![
                FileFilter::new("HIDL sources", "*.hor"),
                FileFilter::all(),
            ]);
        let Some(picked) = PlatformDialogs::open_file(&req) else {
            return;
        };
        let picked = PathBuf::from(picked);
        self.hidl_build_state.output_path = Self::hidl_build_default_output(&picked);
        self.hidl_build_state.input_path = picked.display().to_string();
        self.hidl_build_state.dirty = true;
        self.hidl_build_sync();
    }

    fn hidl_build_default_input(&self) -> Option<PathBuf> {
        self.editor
            .active_path()
            .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("hor")))
            .map(Path::to_path_buf)
            .or_else(|| {
                self.primary_root()
                    .map(|r| r.join("project.hor"))
                    .filter(|p| p.is_file())
            })
    }

    fn hidl_build_default_output(input: &Path) -> String {
        let dir = input
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let stem = if input.file_name().is_some_and(|n| n == "project.hor") {
            dir.file_name().and_then(|s| s.to_str()).unwrap_or("app")
        } else {
            input.file_stem().and_then(|s| s.to_str()).unwrap_or("app")
        };
        let ext = if cfg!(windows) { ".exe" } else { "" };
        dir.join(format!("{stem}{ext}")).display().to_string()
    }

    fn hidl_build_run_artifact(&mut self) {
        let place = PathBuf::from(&self.hidl_build_state.input_path);
        if !self.tools_may_run("The program", &place, Self::hidl_build_run_artifact) {
            return;
        }
        if let Some(art) = &self.hidl_build_state.artifact {
            let _ = Command::new(&art.output_path).spawn();
        }
    }

    pub(super) fn hidl_build_start(&mut self) {
        if self.hidl_build_state.worker.is_some() {
            return;
        }
        let Ok(exe) = std::env::current_exe() else {
            self.set_status("Could not locate running HexRS executable", true);
            return;
        };
        if self.hidl_build_state.input_path.is_empty() {
            self.set_status(
                "Pick a .hor file or project.hor with Browse... in the Build Center first",
                true,
            );
            return;
        }
        if self.script_runs_refuse() {
            return;
        }
        let place = PathBuf::from(&self.hidl_build_state.input_path);
        // Its tests are code of the project, and so are the plugins it may bring, which are built along with it.
        if !self.tools_may_run("The build", &place, Self::hidl_build_start) {
            return;
        }
        let stub = crate::tools::hidl::sibling_of(&exe, "hidl");
        let input = PathBuf::from(&self.hidl_build_state.input_path);
        let output = PathBuf::from(&self.hidl_build_state.output_path);
        let gates = self.hidl_build_state.gates.clone();
        self.hidl_build_state.stages = BuildStageRow::default_stages();
        self.hidl_build_state.log_lines.clear();
        if let Some(ref stub_path) = stub {
            self.hidl_build_state
                .log_lines
                .push(format!("Using slim runner stub: {}", stub_path.display()));
        }
        self.hidl_build_state.artifact = None;
        self.hidl_build_state.dirty = true;

        let (tx, rx) = mpsc::channel();
        self.hidl_build_state.worker = Some(rx);
        let _ = std::thread::Builder::new()
            .name("hidl-build-center".to_owned())
            .spawn(move || {
                let total_start = Instant::now();
                let run_step =
                    |args: &[&str], tx: &mpsc::Sender<WorkerMsg>| -> Result<u64, String> {
                        let s = Instant::now();
                        let mut cmd = horizon_tooling::process::hidden(&exe);
                        cmd.arg("hidl").args(args);
                        if let Some(ref stub_path) = stub {
                            cmd.env("HIDL_RUNNER_STUB", stub_path);
                        }
                        let out = cmd.output().map_err(|e| e.to_string())?;
                        for line in String::from_utf8_lossy(&out.stdout).lines() {
                            let _ = tx.send(WorkerMsg::Log(line.to_owned()));
                        }
                        for line in String::from_utf8_lossy(&out.stderr).lines() {
                            let _ = tx.send(WorkerMsg::Log(line.to_owned()));
                        }
                        if out.status.success() {
                            Ok(s.elapsed().as_millis() as u64)
                        } else {
                            Err(format!("exit {}", out.status))
                        }
                    };

                let inp_s = input.display().to_string();
                let out_s = output.display().to_string();

                if gates.static_check {
                    let _ = tx.send(WorkerMsg::Stage(0, StageStatus::Running));
                    match run_step(&["check", &inp_s], &tx) {
                        Ok(ms) => {
                            let _ = tx.send(WorkerMsg::Stage(0, StageStatus::Passed(ms)));
                        }
                        Err(e) => {
                            let _ = tx.send(WorkerMsg::Stage(0, StageStatus::Failed(e)));
                            let _ = tx.send(WorkerMsg::Done(None));
                            return;
                        }
                    }
                } else {
                    let _ = tx.send(WorkerMsg::Stage(0, StageStatus::Skipped));
                }

                if gates.run_tests {
                    let _ = tx.send(WorkerMsg::Stage(1, StageStatus::Running));
                    match run_step(&["test", &inp_s], &tx) {
                        Ok(ms) => {
                            let _ = tx.send(WorkerMsg::Stage(1, StageStatus::Passed(ms)));
                        }
                        Err(e) => {
                            let _ = tx.send(WorkerMsg::Stage(1, StageStatus::Failed(e)));
                            let _ = tx.send(WorkerMsg::Done(None));
                            return;
                        }
                    }
                } else {
                    let _ = tx.send(WorkerMsg::Stage(1, StageStatus::Skipped));
                }

                let _ = tx.send(WorkerMsg::Stage(2, StageStatus::Running));
                // How the scripts run stands in the project.
                let args = ["build", &inp_s, "-o", &out_s];
                match run_step(&args, &tx) {
                    Ok(ms) => {
                        let _ = tx.send(WorkerMsg::Stage(2, StageStatus::Passed(ms)));
                        let bytes = std::fs::read(&output).unwrap_or_default();
                        let artifact = BuildArtifact {
                            output_path: out_s,
                            size_bytes: bytes.len() as u64,
                            sha256: crate::modules::sha256_hex(&bytes),
                            elapsed_ms: total_start.elapsed().as_millis() as u64,
                        };
                        let _ = tx.send(WorkerMsg::Done(Some(artifact)));
                    }
                    Err(e) => {
                        let _ = tx.send(WorkerMsg::Stage(2, StageStatus::Failed(e)));
                        let _ = tx.send(WorkerMsg::Done(None));
                    }
                }
            });
    }

    fn hidl_build_sync(&mut self) {
        let Some(id) = self.hidl_build_state.window.map(|window| window.body) else {
            return;
        };
        let runner_label = match std::env::current_exe()
            .ok()
            .and_then(|e| crate::tools::hidl::sibling_of(&e, "hidl"))
        {
            Some(_) => "Slim hidl.exe runner stub detected".to_owned(),
            None => "Self-contained hex-ide.exe runner".to_owned(),
        };
        let snap = BuildCenterSnapshot {
            input_path: self.hidl_build_state.input_path.clone(),
            output_path: self.hidl_build_state.output_path.clone(),
            runner_label,
            scripts: self.script_runs_of_builds(),
            gates: self.hidl_build_state.gates.clone(),
            building: self.hidl_build_state.worker.is_some(),
            stages: self.hidl_build_state.stages.clone(),
            log_lines: self.hidl_build_state.log_lines.clone(),
            artifact: self.hidl_build_state.artifact.clone(),
        };
        if let Some(win) = self.ui.get_mut::<HidlBuildCenterWindow>(id) {
            win.set_snapshot(snap);
        }
        self.hidl_build_state.dirty = false;
    }
}

#[cfg(test)]
mod tests {
    use crate::app::shortcut_tests::{app, with_a_file};

    /// A build builds the plugins of the project as well, so it waits for the yes with and without its tests.
    #[test]
    fn a_build_waits_until_its_folder_is_trusted() {
        let (mut window, folder) = with_a_file("build-trust");
        let project = folder.join("project").join("project.hor");
        std::fs::write(&project, "project {\n    name: \"Built\",\n    entry: Built.Main.main,\n}\n").expect("a project");
        for tests in [true, false] {
            let hex = app(&mut window);
            hex.hidl_build_state.input_path = project.display().to_string();
            hex.hidl_build_state.gates.run_tests = tests;
            hex.tools_state.after_trust = None;
            hex.hidl_build_start();
            assert!(hex.tools_state.after_trust.is_some(), "tests {tests}");
            assert!(hex.hidl_build_state.worker.is_none(), "tests {tests}");
        }
        drop(window);
        let _ = std::fs::remove_dir_all(folder);
    }
}
