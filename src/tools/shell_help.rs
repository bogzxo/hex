//! Starts what the terminal's suggestions ask of programs while somebody types.
//!
//! Nobody has pressed Enter yet, so nothing of the folder may run by it. Git is asked in the way that the rest of Hex
//! asks it, only where the settings of the repository are known. Another program is only asked about a folder that the
//! user trusts, since a project can name the program that answers.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::{Arc, LazyLock, Mutex, Once, PoisonError};

use horizon_terminal::intellisense::help::{RunSpec, SystemToolRunner, ToolRunner, run_tools_with};

static TRUSTED: LazyLock<Mutex<BTreeSet<String>>> = LazyLock::new(Mutex::default);

/// The folders that are trusted now. Asked every frame, so it only writes what is new.
pub fn trust(folders: &BTreeSet<String>) {
    let mut trusted = TRUSTED.lock().unwrap_or_else(PoisonError::into_inner);
    if *trusted != *folders {
        trusted.clone_from(folders);
    }
}

/// Every shell of Hex asks in this way.
pub fn install() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| run_tools_with(Arc::new(Careful::default())));
}

#[derive(Debug, Default)]
struct Careful(SystemToolRunner);

impl ToolRunner for Careful {
    fn exists(&self, tool: &str) -> bool {
        self.0.exists(tool)
    }

    fn run(&self, spec: &RunSpec) -> Option<String> {
        let Some(folder) = spec.folder.as_deref().map(Path::new) else { return self.0.run(spec) };
        if spec.tool == "git" {
            return crate::vcs::ask_git(folder, &spec.arguments, spec.timeout);
        }
        let is_trusted = {
            let trusted = TRUSTED.lock().unwrap_or_else(PoisonError::into_inner);
            super::lifecycle::is_trusted(&trusted, folder)
        };
        if is_trusted { self.0.run(spec) } else { None }
    }

    fn spawn(&self, work: Box<dyn FnOnce() + Send>) -> bool {
        self.0.spawn(work)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::process::Command;
    use std::time::Duration;

    use super::*;
    use crate::tools::lifecycle::ServerPolicy;

    fn ask(tool: &str, arguments: &[&str], folder: &Path) -> Option<String> {
        Careful::default().run(&RunSpec {
            tool: tool.to_owned(),
            arguments: arguments.iter().map(|it| (*it).to_owned()).collect(),
            folder: Some(folder.display().to_string()),
            timeout: Duration::from_secs(20),
            require_success: true,
            combined: false,
            environment: Vec::new(),
        })
    }

    #[test]
    fn typing_a_command_runs_nothing_of_a_folder_that_is_not_trusted() {
        let folder = std::env::temp_dir().join(format!("hex-shell-help-{}", std::process::id()));
        let project = folder.join("project");
        fs::create_dir_all(&project).unwrap();
        let git = |arguments: &[&str]| {
            assert!(Command::new("git").arg("-C").arg(&project).args(arguments).output().unwrap().status.success());
        };
        git(&["init", "-q", "-b", "main"]);
        fs::write(project.join("new.txt"), "new\n").unwrap();
        assert_eq!(ask("git", &["status", "--porcelain"], &project).as_deref().map(str::trim), Some("?? new.txt"));

        // A setting that Hex doesn't know, so it doesn't ask git there.
        git(&["config", "hexs.own", "test"]);
        assert_eq!(ask("git", &["status", "--porcelain"], &project), None);

        assert_eq!(ask("cargo", &["--version"], &project), None);
        let mut policy = ServerPolicy::default();
        policy.set_trust(&folder, true);
        trust(&policy.trusted_folders);
        assert!(ask("cargo", &["--version"], &project).is_some_and(|said| said.starts_with("cargo")));
        assert_eq!(ask("cargo", &["--version"], &std::env::temp_dir()), None);
        policy.set_trust(&project, false);
        trust(&policy.trusted_folders);
        assert_eq!(ask("cargo", &["--version"], &project), None);
        let _ = fs::remove_dir_all(&folder);
    }
}
