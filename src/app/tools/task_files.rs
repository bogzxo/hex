//! "Configure Tasks" for a folder that has no `tasks.hor` yet. It writes one with the commands that the projects of the folder have.
//! A folder that has one gets that file opened, and nothing is ever written over it.

use std::path::Path;

use crate::tools::TaskManager;
use crate::tools::project_commands::{Programs, detected, tasks_file};

impl super::super::HexApp {
    /// "Configure Tasks": the file with the tasks, which is written first if there is none.
    pub(in crate::app) fn tools_configure_tasks(&mut self) {
        let Some(root) = self.primary_root() else {
            self.set_status("Open a folder first. Tasks are stored in the folder.", true);
            return;
        };
        if let Some(file) = TaskManager::tasks_file_in(&root) {
            self.queue.push(crate::bridge::AppAction::OpenFileAt { path: file, line: 0, column: 0 });
            return;
        }
        self.tools_refresh_launch_summary();
        // The file goes to other machines too, so nothing in it says where a program lies on this one.
        let tasks = self.tools_state.project_summary.as_ref().map(|summary| detected(summary, &Programs::by_name())).unwrap_or_default();
        let dir = root.join(".hex");
        let path = dir.join("tasks.hor");
        match std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&path, tasks_file(&tasks))) {
            Ok(()) => {
                let active = self.editor.active_path().map(Path::to_path_buf);
                let _ = self.tools.refresh_tasks(active.as_deref(), None);
                let what = match tasks.len() {
                    0 => "an example. No project detected in this folder.".to_owned(),
                    count => format!("{} detected in this folder", crate::words::counted(count, "task")),
                };
                self.set_status(format!("Created .hex/tasks.hor with {what}"), false);
                self.queue.push(crate::bridge::AppAction::OpenFileAt { path, line: 0, column: 0 });
            }
            Err(why) => self.set_status(format!("Can't write .hex/tasks.hor. {why}"), true),
        }
    }
}
