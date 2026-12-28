//! Three-stage guided toolchain & language server setup planner (port of C# `HexServerSetup.cs`).
//!
//! Pure planning functions (`steps_for`, `runnable_in_order`, `detect_project_facts`) perform no
//! spawning or network I/O. Background probing (`SetupProbe`) and sequential installation
//! (`SetupRunner`) execute off-thread without a console window on Windows and stream output lines
//! over an `mpsc::Receiver` so the UI thread never blocks.

use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;

use crate::tools::catalog::{
    LanguageServerSpec, ServerCatalog, ToolRequirement, find_version, is_newer_version,
    locate_in_dirs, refreshed_process_path,
};
use crate::tools::lifecycle::ServerPolicy;
use crate::tools::programs::{self, Real};

/// Stage of a setup step in the dependency pipeline: `Environment -> Server -> Project`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SetupStepKind {
    Environment,
    Server,
    Project,
}

impl SetupStepKind {
    pub const fn stage_label(self) -> &'static str {
        match self {
            Self::Environment => "1. Environment",
            Self::Server => "2. Language Server",
            Self::Project => "3. Project Readiness",
        }
    }
}

/// Visual and execution state of a setup step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SetupState {
    Checking,
    Ready,
    Needed,
    Optional,
    Outdated,
    Running,
    Queued,
    Failed,
    Blocked,
    Manual,
}

impl SetupState {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Checking => "Checking",
            Self::Ready => "Ready",
            Self::Needed => "Needed",
            Self::Optional => "Optional",
            Self::Outdated => "Outdated",
            Self::Running => "Running",
            Self::Queued => "Queued",
            Self::Failed => "Failed",
            Self::Blocked => "Blocked",
            Self::Manual => "Manual",
        }
    }

    pub const fn is_problem(self) -> bool {
        matches!(
            self,
            Self::Needed | Self::Outdated | Self::Failed | Self::Blocked | Self::Manual
        )
    }

    pub const fn is_runnable(self) -> bool {
        matches!(self, Self::Needed | Self::Outdated | Self::Failed)
    }
}

/// Discovered binary & version metadata for a prerequisite tool or language server.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SetupFound {
    pub id: String,
    pub path: Option<PathBuf>,
    pub version: Option<String>,
    pub latest_version: Option<String>,
    pub probe_done: bool,
}

/// One workspace project readiness finding produced by [`detect_project_facts`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectFact {
    pub key: String,
    pub title: String,
    pub detail: String,
    pub ok: bool,
    pub command: Option<String>,
    pub cwd: Option<PathBuf>,
}

/// One actionable step in the 3-stage setup pipeline for a language server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetupStep {
    pub id: String,
    pub kind: SetupStepKind,
    pub title: String,
    pub detail: String,
    pub state: SetupState,
    pub version: Option<String>,
    pub path: Option<PathBuf>,
    pub command: Option<String>,
    pub url: Option<String>,
    pub cwd: Option<PathBuf>,
    pub blocked_by: Option<String>,
}

/// Events emitted by background version/path probes.
#[derive(Debug, Clone)]
pub struct SetupProbeResult {
    pub tools: HashMap<String, SetupFound>,
    pub servers: HashMap<String, SetupFound>,
    pub project_facts: HashMap<String, Vec<ProjectFact>>,
}

/// Events streamed by the sequential background installer.
#[derive(Debug, Clone)]
pub enum SetupRunnerEvent {
    Started {
        step_id: String,
        title: String,
        command: String,
    },
    Output {
        step_id: String,
        line: String,
        is_stderr: bool,
    },
    Finished {
        step_id: String,
        ok: bool,
        exit_code: Option<i32>,
    },
    AllDone,
}

/// One queued install/restore command for [`SetupRunner`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetupRunItem {
    pub step_id: String,
    pub title: String,
    pub command: String,
    pub cwd: Option<PathBuf>,
}

/// Builds the full 3-stage setup plan (`Environment -> Server -> Project`) for `spec`.
pub fn steps_for(
    spec: &LanguageServerSpec,
    catalog: &ServerCatalog,
    tools_found: &HashMap<String, SetupFound>,
    servers_found: &HashMap<String, SetupFound>,
    project_facts: &[ProjectFact],
    running_step: Option<&str>,
    queued_steps: &[String],
    failed_steps: &HashMap<String, String>,
) -> Vec<SetupStep> {
    let mut steps = Vec::new();
    let mut env_blocker: Option<String> = None;

    // Stage 1: Required prerequisite tools (recursive `needs` flattened first).
    let mut ordered_req: Vec<&ToolRequirement> = Vec::new();
    for tool_id in &spec.tools {
        collect_tool_deps(tool_id, catalog, &mut ordered_req);
    }

    for req in ordered_req {
        let found = tools_found.get(&req.id);
        let version = found.and_then(|f| f.version.clone());
        let path = found.and_then(|f| f.path.clone());
        let is_installed = path.is_some();
        let meets_min = match (&version, &req.min_version) {
            (Some(v), Some(min)) => !is_newer_version(min, v),
            (Some(_), None) => true,
            (None, Some(_)) => !is_installed,
            (None, None) => true,
        };

        let mut state = if running_step == Some(req.id.as_str()) {
            SetupState::Running
        } else if queued_steps.iter().any(|q| q == &req.id) {
            SetupState::Queued
        } else if failed_steps.contains_key(&req.id) {
            SetupState::Failed
        } else if found.is_none_or(|f| !f.probe_done) {
            SetupState::Checking
        } else if is_installed && meets_min {
            SetupState::Ready
        } else if is_installed {
            SetupState::Outdated
        } else if req.install_command.is_some() {
            SetupState::Needed
        } else {
            SetupState::Manual
        };

        let blocked_by = if !matches!(
            state,
            SetupState::Ready | SetupState::Running | SetupState::Queued
        ) {
            req.needs.iter().find_map(|dep| {
                let dep_ok = tools_found
                    .get(dep)
                    .is_some_and(|f| f.probe_done && f.path.is_some());
                (!dep_ok).then(|| dep.clone())
            })
        } else {
            None
        };
        if blocked_by.is_some() {
            state = SetupState::Blocked;
        }

        let detail = if let Some(err) = failed_steps.get(&req.id) {
            err.clone()
        } else if let Some(ref blocker) = blocked_by {
            format!("Waiting for {blocker} first.")
        } else if state == SetupState::Outdated {
            let min = req.min_version.as_deref().unwrap_or("newer");
            format!(
                "Found {} (needs {min}+). {}",
                version.as_deref().unwrap_or("unknown"),
                req.about
            )
        } else if state == SetupState::Ready {
            match (&version, &path) {
                (Some(v), Some(p)) => format!("v{v} at {}", p.display()),
                (None, Some(p)) => p.display().to_string(),
                _ => req.about.clone(),
            }
        } else {
            req.about.clone()
        };

        if matches!(
            state,
            SetupState::Needed
                | SetupState::Outdated
                | SetupState::Failed
                | SetupState::Blocked
                | SetupState::Manual
        ) && env_blocker.is_none()
        {
            env_blocker = Some(req.name.clone());
        }

        steps.push(SetupStep {
            id: req.id.clone(),
            kind: SetupStepKind::Environment,
            title: req.name.clone(),
            detail,
            state,
            version,
            path,
            command: req.install_command.clone(),
            url: req.download_url.clone(),
            cwd: None,
            blocked_by,
        });
    }

    // Optional prerequisite tools (never block Stage 2).
    for tool_id in &spec.tools_optional {
        let Some(req) = catalog.tools().iter().find(|t| t.id == *tool_id) else {
            continue;
        };
        let found = tools_found.get(&req.id);
        let path = found.and_then(|f| f.path.clone());
        let version = found.and_then(|f| f.version.clone());
        let state = if running_step == Some(req.id.as_str()) {
            SetupState::Running
        } else if queued_steps.iter().any(|q| q == &req.id) {
            SetupState::Queued
        } else if failed_steps.contains_key(&req.id) {
            SetupState::Failed
        } else if found.is_none_or(|f| !f.probe_done) {
            SetupState::Checking
        } else if path.is_some() {
            SetupState::Ready
        } else {
            SetupState::Optional
        };
        let detail = if state == SetupState::Ready {
            match (&version, &path) {
                (Some(v), Some(p)) => format!("v{v} at {}", p.display()),
                (None, Some(p)) => p.display().to_string(),
                _ => req.about.clone(),
            }
        } else {
            format!("Optional: {}", req.about)
        };
        steps.push(SetupStep {
            id: req.id.clone(),
            kind: SetupStepKind::Environment,
            title: format!("{} (Optional)", req.name),
            detail,
            state,
            version,
            path,
            command: req.install_command.clone(),
            url: req.download_url.clone(),
            cwd: None,
            blocked_by: None,
        });
    }

    // Stage 2: Language Server binary.
    let srv_step_id = format!("server:{}", spec.name);
    let srv_found = servers_found.get(&spec.name);
    let srv_path = srv_found.and_then(|f| f.path.clone());
    let srv_version = srv_found.and_then(|f| f.version.clone());
    let srv_latest = srv_found.and_then(|f| f.latest_version.clone());
    let srv_outdated = match (&srv_version, &srv_latest) {
        (Some(cur), Some(latest)) => is_newer_version(latest, cur),
        _ => false,
    };
    let srv_cmd = if srv_path.is_some() && srv_outdated {
        spec.update.clone().or_else(|| spec.install.clone())
    } else {
        spec.install.clone()
    };
    let srv_blocked = srv_path.is_none() && env_blocker.is_some();
    // One that was asked for its version and says none doesn't run, so it isn't ready.
    let srv_broken_probe =
        srv_path.is_some() && spec.version_args.is_some() && srv_version.is_none();
    let srv_state = if running_step == Some(srv_step_id.as_str()) {
        SetupState::Running
    } else if queued_steps.iter().any(|q| q == &srv_step_id) {
        SetupState::Queued
    } else if failed_steps.contains_key(&srv_step_id) {
        SetupState::Failed
    } else if srv_found.is_none_or(|f| !f.probe_done) {
        SetupState::Checking
    } else if spec.name == crate::tools::hidl::HIDL_SERVER_NAME && srv_path.is_some() {
        SetupState::Ready
    } else if srv_path.is_some() && !srv_broken_probe && !srv_outdated {
        SetupState::Ready
    } else if srv_path.is_some() && !srv_broken_probe {
        SetupState::Outdated
    } else if srv_blocked {
        SetupState::Blocked
    } else if srv_cmd.is_some() {
        SetupState::Needed
    } else {
        SetupState::Manual
    };
    let srv_detail = if let Some(err) = failed_steps.get(&srv_step_id) {
        err.clone()
    } else if srv_blocked {
        format!(
            "Install {} first.",
            env_blocker.as_deref().unwrap_or("the required runtime")
        )
    } else if srv_broken_probe {
        format!(
            "Found at {} but version check failed (component may not be installed). {}",
            srv_path
                .as_deref()
                .map(|p| p.display().to_string())
                .unwrap_or_default(),
            spec.about
        )
    } else if srv_state == SetupState::Ready {
        match (&srv_version, &srv_path) {
            (Some(v), Some(p)) => format!("v{v} at {}", p.display()),
            (None, Some(p)) => p.display().to_string(),
            _ => spec.about.clone(),
        }
    } else if srv_state == SetupState::Outdated {
        format!(
            "Found {}, latest {}. {}",
            srv_version.as_deref().unwrap_or("installed"),
            srv_latest.as_deref().unwrap_or("newer"),
            spec.about
        )
    } else {
        spec.about.clone()
    };

    steps.push(SetupStep {
        id: srv_step_id,
        kind: SetupStepKind::Server,
        title: spec.command.clone(),
        detail: srv_detail,
        state: srv_state,
        version: srv_version,
        path: srv_path.clone(),
        command: srv_cmd,
        url: spec.releases_page(),
        cwd: None,
        blocked_by: srv_blocked.then(|| env_blocker.clone()).flatten(),
    });

    // Stage 3: Project Readiness facts.
    let server_ready = matches!(srv_state, SetupState::Ready | SetupState::Outdated);
    for fact in project_facts {
        let step_id = format!("project:{}:{}", spec.name, fact.key);
        let state = if running_step == Some(step_id.as_str()) {
            SetupState::Running
        } else if queued_steps.iter().any(|q| q == &step_id) {
            SetupState::Queued
        } else if failed_steps.contains_key(&step_id) {
            SetupState::Failed
        } else if fact.ok {
            SetupState::Ready
        } else if !server_ready && env_blocker.is_some() {
            SetupState::Blocked
        } else if fact.command.is_some() {
            SetupState::Needed
        } else {
            SetupState::Optional
        };
        let detail = failed_steps
            .get(&step_id)
            .cloned()
            .unwrap_or_else(|| fact.detail.clone());
        steps.push(SetupStep {
            id: step_id,
            kind: SetupStepKind::Project,
            title: fact.title.clone(),
            detail,
            state,
            version: None,
            path: None,
            command: fact.command.clone(),
            url: None,
            cwd: fact.cwd.clone(),
            blocked_by: (state == SetupState::Blocked)
                .then(|| env_blocker.clone())
                .flatten(),
        });
    }

    steps
}

fn collect_tool_deps<'a>(
    tool_id: &str,
    catalog: &'a ServerCatalog,
    out: &mut Vec<&'a ToolRequirement>,
) {
    if out.iter().any(|t| t.id == tool_id) {
        return;
    }
    let Some(req) = catalog.tools().iter().find(|t| t.id == tool_id) else {
        return;
    };
    for dep in &req.needs {
        collect_tool_deps(dep, catalog, out);
    }
    if !out.iter().any(|t| t.id == tool_id) {
        out.push(req);
    }
}

/// Returns the ordered queue of runnable steps for `"Set Up Everything"`.
/// Stops immediately before any `Manual` prerequisite or server so dependent steps never run blindly.
pub fn runnable_in_order(steps: &[SetupStep]) -> Vec<SetupRunItem> {
    let mut out = Vec::new();
    for step in steps {
        if step.state == SetupState::Manual
            && matches!(
                step.kind,
                SetupStepKind::Environment | SetupStepKind::Server
            )
        {
            break;
        }
        let actionable = step.state.is_runnable()
            || (step.state == SetupState::Blocked
                && matches!(
                    step.kind,
                    SetupStepKind::Environment | SetupStepKind::Server
                )
                && step.command.is_some());
        if actionable && let Some(cmd) = step.command.clone() {
            out.push(SetupRunItem {
                step_id: step.id.clone(),
                title: step.title.clone(),
                command: cmd,
                cwd: step.cwd.clone(),
            });
        }
    }
    out
}

/// Computes Stage 3 workspace readiness facts for `spec` under `root` (filesystem checks only).
pub fn detect_project_facts(spec: &LanguageServerSpec, root: Option<&Path>) -> Vec<ProjectFact> {
    let Some(root) = root.filter(|p| p.is_dir()) else {
        return Vec::new();
    };
    let mut facts = Vec::new();
    for check in &spec.project_checks {
        match check.as_str() {
            "dotnet-project" => {
                let has_proj = has_file_matching(root, 2, &|name| {
                    let l = name.to_ascii_lowercase();
                    l.ends_with(".csproj")
                        || l.ends_with(".fsproj")
                        || l.ends_with(".sln")
                        || l.ends_with(".slnx")
                });
                facts.push(ProjectFact {
                    key: "dotnet-project".into(),
                    title: ".NET project or solution".into(),
                    detail: if has_proj {
                        "Found .csproj / .sln file in workspace.".into()
                    } else {
                        "No .csproj or .sln found; csharp-ls requires a .NET project.".into()
                    },
                    ok: has_proj,
                    command: None,
                    cwd: Some(root.to_path_buf()),
                });
            }
            "dotnet-restore" => {
                let proj_dir = find_first_dir_with(root, 2, &|name| {
                    let l = name.to_ascii_lowercase();
                    l.ends_with(".csproj") || l.ends_with(".fsproj")
                });
                let restored = proj_dir
                    .as_ref()
                    .is_some_and(|d| d.join("obj").join("project.assets.json").is_file());
                let has_any = proj_dir.is_some();
                facts.push(ProjectFact {
                    key: "dotnet-restore".into(),
                    title: "NuGet packages restored".into(),
                    detail: if restored {
                        "obj/project.assets.json is present.".into()
                    } else if has_any {
                        "Run dotnet restore so Roslyn resolves project references.".into()
                    } else {
                        "No .csproj detected to restore.".into()
                    },
                    ok: restored || !has_any,
                    command: (has_any && !restored).then(|| "dotnet restore".to_owned()),
                    cwd: proj_dir.or_else(|| Some(root.to_path_buf())),
                });
            }
            "compile-commands" => {
                let has_cmake = root.join("CMakeLists.txt").is_file();
                let has_cc = root.join("compile_commands.json").is_file()
                    || root.join("build").join("compile_commands.json").is_file();
                if has_cmake || has_cc {
                    facts.push(ProjectFact {
                        key: "compile-commands".into(),
                        title: "compile_commands.json".into(),
                        detail: if has_cc {
                            "Found compile_commands.json for clangd.".into()
                        } else {
                            "Generate compile_commands.json with CMake so clangd knows include paths.".into()
                        },
                        ok: has_cc,
                        command: (!has_cc).then(|| {
                            "cmake -B build -DCMAKE_EXPORT_COMPILE_COMMANDS=ON".to_owned()
                        }),
                        cwd: Some(root.to_path_buf()),
                    });
                }
            }
            "tsconfig" => {
                let has_ts =
                    root.join("tsconfig.json").is_file() || root.join("jsconfig.json").is_file();
                facts.push(ProjectFact {
                    key: "tsconfig".into(),
                    title: "tsconfig.json / jsconfig.json".into(),
                    detail: if has_ts {
                        "Project configuration found.".into()
                    } else {
                        "No tsconfig.json at root (optional for single-file JS/TS).".into()
                    },
                    ok: has_ts,
                    command: None,
                    cwd: Some(root.to_path_buf()),
                });
            }
            "dub-project" => {
                let has_dub = root.join("dub.json").is_file() || root.join("dub.sdl").is_file();
                facts.push(ProjectFact {
                    key: "dub-project".into(),
                    title: "DUB project manifest".into(),
                    detail: if has_dub {
                        "Found dub.json / dub.sdl.".into()
                    } else {
                        "No dub.json or dub.sdl found (optional for standalone .d files).".into()
                    },
                    ok: has_dub,
                    command: None,
                    cwd: Some(root.to_path_buf()),
                });
            }
            "go-module" => {
                let has_go_mod = root.join("go.mod").is_file() || root.join("go.work").is_file();
                facts.push(ProjectFact {
                    key: "go-module".into(),
                    title: "Go module (go.mod)".into(),
                    detail: if has_go_mod {
                        "Found go.mod / go.work.".into()
                    } else {
                        "No go.mod found at workspace root.".into()
                    },
                    ok: has_go_mod,
                    command: None,
                    cwd: Some(root.to_path_buf()),
                });
            }
            "python-environment" => {
                let has_venv = root.join(".venv").is_dir() || root.join("venv").is_dir();
                let has_cfg = root.join("pyproject.toml").is_file()
                    || root.join("requirements.txt").is_file();
                facts.push(ProjectFact {
                    key: "python-environment".into(),
                    title: "Python environment".into(),
                    detail: if has_venv {
                        "Virtual environment (.venv) detected.".into()
                    } else if has_cfg {
                        "Found pyproject.toml / requirements.txt (using system Python).".into()
                    } else {
                        "Using system Python interpreter.".into()
                    },
                    ok: true,
                    command: None,
                    cwd: Some(root.to_path_buf()),
                });
            }
            _ => {}
        }
    }

    if spec.name == "rust" {
        let has_cargo = root.join("Cargo.toml").is_file();
        facts.push(ProjectFact {
            key: "cargo-toml".into(),
            title: "Cargo.toml manifest".into(),
            detail: if has_cargo {
                "Cargo workspace manifest detected.".into()
            } else {
                "No Cargo.toml at workspace root.".into()
            },
            ok: has_cargo,
            command: None,
            cwd: Some(root.to_path_buf()),
        });
    }
    facts
}

fn has_file_matching(root: &Path, max_depth: usize, predicate: &dyn Fn(&str) -> bool) -> bool {
    find_first_dir_with(root, max_depth, predicate).is_some()
}

fn find_first_dir_with(
    dir: &Path,
    depth_left: usize,
    predicate: &dyn Fn(&str) -> bool,
) -> Option<PathBuf> {
    let entries = std::fs::read_dir(dir).ok()?;
    let mut subdirs = Vec::new();
    for entry in entries.flatten() {
        let ft = match entry.file_type() {
            Ok(ft) => ft,
            Err(_) => continue,
        };
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if ft.is_file() && predicate(&name_str) {
            return Some(dir.to_path_buf());
        }
        if ft.is_dir() && depth_left > 0 {
            let lower = name_str.to_ascii_lowercase();
            if !matches!(
                lower.as_str(),
                ".git" | "target" | "node_modules" | "bin" | "obj" | ".venv" | "venv"
            ) {
                subdirs.push(entry.path());
            }
        }
    }
    for sub in subdirs {
        if let Some(found) = find_first_dir_with(&sub, depth_left - 1, predicate) {
            return Some(found);
        }
    }
    None
}

/// Spawns a non-blocking background probe across all catalog tools, servers, and project checks. The project in `root`
/// only decides which programs are started for their versions where `policy` trusts it.
pub fn spawn_probe(catalog: &ServerCatalog, policy: &ServerPolicy, root: Option<PathBuf>) -> Receiver<SetupProbeResult> {
    let policy = policy.clone();
    let tools = catalog.tools().to_vec();
    let servers = catalog.servers().to_vec();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let path_env = refreshed_process_path();
        let dirs: Vec<PathBuf> = std::env::split_paths(&path_env).collect();
        // A server that rustup only stands in for isn't there.
        let real = |server: &str, found: PathBuf| match programs::real(&found, root.as_deref().filter(|root| policy.is_server_enabled(server) && policy.trusts(root))) {
            Real::Here(path) => Some(path),
            Real::NotInstalled(_) | Real::NoAnswer => None,
        };

        let mut tools_out = HashMap::new();
        for req in &tools {
            let path = locate_in_dirs(&req.command, &dirs).filter(|found| programs::is_for_this_run(found));
            let version = path
                .as_deref()
                .and_then(|p| probe_version(p, &req.args, &path_env));
            tools_out.insert(
                req.id.clone(),
                SetupFound {
                    id: req.id.clone(),
                    path,
                    version,
                    latest_version: None,
                    probe_done: true,
                },
            );
        }

        let mut servers_out = HashMap::new();
        let mut facts_out = HashMap::new();
        for spec in &servers {
            let path = if spec.name == crate::tools::hidl::HIDL_SERVER_NAME {
                crate::tools::hidl::resolve_hidl_binary(Some(&spec.command))
            } else {
                let found = locate_in_dirs(&spec.command, &dirs).filter(|found| programs::is_for_this_run(found));
                found.and_then(|found| real(&spec.name, found))
            };
            let version = match (&path, &spec.version_args) {
                (Some(p), Some(args)) => probe_version(p, args, &path_env),
                _ => None,
            };
            servers_out.insert(
                spec.name.clone(),
                SetupFound {
                    id: spec.name.clone(),
                    path,
                    version,
                    latest_version: None,
                    probe_done: true,
                },
            );
            let facts = detect_project_facts(spec, root.as_deref());
            if !facts.is_empty() {
                facts_out.insert(spec.name.clone(), facts);
            }
        }

        let _ = tx.send(SetupProbeResult {
            tools: tools_out,
            servers: servers_out,
            project_facts: facts_out,
        });
    });
    rx
}

fn probe_version(exe: &Path, args: &[String], path_env: &std::ffi::OsStr) -> Option<String> {
    let mut cmd = shell_command_for_exe(exe, args);
    cmd.env("PATH", path_env);
    let said = programs::ask(cmd, programs::VERSION_LIMIT)?;
    find_version(&format!("{}\n{}", said.out, said.err))
}

pub(crate) fn shell_command_for_exe(exe: &Path, args: &[String]) -> Command {
    #[cfg(windows)]
    {
        let is_script = exe
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"));
        if is_script {
            let mut cmd = horizon_tooling::process::hidden("cmd.exe");
            cmd.args(["/d", "/c"]).arg(exe).args(args);
            return cmd;
        }
    }
    let mut cmd = horizon_tooling::process::hidden(exe);
    cmd.args(args);
    cmd
}

/// Spawns a background sequential installer for `items`, hiding console windows on Windows.
pub fn spawn_runner(items: Vec<SetupRunItem>) -> Receiver<SetupRunnerEvent> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        for item in items {
            let path_env = refreshed_process_path();
            let _ = tx.send(SetupRunnerEvent::Started {
                step_id: item.step_id.clone(),
                title: item.title.clone(),
                command: item.command.clone(),
            });

            let mut cmd = build_install_command(&item.command);
            cmd.env("PATH", &path_env)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            if let Some(ref cwd) = item.cwd
                && cwd.is_dir()
            {
                cmd.current_dir(cwd);
            }

            let mut child = match cmd.spawn() {
                Ok(c) => c,
                Err(err) => {
                    let _ = tx.send(SetupRunnerEvent::Output {
                        step_id: item.step_id.clone(),
                        line: format!("Failed to start command: {err}"),
                        is_stderr: true,
                    });
                    let _ = tx.send(SetupRunnerEvent::Finished {
                        step_id: item.step_id.clone(),
                        ok: false,
                        exit_code: None,
                    });
                    break;
                }
            };

            let stdout = child.stdout.take();
            let stderr = child.stderr.take();
            let tx_out = tx.clone();
            let id_out = item.step_id.clone();
            let out_handle = thread::spawn(move || {
                if let Some(pipe) = stdout {
                    for line in BufReader::new(pipe).lines().map_while(Result::ok) {
                        let _ = tx_out.send(SetupRunnerEvent::Output {
                            step_id: id_out.clone(),
                            line,
                            is_stderr: false,
                        });
                    }
                }
            });
            let tx_err = tx.clone();
            let id_err = item.step_id.clone();
            let err_handle = thread::spawn(move || {
                if let Some(pipe) = stderr {
                    for line in BufReader::new(pipe).lines().map_while(Result::ok) {
                        let _ = tx_err.send(SetupRunnerEvent::Output {
                            step_id: id_err.clone(),
                            line,
                            is_stderr: true,
                        });
                    }
                }
            });

            let status = child.wait().ok();
            let _ = out_handle.join();
            let _ = err_handle.join();

            let ok = status.is_some_and(|s| s.success());
            let code = status.and_then(|s| s.code());
            let _ = tx.send(SetupRunnerEvent::Finished {
                step_id: item.step_id.clone(),
                ok,
                exit_code: code,
            });
            if !ok {
                break;
            }
        }
        let _ = tx.send(SetupRunnerEvent::AllDone);
    });
    rx
}

fn build_install_command(command: &str) -> Command {
    #[cfg(windows)]
    {
        let trimmed = command.trim();
        let lower = trimmed.to_ascii_lowercase();
        if lower.starts_with("powershell ")
            && let Some(idx) = lower.find(" -command ")
        {
            let raw_script = trimmed[idx + " -command ".len()..].trim();
            let script = raw_script
                .strip_prefix('"')
                .and_then(|s| s.strip_suffix('"'))
                .unwrap_or(raw_script);
            let mut cmd = horizon_tooling::process::hidden("powershell");
            cmd.args([
                "-NoProfile",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
                script,
            ]);
            return cmd;
        }
        let mut cmd = horizon_tooling::process::hidden("cmd.exe");
        cmd.args(["/d", "/c", trimmed]);
        cmd
    }
    #[cfg(not(windows))]
    {
        let mut cmd = horizon_tooling::process::hidden("sh");
        cmd.args(["-c", command]);
        cmd
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn pipeline_blocks_server_until_environment_ready() {
        let catalog = ServerCatalog::new();
        let spec = catalog.server("csharp").expect("csharp spec");
        let mut tools = HashMap::new();
        tools.insert(
            "dotnet".to_owned(),
            SetupFound {
                id: "dotnet".to_owned(),
                path: None,
                version: None,
                latest_version: None,
                probe_done: true,
            },
        );
        let mut servers = HashMap::new();
        servers.insert(
            "csharp".to_owned(),
            SetupFound {
                id: "csharp".to_owned(),
                path: None,
                version: None,
                latest_version: None,
                probe_done: true,
            },
        );
        let steps = steps_for(
            spec,
            &catalog,
            &tools,
            &servers,
            &[],
            None,
            &[],
            &HashMap::new(),
        );
        assert_eq!(steps[0].kind, SetupStepKind::Environment);
        assert_eq!(steps[0].state, SetupState::Needed);
        assert_eq!(steps[1].kind, SetupStepKind::Server);
        assert_eq!(steps[1].state, SetupState::Blocked);

        let queue = runnable_in_order(&steps);
        assert_eq!(queue.len(), 2);
        assert_eq!(queue[0].step_id, "dotnet");
        assert_eq!(queue[1].step_id, "server:csharp");
    }

    #[test]
    fn runnable_in_order_stops_at_manual_prerequisite() {
        let steps = vec![
            SetupStep {
                id: "manual-tool".into(),
                kind: SetupStepKind::Environment,
                title: "Manual SDK".into(),
                detail: String::new(),
                state: SetupState::Manual,
                version: None,
                path: None,
                command: None,
                url: None,
                cwd: None,
                blocked_by: None,
            },
            SetupStep {
                id: "server:foo".into(),
                kind: SetupStepKind::Server,
                title: "foo-ls".into(),
                detail: String::new(),
                state: SetupState::Blocked,
                version: None,
                path: None,
                command: Some("install foo".into()),
                url: None,
                cwd: None,
                blocked_by: Some("Manual SDK".into()),
            },
        ];
        assert!(runnable_in_order(&steps).is_empty());
    }

    /// The `rust-toolchain.toml` of a project may name any folder of the computer, also one that came with the project.
    #[test]
    fn a_program_that_a_project_names_is_only_started_where_the_project_is_trusted() {
        use crate::tools::programs::tests::Toolchains;
        use crate::tools::{DocumentLifecycleOutcome, Tools};
        use std::time::{Duration, Instant};

        let there = Toolchains::new("trust");
        let mut tools = Tools::default();
        let mut spec = tools.catalog.server("rust").expect("one for Rust").clone();
        spec.command = there.stand_in.to_string_lossy().into_owned();
        tools.catalog.register_server(spec);
        tools.catalog.remove_server(crate::tools::hidl::HIDL_SERVER_NAME);
        tools.set_workspace_roots(Some(there.project.clone()), Vec::new());
        let probed = |tools: &Tools| {
            let answer = spawn_probe(&tools.catalog, &tools.policy, Some(there.project.clone()));
            let found = answer.recv_timeout(Duration::from_secs(60)).expect("an answer").servers.remove("rust").expect("Rust");
            (found.path.expect("a server"), found.version.expect("a version"))
        };

        let (path, version) = probed(&tools);
        assert!(path.starts_with(there.folder.join("own")) && version == "1.2.3", "{} {version}", path.display());
        let file = there.project.join("src/main.rs");
        let end = Instant::now() + Duration::from_secs(60);
        let notice = loop {
            match tools.on_document_opened(&file, Vec::new, Some("rust"), true) {
                DocumentLifecycleOutcome::Asking { .. } if Instant::now() < end => thread::sleep(Duration::from_millis(10)),
                DocumentLifecycleOutcome::NeedsTrust { notice } => break notice,
                other => panic!("{other:?}"),
            }
        };
        assert!(Path::new(&notice.command).starts_with(there.folder.join("own")), "{}", notice.command);
        assert!(!there.projects_ran());

        tools.trust_workspace(true);
        let (path, version) = probed(&tools);
        assert!(path.starts_with(&there.project) && version == "9.9.9", "{} {version}", path.display());
        assert!(there.projects_ran());
    }

    #[test]
    fn detect_project_facts_reports_dotnet_and_cmake_state() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!("hex_setup_facts_{nanos}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("App.csproj"), "<Project />").unwrap();
        std::fs::write(
            dir.join("CMakeLists.txt"),
            "cmake_minimum_required(VERSION 3.20)",
        )
        .unwrap();

        let catalog = ServerCatalog::new();
        let cs_facts = detect_project_facts(catalog.server("csharp").unwrap(), Some(&dir));
        assert!(cs_facts.iter().any(|f| f.key == "dotnet-project" && f.ok));
        assert!(
            cs_facts
                .iter()
                .any(|f| f.key == "dotnet-restore" && !f.ok && f.command.is_some())
        );

        let cpp_facts = detect_project_facts(catalog.server("cpp").unwrap(), Some(&dir));
        assert!(
            cpp_facts
                .iter()
                .any(|f| f.key == "compile-commands" && !f.ok && f.command.is_some())
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
