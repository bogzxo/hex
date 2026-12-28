//! "Configure Tasks" for a folder that has no `tasks.hor` yet. It writes one for the kind of project that the folder has, and asks
//! only where the folder doesn't say it or says more than one. A folder that has one gets that file opened, and nothing is ever
//! written over it.

use std::path::Path;

use horizon_ui::commands::Choice;

use crate::app::dawn_extras::DawnPick;
use crate::tools::TaskManager;
use crate::tools::catalog::ProjectKind;

/// The command that writes the file, with what it is written for behind it.
pub(super) const WRITE: &str = "tasks.write_for:";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TasksOf {
    Cargo,
    DotNet,
    Python,
    Dlang,
    Cpp,
    TypeScript,
    Go,
    Hidl,
}

impl TasksOf {
    const ALL: [Self; 8] = [
        Self::Cargo,
        Self::DotNet,
        Self::Python,
        Self::Dlang,
        Self::Cpp,
        Self::TypeScript,
        Self::Go,
        Self::Hidl,
    ];

    const fn label(self) -> &'static str {
        match self {
            Self::Cargo => "Cargo (Rust)",
            Self::DotNet => ".NET (C#)",
            Self::Python => "Python",
            Self::Dlang => "D (DUB / DMD)",
            Self::Cpp => "C / C++ (Clang / CMake)",
            Self::TypeScript => "TypeScript / Node.js",
            Self::Go => "Go",
            Self::Hidl => "HIDL",
        }
    }

    /// The tasks of it: the name, the command line and the task that runs before.
    fn tasks(self) -> &'static [(&'static str, &'static str, &'static str)] {
        match self {
            Self::Cargo => &[
                ("build", "cargo build", ""),
                ("test", "cargo test", ""),
                ("run", "cargo run", "build"),
            ],
            Self::DotNet => &[
                ("build", "dotnet build", ""),
                ("test", "dotnet test", ""),
                ("run", "dotnet run", "build"),
            ],
            Self::Python if crate::tools::python::program() == "python3" => &[("test", "python3 -m pytest", ""), ("run", "python3 main.py", "")],
            Self::Python => &[("test", "python -m pytest", ""), ("run", "python main.py", "")],
            Self::Dlang => &[("build", "dub build", ""), ("test", "dub test", ""), ("run", "dub run", "build")],
            Self::Cpp => &[
                ("configure", "cmake -B build -DCMAKE_EXPORT_COMPILE_COMMANDS=ON", ""),
                ("build", "cmake --build build", "configure"),
                ("test", "ctest --test-dir build", "build"),
            ],
            Self::TypeScript => &[
                ("build", "npm run build", ""),
                ("test", "npm test", ""),
                ("run", "npm start", ""),
            ],
            Self::Go => &[("build", "go build ./...", ""), ("test", "go test ./...", ""), ("run", "go run .", "build")],
            Self::Hidl => &[("build", "hidl check", ""), ("test", "hidl test", ""), ("run", "hidl run", "")],
        }
    }

    /// What the command names it by.
    fn id(self) -> String {
        format!("{self:?}").to_ascii_lowercase()
    }

    /// Its commands in one line, without what CMake is told to define.
    fn subtitle(self) -> String {
        let commands: Vec<&str> = self.tasks().iter().filter_map(|task| task.1.split(" -D").next()).collect();
        commands.join(", ")
    }

    const fn of(kind: ProjectKind) -> Self {
        match kind {
            ProjectKind::Cargo => Self::Cargo,
            ProjectKind::DotNet => Self::DotNet,
            ProjectKind::Python => Self::Python,
            ProjectKind::NodeTypeScript => Self::TypeScript,
            ProjectKind::CMake => Self::Cpp,
            ProjectKind::Go => Self::Go,
            ProjectKind::Dub => Self::Dlang,
            ProjectKind::Hidl => Self::Hidl,
        }
    }

    /// The text of its `tasks.hor`.
    fn tasks_hor(self) -> String {
        let mut out = String::from(
            "// The tasks of this folder, each a command line that runs in a terminal tab. Run Task in the Run menu picks one.\n\
             // Ctrl+Shift+B runs the one of the group build, and Run Without Debugging the one of the group run.\n\
             // A task waits for the one that depends_on names, and doesn't run if that one fails.\n\n\
             let tasks = {\n",
        );
        for (name, command, before) in self.tasks() {
            out.push_str(&format!("    {name}: {{\n        command: \"{command}\",\n"));
            if matches!(*name, "build" | "test" | "run") {
                out.push_str(&format!("        group: \"{name}\",\n        default: true,\n"));
            }
            if !before.is_empty() {
                out.push_str(&format!("        depends_on: \"{before}\",\n"));
            }
            out.push_str("    },\n");
        }
        out.push_str("};\n");
        out
    }
}

impl super::super::HexApp {
    /// "Configure Tasks": the file with the tasks, which is written first if there is none.
    pub(in crate::app) fn tools_configure_tasks(&mut self) {
        let Some(root) = self.primary_root() else {
            self.set_status("Open a folder first, its tasks are saved in it.", true);
            return;
        };
        if let Some(file) = TaskManager::tasks_file_in(&root) {
            self.queue.push(crate::bridge::AppAction::OpenFileAt { path: file, line: 0, column: 0 });
            return;
        }
        self.tools_refresh_launch_summary();
        let kinds = self.tools_state.project_summary.as_ref().map_or(&[][..], |project| project.project_kinds.as_slice());
        let mut fitting: Vec<_> = kinds.iter().map(|kind| TasksOf::of(*kind)).collect();
        fitting.dedup();
        if let [only] = fitting[..] {
            self.tools_write_tasks(only);
            return;
        }
        let others: Vec<_> = TasksOf::ALL.into_iter().filter(|one| !fitting.contains(one)).collect();
        let mut rows = Vec::with_capacity(TasksOf::ALL.len() + 2);
        for (head, ones) in [("In This Folder", &fitting), (if fitting.is_empty() { "" } else { "Others" }, &others)] {
            if !head.is_empty() && !ones.is_empty() {
                let mut heading = Choice::new("", head);
                heading.header = true;
                rows.push((heading, DawnPick::Nothing));
            }
            for one in ones {
                let mut row = Choice::new("", one.label());
                row.detail = one.subtitle();
                rows.push((row, DawnPick::Run(format!("{WRITE}{}", one.id()))));
            }
        }
        self.dawn_pick("Which tasks shall the file begin with?", rows);
    }

    /// Writes the file for what a row of the list was chosen for.
    pub(super) fn tools_write_tasks_for(&mut self, id: &str) {
        if let Some(one) = TasksOf::ALL.into_iter().find(|one| one.id() == id) {
            self.tools_write_tasks(one);
        }
    }

    fn tools_write_tasks(&mut self, of: TasksOf) {
        let Some(root) = self.primary_root() else {
            self.set_status("Open a folder first, its tasks are saved in it.", true);
            return;
        };
        // It may have come while the list was open.
        if TaskManager::tasks_file_in(&root).is_some() {
            self.tools_configure_tasks();
            return;
        }
        let dir = root.join(".hex");
        let path = dir.join("tasks.hor");
        match std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&path, of.tasks_hor())) {
            Ok(()) => {
                let active = self.editor.active_path().map(Path::to_path_buf);
                let _ = self.tools.refresh_tasks(active.as_deref(), None);
                self.set_status(format!("Made .hex/tasks.hor with the usual tasks for {}", of.label()), false);
                self.queue.push(crate::bridge::AppAction::OpenFileAt { path, line: 0, column: 0 });
            }
            Err(why) => self.set_status(format!(".hex/tasks.hor can't be written. {why}"), true),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::TasksOf;
    use crate::tools::{TaskGroup, TaskManager, parse_tasks_hor};
    use std::path::Path;

    #[test]
    fn the_tasks_of_python_start_the_python_of_this_system() {
        for (name, command, _) in TasksOf::Python.tasks() {
            assert_eq!(command.split(' ').next(), Some(crate::tools::python::program()), "{name}");
        }
    }

    /// The files used to have a form that Hex reads as no tasks at all.
    #[test]
    fn what_is_written_is_read_with_all_its_tasks() {
        let folder = std::env::temp_dir().join(format!("hex-task-files-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a temporary folder");
        for one in TasksOf::ALL {
            let text = one.tasks_hor();
            let file = folder.join("tasks.hor");
            std::fs::write(&file, &text).expect("a file");
            crate::hidl_project::model::play_tests::is_in_order(&file);
            let read = parse_tasks_hor(&text, Path::new("root")).expect("a file that reads");
            let said: Vec<(&str, &str, &str)> = read
                .iter()
                .map(|task| (task.name.as_str(), task.command.as_str(), task.depends_on.as_str()))
                .collect();
            assert_eq!(said, one.tasks(), "{text}");
            for group in [TaskGroup::Build, TaskGroup::Test, TaskGroup::Run] {
                assert!(read.iter().filter(|task| task.group == group && task.is_default).count() <= 1, "{text}");
            }
            for task in &read {
                TaskManager::new().resolve_chain(&read, task).expect("every task it waits for is there");
            }
        }
        std::fs::remove_dir_all(&folder).expect("own folder");
    }
}
