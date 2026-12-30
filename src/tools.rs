//! Development tools module for native Rust Hex (`hex-ide`).
//!
//! Covers Hex's C# tooling surfaces built directly on `horizon-tooling`:
//! - [`catalog`]: language server & debug adapter catalog (all 18 entries from `language_servers.hor`),
//!   prerequisite tool checks, PATH lookup (no process execution), and project discovery.
//! - [`lsp`]: real LSP lifecycle, debounced document sync (`0.3s`), completion, hover,
//!   signature help, go-to-definition, references, symbols, folding, code lenses, inlay hints,
//!   highlights, rename, formatting, code actions, pull/push diagnostics, and reload scheduling.
//! - [`debug`]: real DAP session controller, persistent breakpoints (enabled, condition, hit count,
//!   log point), function/exception/data/instruction breakpoints, stepping, threads, call stack,
//!   scopes, variables, watches, console eval, modules, memory, disassembly, and copy-call-stack.
//! - [`tasks`]: workspace `tasks.hor` discovery, caching, parsing, lossless declaration replacement
//!   (`TasksFileText`), dependency chain resolution, shell command lines, and suggested default tasks.
//! - [`output`]: bounded Build / Tasks / Language Servers / Debug output channels and compiler
//!   problem extraction (rustc, dotnet/msbuild, gcc/clang, python) feeding the Problems panel.
//! - [`debug_panel`]: the view Run and Debug of the side panel ([`DebugPanel`]).
//! - [`problems_panel`]: the list of problems ([`ProblemsPanel`]).
//!
//! Defaults are cheap, in-memory, and side-effect-free. Nothing starts a language server,
//! debug adapter, build task, or network request until explicitly invoked by the host.

pub mod addresses;
pub mod arguments;
pub mod browser;
pub mod page_server;
pub mod built;
pub mod cargo;
pub mod catalog;
pub mod data_tip;
pub mod debug;
pub mod debug_console;
pub mod debug_panel;
pub mod debug_tools;
pub mod debuggers;
pub mod dotnet;
pub mod explain;
pub mod hidl;
pub mod hidl_ext;
pub mod hidl_values;
pub mod java;
pub mod languages;
pub mod launch;
pub mod lifecycle;
pub mod lsp;
pub mod lsp_results;
pub mod node;
pub mod output;
pub mod places;
pub mod problems;
pub mod checked;
pub mod cmake;
pub mod problems_panel;
pub mod programs;
pub mod project_commands;
pub mod python;
pub mod ribbon;
pub mod setup_flow;
pub(crate) mod shell_help;
pub mod stacks;
pub mod targets;
pub mod task_picker;
pub mod tasks;
pub mod time_travel;
pub mod timeline;
pub mod wanted;
pub mod why_card;

use horizon::core::diagnostics::SlowRender;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use horizon_text::TextStamp;
use horizon_tooling::{
    ColorPresentationParams, ColorPresentationRequest, CompletionTrigger, CustomError,
    CustomRequest, DOCUMENT_COLOR_PROVIDER, DOCUMENT_LINK_PROVIDER, DocumentColorRequest,
    DocumentLink, DocumentLinkRequest, DocumentLinkResolveRequest, DocumentRequestParams,
    FileChange, HidlCapabilities, HidlCapabilitiesRequest, INLINE_VALUE_PROVIDER,
    InlineValueParams, InlineValueRequest, LiveValuesParams, LiveValuesRequest, LanguageServer, LspColor, LspRange,
    decode_result, encode_params, is_no_session,
};
use horizon_ui::editor::CodeEditor;
use serde_json::{Map, Value, json};

use self::lsp::RequestId;
use self::programs::Real;
use crate::bridge::{
    AppAction, BottomTab, CommandDescriptor, DiagnosticItem, DocumentLocation, SidebarView,
};

pub use catalog::{
    DebugAdapterSpec, DiscoveredTarget, LanguageServerSpec, ProjectKind, ProjectSummary,
    ServerAvailability, ServerCatalog, ToolRequirement, default_debug_adapters,
    default_server_catalog, default_tool_requirements, find_version, is_newer_version,
    locate_on_path, pick_solution, root_satisfies_needs, same_version,
};
pub use debug::{
    BreakpointSpec, DapAnswer, DapAttachOptions, DapEvaluation, DapEvent, DapEventKind, DapFrame,
    DapFunctionBreakpoint, DapHitCondition, DapLaunchOptions, DapModule, DapScope, DapSource,
    DapState, DapThread, DapVariable, DebugCompleted, DebugLaunchConfig, DebugManager,
    DebugManagerEvent, DebugRequestKind, WatchEntry,
};
pub use debug::{FixFailure, FixReport, parse_hit_condition};
pub use debug_console::{
    ConsoleCommand, ConsoleEntry, ConsoleEntryKind, DebugConsole, console_help,
    parse_console_line,
};
pub use hidl::{
    HIDL_ADAPTER_ID, HIDL_COMMAND, HIDL_SERVER_NAME, HorDialect, classify_hor, hidl_adapter,
    hidl_spec, resolve_hidl_binary,
};
pub use hidl_ext::{
    ExtensionEvent, ExtensionRefusal, ExtensionRoute, KnowledgeAck, UpdateKnowledgeRequest,
};
pub use hidl_values::{HidlValues, ValueRow, ValuesSource};
pub use launch::{
    DebugPlan, HidlSource, HidlStatus, LaunchConfiguration, LaunchOrigin, LaunchRefusal,
    LaunchState, RunPlan, RunSource, kind_label,
};
pub use lifecycle::{
    AddedServerSpec, DocumentLifecycleOutcome, MissingServerNotice, ServerPolicy, ServerSelection,
    association_language_for, merge_json, select_server, server_root_for, set_nested_setting,
    solution_for_root, strip_backup_suffix,
};
pub use lsp::{
    Edited, ExtensionTarget, LINT_DELAY_MS, LspCodeAction, LspCodeLens, LspCompleted, LspCompletions,
    LspDiagnostic, LspEvent, LspExtensionDone, LspFoldingRange, LspHighlight, LspInlayHint,
    LspManager, LspPlace, LspRenamePreparation, LspRequestError, LspRequestKind, LspSignatureHelp,
    LspSymbol, LspTextEdit, LspWorkspaceEdit, LspWorkspaceSymbol, MAX_EXTENSIONS_IN_FLIGHT,
    RELOAD_DELAY_MS, RunningServerInfo,
};
pub use lsp_results::LspExtra;
pub use output::{
    DEFAULT_MAX_LINES, OutputChannel, OutputChannelId, OutputLine, OutputManager, OutputStream,
    count_diagnostics, extract_problems, merge_diagnostics,
};
pub use problems::{
    code_after, code_of, dedupe as dedupe_problems, extra_problems, read_build_problems, said_live,
};
pub use task_picker::{
    PickerGroup, RUN_COMMAND_PREFIX, TaskEntry, is_watch, task_for_run_command,
};
pub use tasks::{
    HexTask, TASKS_FILE, TaskGroup, TaskManager, TaskPlan, TaskRunState, TaskTerminal,
    chain_command_line, parse_tasks_hor, tasks_file_replace, tasks_file_span,
};
pub use timeline::{MarkerKind, PlacedMarker, TimelineView};
pub use debug_panel::{DebugPanel, DebugViewAction, Start, apply_debug_actions};
pub use checked::{Checked, Help, Look};
pub use problems_panel::{Problems, ProblemsPanel};

/// Result returned by [`Tools::poll`] so the app host can route UI updates without tight coupling.
#[derive(Debug, Default)]
pub struct ToolsUpdate {
    pub lsp_events: Vec<LspEvent>,
    pub debug_events: Vec<DebugManagerEvent>,
    pub actions: Vec<AppAction>,
    pub diagnostics_changed: bool,
    /// Results of requests of a server's own ([`Tools::extension_request`], `hidl/*`). They are
    /// not repeated in `lsp_events`.
    pub extensions: Vec<ExtensionEvent>,
}

/// Top-level Hex development tools controller owned by `HexApp`.
///
/// `Tools::default()` performs zero filesystem I/O, zero process spawning, and zero network access.
#[derive(Debug)]
pub struct Tools {
    pub catalog: ServerCatalog,
    pub policy: ServerPolicy,
    pub lsp: LspManager,
    pub debug: DebugManager,
    pub tasks: TaskManager,
    pub output: OutputManager,
    /// What the HIDL values pane shows: the stopped session's variables and `hidl/liveValues`.
    pub hidl_values: HidlValues,
    /// What the HIDL server said it can do (`hidl/capabilities`), once asked.
    hidl_capabilities: Option<HidlCapabilities>,
    launch: LaunchState,
    /// Which Python somebody chose for a folder, by [`crate::settings::workspace_trust_key`].
    pub chosen_pythons: BTreeMap<String, String>,
    build_problems: Vec<DiagnosticItem>,
    workspace_root: Option<PathBuf>,
    workspace_roots: Vec<PathBuf>,
    selected_solution: Option<PathBuf>,
    missing_said: HashSet<String>,
    missing_notices: Vec<MissingServerNotice>,
    /// The open files that no server has, and why.
    unserved: HashMap<String, checked::Unserved>,
    /// The documents whose server waits for what rustup says about it.
    asked: Vec<Asked>,
    /// The servers of pages without one of their own, by the folder.
    pages: Mutex<BTreeMap<PathBuf, page_server::Served>>,
}

/// A document whose server is a program of rustup's that may only stand in for the real one.
#[derive(Debug)]
struct Asked {
    document: PathBuf,
    program: PathBuf,
    /// The project it was asked for, if that is trusted.
    folder: Option<PathBuf>,
}

impl Default for Tools {
    /// The built-in catalog plus the HIDL server entry. In-memory only: nothing is located,
    /// started or read until the host asks.
    fn default() -> Self {
        let mut catalog = ServerCatalog::default();
        catalog.register_server(hidl_spec(HIDL_COMMAND, Vec::new()));
        catalog.register_adapter(hidl_adapter(HIDL_COMMAND));
        Self {
            catalog,
            policy: ServerPolicy::default(),
            lsp: LspManager::default(),
            debug: DebugManager::default(),
            tasks: TaskManager::default(),
            output: OutputManager::default(),
            hidl_values: HidlValues::new(),
            hidl_capabilities: None,
            launch: LaunchState::default(),
            chosen_pythons: BTreeMap::new(),
            build_problems: Vec::new(),
            workspace_root: None,
            workspace_roots: Vec::new(),
            selected_solution: None,
            missing_said: HashSet::new(),
            missing_notices: Vec::new(),
            unserved: HashMap::new(),
            asked: Vec::new(),
            pages: Mutex::default(),
        }
    }
}

impl Tools {
    pub fn new() -> Self {
        Self::default()
    }

    /// Updates workspace roots without starting servers or executing tasks.
    pub fn set_workspace_roots(&mut self, root: Option<PathBuf>, additional: Vec<PathBuf>) {
        self.workspace_root = root.clone();
        let mut all = Vec::new();
        if let Some(r) = root {
            all.push(r);
        }
        for r in additional {
            if !all.contains(&r) {
                all.push(r);
            }
        }
        self.workspace_roots = all;
    }

    pub fn workspace_root(&self) -> Option<&Path> {
        self.workspace_root.as_deref()
    }

    pub fn workspace_roots(&self) -> &[PathBuf] {
        &self.workspace_roots
    }

    /// The Python that runs the files of `place`, a file or a folder. Everything that starts one asks here: runs, the debugger, tests,
    /// builds and notebooks.
    #[must_use]
    pub fn python_for(&self, place: &Path) -> python::Interpreter {
        self.pythons().for_place(place)
    }

    /// The same for other threads, as it is now.
    #[must_use]
    pub fn pythons(&self) -> python::Pythons {
        python::Pythons { chosen: self.chosen_pythons.clone(), roots: self.workspace_roots.clone(), trusted: self.policy.trusted_folders.clone() }
    }

    /// Whether `pythons` is still what [`Self::pythons`] says.
    #[must_use]
    pub fn has_pythons(&self, pythons: &python::Pythons) -> bool {
        pythons.chosen == self.chosen_pythons && pythons.roots == self.workspace_roots && pythons.trusted == self.policy.trusted_folders
    }

    /// Fills the token of a server's settings that stands for the Python of its folder, and gives the server of Java its debugger.
    fn made_whole(&self, mut spec: LanguageServerSpec, root: &Path) -> LanguageServerSpec {
        if spec.language_id == java::LANGUAGE {
            java::load_debugger(&mut spec, self.debug_adapter_paths().get(java::DEBUGGER).map(String::as_str));
        }
        let folder_of = |package: &str, command: &str| {
            let place = places::place_of(self.policy.command_override(command).unwrap_or(command))?;
            Some(node::package_of(&place, package)?.to_string_lossy().into_owned())
        };
        if let Some(settings) = &mut spec.settings {
            let path = || self.python_for(root).path().map(|path| path.to_string_lossy().into_owned());
            catalog::replace_python_token(settings, &path);
            catalog::replace_package_tokens(settings, &folder_of);
        }
        for argument in &mut spec.args {
            catalog::replace_package_token(argument, &folder_of);
        }
        spec
    }

    pub fn set_selected_solution(&mut self, solution: Option<PathBuf>) {
        self.selected_solution = solution;
    }

    /// Replaces the language-server policy and syncs command overrides without spawning anything.
    pub fn set_server_policy(&mut self, policy: ServerPolicy) {
        for (name, path) in &policy.server_paths {
            if !path.is_empty() {
                self.catalog
                    .set_command_override(name.clone(), path.clone());
            }
        }
        self.policy = policy;
    }

    /// Trusts the open folders, or no longer.
    pub fn trust_workspace(&mut self, trusted: bool) {
        for root in &self.workspace_roots {
            self.policy.set_trust(root, trusted);
        }
    }

    /// Whether every open folder is trusted. Without one there is nothing that could be.
    pub fn is_workspace_trusted(&self) -> bool {
        !self.workspace_roots.is_empty() && self.workspace_roots.iter().all(|root| self.policy.trusts(root))
    }

    /// The open folder that `place` lies in, if it isn't trusted.
    pub fn untrusted_folder_of(&self, place: &Path) -> Option<PathBuf> {
        let around = self.workspace_roots.iter().find(|root| lifecycle::lies_in(place, root))?;
        (!self.policy.trusts(around)).then(|| around.clone())
    }

    pub fn set_server_enabled(&mut self, name: &str, enabled: bool) {
        self.policy.set_server_enabled(name, enabled);
        if !enabled {
            let keys: Vec<String> = self
                .lsp
                .running_servers()
                .into_iter()
                .filter(|s| s.name.eq_ignore_ascii_case(name))
                .map(|s| s.key)
                .collect();
            for key in keys {
                self.lsp.stop_server(&key);
            }
        }
    }

    pub fn quiet_missing_server(&mut self, name: &str) {
        self.policy.quiet_missing_server(name);
    }

    pub fn forget_missing_notices(&mut self) {
        self.missing_said.clear();
        self.missing_notices.clear();
    }

    pub fn missing_notices(&self) -> &[MissingServerNotice] {
        &self.missing_notices
    }

    /// Points the HIDL entry at a specific command (empty `args` means `lsp --stdio`).
    /// `Tools::default()` already registers `hidl` resolved from settings, next to the running
    /// executable, or on `PATH`; call this only to override that. Does NOT spawn the server and
    /// keeps the explicit opt-in under untrusted workspaces.
    pub fn register_hidl_server(&mut self, command: impl Into<String>, args: Vec<String>) {
        let mut spec = hidl_spec(command, args);
        if let Some(existing) = self.catalog.server(HIDL_SERVER_NAME) {
            spec.initialization_options = existing.initialization_options.clone();
        }
        self.catalog.register_server(spec);
    }

    /// Sets the HIDL `initializationOptions` (`packageRoots`, `hostBindings`, `contracts`,
    /// `locales`, `assets`, `themeColors`, `goldenTests`, `gitRefs`, `runtimeEvidence`). Applies
    /// to servers started after the call; a running server keeps the options it started with.
    pub fn set_hidl_initialization_options(&mut self, options: Option<&serde_json::Value>) {
        let Some(mut spec) = self.catalog.server(HIDL_SERVER_NAME).cloned() else {
            return;
        };
        spec.initialization_options = Some(hidl::initialization_options(options));
        self.catalog.register_server(spec);
    }

    /// Where the HIDL binary resolves right now (configured command, sibling of the running
    /// executable, then `PATH`). Read-only file checks; never executes it.
    pub fn hidl_binary(&self) -> Option<PathBuf> {
        let configured = self
            .policy
            .command_override(HIDL_SERVER_NAME)
            .map(str::to_owned)
            .or_else(|| {
                self.catalog
                    .server(HIDL_SERVER_NAME)
                    .map(|spec| self.catalog.command_for(spec).to_owned())
            });
        resolve_hidl_binary(configured.as_deref())
    }

    // -----------------------------------------------------------------------
    // Requests of a server's own (protocol extensions) and the HIDL designer hooks

    /// Whether a server may be asked anything now: switched on, and either the workspace is
    /// trusted or it runs, as it only does for a trusted folder.
    fn extension_gate(&self, server_name: &str) -> Result<(), ExtensionRefusal> {
        if !self.policy.is_server_enabled(server_name) {
            return Err(ExtensionRefusal::Disabled(server_name.to_owned()));
        }
        // Hex brings the server of HIDL itself and starts it in every folder.
        let runs = || self.lsp.running_servers().iter().any(|it| it.name == server_name);
        if server_name != HIDL_SERVER_NAME && !self.is_workspace_trusted() && !runs() {
            return Err(ExtensionRefusal::NotTrusted(server_name.to_owned()));
        }
        Ok(())
    }

    /// Sends a request of a server's own (a method its protocol extension names) to the servers
    /// `route` selects, behind the document's pending edits. Never starts a server, never blocks,
    /// and refuses a server the trust policy would not let start. One entry per server asked; the
    /// results arrive in [`ToolsUpdate::extensions`] as [`ExtensionEvent::Custom`].
    pub fn extension_request(
        &mut self,
        route: &ExtensionRoute,
        method: &str,
        params: Value,
    ) -> Vec<Result<RequestId, ExtensionRefusal>> {
        let gone = |what: String| ExtensionRefusal::Failed(CustomError::Stopped(what));
        match route {
            ExtensionRoute::Document(path) => {
                let Some(name) = self.lsp.server_name_of_document(path) else {
                    return vec![Err(gone(format!(
                        "no language server running for {}",
                        path.display()
                    )))];
                };
                if let Err(refusal) = self.extension_gate(&name) {
                    return vec![Err(refusal)];
                }
                vec![
                    self.lsp
                        .extension_request(ExtensionTarget::Document(path), method, params)
                        .map_err(ExtensionRefusal::from),
                ]
            }
            ExtensionRoute::Server(key) => {
                let Some(name) = self
                    .lsp
                    .running_servers()
                    .into_iter()
                    .find(|s| s.key == *key)
                    .map(|s| s.name)
                else {
                    return vec![Err(gone(format!("language server '{key}' isn't running")))];
                };
                if let Err(refusal) = self.extension_gate(&name) {
                    return vec![Err(refusal)];
                }
                vec![
                    self.lsp
                        .extension_request(ExtensionTarget::Server(key), method, params)
                        .map_err(ExtensionRefusal::from),
                ]
            }
            ExtensionRoute::Named(name) => {
                let keys = self.lsp.server_keys_named(name);
                if keys.is_empty() {
                    return vec![Err(gone(format!("no '{name}' language server is running")))];
                }
                if let Err(refusal) = self.extension_gate(name) {
                    return vec![Err(refusal)];
                }
                keys.iter()
                    .map(|key| {
                        self.lsp
                            .extension_request(ExtensionTarget::Server(key), method, params.clone())
                            .map_err(ExtensionRefusal::from)
                    })
                    .collect()
            }
        }
    }

    /// [`Tools::extension_request`] with the parameters typed by the request `R` promises.
    /// The designer calls this for an extension that lands later with its own `CustomRequest`,
    /// then reads the result with [`ExtensionEvent::decode`].
    pub fn request<R: CustomRequest>(
        &mut self,
        route: &ExtensionRoute,
        params: &R::Params,
    ) -> Vec<Result<RequestId, ExtensionRefusal>> {
        match encode_params::<R>(params) {
            Ok(value) => self.extension_request(route, R::METHOD, value),
            Err(error) => vec![Err(error.into())],
        }
    }

    /// Cancels a request of a server's own; its event then carries [`CustomError::Cancelled`].
    pub fn cancel_extension(&mut self, id: RequestId) -> bool {
        self.lsp.cancel_extension(id)
    }

    /// `hidl/updateKnowledge`: hands every running HIDL server the knowledge payload
    /// (`packageRoots`, `hostBindings`, `contracts`, `locales`, `assets`, `themeColors`,
    /// `goldenTests`, `gitRefs`, `runtimeEvidence`). `Some` also becomes what servers started
    /// later are given; `None` re-sends what is already set. One entry per server asked.
    pub fn hidl_update_knowledge(
        &mut self,
        options: Option<&Value>,
    ) -> Vec<Result<RequestId, ExtensionRefusal>> {
        if options.is_some() {
            self.set_hidl_initialization_options(options);
        }
        let payload = self
            .catalog
            .server(HIDL_SERVER_NAME)
            .and_then(|spec| spec.initialization_options.clone())
            .unwrap_or_else(|| json!({}));
        self.request::<UpdateKnowledgeRequest>(
            &ExtensionRoute::Named(HIDL_SERVER_NAME.to_owned()),
            &payload,
        )
    }

    /// Whether `path` is no longer the version a request was made against: text was edited after
    /// it, or an edit is waiting to be sent.
    fn document_moved_on(&self, path: &Path, version: Option<i32>) -> bool {
        if self.lsp.change_pending(path) {
            return true;
        }
        match (version, self.lsp.document_version_of(path)) {
            (Some(asked), Some(now)) => asked != now,
            (Some(_), None) => true,
            _ => false,
        }
    }

    fn extension_event(&self, done: LspExtensionDone) -> ExtensionEvent {
        let stale = done
            .path
            .as_deref()
            .is_some_and(|path| self.document_moved_on(path, done.version));
        let LspExtensionDone {
            id,
            server_key,
            server_name,
            method,
            path,
            version,
            outcome,
        } = done;
        match method.as_str() {
            UpdateKnowledgeRequest::METHOD => ExtensionEvent::KnowledgeUpdated {
                id,
                server_key,
                result: outcome
                    .and_then(decode_result::<UpdateKnowledgeRequest>)
                    .map(|ack| ack.ok),
            },
            _ => ExtensionEvent::Custom {
                id,
                server_key,
                server_name,
                method,
                path,
                version,
                stale,
                value: outcome,
            },
        }
    }

    /// Pure read-only server selection for a document (never spawns or modifies state).
    pub fn select_server_for_document(
        &self,
        path: &Path,
        explicit_language_id: Option<&str>,
    ) -> ServerSelection {
        select_server(
            &self.catalog,
            &self.policy,
            path,
            &self.workspace_roots,
            self.selected_solution.as_deref(),
            explicit_language_id,
        )
    }

    /// Connects a newly opened document to its language server following Hex C# selection,
    /// project `needs`, the trust in its folder, and once-per-session missing-server feedback.
    /// Set `allow_start = false` for dry selection checks without launching a process.
    ///
    /// `lines` is only asked for the text when a server gets it.
    pub fn on_document_opened(
        &mut self,
        path: &Path,
        lines: impl FnOnce() -> Vec<String>,
        explicit_language_id: Option<&str>,
        allow_start: bool,
    ) -> DocumentLifecycleOutcome {
        let beside = self.servers_beside(path);
        let mut text = None;
        let taken = || {
            let lines = lines();
            text = (!beside.is_empty()).then(|| lines.clone());
            lines
        };
        let outcome = self.serve(path, taken, explicit_language_id, allow_start);
        self.note_opened(path, &outcome);
        if let (DocumentLifecycleOutcome::Started { .. }, Some(lines)) = (&outcome, text) {
            self.join_servers(path, beside, &lines);
        }
        outcome
    }

    /// The servers that the stacks of a project have beside the usual one of a file, such as the one of Tailwind CSS.
    fn servers_beside(&self, path: &Path) -> Vec<LanguageServerSpec> {
        if !self.catalog.servers().iter().any(|spec| spec.is_beside(path)) {
            return Vec::new();
        }
        let names = stacks::around(path, &self.workspace_roots).into_iter().flat_map(|stack| &stack.servers);
        let found = names.filter_map(|name| self.catalog.server(name));
        found.filter(|spec| spec.is_beside(path) && self.policy.is_server_enabled(&spec.name)).cloned().collect()
    }

    /// Opens a document that has its server in those too.
    fn join_servers(&mut self, path: &Path, beside: Vec<LanguageServerSpec>, lines: &[String]) {
        for mut spec in beside {
            let command = self.policy.command_override(&spec.name).unwrap_or_else(|| self.catalog.command_for(&spec)).to_owned();
            let root = lifecycle::server_root_for(path, &self.workspace_roots, &spec);
            // No test starts a server of this computer.
            if !self.policy.trusts(&root) || crate::profile::in_test_run() && Path::new(&command).components().count() == 1 {
                continue;
            }
            if places::place_of(&command).is_none() {
                self.record_missing_server(path, &spec, &command, None);
                continue;
            }
            if let Some(overlay) = self.policy.settings_overlay(&spec.name) {
                spec.settings = Some(lifecycle::merge_json(spec.settings.take(), overlay));
            }
            let spec = self.made_whole(spec, &root);
            self.lsp.join_with_spec(&spec, &command, &root, path, lines);
        }
    }

    fn serve(
        &mut self,
        path: &Path,
        lines: impl FnOnce() -> Vec<String>,
        explicit_language_id: Option<&str>,
        allow_start: bool,
    ) -> DocumentLifecycleOutcome {
        let selection = {
            let _slow = SlowRender::scope("the language server for a file", "find");
            self.select_server_for_document(path, explicit_language_id)
        };
        match selection {
            ServerSelection::NoServer => DocumentLifecycleOutcome::SkippedNoServer,
            ServerSelection::Disabled { server_name } => {
                DocumentLifecycleOutcome::SkippedDisabled { server_name }
            }
            ServerSelection::Selected {
                spec,
                command,
                root,
                solution,
                located,
                needs_satisfied,
                trusted,
            } => {
                // The source of a library belongs to the server that led there. One of its own would build the library.
                if !trusted
                    && self.workspace_roots.iter().all(|open| !lifecycle::lies_in(path, open))
                    && let Some((root, solution)) = self.lsp.place_of_running(&spec.name)
                {
                    let server_key = self.lsp.start_with_spec(&spec, &command, &root, solution.as_deref(), path, lines());
                    return DocumentLifecycleOutcome::Started { server_key, server_name: spec.name, root, solution };
                }
                let mut command = command;
                if !needs_satisfied {
                    return DocumentLifecycleOutcome::SkippedMissingProject {
                        server_name: spec.name,
                        root,
                    };
                }
                // No test starts a server of this computer. One that is about servers names its own by its path.
                if crate::profile::in_test_run()
                    && spec.name != HIDL_SERVER_NAME
                    && Path::new(&command).components().count() == 1
                {
                    return DocumentLifecycleOutcome::SkippedDeferred;
                }
                let Some(located) = located else {
                    return self.record_missing_server(path, &spec, &command, None);
                };
                if allow_start {
                    let folder = trusted.then(|| root.clone());
                    match programs::real_now(&located, folder.as_deref(), self.debug.waker()) {
                        Some(Real::Here(found)) if found == located => {}
                        Some(Real::Here(found)) => command = found.to_string_lossy().into_owned(),
                        Some(missing) => {
                            return self.record_missing_server(path, &spec, &command, Some(&missing));
                        }
                        None => {
                            self.asked.retain(|it| it.document != path);
                            self.asked.push(Asked {
                                document: path.to_path_buf(),
                                program: located,
                                folder,
                            });
                            return DocumentLifecycleOutcome::Asking { server_name: spec.name };
                        }
                    }
                }
                if !trusted {
                    return DocumentLifecycleOutcome::NeedsTrust {
                        notice: MissingServerNotice {
                            path: path.to_path_buf(),
                            server_name: spec.name.clone(),
                            language_id: spec.language_id.clone(),
                            command,
                            message: format!("'{}' can run code from {}, and this folder isn't trusted", spec.name, root.display()),
                            install_hint: None,
                            can_quiet: false,
                            needs_trust: true,
                            failure: None,
                        },
                    };
                }
                if !allow_start {
                    return DocumentLifecycleOutcome::SkippedDeferred;
                }
                let spec = self.made_whole(spec, &root);
                let server_key = self.lsp.start_with_spec(&spec, &command, &root, solution.as_deref(), path, lines());
                DocumentLifecycleOutcome::Started { server_key, server_name: spec.name, root, solution }
            }
        }
    }

    /// The language server of Java for `folder`, which is started if it doesn't run. Its debugger is a part of it.
    pub fn java_server(&mut self, folder: &Path) -> Result<Arc<LanguageServer>, LaunchRefusal> {
        let unsupported = |why: &str| Err(LaunchRefusal::Unsupported(why.to_owned()));
        self.resolve_adapter(java::DEBUGGER)?;
        // The server is chosen by a file, and there may be none open.
        match self.select_server_for_document(&folder.join("Main.java"), None) {
            ServerSelection::NoServer | ServerSelection::Disabled { .. } => unsupported("Debugging Java requires the Java language server, which is turned off in Languages and Tools."),
            ServerSelection::Selected { trusted: false, .. } => Err(LaunchRefusal::NotTrusted),
            ServerSelection::Selected { located: None, command, .. } => {
                if debuggers::fetched(java::SERVER).is_some() {
                    return unsupported("Debugging Java requires JDK 21 or later. Install it in Languages and Tools.");
                }
                Err(LaunchRefusal::AdapterMissing { id: java::SERVER.to_owned(), adapter: "Java language server".to_owned(), looked_for: command, hint: "Install it in Languages and Tools.".to_owned() })
            }
            ServerSelection::Selected { spec, command, root, solution, .. } => {
                let spec = self.made_whole(spec, &root);
                let key = self.lsp.start_server(&spec, &command, &root, solution.as_deref());
                self.lsp.server(&key).ok_or_else(|| LaunchRefusal::Unsupported("The Java language server didn't start.".to_owned()))
            }
        }
    }

    /// The documents that waited for rustup and may be opened again now that it has answered.
    pub fn take_answered(&mut self) -> Vec<PathBuf> {
        if self.asked.is_empty() {
            return Vec::new();
        }
        let is_ready = |it: &mut Asked| !programs::is_asking(&it.program, it.folder.as_deref());
        self.asked.extract_if(.., is_ready).map(|it| it.document).collect()
    }

    /// Mirrors `HexLanguages.FollowMovedFiles`: closes `old_path` and opens `new_path`.
    pub fn on_document_moved(
        &mut self,
        old_path: &Path,
        new_path: &Path,
        lines: Vec<String>,
        explicit_language_id: Option<&str>,
        allow_start: bool,
    ) -> DocumentLifecycleOutcome {
        self.lsp.close_document(old_path);
        self.on_document_opened(new_path, || lines, explicit_language_id, allow_start)
    }

    /// Mirrors `HexLanguages.LanguageChanged`: switches a document's server binding.
    pub fn on_document_language_changed(
        &mut self,
        path: &Path,
        lines: Vec<String>,
        new_language_id: &str,
        allow_start: bool,
    ) -> DocumentLifecycleOutcome {
        self.lsp.close_document(path);
        self.on_document_opened(path, || lines, Some(new_language_id), allow_start)
    }

    /// Mirrors `HexLanguages.WorkspaceChanged`: stops servers whose root/solution changed
    /// and re-opens live unsaved buffers when `allow_restart` is true.
    pub fn on_workspace_changed(
        &mut self,
        root: Option<PathBuf>,
        additional: Vec<PathBuf>,
        open_docs: &[(PathBuf, Vec<String>, Option<String>)],
        allow_restart: bool,
    ) -> Vec<DocumentLifecycleOutcome> {
        self.set_workspace_roots(root, additional);
        let mut to_rebind = Vec::new();
        for (path, lines, lang) in open_docs {
            let cur_root = self.lsp.server_root_of_document(path);
            let cur_sol = self.lsp.server_solution_of_document(path);
            if cur_root.is_none() {
                continue;
            }
            if let ServerSelection::Selected {
                root: new_root,
                solution: new_sol,
                ..
            } = self.select_server_for_document(path, lang.as_deref())
                && (cur_root != Some(new_root.as_path()) || cur_sol != new_sol.as_deref())
            {
                to_rebind.push((path.clone(), lines.clone(), lang.clone()));
            }
        }
        let mut outcomes = Vec::with_capacity(to_rebind.len());
        for (path, lines, lang) in to_rebind {
            self.lsp.close_document(&path);
            outcomes.push(self.on_document_opened(&path, || lines, lang.as_deref(), allow_restart));
        }
        outcomes
    }

    /// Mirrors `HexLanguages.StopServersUnder`: stops servers rooted at or under `folder`.
    pub fn on_folder_deleting(&mut self, folder: &Path) {
        self.lsp.stop_under(folder);
    }

    /// Enables interactive breakpoint gutter on `editor` and syncs marks for `path`.
    pub fn sync_editor_gutter(&self, editor: &mut CodeEditor, path: &Path) {
        self.debug.sync_editor_gutter(editor, path);
    }

    /// Handles `CodeEditor::take_gutter_press()`, toggles breakpoint state in `Tools::debug`,
    /// refreshes `CodeEditor::set_breakpoint_marks`, and returns status feedback actions.
    pub fn poll_editor_gutter(&mut self, editor: &mut CodeEditor, path: &Path) -> Vec<AppAction> {
        let Some((line, added)) = self.debug.poll_editor_gutter(editor, path) else {
            return Vec::new();
        };
        vec![AppAction::StatusMessage {
            text: if added {
                format!("Breakpoint added at line {}", line + 1)
            } else {
                format!("Breakpoint removed at line {}", line + 1)
            },
            is_error: false,
        }]
    }

    fn record_missing_server(
        &mut self,
        path: &Path,
        spec: &LanguageServerSpec,
        command: &str,
        stand_in: Option<&Real>,
    ) -> DocumentLifecycleOutcome {
        let mut key = spec.name.to_ascii_lowercase();
        if stand_in == Some(&Real::NoAnswer) {
            // It may turn out later that it is missing, which is then said as well.
            key.push('?');
        }
        if !self.policy.missing_cards || self.policy.is_missing_quiet(&spec.name) {
            return DocumentLifecycleOutcome::SkippedDisabled {
                server_name: spec.name.clone(),
            };
        }
        if !self.missing_said.insert(key) {
            return DocumentLifecycleOutcome::MissingAlreadyNotified {
                server_name: spec.name.clone(),
            };
        }
        let hint = spec.install.clone().or_else(|| spec.releases_page());
        let install = hint.as_ref().map_or_else(String::new, |hint| format!(" Install: {hint}"));
        let msg = match &hint {
            _ if stand_in == Some(&Real::NoAnswer) => format!(
                "Can't check whether the {} language server '{command}' is installed: rustup didn't respond.",
                spec.language_id
            ),
            _ if stand_in.is_some() => format!(
                "The {} language server '{command}' isn't installed. Only the rustup proxy is present.{install}",
                spec.language_id
            ),
            _ if spec.name == HIDL_SERVER_NAME => format!(
                "HIDL language server '{command}' not found next to Hex or on PATH. Reinstall Hex, or set its path in Settings > Editor > Language Servers."
            ),
            Some(h) => format!(
                "{} language server '{}' not found. Install: {h}",
                spec.language_id, command
            ),
            None => format!(
                "{} language server '{}' not found on PATH.",
                spec.language_id, command
            ),
        };
        self.output.append_line(
            OutputChannelId::LanguageServers,
            msg.clone(),
            OutputStream::System,
            false,
        );
        let notice = MissingServerNotice {
            path: path.to_path_buf(),
            server_name: spec.name.clone(),
            language_id: spec.language_id.clone(),
            command: command.to_owned(),
            message: msg,
            install_hint: hint,
            can_quiet: true,
            needs_trust: false,
            failure: (stand_in == Some(&Real::NoAnswer)).then(|| "rustup didn't respond".to_owned()),
        };
        self.missing_notices.push(notice.clone());
        DocumentLifecycleOutcome::Missing(notice)
    }

    // -----------------------------------------------------------------------
    // Host-facing LSP request entry points (flush edits, nonblocking)

    pub fn request_completion(
        &mut self,
        path: &Path,
        line: u32,
        character: u32,
        word_start: u32,
        trigger: CompletionTrigger,
    ) -> Option<RequestId> {
        self.lsp
            .complete(path, line, character, word_start, trigger)
    }

    pub fn request_hover(&mut self, path: &Path, line: u32, character: u32) -> Option<RequestId> {
        self.lsp.hover(path, line, character)
    }

    pub fn request_signature_help(
        &mut self,
        path: &Path,
        line: u32,
        character: u32,
    ) -> Option<RequestId> {
        self.lsp.signature_help(path, line, character)
    }

    pub fn request_definition(
        &mut self,
        path: &Path,
        line: u32,
        character: u32,
    ) -> Option<RequestId> {
        self.lsp.definition(path, line, character)
    }

    pub fn request_declaration(&mut self, path: &Path, line: u32, character: u32) -> Option<RequestId> {
        self.lsp.declaration(path, line, character)
    }

    pub fn request_type_definition(
        &mut self,
        path: &Path,
        line: u32,
        character: u32,
    ) -> Option<RequestId> {
        self.lsp.type_definition(path, line, character)
    }

    pub fn request_implementation(
        &mut self,
        path: &Path,
        line: u32,
        character: u32,
    ) -> Option<RequestId> {
        self.lsp.implementation(path, line, character)
    }

    pub fn request_references(
        &mut self,
        path: &Path,
        line: u32,
        character: u32,
        include_declaration: bool,
    ) -> Option<RequestId> {
        self.lsp
            .references(path, line, character, include_declaration)
    }

    pub fn request_prepare_rename(
        &mut self,
        path: &Path,
        line: u32,
        character: u32,
    ) -> Option<RequestId> {
        self.lsp.prepare_rename(path, line, character)
    }

    pub fn request_rename(
        &mut self,
        path: &Path,
        line: u32,
        character: u32,
        new_name: &str,
    ) -> Option<RequestId> {
        self.lsp.rename(path, line, character, new_name)
    }

    pub fn request_format(
        &mut self,
        path: &Path,
        tab_size: u32,
        insert_spaces: bool,
    ) -> Option<RequestId> {
        self.lsp.format(path, tab_size, insert_spaces)
    }

    pub fn request_format_range(
        &mut self,
        path: &Path,
        range: LspRange,
        tab_size: u32,
        insert_spaces: bool,
    ) -> Option<RequestId> {
        self.lsp.format_range(path, range, tab_size, insert_spaces)
    }

    pub fn request_document_symbols(&mut self, path: &Path) -> Option<RequestId> {
        self.lsp.document_symbols(path)
    }

    pub fn request_folding_ranges(&mut self, path: &Path, line_count: u32) -> Option<RequestId> {
        self.lsp.folding_ranges(path, line_count)
    }

    pub fn request_code_lenses(&mut self, path: &Path) -> Option<RequestId> {
        self.lsp.code_lenses(path)
    }

    pub fn request_inlay_hints(
        &mut self,
        path: &Path,
        from_line: u32,
        to_line: u32,
    ) -> Option<RequestId> {
        self.lsp.inlay_hints(path, from_line, to_line)
    }

    pub fn request_highlights(
        &mut self,
        path: &Path,
        line: u32,
        character: u32,
    ) -> Option<RequestId> {
        self.lsp.document_highlights(path, line, character)
    }

    pub fn request_code_actions(
        &mut self,
        path: &Path,
        range: LspRange,
        only: Option<&str>,
    ) -> Option<RequestId> {
        self.lsp.code_actions(path, range, only)
    }

    /// Discovers language servers, toolchains, solutions, manifests, and debug targets under `root`.
    pub fn discover_project(&self, root: &Path) -> ProjectSummary {
        self.catalog.discover_project(root)
    }

    /// Refreshes discovered `tasks.hor` files for the current active file and workspace roots.
    pub fn refresh_tasks(
        &mut self,
        active_file: Option<&Path>,
        saved_workspace_dir: Option<&Path>,
    ) -> Vec<HexTask> {
        let active_dir = active_file.and_then(Path::parent);
        self.tasks
            .discover_files(active_dir, &self.workspace_roots, saved_workspace_dir);
        self.tasks.tasks()
    }

    /// Resolves the best task plan for `group` (`Build`, `Test`, or `Run`), never executing it.
    pub fn plan_default_task(
        &mut self,
        group: &TaskGroup,
        active_file: Option<&Path>,
        powershell: bool,
    ) -> Result<Option<TaskPlan>, String> {
        let tasks = self.refresh_tasks(active_file, None);
        let Some(task) = tasks
            .iter()
            .find(|t| t.is_default && &t.group == group)
            .or_else(|| tasks.iter().find(|t| &t.group == group))
        else {
            return Ok(None);
        };
        self.tasks.build_plan(&tasks, task, powershell).map(Some)
    }

    /// The commands that the projects of the folder have, as they are started on this machine.
    pub fn detected_tasks(&self, summary: &ProjectSummary) -> Vec<HexTask> {
        let python = |place: &Path| self.python_for(place).program;
        let is_there = |name: &str| catalog::locate_on_path(name).is_some();
        let hidl = self.hidl_status().binary.map_or_else(
            || vec!["hidl".to_owned()],
            |binary| {
                let before = hidl::with_embedded_prefix(&binary, Vec::new());
                std::iter::once(binary.to_string_lossy().into_owned()).chain(before).collect()
            },
        );
        project_commands::detected(summary, &project_commands::Programs { python: &python, hidl, is_there: &is_there })
    }

    /// The task of `group` that somebody wrote down, or else the one that the projects of the folder have.
    pub fn plan_own_or_detected_task(
        &mut self,
        group: &TaskGroup,
        active_file: Option<&Path>,
        summary: Option<&ProjectSummary>,
        powershell: bool,
    ) -> Result<Option<TaskPlan>, String> {
        if let Some(own) = self.plan_default_task(group, active_file, powershell)? {
            return Ok(Some(own));
        }
        let detected = summary.map(|summary| self.detected_tasks(summary)).unwrap_or_default();
        let task = detected.iter().find(|task| task.is_default && &task.group == group);
        task.map(|task| self.tasks.build_plan(&detected, task, powershell)).transpose()
    }

    /// Forwards document open notifications to an already-running server (if started).
    /// Call `lsp.start_for_document(...)` explicitly when the host wants to launch a server.
    pub fn on_document_edited(&mut self, path: &Path, lines: Vec<String>, now_ms: u64) {
        self.lsp.mark_document_edited(path, lines, now_ms);
    }

    /// The same with only the lines that changed, see [`LspManager::document_changed`].
    pub fn on_document_changed(&mut self, path: &Path, edited: Edited, now: TextStamp, now_ms: u64) {
        self.lsp.document_changed(path, edited, now, now_ms);
    }

    pub fn on_document_saved(&mut self, path: &Path, text: Option<String>) {
        self.forget_build_problems_of(path);
        self.lsp.save_document(path, text);
    }

    /// A file was saved: when a HIDL session is stopped on a fault, a saved `.hor` file is the fix,
    /// so it is swapped in and the tick runs again (`hidl/fixAndResume`). `text` is what was saved
    /// (read from disk when `None`). Empty when there was nothing to do.
    pub fn on_saved_apply_fix(&mut self, path: &Path, text: Option<String>) -> Vec<AppAction> {
        match self.debug.fix_on_save(path, text) {
            None => Vec::new(),
            Some(Ok(_)) => vec![AppAction::StatusMessage {
                text: format!(
                    "Applying {} to the paused debug session...",
                    path.file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("the file")
                ),
                is_error: false,
            }],
            Some(Err(error)) => vec![AppAction::StatusMessage {
                text: error,
                is_error: true,
            }],
        }
    }

    pub fn on_document_closed(&mut self, path: &Path) {
        self.lsp.close_document(path);
        self.unserved.remove(&lsp::doc_key(path));
    }

    pub fn on_files_changed(&mut self, changes: &[(PathBuf, FileChange)], now_ms: u64) {
        self.lsp.files_changed(changes, now_ms);
    }

    /// Appends build or task output to `channel` and extracts compiler problems into the Problems list.
    pub fn ingest_build_output(
        &mut self,
        channel: OutputChannelId,
        text: &str,
        stream: OutputStream,
        is_error: bool,
    ) {
        self.output.append(channel, text, stream, is_error);
        // CMake and HIDL problems are read as the output comes; what needs the end of the run (the
        // linker's, the SDK's) is read by `ingest_build_finished`
        let found = read_build_problems(text, 0, None, self.workspace_root.as_deref());
        self.add_build_problems(found);
    }

    /// The whole output of a finished build or task, with how it ended: reads the problems that
    /// need the end (linker errors placed by their references, a missing .NET SDK placed on its
    /// `global.json`) and adds them to the Problems list. `built_file` is where a problem with no
    /// place of its own is put.
    pub fn ingest_build_finished(
        &mut self,
        output: &str,
        exit_code: i32,
        built_file: Option<&Path>,
    ) {
        let found = read_build_problems(
            output,
            exit_code,
            built_file,
            self.workspace_root.as_deref(),
        );
        self.add_build_problems(found);
    }

    pub(crate) fn add_build_problems(&mut self, found: Vec<DiagnosticItem>) {
        for item in found {
            if !self.build_problems.contains(&item) {
                self.build_problems.push(item);
            }
        }
    }

    /// Drops the build problems of a file that was saved: the language server checks it again, and
    /// what the last build said of the old text is no longer true.
    pub fn forget_build_problems_of(&mut self, path: &Path) -> bool {
        let before = self.build_problems.len();
        self.build_problems.retain(|p| p.path != path);
        self.build_problems.len() != before
    }

    pub fn clear_build_problems(&mut self) {
        self.build_problems.clear();
    }

    pub fn build_problems(&self) -> &[DiagnosticItem] {
        &self.build_problems
    }

    /// Returns merged LSP + build/task diagnostics sorted errors-first.
    pub fn all_diagnostics(&self) -> Vec<DiagnosticItem> {
        let lsp_items = self.lsp.diagnostics_as_items();
        output::merge_owned_diagnostics(lsp_items, &self.build_problems)
    }

    /// Returns `(errors, warnings)` across all merged diagnostics.
    pub fn diagnostic_counts(&self) -> (usize, usize) {
        let merged = self.all_diagnostics();
        count_diagnostics(&merged)
    }

    /// Polls running LSP and DAP sessions without blocking and updates output channels.
    pub fn poll(&mut self, now_ms: u64) -> ToolsUpdate {
        let mut update = ToolsUpdate::default();

        for ev in self.lsp.poll(now_ms) {
            let ev = match ev {
                LspEvent::Extension(done) => {
                    let event = self.extension_event(done);
                    let failed = matches!(
                        &event,
                        ExtensionEvent::KnowledgeUpdated { result: Err(_), .. }
                            | ExtensionEvent::Custom { value: Err(_), .. }
                    );
                    self.output.append_line(
                        OutputChannelId::LanguageServers,
                        event.summary(),
                        OutputStream::System,
                        failed,
                    );
                    update.extensions.push(event);
                    continue;
                }
                other => other,
            };
            match &ev {
                LspEvent::Diagnostics(_) => update.diagnostics_changed = true,
                LspEvent::Message { server, said } => {
                    self.output.append_line(
                        OutputChannelId::LanguageServers,
                        format!("[{server}] {}", said.text),
                        OutputStream::System,
                        said.warning,
                    );
                }
                LspEvent::ServerFailed { server_key, reason } => {
                    self.output.append_line(
                        OutputChannelId::LanguageServers,
                        format!("[{server_key}] failed: {reason}"),
                        OutputStream::Stderr,
                        true,
                    );
                }
                _ => {}
            }
            update.lsp_events.push(ev);
        }

        for ev in self.debug.poll() {
            match &ev {
                DebugManagerEvent::Output { category, text } => {
                    let (stream, is_err) = match category.as_str() {
                        "stderr" => (OutputStream::Stderr, true),
                        "console" => (OutputStream::Console, false),
                        _ => (OutputStream::Stdout, false),
                    };
                    self.output
                        .append(OutputChannelId::Debug, text, stream, is_err);
                }
                DebugManagerEvent::SessionEvent(sev) if sev.kind == DapEventKind::Stopped => {
                    if let Some(loc) = self.debug.active_location() {
                        update.actions.push(AppAction::OpenFileAt {
                            path: loc.path,
                            line: loc.line,
                            column: loc.column,
                        });
                    }
                }
                DebugManagerEvent::SessionEvent(sev) if sev.kind == DapEventKind::Ended => {
                    let text = if sev.text.trim().is_empty() {
                        format!("Debug session ended (exit code {})", sev.exit_code)
                    } else {
                        format!(
                            "Debug session ended: {} (exit code {})",
                            sev.text.trim(),
                            sev.exit_code
                        )
                    };
                    self.output.append_line(
                        OutputChannelId::Debug,
                        text,
                        OutputStream::System,
                        false,
                    );
                }
                DebugManagerEvent::Failed(reason) => {
                    self.output.append_line(
                        OutputChannelId::Debug,
                        format!("debug error: {reason}"),
                        OutputStream::Stderr,
                        true,
                    );
                }
                _ => {}
            }
            update.debug_events.push(ev);
        }
        if !update.debug_events.is_empty() {
            self.refresh_hidl_values();
        }

        self.note_session_progress();
        update
    }

    /// Registers Hex's development tool commands with the original C# shortcuts.
    pub fn commands(&self) -> Vec<CommandDescriptor> {
        let mut list = vec![
            CommandDescriptor {
                id: "python.select",
                label: "Python: Select Interpreter...",
                category: "Python",
                shortcut: "",
                action: AppAction::RunCommand("python.select".into()),
            },
            CommandDescriptor {
                id: "tasks.run_build_task",
                label: "Run Build Task",
                category: "Tasks",
                shortcut: "Ctrl+Shift+B",
                action: AppAction::RunCommand("tasks.run_build_task".into()),
            },
            CommandDescriptor {
                id: "tasks.run_task",
                label: "Run Task...",
                category: "Tasks",
                shortcut: "",
                action: AppAction::RunCommand("tasks.run_task".into()),
            },
            CommandDescriptor {
                id: "tasks.configure_tasks",
                label: "Configure Tasks",
                category: "Tasks",
                shortcut: "",
                action: AppAction::RunCommand("tasks.configure_tasks".into()),
            },
            CommandDescriptor {
                id: "debug.continue",
                label: "Start Debugging / Continue",
                category: "Run",
                shortcut: "F5",
                action: AppAction::RunCommand("debug.continue".into()),
            },
            CommandDescriptor {
                id: "debug.stop",
                label: "Stop Debugging",
                category: "Run",
                shortcut: "Shift+F5",
                action: AppAction::RunCommand("debug.stop".into()),
            },
            CommandDescriptor {
                id: "debug.detach",
                label: "Detach Debugger",
                category: "Run",
                shortcut: "",
                action: AppAction::RunCommand("debug.detach".into()),
            },
            CommandDescriptor {
                id: "debug.restart",
                label: "Restart Debugging",
                category: "Run",
                shortcut: "Ctrl+Shift+F5",
                action: AppAction::RunCommand("debug.restart".into()),
            },
            CommandDescriptor {
                id: "run.without_debugging",
                label: "Start Without Debugging",
                category: "Run",
                shortcut: "Ctrl+F5",
                action: AppAction::RunCommand("run.without_debugging".into()),
            },
            CommandDescriptor {
                id: "run.open_address",
                label: "Open Server Address in Browser",
                category: "Run",
                shortcut: "",
                action: AppAction::RunCommand("run.open_address".into()),
            },
            CommandDescriptor {
                id: "run.arguments",
                label: "Program Arguments...",
                category: "Run",
                shortcut: "",
                action: AppAction::RunCommand("run.arguments".into()),
            },
            CommandDescriptor {
                id: "run.select_target",
                label: "Select Next Launch Configuration",
                category: "Run",
                shortcut: "",
                action: AppAction::RunCommand("run.select_target".into()),
            },
            CommandDescriptor {
                id: "run.show_targets",
                label: "Show Launch Configurations",
                category: "Run",
                shortcut: "",
                action: AppAction::RunCommand("run.show_targets".into()),
            },
            CommandDescriptor {
                id: "tools.trust_workspace",
                label: "Trust Workspace",
                category: "Tools",
                shortcut: "",
                action: AppAction::RunCommand("tools.trust_workspace".into()),
            },
            CommandDescriptor {
                id: "tools.untrust_workspace",
                label: "Revoke Workspace Trust",
                category: "Tools",
                shortcut: "",
                action: AppAction::RunCommand("tools.untrust_workspace".into()),
            },
            CommandDescriptor {
                id: "tools.start_language_server",
                label: "Start Language Server for Current File",
                category: "Language",
                shortcut: "",
                action: AppAction::RunCommand("tools.start_language_server".into()),
            },
            CommandDescriptor {
                id: "tools.stop_language_server",
                label: "Stop Language Server for Current File",
                category: "Language",
                shortcut: "",
                action: AppAction::RunCommand("tools.stop_language_server".into()),
            },
            CommandDescriptor {
                id: "tools.show_status",
                label: "Show Language Server and Debugger Status",
                category: "Tools",
                shortcut: "",
                action: AppAction::RunCommand("tools.show_status".into()),
            },
            CommandDescriptor {
                id: "tools.show_server_output",
                label: "Show Language Server Output",
                category: "Tools",
                shortcut: "",
                action: AppAction::RunCommand("tools.show_server_output".into()),
            },
            CommandDescriptor {
                id: "debug.toggle_breakpoint",
                label: "Toggle Breakpoint",
                category: "Run",
                shortcut: "F9",
                action: AppAction::RunCommand("debug.toggle_breakpoint".into()),
            },
            CommandDescriptor {
                id: "debug.toggle_breakpoint_enabled",
                label: "Toggle Breakpoint Enabled",
                category: "Run",
                shortcut: "Ctrl+F9",
                action: AppAction::RunCommand("debug.toggle_breakpoint_enabled".into()),
            },
            CommandDescriptor {
                id: "debug.step_over",
                label: "Step Over",
                category: "Run",
                shortcut: "F10",
                action: AppAction::RunCommand("debug.step_over".into()),
            },
            CommandDescriptor {
                id: "debug.step_into",
                label: "Step Into",
                category: "Run",
                shortcut: "F11",
                action: AppAction::RunCommand("debug.step_into".into()),
            },
            CommandDescriptor {
                id: "debug.step_out",
                label: "Step Out",
                category: "Run",
                shortcut: "Shift+F11",
                action: AppAction::RunCommand("debug.step_out".into()),
            },
            CommandDescriptor {
                id: "debug.run_to_cursor",
                label: "Run to Cursor",
                category: "Run",
                shortcut: "Ctrl+F10",
                action: AppAction::RunCommand("debug.run_to_cursor".into()),
            },
            CommandDescriptor {
                id: "debug.copy_call_stack",
                label: "Copy Call Stack",
                category: "Run",
                shortcut: "",
                action: AppAction::RunCommand("debug.copy_call_stack".into()),
            },
            CommandDescriptor {
                id: "lsp.trigger_completion",
                label: "Trigger Completion",
                category: "Language",
                shortcut: "Ctrl+Space",
                action: AppAction::TriggerCompletion,
            },
            CommandDescriptor {
                id: "lsp.go_to_definition",
                label: "Go to Definition",
                category: "Language",
                shortcut: "F12",
                action: AppAction::GoToDefinition,
            },
            CommandDescriptor {
                id: "lsp.go_to_implementation",
                label: "Go to Implementation",
                category: "Language",
                shortcut: "Ctrl+F12",
                action: AppAction::RunCommand("lsp.go_to_implementation".into()),
            },
            CommandDescriptor {
                id: "lsp.go_to_declaration",
                label: "Go to Declaration",
                category: "Language",
                shortcut: "",
                action: AppAction::RunCommand("lsp.go_to_declaration".into()),
            },
            CommandDescriptor {
                id: "lsp.go_to_type_definition",
                label: "Go to Type Definition",
                category: "Language",
                shortcut: "",
                action: AppAction::RunCommand("lsp.go_to_type_definition".into()),
            },
            CommandDescriptor {
                id: "lsp.find_references",
                label: "Find All References",
                category: "Language",
                shortcut: "Shift+F12",
                action: AppAction::FindReferences,
            },
            CommandDescriptor {
                id: "lsp.code_actions",
                label: "Quick Fixes and Actions",
                category: "Language",
                shortcut: "Ctrl+.",
                action: AppAction::RunCommand("lsp.code_actions".into()),
            },
            CommandDescriptor {
                id: "lsp.rename",
                label: "Rename Symbol...",
                category: "Language",
                shortcut: "F2",
                action: AppAction::RunCommand("lsp.rename".into()),
            },
            CommandDescriptor {
                id: "lsp.hover",
                label: "Show Hover",
                category: "Language",
                shortcut: "Ctrl+Shift+I",
                action: AppAction::RunCommand("lsp.hover".into()),
            },
            CommandDescriptor {
                id: "lsp.format_document",
                label: "Format Document",
                category: "Language",
                shortcut: "Shift+Alt+F",
                action: AppAction::FormatActive,
            },
            CommandDescriptor {
                id: "lsp.format_selection",
                label: "Format Selection",
                category: "Language",
                shortcut: "Ctrl+K Ctrl+F",
                action: AppAction::RunCommand("lsp.format_selection".into()),
            },
            CommandDescriptor {
                id: "lsp.organize_imports",
                label: "Organize Imports",
                category: "Language",
                shortcut: "Shift+Alt+O",
                action: AppAction::RunCommand("lsp.organize_imports".into()),
            },
            CommandDescriptor {
                id: "lsp.fix_all",
                label: "Fix All",
                category: "Language",
                shortcut: "",
                action: AppAction::RunCommand("lsp.fix_all".into()),
            },
        ];
        list.extend(debug_extra_commands());
        list
    }

    /// Normalizes command ID aliases across `lsp.*`, `code_server.*`, and `tools.*` namespaces.
    pub fn normalize_command_id(command_id: &str) -> &str {
        match command_id {
            "run.start" | "debug.start" => "debug.continue",
            "tools.format" | "code_server.format_document" => "lsp.format_document",
            "tools.complete" | "code_server.trigger_completion" => "lsp.trigger_completion",
            "tools.definition" | "code_server.go_to_definition" => "lsp.go_to_definition",
            "tools.references" | "code_server.find_references" => "lsp.find_references",
            "tools.hover" | "code_server.hover" => "lsp.hover",
            "tools.rename" | "code_server.rename" => "lsp.rename",
            "tools.code_actions" | "code_server.code_actions" | "code_server.quick_fix" => {
                "lsp.code_actions"
            }
            "code_server.organize_imports" => "lsp.organize_imports",
            "tools.document_symbols" | "code_server.document_symbols" => "lsp.document_symbols",
            "debug.back" | "debug.stepback" => "debug.step_back",
            "debug.rewind" | "debug.reverse" => "debug.reverse_continue",
            "debug.fix" => "debug.fix_and_resume",
            "tools.document_colors" | "code_server.document_colors" => "lsp.document_colors",
            "tools.document_links" | "code_server.document_links" => "lsp.document_links",
            other => other,
        }
    }

    /// Returns formatted call stack text when frames are available (`debug.copy_call_stack`).
    pub fn copy_call_stack(&self) -> Option<String> {
        let text = self.debug.copy_call_stack();
        (!text.is_empty()).then_some(text)
    }

    /// Handles a dispatched `AppAction::RunCommand` owned by `tools`.
    /// Never launches processes unasked — breakpoint edits and active-session controls execute
    /// immediately; build/debug starts emit host status guidance when nothing is running.
    pub fn dispatch_command(
        &mut self,
        command_id: &str,
        location: Option<&DocumentLocation>,
    ) -> Vec<AppAction> {
        let mut actions = Vec::new();
        let say = |text: String, is_error: bool| AppAction::StatusMessage { text, is_error };
        // commands that carry what they work on after a colon: `debug.jump_to_tick:12`
        if let Some((name, argument)) = command_id.split_once(':') {
            match name {
                "debug.jump_to_tick" => match argument.trim().parse::<u64>() {
                    Ok(tick) => {
                        if self.debug.jump_to_tick(tick).is_none() {
                            actions.push(say(
                                "Going to a tick requires a HIDL debug session.".into(),
                                true,
                            ));
                        }
                    }
                    Err(_) => {
                        actions.push(say(format!("'{argument}' isn't a tick number"), true))
                    }
                },
                "debug.patch_fault" => {
                    if let Err(err) = self.debug.patch_fault(argument) {
                        actions.push(say(err, true));
                    }
                }
                "debug.add_watch" => {
                    if !argument.trim().is_empty() {
                        self.debug.add_watch(argument.trim());
                    }
                }
                _ => {}
            }
            return actions;
        }
        match Self::normalize_command_id(command_id) {
            "debug.step_back" => {
                if !self.debug.step_back() {
                    let why = self
                        .debug
                        .reverse_unavailable_reason()
                        .unwrap_or("This debug session can't step back")
                        .to_owned();
                    actions.push(say(why, true));
                }
            }
            "debug.reverse_continue" => {
                if !self.debug.reverse_continue() {
                    let why = self
                        .debug
                        .reverse_unavailable_reason()
                        .unwrap_or("This debug session can't run in reverse")
                        .to_owned();
                    actions.push(say(why, true));
                }
            }
            "debug.fix_and_resume" => {
                // the host has the editor's text and answers this itself; this is the saved file
                if let Some(loc) = location {
                    match std::fs::read_to_string(&loc.path) {
                        Ok(text) => {
                            if let Err(err) = self.debug.fix_and_resume(&loc.path, &text) {
                                actions.push(say(err, true));
                            }
                        }
                        Err(err) => actions.push(say(
                            format!("Can't read {}: {err}", loc.path.display()),
                            true,
                        )),
                    }
                }
            }
            "debug.abandon_entry" => {
                if let Err(err) = self.debug.abandon_entry() {
                    actions.push(say(err, true));
                }
            }
            "debug.clear_watches" => self.debug.clear_watches(),
            "debug.enable_all_breakpoints" => self.debug.set_all_breakpoints_enabled(true),
            "debug.disable_all_breakpoints" => self.debug.set_all_breakpoints_enabled(false),
            "debug.remove_all_breakpoints" => self.debug.remove_all_breakpoints(),
            "hidl.live_values" => {
                let path = location.map(|l| l.path.as_path());
                // A stopped program knows its values better than a run of the file does.
                if self.debug.is_stopped() && !self.debug.scopes().is_empty() {
                    self.refresh_hidl_values();
                } else if self.hidl_live_values(path).is_none() {
                    self.hidl_values
                        .mark_unavailable("the HIDL language server isn't running");
                    actions.push(say("The HIDL language server isn't running".into(), true));
                }
            }
            "hidl.capabilities" => {
                if self.hidl_capabilities_request().is_none() {
                    actions.push(say("The HIDL language server isn't running".into(), true));
                }
            }
            "lsp.document_colors" => {
                if let Some(loc) = location
                    && self.request_document_colors(&loc.path).is_none()
                {
                    actions.push(say(
                        "This language server doesn't provide document colors".into(),
                        false,
                    ));
                }
            }
            "lsp.document_links" => {
                if let Some(loc) = location
                    && self.request_document_links(&loc.path).is_none()
                {
                    actions.push(say(
                        "This language server doesn't provide document links".into(),
                        false,
                    ));
                }
            }
            "debug.toggle_breakpoint" => {
                if let Some(loc) = location {
                    let added = self.debug.toggle_breakpoint(&loc.path, loc.line as u32);
                    actions.push(AppAction::StatusMessage {
                        text: if added {
                            format!("Breakpoint added at line {}", loc.line + 1)
                        } else {
                            format!("Breakpoint removed at line {}", loc.line + 1)
                        },
                        is_error: false,
                    });
                }
            }
            "debug.toggle_breakpoint_enabled" => {
                if let Some(loc) = location
                    && let Some(bp) = self.debug.breakpoint_at(&loc.path, loc.line as u32)
                {
                    let next = !bp.enabled;
                    self.debug
                        .set_breakpoint_enabled(&loc.path, loc.line as u32, next);
                    actions.push(AppAction::StatusMessage {
                        text: if next {
                            "Breakpoint enabled".into()
                        } else {
                            "Breakpoint disabled".into()
                        },
                        is_error: false,
                    });
                }
            }
            "debug.continue" => {
                if self.debug.is_stopped() || self.debug.is_running() {
                    self.debug.continue_or_pause();
                } else {
                    actions.push(AppAction::RevealSidebarView(SidebarView::Tools));
                }
            }
            "debug.stop" => self.debug.stop(),
            "debug.restart" => {
                if let Err(err) = self.debug.restart() {
                    actions.push(AppAction::StatusMessage {
                        text: err,
                        is_error: true,
                    });
                }
            }
            "debug.step_over" => self.debug.step_over(),
            "debug.step_into" => self.debug.step_in(),
            "debug.step_out" => self.debug.step_out(),
            "debug.run_to_cursor" => {
                if let Some(loc) = location {
                    let _ = self.debug.run_to_cursor(&loc.path, loc.line as u32);
                }
            }
            "debug.copy_call_stack" => {
                if self.copy_call_stack().is_some() {
                    actions.push(AppAction::StatusMessage {
                        text: "Call stack copied".into(),
                        is_error: false,
                    });
                } else {
                    actions.push(AppAction::StatusMessage {
                        text: "No call stack to copy".into(),
                        is_error: false,
                    });
                }
            }
            "tasks.run_build_task" => {
                actions.push(AppAction::RevealBottomTab(BottomTab::Output));
            }
            "tasks.run_task" | "tasks.configure_tasks" => {
                actions.push(AppAction::ShowSidebarView(SidebarView::Tools));
            }
            _ => {}
        }
        actions
    }

    // -----------------------------------------------------------------------
    // Extended LSP: colors, links, inline values, semantic tokens, resolves, HIDL live values

    /// The first request of a batch that was accepted.
    fn first_accepted(results: Vec<Result<RequestId, ExtensionRefusal>>) -> Option<RequestId> {
        results.into_iter().find_map(Result::ok)
    }

    /// `textDocument/documentColor` for a document whose server offers it. The answer is
    /// [`LspExtra::Colors`].
    pub fn request_document_colors(&mut self, path: &Path) -> Option<RequestId> {
        if !self.lsp.server_offers(path, DOCUMENT_COLOR_PROVIDER) {
            return None;
        }
        let params = DocumentRequestParams::for_path(&path.to_string_lossy());
        Self::first_accepted(self.request::<DocumentColorRequest>(
            &ExtensionRoute::Document(path.to_path_buf()),
            &params,
        ))
    }

    /// `textDocument/colorPresentation`: the ways to write `color` in place of `range`. The answer
    /// is [`LspExtra::ColorPresentations`].
    pub fn request_color_presentations(
        &mut self,
        path: &Path,
        color: LspColor,
        range: LspRange,
    ) -> Option<RequestId> {
        if !self.lsp.server_offers(path, DOCUMENT_COLOR_PROVIDER) {
            return None;
        }
        let params = ColorPresentationParams::new(&path.to_string_lossy(), color, range);
        Self::first_accepted(self.request::<ColorPresentationRequest>(
            &ExtensionRoute::Document(path.to_path_buf()),
            &params,
        ))
    }

    /// `textDocument/documentLink`. The answer is [`LspExtra::Links`].
    pub fn request_document_links(&mut self, path: &Path) -> Option<RequestId> {
        if !self.lsp.server_offers(path, DOCUMENT_LINK_PROVIDER) {
            return None;
        }
        let params = DocumentRequestParams::for_path(&path.to_string_lossy());
        Self::first_accepted(
            self.request::<DocumentLinkRequest>(
                &ExtensionRoute::Document(path.to_path_buf()),
                &params,
            ),
        )
    }

    /// `documentLink/resolve` for a link that came without its target. The answer is
    /// [`LspExtra::LinkResolved`].
    pub fn resolve_document_link(&mut self, path: &Path, link: &DocumentLink) -> Option<RequestId> {
        Self::first_accepted(self.request::<DocumentLinkResolveRequest>(
            &ExtensionRoute::Document(path.to_path_buf()),
            &link.to_value(),
        ))
    }

    /// `textDocument/inlineValue` for lines `from_line..=to_line`, for a debugger stopped on
    /// `stopped_line` of frame `frame_id`. Only servers that offer it are asked. The answer is
    /// [`LspExtra::InlineValues`].
    pub fn request_inline_values(
        &mut self,
        path: &Path,
        from_line: u32,
        to_line: u32,
        frame_id: i64,
        stopped_line: u32,
    ) -> Option<RequestId> {
        if !self.lsp.server_offers(path, INLINE_VALUE_PROVIDER) {
            return None;
        }
        let params = InlineValueParams::new(
            &path.to_string_lossy(),
            from_line,
            to_line,
            frame_id,
            stopped_line,
        );
        Self::first_accepted(
            self.request::<InlineValueRequest>(
                &ExtensionRoute::Document(path.to_path_buf()),
                &params,
            ),
        )
    }

    /// Inline values for the lines around where the debugger is stopped (`context` lines each way),
    /// for the file of the selected frame. `None` when the debugger is not stopped or the server
    /// does not offer them.
    pub fn request_inline_values_at_stop(&mut self, context: u32) -> Option<RequestId> {
        let frame = self.debug.active_frame()?;
        let frame_id = i64::from(frame.id);
        let loc = self.debug.active_location()?;
        let stopped = u32::try_from(loc.line).ok()?;
        self.request_inline_values(
            &loc.path,
            stopped.saturating_sub(context),
            stopped.saturating_add(context),
            frame_id,
            stopped,
        )
    }

    /// `hidl/liveValues`: the values of a HIDL document, which the server runs for a moment. Without
    /// a path it answers with an error while no debug session is attached to it. The answer is
    /// [`LspExtra::LiveValues`], and [`Tools::note_extension_event`] puts it in
    /// [`Tools::hidl_values`].
    pub fn hidl_live_values(&mut self, path: Option<&Path>) -> Option<RequestId> {
        let params = match path {
            Some(path) => LiveValuesParams::for_path(&path.to_string_lossy()),
            None => LiveValuesParams::default(),
        };
        Self::first_accepted(self.request::<LiveValuesRequest>(
            &ExtensionRoute::Named(HIDL_SERVER_NAME.to_owned()),
            &params,
        ))
    }

    /// `hidl/capabilities`: what the HIDL server can do, and whether live values can be had.
    pub fn hidl_capabilities_request(&mut self) -> Option<RequestId> {
        Self::first_accepted(self.request::<HidlCapabilitiesRequest>(
            &ExtensionRoute::Named(HIDL_SERVER_NAME.to_owned()),
            &Map::new(),
        ))
    }

    /// What the HIDL server said it can do, once [`Tools::hidl_capabilities_request`] was answered.
    pub fn hidl_capabilities(&self) -> Option<&HidlCapabilities> {
        self.hidl_capabilities.as_ref()
    }

    /// `textDocument/semanticTokens/full` (the delta of the last when the server does that). The
    /// answer is `Answer::Semantic` of [`LspRequestKind::SemanticTokens`].
    pub fn request_semantic_tokens(&mut self, path: &Path, line_count: u32) -> Option<RequestId> {
        self.lsp.semantic_tokens(path, line_count)
    }

    /// `completionItem/resolve` for the raw JSON of a completion item. The answer is
    /// `Answer::CompletionResolved` of [`LspRequestKind::ResolveCompletion`].
    pub fn resolve_completion_item(&mut self, path: &Path, item: Value) -> Option<RequestId> {
        self.lsp.resolve_completion(path, item)
    }

    /// `codeAction/resolve`. The answer is `Answer::ActionResolved` of
    /// [`LspRequestKind::ResolveCodeAction`].
    pub fn resolve_code_action_item(&mut self, path: &Path, item: Value) -> Option<RequestId> {
        self.lsp.resolve_code_action(path, item)
    }

    /// `codeLens/resolve`. The answer is `Answer::LensTitle` of [`LspRequestKind::ResolveCodeLens`].
    pub fn resolve_code_lens_item(&mut self, path: &Path, lens: &LspCodeLens) -> Option<RequestId> {
        self.lsp.resolve_code_lens(path, lens)
    }

    /// Rebuilds the HIDL values tree from the stopped session, asking the debugger for the
    /// children of every open node it has not given yet. Cheap: call it after a stop, after a
    /// variables answer, and when a node is opened.
    pub fn refresh_hidl_values(&mut self) {
        let wanted = self.hidl_values.refresh_from_debug(&self.debug);
        for reference in wanted {
            let _ = self.debug.request_variables(reference);
        }
    }

    /// Reads an extension event a host got from [`ToolsUpdate::extensions`]: keeps the HIDL values
    /// pane and the capabilities current, and returns the event as a typed result when it is one of
    /// the extra requests (colors, links, inline values, live values, capabilities).
    pub fn note_extension_event(&mut self, event: &ExtensionEvent) -> Option<LspExtra> {
        let extra = LspExtra::from_event(event)?;
        match &extra {
            LspExtra::LiveValues(Ok(values)) => self.hidl_values.apply_live(values),
            LspExtra::LiveValues(Err(error)) => {
                if is_no_session(error) {
                    self.hidl_values
                        .mark_unavailable("no debug session attached");
                } else {
                    self.hidl_values.mark_unavailable(format!("{error}"));
                }
            }
            LspExtra::Capabilities(Ok(caps)) => self.hidl_capabilities = Some(caps.clone()),
            _ => {}
        }
        Some(extra)
    }

    /// Gracefully stops any running LSP and DAP sessions (no-op when idle).
    pub fn shutdown(&mut self) {
        for end in self.endings() {
            end();
        }
    }

    /// What ends the running LSP and DAP sessions, one closure for each. They can take seconds and
    /// do not depend on each other, so a closing host runs them side by side. Dropping one without
    /// running it ends its session as well.
    pub fn endings(&mut self) -> Vec<Box<dyn FnOnce() + Send>> {
        let mut endings: Vec<Box<dyn FnOnce() + Send>> = Vec::new();
        if let Some(session) = self.debug.take_session() {
            endings.push(Box::new(move || {
                session.stop();
                session.dispose();
            }));
        }
        for leaving in self.debug.take_leaving() {
            endings.push(Box::new(move || drop(leaving.join())));
        }
        for server in self.lsp.take_servers() {
            endings.push(Box::new(move || server.dispose()));
        }
        endings
    }
}

/// The debugger and language commands beyond the first set: time travel, fault fixing, bulk
/// breakpoint edits, the HIDL panes, and the extended LSP requests. Shortcuts follow VS Code where
/// it has one (Alt+F10 / Alt+F5 are free in Hex).
fn debug_extra_commands() -> Vec<CommandDescriptor> {
    fn cmd(
        id: &'static str,
        label: &'static str,
        category: &'static str,
        shortcut: &'static str,
    ) -> CommandDescriptor {
        CommandDescriptor {
            id,
            label,
            category,
            shortcut,
            action: AppAction::RunCommand(id.into()),
        }
    }
    vec![
        cmd("debug.step_back", "Step Back", "Run", "Alt+F10"),
        cmd(
            "debug.reverse_continue",
            "Reverse Continue",
            "Run",
            "Alt+F5",
        ),
        cmd("debug.time_travel", "Show or Hide Time Travel", "Run", ""),
        cmd("debug.fix_and_resume", "Fix and Resume", "Run", ""),
        cmd(
            "debug.abandon_entry",
            "Skip Failed Call",
            "Run",
            "",
        ),
        cmd(
            "debug.patch_fault",
            "Continue with Value...",
            "Run",
            "",
        ),
        cmd("debug.why", "Show Value History", "Run", ""),
        cmd("debug.why_back", "Value History: Go to Previous Write", "Run", ""),
        cmd("debug.why_jump", "Value History: Go to Write", "Run", ""),
        cmd("debug.close_why", "Value History: Close", "Run", ""),
        cmd("debug.pin_value", "Pin Value to Timeline", "Run", ""),
        cmd("debug.next_hot_spot", "Go to Next Hot Line", "Run", ""),
        cmd("debug.add_watch", "Add Watch...", "Run", ""),
        cmd("debug.clear_watches", "Remove All Watches", "Run", ""),
        cmd(
            "debug.enable_all_breakpoints",
            "Enable All Breakpoints",
            "Run",
            "",
        ),
        cmd(
            "debug.disable_all_breakpoints",
            "Disable All Breakpoints",
            "Run",
            "",
        ),
        cmd(
            "debug.remove_all_breakpoints",
            "Remove All Breakpoints",
            "Run",
            "Ctrl+Shift+F9",
        ),
        cmd("debug.show_console", "Show Debug Console", "View", "Ctrl+Shift+Y"),
        cmd("hidl.values", "Show Variables", "View", ""),
        cmd("hidl.console", "Show HIDL Console", "View", ""),
        cmd(
            "hidl.live_values",
            "Refresh HIDL Live Values",
            "Language",
            "",
        ),
        cmd(
            "hidl.capabilities",
            "Show HIDL Language Server Capabilities",
            "Language",
            "",
        ),
        cmd(
            "hidl.fix_all_performance",
            "HIDL: Fix All Performance Issues in File",
            "Language",
            "",
        ),
        cmd("hidl.convert_all", "HIDL: Convert All in Project", "Language", ""),
        cmd(
            "lsp.document_colors",
            "Show Document Colors",
            "Language",
            "",
        ),
        cmd("lsp.document_links", "Show Document Links", "Language", ""),
        cmd(
            "lsp.semantic_tokens",
            "Refresh Semantic Highlighting",
            "Language",
            "",
        ),
        cmd("lsp.set_up", "Languages and Tools...", "Language", ""),
        cmd("lsp.inline_values", "Show Inline Values", "Language", ""),
        cmd("tasks.run_test_task", "Run Test Task", "Tasks", ""),
        cmd("tasks.run_watch_task", "Run Watch Task", "Tasks", ""),
    ]
}
