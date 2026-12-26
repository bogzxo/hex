//! Host integration for `crate::tools` inside `HexApp`.
//!
//! Solely owns `src/app/tools.rs`. Uses explicit `crate::` paths and existing private
//! `HexApp` fields without editing `app.rs`, `panels.rs`, `commands.rs`, or `bridge.rs`.
//!
//! Per-instance state lives in [`ToolsState`] (cheap `Default`, no global state).
//! Never launches external processes unasked; preserves explicit workspace trust gating.

use std::path::{Path, PathBuf};

use horizon::prelude::SceneContext;
use horizon::ui::WidgetId;
use horizon::ui::editor::CodeEditor;
use horizon_tooling::{Answer, CompletionTrigger, LspPosition, LspRange, PositionEncodingKind};

use crate::app::shell::{NoticeAction, NoticeSeverity};
use crate::bridge::{AppAction, BottomTab};
use crate::dock::{BOTTOM_ID, DockWorkbenchHost, SIDEBAR_ID};
use crate::editor::EditorTab;
use crate::tools::lifecycle::{DocumentLifecycleOutcome, MissingServerNotice, ServerSelection};
use crate::tools::lsp::{Edited, LspCompleted, LspEvent, LspRequestKind};
use crate::tools::output::{OutputChannelId, OutputStream};
use crate::tools::tasks::{TaskGroup, TaskPlan};
use crate::tools::{
    DebugManagerEvent, DebugPanel, ExtensionEvent, OutputPanel, ProblemsPanel, Tools,
};

pub(in crate::app) mod data_tip;
mod debuggers;
mod extras;
mod kept_stops;
mod overlays;
mod renamed_files;
mod run;
pub(in crate::app) mod sessions;
mod setup;
mod setup_f5;
pub(in crate::app) mod stop_menu;
mod workspace_edits;
#[cfg(test)]
mod workspace_edits_tests;

pub(super) use extras::{ExtrasState, FileAnswer, PanelIds};
pub(super) use sessions::{
    CodeActionsSession, CompletionSession, HoverSession, IntelligenceState,
    RenameSession, RequestMark,
};

/// Per-instance host state for tools integration (add `tools_state: ToolsState` to `HexApp`).
#[derive(Debug, Default)]
pub(super) struct ToolsState {
    /// Text queued for the OS clipboard via `SceneContext::commands.copy_text`.
    pub(super) pending_clipboard: Option<String>,
    /// The game that runs, as the debugger knows it.
    pub(super) debugged_game: Option<run::DebuggedGame>,
    /// Most recently resolved task plan (never executed here; handed to terminal/host).
    pub(super) pending_task_plan: Option<TaskPlan>,
    /// What the language servers answered, with the guarded ways to act on it (completion list,
    /// hover, code actions, rename, HIDL layout tree, extension events).
    pub(super) intelligence: IntelligenceState,
    /// Last hover markdown/text received from LSP.
    pub(super) last_hover: Option<String>,
    /// Last completion items received from LSP (label list for host popup wiring).
    pub(super) last_completions: Vec<String>,
    /// Last action line shown in the editor gutter lightbulb.
    pub(super) action_line: Option<usize>,
    /// Last active document path synced to the editor breakpoint gutter.
    pub(super) last_gutter_path: Option<PathBuf>,
    /// Last debug execution line synced to the editor (`None` when not stopped in active file).
    pub(super) last_exec_line: Option<Option<u32>>,
    /// The program stopped, and its line isn't in the middle of the code yet.
    centers_stop: bool,
    /// Tracks whether `DebugPanel` needs a snapshot refresh on this tick.
    pub(super) debug_panel_dirty: bool,
    pub(super) debug_trust_needed: bool,
    /// What waits for the user's yes to a folder.
    pub(super) after_trust: Option<run::AfterTrust>,
    /// What the card says that offers a way on after a start that was refused.
    refused: Option<String>,
    /// The Python that was found to have debugpy.
    pub(super) python_with_debugpy: Option<String>,
    /// Tracks whether `OutputPanel` needs a snapshot refresh on this tick.
    pub(super) output_panel_dirty: bool,
    /// Cached project summary from the last workspace open (read-only discovery).
    pub(super) project_summary: Option<crate::tools::ProjectSummary>,
    /// Where the debug toolbar, scrubber, console, values pane and task picker are mounted.
    pub(super) panel_ids: PanelIds,
    /// What the extended LSP requests answered (colors, links, inline values, semantic tokens,
    /// resolves).
    pub(super) extras: ExtrasState,
    /// What the language servers still need (the `⚠ Set Up` item and its dialog).
    pub(super) setup: setup::SetupState,
    /// The debugger that is being fetched and the build that F5 waits for.
    pub(super) debuggers: debuggers::DebuggersState,
    /// The box for a breakpoint's condition, message or count while it is open.
    pub(super) stop_prompt: Option<stop_menu::StopPrompt>,
    /// Which project the breakpoints are of, and when they are written.
    pub(super) stops: kept_stops::StopsState,
    /// The window of "Configure Tasks" (`app/tools/setup_f5.rs`).
    pub(super) setup_f5: setup_f5::SetupF5State,
}

impl super::HexApp {
    /// Handles workspace open/change: updates tool roots, refreshes
    /// `tasks.hor`, and rebinds already-open documents whose server root/solution changed.
    /// Does NOT auto-trust the workspace or execute any workspace command.
    pub(super) fn tools_on_workspace_opened(
        &mut self,
        primary: Option<PathBuf>,
        extra: Vec<PathBuf>,
    ) {
        if primary.as_deref() != self.tools.workspace_root() {
            self.tools_start_goes_on();
            self.tools_forget_trust_question();
        }
        self.tools
            .set_workspace_roots(primary.clone(), extra.clone());
        self.stops_of_project(primary.as_deref());
        // What asks for the project reads it then, see `tools_refresh_launch_summary`.
        self.tools_state.project_summary = None;
        let active_path = self.editor.active_path().map(Path::to_path_buf);
        let _ = self.tools.refresh_tasks(active_path.as_deref(), None);

        let open_docs: Vec<(PathBuf, Vec<String>, Option<String>)> = self.with_editor(|ed| {
            ed.tabs()
                .iter()
                .filter_map(|t| {
                    let path = t.path()?.to_path_buf();
                    let lines: Vec<String> = t.document().lines().to_vec();
                    let lang = Some(t.language_id());
                    Some((path, lines, lang))
                })
                .collect()
        });
        let outcomes = self
            .tools
            .on_workspace_changed(primary, extra, &open_docs, true);
        self.tools_record_outcomes(outcomes);
        self.tools_state.debug_panel_dirty = true;
        self.tools_state.output_panel_dirty = true;
    }

    /// Connects a newly opened document to its language server (respecting trust/opt-in gating)
    /// and syncs breakpoint gutter marks + execution line onto the mounted editor.
    pub(super) fn tools_on_document_opened(&mut self, path: &Path) {
        self.with_editor(|_| ());
        let tab = self.editor.tabs().iter().find(|t| t.path() == Some(path) && !t.is_diff());
        // The files of the last session go to their servers together, after the first frame.
        if let Some(tab) = tab.filter(|_| !self.restored_tools_pending) {
            if !self.documents_state.told.contains(&tab.id()) {
                self.documents_state.told.push(tab.id());
            }
            let lines = || tab.document().lines().to_vec();
            let lang = tab.language_id();
            let outcome = self
                .tools
                .on_document_opened(path, lines, Some(&lang), true);
            self.tools_record_outcomes(vec![outcome]);
        }
        self.tools_state.last_gutter_path = None;
        self.tools_sync_active_editor_gutter();
    }

    /// Notifies LSP of a save and refreshes `tasks.hor` if a task file was saved.
    pub(super) fn tools_on_document_saved(&mut self, path: &Path, text: Option<String>) {
        // a saved .hor is the fix while a HIDL session is paused
        self.tools_apply_fix_on_save(path, text.clone());
        // Clear any dimmed last-run heatmap once the file is edited/saved.
        self.tools_state.extras.heatmap.clear_if_path(path);
        self.tools_state.last_gutter_path = None;
        self.diagnostics_dirty = true;
        self.tools.debug.breakpoints_saved(path);
        self.tools.on_document_saved(path, text);
        if path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case(crate::tools::TASKS_FILE))
        {
            self.tools.tasks.invalidate(path);
            let _ = self.tools.refresh_tasks(Some(path), None);
        }
    }

    /// Mirrors `HexLanguages.FollowMovedFiles` after Save As or file rename.
    pub(super) fn tools_on_document_moved(&mut self, old_path: &Path, new_path: &Path) {
        let info = self.with_editor(|ed| {
            let tab = ed.tabs().iter().find(|t| t.path() == Some(new_path))?;
            Some((tab.document().lines().to_vec(), tab.language_id()))
        });
        if let Some((lines, lang)) = info {
            let outcome =
                self.tools
                    .on_document_moved(old_path, new_path, lines, Some(&lang), true);
            self.tools_record_outcomes(vec![outcome]);
        }
        self.tools_state.last_gutter_path = None;
        self.tools_sync_active_editor_gutter();
    }

    /// Closes a document in LSP and forgets cached gutter state if it was active.
    pub(super) fn tools_on_document_closed(&mut self, path: &Path) {
        self.tools.on_document_closed(path);
        if self.tools_state.last_gutter_path.as_deref() == Some(path) {
            self.tools_state.last_gutter_path = None;
        }
    }

    /// Whether an edit of `path` has anybody to reach, a language server or counted lines.
    pub(super) fn tools_follows_edits(&self, path: &Path) -> bool {
        let extras = &self.tools_state.extras;
        !extras.game_heat.is_empty()
            || !extras.debug_heat.is_empty()
            || self.tools.lsp.document_server_key(path).is_some()
    }

    /// Tells the language server of an edited buffer once typing rests.
    pub(super) fn tools_on_document_edited(&mut self, path: &Path, lines: Vec<String>) {
        self.tools_counts_follow(path, &lines);
        let now_ms = self.now_ms();
        self.tools.on_document_edited(path, lines, now_ms);
    }

    /// What the document in `slot` tells the language server and the line counts after an edit: the lines that
    /// changed, so that a key costs the same in a file of any length.
    pub(super) fn tools_follow_document(&mut self, path: &Path, slot: WidgetId) {
        let known = self.tools.lsp.known_text(path);
        let extras = &self.tools_state.extras;
        let counts = !extras.game_heat.is_empty() || !extras.debug_heat.is_empty();
        let said = self.with_center_ui(|center| {
            center.get::<CodeEditor>(slot).map(|code| {
                let doc = code.document();
                (Edited::of(doc, known), doc.stamp(), counts.then(|| doc.lines().to_vec()))
            })
        });
        let Some((edited, now, lines)) = said.flatten() else {
            return;
        };
        if let Some(lines) = lines {
            self.tools_counts_follow(path, &lines);
        }
        let now_ms = self.now_ms();
        self.tools.on_document_changed(path, edited, now, now_ms);
    }

    /// The counts of a running game and of the debugger stay with their lines.
    fn tools_counts_follow(&mut self, path: &Path, lines: &[String]) {
        let extras = &mut self.tools_state.extras;
        let game = extras.game_heat.follow(path, lines);
        if extras.debug_heat.follow(path, lines) || game {
            extras.heatmap.dirty = true;
        }
    }

    /// Stops servers rooted under a folder before deletion/move.
    pub(super) fn tools_on_folder_deleting(&mut self, folder: &Path) {
        self.tools.on_folder_deleting(folder);
        self.tools_state.output_panel_dirty = true;
    }

    /// Launches debugging scoped to a single test filter (called by Slot 1 for
    /// `testing_take_debug_request()`).
    #[allow(dead_code)]
    pub(super) fn tools_debug_test(&mut self, test_name: &str, cwd: Option<&Path>) {
        let name = test_name.trim();
        let target_cwd = cwd.map(Path::to_path_buf).or_else(|| self.primary_root());
        if name.is_empty() {
            self.tools_debug_or_continue();
            return;
        }
        self.set_status(
            format!(
                "Debugging test '{name}'{}",
                target_cwd
                    .as_ref()
                    .map(|p| format!(" in {}", p.display()))
                    .unwrap_or_default()
            ),
            false,
        );
        self.tools_debug_or_continue();
        self.tools_state.debug_panel_dirty = true;
    }

    /// Returns the most recently resolved `TaskPlan` for the terminal/host to execute.
    pub(super) fn tools_take_pending_task_plan(&mut self) -> Option<TaskPlan> {
        self.tools_state.pending_task_plan.take()
    }

    /// Unified handler for `AppAction::{FormatActive, TriggerCompletion, GoToDefinition,
    /// FindReferences}` and `RunCommand(id)` across `lsp.*`, `code_server.*`, `tools.*`,
    /// `debug.*`, and `tasks.*`. Returns `true` when handled so `app.rs` never double-dispatches.
    pub(super) fn tools_handle_command(&mut self, cmd_id: &str) -> bool {
        if let Some(argument) = cmd_id.strip_prefix("run.select_target:") {
            self.tools_select_launch(Some(argument));
            return true;
        }
        if self.debug_run_command(cmd_id) || self.stop_run_command(cmd_id) {
            return true;
        }
        let norm = Tools::normalize_command_id(cmd_id);
        match norm {
            "lsp.trigger_completion" => {
                self.tools_trigger_completion();
                true
            }
            "lsp.hover" => {
                self.tools_request_hover();
                true
            }
            "lsp.go_to_definition" => {
                self.tools_go_to_definition();
                true
            }
            "lsp.go_to_implementation" => {
                self.tools_go_to_kin(LspRequestKind::Implementation);
                true
            }
            "lsp.go_to_declaration" => {
                self.tools_go_to_kin(LspRequestKind::Declaration);
                true
            }
            "lsp.go_to_type_definition" => {
                self.tools_go_to_kin(LspRequestKind::TypeDefinition);
                true
            }
            "lsp.find_references" => {
                self.tools_find_references();
                true
            }
            "lsp.rename" => {
                self.tools_request_prepare_rename();
                true
            }
            "lsp.format_document" => {
                self.tools_format_active();
                true
            }
            "lsp.format_selection" => {
                self.tools_format_selection();
                true
            }
            "lsp.code_actions" => {
                self.tools_request_code_actions();
                true
            }
            "lsp.document_symbols" => {
                if let Some(loc) = self.active_location() {
                    if self.tools.request_document_symbols(&loc.path).is_none() {
                        self.tools_notify_no_server(&loc.path, "The list of symbols");
                    }
                }
                true
            }
            "debug.trust_not_now" => {
                self.tools_state.after_trust = None;
                true
            }
            "debug.trust_workspace_and_run" => {
                self.tools_trust_and_run();
                true
            }
            "debug.copy_call_stack" => {
                if let Some(text) = self.tools.copy_call_stack() {
                    self.tools_state.pending_clipboard = Some(text);
                    self.set_status("Copied call stack to clipboard", false);
                } else {
                    self.set_status("No call stack to copy", false);
                }
                true
            }
            "debug.toggle_breakpoint" | "debug.toggle_breakpoint_enabled" => {
                let loc = self.active_location();
                let actions = self.tools.dispatch_command(norm, loc.as_ref());
                self.queue.extend(actions);
                self.tools_state.last_gutter_path = None;
                self.tools_sync_active_editor_gutter();
                self.tools_state.debug_panel_dirty = true;
                true
            }
            "hidl.build_exe" => {
                self.hidl_build_open();
                self.hidl_build_start();
                true
            }
            "debug.continue" => {
                self.tools_debug_or_continue();
                self.tools_state.debug_panel_dirty = true;
                true
            }
            "debug.stop" => {
                self.tools_stop_debugging();
                true
            }
            "debug.detach" => {
                self.tools_detach_debugger();
                true
            }
            "debug.restart" => {
                self.tools_restart_debugging();
                true
            }
            "run.without_debugging" => {
                self.tools_run_without_debugging();
                true
            }
            "run.select_target" => {
                self.tools_select_launch(None);
                true
            }
            "run.show_targets" => {
                self.tools_list_launch_targets();
                true
            }
            "tools.trust_workspace" => {
                self.tools_trust_workspace();
                true
            }
            "tools.untrust_workspace" => {
                self.tools_untrust_workspace();
                true
            }
            "tools.start_language_server" => {
                self.tools_start_language_server();
                true
            }
            "tools.stop_language_server" => {
                self.tools_stop_language_server();
                true
            }
            "tools.show_status" => {
                self.tools_show_status();
                true
            }
            "tools.show_server_output" => {
                self.tools.output.set_active_channel(OutputChannelId::LanguageServers);
                self.tools_state.output_panel_dirty = true;
                self.queue.push(AppAction::ShowBottomTab(BottomTab::Output));
                true
            }
            "debug.step_over" | "debug.step_into" | "debug.step_out" | "debug.run_to_cursor" => {
                let loc = self.active_location();
                let actions = self.tools.dispatch_command(norm, loc.as_ref());
                self.queue.extend(actions);
                self.tools_state.debug_panel_dirty = true;
                true
            }
            "hidl.layout_tree" => {
                self.tools_hidl_layout_tree();
                true
            }
            "hidl.update_knowledge" => {
                self.tools_hidl_update_knowledge();
                true
            }
            "tasks.run_build_task" => {
                self.tools_run_build_task();
                true
            }
            "tasks.configure_tasks" => {
                self.tools_configure_tasks();
                true
            }
            "tasks.run_task" => {
                if self.tools_show_task_picker() {
                    return true;
                }
                let active = self.editor.active_path().map(Path::to_path_buf);
                let found = self.tools.refresh_tasks(active.as_deref(), None);
                if found.is_empty() {
                    self.tools.output.append_line(
                        OutputChannelId::Tasks,
                        "This folder has no tasks yet. Configure Tasks in the Run menu writes a file with them.",
                        OutputStream::System,
                        false,
                    );
                } else {
                    for task in &found {
                        self.tools.output.append_line(
                            OutputChannelId::Tasks,
                            format!("[{}] {} — {}", task.group.as_str(), task.name, task.command),
                            OutputStream::System,
                            false,
                        );
                    }
                }
                self.tools_state.output_panel_dirty = true;
                self.queue
                    .push(AppAction::RevealBottomTab(BottomTab::Output));
                true
            }
            _ => self.tools_handle_extra_command(cmd_id),
        }
    }

    pub(super) fn tools_trigger_completion(&mut self) {
        // With the list up, the same key shows what the items are or puts that away.
        let listed = self.with_mounted_editor(|ed| {
            let services = ed.services_mut();
            let listed = !services.completions().is_empty();
            if listed {
                services.toggle_completion_card();
            }
            listed
        });
        if listed == Some(true) {
            self.mount_active_editor();
            return;
        }
        let Some(mark) = self.tools_request_origin(Some(compute_word_start)) else {
            return;
        };
        let id = self.tools.request_completion(
            &mark.path,
            mark.lsp.line,
            mark.lsp.character,
            mark.word_start_lsp,
            CompletionTrigger::Invoked,
        );
        match id {
            Some(_) => self.tools_keep_mark(id, mark),
            None if self.intelligence_offer_words(mark.clone()) => {}
            None => self.tools_notify_no_server(&mark.path, "Code completion"),
        }
    }

    /// Requests hover documentation at the active caret.
    pub(super) fn tools_request_hover(&mut self) {
        let Some(mark) = self.tools_request_origin(None) else {
            return;
        };
        let id = self
            .tools
            .request_hover(&mark.path, mark.lsp.line, mark.lsp.character);
        match id {
            Some(_) => self.tools_keep_mark(id, mark),
            None => self.tools_notify_no_server(&mark.path, "The hover tooltip"),
        }
    }

    /// Requests go-to-definition at the active caret.
    /// `false` when no answer comes.
    pub(super) fn tools_go_to_definition(&mut self) -> bool {
        self.rooms_forget_peek();
        let Some(mark) = self.tools_request_origin(None) else {
            return false;
        };
        let asked = self.tools.request_definition(&mark.path, mark.lsp.line, mark.lsp.character);
        if asked.is_some() {
            self.tools_keep_mark(asked, mark);
            return true;
        }
        let comes = self.by_name_go_to_definition(&mark);
        if !comes {
            self.tools_notify_no_server(&mark.path, "Go to Definition");
        }
        comes
    }

    /// Goes to what implements the symbol at the caret, to where it is declared, or to where its type is.
    fn tools_go_to_kin(&mut self, kind: LspRequestKind) {
        self.rooms_forget_peek();
        let Some(mark) = self.tools_request_origin(None) else {
            return;
        };
        let (path, line, character) = (&mark.path, mark.lsp.line, mark.lsp.character);
        let (asked, what) = match kind {
            LspRequestKind::Implementation => {
                (self.tools.request_implementation(path, line, character), "Go to Implementation")
            }
            LspRequestKind::Declaration => {
                (self.tools.request_declaration(path, line, character), "Go to Declaration")
            }
            _ => (self.tools.request_type_definition(path, line, character), "Go to Type Definition"),
        };
        if asked.is_none() {
            self.tools_notify_no_server(&mark.path, what);
        }
    }

    /// Requests all references at the active caret (logs places to Output and jumps to first).
    /// `false` when no answer comes.
    pub(super) fn tools_find_references(&mut self) -> bool {
        let Some(mark) = self.tools_request_origin(None) else {
            return false;
        };
        let asked = self
            .tools
            .request_references(&mark.path, mark.lsp.line, mark.lsp.character, true)
            .is_some();
        if !asked {
            self.tools_notify_no_server(&mark.path, "Find All References");
        }
        asked
    }

    /// Asks whether the symbol at the caret can be renamed. The answer fills the rename session
    /// (`ToolsState::intelligence.rename`) with the current name; [`Self::tools_confirm_rename`]
    /// then asks for the rename with the new name.
    pub(super) fn tools_request_prepare_rename(&mut self) {
        let Some(mark) = self.tools_request_origin(None) else {
            return;
        };
        let id = self
            .tools
            .request_prepare_rename(&mark.path, mark.lsp.line, mark.lsp.character);
        match id {
            Some(_) => self.tools_keep_mark(id, mark),
            None => self.tools_notify_no_server(&mark.path, "Rename Symbol"),
        }
    }

    /// Requests full-document formatting using current tab size / spaces preference. The edits
    /// are applied only if the document is unchanged when the server answers.
    /// Requests code actions for the current caret.
    pub(super) fn tools_request_code_actions(&mut self) {
        let Some(mark) = self.tools_request_origin(None) else {
            return;
        };
        let range = LspRange::new(mark.lsp, mark.lsp);
        let id = self.tools.request_code_actions(&mark.path, range, None);
        match id {
            Some(_) => self.tools_keep_mark(id, mark),
            None => self.tools_notify_no_server(&mark.path, "Quick Fix"),
        }
    }

    /// Resolves the workspace's default build task (or suggests one read-only) WITHOUT executing it.
    pub(super) fn tools_run_build_task(&mut self) {
        let active = self.editor.active_path().map(Path::to_path_buf);
        let powershell = cfg!(windows);
        match self
            .tools
            .plan_default_task(&TaskGroup::Build, active.as_deref(), powershell)
        {
            Ok(Some(plan)) => {
                self.tools.output.set_active_channel(OutputChannelId::Tasks);
                self.tools.output.append_line(
                    OutputChannelId::Tasks,
                    format!(
                        "Prepared build task '{}' in {}: {}",
                        plan.root_task.name,
                        plan.working_folder.display(),
                        plan.command_line
                    ),
                    OutputStream::System,
                    false,
                );
                self.tools_state.pending_task_plan = Some(plan);
                self.tools_state.output_panel_dirty = true;
                self.queue
                    .push(AppAction::RevealBottomTab(BottomTab::Output));
            }
            Ok(None) => {
                self.tools_refresh_launch_summary();
                let suggested = self
                    .tools_state
                    .project_summary
                    .as_ref()
                    .map(crate::tools::TaskManager::suggest_tasks)
                    .unwrap_or_default();
                // The usual build of such a project. Whoever asked to build has asked for this.
                let build = suggested.into_iter().find(|t| t.group == TaskGroup::Build);
                let powershell = self.terminal_tasks_use_powershell();
                let plan = build.and_then(|build| {
                    let tasks = &self.tools.tasks;
                    tasks.build_plan(std::slice::from_ref(&build), &build, powershell).ok()
                });
                if let Some(plan) = plan {
                    self.tools_state.pending_task_plan = Some(plan);
                    return;
                } else {
                    self.set_status("No build task yet. Configure Tasks in the Run menu sets one up.", false);
                }
                self.queue
                    .push(AppAction::RevealBottomTab(BottomTab::Output));
            }
            Err(err) => {
                self.tools.output.append_line(
                    OutputChannelId::Tasks,
                    format!("Build task resolution failed: {err}"),
                    OutputStream::Stderr,
                    true,
                );
                self.tools_state.output_panel_dirty = true;
                self.set_status(err, true);
            }
        }
    }

    fn tools_queue_debug_actions(&mut self, actions: Vec<AppAction>) {
        use crate::tools::debug::debug_source_identity;

        for mut action in actions {
            if let AppAction::OpenFileAt { path, .. } = &mut action {
                let canonical = debug_source_identity(path);
                let tab_path =
                    self.editor
                        .tabs()
                        .iter()
                        .filter_map(|tab| tab.path())
                        .find(|open| {
                            *open == path.as_path() || debug_source_identity(open) == canonical
                        });
                *path = tab_path.map_or(canonical, Path::to_path_buf);
            }
            self.queue.push(action);
        }
    }

    /// Syncs breakpoint gutter marks and debug execution line onto the currently mounted editor.
    pub(super) fn tools_sync_active_editor_gutter(&mut self) {
        // Whoever asked for the place of the caret before has taken the text out of the window, and what is in its
        // place there would get the marks.
        self.mount_active_editor();
        let Some(active_path) = self.editor.active_path().map(Path::to_path_buf) else {
            return;
        };
        let exec_line: Option<u32> = self.tools.debug.active_location().and_then(|loc| {
            crate::tools::debug::same_debug_source(&loc.path, &active_path)
                .then_some(loc.line as u32)
        });
        let exec_marker: Option<(usize, horizon_ui::ExecutionMarkerKind)> = exec_line.map(|line| {
            let kind = if self.tools.debug.is_trapped() {
                horizon_ui::ExecutionMarkerKind::Fault
            } else if self.tools.debug.is_rewound() {
                horizon_ui::ExecutionMarkerKind::Rewound
            } else {
                horizon_ui::ExecutionMarkerKind::Live
            };
            (line as usize, kind)
        });
        // The first heat makes the margin wider, which waits until no button is held on the code.
        let heatmap_dirty = self.tools_state.extras.heatmap.dirty && !self.documents_text_stays();
        if self.tools_state.last_gutter_path.as_deref() == Some(active_path.as_path())
            && self.tools_state.last_exec_line == Some(exec_line)
            && !heatmap_dirty
        {
            return;
        }
        let extras = &self.tools_state.extras;
        // The debugger's heat of this file first, else what a running game reported for it
        let heat_payload = extras
            .heatmap
            .enabled
            .then(|| extras.line_heat(&active_path).cloned())
            .flatten();
        // Always about the file on screen, and empty unless the program is paused in it
        let values_payload = extras.heatmap.line_values.clone();
        self.tools_state.extras.heatmap.marker = exec_marker;
        self.tools_state.extras.heatmap.dirty = false;
        let Some(slot_id) = self.editor_slot else {
            return;
        };
        let Some(wb_id) = self.workbench_host else {
            return;
        };
        if let Some(wb) = self.ui.get_mut::<DockWorkbenchHost>(wb_id) {
            let center_ui = wb.ensure_center_ui();
            if let Some(slot) = center_ui.get_mut::<CodeEditor>(slot_id) {
                self.tools.sync_editor_gutter(slot, &active_path);
                slot.set_execution_marker(exec_marker);
                slot.set_line_heat(heat_payload);
                slot.set_line_values(values_payload);
                slot.set_action_line(self.tools_state.action_line, false);
            }
        }
        self.tools_state.last_gutter_path = Some(active_path);
        self.tools_state.last_exec_line = Some(exec_line);
    }

    /// Single per-frame poll for Tools, LSP responses, DAP events, breakpoint/action gutters,
    /// clipboard flush, and sidebar/bottom tool panel syncing (no double-consuming actions).
    pub(super) fn tools_poll(&mut self, c: &mut SceneContext<'_>) {
        // Before a breakpoint is taken away, for a game that was started to wait for it.
        self.tools_follow_game();
        // 0. The pointer, for the hover that follows it (`intelligence_poll` runs right after).
        // Out of the window it rests on nothing.
        let at = if c.input.is_pointer_away() { horizon_core::Vec2::splat(-1.0e9) } else { c.input.mouse };
        self.intelligence_note_pointer(at);
        self.tools_setup_frame();
        self.tools_poll_setup_f5();
        self.stops_follow_typing();
        self.debug_poll_install();
        self.debug_poll_python();
        // 1. Flush any queued clipboard copy (e.g. `debug.copy_call_stack`).
        if let Some(text) = self.tools_state.pending_clipboard.take() {
            c.commands.copy_text(text);
        }

        // 2. Poll breakpoint gutter & lightbulb action presses on the mounted editor slot.
        let mut action_pressed = false;
        if let Some(active_path) = self.editor.active_path().map(Path::to_path_buf)
            && let (Some(wb_id), Some(slot_id)) = (self.workbench_host, self.editor_slot)
        {
            let mut bp_actions = Vec::new();
            if let Some(wb) = self.ui.get_mut::<DockWorkbenchHost>(wb_id) {
                let center_ui = wb.ensure_center_ui();
                if let Some(slot) = center_ui.get_mut::<CodeEditor>(slot_id) {
                    bp_actions = self.tools.poll_editor_gutter(slot, &active_path);
                    action_pressed = slot.take_action_press();
                }
            }
            if !bp_actions.is_empty() {
                self.tools_state.debug_panel_dirty = true;
                self.queue.extend(bp_actions);
            }
        }
        if action_pressed {
            self.intelligence_request_code_actions();
        }

        // 3. Poll LSP & DAP subsystems once.
        let update = self.tools.poll(self.now_ms());
        self.tools_queue_debug_actions(update.actions);
        if update.diagnostics_changed {
            self.diagnostics_dirty = true;
        }
        if update.output_changed {
            self.tools_state.output_panel_dirty = true;
        }
        for ev in update.lsp_events {
            self.tools_handle_lsp_event(ev);
        }
        self.tools_forget_ended_askers();
        for ev in update.extensions {
            self.tools_handle_extension_event(ev);
        }
        let debugger_spoke = !update.debug_events.is_empty();
        // The line a game stopped at is in the text, not in the Engine workspace.
        if self.tools.debug.is_game()
            && self.engine_active()
            && update.debug_events.iter().any(|event| {
                matches!(event, DebugManagerEvent::SessionEvent(event)
                    if event.kind == horizon_tooling::DebugEventKind::Stopped)
            })
        {
            self.engine_leave();
        }
        for event in &update.debug_events {
            let entity = match event {
                DebugManagerEvent::SessionEvent(event) => event.entity.as_ref(),
                _ => None,
            };
            if let Some(entity) = entity {
                self.engine_show_stopped(entity.id);
            }
        }
        for ev in update.debug_events {
            self.tools_state.debug_panel_dirty = true;
            match &ev {
                DebugManagerEvent::SessionEvent(sess_ev) => {
                    self.tools_state.last_gutter_path = None;
                    let extras = &mut self.tools_state.extras;
                    match sess_ev.kind {
                        horizon_tooling::DebugEventKind::Stopped => {
                            self.tools_state.centers_stop = true;
                            extras.heat_request.note_stop();
                            extras.live_values.note_stop();
                            extras.heatmap.dimmed_last_run = false;
                        }
                        horizon_tooling::DebugEventKind::Ended => {
                            extras.live_values.reset();
                            extras.heatmap.dimmed_last_run = true;
                            extras.heatmap.marker = None;
                            extras.heatmap.dirty = true;
                        }
                        _ => {}
                    }
                }
                DebugManagerEvent::Failed(_) => {
                    let extras = &mut self.tools_state.extras;
                    extras.live_values.reset();
                    extras.heatmap.marker = None;
                    extras.heatmap.dirty = true;
                }
                DebugManagerEvent::WantsTerminal(request, run) => self.debug_open_terminal(*request, run),
                DebugManagerEvent::BreakpointsUpdated(_) => {
                    self.tools_state.last_gutter_path = None;
                }
                DebugManagerEvent::Response(done) => match (&done.kind, &done.answer) {
                    (
                        crate::tools::debug::DebugRequestKind::Extension(cmd),
                        horizon_tooling::DebugAnswer::Custom { body, .. },
                    ) if cmd == "hidl/heatmap"
                        && self.tools_state.extras.heat_request.take(done.id) =>
                    {
                        let parsed = extras::parse_hidl_heatmap_value(body);
                        if let Some(path) = self.tools_state.extras.heatmap.path.clone() {
                            self.tools_take_debug_heat(&path, parsed);
                        }
                    }
                    (
                        crate::tools::debug::DebugRequestKind::FixAndResume(path),
                        horizon_tooling::DebugAnswer::Custom { .. },
                    ) => {
                        // The session runs the saved text from here on.
                        if let Ok(text) = std::fs::read_to_string(path) {
                            let extras = &mut self.tools_state.extras;
                            extras.debug_heat.reloaded(path, &text);
                        }
                    }
                    (
                        crate::tools::debug::DebugRequestKind::JumpToTick(_)
                        | crate::tools::debug::DebugRequestKind::JumpToStep(_),
                        _,
                    ) => self.tools_state.extras.heat_request.note_stop(),
                    _ => {}
                },
                _ => {}
            }
        }

        if self.tools.debug.take_first_stop() {
            self.tools_show_debug_panel();
        }

        // 4. Drain DebugPanel actions once and refresh only when dirty.
        let mut debug_widgets_dirty = self.tools_state.debug_panel_dirty;
        let dbg_id = self.debug_panel;
        let mut debug_actions = Vec::new();
        if let Some(wb_id) = self.workbench_host
            && let Some(wb) = self.ui.get_mut::<DockWorkbenchHost>(wb_id)
        {
            let mut pane_ui = wb.dock_host.ensure_pane_ui(SIDEBAR_ID);
            if let Some(panel) = dbg_id.and_then(|id| pane_ui.get_mut::<DebugPanel>(id)) {
                let actions = panel.apply_to_tools(&mut self.tools);
                if !actions.is_empty() {
                    self.tools_state.debug_panel_dirty = true;
                    debug_widgets_dirty = true;
                    self.tools_state.last_gutter_path = None;
                    debug_actions = actions;
                }
                if self.tools_state.debug_panel_dirty {
                    panel.sync_from_tools(&self.tools);
                    self.tools_state.debug_panel_dirty = false;
                }
            }
        }
        self.tools_queue_debug_actions(debug_actions);

        // 4b. Debug toolbar, scrubber, console, HIDL values and task picker.
        self.tools_poll_debug_widgets(debug_widgets_dirty);

        // 5. Drain ProblemsPanel and OutputPanel actions once.
        let prob_id = self.problems_panel;
        let out_id = self.output_panel;
        let mut fix_request = None;
        if let Some(wb_id) = self.workbench_host
            && let Some(wb) = self.ui.get_mut::<DockWorkbenchHost>(wb_id)
        {
            let mut pane_ui = wb.dock_host.ensure_pane_ui(BOTTOM_ID);
            if let Some(panel) = prob_id.and_then(|id| pane_ui.get_mut::<ProblemsPanel>(id)) {
                self.queue.extend(panel.drain_app_actions());
                fix_request = panel.take_fix_request();
                if panel.take_clear_requested() {
                    self.tools.clear_build_problems();
                    self.terminal_problems.clear();
                    self.diagnostics_dirty = true;
                }
            }
            if let Some(panel) = out_id.and_then(|id| pane_ui.get_mut::<OutputPanel>(id)) {
                let actions = panel.apply_to_tools(&mut self.tools);
                self.queue.extend(actions);
                if self.tools_state.output_panel_dirty {
                    panel.sync_from_tools(&self.tools);
                    self.tools_state.output_panel_dirty = false;
                }
            }
        }
        if let Some(item) = fix_request {
            self.guidance_fix(&item);
        }

        // 6. Keep active editor gutter marks, line heat, live values & debug execution line
        // synchronized.
        self.tools_refresh_debug_overlays(debugger_spoke);
        self.tools_sync_active_editor_gutter();
        self.tools_center_stop();
    }

    /// Brings the line a program stopped at to the middle of the code, once its text is on the screen and the caret is
    /// in it.
    fn tools_center_stop(&mut self) {
        if !self.tools_state.centers_stop {
            return;
        }
        let Some(at) = self.tools.debug.active_location() else {
            self.tools_state.centers_stop = self.tools.debug.is_stopped();
            return;
        };
        let is_its_text = |path: &Path| crate::tools::debug::same_debug_source(&at.path, path);
        if !self.editor.active_path().is_some_and(is_its_text) {
            return;
        }
        let is_there = self.with_mounted_editor(|code| {
            let is_there = code.document().caret().line == at.line;
            if is_there {
                code.reveal_caret_in_the_middle();
            }
            is_there
        });
        self.tools_state.centers_stop = is_there != Some(true);
    }

    fn tools_handle_lsp_event(&mut self, ev: LspEvent) {
        match ev {
            LspEvent::Response(done) => self.tools_handle_lsp_response(done),
            LspEvent::ServerRestartDue { server_name, root } => {
                self.tools.output.append_line(
                    OutputChannelId::LanguageServers,
                    format!(
                        "Project files changed for '{server_name}' in {}. Restart requested.",
                        root.display()
                    ),
                    OutputStream::System,
                    false,
                );
                self.tools_state.output_panel_dirty = true;
            }
            LspEvent::ServerMissing {
                spec_name,
                install_hint,
                ..
            } => {
                let msg = match install_hint {
                    Some(h) => format!("Language server '{spec_name}' is not installed ({h})"),
                    None => format!("Language server '{spec_name}' is not installed"),
                };
                self.set_status(msg, false);
                self.tools_state.output_panel_dirty = true;
            }
            LspEvent::ServerFailed { server_key, reason } => {
                self.tools_state.output_panel_dirty = true;
                let failed = self.tools.lsp.failed_server(&server_key).map(|(spec, path)| {
                    let command = self.tools.catalog.command_for(spec).to_owned();
                    MissingServerNotice {
                        path: path.map(Path::to_path_buf).unwrap_or_default(),
                        server_name: spec.name.clone(),
                        language_id: spec.language_id.clone(),
                        message: format!("{command} doesn't run. {reason}"),
                        command,
                        install_hint: spec.install.clone(),
                        can_quiet: true,
                        needs_trust: false,
                        failure: Some(reason.clone()),
                    }
                });
                match failed {
                    Some(notice) => self.tools_note_missing_server(notice),
                    None => self.set_status(format!("Language server '{server_key}' failed: {reason}"), true),
                }
            }
            LspEvent::Message { server, said } => {
                self.tools_state.output_panel_dirty = true;
                if said.warning {
                    let show = AppAction::RunCommand("tools.show_server_output".to_owned());
                    let show = NoticeAction::new("Show Output", show);
                    self.shell_notify(NoticeSeverity::Warning, format!("{server}: {}", said.text), vec![show]);
                }
            }
            LspEvent::Question { server, question, asker } => self.tools_ask(question, &server, asker),
            LspEvent::EditRequest { server, asked, asker } => self.tools_make_asked_edit(&asked, &server, &asker),
            LspEvent::Refresh(_) => self.tools_state.output_panel_dirty = true,
            LspEvent::Diagnostics(_) => {
                self.diagnostics_dirty = true;
            }
            // `Tools::poll` turns these into `ToolsUpdate::extensions`; none is left in `lsp_events`.
            LspEvent::Extension(_) => {}
        }
    }

    pub(super) fn tools_handle_lsp_response(&mut self, done: LspCompleted) {
        if self.whole_file_answered(&done) {
            return;
        }
        if self.rooms_take_calls(&done) || self.tools_handle_extra_response(&done) {
            return;
        }
        if self.intelligence_handle_response(&done) {
            return;
        }
        if done.kind == LspRequestKind::RenameFiles {
            self.tools_follow_renamed(done);
            return;
        }
        let mark = self.tools_state.intelligence.marks.remove(&done.id);
        // What was asked at a place is only worth showing while the text is as it was asked about
        let stale = match &mark {
            Some(mark) => !self.tools_mark_is_current(mark),
            None => false,
        };
        match (done.kind, done.answer) {
            (LspRequestKind::Completion, _)
            | (LspRequestKind::Hover, _)
            | (LspRequestKind::CodeActions, _)
                if stale =>
            {
                // The caret or text moved on; the next request will say what is true now
            }
            (LspRequestKind::FormatOnType, answer) => {
                // Nobody asked for it by hand, so nothing is said about it.
                if let (false, Answer::Edits(Some(edits)), Some(path)) = (stale, answer, done.path) {
                    let _ = self.tools_apply_text_edits(&path, &edits);
                }
            }
            (_, Answer::Failed(err)) => {
                self.set_status(format!("LSP error: {err}"), true);
            }
            (LspRequestKind::Completion, Answer::Completions(list)) => {
                let mut list = list.unwrap_or_default();
                if let Some(mark) = &mark {
                    self.snippets_offer(mark, &mut list.items);
                }
                let count = list.items.len();
                self.tools_state.last_completions =
                    list.items.iter().map(|i| i.text.clone()).collect();
                if let Some(mark) = mark {
                    self.tools_state.intelligence.completion =
                        (count > 0).then_some(CompletionSession {
                            mark,
                            items: list.items,
                            incomplete: list.incomplete,
                        });
                }
                if count == 0 {
                    self.set_status("Nothing fits here", false);
                }
            }
            (LspRequestKind::Hover, Answer::Hover(Some(text))) => {
                let first = text.lines().next().unwrap_or("").trim().to_owned();
                self.tools_state.last_hover = Some(text.clone());
                if let Some(mark) = mark {
                    self.tools_state.intelligence.hover = Some(HoverSession { mark, text });
                }
                if !first.is_empty() {
                    self.set_status(first, false);
                }
            }
            (
                kind @ (LspRequestKind::Definition
                | LspRequestKind::Declaration
                | LspRequestKind::TypeDefinition
                | LspRequestKind::Implementation),
                Answer::Places(places),
            ) if places.len() < 2 => {
                if let Some(first) = places.into_iter().next() {
                    let path = PathBuf::from(first.path);
                    let line = first.range.start.line as usize;
                    if self.rooms_take_definition(&path, line) {
                        return;
                    }
                    // Whoever asks on the definition itself wants to know where it is used.
                    let on_it = mark.is_some_and(|mark| {
                        let same = |tab: &EditorTab| tab.is_of(&path) && tab.is_of(&mark.path);
                        !stale && self.editor.active_tab().is_some_and(same) && touches(first.range, mark.lsp)
                    });
                    if on_it && self.tools_find_references() {
                        return;
                    }
                    self.queue.push(AppAction::OpenFileAt {
                        path,
                        line,
                        column: first.range.start.character as usize,
                    });
                } else {
                    let what = match kind {
                        LspRequestKind::Declaration => "No declaration found",
                        LspRequestKind::TypeDefinition => "No type definition found",
                        LspRequestKind::Implementation => "No implementation found",
                        _ => "No definition found",
                    };
                    self.set_status(what, false);
                }
            }
            // What is defined or implemented at several places is chosen from the list of them.
            (
                LspRequestKind::References
                | LspRequestKind::Definition
                | LspRequestKind::Declaration
                | LspRequestKind::TypeDefinition
                | LspRequestKind::Implementation,
                Answer::Places(places),
            ) => {
                if places.is_empty() {
                    self.set_status("No references found", false);
                } else {
                    let count = places.len();
                    self.tools.output.append_line(
                        OutputChannelId::LanguageServers,
                        format!("Found {count} places:"),
                        OutputStream::System,
                        false,
                    );
                    for place in &places {
                        self.tools.output.append_line(
                            OutputChannelId::LanguageServers,
                            format!(
                                "{}:{}:{}",
                                place.path,
                                place.range.start.line + 1,
                                place.range.start.character + 1
                            ),
                            OutputStream::Stdout,
                            false,
                        );
                    }
                    self.tools_state.output_panel_dirty = true;
                    let encoding = self
                        .tools
                        .lsp
                        .position_encoding_of(Path::new(&places[0].path));
                    let places = places
                        .iter()
                        .map(|place| super::rooms::Reference {
                            path: PathBuf::from(&place.path),
                            line: place.range.start.line as usize,
                            // A name is on one line; a longer range is marked at its start.
                            columns: place.range.start.character as usize
                                ..if place.range.end.line == place.range.start.line {
                                    place.range.end.character as usize
                                } else {
                                    place.range.start.character as usize
                                },
                        })
                        .collect();
                    self.rooms_list_references(places, encoding);
                }
            }
            (kind @ (LspRequestKind::Format | LspRequestKind::FormatRange), Answer::Edits(Some(edits))) => {
                let done_to = if kind == LspRequestKind::Format { "document" } else { "selection" };
                if stale {
                    self.set_status("Document changed while formatting; format again", true);
                } else if let Some(path) = done.path {
                    match self.tools_apply_text_edits(&path, &edits) {
                        Ok(()) => self.set_status(format!("Formatted {done_to}"), false),
                        Err(refusal) => self.set_status(format!("Format: {refusal}"), true),
                    }
                }
            }
            (LspRequestKind::Rename, Answer::Rename(Some(edit))) => {
                if stale {
                    self.set_status("Document changed while renaming; rename again", true);
                } else {
                    let encoding = done.path.as_deref().map(|path| self.tools.lsp.position_encoding_of(path));
                    match self.tools_apply_workspace_edit(&edit, encoding.unwrap_or(PositionEncodingKind::Utf16)) {
                        Ok(edited) => self.tools_say_edited(format!("Renamed {}", edited.extent()), edited),
                        Err(refusal) => self.set_status(format!("Rename: {refusal}"), true),
                    }
                }
            }
            (LspRequestKind::PrepareRename, Answer::PrepareRename(prep)) => match (prep, mark) {
                (Some(p), mark) if !stale => {
                    let placeholder = p.placeholder.clone().unwrap_or_default();
                    if let Some(mark) = mark {
                        self.tools_state.intelligence.rename = Some(RenameSession {
                            mark,
                            placeholder: placeholder.clone(),
                            range: p.range,
                        });
                    }
                    self.set_status(
                        if placeholder.is_empty() {
                            "Symbol can be renamed".into()
                        } else {
                            format!("Ready to rename '{placeholder}'")
                        },
                        false,
                    );
                }
                (Some(_), _) => {}
                (None, _) => self.set_status("Symbol cannot be renamed", false),
            },
            (LspRequestKind::CodeActions, Answer::Actions(actions)) => {
                let count = actions.len();
                if count > 0 {
                    let first = actions[0].title.clone();
                    if let Some(mark) = mark {
                        self.tools_state.intelligence.code_actions =
                            Some(CodeActionsSession { mark, actions });
                    }
                    self.set_status(format!("{}: {first}", crate::words::counted(count, "code action")), false);
                } else {
                    self.tools_state.intelligence.code_actions = None;
                }
            }
            _ => {}
        }
    }

    /// Shows, and keeps for the designer, what the HIDL server (or any server with a request of
    /// its own) answered.
    fn tools_handle_extension_event(&mut self, event: ExtensionEvent) {
        let mut failed = matches!(
            &event,
            ExtensionEvent::LayoutTree { result: Err(_), .. }
                | ExtensionEvent::KnowledgeUpdated { result: Err(_), .. }
                | ExtensionEvent::Custom { value: Err(_), .. }
        );
        // `hidl/liveValues` with no debug session attached is an answer, not a failure
        if let Some(Err(error)) = event.decode::<horizon_tooling::LiveValuesRequest>()
            && horizon_tooling::is_no_session(&error)
        {
            failed = false;
        }
        self.tools_absorb_extension_event(&event);
        // Hex asks by itself, over and over. That there is an answer is not news, a failure is, and
        // without the colours of a server there are still those of the language.
        let background = match &event {
            ExtensionEvent::Custom { method, value, .. } => {
                value.is_ok() || method == "textDocument/semanticTokens/full"
            }
            ExtensionEvent::LayoutTree { result, .. } => result.is_ok(),
            _ => false,
        };
        if !background {
            self.set_status(event.summary(), failed);
        }
        self.tools_state.output_panel_dirty = true;
        self.tools_state.intelligence.push_extension_event(event);
    }

    /// Asks the HIDL server for the component tree of the active document (designer).
    pub(super) fn tools_hidl_layout_tree(&mut self) {
        let Some(path) = self.editor.active_path().map(Path::to_path_buf) else {
            return;
        };
        if let Err(refusal) = self.tools.hidl_layout_tree(&path) {
            self.set_status(format!("HIDL layout: {refusal}"), true);
        }
    }

    /// Hands the HIDL servers the knowledge set in settings (host bindings, contracts, locales...).
    pub(super) fn tools_hidl_update_knowledge(&mut self) {
        let results = self.tools.hidl_update_knowledge(None);
        if let Some(Err(refusal)) = results.into_iter().find(Result::is_err) {
            self.set_status(format!("HIDL knowledge: {refusal}"), true);
        }
    }

    /// Sends a request of a server's own (a protocol extension the designer names) to the servers
    /// `route` selects. The answers are kept in `intelligence.extension_events` for who asked.
    pub(super) fn tools_extension_request(
        &mut self,
        route: &crate::tools::ExtensionRoute,
        method: &str,
        params: serde_json::Value,
    ) -> Vec<Result<crate::tools::lsp::RequestId, crate::tools::ExtensionRefusal>> {
        self.tools.extension_request(route, method, params)
    }

    fn tools_record_outcomes(&mut self, outcomes: Vec<DocumentLifecycleOutcome>) {
        for out in outcomes {
            match out {
                DocumentLifecycleOutcome::Started {
                    server_name, root, ..
                } => {
                    self.tools.output.append_line(
                        OutputChannelId::LanguageServers,
                        format!("Started '{server_name}' in {}", root.display()),
                        OutputStream::System,
                        false,
                    );
                    self.tools_state.output_panel_dirty = true;
                    self.tools_note_server_started(&server_name);
                }
                DocumentLifecycleOutcome::NeedsTrust { notice }
                | DocumentLifecycleOutcome::Missing(notice) => {
                    self.tools_note_missing_server(notice);
                }
                DocumentLifecycleOutcome::Failed { server_key, reason } => {
                    self.set_status(format!("'{server_key}' failed: {reason}"), true);
                    self.tools_state.output_panel_dirty = true;
                }
                _ => {}
            }
        }
    }

    pub(super) fn tools_notify_no_server(&mut self, path: &Path, action: &str) {
        let said = self.tools_needs_server(path, action);
        self.set_status(said, false);
    }

    /// Why `action` can't ask a language server about `path`.
    pub(super) fn tools_needs_server(&self, path: &Path, action: &str) -> String {
        let hidl = path.extension().is_some_and(|ending| ending.eq_ignore_ascii_case("hor"));
        let hidl_is_on = self.tools.policy.is_server_enabled(crate::tools::HIDL_SERVER_NAME);
        let title = |server: &str| self.tools_server_title(server);
        let what = match self.tools.select_server_for_document(path, None) {
            ServerSelection::NoServer if hidl && !hidl_is_on => {
                "the HIDL language server, which is turned off in the settings".to_owned()
            }
            ServerSelection::NoServer if hidl => "a language server, and this .hor file isn't HIDL".to_owned(),
            ServerSelection::NoServer => "a language server, and there is none for this kind of file".to_owned(),
            ServerSelection::Disabled { server_name } => {
                format!("the {}, which is turned off in the settings", title(&server_name))
            }
            ServerSelection::Selected { spec, needs_satisfied: false, .. } => {
                format!("the {}, and that needs a project file", title(&spec.name))
            }
            ServerSelection::Selected { spec, located: None, .. } => {
                format!("the {}, which isn't installed", title(&spec.name))
            }
            ServerSelection::Selected { spec, trusted: false, .. } => {
                format!("the {}, which waits until this folder is trusted", title(&spec.name))
            }
            ServerSelection::Selected { spec, .. } if self.tools.lsp.serves(path) => {
                let action = action.strip_prefix("The ").map_or_else(|| action.to_owned(), |rest| format!("the {rest}"));
                return format!("The {} has nothing for {action}.", title(&spec.name));
            }
            ServerSelection::Selected { spec, .. } => {
                format!("the {}, which doesn't run for this file", title(&spec.name))
            }
        };
        format!("{action} needs {what}.")
    }
}

/// Whether a caret at `at` is in the name that begins where `range` does. Some servers give the whole declaration.
const fn touches(range: LspRange, at: LspPosition) -> bool {
    range.start.line == at.line
        && range.start.character <= at.character
        && (range.end.line > at.line || at.character <= range.end.character)
}

/// Computes the 0-based UTF-8 byte start of the identifier prefix before `column`.
fn compute_word_start(line: &str, column: usize) -> usize {
    let mut clamped = column.min(line.len());
    while clamped > 0 && !line.is_char_boundary(clamped) {
        clamped -= 1;
    }
    let prefix = &line[..clamped];
    prefix
        .char_indices()
        .rev()
        .find(|(_, c)| !(c.is_alphanumeric() || *c == '_'))
        .map(|(i, c)| i + c.len_utf8())
        .unwrap_or(0)
}
