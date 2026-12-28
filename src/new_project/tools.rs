//! Whether the program that a language needs is there, and which version.

use std::ffi::OsStr;
use std::path::PathBuf;

use super::table::Tool;
use crate::tools::catalog::{find_version, locate_in_dirs, refreshed_process_path};
use crate::tools::programs;
use crate::tools::python;
use crate::tools::setup_flow::shell_command_for_exe;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    Missing,
    /// It is there, but not the program that builds a project, which has this name.
    Without(String),
    /// With its version, if it said one in time.
    Here(Option<String>),
}

impl Found {
    #[must_use]
    pub fn version(&self) -> Option<&str> {
        if let Self::Here(version) = self { version.as_deref() } else { None }
    }
}

/// Looks for the program and asks for its version, which takes as long as that program does. Not for the thread of the window.
#[must_use]
pub fn look_for(tool: &Tool) -> Found {
    look_in(tool, &refreshed_process_path())
}

/// The same with the folders of a `PATH`.
pub(super) fn look_in(tool: &Tool, path: &OsStr) -> Found {
    let folders: Vec<PathBuf> = std::env::split_paths(path).collect();
    let Some(program) = tool.names().iter().find_map(|name| locate_in_dirs(name, &folders)).filter(|found| programs::is_for_this_run(found)) else {
        return Found::Missing;
    };
    if let Some(builder) = tool.builds_with.as_ref().filter(|name| locate_in_dirs(&name.to_lowercase(), &folders).is_none()) {
        return Found::Without(builder.clone());
    }
    let mut command = shell_command_for_exe(&program, &tool.args);
    command.env("PATH", path);
    match programs::ask(command, programs::VERSION_LIMIT) {
        None => Found::Here(None),
        // Windows has programs called python and python3 that only lead to its store, and rustup has some for tools that it can get.
        Some(said) => find_version(&format!("{}\n{}", said.out, said.err)).map_or(Found::Missing, |version| Found::Here(Some(version))),
    }
}

impl Tool {
    /// What it may be called on this system, the first one before the others.
    #[must_use]
    pub fn names(&self) -> Vec<&str> {
        if self.command == "python" && !cfg!(windows) { python::NAMES_ON_PATH.to_vec() } else { vec![&self.command] }
    }

    /// The version in the length that people say: `21` for clang and `1.92` for Rust.
    #[must_use]
    pub fn short(&self, version: &str) -> String {
        let parts = if self.without.ends_with(".0") { 1 } else { 2 };
        version.split('.').take(parts).collect::<Vec<_>>().join(".")
    }
}
