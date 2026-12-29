//! The tasks somebody can choose from: those of the `tasks.hor` of the workspace and the suggested ones, by group (Build, Test, Run
//! and Watch), each with how it last ended. The list for everything shows them, and the chosen one comes back as the command
//! `tasks.run:<tab id>`, which [`task_for_run_command`] reads.

use crate::tools::tasks::{HexTask, TaskGroup, TaskManager, TaskRunState};

/// The prefix of the command a picked task is run with.
pub const RUN_COMMAND_PREFIX: &str = "tasks.run:";

/// Which section of the picker a task is listed under.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PickerGroup {
    Build,
    Test,
    Run,
    /// Rebuilds or reruns when files change (`dotnet watch`, `cargo watch`, `--watch`).
    Watch,
    Other,
}

impl PickerGroup {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Build => "Build",
            Self::Test => "Test",
            Self::Run => "Run",
            Self::Watch => "Watch",
            Self::Other => "Other",
        }
    }

    /// The group a task is listed under: a `watch` group, or a command that watches, is Watch
    /// whatever its group says.
    pub fn of(task: &HexTask) -> Self {
        if is_watch(task) {
            return Self::Watch;
        }
        match &task.group {
            TaskGroup::Build => Self::Build,
            TaskGroup::Test => Self::Test,
            TaskGroup::Run => Self::Run,
            TaskGroup::Custom(_) => Self::Other,
        }
    }
}

/// Whether a task keeps running and reacts to file changes.
pub fn is_watch(task: &HexTask) -> bool {
    if task.group.as_str().eq_ignore_ascii_case("watch") {
        return true;
    }
    let command = task.command.to_ascii_lowercase();
    command.split_whitespace().any(|word| {
        matches!(word, "watch" | "--watch" | "-w" | "--watch-all" | "serve" | "--serve")
            || word.starts_with("--watch=")
    }) || task.name.to_ascii_lowercase().contains("watch")
}

/// One listed task with how it last ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskEntry {
    pub task: HexTask,
    pub group: PickerGroup,
    pub state: TaskRunState,
}

impl TaskEntry {
    /// `tasks` by group, in each the default one first and then by name, with the run state `manager` knows for them.
    pub fn listed(tasks: Vec<HexTask>, manager: &TaskManager) -> Vec<Self> {
        let entry = |task: HexTask| Self { group: PickerGroup::of(&task), state: manager.run_state(&task.tab_id()), task };
        let mut entries: Vec<_> = tasks.into_iter().map(entry).collect();
        entries.sort_by_cached_key(|entry| (entry.group, !entry.task.is_default, entry.task.name.to_lowercase()));
        entries
    }

    /// What stands behind the name: how it last ended, whether it is the default one, its command and its folder.
    pub fn detail(&self) -> String {
        let state = match self.state {
            TaskRunState::Idle => String::new(),
            TaskRunState::Running => "running".to_owned(),
            TaskRunState::Succeeded(_) => "succeeded".to_owned(),
            TaskRunState::Failed(code) => format!("failed with exit code {code}"),
        };
        let folder = match self.task.folder.as_str() {
            "" | "." => String::new(),
            folder => format!("in {folder}"),
        };
        let default = if self.task.is_default { "default" } else { "" };
        let parts = [state.as_str(), default, &self.task.command, &folder];
        parts.into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join("  ")
    }

    pub const fn icon(&self) -> &'static str {
        match self.state {
            TaskRunState::Idle => "play",
            TaskRunState::Running => "sync",
            TaskRunState::Succeeded(_) => "check",
            TaskRunState::Failed(_) => "error",
        }
    }

    /// The command that runs it.
    pub fn run_command(&self) -> String {
        format!("{RUN_COMMAND_PREFIX}{}", self.task.tab_id())
    }
}

/// The task a `tasks.run:<tab id>` command names.
pub fn task_for_run_command<'a>(command: &str, tasks: &'a [HexTask]) -> Option<&'a HexTask> {
    let tab_id = command.strip_prefix(RUN_COMMAND_PREFIX)?;
    tasks.iter().find(|t| t.tab_id() == tab_id).or_else(|| {
        // a bare name, as typed in a keybinding or the command palette
        tasks.iter().find(|t| t.name == tab_id)
    })
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::tools::tasks::TaskTerminal;

    fn task(name: &str, command: &str, group: TaskGroup, is_default: bool) -> HexTask {
        HexTask {
            name: name.to_owned(),
            command: command.to_owned(),
            folder: String::new(),
            group,
            is_default,
            depends_on: String::new(),
            terminal: TaskTerminal::Panel,
            root: PathBuf::from("."),
        }
    }

    #[test]
    fn a_watching_command_is_listed_under_watch() {
        let t = task("dev", "dotnet watch run", TaskGroup::Run, false);
        assert_eq!(PickerGroup::of(&t), PickerGroup::Watch);
        let t = task("go", "cargo run", TaskGroup::Run, false);
        assert_eq!(PickerGroup::of(&t), PickerGroup::Run);
    }

    #[test]
    fn tasks_are_listed_by_group_with_the_default_one_first() {
        let mut tools = task("tools", "cargo doc", TaskGroup::Build, false);
        tools.folder = "tools".to_owned();
        let tasks = vec![
            task("watch tests", "cargo watch -x test", TaskGroup::Custom("watch".into()), false),
            tools,
            task("test", "cargo test", TaskGroup::Test, false),
            task("whole", "cargo check", TaskGroup::Build, true),
        ];
        let mut listed = TaskEntry::listed(tasks.clone(), &TaskManager::default());
        let names: Vec<_> = listed.iter().map(|entry| (entry.group.label(), &*entry.task.name)).collect();
        assert_eq!(names, [("Build", "whole"), ("Build", "tools"), ("Test", "test"), ("Watch", "watch tests")]);
        let details: Vec<_> = listed.iter().map(TaskEntry::detail).collect();
        assert_eq!(details, ["default  cargo check", "cargo doc  in tools", "cargo test", "cargo watch -x test"]);
        listed[2].state = TaskRunState::Failed(101);
        assert_eq!((listed[2].detail().as_str(), listed[2].icon()), ("failed with exit code 101  cargo test", "error"));
        for entry in &listed {
            assert_eq!(task_for_run_command(&entry.run_command(), &tasks), Some(&entry.task));
        }
    }
}
