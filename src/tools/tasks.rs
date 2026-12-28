//! Workspace tasks, build/test/run resolution, and lossless `tasks.hor` editing.
//!
//! Mirrors C# `Hex.Core.HexTask`, `Hex.Core.TasksFileText`, and `Hex.Dawn.HexTasks`.
//! Does NOT execute tasks or spawn shells; it resolves chains, builds command lines,
//! tracks run states/exit codes, and offers discovered default tasks for the host.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use crate::tools::catalog::{ProjectKind, ProjectSummary};

/// Default task file name (`tasks.hor` or `.hex/tasks.hor`).
pub const TASKS_FILE: &str = "tasks.hor";

/// Task group controlling shortcuts (`Ctrl+Shift+B` for `build`, `F5` for `run`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TaskGroup {
    Build,
    Test,
    Run,
    Custom(String),
}

impl TaskGroup {
    pub fn from_name(name: &str) -> Self {
        match name.trim().to_ascii_lowercase().as_str() {
            "build" => Self::Build,
            "test" => Self::Test,
            "run" => Self::Run,
            "" => Self::Custom(String::new()),
            other => Self::Custom(other.to_owned()),
        }
    }

    pub fn as_str(&self) -> &str {
        match self {
            Self::Build => "build",
            Self::Test => "test",
            Self::Run => "run",
            Self::Custom(s) => s.as_str(),
        }
    }
}

/// Where a task executes (`panel` terminal tab vs separate `dusk` window).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TaskTerminal {
    #[default]
    Panel,
    Dusk,
}

impl TaskTerminal {
    pub fn from_name(name: &str) -> Self {
        if name.trim().eq_ignore_ascii_case("dusk") {
            Self::Dusk
        } else {
            Self::Panel
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Panel => "panel",
            Self::Dusk => "dusk",
        }
    }
}

/// One workspace task from `tasks.hor` (matching `Hex.Core.HexTask`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HexTask {
    pub name: String,
    pub command: String,
    pub folder: String,
    pub group: TaskGroup,
    pub is_default: bool,
    pub depends_on: String,
    pub terminal: TaskTerminal,
    pub root: PathBuf,
}

impl HexTask {
    /// Absolute working folder (`root/folder`).
    pub fn working_folder(&self) -> PathBuf {
        if self.folder.is_empty() || self.folder == "." {
            self.root.clone()
        } else {
            self.root.join(&self.folder)
        }
    }

    /// Stable terminal tab identifier (matches C# `HexTasks.TabOf`: `"task\n{root}\n{name}"`).
    pub fn tab_id(&self) -> String {
        format!("task\n{}\n{}", self.root.display(), self.name)
    }
}

/// Execution state tracked by the host for a task tab id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskRunState {
    Idle,
    Running,
    Succeeded(i32),
    Failed(i32),
}

/// Resolved execution plan (dependencies first) with a single shell-ready command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskPlan {
    pub root_task: HexTask,
    pub chain: Vec<HexTask>,
    pub tab_id: String,
    pub working_folder: PathBuf,
    pub command_line: String,
}

#[derive(Debug, Clone)]
struct CachedTasksFile {
    modified: Option<SystemTime>,
    tasks: Vec<HexTask>,
}

/// Manages `tasks.hor` discovery, caching, dependency chains, run states, and default suggestions.
#[derive(Debug, Default, Clone)]
pub struct TaskManager {
    cache: HashMap<PathBuf, CachedTasksFile>,
    discovered_files: Vec<(PathBuf, PathBuf)>,
    last_exits: HashMap<String, i32>,
    running_tabs: HashSet<String>,
    last_errors: Vec<String>,
}

impl TaskManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the nearest `tasks.hor` in `root` (`tasks.hor` before `.hex/tasks.hor`).
    pub fn tasks_file_in(root: &Path) -> Option<PathBuf> {
        let plain = root.join(TASKS_FILE);
        if plain.is_file() {
            return Some(plain);
        }
        let hidden = root.join(".hex").join(TASKS_FILE);
        hidden.is_file().then_some(hidden)
    }

    /// Discovers `tasks.hor` files ordered like C# `HexTasks.TasksFiles()`:
    /// active file's folder first, then workspace roots, then saved workspace folder.
    pub fn discover_files(
        &mut self,
        active_file_dir: Option<&Path>,
        workspace_roots: &[PathBuf],
        saved_workspace_dir: Option<&Path>,
    ) -> &[(PathBuf, PathBuf)] {
        let mut files = Vec::new();
        let mut seen = HashSet::new();
        let candidates: Vec<&Path> = active_file_dir
            .into_iter()
            .chain(workspace_roots.iter().map(PathBuf::as_path))
            .chain(saved_workspace_dir)
            .collect();
        for root in candidates {
            let key = root.to_string_lossy().to_ascii_lowercase();
            if seen.insert(key)
                && let Some(file) = Self::tasks_file_in(root)
            {
                files.push((file, root.to_path_buf()));
            }
        }
        self.discovered_files = files;
        &self.discovered_files
    }

    /// Loads and caches all tasks from discovered `tasks.hor` files (re-reads only when modified).
    pub fn tasks(&mut self) -> Vec<HexTask> {
        self.last_errors.clear();
        let files = self.discovered_files.clone();
        let mut all = Vec::new();
        for (file, root) in files {
            all.extend(self.read_file(&file, &root));
        }
        all
    }

    /// Reads tasks from one specific `tasks.hor` file with mtime caching.
    pub fn read_file(&mut self, file: &Path, root: &Path) -> Vec<HexTask> {
        let modified = std::fs::metadata(file)
            .and_then(|m| m.modified())
            .ok();
        if let Some(entry) = self.cache.get(file)
            && entry.modified == modified
        {
            return entry.tasks.clone();
        }
        let tasks = match std::fs::read_to_string(file) {
            Ok(text) => match parse_tasks_hor(&text, root) {
                Ok(parsed) => parsed,
                Err(err) => {
                    self.last_errors
                        .push(format!("{}: {err}", file.display()));
                    Vec::new()
                }
            },
            Err(err) => {
                self.last_errors
                    .push(format!("{}: {err}", file.display()));
                Vec::new()
            }
        };
        self.cache.insert(
            file.to_path_buf(),
            CachedTasksFile {
                modified,
                tasks: tasks.clone(),
            },
        );
        tasks
    }

    pub fn last_errors(&self) -> &[String] {
        &self.last_errors
    }

    /// Invalidates cached task file reads (e.g. after saving `tasks.hor`).
    pub fn invalidate(&mut self, file: &Path) {
        self.cache.remove(file);
    }

    /// Returns the default task for `group` (explicit `default: true` first, else first in group).
    pub fn default_task(&mut self, group: &TaskGroup) -> Option<HexTask> {
        let tasks = self.tasks();
        tasks
            .iter()
            .find(|t| t.is_default && &t.group == group)
            .or_else(|| tasks.iter().find(|t| &t.group == group))
            .cloned()
    }

    /// Resolves `task` and its `depends_on` chain in execution order, rejecting cycles.
    pub fn resolve_chain(&self, all_tasks: &[HexTask], task: &HexTask) -> Result<Vec<HexTask>, String> {
        let mut chain = Vec::new();
        let mut visiting = HashSet::new();
        let mut visited = HashSet::new();
        visit_task(all_tasks, task, &mut visiting, &mut visited, &mut chain)?;
        Ok(chain)
    }

    /// Builds a host-executable [`TaskPlan`] (never executes it).
    /// `powershell` selects `; if ($LASTEXITCODE -eq 0) { ... }` vs POSIX `&&`.
    pub fn build_plan(
        &self,
        all_tasks: &[HexTask],
        task: &HexTask,
        powershell: bool,
    ) -> Result<TaskPlan, String> {
        let chain = self.resolve_chain(all_tasks, task)?;
        let command_line = chain_command_line(&chain, powershell);
        Ok(TaskPlan {
            tab_id: task.tab_id(),
            working_folder: task.working_folder(),
            root_task: task.clone(),
            chain,
            command_line,
        })
    }

    /// Suggests standard build/test/run tasks from a discovered project when no `tasks.hor` exists.
    pub fn suggest_tasks(summary: &ProjectSummary) -> Vec<HexTask> {
        let mut suggested = Vec::new();
        if summary.project_kinds.contains(&ProjectKind::Cargo) {
            suggested.push(HexTask {
                name: "build".into(),
                command: "cargo build".into(),
                folder: ".".into(),
                group: TaskGroup::Build,
                is_default: true,
                depends_on: String::new(),
                terminal: TaskTerminal::Panel,
                root: summary.root.clone(),
            });
            suggested.push(HexTask {
                name: "test".into(),
                command: "cargo test".into(),
                folder: ".".into(),
                group: TaskGroup::Test,
                is_default: true,
                depends_on: String::new(),
                terminal: TaskTerminal::Panel,
                root: summary.root.clone(),
            });
            suggested.push(HexTask {
                name: "run".into(),
                command: "cargo run".into(),
                folder: ".".into(),
                group: TaskGroup::Run,
                is_default: true,
                depends_on: "build".into(),
                terminal: TaskTerminal::Panel,
                root: summary.root.clone(),
            });
        } else if summary.project_kinds.contains(&ProjectKind::DotNet) {
            let target = summary
                .selected_solution
                .as_ref()
                .or_else(|| summary.dotnet_projects.first())
                .and_then(|p| p.strip_prefix(&summary.root).ok())
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .unwrap_or_default();
            let suffix = if target.is_empty() {
                String::new()
            } else {
                format!(" {target}")
            };
            suggested.push(HexTask {
                name: "build".into(),
                command: format!("dotnet build{suffix}"),
                folder: ".".into(),
                group: TaskGroup::Build,
                is_default: true,
                depends_on: String::new(),
                terminal: TaskTerminal::Panel,
                root: summary.root.clone(),
            });
            suggested.push(HexTask {
                name: "test".into(),
                command: format!("dotnet test{suffix}"),
                folder: ".".into(),
                group: TaskGroup::Test,
                is_default: true,
                depends_on: String::new(),
                terminal: TaskTerminal::Panel,
                root: summary.root.clone(),
            });
        } else if summary.project_kinds.contains(&ProjectKind::CMake) {
            suggested.push(HexTask {
                name: "build".into(),
                command: "cmake --build build".into(),
                folder: ".".into(),
                group: TaskGroup::Build,
                is_default: true,
                depends_on: String::new(),
                terminal: TaskTerminal::Panel,
                root: summary.root.clone(),
            });
        } else if summary.project_kinds.contains(&ProjectKind::Go) {
            suggested.push(HexTask {
                name: "build".into(),
                command: "go build ./...".into(),
                folder: ".".into(),
                group: TaskGroup::Build,
                is_default: true,
                depends_on: String::new(),
                terminal: TaskTerminal::Panel,
                root: summary.root.clone(),
            });
            suggested.push(HexTask {
                name: "test".into(),
                command: "go test ./...".into(),
                folder: ".".into(),
                group: TaskGroup::Test,
                is_default: true,
                depends_on: String::new(),
                terminal: TaskTerminal::Panel,
                root: summary.root.clone(),
            });
        }
        suggested
    }

    pub fn record_start(&mut self, tab_id: impl Into<String>) {
        let id = tab_id.into();
        self.last_exits.remove(&id);
        self.running_tabs.insert(id);
    }

    pub fn record_exit(&mut self, tab_id: impl Into<String>, exit_code: i32) {
        let id = tab_id.into();
        self.running_tabs.remove(&id);
        self.last_exits.insert(id, exit_code);
    }

    pub fn last_exit(&self, tab_id: &str) -> Option<i32> {
        self.last_exits.get(tab_id).copied()
    }

    pub fn run_state(&self, tab_id: &str) -> TaskRunState {
        if self.running_tabs.contains(tab_id) {
            return TaskRunState::Running;
        }
        match self.last_exits.get(tab_id).copied() {
            Some(0) => TaskRunState::Succeeded(0),
            Some(code) => TaskRunState::Failed(code),
            None => TaskRunState::Idle,
        }
    }

    pub fn any_running(&self) -> bool {
        !self.running_tabs.is_empty()
    }
}

fn visit_task(
    all: &[HexTask],
    current: &HexTask,
    visiting: &mut HashSet<String>,
    visited: &mut HashSet<String>,
    out: &mut Vec<HexTask>,
) -> Result<(), String> {
    let key = current.tab_id();
    if visited.contains(&key) {
        return Ok(());
    }
    if !visiting.insert(key.clone()) {
        return Err(format!("cyclic task dependency involving '{}'", current.name));
    }
    if !current.depends_on.is_empty() {
        let dep = all
            .iter()
            .find(|t| t.root == current.root && t.name == current.depends_on)
            .or_else(|| all.iter().find(|t| t.name == current.depends_on));
        if let Some(dep_task) = dep {
            visit_task(all, dep_task, visiting, visited, out)?;
        } else {
            return Err(format!(
                "task '{}' depends on unknown task '{}'",
                current.name, current.depends_on
            ));
        }
    }
    visiting.remove(&key);
    visited.insert(key);
    out.push(current.clone());
    Ok(())
}

/// Joins a resolved task chain into a single shell command line without executing it.
pub fn chain_command_line(chain: &[HexTask], powershell: bool) -> String {
    if chain.is_empty() {
        return String::new();
    }
    if powershell {
        let mut expr = chain[0].command.trim().to_owned();
        for step in &chain[1..] {
            let cmd = step.command.trim();
            expr = format!("{expr}; if ($?) {{ {cmd} }}");
        }
        expr
    } else {
        chain
            .iter()
            .map(|t| t.command.trim())
            .collect::<Vec<_>>()
            .join(" && ")
    }
}

/// Parses `let tasks = { ... };` / `const tasks = { ... };` from a `tasks.hor` file
/// without executing arbitrary code.
pub fn parse_tasks_hor(code: &str, root: &Path) -> Result<Vec<HexTask>, String> {
    let Some((start, end)) = tasks_file_span(code, "tasks") else {
        return Ok(Vec::new());
    };
    let slice = &code[start..end];
    let Some(open) = slice.find('{') else {
        return Err("expected '{' in tasks declaration".to_owned());
    };
    let Some(close) = slice.rfind('}') else {
        return Err("expected '}' in tasks declaration".to_owned());
    };
    if close <= open {
        return Err("malformed tasks object".to_owned());
    }
    let body = &slice[open + 1..close];
    let mut tasks = Vec::new();
    for (name, obj_body) in split_object_entries(body) {
        let Some(inner_open) = obj_body.find('{') else {
            continue;
        };
        let Some(inner_close) = obj_body.rfind('}') else {
            continue;
        };
        let mut task = HexTask {
            name,
            command: String::new(),
            folder: ".".to_owned(),
            group: TaskGroup::Custom(String::new()),
            is_default: false,
            depends_on: String::new(),
            terminal: TaskTerminal::Panel,
            root: root.to_path_buf(),
        };
        for (k, v) in split_object_entries(&obj_body[inner_open + 1..inner_close]) {
            let val = v.trim().trim_end_matches(',').trim();
            match k.as_str() {
                "command" => task.command = unquote(val),
                "folder" => task.folder = unquote(val),
                "group" => task.group = TaskGroup::from_name(&unquote(val)),
                "default" => task.is_default = val.eq_ignore_ascii_case("true"),
                "depends_on" | "dependsOn" => task.depends_on = unquote(val),
                "terminal" => task.terminal = TaskTerminal::from_name(&unquote(val)),
                _ => {}
            }
        }
        if !task.command.is_empty() {
            tasks.push(task);
        }
    }
    Ok(tasks)
}

/// Port of `Hex.Core.TasksFileText.Span`: finds byte range `(start, end)` of top-level
/// `let <name> = ...` or `const <name> = ...`, ignoring comments and strings.
pub fn tasks_file_span(code: &str, name: &str) -> Option<(usize, usize)> {
    let bytes = code.as_bytes();
    let mut depth: i32 = 0;
    let mut i = 0;
    while i < bytes.len() {
        if skip_non_code(bytes, &mut i) {
            continue;
        }
        match bytes[i] {
            b'{' | b'[' | b'(' => depth += 1,
            b'}' | b']' | b')' => depth -= 1,
            _ if depth == 0 && (word_at(bytes, i, b"let") || word_at(bytes, i, b"const")) => {
                let kw_len = if bytes[i] == b'l' { 3 } else { 5 };
                let after = i + kw_len;
                let mut at = after;
                while at < bytes.len() && bytes[at].is_ascii_whitespace() {
                    at += 1;
                }
                if at > after && word_at(bytes, at, name.as_bytes()) {
                    let end = declaration_end(bytes, at + name.len());
                    return Some((i, end));
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// Port of `Hex.Core.TasksFileText.Replace`: replaces a top-level declaration in place,
/// preserving surrounding comments and automations, or appends it when absent.
pub fn tasks_file_replace(code: &str, name: &str, declaration: &str) -> String {
    let decl = declaration.trim();
    if let Some((start, end)) = tasks_file_span(code, name) {
        let mut out = String::with_capacity(code.len() - (end - start) + decl.len());
        out.push_str(&code[..start]);
        out.push_str(decl);
        out.push_str(&code[end..]);
        out
    } else {
        let trimmed = code.trim_end();
        if trimmed.is_empty() {
            format!("{decl}\n")
        } else {
            format!("{trimmed}\n\n{decl}\n")
        }
    }
}

fn declaration_end(bytes: &[u8], from: usize) -> usize {
    let mut depth: i32 = 0;
    let mut opened = false;
    let mut equals = false;
    let mut value = false;
    let mut i = from;
    while i < bytes.len() {
        if skip_non_code(bytes, &mut i) {
            value |= equals;
            continue;
        }
        let b = bytes[i];
        if equals && !b.is_ascii_whitespace() {
            value = true;
        }
        if b == b'=' && !equals {
            equals = true;
            i += 1;
            continue;
        }
        match b {
            b'{' | b'[' | b'(' => {
                depth += 1;
                opened = true;
            }
            b'}' | b']' | b')' => {
                depth -= 1;
                if depth == 0 && opened {
                    return consume_semicolon(bytes, i + 1);
                }
            }
            b';' if depth == 0 => return i + 1,
            b'\n' if depth == 0 && !opened && value => return i,
            _ => {}
        }
        i += 1;
    }
    bytes.len()
}

fn consume_semicolon(bytes: &[u8], at: usize) -> usize {
    let mut i = at;
    while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\t') {
        i += 1;
    }
    if i < bytes.len() && bytes[i] == b';' {
        i + 1
    } else {
        at
    }
}

fn skip_non_code(bytes: &[u8], i: &mut usize) -> bool {
    let p = *i;
    if p + 1 < bytes.len() && bytes[p] == b'/' && bytes[p + 1] == b'/' {
        let mut end = p + 2;
        while end < bytes.len() && bytes[end] != b'\n' {
            end += 1;
        }
        *i = end;
        return true;
    }
    if p + 1 < bytes.len() && bytes[p] == b'/' && bytes[p + 1] == b'*' {
        let mut end = p + 2;
        while end + 1 < bytes.len() && !(bytes[end] == b'*' && bytes[end + 1] == b'/') {
            end += 1;
        }
        *i = (end + 2).min(bytes.len());
        return true;
    }
    if bytes[p] == b'"' || bytes[p] == b'`' {
        let quote = bytes[p];
        let mut at = p + 1;
        while at < bytes.len() && bytes[at] != quote {
            at += if bytes[at] == b'\\' { 2 } else { 1 };
        }
        *i = (at + 1).min(bytes.len());
        return true;
    }
    false
}

fn word_at(bytes: &[u8], at: usize, word: &[u8]) -> bool {
    if at + word.len() > bytes.len() || &bytes[at..at + word.len()] != word {
        return false;
    }
    let left_ok = at == 0 || !is_ident(bytes[at - 1]);
    let right_ok = at + word.len() >= bytes.len() || !is_ident(bytes[at + word.len()]);
    left_ok && right_ok
}

fn is_ident(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn split_object_entries(body: &str) -> Vec<(String, String)> {
    let bytes = body.as_bytes();
    let mut entries = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b',') {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let key_start = i;
        // A name with a space in it stands in quotes.
        let key = if skip_non_code(bytes, &mut i) {
            if bytes[key_start] != b'"' {
                continue;
            }
            unquote(&body[key_start..i])
        } else {
            while i < bytes.len() && is_ident(bytes[i]) {
                i += 1;
            }
            if i == key_start {
                i += 1;
                continue;
            }
            body[key_start..i].to_owned()
        };
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b':' {
            continue;
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let val_start = i;
        let mut depth: i32 = 0;
        while i < bytes.len() {
            if skip_non_code(bytes, &mut i) {
                continue;
            }
            match bytes[i] {
                b'{' | b'[' | b'(' => depth += 1,
                b'}' | b']' | b')' => {
                    if depth == 0 {
                        break;
                    }
                    depth -= 1;
                }
                b',' if depth == 0 => break,
                _ => {}
            }
            i += 1;
        }
        entries.push((key, body[val_start..i].trim().to_owned()));
    }
    entries
}

fn unquote(s: &str) -> String {
    let trimmed = s.trim();
    if trimmed.len() >= 2
        && ((trimmed.starts_with('"') && trimmed.ends_with('"'))
            || (trimmed.starts_with('`') && trimmed.ends_with('`')))
    {
        let inner = &trimmed[1..trimmed.len() - 1];
        inner
            .replace("\\\"", "\"")
            .replace("\\\\", "\\")
            .replace("\\n", "\n")
            .replace("\\t", "\t")
    } else {
        trimmed.to_owned()
    }
}
