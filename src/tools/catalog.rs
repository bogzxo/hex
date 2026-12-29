//! Language server and debug adapter catalog, plus project discovery.
//!
//! Mirrors C# `Hex.Core.HexServerCatalog`, `Hex.Dawn/Assets/hex/language_servers.hor`,
//! and the adapter discovery rules of `Hex.Dawn.HexDebugging`.
//!
//! Nothing here spawns processes, probes versions by running binaries, or hits the network.

use crate::tools::lsp::Forwards;
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use horizon_tooling::dap_session::{CORECLR, DELVE, JAVA, LLDB_DAP, NODE, PYTHON};
use horizon_tooling::{ADAPTER_PORT, ClientOptions, ServerRegistration, ServerRegistry, extension_of};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// A prerequisite program required or optionally used by a language server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolRequirement {
    pub id: String,
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
    pub min_version: Option<String>,
    pub needs: Vec<String>,
    pub about: String,
    pub install_command: Option<String>,
    pub download_url: Option<String>,
}

/// Whether the name of a file has one of these endings.
fn ends_in(path: &Path, endings: &[String]) -> bool {
    !endings.is_empty() && extension_of(&path.to_string_lossy()).is_some_and(|ending| endings.iter().any(|known| known.eq_ignore_ascii_case(ending)))
}

/// One language server definition (matching `HexServerEntry` from `language_servers.hor`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LanguageServerSpec {
    /// Registry key (e.g. `"csharp"`, `"rust"`, `"python"`).
    pub name: String,
    /// Executable name on `PATH` or absolute path.
    pub command: String,
    /// Arguments passed when spawning (`{solution}` substituted on start).
    pub args: Vec<String>,
    /// Primary LSP `languageId`.
    pub language_id: String,
    /// File extensions with leading dots (e.g. `[".cs"]`).
    pub extensions: Vec<String>,
    /// Per-extension `languageId` overrides (e.g. `".tsx" -> "typescriptreact"`).
    pub language_ids: BTreeMap<String, String>,
    /// Human-readable description shown in the Language Servers view.
    pub about: String,
    /// Install command for the current platform, if any.
    pub install: Option<String>,
    /// Update command for the current platform, falling back to `install`.
    pub update: Option<String>,
    /// GitHub `owner/name` repository, if known.
    pub repo: Option<String>,
    /// Arguments that print the server version, if supported.
    pub version_args: Option<Vec<String>>,
    /// Patterns (`"*.csproj"`, `"Cargo.toml"`) whose change restarts the server.
    pub reload_patterns: Vec<String>,
    /// Patterns required somewhere in the root before starting (e.g. csharp-ls needs a project).
    pub needs_patterns: Vec<String>,
    /// LSP workspace settings sent at initialization and on `workspace/configuration`.
    pub settings: Option<Value>,
    /// LSP `initializationOptions`.
    pub initialization_options: Option<Value>,
    /// Use `textDocument/diagnostic` pull diagnostics instead of relying solely on push.
    pub pull_diagnostics: bool,
    /// Required tool IDs from [`ToolRequirement`].
    pub tools: Vec<String>,
    /// Optional tool IDs from [`ToolRequirement`].
    pub tools_optional: Vec<String>,
    /// Project check keys (e.g. `"dotnet-project"`, `"tsconfig"`).
    pub project_checks: Vec<String>,
    /// The files that it has in place of the usual server, in projects of a stack that names it.
    #[serde(default)]
    pub instead_for: Vec<String>,
    /// The files that it has beside their server, in projects of a stack that names it.
    #[serde(default)]
    pub beside_for: Vec<String>,
    /// What it asks another server through Hex.
    #[serde(default)]
    pub forwards: Option<Forwards>,
}

impl LanguageServerSpec {
    /// Whether this server reads `language_id` (its primary id or any extension override).
    pub fn reads_language(&self, language_id: &str) -> bool {
        self.language_id.eq_ignore_ascii_case(language_id)
            || self
                .language_ids
                .values()
                .any(|id| id.eq_ignore_ascii_case(language_id))
    }

    /// The first file extension associated with `language_id`.
    pub fn extension_for(&self, language_id: &str) -> Option<&str> {
        if let Some((ext, _)) = self
            .language_ids
            .iter()
            .find(|(_, id)| id.eq_ignore_ascii_case(language_id))
        {
            return Some(ext.as_str());
        }
        if self.language_id.eq_ignore_ascii_case(language_id) {
            return self
                .extensions
                .iter()
                .find(|ext| !self.language_ids.contains_key(ext.as_str()))
                .or_else(|| self.extensions.first())
                .map(String::as_str);
        }
        None
    }

    /// Whether this server handles the file path by extension.
    pub fn handles_path(&self, path: &Path) -> bool {
        let s = path.to_string_lossy();
        let Some(ext) = extension_of(&s) else {
            return false;
        };
        self.extensions
            .iter()
            .any(|known| known.eq_ignore_ascii_case(ext))
    }

    /// Whether it has `path` in place of the usual server, in the projects of its stack.
    pub fn is_instead(&self, path: &Path) -> bool {
        ends_in(path, &self.instead_for)
    }

    /// Whether it has `path` beside the usual server, in the projects of its stack.
    pub fn is_beside(&self, path: &Path) -> bool {
        ends_in(path, &self.beside_for)
    }

    /// Resolved LSP `languageId` for `path`.
    pub fn language_id_for(&self, path: &Path) -> &str {
        let s = path.to_string_lossy();
        if let Some(ext) = extension_of(&s) {
            for (known, id) in &self.language_ids {
                if known.eq_ignore_ascii_case(ext) {
                    return id.as_str();
                }
            }
        }
        self.language_id.as_str()
    }

    /// Whether a change to `path` should trigger restarting this server.
    pub fn reloads_for(&self, path: &Path) -> bool {
        matches_any_pattern(&self.reload_patterns, path)
    }

    /// Whether `path` satisfies one of this server's `needs_patterns`.
    pub fn needs_for(&self, path: &Path) -> bool {
        matches_any_pattern(&self.needs_patterns, path)
    }

    /// GitHub releases URL, if `repo` is configured.
    pub fn releases_page(&self) -> Option<String> {
        self.repo
            .as_deref()
            .filter(|r| !r.is_empty())
            .map(|r| format!("https://github.com/{r}/releases"))
    }

    /// Builds a `horizon_tooling::ServerRegistration` for the shared registry.
    pub fn to_registration(&self) -> ServerRegistration {
        let mut reg = ServerRegistration::new(
            &self.name,
            &self.command,
            &self.language_id,
            self.extensions.clone(),
        );
        if !self.args.is_empty() {
            reg = reg.with_arguments(self.args.clone());
        }
        if let Some(settings) = self.settings.clone() {
            reg = reg.with_settings(settings);
        }
        if let Some(init) = self.initialization_options.clone() {
            reg = reg.with_initialization_options(init);
        }
        if !self.language_ids.is_empty() {
            reg = reg.with_language_ids(self.language_ids.clone());
        }
        if self.pull_diagnostics {
            reg = reg.with_pull_diagnostics(true);
        }
        reg
    }

    /// Builds `horizon_tooling::ClientOptions` bound to `root_directory`.
    pub fn client_options(
        &self,
        root_directory: &Path,
        command_override: Option<&str>,
    ) -> ClientOptions {
        let root = root_directory.to_string_lossy().into_owned();
        let display_name = command_override.unwrap_or(&self.name);
        let mut options = ClientOptions::new(display_name, &self.language_id, &root);
        let mut lang_ids = HashMap::with_capacity(self.language_ids.len());
        for (ext, id) in &self.language_ids {
            lang_ids.insert(ext.clone(), id.clone());
        }
        options.language_ids = lang_ids;
        options.settings = self
            .settings
            .as_ref()
            .map(|value| replace_root_token(value, &root));
        options.initialization_options = self
            .initialization_options
            .as_ref()
            .map(|value| replace_root_token(value, &root));
        options.pull_diagnostics = self.pull_diagnostics;
        options.listens_to = self.forwards.iter().map(|forwards| forwards.asks.clone()).collect();
        options.allow_resource_operations = true;
        options.client_name = "Hex".to_owned();
        options.client_version = env!("CARGO_PKG_VERSION").to_owned();
        options
    }

    /// Resolves `{solution}` in `args`, dropping the preceding flag when no solution exists.
    pub fn resolve_args(&self, solution: Option<&Path>) -> Vec<String> {
        let mut out = Vec::with_capacity(self.args.len());
        let sol = solution.map(|p| p.to_string_lossy().into_owned());
        let mut i = 0;
        while i < self.args.len() {
            let arg = &self.args[i];
            if arg.contains("{solution}") {
                if let Some(ref s) = sol {
                    out.push(arg.replace("{solution}", s));
                } else if let Some(prev) = out.last()
                    && prev.starts_with('-')
                {
                    out.pop();
                }
            } else {
                out.push(arg.clone());
            }
            i += 1;
        }
        out
    }
}

/// Supported debug adapter specification (matching `HexDebugging`'s built-in adapters).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DebugAdapterSpec {
    pub id: String,
    pub display_name: String,
    pub dap_kind: String,
    pub command: String,
    pub args: Vec<String>,
    pub extensions: Vec<String>,
    pub install_hint: String,
}

/// Kind of project discovered under a workspace root.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ProjectKind {
    Cargo,
    DotNet,
    Python,
    NodeTypeScript,
    CMake,
    Go,
    Dub,
    Java,
    Hidl,
}

/// What Run and F5 do with a project.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Does {
    #[default]
    Run,
    /// It has tests and no program.
    Test,
    /// A library.
    Build,
}

/// Discovered debug/run target in a workspace (no build or launch performed).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveredTarget {
    pub name: String,
    pub kind: ProjectKind,
    pub adapter_id: Option<String>,
    pub manifest_path: PathBuf,
    pub working_directory: PathBuf,
    pub program_hint: Option<PathBuf>,
    #[serde(default)]
    pub does: Does,
    /// Which one of the programs of a package it is in Cargo, or the framework of a .NET project that has several.
    #[serde(default)]
    pub which: Option<String>,
    /// The one of its project that starts when nobody says which.
    #[serde(default)]
    pub is_default: bool,
    /// The id of the [stack](super::stacks) that it is built with.
    #[serde(default)]
    pub stack: Option<String>,
}

/// Summary of discovered language services, toolchains, and project files under a root.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ProjectSummary {
    pub root: PathBuf,
    pub project_kinds: Vec<ProjectKind>,
    pub solutions: Vec<PathBuf>,
    pub selected_solution: Option<PathBuf>,
    pub dotnet_projects: Vec<PathBuf>,
    pub cargo_manifests: Vec<PathBuf>,
    pub cmake_lists: Vec<PathBuf>,
    pub compile_commands: Option<PathBuf>,
    pub tsconfigs: Vec<PathBuf>,
    pub python_configs: Vec<PathBuf>,
    /// The files with tests in Python.
    #[serde(default)]
    pub python_tests: Vec<PathBuf>,
    pub go_modules: Vec<PathBuf>,
    #[serde(default)]
    pub node_packages: Vec<PathBuf>,
    pub dub_files: Vec<PathBuf>,
    /// The `pom.xml` and `build.gradle` files.
    #[serde(default)]
    pub java_projects: Vec<PathBuf>,
    pub hidl_files: Vec<PathBuf>,
    pub available_servers: Vec<ServerAvailability>,
    pub debug_targets: Vec<DiscoveredTarget>,
}

/// Static availability report for a language server (PATH lookup only, no execution).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerAvailability {
    pub name: String,
    pub language_id: String,
    pub command: String,
    pub located_path: Option<PathBuf>,
    pub needs_satisfied: bool,
    pub install_hint: Option<String>,
}

/// Catalog of language servers, prerequisite tools, and debug adapters.
#[derive(Debug, Clone)]
pub struct ServerCatalog {
    servers: Vec<LanguageServerSpec>,
    tools: Vec<ToolRequirement>,
    adapters: Vec<DebugAdapterSpec>,
    command_overrides: HashMap<String, String>,
}

impl Default for ServerCatalog {
    fn default() -> Self {
        Self::new()
    }
}

impl ServerCatalog {
    /// Creates a catalog pre-populated with Hex's built-in language servers, tools, and adapters.
    /// Cheap, pure in-memory, zero I/O or process spawning.
    pub fn new() -> Self {
        let mut servers = default_server_catalog();
        for command in servers.iter_mut().flat_map(|server| [&mut server.install, &mut server.update]).flatten() {
            *command = for_this_user(command);
        }
        Self {
            servers,
            tools: default_tool_requirements(),
            adapters: default_debug_adapters(),
            command_overrides: HashMap::new(),
        }
    }

    /// Creates an empty catalog (used when loading strictly from custom config).
    pub fn empty() -> Self {
        Self {
            servers: Vec::new(),
            tools: Vec::new(),
            adapters: Vec::new(),
            command_overrides: HashMap::new(),
        }
    }

    pub fn servers(&self) -> &[LanguageServerSpec] {
        &self.servers
    }

    pub fn tools(&self) -> &[ToolRequirement] {
        &self.tools
    }

    pub fn adapters(&self) -> &[DebugAdapterSpec] {
        &self.adapters
    }

    pub fn server(&self, name: &str) -> Option<&LanguageServerSpec> {
        self.servers
            .iter()
            .find(|s| s.name.eq_ignore_ascii_case(name))
    }

    pub fn adapter(&self, id: &str) -> Option<&DebugAdapterSpec> {
        self.adapters
            .iter()
            .find(|a| a.id.eq_ignore_ascii_case(id) || a.dap_kind.eq_ignore_ascii_case(id))
    }

    pub fn adapter_for_path(&self, path: &Path) -> Option<&DebugAdapterSpec> {
        let s = path.to_string_lossy();
        let ext = extension_of(&s)?;
        self.adapters
            .iter()
            .find(|a| a.extensions.iter().any(|e| e.eq_ignore_ascii_case(ext)))
    }

    pub fn for_path(&self, path: &Path) -> Option<&LanguageServerSpec> {
        self.servers.iter().find(|s| s.handles_path(path))
    }

    pub fn for_language(&self, language_id: &str) -> Option<&LanguageServerSpec> {
        self.servers.iter().find(|s| s.reads_language(language_id))
    }

    /// Overrides the executable path/command for a server by name (from user settings).
    pub fn set_command_override(
        &mut self,
        server_name: impl Into<String>,
        path: impl Into<String>,
    ) {
        self.command_overrides
            .insert(server_name.into(), path.into());
    }

    pub fn clear_command_override(&mut self, server_name: &str) {
        self.command_overrides.remove(server_name);
    }

    pub fn command_for<'a>(&'a self, spec: &'a LanguageServerSpec) -> &'a str {
        self.command_overrides
            .get(&spec.name)
            .map(String::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or(spec.command.as_str())
    }

    /// Adds or replaces a debug adapter entry (preserving order when replacing).
    pub fn register_adapter(&mut self, spec: DebugAdapterSpec) {
        if let Some(existing) = self
            .adapters
            .iter_mut()
            .find(|a| a.id.eq_ignore_ascii_case(&spec.id))
        {
            *existing = spec;
        } else {
            self.adapters.push(spec);
        }
    }

    /// Adds a tool, in place of the one with the same id.
    #[cfg(test)]
    pub fn register_tool(&mut self, tool: ToolRequirement) {
        self.tools.retain(|known| known.id != tool.id);
        self.tools.push(tool);
    }

    /// Adds or replaces a server entry (preserving order when replacing).
    pub fn register_server(&mut self, spec: LanguageServerSpec) {
        if let Some(existing) = self
            .servers
            .iter_mut()
            .find(|s| s.name.eq_ignore_ascii_case(&spec.name))
        {
            *existing = spec;
        } else {
            self.servers.push(spec);
        }
    }

    /// Removes a server entry by name.
    pub fn remove_server(&mut self, name: &str) -> Option<LanguageServerSpec> {
        let idx = self
            .servers
            .iter()
            .position(|s| s.name.eq_ignore_ascii_case(name))?;
        Some(self.servers.remove(idx))
    }

    /// Builds a `horizon_tooling::ServerRegistry` reflecting overrides and registered servers.
    pub fn to_server_registry(&self) -> ServerRegistry {
        let mut registry = ServerRegistry::new();
        for spec in &self.servers {
            let mut cloned = spec.clone();
            if let Some(override_cmd) = self.command_overrides.get(&spec.name)
                && !override_cmd.is_empty()
            {
                cloned.command = override_cmd.clone();
            }
            registry.register(cloned.to_registration());
        }
        registry
    }

    /// Discovers project files, solutions, debug targets, and static server availability under `root`.
    /// Reads directory listings only; never spawns programs or modifies files.
    pub fn discover_project(&self, root: &Path) -> ProjectSummary {
        let mut summary = ProjectSummary {
            root: root.to_path_buf(),
            ..ProjectSummary::default()
        };
        if !root.is_dir() {
            return summary;
        }

        let mut visited_files = Vec::new();
        collect_discovery_files(root, root, 0, 3, &mut visited_files);

        for path in &visited_files {
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default();
            let lower = name.to_ascii_lowercase();
            if lower.ends_with(".sln") || lower.ends_with(".slnx") {
                summary.solutions.push(path.clone());
                push_unique(&mut summary.project_kinds, ProjectKind::DotNet);
            } else if lower.ends_with(".csproj") || lower.ends_with(".fsproj") {
                summary.dotnet_projects.push(path.clone());
                push_unique(&mut summary.project_kinds, ProjectKind::DotNet);
            } else if lower == "cargo.toml" {
                summary.cargo_manifests.push(path.clone());
                push_unique(&mut summary.project_kinds, ProjectKind::Cargo);
            } else if lower == "cmakelists.txt" {
                summary.cmake_lists.push(path.clone());
                push_unique(&mut summary.project_kinds, ProjectKind::CMake);
            } else if lower == "compile_commands.json" && summary.compile_commands.is_none() {
                summary.compile_commands = Some(path.clone());
            } else if lower == "tsconfig.json" || lower == "jsconfig.json" {
                summary.tsconfigs.push(path.clone());
                push_unique(&mut summary.project_kinds, ProjectKind::NodeTypeScript);
            } else if lower == "package.json" {
                // A project of plain JavaScript has nothing else.
                push_unique(&mut summary.project_kinds, ProjectKind::NodeTypeScript);
                summary.node_packages.push(path.clone());
            } else if lower == "pyproject.toml"
                || lower == "setup.py"
                || lower == "requirements.txt"
                || super::stacks::is_project_file(ProjectKind::Python, &lower)
            {
                summary.python_configs.push(path.clone());
                push_unique(&mut summary.project_kinds, ProjectKind::Python);
            } else if super::targets::is_python_test(path) {
                summary.python_tests.push(path.clone());
            } else if lower == "go.mod" || lower == "go.work" {
                summary.go_modules.push(path.clone());
                push_unique(&mut summary.project_kinds, ProjectKind::Go);
            } else if lower == "dub.json" || lower == "dub.sdl" {
                summary.dub_files.push(path.clone());
                push_unique(&mut summary.project_kinds, ProjectKind::Dub);
            } else if ["pom.xml", "build.gradle", "build.gradle.kts"].contains(&lower.as_str()) {
                summary.java_projects.push(path.clone());
                push_unique(&mut summary.project_kinds, ProjectKind::Java);
            } else if lower.ends_with(".hor") {
                summary.hidl_files.push(path.clone());
                push_unique(&mut summary.project_kinds, ProjectKind::Hidl);
            }
        }

        summary.solutions.sort();
        summary.dotnet_projects.sort();
        summary.cargo_manifests.sort();
        summary.cmake_lists.sort();
        summary.tsconfigs.sort();
        summary.python_configs.sort();
        summary.go_modules.sort();
        summary.node_packages.sort();
        summary.dub_files.sort();
        summary.java_projects.sort();
        summary.hidl_files.sort();
        summary.selected_solution = pick_solution(root, &summary.solutions);

        // Build server availability report (PATH existence check only — no execution).
        let (round, mut listed) = (super::places::begin(), ListedDirs::default());
        for spec in &self.servers {
            let cmd = self.command_for(spec);
            let located_path = listed.locate(cmd);
            let needs_satisfied =
                spec.needs_patterns.is_empty() || visited_files.iter().any(|p| spec.needs_for(p));
            summary.available_servers.push(ServerAvailability {
                name: spec.name.clone(),
                language_id: spec.language_id.clone(),
                command: cmd.to_owned(),
                located_path,
                needs_satisfied,
                install_hint: spec.install.clone().or_else(|| spec.releases_page()),
            });
        }
        // The files that open next don't look for them again.
        let found = summary.available_servers.iter().filter(|server| Path::new(&server.command).components().count() == 1);
        super::places::remember(round, found.map(|server| (server.command.clone(), server.located_path.clone())));

        // Build debug target candidates.
        summary.debug_targets.extend(summary.dotnet_projects.iter().flat_map(|path| super::targets::of_dotnet(path)));
        summary.debug_targets.extend(summary.cargo_manifests.iter().flat_map(|path| super::targets::of_cargo(path)));
        // A project may have both a `pyproject.toml` and a `requirements.txt`.
        let folders: std::collections::BTreeMap<&Path, &PathBuf> = summary.python_configs.iter().rev().filter_map(|path| Some((path.parent()?, path))).collect();
        for (dir, config) in &folders {
            // Those of a project further down are that one's.
            let nearest = |test: &PathBuf| test.ancestors().skip(1).find(|folder| folders.contains_key(folder)) == Some(*dir);
            let has_tests = summary.python_tests.iter().any(nearest);
            summary.debug_targets.extend(super::targets::of_python(dir, config, has_tests));
        }
        // A list below another one belongs to that project.
        let is_root = |list: &&PathBuf| {
            let above = list.parent().and_then(Path::parent);
            above.is_none_or(|above| !above.ancestors().take_while(|folder| folder.starts_with(root)).any(|folder| summary.cmake_lists.contains(&folder.join("CMakeLists.txt"))))
        };
        for cmake in summary.cmake_lists.iter().filter(is_root) {
            let dir = cmake.parent().unwrap_or(root).to_path_buf();
            let name = dir
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("native-app")
                .to_owned();
            // After a build it is known which programs there are.
            let mut programs: Vec<_> = super::built::cmake_programs(&dir).into_iter().map(|(name, path)| (name, Some(path))).collect();
            if programs.is_empty() {
                programs.push((name, None));
            }
            let is_only = programs.len() == 1;
            for (name, program_hint) in programs {
                summary.debug_targets.push(DiscoveredTarget {
                    name,
                    kind: ProjectKind::CMake,
                    adapter_id: Some("lldb-dap".to_owned()),
                    manifest_path: cmake.clone(),
                    working_directory: dir.clone(),
                    program_hint,
                    does: Does::Run,
                    which: None,
                    is_default: is_only,
                    stack: None,
                });
            }
        }
        for module in summary.go_modules.iter().filter(|path| path.file_name().is_some_and(|name| name == "go.mod")) {
            let dir = module.parent().unwrap_or(root).to_path_buf();
            let programs = super::built::go_programs(&dir);
            let is_only = programs.len() == 1;
            for (name, program) in programs {
                summary.debug_targets.push(DiscoveredTarget {
                    name,
                    kind: ProjectKind::Go,
                    adapter_id: Some("delve".to_owned()),
                    manifest_path: module.clone(),
                    working_directory: dir.clone(),
                    program_hint: Some(program),
                    does: Does::Run,
                    which: None,
                    is_default: is_only,
                    stack: None,
                });
            }
        }
        for dub in &summary.dub_files {
            let dir = dub.parent().unwrap_or(root).to_path_buf();
            if super::built::dub_program(dub).is_some() {
                summary.debug_targets.push(DiscoveredTarget {
                    name: dir.file_name().map_or_else(|| "d-app".to_owned(), |name| name.to_string_lossy().into_owned()),
                    kind: ProjectKind::Dub,
                    adapter_id: Some("lldb-dap".to_owned()),
                    manifest_path: dub.clone(),
                    working_directory: dir,
                    program_hint: None,
                    does: Does::Run,
                    which: None,
                    is_default: true,
                    stack: None,
                });
            }
        }
        // A HIDL package is run and debugged through its `project.hor`.
        for manifest in summary.hidl_files.iter().filter(|p| {
            p.file_name()
                .is_some_and(|n| n.eq_ignore_ascii_case(crate::tools::hidl::HIDL_PROJECT_FILE))
        }) {
            let dir = manifest.parent().unwrap_or(root).to_path_buf();
            let name = dir
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("hidl-app")
                .to_owned();
            summary.debug_targets.push(DiscoveredTarget {
                name,
                kind: ProjectKind::Hidl,
                adapter_id: Some(crate::tools::hidl::HIDL_ADAPTER_ID.to_owned()),
                manifest_path: manifest.clone(),
                working_directory: dir,
                program_hint: None,
                does: Does::Run,
                which: None,
                is_default: true,
                stack: None,
            });
        }

        summary.debug_targets.extend(summary.java_projects.iter().filter_map(|path| super::targets::of_java(path)));
        // Beside programs of another language a package of Node is mostly a tool or the page of the project, so F5 doesn't ask which
        // one is meant.
        let is_alone = !summary.debug_targets.iter().any(|target| target.does == Does::Run);
        for package in &summary.node_packages {
            let dir = package.parent().unwrap_or(root).to_path_buf();
            if super::built::node_start(&dir).is_some() {
                summary.debug_targets.push(DiscoveredTarget {
                    name: dir.file_name().map_or_else(|| "node-app".to_owned(), |name| name.to_string_lossy().into_owned()),
                    kind: ProjectKind::NodeTypeScript,
                    adapter_id: Some("js-debug".to_owned()),
                    manifest_path: package.clone(),
                    working_directory: dir,
                    program_hint: None,
                    does: Does::Run,
                    which: None,
                    is_default: is_alone,
                    stack: None,
                });
            }
        }
        super::stacks::name_targets(&mut summary.debug_targets);
        if summary.debug_targets.is_empty() && summary.node_packages.is_empty() {
            summary.debug_targets.extend(super::targets::of_page(root));
        }

        summary
    }
}

/// Checks whether a root satisfies `spec.needs_patterns` (up to depth 3, skipping build folders).
pub fn root_satisfies_needs(root: &Path, spec: &LanguageServerSpec) -> bool {
    if spec.needs_patterns.is_empty() {
        return true;
    }
    if !root.is_dir() {
        return false;
    }
    let mut files = Vec::new();
    collect_discovery_files(root, root, 0, 3, &mut files);
    files.iter().any(|p| spec.needs_for(p))
}

/// Selects the solution matching `root`'s folder name first, else the shallowest/first solution.
/// Mirrors `language_servers.hor` `{solution}` rule so nested external solutions never hijack.
pub fn pick_solution(root: &Path, solutions: &[PathBuf]) -> Option<PathBuf> {
    if solutions.is_empty() {
        return None;
    }
    let folder_name = root.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let direct: Vec<&PathBuf> = solutions
        .iter()
        .filter(|s| s.parent() == Some(root))
        .collect();
    let pool = if !direct.is_empty() {
        direct
    } else {
        solutions.iter().collect()
    };
    if !folder_name.is_empty()
        && let Some(named) = pool.iter().find(|s| {
            s.file_stem()
                .and_then(|stem| stem.to_str())
                .is_some_and(|stem| stem.eq_ignore_ascii_case(folder_name))
        })
    {
        return Some((*named).clone());
    }
    pool.first().map(|p| (*p).clone())
}

/// How long the folders of [`extra_toolchain_dirs`] are taken as known. Restoring a session looks
/// up a server for every open file at once, which listed them all again for each.
const TOOLCHAIN_DIRS_KNOWN: Duration = Duration::from_secs(5);

/// The folders of the last look and when that was.
static TOOLCHAIN_DIRS: Mutex<Option<(Instant, Arc<[PathBuf]>)>> = Mutex::new(None);

/// Standard non-PATH directories probed on Windows so installed compilers and LSP servers are
/// discovered even when Hex was launched with a stale or minimal `PATH`. Looked up again after
/// [`TOOLCHAIN_DIRS_KNOWN`]; what is in the folders is never remembered.
pub fn extra_toolchain_dirs() -> Arc<[PathBuf]> {
    let known = TOOLCHAIN_DIRS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some((at, dirs)) = known.as_ref()
        && at.elapsed() < TOOLCHAIN_DIRS_KNOWN
    {
        return Arc::clone(dirs);
    }
    drop(known);
    look_for_toolchain_dirs()
}

/// Looks for the folders of [`extra_toolchain_dirs`] now, whatever is known of them.
fn look_for_toolchain_dirs() -> Arc<[PathBuf]> {
    let dirs: Arc<[PathBuf]> = list_toolchain_dirs().into();
    *TOOLCHAIN_DIRS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) =
        Some((Instant::now(), Arc::clone(&dirs)));
    dirs
}

fn list_toolchain_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    #[cfg(windows)]
    {
        if let Some(profile) = std::env::var_os("USERPROFILE").map(PathBuf::from) {
            dirs.push(profile.join(".cargo").join("bin"));
            dirs.push(profile.join(".dotnet").join("tools"));
        }
        if let Some(appdata) = std::env::var_os("APPDATA").map(PathBuf::from) {
            dirs.push(appdata.join("npm"));
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
            dirs.push(local.join("Microsoft").join("WinGet").join("Links"));
            if let Some(root) = crate::profile::user_root() {
                dirs.push(root.join("toolchains").join("bin"));
                dirs.push(root.join("toolchains").join("serve-d"));
            }
            let py_root = local.join("Programs").join("Python");
            if let Ok(entries) = std::fs::read_dir(&py_root) {
                let mut py_dirs: Vec<PathBuf> = entries
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| {
                        p.is_dir()
                            && p.file_name()
                                .and_then(|n| n.to_str())
                                .is_some_and(|n| n.to_ascii_lowercase().starts_with("python"))
                    })
                    .collect();
                py_dirs.sort_by(|a, b| b.cmp(a));
                for p in py_dirs {
                    dirs.push(p.join("Scripts"));
                    dirs.push(p);
                }
            }
            // Also pick up LLVM-* folders under %LOCALAPPDATA%\Programs.
            let programs = local.join("Programs");
            if let Ok(entries) = std::fs::read_dir(&programs) {
                let mut llvm_dirs: Vec<PathBuf> = entries
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| {
                        p.is_dir()
                            && p.file_name()
                                .and_then(|n| n.to_str())
                                .is_some_and(|n| n.to_ascii_lowercase().starts_with("llvm"))
                    })
                    .collect();
                llvm_dirs.sort_by(|a, b| b.cmp(a));
                for p in llvm_dirs {
                    dirs.push(p.join("bin"));
                }
            }
        }
        for fixed in [
            r"C:\Program Files\dotnet",
            r"C:\Program Files\nodejs",
            r"C:\Program Files\LLVM\bin",
            r"C:\D\dmd2\windows\bin64",
            r"C:\Python315\Scripts",
            r"C:\Python315",
            r"C:\Python314\Scripts",
            r"C:\Python314",
            r"C:\Python313\Scripts",
            r"C:\Python313",
        ] {
            let p = PathBuf::from(fixed);
            if p.is_dir() {
                dirs.push(p);
            }
        }
        // LDC compiler folders (`C:\Program Files\LDC*\bin`).
        let pf = Path::new(r"C:\Program Files");
        if let Ok(entries) = std::fs::read_dir(pf) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_dir()
                    && p.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.to_ascii_uppercase().starts_with("LDC"))
                {
                    let bin = p.join("bin");
                    if bin.is_dir() {
                        dirs.push(bin);
                    }
                }
            }
        }
        // Visual Studio bundled LLVM (`...\VC\Tools\Llvm\x64\bin`).
        let vs_root = Path::new(r"C:\Program Files\Microsoft Visual Studio");
        if let Ok(years) = std::fs::read_dir(vs_root) {
            for year in years.flatten() {
                if let Ok(editions) = std::fs::read_dir(year.path()) {
                    for ed in editions.flatten() {
                        let llvm = ed
                            .path()
                            .join("VC")
                            .join("Tools")
                            .join("Llvm")
                            .join("x64")
                            .join("bin");
                        if llvm.is_dir() {
                            dirs.push(llvm);
                        }
                    }
                }
            }
        }
    }
    #[cfg(not(windows))]
    {
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            dirs.push(home.join(".cargo").join("bin"));
            dirs.push(home.join(".dotnet").join("tools"));
            dirs.push(home.join(".local").join("bin"));
            // Where go install and the installer of .NET put what they bring.
            #[cfg(target_os = "linux")]
            dirs.extend([home.join("go").join("bin"), home.join(".dotnet")]);
        }
        #[cfg(target_os = "linux")]
        dirs.extend(["/usr/local/go/bin", "/snap/bin"].map(PathBuf::from));
    }
    dirs
}

/// npm installs for everybody on the computer, and the npm of a distribution needs root for that. In `~/.local` it doesn't,
/// and Hex looks there too.
fn for_this_user(command: &str) -> String {
    if cfg!(target_os = "linux") {
        command.replacen("npm install -g ", "npm install -g --prefix \"$HOME/.local\" ", 1)
    } else {
        command.to_owned()
    }
}

/// Reads the live system + user `PATH` (from the Windows Registry when on Windows) combined with
/// current process `PATH` and [`extra_toolchain_dirs`] so newly installed compilers/LSPs become
/// visible without restarting Hex.
pub fn refreshed_process_path() -> std::ffi::OsString {
    let mut seen = std::collections::HashSet::<String>::new();
    let mut combined: Vec<PathBuf> = Vec::new();
    let mut push_dir = |p: PathBuf| {
        if p.as_os_str().is_empty() {
            return;
        }
        let key = if cfg!(windows) {
            p.to_string_lossy().replace('/', "\\").to_ascii_lowercase()
        } else {
            p.to_string_lossy().into_owned()
        };
        if seen.insert(key) {
            combined.push(p);
        }
    };

    if let Some(cur) = std::env::var_os("PATH") {
        for p in std::env::split_paths(&cur) {
            push_dir(p);
        }
    }
    #[cfg(windows)]
    for part in windows_search_path() {
        push_dir(PathBuf::from(part));
    }
    // Asked for after an install, so the folders are looked for again too.
    for extra in look_for_toolchain_dirs().iter() {
        push_dir(extra.clone());
    }
    std::env::join_paths(combined).unwrap_or_else(|_| std::env::var_os("PATH").unwrap_or_default())
}

/// The folders in the `Path` of the system and of the user, as it is now. Hex's own is the one from when it was started.
#[cfg(windows)]
fn windows_search_path() -> Vec<String> {
    use winreg::{RegKey, enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE}};
    let places = [
        (HKEY_LOCAL_MACHINE, r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment"),
        (HKEY_CURRENT_USER, "Environment"),
    ];
    let paths = places.into_iter().filter_map(|(root, key)| {
        RegKey::predef(root).open_subkey(key).and_then(|key| key.get_value::<String, _>("Path")).ok()
    });
    paths.flat_map(|path| path.split(';').map(|part| expand_windows_env(part.trim())).collect::<Vec<_>>()).collect()
}

#[cfg(windows)]
fn expand_windows_env(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        if let Some(end) = after.find('%') {
            let name = &after[..end];
            if !name.is_empty()
                && let Some(val) = std::env::var_os(name)
            {
                out.push_str(&val.to_string_lossy());
            } else {
                out.push('%');
                out.push_str(name);
                out.push('%');
            }
            rest = &after[end + 1..];
        } else {
            out.push('%');
            out.push_str(after);
            return out;
        }
    }
    out.push_str(rest);
    out
}

/// Locates an executable in `dirs` (prioritizing Windows `PATHEXT` `.exe`/`.cmd`/`.bat`/`.com`
/// shims BEFORE extensionless POSIX npm scripts so Win32 `CreateProcess` never picks a shell script).
pub fn locate_in_dirs(command: &str, dirs: &[PathBuf]) -> Option<PathBuf> {
    locate_where(command, dirs, |dir, name| dir.join(name).is_file())
}

/// The files of the folders commands are looked for in, listed when first asked about. Asking the
/// system for each command with each ending in each folder of `PATH` is ten thousands of files.
#[derive(Default)]
pub(super) struct ListedDirs(HashMap<PathBuf, Listed>);

enum Listed {
    Names(HashSet<String>),
    /// The folder is there but can't be listed, its files may still be opened by name.
    Closed,
}

impl ListedDirs {
    /// [`locate_on_path`] out of the lists.
    pub(super) fn locate(&mut self, command: &str) -> Option<PathBuf> {
        let mut is_file = |dir: &Path, name: &str| {
            let listed = match self.0.get(dir) {
                Some(listed) => listed,
                None => self.0.entry(dir.to_path_buf()).or_insert(Self::list(dir)),
            };
            match listed {
                Listed::Names(names) => {
                    names.contains(&*Self::key(name)) && dir.join(name).is_file()
                }
                Listed::Closed => dir.join(name).is_file(),
            }
        };
        locate_on_path_where(command, &mut is_file)
    }

    fn list(dir: &Path) -> Listed {
        match std::fs::read_dir(dir) {
            Ok(entries) => Listed::Names(
                entries
                    .flatten()
                    .map(|entry| Self::key(&entry.file_name().to_string_lossy()).into_owned())
                    .collect(),
            ),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Listed::Names(HashSet::new())
            }
            Err(_) => Listed::Closed,
        }
    }

    /// A name as the file system compares it.
    fn key(name: &str) -> Cow<'_, str> {
        if cfg!(windows) {
            Cow::Owned(name.to_lowercase())
        } else {
            Cow::Borrowed(name)
        }
    }
}

/// [`locate_in_dirs`] with the question whether a folder has a file of a name left to the caller.
fn locate_where(
    command: &str,
    dirs: &[PathBuf],
    mut is_file: impl FnMut(&Path, &str) -> bool,
) -> Option<PathBuf> {
    if command.is_empty() {
        return None;
    }
    let direct = PathBuf::from(command);
    if direct.components().count() > 1 || direct.is_absolute() {
        return direct.is_file().then_some(direct);
    }
    #[cfg(windows)]
    let exts: Vec<String> = {
        let mut ordered = vec![
            ".exe".to_owned(),
            ".cmd".to_owned(),
            ".bat".to_owned(),
            ".com".to_owned(),
        ];
        for ext in std::env::var("PATHEXT")
            .unwrap_or_default()
            .split(';')
            .filter(|s| !s.is_empty())
            .map(|s| s.to_ascii_lowercase())
        {
            if !ordered.contains(&ext) {
                ordered.push(ext);
            }
        }
        ordered
    };

    for dir in dirs {
        #[cfg(windows)]
        {
            let has_ext = Path::new(command).extension().is_some();
            if !has_ext {
                // Check executable Windows extensions BEFORE extensionless POSIX shims (e.g. npm).
                for ext in &exts {
                    let with_ext = format!("{command}{ext}");
                    if is_file(dir, &with_ext) {
                        return Some(dir.join(with_ext));
                    }
                }
            }
            if is_file(dir, command) {
                return Some(dir.join(command));
            }
        }
        #[cfg(not(windows))]
        {
            if is_file(dir, command) {
                return Some(dir.join(command));
            }
        }
    }
    None
}

/// Locates an executable on `PATH` and standard non-PATH toolchain directories (respecting
/// Windows `PATHEXT` priority over extensionless npm shims) without executing it.
pub fn locate_on_path(command: &str) -> Option<PathBuf> {
    locate_on_path_where(command, &mut |dir, name| dir.join(name).is_file())
}

fn locate_on_path_where(
    command: &str,
    is_file: &mut dyn FnMut(&Path, &str) -> bool,
) -> Option<PathBuf> {
    if command.is_empty() {
        return None;
    }
    let direct = PathBuf::from(command);
    if direct.components().count() > 1 || direct.is_absolute() {
        return direct.is_file().then_some(direct);
    }
    let on_path: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    // `PATH` always wins, so the other folders are only listed for what is not on it.
    locate_where(command, &on_path, &mut *is_file)
        .or_else(|| locate_where(command, &extra_toolchain_dirs(), is_file))
}

/// Extracts the first version-like token (`0.13.0`, `19.1.2`, `2024-12-18`) from text.
pub fn find_version(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let start = i;
            let mut groups = 1usize;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            while i + 1 < bytes.len()
                && (bytes[i] == b'.' || bytes[i] == b'-')
                && bytes[i + 1].is_ascii_digit()
            {
                groups += 1;
                i += 1;
                while i < bytes.len() && bytes[i].is_ascii_digit() {
                    i += 1;
                }
            }
            if groups >= 2 {
                return Some(text[start..i].to_owned());
            }
        } else {
            i += 1;
        }
    }
    None
}

/// Compares two version strings numerically (port of `HexServerCatalog.IsNewer`).
pub fn is_newer_version(version: &str, than: &str) -> bool {
    let a = version_numbers(version);
    let b = version_numbers(than);
    if a.is_empty() || b.is_empty() {
        return false;
    }
    let len = a.len().max(b.len());
    for i in 0..len {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        if x != y {
            return x > y;
        }
    }
    false
}

/// Whether two version strings denote the same version (`v0.20.0` == `0.20`).
pub fn same_version(a: &str, b: &str) -> bool {
    !is_newer_version(a, b)
        && !is_newer_version(b, a)
        && !version_numbers(a).is_empty()
        && !version_numbers(b).is_empty()
}

fn version_numbers(v: &str) -> Vec<u64> {
    let mut out = Vec::new();
    let mut cur: Option<u64> = None;
    for b in v.bytes() {
        if b.is_ascii_digit() {
            let d = u64::from(b - b'0');
            cur = Some(cur.unwrap_or(0).saturating_mul(10).saturating_add(d));
        } else if let Some(n) = cur.take() {
            out.push(n);
        }
    }
    if let Some(n) = cur {
        out.push(n);
    }
    out
}

fn matches_any_pattern(patterns: &[String], path: &Path) -> bool {
    if patterns.is_empty() {
        return false;
    }
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let name_lower = name.to_ascii_lowercase();
    for pat in patterns {
        let pat_lower = pat.to_ascii_lowercase();
        if let Some(suffix) = pat_lower.strip_prefix("*.") {
            if name_lower.ends_with(&format!(".{suffix}")) {
                return true;
            }
        } else if name_lower == pat_lower {
            return true;
        }
    }
    false
}

fn replace_root_token(value: &Value, root: &str) -> Value {
    match value {
        Value::String(s) => Value::String(s.replace("{root}", root)),
        Value::Array(items) => {
            Value::Array(items.iter().map(|v| replace_root_token(v, root)).collect())
        }
        Value::Object(map) => {
            let mut out = serde_json::Map::with_capacity(map.len());
            for (k, v) in map {
                out.insert(k.clone(), replace_root_token(v, root));
            }
            Value::Object(out)
        }
        other => other.clone(),
    }
}

/// Puts the program that `python` finds in place of `{python}`. Without one the entry goes, and the server looks for itself.
/// Puts the folder of a package of Node.js in the place of `{package <name> of <command>}`, and nothing where it isn't installed.
pub(super) fn replace_package_tokens(value: &mut Value, folder_of: &dyn Fn(&str, &str) -> Option<String>) {
    match value {
        Value::Object(map) => map.values_mut().for_each(|value| replace_package_tokens(value, folder_of)),
        Value::Array(list) => list.iter_mut().for_each(|value| replace_package_tokens(value, folder_of)),
        Value::String(text) => replace_package_token(text, folder_of),
        _ => {}
    }
}

pub(super) fn replace_package_token(text: &mut String, folder_of: &dyn Fn(&str, &str) -> Option<String>) {
    if let Some((package, command)) = text.strip_prefix("{package ").and_then(|rest| rest.strip_suffix('}')?.split_once(" of ")) {
        *text = folder_of(package, command).unwrap_or_default();
    }
}

pub(super) fn replace_python_token(value: &mut Value, python: &dyn Fn() -> Option<String>) {
    let Value::Object(map) = value else { return };
    map.retain(|_, value| {
        if value.as_str() == Some("{python}") {
            let found = python();
            *value = found.clone().map_or(Value::Null, Value::String);
            return found.is_some();
        }
        replace_python_token(value, python);
        true
    });
}

fn push_unique<T: PartialEq>(vec: &mut Vec<T>, item: T) {
    if !vec.contains(&item) {
        vec.push(item);
    }
}

fn collect_discovery_files(
    root: &Path,
    dir: &Path,
    depth: usize,
    max_depth: usize,
    out: &mut Vec<PathBuf>,
) {
    const SKIP_DIRS: &[&str] = &[
        ".git",
        ".vs",
        "bin",
        "obj",
        "target",
        "node_modules",
        "__pycache__",
        ".venv",
        "venv",
        "dist",
    ];
    if depth > max_depth || out.len() > 2_000 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_dir() {
            let name = entry.file_name();
            let lower = name.to_string_lossy().to_ascii_lowercase();
            if !SKIP_DIRS.contains(&lower.as_str()) {
                collect_discovery_files(root, &path, depth + 1, max_depth, out);
            }
        } else if ft.is_file() {
            out.push(path);
            if out.len() > 2_000 {
                return;
            }
        }
    }
}

fn platform_choice<'a>(
    windows: Option<&'a str>,
    macos: Option<&'a str>,
    linux: Option<&'a str>,
) -> Option<String> {
    if cfg!(windows) {
        windows
    } else if cfg!(target_os = "macos") {
        macos
    } else {
        linux
    }
    .map(str::to_owned)
}

fn s(slice: &[&str]) -> Vec<String> {
    slice.iter().map(|v| (*v).to_owned()).collect()
}

/// Built-in prerequisite tool definitions mirroring `Hex.Dawn/Assets/hex/language_servers.hor`.
pub fn default_tool_requirements() -> Vec<ToolRequirement> {
    vec![
        ToolRequirement {
            id: "node".into(),
            name: "Node.js and npm".into(),
            command: "node".into(),
            args: s(&["--version"]),
            min_version: Some("18".into()),
            needs: vec![],
            about: "Runs and installs npm-based language servers".into(),
            install_command: platform_choice(
                Some("winget install --id OpenJS.NodeJS.LTS -e --accept-source-agreements --accept-package-agreements"),
                Some("brew install node"),
                None,
            ),
            download_url: Some("https://nodejs.org/en/download".into()),
        },
        ToolRequirement {
            id: "dotnet".into(),
            name: ".NET SDK".into(),
            command: "dotnet".into(),
            args: s(&["--version"]),
            min_version: Some("8".into()),
            needs: vec![],
            about: "Builds and restores .NET projects. C# IntelliSense requires it.".into(),
            install_command: platform_choice(
                Some("winget install --id Microsoft.DotNet.SDK.10 -e --accept-source-agreements --accept-package-agreements"),
                Some("brew install --cask dotnet-sdk"),
                None,
            ),
            download_url: Some("https://dotnet.microsoft.com/download".into()),
        },
        ToolRequirement {
            id: "jdk".into(),
            name: "Java JDK 21".into(),
            command: "java".into(),
            args: s(&["-version"]),
            min_version: Some("21".into()),
            needs: vec![],
            about: "Runtime of jdtls. Requires JDK 21 or later on PATH.".into(),
            install_command: platform_choice(
                Some("winget install --id Microsoft.OpenJDK.21 -e --accept-source-agreements --accept-package-agreements"),
                Some("brew install openjdk@21"),
                None,
            ),
            download_url: Some("https://learn.microsoft.com/java/openjdk/download".into()),
        },
        ToolRequirement {
            id: "python".into(),
            name: "Python".into(),
            command: if cfg!(windows) { "python" } else { "python3" }.into(),
            args: s(&["--version"]),
            min_version: Some("3.9".into()),
            needs: vec![],
            about: "Runs Python code and manages virtual environments".into(),
            install_command: platform_choice(
                Some("winget install --id Python.Python.3.13 -e --accept-source-agreements --accept-package-agreements"),
                Some("brew install python"),
                None,
            ),
            download_url: Some("https://www.python.org/downloads/".into()),
        },
        ToolRequirement {
            id: "go".into(),
            name: "Go".into(),
            command: "go".into(),
            args: s(&["version"]),
            min_version: Some("1.21".into()),
            needs: vec![],
            about: "Go toolchain. Installs gopls and resolves modules.".into(),
            install_command: platform_choice(
                Some("winget install --id GoLang.Go -e --accept-source-agreements --accept-package-agreements"),
                Some("brew install go"),
                None,
            ),
            download_url: Some("https://go.dev/dl/".into()),
        },
        ToolRequirement {
            id: "rustup".into(),
            name: "Rust (rustup)".into(),
            command: "rustup".into(),
            args: s(&["--version"]),
            min_version: None,
            needs: vec![],
            about: "Rust toolchain installer. Includes the component rust-analyzer.".into(),
            install_command: platform_choice(
                Some("winget install --id Rustlang.Rustup -e --accept-source-agreements --accept-package-agreements"),
                Some("brew install rustup"),
                // A new Ubuntu has wget and no curl.
                Some("(curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs || wget -qO- https://sh.rustup.rs) | sh -s -- -y"),
            ),
            download_url: Some("https://rustup.rs/".into()),
        },
        ToolRequirement {
            id: "cargo".into(),
            name: "Cargo".into(),
            command: "cargo".into(),
            args: s(&["--version"]),
            min_version: None,
            needs: s(&["rustup"]),
            about: "Rust build tool. Installs Taplo.".into(),
            install_command: Some("rustup default stable".into()),
            download_url: Some("https://rustup.rs/".into()),
        },
        ToolRequirement {
            id: "dcompiler".into(),
            name: "D compiler".into(),
            command: if cfg!(target_os = "macos") { "ldc2" } else { "dmd" }.into(),
            args: s(&["--version"]),
            min_version: None,
            needs: vec![],
            about: "Provides the D standard library to serve-d".into(),
            install_command: platform_choice(
                Some("winget install --id DLang.DMD -e --accept-source-agreements --accept-package-agreements"),
                Some("brew install ldc"),
                None,
            ),
            download_url: Some("https://dlang.org/download.html".into()),
        },
        ToolRequirement {
            id: "clang".into(),
            name: "Clang".into(),
            command: "clang".into(),
            args: s(&["--version"]),
            min_version: None,
            needs: vec![],
            about: "C and C++ compiler of LLVM. Includes clangd.".into(),
            install_command: platform_choice(
                Some("winget install --id LLVM.LLVM -e --accept-source-agreements --accept-package-agreements"),
                Some("xcode-select --install"),
                None,
            ),
            download_url: Some("https://releases.llvm.org/download.html".into()),
        },
        ToolRequirement {
            id: "gcc".into(),
            name: "GCC".into(),
            command: "gcc".into(),
            args: s(&["--version"]),
            min_version: None,
            needs: vec![],
            about: "C and C++ compiler of GNU".into(),
            install_command: None,
            download_url: Some("https://gcc.gnu.org/install/binaries.html".into()),
        },
        ToolRequirement {
            id: "cmake".into(),
            name: "CMake".into(),
            command: "cmake".into(),
            args: s(&["--version"]),
            min_version: None,
            needs: vec![],
            about: "Generates compile_commands.json for CMake projects. clangd reads the compiler flags from it.".into(),
            install_command: platform_choice(
                Some("winget install --id Kitware.CMake -e --accept-source-agreements --accept-package-agreements"),
                Some("brew install cmake"),
                None,
            ),
            download_url: Some("https://cmake.org/download/".into()),
        },
        ToolRequirement {
            id: "shellcheck".into(),
            name: "ShellCheck".into(),
            command: "shellcheck".into(),
            args: s(&["--version"]),
            min_version: None,
            needs: vec![],
            about: "Static analysis for shell scripts. Used by bash-language-server when installed.".into(),
            install_command: platform_choice(
                Some("winget install --id koalaman.shellcheck -e --accept-source-agreements --accept-package-agreements"),
                Some("brew install shellcheck"),
                None,
            ),
            download_url: Some("https://github.com/koalaman/shellcheck#installing".into()),
        },
    ]
}

/// Built-in language server catalog mirroring all 18 entries of `language_servers.hor`.
pub fn default_server_catalog() -> Vec<LanguageServerSpec> {
    let ts_langs: BTreeMap<String, String> = [
        (".tsx", "typescriptreact"),
        (".js", "javascript"),
        (".jsx", "javascriptreact"),
        (".mjs", "javascript"),
        (".cjs", "javascript"),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v.to_owned()))
    .collect();

    let mut vue_langs = ts_langs.clone();
    vue_langs.insert(".vue".to_owned(), "vue".to_owned());
    let mut tailwind_langs = ts_langs.clone();
    let more = [(".ts", "typescript"), (".css", "css"), (".scss", "scss"), (".less", "less"), (".vue", "vue"), (".svelte", "svelte"), (".astro", "astro")];
    tailwind_langs.extend(more.map(|(ending, language)| (ending.to_owned(), language.to_owned())));

    let css_langs: BTreeMap<String, String> = [(".scss", "scss"), (".less", "less")]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect();

    vec![
        LanguageServerSpec {
            name: "csharp".into(),
            command: "csharp-ls".into(),
            args: s(&["server", "--stdio", "--solution", "{solution}"]),
            language_id: "csharp".into(),
            extensions: s(&[".cs"]),
            language_ids: BTreeMap::new(),
            about: "C# language server based on Roslyn. Requires a .NET SDK of the same major version as its runtime.".into(),
            install: Some("dotnet tool install -g csharp-ls".into()),
            update: Some("dotnet tool update -g csharp-ls".into()),
            repo: Some("razzmatazz/csharp-language-server".into()),
            version_args: Some(s(&["--version"])),
            reload_patterns: s(&["*.csproj", "*.fsproj", "*.sln", "*.slnx", "*.props", "*.targets", "global.json", ".editorconfig", "*.globalconfig"]),
            needs_patterns: s(&["*.csproj", "*.fsproj", "*.sln", "*.slnx"]),
            settings: Some(json!({ "csharp": { "analyzersEnabled": false } })),
            initialization_options: None,
            pull_diagnostics: true,
            tools: s(&["dotnet"]),
            tools_optional: vec![],
            project_checks: s(&["dotnet-project", "dotnet-restore"]),
            instead_for: vec![],
            beside_for: vec![],
            forwards: None,
        },
        LanguageServerSpec {
            name: "python".into(),
            command: "pyright-langserver".into(),
            args: s(&["--stdio"]),
            language_id: "python".into(),
            extensions: s(&[".py", ".pyi"]),
            language_ids: BTreeMap::new(),
            about: "Python type checker by Microsoft. Included in pyright from npm or pip.".into(),
            install: Some("npm install -g pyright".into()),
            update: Some("npm install -g pyright@latest".into()),
            repo: Some("microsoft/pyright".into()),
            version_args: None,
            reload_patterns: vec![],
            needs_patterns: vec![],
            settings: Some(json!({ "python": { "pythonPath": "{python}" } })),
            initialization_options: None,
            pull_diagnostics: false,
            tools: s(&["node"]),
            tools_optional: vec![],
            project_checks: s(&["python-environment"]),
            instead_for: vec![],
            beside_for: vec![],
            forwards: None,
        },
        LanguageServerSpec {
            name: "slang".into(),
            command: "slangd".into(),
            args: vec![],
            language_id: "slang".into(),
            extensions: s(&[".slang"]),
            language_ids: BTreeMap::new(),
            about: "Slang shaders. Included in the Slang SDK.".into(),
            install: None,
            update: None,
            repo: Some("shader-slang/slang".into()),
            version_args: None,
            reload_patterns: vec![],
            needs_patterns: vec![],
            settings: None,
            initialization_options: None,
            pull_diagnostics: false,
            tools: vec![],
            tools_optional: vec![],
            project_checks: vec![],
            instead_for: vec![],
            beside_for: vec![],
            forwards: None,
        },
        LanguageServerSpec {
            name: "cpp".into(),
            command: "clangd".into(),
            args: vec![],
            language_id: "cpp".into(),
            extensions: s(&[".c", ".h", ".cpp", ".hpp", ".cc", ".cxx", ".hh", ".hxx"]),
            language_ids: BTreeMap::new(),
            about: "C and C++. Included in LLVM and in the clangd releases.".into(),
            install: platform_choice(
                Some("winget install --id LLVM.LLVM -e --accept-source-agreements --accept-package-agreements"),
                Some("brew install llvm"),
                None,
            ),
            update: platform_choice(
                Some("winget upgrade --id LLVM.LLVM -e --accept-source-agreements --accept-package-agreements"),
                Some("brew upgrade llvm"),
                None,
            ),
            repo: Some("clangd/clangd".into()),
            version_args: Some(s(&["--version"])),
            reload_patterns: vec![],
            needs_patterns: vec![],
            settings: None,
            initialization_options: None,
            pull_diagnostics: false,
            tools: vec![],
            tools_optional: s(&["cmake"]),
            project_checks: s(&["compile-commands"]),
            instead_for: vec![],
            beside_for: vec![],
            forwards: None,
        },
        LanguageServerSpec {
            name: "typescript".into(),
            command: "tsc".into(),
            args: s(&["--lsp", "--stdio"]),
            language_id: "typescript".into(),
            extensions: s(&[".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs", ".mts", ".cts"]),
            language_ids: ts_langs,
            about: "TypeScript and JavaScript. Language server of the TypeScript 7 compiler.".into(),
            install: Some("npm install -g typescript".into()),
            update: Some("npm install -g typescript@latest".into()),
            repo: Some("microsoft/typescript-go".into()),
            version_args: Some(s(&["--version"])),
            reload_patterns: s(&["tsconfig.json", "jsconfig.json"]),
            needs_patterns: vec![],
            settings: None,
            initialization_options: None,
            pull_diagnostics: true,
            tools: s(&["node"]),
            tools_optional: vec![],
            project_checks: s(&["tsconfig"]),
            instead_for: vec![],
            beside_for: vec![],
            forwards: None,
        },
        LanguageServerSpec {
            name: "html".into(),
            command: "vscode-html-language-server".into(),
            args: s(&["--stdio"]),
            language_id: "html".into(),
            extensions: s(&[".html", ".htm", ".xhtml"]),
            language_ids: BTreeMap::new(),
            about: "HTML with embedded CSS and JavaScript".into(),
            install: Some("npm install -g vscode-langservers-extracted".into()),
            update: Some("npm install -g vscode-langservers-extracted@latest".into()),
            repo: Some("hrsh7th/vscode-langservers-extracted".into()),
            version_args: None,
            reload_patterns: vec![],
            needs_patterns: vec![],
            settings: Some(json!({
                "html": {
                    "validate": { "scripts": true, "styles": true },
                    "format": { "enable": true, "wrapLineLength": 120 },
                    "suggest": { "html5": true },
                    "hover": { "documentation": true, "references": true },
                    "autoClosingTags": true
                },
                "css": { "validate": true },
                "javascript": { "validate": { "enable": true } }
            })),
            initialization_options: Some(json!({
                "provideFormatter": true,
                "embeddedLanguages": { "css": true, "javascript": true },
                "configurationSection": ["html", "css", "javascript"]
            })),
            pull_diagnostics: false,
            tools: s(&["node"]),
            tools_optional: vec![],
            project_checks: vec![],
            instead_for: vec![],
            beside_for: vec![],
            forwards: None,
        },
        LanguageServerSpec {
            name: "css".into(),
            command: "vscode-css-language-server".into(),
            args: s(&["--stdio"]),
            language_id: "css".into(),
            extensions: s(&[".css", ".scss", ".less"]),
            language_ids: css_langs,
            about: "CSS, SCSS and Less".into(),
            install: Some("npm install -g vscode-langservers-extracted".into()),
            update: Some("npm install -g vscode-langservers-extracted@latest".into()),
            repo: Some("hrsh7th/vscode-langservers-extracted".into()),
            version_args: None,
            reload_patterns: vec![],
            needs_patterns: vec![],
            settings: Some(json!({
                "css": { "validate": true, "completion": { "triggerPropertyValueCompletion": true, "completePropertyWithSemicolon": true }, "hover": { "documentation": true, "references": true } },
                "scss": { "validate": true, "completion": { "triggerPropertyValueCompletion": true, "completePropertyWithSemicolon": true }, "hover": { "documentation": true, "references": true } },
                "less": { "validate": true, "completion": { "triggerPropertyValueCompletion": true, "completePropertyWithSemicolon": true }, "hover": { "documentation": true, "references": true } }
            })),
            initialization_options: Some(json!({ "provideFormatter": true })),
            pull_diagnostics: false,
            tools: s(&["node"]),
            tools_optional: vec![],
            project_checks: vec![],
            instead_for: vec![],
            beside_for: vec![],
            forwards: None,
        },
        LanguageServerSpec {
            name: "json".into(),
            command: "vscode-json-language-server".into(),
            args: s(&["--stdio"]),
            language_id: "json".into(),
            extensions: s(&[".json"]),
            language_ids: BTreeMap::new(),
            about: "JSON with schema validation".into(),
            install: Some("npm install -g vscode-langservers-extracted".into()),
            update: Some("npm install -g vscode-langservers-extracted@latest".into()),
            repo: Some("hrsh7th/vscode-langservers-extracted".into()),
            version_args: None,
            reload_patterns: vec![],
            needs_patterns: vec![],
            settings: None,
            initialization_options: Some(json!({ "provideFormatter": true })),
            pull_diagnostics: false,
            tools: s(&["node"]),
            tools_optional: vec![],
            project_checks: vec![],
            instead_for: vec![],
            beside_for: vec![],
            forwards: None,
        },
        LanguageServerSpec {
            name: "markdown".into(),
            command: "marksman".into(),
            args: s(&["server"]),
            language_id: "markdown".into(),
            extensions: s(&[".md"]),
            language_ids: BTreeMap::new(),
            about: "Markdown links and headings".into(),
            install: None,
            update: None,
            repo: Some("artempyanykh/marksman".into()),
            version_args: Some(s(&["--version"])),
            reload_patterns: vec![],
            needs_patterns: vec![],
            settings: None,
            initialization_options: None,
            pull_diagnostics: false,
            tools: vec![],
            tools_optional: vec![],
            project_checks: vec![],
            instead_for: vec![],
            beside_for: vec![],
            forwards: None,
        },
        LanguageServerSpec {
            name: "d".into(),
            command: "serve-d".into(),
            args: vec![],
            language_id: "d".into(),
            extensions: s(&[".d", ".di"]),
            language_ids: BTreeMap::new(),
            about: "D language server based on DCD and D-Scanner".into(),
            install: platform_choice(
                Some(
                    "powershell -NoProfile -ExecutionPolicy Bypass -Command \"$ErrorActionPreference='Stop'; $dir=Join-Path $env:LOCALAPPDATA 'HexRS\\toolchains\\serve-d'; New-Item -ItemType Directory -Force -Path $dir | Out-Null; $rel=Invoke-RestMethod 'https://api.github.com/repos/Pure-D/serve-d/releases/latest'; $asset=$rel.assets | Where-Object { $_.name -match 'windows-x86_64.*\\.zip$' } | Select-Object -First 1; if (-not $asset) { throw 'No Windows x86_64 serve-d zip found' }; $zip=Join-Path $env:TEMP $asset.name; Invoke-WebRequest -Uri $asset.browser_download_url -OutFile $zip; Expand-Archive -Path $zip -DestinationPath $dir -Force; Remove-Item $zip -Force; Write-Host ('Installed serve-d to ' + $dir)\"",
                ),
                None,
                None,
            ),
            update: platform_choice(
                Some(
                    "powershell -NoProfile -ExecutionPolicy Bypass -Command \"$ErrorActionPreference='Stop'; $dir=Join-Path $env:LOCALAPPDATA 'HexRS\\toolchains\\serve-d'; New-Item -ItemType Directory -Force -Path $dir | Out-Null; $rel=Invoke-RestMethod 'https://api.github.com/repos/Pure-D/serve-d/releases/latest'; $asset=$rel.assets | Where-Object { $_.name -match 'windows-x86_64.*\\.zip$' } | Select-Object -First 1; if (-not $asset) { throw 'No Windows x86_64 serve-d zip found' }; $zip=Join-Path $env:TEMP $asset.name; Invoke-WebRequest -Uri $asset.browser_download_url -OutFile $zip; Expand-Archive -Path $zip -DestinationPath $dir -Force; Remove-Item $zip -Force; Write-Host ('Updated serve-d in ' + $dir)\"",
                ),
                None,
                None,
            ),
            repo: Some("Pure-D/serve-d".into()),
            version_args: Some(s(&["--version"])),
            reload_patterns: s(&["dub.json", "dub.sdl"]),
            needs_patterns: vec![],
            settings: Some(json!({ "d": { "lintOnFileOpen": "always", "projectImportPaths": ["{root}"] } })),
            initialization_options: None,
            pull_diagnostics: false,
            tools: s(&["dcompiler"]),
            tools_optional: vec![],
            project_checks: s(&["dub-project"]),
            instead_for: vec![],
            beside_for: vec![],
            forwards: None,
        },
        LanguageServerSpec {
            name: "yaml".into(),
            command: "yaml-language-server".into(),
            args: s(&["--stdio"]),
            language_id: "yaml".into(),
            extensions: s(&[".yaml", ".yml"]),
            language_ids: BTreeMap::new(),
            about: "YAML with schema validation".into(),
            install: Some("npm install -g yaml-language-server".into()),
            update: Some("npm install -g yaml-language-server@latest".into()),
            repo: None,
            version_args: None,
            reload_patterns: vec![],
            needs_patterns: vec![],
            settings: None,
            initialization_options: None,
            pull_diagnostics: false,
            tools: s(&["node"]),
            tools_optional: vec![],
            project_checks: vec![],
            instead_for: vec![],
            beside_for: vec![],
            forwards: None,
        },
        LanguageServerSpec {
            name: "go".into(),
            command: "gopls".into(),
            args: vec![],
            language_id: "go".into(),
            extensions: s(&[".go"]),
            language_ids: BTreeMap::new(),
            about: "Go language server".into(),
            install: Some("go install golang.org/x/tools/gopls@latest".into()),
            update: Some("go install golang.org/x/tools/gopls@latest".into()),
            repo: None,
            version_args: Some(s(&["version"])),
            reload_patterns: s(&["go.mod", "go.work"]),
            needs_patterns: vec![],
            settings: None,
            initialization_options: None,
            pull_diagnostics: false,
            tools: s(&["go"]),
            tools_optional: vec![],
            project_checks: s(&["go-module"]),
            instead_for: vec![],
            beside_for: vec![],
            forwards: None,
        },
        LanguageServerSpec {
            name: "java".into(),
            command: "jdtls".into(),
            args: vec![],
            language_id: "java".into(),
            extensions: s(&[".java"]),
            language_ids: BTreeMap::new(),
            about: "Eclipse JDT language server for Java. Requires JDK 21 or later.".into(),
            install: platform_choice(None, Some("brew install jdtls"), None),
            update: platform_choice(None, Some("brew upgrade jdtls"), None),
            repo: Some("eclipse-jdtls/eclipse.jdt.ls".into()),
            version_args: None,
            reload_patterns: vec![],
            needs_patterns: vec![],
            settings: None,
            // Without this a changed `pom.xml` or `build.gradle` counts only after a question that Hex doesn't show.
            initialization_options: Some(json!({ "settings": { "java": { "configuration": { "updateBuildConfiguration": "automatic" } } } })),
            pull_diagnostics: false,
            tools: s(&["jdk"]),
            tools_optional: vec![],
            project_checks: vec![],
            instead_for: vec![],
            beside_for: vec![],
            forwards: None,
        },
        LanguageServerSpec {
            name: "rust".into(),
            command: "rust-analyzer".into(),
            args: vec![],
            language_id: "rust".into(),
            extensions: s(&[".rs"]),
            language_ids: BTreeMap::new(),
            about: "rust-analyzer, installed with rustup".into(),
            install: Some("rustup component add rust-analyzer".into()),
            update: Some("rustup update".into()),
            repo: None,
            version_args: Some(s(&["--version"])),
            reload_patterns: s(&["Cargo.toml"]),
            needs_patterns: vec![],
            settings: None,
            initialization_options: None,
            pull_diagnostics: false,
            tools: s(&["rustup"]),
            tools_optional: vec![],
            project_checks: vec![],
            instead_for: vec![],
            beside_for: vec![],
            forwards: None,
        },
        LanguageServerSpec {
            name: "bash".into(),
            command: "bash-language-server".into(),
            args: s(&["start"]),
            language_id: "shellscript".into(),
            extensions: s(&[".sh", ".bash"]),
            language_ids: BTreeMap::new(),
            about: "Bash and shell scripts. Uses ShellCheck when installed.".into(),
            install: Some("npm install -g bash-language-server".into()),
            update: Some("npm install -g bash-language-server@latest".into()),
            repo: Some("bash-lsp/bash-language-server".into()),
            version_args: Some(s(&["--version"])),
            reload_patterns: vec![],
            needs_patterns: vec![],
            settings: None,
            initialization_options: None,
            pull_diagnostics: false,
            tools: s(&["node"]),
            tools_optional: s(&["shellcheck"]),
            project_checks: vec![],
            instead_for: vec![],
            beside_for: vec![],
            forwards: None,
        },
        LanguageServerSpec {
            name: "toml".into(),
            command: "taplo".into(),
            args: s(&["lsp", "stdio"]),
            language_id: "toml".into(),
            extensions: s(&[".toml"]),
            language_ids: BTreeMap::new(),
            about: "TOML files such as Cargo.toml and pyproject.toml".into(),
            install: Some("cargo install taplo-cli --locked --features lsp".into()),
            update: Some("cargo install taplo-cli --locked --features lsp --force".into()),
            repo: Some("tamasfe/taplo".into()),
            version_args: Some(s(&["--version"])),
            reload_patterns: vec![],
            needs_patterns: vec![],
            settings: None,
            initialization_options: None,
            pull_diagnostics: false,
            tools: s(&["cargo"]),
            tools_optional: vec![],
            project_checks: vec![],
            instead_for: vec![],
            beside_for: vec![],
            forwards: None,
        },
        LanguageServerSpec {
            name: "docker".into(),
            command: "docker-langserver".into(),
            args: s(&["--stdio"]),
            language_id: "dockerfile".into(),
            extensions: s(&[".dockerfile", ".containerfile"]),
            language_ids: BTreeMap::new(),
            about: "Dockerfile and Containerfile".into(),
            install: Some("npm install -g dockerfile-language-server-nodejs".into()),
            update: Some("npm install -g dockerfile-language-server-nodejs@latest".into()),
            repo: Some("rcjsuen/dockerfile-language-server-nodejs".into()),
            version_args: None,
            reload_patterns: vec![],
            needs_patterns: vec![],
            settings: None,
            initialization_options: None,
            pull_diagnostics: false,
            tools: s(&["node"]),
            tools_optional: vec![],
            project_checks: vec![],
            instead_for: vec![],
            beside_for: vec![],
            forwards: None,
        },
        LanguageServerSpec {
            name: "svelte".into(),
            command: "svelteserver".into(),
            args: s(&["--stdio"]),
            language_id: "svelte".into(),
            extensions: s(&[".svelte"]),
            language_ids: BTreeMap::new(),
            about: "Svelte components".into(),
            install: Some("npm install -g svelte-language-server".into()),
            update: Some("npm install -g svelte-language-server@latest".into()),
            repo: None,
            version_args: None,
            reload_patterns: vec![],
            needs_patterns: vec![],
            settings: None,
            initialization_options: None,
            pull_diagnostics: false,
            tools: s(&["node"]),
            tools_optional: vec![],
            project_checks: vec![],
            instead_for: vec![],
            beside_for: vec![],
            forwards: None,
        },
        // The servers of stacks have no files of their own. The table of stacks says in which projects they are used.
        LanguageServerSpec {
            name: "vue".into(),
            command: "vue-language-server".into(),
            args: s(&["--stdio"]),
            language_id: "vue".into(),
            extensions: s(&[".vue"]),
            language_ids: BTreeMap::new(),
            about: "Vue components".into(),
            install: Some("npm install -g @vue/language-server @vtsls/language-server".into()),
            update: Some("npm install -g @vue/language-server@latest @vtsls/language-server@latest".into()),
            repo: Some("vuejs/language-tools".into()),
            version_args: Some(s(&["--version"])),
            reload_patterns: s(&["tsconfig.json", "jsconfig.json"]),
            needs_patterns: vec![],
            settings: None,
            initialization_options: None,
            pull_diagnostics: false,
            tools: s(&["node"]),
            tools_optional: vec![],
            project_checks: s(&["tsconfig"]),
            instead_for: vec![],
            beside_for: vec![],
            forwards: Some(Forwards {
                asks: "tsserver/request".into(),
                answers: "tsserver/response".into(),
                to: "vtsls".into(),
                command: "typescript.tsserverRequest".into(),
            }),
        },
        LanguageServerSpec {
            name: "vtsls".into(),
            command: "vtsls".into(),
            args: s(&["--stdio"]),
            language_id: "typescript".into(),
            extensions: vec![],
            language_ids: vue_langs,
            about: "TypeScript in projects that use Vue. The compiler of TypeScript 7 doesn't read components yet.".into(),
            install: Some("npm install -g @vtsls/language-server".into()),
            update: Some("npm install -g @vtsls/language-server@latest".into()),
            repo: Some("yioneko/vtsls".into()),
            version_args: Some(s(&["--version"])),
            reload_patterns: s(&["tsconfig.json", "jsconfig.json"]),
            needs_patterns: vec![],
            settings: Some(json!({
                "vtsls": { "tsserver": { "globalPlugins": [{
                    "name": "@vue/typescript-plugin",
                    "location": "{package @vue/language-server of vue-language-server}",
                    "languages": ["vue"],
                    "configNamespace": "typescript",
                    "enableForWorkspaceTypeScriptVersions": true
                }] } }
            })),
            initialization_options: None,
            pull_diagnostics: false,
            tools: s(&["node"]),
            tools_optional: vec![],
            project_checks: s(&["tsconfig"]),
            instead_for: s(&[".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs", ".mts", ".cts"]),
            beside_for: s(&[".vue"]),
            forwards: None,
        },
        LanguageServerSpec {
            name: "angular".into(),
            command: "ngserver".into(),
            args: s(&[
                "--stdio",
                "--tsProbeLocations",
                "{package @angular/language-server of ngserver}",
                "--ngProbeLocations",
                "{package @angular/language-server of ngserver}",
            ]),
            language_id: "typescript".into(),
            extensions: vec![],
            language_ids: [(".html".to_owned(), "html".to_owned())].into(),
            about: "Templates of Angular".into(),
            install: Some("npm install -g @angular/language-server".into()),
            update: Some("npm install -g @angular/language-server@latest".into()),
            repo: Some("angular/angular".into()),
            version_args: None,
            reload_patterns: s(&["tsconfig.json"]),
            needs_patterns: vec![],
            settings: None,
            initialization_options: None,
            pull_diagnostics: false,
            tools: s(&["node"]),
            tools_optional: vec![],
            project_checks: s(&["tsconfig"]),
            instead_for: vec![],
            beside_for: s(&[".html", ".ts"]),
            forwards: None,
        },
        LanguageServerSpec {
            name: "tailwind".into(),
            command: "tailwindcss-language-server".into(),
            args: s(&["--stdio"]),
            language_id: "html".into(),
            extensions: vec![],
            language_ids: tailwind_langs,
            about: "Classes of Tailwind CSS".into(),
            install: Some("npm install -g @tailwindcss/language-server".into()),
            update: Some("npm install -g @tailwindcss/language-server@latest".into()),
            repo: Some("tailwindlabs/tailwindcss-intellisense".into()),
            version_args: None,
            reload_patterns: vec![],
            needs_patterns: vec![],
            settings: Some(json!({ "tailwindCSS": { "validate": true, "includeLanguages": {} }, "editor": { "tabSize": 2 } })),
            initialization_options: None,
            pull_diagnostics: false,
            tools: s(&["node"]),
            tools_optional: vec![],
            project_checks: vec![],
            instead_for: vec![],
            beside_for: s(&[".html", ".htm", ".css", ".scss", ".less", ".js", ".jsx", ".ts", ".tsx", ".mjs", ".vue", ".svelte", ".astro"]),
            forwards: None,
        },
    ]
}

/// Built-in DAP debug adapter specs matching Hex's C# `HexDebugging` backends.
pub fn default_debug_adapters() -> Vec<DebugAdapterSpec> {
    vec![
        DebugAdapterSpec {
            id: "netcoredbg".into(),
            display_name: "CoreCLR (netcoredbg)".into(),
            dap_kind: CORECLR.into(),
            command: "netcoredbg".into(),
            args: s(&["--interpreter=vscode"]),
            extensions: s(&[".cs", ".fs", ".csproj", ".fsproj", ".dll"]),
            install_hint: "Install Samsung netcoredbg or set debugger_path in the settings.".into(),
        },
        DebugAdapterSpec {
            id: "debugpy".into(),
            display_name: "Python (debugpy)".into(),
            dap_kind: PYTHON.into(),
            command: if cfg!(windows) { "python" } else { "python3" }.into(),
            args: s(&["-m", "debugpy.adapter"]),
            extensions: s(&[".py", ".pyi"]),
            install_hint: "pip install debugpy".into(),
        },
        DebugAdapterSpec {
            id: "lldb-dap".into(),
            display_name: "Native (lldb-dap)".into(),
            dap_kind: LLDB_DAP.into(),
            command: "lldb-dap".into(),
            args: vec![],
            extensions: s(&[".rs", ".c", ".h", ".cpp", ".hpp", ".cc", ".cxx", ".d"]),
            install_hint: "Install LLVM and add lldb-dap to PATH.".into(),
        },
        DebugAdapterSpec {
            id: "js-debug".into(),
            display_name: "JavaScript (js-debug)".into(),
            dap_kind: NODE.into(),
            // Its script is what `super::debuggers` looks for, and Node runs that.
            command: "dapDebugServer.js".into(),
            args: vec![],
            extensions: s(&[".js", ".mjs", ".cjs", ".ts", ".mts", ".cts", ".jsx", ".tsx"]),
            install_hint: "Requires Node.js and js-debug, the JavaScript debugger of VS Code.".into(),
        },
        DebugAdapterSpec {
            id: "delve".into(),
            display_name: "Go (Delve)".into(),
            dap_kind: DELVE.into(),
            command: "dlv".into(),
            args: s(&["dap", &format!("--client-addr=127.0.0.1:{ADAPTER_PORT}")]),
            extensions: s(&[".go"]),
            install_hint: "Install Delve with `go install github.com/go-delve/delve/cmd/dlv@latest`.".into(),
        },
        DebugAdapterSpec {
            id: super::java::DEBUGGER.into(),
            display_name: "Java (java-debug)".into(),
            dap_kind: JAVA.into(),
            // The language server loads this file, so it is no program.
            command: "com.microsoft.java.debug.plugin.jar".into(),
            args: vec![],
            extensions: s(&[".java"]),
            install_hint: "Requires java-debug, the Java debugger of VS Code, and the Java language server.".into(),
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn npm_installs_for_one_user_where_everybody_needs_root() {
        let catalog = ServerCatalog::default();
        let commands: Vec<&String> = catalog.servers.iter().flat_map(|server| [&server.install, &server.update]).flatten().collect();
        let of_npm = commands.iter().filter(|command| command.starts_with("npm install"));
        assert!(of_npm.clone().count() > 10);
        assert!(of_npm.clone().all(|command| command.contains("--prefix \"$HOME/.local\"") == cfg!(target_os = "linux")));
    }

    #[cfg(windows)]
    #[test]
    fn listed_folders_have_the_commands_the_system_finds() {
        let mut listed = ListedDirs::default();
        let catalog = ServerCatalog::default();
        for command in catalog
            .servers
            .iter()
            .map(|spec| catalog.command_for(spec))
            .chain(["cargo", "git", "GIT", "git.exe", "cmd", "powershell", "sh", "", "no-such"])
        {
            assert_eq!(listed.locate(command), locate_on_path(command), "{command}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn the_search_path_of_windows_is_read_without_its_names_in_percent_signs() {
        let folders = windows_search_path();
        let system = std::path::PathBuf::from(std::env::var_os("SystemRoot").expect("every Windows has it")).join("system32");
        assert!(folders.iter().any(|folder| folder.eq_ignore_ascii_case(&system.to_string_lossy())), "{folders:?}");
        assert!(!folders.iter().any(|folder| folder.to_ascii_lowercase().contains("%systemroot%")), "{folders:?}");
    }

    #[test]
    fn locate_in_dirs_takes_the_shim_of_npm_that_the_system_can_start() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!("hex_locate_pathext_{nanos}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let sh_shim = dir.join("pyright-langserver");
        std::fs::write(&sh_shim, "#!/bin/sh\n").unwrap();
        let cmd_shim = dir.join("pyright-langserver.cmd");
        std::fs::write(&cmd_shim, "@echo off\r\n").unwrap();

        let found = locate_in_dirs("pyright-langserver", std::slice::from_ref(&dir));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(found, Some(if cfg!(windows) { cmd_shim } else { sh_shim }));
    }
}
