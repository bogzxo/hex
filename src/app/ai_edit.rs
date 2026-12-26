//! AI edit (`Ctrl+I`) and edit predictions (C# `DawnScene.AiEdit*.cs`, `DawnScene.Prediction.cs`).
//!
//! Brand-new module, not registered yet. Solely owns this file. What the person sees goes
//! Idle -> Asking -> Working -> Reviewing (or Failed):
//!
//! * Asking: a small popup with one text box (Enter runs it, Esc closes), the target's size and the
//!   model's name; the target (the selection, or the caret's line) is selected so it is clear what
//!   will change. The quick actions (`ai.action_*`) skip it.
//! * Working: the target's lines are tinted (`set_line_highlights`) and the status bar counts the
//!   seconds. The model runs on a thread; nothing in the document changes.
//! * Reviewing: the answer is the editor's prediction diff over the target. Accept (`Ctrl+Enter`, or
//!   Tab, which the editor handles itself) makes it one undo step; Reject (`Esc`) leaves the code
//!   exactly as it was; Retry (`Ctrl+R`) asks again a little more freely; `Ctrl+I` refines.
//!
//! Edit predictions (`ai.toggle_predictions`, `ai.predict_now`, the `Predictions` status item) ask
//! the configured server what comes at the caret once typing has paused for the debounce, and show
//! it as ghost text the editor takes with Tab. They pause for an AI edit, for a completion list, for
//! a selection, and wait for the person to switch them on: only the user's own setting
//! (`edit_predictions`) does, as in C#.
//!
//! # Wiring (the lead registers these)
//! ```ignore
//! // app.rs, next to `mod tools;`:                     mod ai_edit;
//! // field in HexApp (Default in `new`):                ai_edit_state: ai_edit::AiEditState,
//! // update(), once a frame, after `self.tools_poll(c)`: self.ai_edit_poll();
//! // run_host_command(), next to the other handlers:     if self.ai_edit_handle_command(cmd) { return true; }
//! // drain_ui_actions (where `intelligence_handle_ui_action` is):
//! //                                                    if self.ai_edit_handle_ui_action(widget, &action) { continue; }
//! // Escape handling of the workbench, before it does its own: if self.ai_edit_escape() { return; }
//! // command catalog (menus.rs / commands.rs):           extend with `crate::app::ai_edit::ai_edit_commands()`
//! // status bar (chrome.rs), right side:                 if let Some(item) = self.ai_edit_status_item() { ... }
//! //                                                    its press runs "ai.toggle_predictions".
//! // editor right-click menu, "AI" submenu:              the ids in `ai_edit_menu_commands()`.
//! // confirm_and_shutdown() / Quit:                      self.ai_edit_shutdown();
//! ```
//!
//! Keys: `Ctrl+I` edit, `Ctrl+Enter` accept, `Ctrl+R` retry (while an edit is up), `Esc` reject.
//! The keys are in the descriptors; `Ctrl+Enter`, `Ctrl+R` and `Esc` only mean this while an AI edit
//! is up, so the host passes them on when `ai_edit_busy()` is false.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::thread;

use glam::Vec2;
use horizon::layout::Style;
use horizon::prelude::*;
use horizon::ui::controls::TextBox;
use horizon::ui::dialogs::{Dialog, DialogChoice, DialogMode};
use horizon::ui::editor::LineHighlight;
use horizon::ui::{Action, WidgetId};
use horizon_core::Color;
use horizon_text::{TextEdit, TextPosition};

use crate::agentic::edit::{
    ChatAsk, EditModel, Infill, QUICK_ACTIONS, complete_chat, complete_infill, edit_prompt,
    extract_code, quick_instruction, tidy_prediction,
};
use crate::agentic::providers::{self, LocalCheck};
use crate::bridge::{AppAction, CommandDescriptor};
use crate::editor::TabId;
use crate::search::{Excludes, Glob};
use crate::settings::{LOCAL_AI_LLAMACPP, LOCAL_AI_OLLAMA, OLLAMA_URL, PREDICTION_KEY_ENV};

const PROMPT_BODY: Vec2 = Vec2::new(420.0, 30.0);
const CHOICE_EDIT: &str = "Edit";
const CHOICE_CANCEL: &str = "Cancel";
const CHOICE_MODEL: &str = "Change Model";
const TEMPERATURE: f32 = 0.2;
const RETRY_TEMPERATURE: f32 = 0.6;
/// Lines of code round the target the model is shown.
const CONTEXT_LINES: usize = 40;
/// Lines before and after the caret a prediction is made from.
const PREDICT_BEFORE: usize = 80;
const PREDICT_AFTER: usize = 30;
/// Documents longer than this get no predictions.
const PREDICT_MAX_LINES: usize = 20_000;

/// Where an AI edit is.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
enum Phase {
    #[default]
    Idle,
    Asking,
    Working,
    Reviewing,
    Failed(String),
}

/// What the edit is about.
#[derive(Debug, Clone)]
struct Target {
    tab: TabId,
    file: String,
    version: u64,
    start: TextPosition,
    end: TextPosition,
    /// The text of the target as it was asked about.
    text: String,
    was_caret: TextPosition,
    was_anchor: TextPosition,
    before: String,
    after: String,
}

#[derive(Debug)]
struct Prompt {
    dialog: WidgetId,
    input: WidgetId,
    previous_focus: Option<WidgetId>,
}

enum Msg {
    Notice(u64, String),
    Done(u64, Result<String, String>),
}

enum PredictMsg {
    Done(u64, Result<String, String>),
}

/// What a prediction was asked about, to tell a stale answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Place {
    tab: TabId,
    version: u64,
    caret: TextPosition,
}

/// The status item of the predictions (C# `prediction.item_*`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PredictionItem {
    pub(super) text: String,
    pub(super) tooltip: String,
    pub(super) on: bool,
}

#[derive(Default)]
struct Predict {
    run: u64,
    cancel: Option<Arc<AtomicBool>>,
    rx: Option<Receiver<PredictMsg>>,
    /// What the pending request asked about.
    pending: Option<Place>,
    /// What was last asked about, so the same spot is not asked twice.
    asked: Option<Place>,
    /// What the caret was at when it last moved, and when.
    seen: Option<Place>,
    changed_ms: u64,
    now: bool,
    /// What went wrong the last time, said by the status item.
    problem: Option<String>,
    shown: bool,
}

/// Per-instance state of AI edit and predictions.
#[derive(Default)]
pub(super) struct AiEditState {
    phase: Phase,
    prompt: Option<Prompt>,
    closed: Vec<WidgetId>,
    target: Option<Target>,
    instruction: String,
    earlier: Vec<(String, String)>,
    answer: String,
    run: u64,
    cancel: Option<Arc<AtomicBool>>,
    rx: Option<Receiver<Msg>>,
    started_ms: u64,
    last_seconds: u64,
    note: String,
    ended: Rc<Cell<Option<bool>>>,
    predict: Predict,
}

impl std::fmt::Debug for AiEditState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AiEditState")
            .field("phase", &self.phase)
            .finish_non_exhaustive()
    }
}

/// The commands of AI edit and predictions for menus and the palette.
pub(super) fn ai_edit_commands() -> Vec<CommandDescriptor> {
    fn cmd(id: &'static str, label: &'static str, shortcut: &'static str) -> CommandDescriptor {
        CommandDescriptor {
            id,
            label,
            category: "AI",
            shortcut,
            action: AppAction::RunCommand(id.into()),
        }
    }
    vec![
        cmd("ai.edit", "AI: Edit Selection…", "Ctrl+I"),
        cmd("ai.action_fix", "AI: Fix Problems Here", ""),
        cmd("ai.action_document", "AI: Add Documentation Comments", ""),
        cmd("ai.action_simplify", "AI: Simplify", ""),
        cmd("ai.action_errors", "AI: Add Error Handling", ""),
        cmd("ai.action_faster", "AI: Make It Faster", ""),
        cmd("ai.accept", "AI: Accept Edit", "Ctrl+Enter"),
        cmd("ai.retry", "AI: Retry Edit", "Ctrl+R"),
        cmd("ai.reject", "AI: Reject Edit", ""),
        cmd("ai.toggle_predictions", "Toggle Edit Predictions", ""),
        cmd("ai.predict_now", "Predict Now", ""),
        cmd("ai.setup_llamacpp", "Local AI: Set Up llama.cpp…", ""),
        cmd("ai.pick_gguf", "Local AI: Pick a Model File (.gguf)…", ""),
    ]
}

/// The ids of the right-click menu's AI submenu, in order (`Edit…`, the quick actions).
pub(super) fn ai_edit_menu_commands() -> Vec<&'static str> {
    let mut ids = vec!["ai.edit"];
    ids.extend([
        "ai.action_fix",
        "ai.action_document",
        "ai.action_simplify",
        "ai.action_errors",
        "ai.action_faster",
    ]);
    ids
}

impl super::HexApp {
    /// Whether an AI edit is being asked for, worked on or reviewed. Predictions wait for it.
    pub(super) fn ai_edit_busy(&self) -> bool {
        self.ai_edit_state.phase != Phase::Idle
    }

    pub(super) fn ai_edit_handle_command(&mut self, cmd: &str) -> bool {
        match cmd {
            "ai.edit" => self.ai_edit_key(),
            "ai.accept" => {
                if self.ai_edit_state.phase != Phase::Reviewing {
                    return false;
                }
                self.ai_edit_accept();
            }
            "ai.retry" => {
                if !matches!(
                    self.ai_edit_state.phase,
                    Phase::Reviewing | Phase::Failed(_)
                ) {
                    return false;
                }
                self.ai_edit_retry();
            }
            "ai.reject" => {
                if !self.ai_edit_busy() {
                    return false;
                }
                self.ai_edit_close(true);
            }
            "ai.toggle_predictions" => self.ai_edit_toggle_predictions(),
            "ai.predict_now" => {
                self.ai_edit_state.predict.now = true;
                self.ai_edit_state.predict.asked = None;
                if !self.settings.borrow().edit_predictions {
                    self.set_status(
                        "Edit predictions are off. Toggle Edit Predictions switches them on.",
                        false,
                    );
                }
            }
            "ai.setup_llamacpp" => {
                self.agentic_open_local_ai();
                return true;
            }
            "ai.pick_gguf" => self.ai_setup_llamacpp(false),
            other => {
                let Some(action) = other.strip_prefix("ai.action_") else {
                    return false;
                };
                if !QUICK_ACTIONS.contains(&action) {
                    return false;
                }
                self.ai_edit_open(Some(action), None);
            }
        }
        true
    }

    /// Escape: leaves the code as it was. `true` when there was an edit to leave.
    pub(super) fn ai_edit_escape(&mut self) -> bool {
        match self.ai_edit_state.phase {
            Phase::Idle | Phase::Asking => false,
            _ => {
                self.ai_edit_close(true);
                true
            }
        }
    }

    /// Ctrl+I: the box when nothing is going on, Refine when an answer is being reviewed.
    fn ai_edit_key(&mut self) {
        match self.ai_edit_state.phase {
            Phase::Reviewing => {
                let (asked, answer) = (
                    self.ai_edit_state.instruction.clone(),
                    self.ai_edit_state.answer.clone(),
                );
                self.ai_edit_state.earlier.push((asked, answer));
                self.ai_edit_clear_prediction();
                self.ai_edit_show_prompt(String::new());
            }
            Phase::Idle | Phase::Failed(_) => self.ai_edit_open(None, None),
            Phase::Asking | Phase::Working => {}
        }
    }

    /* ------------------------------------------------------------------------------ the model */

    fn ai_edit_local_setup(&self) -> providers::LocalSetup {
        self.agentic_local_setup()
    }

    /// The model that does the edits, or what is missing (C# `ResolveEditModel`).
    fn ai_edit_model(&self) -> Result<EditModel, String> {
        let s = self.settings.borrow();
        if !s.module_enabled("local_ai") {
            return Err("Local AI is turned off in the settings.".to_owned());
        }
        let name = if s.ai_edit_model.trim().is_empty() {
            s.edit_predictions_model.trim().to_owned()
        } else {
            s.ai_edit_model.trim().to_owned()
        };
        let key = std::env::var(PREDICTION_KEY_ENV)
            .ok()
            .filter(|k| !k.is_empty());
        if s.edit_predictions_provider == "openai" {
            if name.is_empty() {
                return Err("Edits need a model that can follow instructions.".to_owned());
            }
            return Ok(EditModel::OpenAi {
                url: s.edit_predictions_api_url.clone(),
                model: name,
                key,
            });
        }
        if s.local_ai_engine == LOCAL_AI_OLLAMA {
            if name.is_empty() {
                return Err("Edits need a model that can follow instructions.".to_owned());
            }
            let url = if s.edit_predictions_api_url.trim().is_empty() {
                OLLAMA_URL.to_owned()
            } else {
                s.edit_predictions_api_url.clone()
            };
            return Ok(EditModel::Ollama { url, model: name });
        }
        Ok(EditModel::LlamaCpp(self.ai_edit_local_setup()))
    }

    /// The model predictions ask, by the predictions' own provider.
    fn ai_predict_model(&self) -> Result<EditModel, String> {
        let s = self.settings.borrow();
        let name = s.edit_predictions_model.trim().to_owned();
        let key = std::env::var(PREDICTION_KEY_ENV)
            .ok()
            .filter(|k| !k.is_empty());
        match s.edit_predictions_provider.as_str() {
            "llamacpp" => Ok(EditModel::LlamaCpp(self.ai_edit_local_setup())),
            "openai" if !name.is_empty() => Ok(EditModel::OpenAi {
                url: s.edit_predictions_api_url.clone(),
                model: name,
                key,
            }),
            "ollama" if !name.is_empty() => {
                let url = if s.edit_predictions_api_url.trim().is_empty() {
                    OLLAMA_URL.to_owned()
                } else {
                    s.edit_predictions_api_url.clone()
                };
                Ok(EditModel::Ollama { url, model: name })
            }
            "ollama" | "openai" => Err("Predictions not set up".to_owned()),
            _ => Err("No predictions over Hex Link".to_owned()),
        }
    }

    /* --------------------------------------------------------------------------------- asking */

    /// Opens the edit on the selection (or the caret's line): `action` is a quick action that runs
    /// at once, `instruction` one given already (a recent one).
    fn ai_edit_open(&mut self, action: Option<&str>, instruction: Option<String>) {
        if self.ai_edit_busy() && !matches!(self.ai_edit_state.phase, Phase::Failed(_)) {
            return;
        }
        if self.options.no_ai || !self.settings.borrow().module_enabled("local_ai") {
            self.set_status("AI edits are off for this run.", true);
            return;
        }
        let Some(tab) = self.editor.active_tab().map(|t| t.id()) else {
            return;
        };
        let file = self
            .editor
            .active_path()
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or_else(|| "untitled".to_owned());
        let taken = self.with_mounted_editor(|ed| {
            if ed.read_only {
                return Err("AI edits need a code file that can be changed.");
            }
            let doc = ed.document_mut();
            let (caret, anchor) = (doc.caret(), doc.anchor());
            let (mut start, mut end) = if doc.has_selection() {
                (doc.selection_start(), doc.selection_end())
            } else {
                // no selection: the caret's line
                let line = caret.line;
                (
                    TextPosition::new(line, 0),
                    TextPosition::new(line, doc.line_at(line).len()),
                )
            };
            if end.column == 0 && end.line > start.line {
                // a selection that ends at the start of a line leaves that line out
                end = TextPosition::new(end.line - 1, doc.line_at(end.line - 1).len());
            }
            if start.line == end.line
                && start.column == end.column
                && doc.line_at(start.line).trim().is_empty()
            {
                return Err("There is no code here to edit.");
            }
            start = doc.clamp(start);
            end = doc.clamp(end);
            let text = doc.text_between(start, end);
            let first = start.line.saturating_sub(CONTEXT_LINES);
            let before = (first..start.line)
                .map(|l| doc.line_at(l).to_owned())
                .collect::<Vec<_>>()
                .join("\n");
            let last = (end.line + 1 + CONTEXT_LINES).min(doc.line_count());
            let after = (end.line + 1..last)
                .map(|l| doc.line_at(l).to_owned())
                .collect::<Vec<_>>()
                .join("\n");
            let version = doc.version();
            // the target is shown selected
            doc.select(start, end);
            Ok(Target {
                tab,
                file: file.clone(),
                version,
                start,
                end,
                text,
                was_caret: caret,
                was_anchor: anchor,
                before,
                after,
            })
        });
        match taken {
            None => self.set_status("Open a code file to edit it with AI.", true),
            Some(Err(why)) => self.set_status(why, true),
            Some(Ok(target)) => {
                let state = &mut self.ai_edit_state;
                state.target = Some(target);
                state.earlier.clear();
                state.answer.clear();
                state.phase = Phase::Asking;
                if let Some(text) = action
                    .and_then(quick_instruction)
                    .map(str::to_owned)
                    .or(instruction.clone())
                {
                    self.ai_edit_run(text, TEMPERATURE);
                } else {
                    self.ai_edit_show_prompt(String::new());
                }
            }
        }
    }

    fn ai_edit_show_prompt(&mut self, typed: String) {
        let Some(target) = self.ai_edit_state.target.as_ref() else {
            return;
        };
        let lines = target.end.line - target.start.line + 1;
        let model = match self.ai_edit_model() {
            Ok(model) => model.label(),
            Err(why) => why,
        };
        let body = format!(
            "What should change in the {} selected line{}?\nModel: {model}",
            lines,
            if lines == 1 { "" } else { "s" }
        );
        self.shell_close_command_palette();
        let previous_focus = self.ui.focused();
        let mut dialog = Dialog::new(
            "AI Edit",
            body,
            vec![
                DialogChoice::new(CHOICE_EDIT),
                DialogChoice::new(CHOICE_MODEL),
                DialogChoice::new(CHOICE_CANCEL),
            ],
        )
        .with_mode(DialogMode::Popup)
        .with_body_size(PROMPT_BODY);
        dialog.set_body_tab_stops(true);
        let dialog_id = self.ui.add(dialog);
        let mut input = TextBox::new(typed);
        input.set_max_length(1000);
        input.set_placeholder("Describe the change, Enter runs it");
        let input_id = self.ui.add_child(dialog_id, input);
        self.ui.set_style(
            input_id,
            Style {
                anchor: Origin::TopLeft,
                size: PROMPT_BODY,
                ..Default::default()
            },
        );
        // Anchor the AI Edit card dynamically near the active caret rather than fixed top-center.
        let ed_bounds = self
            .editor_slot
            .and_then(|slot| self.with_center_ui(|ui| ui.bounds(slot)).flatten());
        if let (Some((caret, line_h)), Some(ed_bounds)) = (
            self.with_mounted_editor(|ed| (ed.caret_point(), ed.caret_line_height())),
            ed_bounds,
        ) && ed_bounds.width > 40.0
            && ed_bounds.height > 40.0
        {
            let card_w = (PROMPT_BODY.x + 48.0).min((ed_bounds.width - 24.0).max(260.0));
            let card_h = 154.0_f32;
            let below = caret.y + line_h + 6.0;
            let y = if below + card_h <= ed_bounds.y + ed_bounds.height - 8.0 {
                below
            } else {
                (caret.y - card_h - 6.0).max(ed_bounds.y + 8.0)
            };
            let x = caret.x.clamp(
                ed_bounds.x + 12.0,
                (ed_bounds.x + ed_bounds.width - card_w - 12.0).max(ed_bounds.x + 12.0),
            );
            self.ui.set_style(
                dialog_id,
                Style {
                    anchor: Origin::TopLeft,
                    pivot: Some(Origin::TopLeft),
                    position: Vec2::new(x, y),
                    ..Default::default()
                },
            );
        }
        let z = self.popup_next_z();
        self.ui.set_z(dialog_id, z);
        self.ui.set_modal(dialog_id, true);
        self.ui.set_keyboard_focus(Some(input_id));
        self.ai_edit_state.phase = Phase::Asking;
        self.ai_edit_state.prompt = Some(Prompt {
            dialog: dialog_id,
            input: input_id,
            previous_focus,
        });
    }

    /// Keeps the text box where the dialog's card says the body is.
    fn ai_edit_place_prompt(&mut self) {
        let Some((dialog, input)) = self
            .ai_edit_state
            .prompt
            .as_ref()
            .map(|p| (p.dialog, p.input))
        else {
            return;
        };
        if let Some(container) = self.ui.bounds(dialog)
            && let Some(rect) = self
                .ui
                .get::<Dialog>(dialog)
                .map(|d| d.body_rect(&self.ui_font, container))
            && !rect.is_empty()
            && let Some(mut style) = self.ui.style(input).cloned()
        {
            let position = rect.min() - container.min();
            if style.position != position || style.size != rect.size() {
                style.anchor = Origin::TopLeft;
                style.position = position;
                style.size = rect.size();
                self.ui.set_style(input, style);
            }
        }
        if self.ui.focused().is_none() {
            self.ui.set_keyboard_focus(Some(input));
        }
    }

    fn ai_edit_close_prompt(&mut self, restore_focus: bool) -> Option<String> {
        let prompt = self.ai_edit_state.prompt.take()?;
        let typed = self
            .ui
            .get::<TextBox>(prompt.input)
            .map(|b| b.text().to_owned())
            .unwrap_or_default();
        self.ui.remove(prompt.dialog);
        self.ai_edit_state.closed.push(prompt.dialog);
        self.ai_edit_state.closed.push(prompt.input);
        if restore_focus {
            match prompt.previous_focus {
                Some(id) => self.ui.set_keyboard_focus(Some(id)),
                None => self.focus_editor_slot(),
            }
        }
        Some(typed)
    }

    pub(super) fn ai_edit_handle_ui_action(&mut self, widget: WidgetId, action: &Action) -> bool {
        if self.ai_edit_state.closed.contains(&widget) {
            return true;
        }
        let Some((dialog, input)) = self
            .ai_edit_state
            .prompt
            .as_ref()
            .map(|p| (p.dialog, p.input))
        else {
            return false;
        };
        if widget != dialog && widget != input {
            return false;
        }
        match action {
            Action::Submitted(text) if widget == input => {
                let text = text.clone();
                self.ai_edit_close_prompt(true);
                self.ai_edit_submit(text);
            }
            Action::Submitted(label) if label == CHOICE_EDIT => {
                let typed = self.ai_edit_close_prompt(true).unwrap_or_default();
                self.ai_edit_submit(typed);
            }
            Action::Submitted(label) if label == CHOICE_MODEL => {
                let typed = self.ai_edit_close_prompt(false).unwrap_or_default();
                self.ai_edit_cycle_model();
                self.ai_edit_show_prompt(typed);
            }
            Action::Submitted(_) => self.ai_edit_close(true),
            Action::Custom(name) if name == "dialog.cancel" || name == "dialog.closed" => {
                self.ai_edit_close(true);
            }
            _ => {}
        }
        true
    }

    /// The model selector of the box: the engine of Local AI, llama.cpp then Ollama.
    fn ai_edit_cycle_model(&mut self) {
        let mut s = self.settings.borrow_mut();
        s.local_ai_engine = if s.local_ai_engine == LOCAL_AI_LLAMACPP {
            LOCAL_AI_OLLAMA.to_owned()
        } else {
            LOCAL_AI_LLAMACPP.to_owned()
        };
    }

    fn ai_edit_submit(&mut self, typed: String) {
        let text = typed.trim().to_owned();
        if text.is_empty() {
            self.ai_edit_close(true);
            return;
        }
        self.ai_edit_run(text, TEMPERATURE);
    }

    /* -------------------------------------------------------------------------------- working */

    fn ai_edit_run(&mut self, instruction: String, temperature: f32) {
        let Some(target) = self.ai_edit_state.target.clone() else {
            return;
        };
        let model = match self.ai_edit_model() {
            Ok(model) => model,
            Err(why) => {
                self.ai_edit_fail(why);
                return;
            }
        };
        // llama.cpp says what is missing before anything is started
        if let EditModel::LlamaCpp(setup) = &model
            && let LocalCheck::Broken(why) = providers::check_local(setup)
        {
            self.ai_edit_fail(why);
            return;
        }
        let (max_tokens, effort) = {
            let s = self.settings.borrow();
            (
                u32::try_from(s.ai_edit_max_tokens).unwrap_or(4096).max(256),
                if s.ai_edit_thinking { "" } else { "low" },
            )
        };
        let (system, user) = edit_prompt(
            &target.file,
            &target.before,
            &target.text,
            &target.after,
            &instruction,
            &self.ai_edit_state.earlier,
        );
        let ask = ChatAsk {
            system,
            user,
            temperature,
            max_tokens,
            effort: effort.to_owned(),
        };
        if let Some(cancel) = self.ai_edit_state.cancel.take() {
            cancel.store(true, Ordering::SeqCst);
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        self.ai_edit_state.run += 1;
        let run = self.ai_edit_state.run;
        {
            let cancel = cancel.clone();
            let tx = tx.clone();
            let spawned = thread::Builder::new()
                .name("ai-edit".to_owned())
                .spawn(move || {
                    let notice_tx = tx.clone();
                    let notice = move |text: String| {
                        let _ = notice_tx.send(Msg::Notice(run, text));
                    };
                    let result = complete_chat(&model, &ask, &notice, &cancel);
                    let _ = tx.send(Msg::Done(run, result));
                });
            if let Err(e) = spawned {
                self.ai_edit_fail(format!("The model couldn't be asked: {e}"));
                return;
            }
        }
        let now = self.now_ms();
        let state = &mut self.ai_edit_state;
        state.cancel = Some(cancel);
        state.rx = Some(rx);
        state.instruction = instruction;
        state.started_ms = now;
        state.last_seconds = u64::MAX;
        state.note.clear();
        state.phase = Phase::Working;
        self.ai_edit_tint(true);
        self.set_status("Waiting for the model… 0 s", false);
    }

    fn ai_edit_tint(&mut self, on: bool) {
        let Some(target) = self.ai_edit_state.target.clone() else {
            return;
        };
        self.with_mounted_editor(|ed| {
            if on {
                ed.set_line_highlights(vec![LineHighlight {
                    line: target.start.line,
                    count: target.end.line - target.start.line + 1,
                    color: Color::rgba(0.35, 0.55, 1.0, 0.14),
                }]);
            } else {
                ed.set_line_highlights(Vec::new());
            }
        });
        self.conflicts.paint_again();
    }

    fn ai_edit_fail(&mut self, why: String) {
        self.ai_edit_tint(false);
        self.ai_edit_state.cancel = None;
        self.ai_edit_state.rx = None;
        self.ai_edit_state.phase = Phase::Failed(why.clone());
        let extra = if why.starts_with("Llama.cpp stopped") || why.starts_with("Edits need") {
            " Local AI: Set Up llama.cpp… (ai.setup_llamacpp) sets a model up."
        } else {
            " Ctrl+R tries again, Esc closes."
        };
        self.set_status(format!("{why}{extra}"), true);
    }

    /// Once a frame: the answer, the seconds, the edit's target moving away, predictions.
    pub(super) fn ai_edit_poll(&mut self) {
        self.ai_edit_state.closed.clear();
        self.ai_edit_place_prompt();
        self.ai_edit_poll_answer();
        self.ai_edit_poll_target();
        self.ai_predict_poll();
    }

    fn ai_edit_poll_answer(&mut self) {
        let mut messages = Vec::new();
        if let Some(rx) = &self.ai_edit_state.rx {
            while let Ok(msg) = rx.try_recv() {
                messages.push(msg);
            }
        }
        for msg in messages {
            match msg {
                Msg::Notice(run, text) if run == self.ai_edit_state.run => {
                    self.ai_edit_state.note = text
                }
                Msg::Done(run, result) if run == self.ai_edit_state.run => {
                    self.ai_edit_state.rx = None;
                    self.ai_edit_state.cancel = None;
                    if self.ai_edit_state.phase != Phase::Working {
                        continue;
                    }
                    match result {
                        Ok(answer) => self.ai_edit_review(answer),
                        Err(why) => self.ai_edit_fail(why),
                    }
                }
                _ => {}
            }
        }
        if self.ai_edit_state.phase == Phase::Working {
            let seconds = self.now_ms().saturating_sub(self.ai_edit_state.started_ms) / 1000;
            if seconds != self.ai_edit_state.last_seconds {
                self.ai_edit_state.last_seconds = seconds;
                let note = if self.ai_edit_state.note.is_empty() {
                    "Waiting for the model".to_owned()
                } else {
                    self.ai_edit_state.note.trim_end_matches('…').to_owned()
                };
                // the seconds are a progress line, not something to keep in the Output log
                self.status.message = format!("{note}… {seconds} s (Esc stops)");
                self.status.message_is_error = false;
            }
        }
        // a prediction that ended on its own while it was being reviewed: Tab took it, or typing
        // let it go
        if self.ai_edit_state.phase == Phase::Reviewing
            && let Some(accepted) = self.ai_edit_state.ended.take()
        {
            if accepted {
                self.ai_edit_finish_accepted();
            } else {
                self.ai_edit_close(false);
            }
        }
    }

    /// An edit follows the code it is about: another tab, or the code changing under it, ends it.
    fn ai_edit_poll_target(&mut self) {
        if !matches!(
            self.ai_edit_state.phase,
            Phase::Working | Phase::Reviewing | Phase::Asking
        ) {
            return;
        }
        let Some(target) = self.ai_edit_state.target.as_ref() else {
            return;
        };
        let (tab, version) = (target.tab, target.version);
        let on_tab = self.editor.active_tab().map(|t| t.id()) == Some(tab);
        let moved = if on_tab {
            self.with_mounted_editor(|ed| ed.document().version() != version)
                .unwrap_or(false)
        } else {
            true
        };
        // the box's own selection change is not an edit; only the version counts
        if moved {
            let phase = self.ai_edit_state.phase.clone();
            self.ai_edit_close(phase != Phase::Asking && on_tab);
            if phase != Phase::Idle {
                self.set_status("The code changed while it was being rewritten.", true);
            }
        }
    }

    fn ai_edit_review(&mut self, answer: String) {
        let Some(target) = self.ai_edit_state.target.clone() else {
            return;
        };
        let Some(mut code) = extract_code(&answer) else {
            self.ai_edit_fail("The model answered without code.".to_owned());
            return;
        };
        // the line ending and the final newline of the target stay as they were
        if !target.text.ends_with('\n') {
            code = code.trim_end_matches('\n').to_owned();
        }
        if code == target.text {
            self.ai_edit_fail("The model left the code as it was.".to_owned());
            return;
        }
        let ended = self.ai_edit_state.ended.clone();
        ended.set(None);
        let edit = TextEdit {
            start: target.start,
            end: target.end,
            text: code.clone(),
        };
        let lines = code.matches('\n').count() + 1;
        self.conflicts.paint_again();
        let shown = self
            .with_mounted_editor(|ed| {
                if ed.document().version() != target.version {
                    return false;
                }
                ed.set_line_highlights(Vec::new());
                let ended = ended.clone();
                ed.on_prediction_ended = Some(Box::new(move |accepted| ended.set(Some(accepted))));
                ed.set_prediction(vec![edit], None)
            })
            .unwrap_or(false);
        if !shown {
            self.ai_edit_fail("The answer doesn't fit the code as it is now.".to_owned());
            return;
        }
        self.ai_edit_state.answer = code;
        self.ai_edit_state.phase = Phase::Reviewing;
        self.set_status(
            format!(
                "AI edit ready, {lines} line{}. Ctrl+Enter or Tab accepts, Esc rejects, Ctrl+R retries, Ctrl+I refines.",
                if lines == 1 { "" } else { "s" }
            ),
            false,
        );
    }

    /* ------------------------------------------------------------------- accepting and leaving */

    fn ai_edit_accept(&mut self) {
        let accepted = self
            .with_mounted_editor(|ed| ed.accept_prediction())
            .unwrap_or(false);
        if accepted {
            self.ai_edit_finish_accepted();
        } else {
            self.ai_edit_fail("The answer doesn't fit the code as it is now.".to_owned());
        }
    }

    fn ai_edit_finish_accepted(&mut self) {
        self.ai_edit_state.instruction.clear();
        self.ai_edit_reset();
        self.set_status("AI edit applied. Ctrl+Z puts the code back.", false);
    }

    fn ai_edit_retry(&mut self) {
        let instruction = self.ai_edit_state.instruction.clone();
        if instruction.is_empty() {
            self.ai_edit_open(None, None);
            return;
        }
        self.ai_edit_clear_prediction();
        self.ai_edit_run(instruction, RETRY_TEMPERATURE);
    }

    fn ai_edit_clear_prediction(&mut self) {
        self.ai_edit_state.ended.set(None);
        self.with_mounted_editor(|ed| {
            ed.on_prediction_ended = None;
            ed.clear_prediction();
        });
    }

    /// Ends the edit. `restore` puts the person's selection back; the code was never changed.
    fn ai_edit_close(&mut self, restore: bool) {
        self.ai_edit_close_prompt(restore);
        self.ai_edit_clear_prediction();
        self.ai_edit_tint(false);
        let target = self.ai_edit_state.target.clone();
        if restore
            && let Some(target) = target
            && self.editor.active_tab().map(|t| t.id()) == Some(target.tab)
        {
            self.with_mounted_editor(|ed| {
                if ed.document().version() == target.version {
                    ed.document_mut()
                        .set_caret(target.was_caret, target.was_anchor);
                }
            });
        }
        self.ai_edit_reset();
    }

    fn ai_edit_reset(&mut self) {
        let state = &mut self.ai_edit_state;
        if let Some(cancel) = state.cancel.take() {
            cancel.store(true, Ordering::SeqCst);
        }
        state.rx = None;
        state.target = None;
        state.earlier.clear();
        state.answer.clear();
        state.phase = Phase::Idle;
        state.ended.set(None);
    }

    /// On quit: nothing is left running.
    pub(super) fn ai_edit_shutdown(&mut self) {
        self.ai_edit_close(false);
        if let Some(cancel) = self.ai_edit_state.predict.cancel.take() {
            cancel.store(true, Ordering::SeqCst);
        }
        self.ai_edit_state.predict.rx = None;
    }

    /* ------------------------------------------------------------------------------ predictions */

    fn ai_edit_toggle_predictions(&mut self) {
        let on = {
            let mut s = self.settings.borrow_mut();
            s.edit_predictions = !s.edit_predictions;
            s.edit_predictions
        };
        if !on {
            self.ai_predict_stop();
        }
        self.ai_edit_state.predict.problem = None;
        self.ai_edit_state.predict.asked = None;
        self.set_status(
            if on {
                "Edit predictions are on"
            } else {
                "Edit predictions are off"
            },
            false,
        );
    }

    /// Cancels what is asked and takes a prediction of ours off the screen.
    fn ai_predict_stop(&mut self) {
        let p = &mut self.ai_edit_state.predict;
        if let Some(cancel) = p.cancel.take() {
            cancel.store(true, Ordering::SeqCst);
        }
        p.rx = None;
        p.pending = None;
        if p.shown {
            p.shown = false;
            if self.ai_edit_state.phase == Phase::Idle {
                self.with_mounted_editor(|ed| ed.clear_prediction());
            }
        }
    }

    /// The status item of the predictions, `None` when the module is off.
    pub(super) fn ai_edit_status_item(&self) -> Option<PredictionItem> {
        let s = self.settings.borrow();
        if !s.module_enabled("local_ai") || self.options.no_ai {
            return None;
        }
        let p = &self.ai_edit_state.predict;
        if !s.edit_predictions {
            return Some(PredictionItem {
                text: "Predictions off".to_owned(),
                tooltip: "Press for the switches and the settings. Toggle Edit Predictions switches them on.".to_owned(),
                on: false,
            });
        }
        let (text, tooltip) = if let Some(problem) = &p.problem {
            (
                problem.clone(),
                "Press for the switches and the settings".to_owned(),
            )
        } else if self.ai_edit_state.phase != Phase::Idle {
            (
                "Predictions paused".to_owned(),
                "Paused while an AI edit is up".to_owned(),
            )
        } else if p.pending.is_some() {
            ("Predicting".to_owned(), "Asking the model".to_owned())
        } else {
            (
                "Predictions".to_owned(),
                match self.ai_predict_model() {
                    Ok(m) => format!("Edit predictions from {}", m.label()),
                    Err(why) => why,
                },
            )
        };
        Some(PredictionItem {
            text,
            tooltip,
            on: true,
        })
    }

    fn ai_predict_allowed_here(&self, path: &std::path::Path, language: &str) -> bool {
        let s = self.settings.borrow();
        if s.edit_predictions_disabled_languages
            .iter()
            .any(|l| l.eq_ignore_ascii_case(language))
        {
            return false;
        }
        let patterns = s.edit_predictions_exclude_in_force();
        if patterns.is_empty() {
            return true;
        }
        let relative = match self.primary_root() {
            Some(root) => Excludes::relative(&root, path),
            None => path.to_string_lossy().replace('\\', "/"),
        };
        !Glob::parse_all(patterns.iter())
            .iter()
            .any(|g| g.matches(&relative, false))
    }

    fn ai_predict_poll(&mut self) {
        let (enabled, debounce, shortcut_only) = {
            let s = self.settings.borrow();
            (
                s.edit_predictions && s.module_enabled("local_ai") && !self.options.no_ai,
                u64::try_from(s.edit_predictions_debounce)
                    .unwrap_or(100)
                    .max(50),
                s.edit_predictions_invocation == "shortcut",
            )
        };
        // an answer first
        let mut done = Vec::new();
        if let Some(rx) = &self.ai_edit_state.predict.rx {
            while let Ok(msg) = rx.try_recv() {
                done.push(msg);
            }
        }
        for PredictMsg::Done(run, result) in done {
            if run == self.ai_edit_state.predict.run {
                self.ai_edit_state.predict.rx = None;
                self.ai_edit_state.predict.cancel = None;
                self.ai_predict_take(result);
            }
        }
        if !enabled || self.ai_edit_state.phase != Phase::Idle {
            if self.ai_edit_state.predict.pending.is_some() || self.ai_edit_state.predict.shown {
                self.ai_predict_stop();
            }
            return;
        }
        let Some(tab) = self.editor.active_tab().map(|t| t.id()) else {
            return;
        };
        let language = self
            .editor
            .active_tab()
            .map(|t| t.language_id())
            .unwrap_or_default();
        let path = self.editor.active_path().map(std::path::Path::to_path_buf);
        let now = self.now_ms();
        let seen = self.with_mounted_editor(|ed| {
            let doc = ed.document();
            let place = Place {
                tab,
                version: doc.version(),
                caret: doc.caret(),
            };
            let quiet = !doc.has_selection()
                && !ed.read_only
                && ed.services().completions().is_empty()
                && doc.line_count() <= PREDICT_MAX_LINES;
            (place, quiet, ed.prediction_edits().is_some())
        });
        let Some((place, quiet, has_prediction)) = seen else {
            return;
        };
        let p = &mut self.ai_edit_state.predict;
        if p.seen != Some(place) {
            p.seen = Some(place);
            p.changed_ms = now;
            // the caret moved on: what was asked is stale
            if p.pending.is_some_and(|asked| asked != place) {
                if let Some(cancel) = p.cancel.take() {
                    cancel.store(true, Ordering::SeqCst);
                }
                p.rx = None;
                p.pending = None;
            }
            p.shown = p.shown && has_prediction;
        }
        let now_asked = std::mem::take(&mut p.now);
        if !quiet || has_prediction || p.pending.is_some() {
            return;
        }
        if (shortcut_only && !now_asked) || (p.asked == Some(place) && !now_asked) {
            return;
        }
        if !now_asked && now.saturating_sub(p.changed_ms) < debounce {
            return;
        }
        let Some(path) = path else {
            return;
        };
        if !self.ai_predict_allowed_here(&path, &language) {
            return;
        }
        let model = match self.ai_predict_model() {
            Ok(model) => model,
            Err(why) => {
                self.ai_edit_state.predict.problem = Some(why);
                self.ai_edit_state.predict.asked = Some(place);
                return;
            }
        };
        let max_tokens = u32::try_from(self.settings.borrow().edit_predictions_max_tokens)
            .unwrap_or(256)
            .max(16);
        let temperature = self.settings.borrow().edit_predictions_temperature.max(0.0);
        let Some((prefix, suffix)) = self.with_mounted_editor(|ed| {
            let doc = ed.document();
            let caret = doc.caret();
            let first = caret.line.saturating_sub(PREDICT_BEFORE);
            let prefix = doc.text_between(TextPosition::new(first, 0), caret);
            let last = (caret.line + PREDICT_AFTER).min(doc.line_count().saturating_sub(1));
            let end = TextPosition::new(last, doc.line_at(last).len());
            (prefix, doc.text_between(caret, end))
        }) else {
            return;
        };
        let infill = Infill {
            prefix,
            suffix,
            max_tokens,
            temperature,
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        let p = &mut self.ai_edit_state.predict;
        p.run += 1;
        let run = p.run;
        let spawned = {
            let cancel = cancel.clone();
            thread::Builder::new()
                .name("ai-predict".to_owned())
                .spawn(move || {
                    let result = complete_infill(&model, &infill, &|_| {}, &cancel);
                    let _ = tx.send(PredictMsg::Done(run, result));
                })
        };
        if spawned.is_ok() {
            p.cancel = Some(cancel);
            p.rx = Some(rx);
            p.pending = Some(place);
            p.asked = Some(place);
        }
    }

    fn ai_predict_take(&mut self, result: Result<String, String>) {
        let Some(place) = self.ai_edit_state.predict.pending.take() else {
            return;
        };
        let text = match result {
            Ok(text) => text,
            Err(why) => {
                let short = if why.contains("can't be reached") {
                    "Can't reach the server".to_owned()
                } else if why.contains("refused the key") {
                    "Key refused".to_owned()
                } else if why.contains("no model") || why.contains("404") {
                    "No such model".to_owned()
                } else {
                    why
                };
                self.ai_edit_state.predict.problem = Some(short);
                return;
            }
        };
        self.ai_edit_state.predict.problem = None;
        let shown = self
            .with_mounted_editor(|ed| {
                let doc = ed.document();
                let now = Place {
                    tab: place.tab,
                    version: doc.version(),
                    caret: doc.caret(),
                };
                if now != place || doc.has_selection() || ed.prediction_edits().is_some() {
                    return false;
                }
                let before = &doc.line_at(place.caret.line)[..place.caret.column];
                let rest = &doc.line_at(place.caret.line)[place.caret.column..];
                let Some(text) = tidy_prediction(&text, before, rest) else {
                    return false;
                };
                ed.set_prediction(
                    vec![TextEdit {
                        start: place.caret,
                        end: place.caret,
                        text,
                    }],
                    None,
                )
            })
            .unwrap_or(false);
        self.ai_edit_state.predict.shown = shown;
    }

    /* --------------------------------------------------------------------- the llama.cpp setup */

    /// `ai.setup_llamacpp` (the server, then the model) and `ai.pick_gguf` (the model alone):
    /// asks for the files with the system's dialogs, keeps them in the settings, and checks the
    /// server answers (C# Local AI: Set Up...).
    pub(super) fn ai_setup_llamacpp(&mut self, with_server: bool) {
        use horizon::ui::dialogs::FileFilter;
        use horizon::ui::file_browser::FileDialogRequest;
        use horizon::ui::platform::PlatformDialogs;

        if with_server {
            let (server, folder) = {
                let s = self.settings.borrow();
                (
                    s.llamacpp_server.trim().to_owned(),
                    s.llamacpp_folder.trim().to_owned(),
                )
            };
            let found = std::path::Path::new(&server).is_file()
                || crate::agentic::providers::find_program("llama-server").is_some();
            if !found {
                let name = if cfg!(windows) {
                    "llama-server.exe"
                } else {
                    "llama-server"
                };
                let req =
                    FileDialogRequest::open("Pick llama-server (from a llama.cpp release)", folder)
                        .with_filters(vec![
                            FileFilter::new("llama-server", name),
                            FileFilter::all(),
                        ]);
                match PlatformDialogs::open_file(&req) {
                    Some(picked) => {
                        self.settings.borrow_mut().llamacpp_server = picked;
                    }
                    None => {
                        self.set_status(
                            "Llama.cpp stopped: llama-server isn't found. Download llama.cpp from github.com/ggml-org/llama.cpp/releases, then Run Set Up llama.cpp again.",
                            true,
                        );
                        return;
                    }
                }
            }
        }
        let start = {
            let s = self.settings.borrow();
            let model_dir = std::path::Path::new(s.llamacpp_model.trim())
                .parent()
                .map(|p| p.to_string_lossy().into_owned())
                .filter(|p| !p.is_empty());
            model_dir.unwrap_or_else(|| s.llamacpp_models.trim().to_owned())
        };
        let req = FileDialogRequest::open("Pick the model file (.gguf)", start).with_filters(vec![
            FileFilter::new("GGUF models", "*.gguf"),
            FileFilter::all(),
        ]);
        let Some(picked) = PlatformDialogs::open_file(&req) else {
            let setup = self.ai_edit_local_setup();
            if let LocalCheck::Broken(why) = providers::check_local(&setup) {
                self.set_status(why, true);
            }
            return;
        };
        {
            let mut s = self.settings.borrow_mut();
            if let Some(parent) = std::path::Path::new(&picked).parent() {
                s.llamacpp_models = parent.to_string_lossy().into_owned();
            }
            s.llamacpp_model = picked;
            s.local_ai_engine = LOCAL_AI_LLAMACPP.to_owned();
        }
        self.ai_llama_check();
    }

    /// The health of the llama.cpp setup, said in the status bar (an error is a notice card).
    pub(super) fn ai_llama_check(&mut self) {
        let setup = self.ai_edit_local_setup();
        match providers::check_local(&setup) {
            LocalCheck::Running => self.set_status("llama.cpp is running.", false),
            LocalCheck::Startable { model, .. } => self.set_status(
                format!(
                    "llama.cpp is set up with {}. It starts when it is first asked.",
                    model.display()
                ),
                false,
            ),
            LocalCheck::Broken(why) => {
                self.set_status(why, true);
            }
        }
    }
}
