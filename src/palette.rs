//! Hex IDE command palette (`Ctrl+Shift+P` / `F1`).
//!
//! Direct Rust translation of C# `Hex.Dawn/Shell/DawnScene.CommandPalette.cs`.
//! Wraps static [`CommandDescriptor`]s, dynamic extension commands
//! ([`ExtensionCommandInfo`]), Dusk [`TerminalCommand`]s, settings/link/task/custom
//! entries, MRU recents, context-aware enablement, and a working Horizon UI widget
//! ([`CommandPaletteView`]).
//!
//! Does **not** duplicate workbench dispatch (`app.rs`) or QuickOpen / file / symbol
//! pickers (`src/search.rs`). All invocation results are returned as [`PaletteOutcome`]
//! carrying the real [`AppAction`] to dispatch.
//!
//! # Lightweight integration (`src/app.rs`)
//! ```ignore
//! // Open / toggle
//! self.palette.set_static_commands(&self.commands);
//! self.palette.set_extension_commands(&self.extensions.commands());
//! self.palette.toggle(&mut self.ui, &PaletteContext::from_snapshot(&self.snapshot()));
//!
//! // Handle UI actions
//! if let Some(outcome) = self.palette.handle_ui_action(&mut self.ui, widget, &action) {
//!     if let PaletteOutcome::Executed { action, .. } = outcome {
//!         self.queue.push(action);
//!     }
//! }
//! ```

mod filter;
mod model;
mod old_names;
mod spotlight;
mod view;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};

use glam::vec2;
use horizon_core::Origin;
use horizon_layout::Style;
use horizon_terminal::commands::TerminalCommand;
use horizon_ui::commands::{Choice, RecentList};
use horizon_ui::{Action, Ui, WidgetId};

use crate::bridge::{AppAction, CommandDescriptor};
use crate::extensions::ExtensionCommandInfo;

pub use self::filter::{
    DEFAULT_MAX_RECENTS, FilteredList, FilteredRow, decode_recents_json, encode_recents_json,
    filter_and_rank, label_match_spans,
};
pub use self::model::{
    CommandSource, PaletteCommand, PaletteContext, PaletteWhen, infer_command_icon,
    infer_standard_when,
};
pub(crate) use self::old_names::{OLD_NAMES, of as other_names};
pub use self::spotlight::{
    MAX_QUERY_LENGTH as SPOTLIGHT_MAX_QUERY_LENGTH, SPOTLIGHT_CHOICE_ID_PREFIX,
    SpotlightCalcResult, evaluate_spotlight,
};
pub use self::view::CommandPaletteView;

/// What the open palette tells the app besides its outcomes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaletteSignal {
    /// A theme, a look or a text size is lit: show it, to be put back by `EndPreview`.
    Preview(String),
    /// Put back what was there before the preview.
    EndPreview,
    /// A command with a shortcut was clicked for the third time.
    ShortcutTip {
        id: String,
        label: String,
        keys: String,
    },
}

thread_local! {
    static SIGNALS: RefCell<VecDeque<PaletteSignal>> = const { RefCell::new(VecDeque::new()) };
}

/// The oldest signal not yet taken. Costs nothing when there is none.
pub fn take_signal() -> Option<PaletteSignal> {
    SIGNALS.with_borrow_mut(VecDeque::pop_front)
}

fn signal(signal: PaletteSignal) {
    SIGNALS.with_borrow_mut(|signals| signals.push_back(signal));
}

/// Whether choosing `id` can be taken back, so that it may be shown while it is only lit.
#[must_use]
pub fn is_previewable(id: &str) -> bool {
    ["theme.set:", "appearance.preset:", "editor.text_size:"]
        .iter()
        .any(|prefix| id.starts_with(prefix))
}

/// Commands the palette offers itself. Each is a `RunCommand` of its own id.
fn built_in_commands() -> impl Iterator<Item = PaletteCommand> {
    let sizes = [90, 100, 110, 125, 150, 175].map(|percent| {
        (
            format!("editor.text_size:{percent}"),
            format!("Editor Text Size: {percent}%"),
            "Preferences",
        )
    });
    let modes = [
        ("dark", "Dark"),
        ("light", "Light"),
        ("system", "Like the System"),
    ];
    let modes = modes.map(|(mode, name)| {
        (
            format!("appearance.mode:{mode}"),
            format!("Theme Mode: {name}"),
            "Preferences",
        )
    });
    let others = [
        (
            "dawn.live_python".to_owned(),
            "Run This Python Scratchpad As I Type (on / off)".to_owned(),
            "Scratchpad",
        ),
        (
            "welcome.lesson.jump".to_owned(),
            "Make a Character Jump Higher (60 second lesson)".to_owned(),
            "Help",
        ),
    ];
    sizes
        .into_iter()
        .chain(modes)
        .chain(others)
        .map(|(id, label, category)| {
            let action = AppAction::RunCommand(id.clone());
            let mut command = PaletteCommand::new(id, label, action);
            command.category = category.to_owned();
            command
        })
}

const DEFAULT_TOP_OFFSET: f32 = 96.0;
const DEFAULT_PALETTE_WIDTH: f32 = 640.0;
const DEFAULT_MAX_VISIBLE: usize = 12;

/// Outcome produced by [`PaletteController::handle_ui_action`] when the open palette
/// either executes a command, copies a Spotlight calculation result, or closes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaletteOutcome {
    Executed { id: String, action: AppAction },
    Copied { text: String },
    Dismissed,
}

/// Stateful controller owning command descriptors, recents, overlay lifecycle, and
/// focus restoration for Hex's command palette.
///
/// [`PaletteController::default`] is cheap and performs no allocations or I/O.
pub struct PaletteController {
    title: String,
    placeholder: String,
    hint: String,
    top_offset: f32,
    max_width: f32,
    max_visible: usize,
    show_disabled: bool,
    apply_standard_when: bool,
    inline_calc: bool,
    /// Offers the commands that only the palette itself has, such as the sizes of the text.
    built_in: bool,
    static_commands: Vec<PaletteCommand>,
    dynamic_commands: Vec<PaletteCommand>,
    recents: RecentList,
    open_widget: Option<WidgetId>,
    /// A palette that was closed and is still fading out (removed when its view says it is gone).
    leaving: Option<WidgetId>,
    previous_focus: Option<WidgetId>,
    last_context: PaletteContext,
    /// A preview is showing and has to be ended.
    previewing: bool,
    /// How often each command was run with the mouse.
    pointer_runs: HashMap<String, u32>,
}

impl Default for PaletteController {
    fn default() -> Self {
        Self::new()
    }
}

impl PaletteController {
    /// Construct an empty, side-effect-free palette controller.
    #[must_use]
    pub fn new() -> Self {
        Self {
            title: String::new(),
            placeholder: String::new(),
            hint: String::new(),
            top_offset: DEFAULT_TOP_OFFSET,
            max_width: DEFAULT_PALETTE_WIDTH,
            max_visible: DEFAULT_MAX_VISIBLE,
            show_disabled: true,
            apply_standard_when: false,
            inline_calc: true,
            built_in: true,
            static_commands: Vec::new(),
            dynamic_commands: Vec::new(),
            recents: RecentList::new(DEFAULT_MAX_RECENTS),
            open_widget: None,
            leaving: None,
            previous_focus: None,
            last_context: PaletteContext::default(),
            previewing: false,
            pointer_runs: HashMap::new(),
        }
    }

    // ---------------------------------------------------------------------
    // Presentation configuration
    // ---------------------------------------------------------------------

    pub fn set_title(&mut self, title: impl Into<String>) {
        self.title = title.into();
    }

    pub fn set_placeholder(&mut self, placeholder: impl Into<String>) {
        self.placeholder = placeholder.into();
    }

    pub fn set_hint(&mut self, hint: impl Into<String>) {
        self.hint = hint.into();
    }

    /// Shows only the rows it is given, for a list of something else than commands.
    pub fn set_only_given_rows(&mut self) {
        self.built_in = false;
    }

    /// Vertical anchor offset below the top edge of the viewport (e.g. title bar + menu bar + 12).
    pub fn set_top_offset(&mut self, offset: f32) {
        self.top_offset = offset.max(0.0);
    }

    pub fn set_max_width(&mut self, width: f32) {
        self.max_width = width.max(320.0);
    }

    pub fn set_max_visible(&mut self, rows: usize) {
        self.max_visible = rows.max(1);
    }

    /// Whether context-unavailable commands remain visible (dimmed) or are omitted.
    pub fn set_show_disabled(&mut self, show: bool) {
        self.show_disabled = show;
    }

    /// When enabled, [`Self::set_static_commands`] applies [`infer_standard_when`] rules
    /// automatically (opt-in so callers with empty default contexts never hide commands).
    pub fn set_apply_standard_when(&mut self, apply: bool) {
        self.apply_standard_when = apply;
    }

    /// Enable or disable the Spotlight inline calculator, color parser, and unit converter
    /// (enabled by default, matching C# `DawnScene.CommandPalette`).
    pub fn set_inline_calc(&mut self, enabled: bool) {
        self.inline_calc = enabled;
    }

    #[must_use]
    pub const fn inline_calc(&self) -> bool {
        self.inline_calc
    }

    // ---------------------------------------------------------------------
    // Command descriptor registration
    // ---------------------------------------------------------------------

    /// Replace static workbench commands from the app's [`CommandDescriptor`] catalog.
    pub fn set_static_commands(&mut self, descriptors: &[CommandDescriptor]) {
        let apply_when = self.apply_standard_when;
        self.static_commands = descriptors
            .iter()
            .map(|desc| {
                let cmd = PaletteCommand::from_descriptor(desc);
                if apply_when {
                    cmd.with_standard_when()
                } else {
                    cmd
                }
            })
            .collect();
    }

    /// Like [`Self::set_static_commands`], overriding each descriptor's displayed shortcut with
    /// the live binding at the same index in `shortcuts` (e.g. from user rebinds or the Visual
    /// Studio layer). Missing indices keep the descriptor's built-in shortcut; an empty string
    /// shows the command as unbound.
    pub fn set_static_commands_with_shortcuts(
        &mut self,
        descriptors: &[CommandDescriptor],
        shortcuts: &[String],
    ) {
        self.set_static_commands(descriptors);
        for (command, live) in self.static_commands.iter_mut().zip(shortcuts) {
            command.shortcut.clone_from(live);
        }
    }

    /// Replace dynamic extension commands from [`ExtensionCommandInfo`] entries.
    pub fn set_extension_commands(&mut self, commands: &[ExtensionCommandInfo]) {
        let entries = commands
            .iter()
            .map(PaletteCommand::from_extension_command)
            .collect();
        self.set_source_commands(CommandSource::Extension, entries);
    }

    /// Replace dynamic Dusk terminal commands (deduplicated case-insensitively by title).
    pub fn set_terminal_commands(&mut self, commands: &[TerminalCommand]) {
        let entries = PaletteCommand::from_terminal_commands(commands);
        self.set_source_commands(CommandSource::Terminal, entries);
    }

    /// Replace all dynamic commands belonging to `source`.
    pub fn set_source_commands(&mut self, source: CommandSource, commands: Vec<PaletteCommand>) {
        self.dynamic_commands.retain(|c| c.source != source);
        self.dynamic_commands.extend(commands);
    }

    /// Register or replace a single dynamic command by `id`.
    pub fn register_command(&mut self, command: PaletteCommand) {
        if let Some(existing) = self
            .dynamic_commands
            .iter_mut()
            .find(|c| c.id == command.id)
        {
            *existing = command;
        } else {
            self.dynamic_commands.push(command);
        }
    }

    /// Remove all dynamic commands belonging to `source`.
    pub fn clear_source(&mut self, source: CommandSource) {
        self.dynamic_commands.retain(|c| c.source != source);
    }

    /// Remove all dynamic commands across all sources.
    pub fn clear_dynamic(&mut self) {
        self.dynamic_commands.clear();
    }

    // ---------------------------------------------------------------------
    // Recents (pure in-memory + optional JSON helpers)
    // ---------------------------------------------------------------------

    #[must_use]
    pub fn recent_ids(&self) -> &[String] {
        self.recents.items()
    }

    pub fn set_recent_ids(&mut self, ids: impl IntoIterator<Item = String>) {
        self.recents.set_items(ids);
    }

    pub fn remember(&mut self, command_id: &str) {
        self.recents.remember(command_id);
    }

    pub fn clear_recents(&mut self) {
        self.recents.clear();
    }

    #[must_use]
    pub fn export_recents_json(&self) -> String {
        encode_recents_json(&self.recents)
    }

    pub fn import_recents_json(&mut self, raw: &str) {
        self.recents = decode_recents_json(raw, DEFAULT_MAX_RECENTS);
    }

    // ---------------------------------------------------------------------
    // Open / close / toggle / event integration
    // ---------------------------------------------------------------------

    #[must_use]
    pub const fn is_open(&self) -> bool {
        self.open_widget.is_some()
    }

    /// Whether anything of it is to be seen. Its card still fades out after it was closed.
    #[must_use]
    pub const fn is_on_show(&self) -> bool {
        self.open_widget.is_some() || self.leaving.is_some()
    }

    #[must_use]
    pub fn widget_id(&self) -> Option<WidgetId> {
        self.open_widget.or(self.leaving)
    }

    #[must_use]
    pub const fn previous_focus(&self) -> Option<WidgetId> {
        self.previous_focus
    }

    #[must_use]
    pub const fn last_context(&self) -> &PaletteContext {
        &self.last_context
    }

    /// Open the command palette overlay on `ui`, saving and transferring keyboard focus.
    pub fn open(&mut self, ui: &mut Ui, ctx: &PaletteContext) -> WidgetId {
        self.open_with_query(ui, ctx, "")
    }

    /// Open the command palette overlay pre-seeded with `initial_query`.
    pub fn open_with_query(
        &mut self,
        ui: &mut Ui,
        ctx: &PaletteContext,
        initial_query: impl Into<String>,
    ) -> WidgetId {
        self.close(ui);
        if let Some(old) = self.leaving.take() {
            ui.remove(old);
        }
        self.last_context = ctx.clone();

        let commands = self.all_commands();
        let disabled = self.disabled_ids(&commands, ctx);
        let title = if self.title.is_empty() {
            "Command Palette"
        } else {
            self.title.as_str()
        };

        let mut view = CommandPaletteView::new(title, commands);
        if !self.placeholder.is_empty() {
            view.set_placeholder(self.placeholder.clone());
        }
        if !self.hint.is_empty() {
            view.set_hint(self.hint.clone());
        }
        view.set_max_visible(self.max_visible);
        view.set_show_disabled(self.show_disabled);
        view.set_inline_calc(self.inline_calc);
        view.set_recent_items(self.recents.items().iter().cloned());
        view.set_disabled_ids(disabled);
        let query = initial_query.into();
        if !query.is_empty() {
            view.set_query(query);
        }

        let viewport = ui.viewport();
        let width = self.max_width.min((viewport.width - 24.0).max(320.0));
        let height = view
            .desired_height()
            .min((viewport.height - self.top_offset - 16.0).max(160.0));

        let previous_focus = ui.focused();
        let widget = ui.add(view);
        ui.set_style(
            widget,
            Style {
                anchor: Origin::Top,
                pivot: Some(Origin::Top),
                position: vec2(0.0, self.top_offset),
                size: vec2(width, height),
                ..Default::default()
            },
        );
        ui.set_modal(widget, true);
        ui.set_keyboard_focus(Some(widget));

        self.open_widget = Some(widget);
        self.previous_focus = previous_focus;
        widget
    }

    /// Close the open palette overlay (if any) and restore previous keyboard focus.
    pub fn close(&mut self, ui: &mut Ui) {
        self.end_preview();
        if let Some(widget) = self.open_widget.take() {
            // The keyboard and the pointer go back at once; the card itself fades out with Horizon.UI's
            // spring and the view says `faded` when it is gone (see `handle_ui_action`).
            ui.set_modal(widget, false);
            ui.set_keyboard_focus(self.previous_focus.take());
            match ui.get_mut::<CommandPaletteView>(widget) {
                Some(view) => {
                    view.close();
                    if let Some(old) = self.leaving.replace(widget) {
                        ui.remove(old);
                    }
                }
                None => {
                    ui.remove(widget);
                }
            }
        }
    }

    /// Closes the palette without its card fading out.
    pub fn close_at_once(&mut self, ui: &mut Ui) {
        self.close(ui);
        if let Some(old) = self.leaving.take() {
            ui.remove(old);
        }
    }

    /// The palette was open on a [`Ui`] that is gone.
    pub fn forget(&mut self) {
        self.end_preview();
        (self.open_widget, self.leaving, self.previous_focus) = (None, None, None);
    }

    /// Re-sizes the open card to the rows it lists now (it is as tall as its content).
    fn fit_open_height(&self, ui: &mut Ui, widget: WidgetId) {
        let viewport = ui.viewport();
        let Some(view) = ui.get::<CommandPaletteView>(widget) else {
            return;
        };
        let width = self.max_width.min((viewport.width - 24.0).max(320.0));
        let height = view
            .desired_height()
            .min((viewport.height - self.top_offset - 16.0).max(160.0));
        ui.set_style(
            widget,
            Style {
                anchor: Origin::Top,
                pivot: Some(Origin::Top),
                position: vec2(0.0, self.top_offset),
                size: vec2(width, height),
                ..Default::default()
            },
        );
    }

    /// Toggle the command palette overlay. Returns `true` if the palette is now open.
    pub fn toggle(&mut self, ui: &mut Ui, ctx: &PaletteContext) -> bool {
        if self.is_open() {
            self.close(ui);
            false
        } else {
            self.open(ui, ctx);
            true
        }
    }

    /// Refresh the live open palette widget after commands, recents, or context change.
    pub fn refresh_open(&mut self, ui: &mut Ui, ctx: &PaletteContext) {
        let Some(widget) = self.open_widget else {
            return;
        };
        self.last_context = ctx.clone();
        let commands = self.all_commands();
        let disabled = self.disabled_ids(&commands, ctx);
        let recents = self.recents.items().to_vec();
        let show_disabled = self.show_disabled;
        let max_visible = self.max_visible;
        let inline_calc = self.inline_calc;

        if let Some(view) = ui.get_mut::<CommandPaletteView>(widget) {
            view.set_max_visible(max_visible);
            view.set_show_disabled(show_disabled);
            view.set_inline_calc(inline_calc);
            view.set_recent_items(recents);
            view.set_disabled_ids(disabled);
            view.set_commands(commands);
        }
    }

    /// Handle a widget action emitted by `ui`. Returns `Some(PaletteOutcome)` if this
    /// palette consumed the completion/dismissal event.
    pub fn handle_ui_action(
        &mut self,
        ui: &mut Ui,
        source: WidgetId,
        action: &Action,
    ) -> Option<PaletteOutcome> {
        if self.leaving == Some(source) {
            if matches!(action, Action::Custom(kind) if kind == "faded") {
                ui.remove(source);
                self.leaving = None;
            }
            return None;
        }
        if self.open_widget != Some(source) {
            return None;
        }
        if matches!(action, Action::Changed) {
            self.end_preview();
            // `:` and `@` are Spotlight's other modes: the same card goes on there. (`#` stays,
            // the calculator reads colours.)
            let other_mode = ui
                .get::<CommandPaletteView>(source)
                .map(|view| view.query().trim_start())
                .filter(|query| query.starts_with([':', '@']))
                .map(str::to_owned);
            if let Some(query) = other_mode {
                self.close(ui);
                let id = format!("spotlight.open:{query}");
                return Some(PaletteOutcome::Executed {
                    action: AppAction::RunCommand(id.clone()),
                    id,
                });
            }
            self.fit_open_height(ui, source);
            return None;
        }
        if matches!(action, Action::Custom(kind) if kind == "selected") {
            let lit = ui
                .get::<CommandPaletteView>(source)
                .and_then(CommandPaletteView::selected_command)
                .filter(|command| is_previewable(&command.id))
                .map(|command| command.id.clone());
            match lit {
                Some(id) => {
                    self.previewing = true;
                    signal(PaletteSignal::Preview(id));
                }
                None => self.end_preview(),
            }
            self.fit_open_height(ui, source);
            return None;
        }
        match action {
            Action::Submitted(choice_id) => {
                if let Some(copy_text) = choice_id.strip_prefix(SPOTLIGHT_CHOICE_ID_PREFIX) {
                    let text = copy_text.to_owned();
                    self.close(ui);
                    return Some(PaletteOutcome::Copied { text });
                }
                let id = choice_id.clone();
                let clicked = ui
                    .get::<CommandPaletteView>(source)
                    .is_some_and(CommandPaletteView::submitted_by_pointer);
                self.recents.remember(&id);
                self.close(ui);
                if clicked {
                    self.note_pointer_run(&id);
                }
                let action = self
                    .resolve_command(&id)
                    .unwrap_or_else(|| AppAction::RunCommand(id.clone()));
                Some(PaletteOutcome::Executed { id, action })
            }
            Action::Custom(kind) if kind == "close" || kind == "dismiss" => {
                self.close(ui);
                Some(PaletteOutcome::Dismissed)
            }
            _ => None,
        }
    }

    fn end_preview(&mut self) {
        if std::mem::take(&mut self.previewing) {
            signal(PaletteSignal::EndPreview);
        }
    }

    /// Counts a click on a command that has a shortcut; the third one is worth a tip.
    fn note_pointer_run(&mut self, id: &str) {
        let Some(command) = self
            .dynamic_commands
            .iter()
            .chain(self.static_commands.iter())
            .find(|c| c.id == id && !c.shortcut.is_empty())
        else {
            return;
        };
        let runs = self.pointer_runs.entry(id.to_owned()).or_insert(0);
        *runs = runs.saturating_add(1);
        if *runs == 3 {
            signal(PaletteSignal::ShortcutTip {
                id: command.id.clone(),
                label: command.label.clone(),
                keys: command.shortcut.clone(),
            });
        }
    }

    // ---------------------------------------------------------------------
    // Queries & resolution
    // ---------------------------------------------------------------------

    /// Combined static + dynamic commands (preserving static order; dynamic entries override
    /// static entries when sharing the same ID).
    #[must_use]
    pub fn all_commands(&self) -> Vec<PaletteCommand> {
        let mut out: Vec<PaletteCommand> =
            Vec::with_capacity(self.static_commands.len() + self.dynamic_commands.len());
        let mut index_by_id: HashMap<&str, usize> = HashMap::with_capacity(out.capacity());
        for cmd in &self.static_commands {
            index_by_id.insert(cmd.id.as_str(), out.len());
            out.push(cmd.clone());
        }
        for cmd in &self.dynamic_commands {
            if let Some(&pos) = index_by_id.get(cmd.id.as_str()) {
                out[pos] = cmd.clone();
            } else {
                index_by_id.insert(cmd.id.as_str(), out.len());
                out.push(cmd.clone());
            }
        }
        for command in built_in_commands().filter(|_| self.built_in) {
            if !index_by_id.contains_key(command.id.as_str()) {
                out.push(command);
            }
        }
        out
    }

    /// Commands currently enabled under `ctx`.
    #[must_use]
    pub fn commands_for(&self, ctx: &PaletteContext) -> Vec<PaletteCommand> {
        self.all_commands()
            .into_iter()
            .filter(|c| c.is_available(ctx))
            .collect()
    }

    /// Horizon UI [`Choice`] entries for commands available in `ctx`.
    #[must_use]
    pub fn choices_for(&self, ctx: &PaletteContext) -> Vec<Choice> {
        self.commands_for(ctx)
            .into_iter()
            .map(|c| c.to_choice())
            .collect()
    }

    /// Headless filter/rank helper for inspection or alternate hosts.
    #[must_use]
    pub fn filter_for(&self, ctx: &PaletteContext, query: &str) -> FilteredList {
        let commands = self.all_commands();
        let disabled = self.disabled_ids(&commands, ctx);
        filter_and_rank(
            &commands,
            &disabled,
            query,
            &self.recents,
            self.show_disabled,
        )
    }

    /// Resolve a command ID back to its real [`AppAction`] (checking dynamic commands first).
    #[must_use]
    pub fn resolve_command(&self, id: &str) -> Option<AppAction> {
        self.dynamic_commands
            .iter()
            .chain(self.static_commands.iter())
            .find(|c| c.id == id)
            .map(|c| c.action.clone())
    }

    fn disabled_ids(&self, commands: &[PaletteCommand], ctx: &PaletteContext) -> HashSet<String> {
        commands
            .iter()
            .filter(|c| !c.is_available(ctx))
            .map(|c| c.id.clone())
            .collect()
    }
}
