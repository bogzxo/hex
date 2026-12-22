//! Optional Hex terminal plugin host integration over Horizon's `terminal-hidl` plugin host
//! (`horizon_ui::terminal_widget::plugin_host::TerminalPluginHost`), matching C#
//! `DawnScene.Terminal.cs` (`HexApiFunctions`, `HexTerminalApi`, `ITerminalHostUi`).
//!
//! Safety & isolation guarantees:
//! - Opt-in only: `Terminal::new()` leaves plugins disabled (`None`).
//! - Untrusted plugins are denied by default (`PluginTrustPolicy::default()` sets
//!   `workspace_trusted: false`, `allow_user_plugins: false`, and empty `open_roots`).
//! - `start_new_plugins` is always forced to `false` so dropping files into a plugin folder
//!   never auto-executes code.
//! - `HexHostServices::new_pane` creates real `TerminalWidget` panes with profile/cwd metadata
//!   only and never launches an OS shell.
//! - No user directories or credentials are read implicitly.
//!
//! - `HexPluginHost::new` registers [`HEX_API_FUNCTIONS`] (`file`, `workspace`, `problem`,
//!   `clear_problems`) directly via `TerminalPluginHost::add_members` before any plugin loads,
//!   and calls `register_builtin_commands()` once so Horizon's built-in terminal commands are
//!   not duplicated.
//! - Pane problem events are drained via `take_problem_events()` (`ProblemEvent::Found` /
//!   `ProblemEvent::Cleared`), preserving plugin-added problems (`matcher == "plugin"`) when a
//!   shell Return clears pane-read matcher output.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use horizon_hidl::Value;
use horizon_terminal::commands::KeyPress;
use horizon_terminal::hidl::{ApiFunction, HostError, TerminalHostOptions};
use horizon_terminal::problems::links::TerminalLink;
use horizon_terminal::profiles::{ProfileSet, TerminalProfile};
use horizon_ui::settings::MemorySource;
use horizon_ui::terminal_widget::TerminalWidget;
use horizon_ui::terminal_widget::plugin_host::{
    ProblemEvent, SettingsBridge, TerminalHostServices, TerminalPluginHost,
};

use super::hooks::TerminalEvent;
use super::tasks::{TerminalProblem, code_after};

/// Hex's four extra members on the script `terminal` object (C# `DawnScene.HexApiFunctions`).
pub const HEX_API_FUNCTIONS: &[ApiFunction] = &[
    ApiFunction::new(
        "file",
        "",
        "The path of the file on screen in Hex, \"\" for one that was never saved.",
        0,
    ),
    ApiFunction::new("workspace", "", "The folders of Hex's workspace.", 0),
    ApiFunction::new(
        "problem",
        "path, line, column, message, warning?",
        "Puts a problem in Hex's Problems panel, from a terminal's output say.",
        5,
    ),
    ApiFunction::new(
        "clear_problems",
        "",
        "Takes the problems the terminal put in Hex's Problems panel out again.",
        0,
    ),
];

/// Summary of one loaded plugin for Hex's UI and diagnostics.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginSummary {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub failed: Option<String>,
}

/// Explicit trust and enablement policy governing terminal plugins and plugin file opens.
///
/// Defaults deny all non-built-in plugins and all plugin file-open requests until the user
/// explicitly opts in.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PluginTrustPolicy {
    /// Whether the active workspace has been explicitly trusted by the user.
    pub workspace_trusted: bool,
    /// Explicit user opt-in for running non-built-in plugins.
    pub allow_user_plugins: bool,
    /// Plugin IDs or folder names explicitly disabled (ASCII case-insensitive).
    pub disabled_plugins: Vec<String>,
    /// Explicitly approved non-built-in plugin folders.
    pub trusted_folders: Vec<PathBuf>,
    /// Explicitly approved root folders that plugin file-open calls may access.
    pub open_roots: Vec<PathBuf>,
}

impl PluginTrustPolicy {
    /// True if `name` matches an explicitly disabled plugin id or folder name.
    #[must_use]
    pub fn is_disabled(&self, name: &str) -> bool {
        self.disabled_plugins
            .iter()
            .any(|item| item.eq_ignore_ascii_case(name))
    }

    /// Disables or re-enables a plugin by id/folder name.
    pub fn set_disabled(&mut self, name: &str, disabled: bool) {
        self.disabled_plugins
            .retain(|item| !item.eq_ignore_ascii_case(name));
        if disabled && !name.is_empty() {
            self.disabled_plugins.push(name.to_owned());
        }
    }

    /// Whether a plugin folder may be loaded under this policy.
    ///
    /// Built-in plugins are permitted unless explicitly disabled. Non-built-in plugins
    /// require `allow_user_plugins` plus either `workspace_trusted` or explicit folder approval.
    #[must_use]
    pub fn allows_folder(&self, folder: &Path, built_in: bool) -> bool {
        let name = folder
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        if !name.is_empty() && self.is_disabled(name) {
            return false;
        }
        if built_in {
            return true;
        }
        if !self.allow_user_plugins {
            return false;
        }
        if self.workspace_trusted {
            return true;
        }
        let target = normalize_for_compare(folder);
        self.trusted_folders
            .iter()
            .any(|allowed| target.starts_with(normalize_for_compare(allowed)))
    }

    /// Whether a plugin may ask Hex to open `path`. Denies traversal, untrusted workspaces,
    /// and any path outside explicit `open_roots`.
    #[must_use]
    pub fn allows_file(&self, path: &Path) -> bool {
        if !self.workspace_trusted || self.open_roots.is_empty() {
            return false;
        }
        if path.components().any(|c| c.as_os_str() == "..") {
            return false;
        }
        let target = normalize_for_compare(path);
        self.open_roots
            .iter()
            .any(|root| target.starts_with(normalize_for_compare(root)))
    }
}

fn normalize_for_compare(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Shared mutable host state read by [`Self::dispatch`] and [`HexHostServices`].
#[derive(Clone)]
pub struct HexApiContext {
    pub active_file: Rc<RefCell<Option<String>>>,
    pub workspace_folders: Rc<RefCell<Vec<String>>>,
    pub problems: Rc<RefCell<Vec<TerminalProblem>>>,
    pub events: Rc<RefCell<Vec<TerminalEvent>>>,
}

impl HexApiContext {
    /// Dispatches one of Hex's four extra `terminal.*` API functions (`HEX_API_FUNCTIONS`).
    pub fn dispatch(&self, name: &str, args: &[Value]) -> Result<Value, HostError> {
        match name {
            "file" => Ok(Value::String(
                self.active_file.borrow().clone().unwrap_or_default(),
            )),
            "workspace" => Ok(Value::Array(
                self.workspace_folders
                    .borrow()
                    .iter()
                    .cloned()
                    .map(Value::String)
                    .collect(),
            )),
            "problem" => {
                let path = match args.first() {
                    Some(Value::String(s)) if !s.is_empty() => s.clone(),
                    _ => return Err(HostError::failed("problem requires a non-empty path")),
                };
                let line = match args.get(1) {
                    Some(Value::Number(n)) if n.is_finite() => (*n).max(1.0) as usize,
                    _ => return Err(HostError::failed("problem requires a line number")),
                };
                let column = match args.get(2) {
                    Some(Value::Number(n)) if n.is_finite() => (*n).max(1.0) as usize,
                    None | Some(Value::Null) => 1,
                    _ => 1,
                };
                let message = match args.get(3) {
                    Some(Value::String(s)) => code_after(s),
                    _ => return Err(HostError::failed("problem requires a message string")),
                };
                let warning = matches!(args.get(4), Some(Value::Bool(true)));
                let problem = TerminalProblem {
                    path,
                    line: line.saturating_sub(1),
                    column: column.saturating_sub(1),
                    message,
                    warning,
                    matcher: "plugin".to_owned(),
                };
                let mut list = self.problems.borrow_mut();
                if !list.iter().any(|existing| existing.same_as(&problem)) {
                    list.push(problem.clone());
                    drop(list);
                    self.events
                        .borrow_mut()
                        .push(TerminalEvent::Problem(problem));
                }
                Ok(Value::Null)
            }
            "clear_problems" => {
                let mut list = self.problems.borrow_mut();
                if !list.is_empty() {
                    list.clear();
                    drop(list);
                    self.events.borrow_mut().push(TerminalEvent::ProblemsCleared);
                }
                Ok(Value::Null)
            }
            _ => Err(HostError::unsupported(format!(
                "unknown Hex terminal API function: {name}"
            ))),
        }
    }
}

/// Implementation of Horizon's [`TerminalHostServices`] routing all plugin UI requests
/// back into Hex's typed [`TerminalEvent`] queue without launching shells or opening
/// untrusted files.
struct HexHostServices {
    trust: Rc<RefCell<PluginTrustPolicy>>,
    events: Rc<RefCell<Vec<TerminalEvent>>>,
    initial_cols: usize,
    initial_rows: usize,
}

impl TerminalHostServices for HexHostServices {
    fn new_pane(
        &mut self,
        profile: Option<&TerminalProfile>,
        folder: Option<&str>,
    ) -> Result<TerminalWidget, HostError> {
        let mut pane = TerminalWidget::new(self.initial_cols.max(2), self.initial_rows.max(1));
        if profile.is_some() || folder.is_some() {
            pane.set_profile(profile, folder);
        }
        // Never spawn an OS shell from a plugin request; the host decides whether to launch.
        Ok(pane)
    }

    fn open_file(&mut self, path: &Path, line: usize) -> Result<(), HostError> {
        if !self.trust.borrow().allows_file(path) {
            return Err(HostError::failed(format!(
                "opening {} is not permitted under the current trust policy",
                path.display()
            )));
        }
        let target = path.to_string_lossy().into_owned();
        self.events
            .borrow_mut()
            .push(TerminalEvent::FileLinkRequested(TerminalLink {
                target: target.clone(),
                from: 0,
                to: 0,
                file: Some(target),
                line,
                column: 1,
            }));
        Ok(())
    }

    fn palette(&mut self) -> Result<(), HostError> {
        self.events.borrow_mut().push(TerminalEvent::PaletteRequested);
        Ok(())
    }

    fn choose(
        &mut self,
        id: u64,
        title: &str,
        message: &str,
        items: &[String],
    ) -> Result<(), HostError> {
        self.events
            .borrow_mut()
            .push(TerminalEvent::PluginChoiceRequested {
                id,
                title: title.to_owned(),
                message: message.to_owned(),
                items: items.to_vec(),
            });
        Ok(())
    }

    fn ask_text(
        &mut self,
        id: u64,
        title: &str,
        message: &str,
        initial: &str,
    ) -> Result<(), HostError> {
        self.events
            .borrow_mut()
            .push(TerminalEvent::PluginTextRequested {
                id,
                title: title.to_owned(),
                message: message.to_owned(),
                initial: initial.to_owned(),
            });
        Ok(())
    }

    fn show_settings(&mut self) -> Result<(), HostError> {
        self.events
            .borrow_mut()
            .push(TerminalEvent::SettingsRequested);
        Ok(())
    }

    fn zoom(&mut self, steps: f32) -> Result<(), HostError> {
        self.events
            .borrow_mut()
            .push(TerminalEvent::ZoomRequested { steps });
        Ok(())
    }

    fn copy_text(&mut self, text: &str) -> Result<(), HostError> {
        self.events
            .borrow_mut()
            .push(TerminalEvent::ClipboardWrite(text.to_owned()));
        Ok(())
    }

    fn say(&mut self, text: &str) -> Result<(), HostError> {
        self.events.borrow_mut().push(TerminalEvent::StatusMessage {
            text: text.to_owned(),
            error: false,
        });
        Ok(())
    }

    fn notify(&mut self, text: &str, error: bool) -> Result<(), HostError> {
        self.events.borrow_mut().push(TerminalEvent::StatusMessage {
            text: text.to_owned(),
            error,
        });
        Ok(())
    }
}

/// Optional Hex wrapper around Horizon's [`TerminalPluginHost`] enforcing explicit opt-in,
/// workspace/folder trust checks, safe defaults, and typed Hex event delivery.
pub struct HexPluginHost {
    inner: TerminalPluginHost,
    trust: Rc<RefCell<PluginTrustPolicy>>,
    api_ctx: HexApiContext,
    events: Rc<RefCell<Vec<TerminalEvent>>>,
    problems: Rc<RefCell<Vec<TerminalProblem>>>,
}

impl HexPluginHost {
    /// Creates a new plugin host with `start_new_plugins` forced to `false`.
    /// Does not read disk or run any plugins until an explicit `load_*` call is made.
    #[must_use]
    pub fn new(
        mut options: TerminalHostOptions,
        trust: PluginTrustPolicy,
        profiles: ProfileSet,
        events: Rc<RefCell<Vec<TerminalEvent>>>,
        problems: Rc<RefCell<Vec<TerminalProblem>>>,
        active_file: Rc<RefCell<Option<String>>>,
        workspace_folders: Rc<RefCell<Vec<String>>>,
        initial_cols: usize,
        initial_rows: usize,
    ) -> Self {
        options.start_new_plugins = false;
        if options.name.is_empty() {
            options.name = "hex".to_owned();
        }
        if options.names.is_empty() {
            options.names = vec!["terminal".to_owned()];
        }
        if trust.workspace_trusted && options.open_roots.is_empty() {
            options.open_roots = trust.open_roots.clone();
        }

        let trust_rc = Rc::new(RefCell::new(trust));
        let services = Box::new(HexHostServices {
            trust: Rc::clone(&trust_rc),
            events: Rc::clone(&events),
            initial_cols,
            initial_rows,
        });
        // The plugin host keeps whether each plugin is on in its settings as `disabled_plugins`
        // (C# `TerminalHost.DISABLED_SETTING`). It starts from the list Hex's settings hold and
        // says every change as `PluginsToggled`, for the settings owner to keep.
        let seed: Vec<Value> = trust_rc
            .borrow()
            .disabled_plugins
            .iter()
            .cloned()
            .map(Value::String)
            .collect();
        let mut source = MemorySource::new(
            "terminal",
            Vec::new(),
            vec![("disabled_plugins".to_owned(), Value::Array(seed))],
        );
        let changed_trust = Rc::clone(&trust_rc);
        let changed_events = Rc::clone(&events);
        source.on_change = Some(Box::new(move |key, value| {
            if key != "disabled_plugins" {
                return;
            }
            let disabled: Vec<String> = match value {
                Some(Value::Array(items)) => items
                    .iter()
                    .filter_map(|item| item.as_str().map(str::to_owned))
                    .collect(),
                _ => Vec::new(),
            };
            changed_trust.borrow_mut().disabled_plugins.clone_from(&disabled);
            changed_events
                .borrow_mut()
                .push(TerminalEvent::PluginsToggled { disabled });
        }));
        let settings = SettingsBridge::over(source);
        let mut inner = TerminalPluginHost::new(options, settings, profiles, services);
        inner.core_mut().register_builtin_commands();

        let api_ctx = HexApiContext {
            active_file,
            workspace_folders,
            problems: Rc::clone(&problems),
            events: Rc::clone(&events),
        };
        let member_ctx = api_ctx.clone();
        let member_trust = Rc::clone(&trust_rc);
        if let Err(err) = inner.add_members(
            HEX_API_FUNCTIONS,
            move |plugin: &str, member: &str, args: &[Value]| {
                if !plugin.is_empty() && member_trust.borrow().is_disabled(plugin) {
                    return Err(HostError::denied(format!(
                        "plugin {plugin} is disabled"
                    )));
                }
                member_ctx.dispatch(member, args)
            },
        ) {
            events.borrow_mut().push(TerminalEvent::StatusMessage {
                text: format!("Failed to register Hex terminal API members: {err}"),
                error: true,
            });
        }

        Self {
            inner,
            trust: trust_rc,
            api_ctx,
            events,
            problems,
        }
    }

    /// Borrowed access to the underlying Horizon plugin host.
    #[must_use]
    pub fn inner(&self) -> &TerminalPluginHost {
        &self.inner
    }

    /// Mutable access to the underlying Horizon plugin host.
    pub fn inner_mut(&mut self) -> &mut TerminalPluginHost {
        &mut self.inner
    }

    /// Current trust policy snapshot.
    #[must_use]
    pub fn trust_policy(&self) -> PluginTrustPolicy {
        self.trust.borrow().clone()
    }

    /// Replaces the live trust policy.
    pub fn set_trust_policy(&mut self, trust: PluginTrustPolicy) {
        *self.trust.borrow_mut() = trust;
    }

    /// Grants or revokes explicit workspace trust.
    pub fn set_workspace_trusted(&mut self, trusted: bool) {
        self.trust.borrow_mut().workspace_trusted = trusted;
    }

    /// Plugin ids/folder names switched off now (the live trust policy's list).
    #[must_use]
    pub fn disabled_plugins(&self) -> Vec<String> {
        self.trust.borrow().disabled_plugins.clone()
    }

    /// Takes the list of switched-off plugins Hex's settings hold: a loaded plugin that is on
    /// and on the list is switched off now. A plugin taken off the list is switched on again at
    /// the next start (starting one needs the host's own panel).
    pub fn set_disabled_plugins(&mut self, names: &[String]) {
        let same = {
            let current = &self.trust.borrow().disabled_plugins;
            current.len() == names.len()
                && names
                    .iter()
                    .all(|n| current.iter().any(|c| c.eq_ignore_ascii_case(n)))
        };
        if same {
            return;
        }
        self.trust.borrow_mut().disabled_plugins = names.to_vec();
        for summary in self.plugin_summaries() {
            if summary.enabled && names.iter().any(|n| n.eq_ignore_ascii_case(&summary.id)) {
                self.inner.core_mut().disable_plugin(&summary.id);
            }
        }
        self.drain_host_outputs();
    }

    /// The name of a plugin-registered command (not one of the terminal's own) on a key press.
    #[must_use]
    pub fn match_plugin_shortcut(&self, press: KeyPress) -> Option<String> {
        self.inner
            .core()
            .commands()
            .match_press(press)
            .filter(|command| command.owner().is_some())
            .map(|command| command.name().to_owned())
    }

    /// Enables or disables a plugin id/folder in the live trust policy.
    pub fn set_plugin_disabled(&mut self, name: &str, disabled: bool) {
        self.trust.borrow_mut().set_disabled(name, disabled);
    }

    /// Loads plugins from `root` only when permitted by the trust policy.
    /// Returns the number of plugins that started.
    pub fn load_plugins_if_allowed(&mut self, root: &Path, built_in: bool) -> usize {
        if !built_in && !self.trust.borrow().allow_user_plugins {
            self.events.borrow_mut().push(TerminalEvent::StatusMessage {
                text: format!(
                    "Skipped untrusted plugin folder {} (user plugins disabled)",
                    root.display()
                ),
                error: false,
            });
            return 0;
        }
        if !built_in && !self.trust.borrow().allows_folder(root, false) {
            self.events.borrow_mut().push(TerminalEvent::StatusMessage {
                text: format!("Skipped untrusted plugin folder {}", root.display()),
                error: false,
            });
            return 0;
        }
        let started = self.inner.load_plugins(root, built_in);
        self.drain_host_outputs();
        started
    }

    /// Loads one plugin folder if permitted by the trust policy.
    pub fn load_plugin_if_allowed(&mut self, folder: impl Into<PathBuf>, built_in: bool) -> bool {
        let folder = folder.into();
        if !self.trust.borrow().allows_folder(&folder, built_in) {
            return false;
        }
        let loaded = self.inner.load_plugin(folder, built_in);
        self.drain_host_outputs();
        loaded
    }

    /// Loads one in-memory plugin script if its logical folder is permitted by trust policy.
    pub fn load_plugin_source_if_allowed(
        &mut self,
        folder: impl Into<PathBuf>,
        source: &str,
        built_in: bool,
    ) -> bool {
        let folder = folder.into();
        if !self.trust.borrow().allows_folder(&folder, built_in) {
            return false;
        }
        let loaded = self.inner.load_plugin_source(folder, source);
        self.drain_host_outputs();
        loaded
    }

    /// Dispatches one of Hex's four extra `terminal.*` API functions (`HEX_API_FUNCTIONS`)
    /// through the registered `HostMembers` path on [`TerminalPluginHost`].
    pub fn call_hex_api(&mut self, name: &str, args: &[Value]) -> Result<Value, HostError> {
        let result = self.inner.call("", name, args);
        self.drain_host_outputs();
        result
    }

    /// Direct access to Hex's shared API context (active file, workspace folders, problems, events).
    #[must_use]
    pub fn api_context(&self) -> &HexApiContext {
        &self.api_ctx
    }

    /// All terminal object functions exposed to plugins (built-in plus Hex's extra members).
    #[must_use]
    pub fn member_functions(&self) -> Vec<ApiFunction> {
        self.inner.core().member_functions()
    }

    /// Invokes a built-in or plugin-registered command by name through the plugin host.
    pub fn run_command(&mut self, name: &str) -> bool {
        let ran = matches!(
            self.inner
                .call("", "run", &[Value::String(name.to_owned())]),
            Ok(Value::Bool(true))
        );
        self.drain_host_outputs();
        ran
    }

    /// Summaries of all loaded plugins (id, name, enabled, failure message).
    #[must_use]
    pub fn plugin_summaries(&self) -> Vec<PluginSummary> {
        self.inner
            .core()
            .plugins()
            .iter()
            .map(|plugin| PluginSummary {
                id: plugin.id(),
                name: plugin.name().to_owned(),
                enabled: plugin.enabled(),
                failed: plugin.failed().map(str::to_owned),
            })
            .collect()
    }

    /* Event delivery */

    pub fn started(&mut self) {
        self.inner.started();
        self.drain_host_outputs();
    }

    pub fn tabs_changed(&mut self) {
        self.inner.tabs_changed();
        self.drain_host_outputs();
    }

    pub fn focus_changed(&mut self) {
        self.inner.focus_changed();
        self.drain_host_outputs();
    }

    pub fn shell_exited(&mut self, code: i32) {
        self.inner.shell_exited(code);
        self.drain_host_outputs();
    }

    pub fn theme_changed(&mut self, name: &str) {
        self.inner.theme_changed(name);
        self.drain_host_outputs();
    }

    pub fn line_run(&mut self, line: &str) -> bool {
        let handled = self.inner.line_run(line);
        self.drain_host_outputs();
        handled
    }

    /// Forwards keys typed by hand into the host-owned plugin tab strip (which monitors input
    /// automatically; do not double-count with [`Self::typed`]).
    pub fn type_text(&mut self, text: &str) {
        self.inner.type_text(text);
        self.drain_host_outputs();
    }

    /// Reports keys typed into an external pane that the host did not open.
    /// Host-owned panes monitor input automatically; use [`Self::type_text`] for those instead.
    pub fn typed(&mut self, bytes: &str) -> bool {
        let kept = self.inner.typed(bytes);
        self.drain_host_outputs();
        kept
    }

    pub fn answer_choice(&mut self, id: u64, picked: Option<usize>) -> bool {
        let ok = self.inner.answer_choice(id, picked);
        self.drain_host_outputs();
        ok
    }

    pub fn answer_text(&mut self, id: u64, text: Option<String>) -> bool {
        let ok = self.inner.answer_text(id, text);
        self.drain_host_outputs();
        ok
    }

    pub fn note_changed(&mut self, path: impl AsRef<Path>) -> bool {
        self.inner.note_changed(path)
    }

    pub fn load_keys(&mut self) {
        self.inner.load_keys();
        self.drain_host_outputs();
    }

    /// Advances plugin timers, queued calls, TUI requests, and problem/message draining.
    pub fn update(&mut self, dt: f32) -> usize {
        let ran = self.inner.update(dt);
        self.drain_host_outputs();
        ran
    }

    fn drain_host_outputs(&mut self) {
        for message in self.inner.take_messages() {
            self.events.borrow_mut().push(TerminalEvent::StatusMessage {
                text: message.text,
                error: message.error,
            });
        }
        for event in self.inner.take_problem_events() {
            match event {
                ProblemEvent::Found { problem, .. } => {
                    let problem = TerminalProblem::from_horizon(problem, None);
                    let mut list = self.problems.borrow_mut();
                    if !list.iter().any(|existing| existing.same_as(&problem)) {
                        list.push(problem.clone());
                        drop(list);
                        self.events
                            .borrow_mut()
                            .push(TerminalEvent::Problem(problem));
                    }
                }
                ProblemEvent::Cleared { .. } => {
                    // Only clear pane-read problems; preserve plugin-added ones (`matcher == "plugin"`).
                    let mut list = self.problems.borrow_mut();
                    let before = list.len();
                    list.retain(|existing| existing.matcher == "plugin");
                    if list.len() != before {
                        drop(list);
                        self.events
                            .borrow_mut()
                            .push(TerminalEvent::ProblemsCleared);
                    }
                }
            }
        }
    }
}
