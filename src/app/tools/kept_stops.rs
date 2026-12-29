//! Keeps the breakpoints, the watches, what else the debugger stops at and what F5 starts for each project in a file of Hex's own,
//! so that they are there when the project is opened again.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use horizon_ui::editor::CodeEditor;

use crate::editor::EditorTab;
use crate::settings::backup_key_of;
use crate::tools::debug::KeptStops;

/// How long after the last change they are written.
const WRITTEN_AFTER: Duration = Duration::from_secs(1);

#[derive(Debug, Default)]
pub(in crate::app) struct StopsState {
    /// The project that those in the debugger are of.
    project: Option<PathBuf>,
    /// They were looked for on the disk, so that what is there now may take their place.
    looked: bool,
    due: Option<Instant>,
}

impl crate::app::HexApp {
    /// The file they are in for the project, which is any window's with that project.
    fn stops_file(&self, project: Option<&Path>) -> Option<PathBuf> {
        let folder = self.session_state.terminal_file.as_ref()?.parent()?.join("breakpoints");
        Some(folder.join(format!("{}.json", backup_key_of(project, "none"))))
    }

    /// Puts those of `project` in the place of the last project's, which are written before.
    pub(super) fn stops_of_project(&mut self, project: Option<&Path>) {
        let state = &self.tools_state.stops;
        if state.looked && state.project.as_deref() == project {
            return;
        }
        let looked = state.looked;
        if looked {
            self.stops_write();
        }
        let Some(file) = self.stops_file(project) else {
            return;
        };
        self.tools_state.stops =
            StopsState { project: project.map(Path::to_owned), looked: true, due: None };
        let text = self.session_state.storage.as_ref().and_then(|storage| storage.read(&file).ok());
        let kept = text.and_then(|text| KeptStops::read(&text));
        // What was set before the first look stays when nothing is kept.
        if let Some(mut kept) = kept.or_else(|| looked.then(KeptStops::default)) {
            self.tools.select_launch(kept.launch.take());
            self.tools.take_launch_arguments(std::mem::take(&mut kept.arguments));
            self.tools.debug.take_kept_stops(kept);
        }
        self.tools_state.last_gutter_path = None;
        self.tools_state.debug_panel_dirty = true;
    }

    /// Writes them when they are due. How long until they are.
    pub(in crate::app) fn stops_tick(&mut self, now: Instant) -> Option<Duration> {
        // Hex was started without a project.
        if !self.tools_state.stops.looked {
            let project = self.primary_root();
            self.stops_of_project(project.as_deref());
        }
        if self.tools.debug.take_stops_changed() {
            self.tools_state.stops.due = Some(now + WRITTEN_AFTER);
        }
        let due = self.tools_state.stops.due?;
        if due > now {
            return Some(due - now);
        }
        self.stops_write_now();
        None
    }

    /// Writes them if anything changed, at the end of Hex and before another project is opened.
    pub(in crate::app) fn stops_write(&mut self) {
        if self.tools.debug.take_stops_changed() || self.tools_state.stops.due.is_some() {
            self.stops_write_now();
        }
    }

    /// What F5 starts or its arguments were chosen, which is kept with them.
    pub(super) fn stops_note_launch(&mut self) {
        self.tools_state.stops.due = Some(Instant::now() + WRITTEN_AFTER);
    }

    fn stops_write_now(&mut self) {
        self.tools_state.stops.due = None;
        let project = self.tools_state.stops.project.clone();
        let (Some(storage), Some(file)) =
            (self.session_state.storage.clone(), self.stops_file(project.as_deref()))
        else {
            return;
        };
        let mut kept = self.tools.debug.kept_stops();
        kept.launch = self.tools.selected_launch().map(str::to_owned);
        kept.arguments.clone_from(self.tools.launch_arguments());
        let text = kept.write();
        if let Err(err) = storage.write(&file, &text) {
            self.log_output(format!("[session] can't save the breakpoints: {err}"));
        }
    }

    /// Moves the breakpoints of the file in front along with what was typed in it since the last frame.
    pub(super) fn stops_follow_typing(&mut self) {
        // A comparison has the path of the file as well, but an empty text in the editor behind it.
        let of_file = self.editor.active_tab().filter(|tab| !tab.is_diff() && !tab.is_placeholder());
        let Some(path) = of_file.and_then(EditorTab::path) else {
            return;
        };
        if self.tools.debug.file_breakpoints(path).is_empty() {
            return;
        }
        let path = path.to_owned();
        // What ran before in this frame may have taken the text out of the editor.
        self.mount_active_editor();
        if self.with_mounted_editor(|_| ()).is_none() {
            return;
        }
        let debug = &mut self.tools.debug;
        let host = self.workbench_host.zip(self.editor_slot);
        let moved = host.is_some_and(|(host, slot)| {
            let wb = self.ui.get_mut::<crate::dock::DockWorkbenchHost>(host);
            let code = wb.and_then(|wb| wb.ensure_center_ui().get_mut::<CodeEditor>(slot));
            code.is_some_and(|code| debug.breakpoints_follow(&path, code.document()))
        });
        if moved {
            self.tools_state.last_gutter_path = None;
            self.tools_state.debug_panel_dirty = true;
        }
    }
}
