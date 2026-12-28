//! The status bar as controls (C# `DawnScene.StatusBar.cs`): what it says is pressable, and a
//! press does what the C# item does. The caret opens Go to Line, the language opens Select
//! Language Mode, the line endings and the encoding open a picker for them, the branch lists the
//! branches to switch to, the problems count shows or hides the Problems panel and the message opens
//! the Output panel (an error waiting for the press is let go of).
//!
//! The pickers are a second [`PaletteController`], so a pick is a row of the same overlay as the
//! command palette: `RunCommand("language.set:<id>")` and its kin, run by
//! [`HexApp::shell_run_status_command`].

use horizon_core::Color;
use horizon_ui::panels::StatusBar;
use horizon_ui::{Action, WidgetId};

use super::super::HexApp;
use crate::bridge::{AppAction, BottomTab, SidebarView};
use crate::editor::{TextEncoding, legacy, line_ending_label};
use horizon_ui::theme::Tone;
use crate::words::counted;
use crate::palette::{PaletteCommand, PaletteController, PaletteOutcome};

use horizon_text::LineEnding;

/// What the tooltip of each pressable item says (C# `status_bar.*_tip`).
const BRANCH_TIP: &str = "The branch checked out, click to switch to another";
const MESSAGE_TIP: &str = "Last message, click for all notifications";
const CARET_TIP: &str = "Go to a line (Ctrl+G)";
const LANGUAGE_TIP: &str = "Select Language Mode";
const ENCODING_TIP: &str = "How the lines end and what the file is saved in, click to change";
const PROBLEMS_TIP: &str = "Errors and warnings, click for the Problems panel";
const INDENT_TIP: &str = "How the file is indented, click for Editor, Text in the settings";
const COLUMNS_TIP: &str = "Dragging selects the same columns of every line, click to switch it off";
const TAB_TIP: &str = "Tab goes to the next control instead of indenting, click to switch it off";
const CHAT_NEEDS_TIP: &str = "An agent asks something, click for its chat";
const CHATS_WORK_TIP: &str = "Chats in which an agent works, click for all of them";
const EXECUTION_TIP: &str = "The program that is debugged, click for Run and Debug";
const BELL_TIP: &str = "Notifications, click for all of them";

/// The room the caret item keeps so the items after it do not shuffle as a number grows a digit.
const CARET_MIN_WIDTH: f32 = 136.0;

/// How the program that is debugged is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Execution {
    Running,
    Paused,
    /// Stopped at an earlier moment of the recording.
    Past,
    Fault,
}

impl Execution {
    /// Of a game that stands at no breakpoint.
    const fn of_game(is_in_past: bool, is_paused: bool) -> Self {
        match (is_in_past, is_paused) {
            (true, _) => Self::Past,
            (false, true) => Self::Paused,
            (false, false) => Self::Running,
        }
    }

    /// The word says the same as the color, for those who don't tell the colors apart.
    const fn says(self) -> (&'static str, Tone) {
        match self {
            Self::Running => ("Running", Tone::Success),
            Self::Paused => ("Paused", Tone::Warning),
            Self::Past => ("In the past", Tone::Info),
            Self::Fault => ("Error", Tone::Danger),
        }
    }
}

/// Per-instance status bar state held in [`super::ShellState`]. [`Default`] is cheap and does no I/O.
#[derive(Default)]
pub(super) struct StatusState {
    /// The overlay the language, encoding and line ending pickers are rows of.
    picker: PaletteController,
    /// The problem counts the items were last written for.
    problems_shown: Option<(usize, usize, Color)>,
    execution_shown: Option<(Execution, Color)>,
    /// How many chats need the person and how many work, in front of everything else.
    agents: [usize; 2],
    agents_shown: Option<([usize; 2], Color)>,
    scene_shown: [String; 2],
    has_told: bool,
    /// The bell stands at the end once there was something to tell.
    bell: Option<usize>,
    /// Column selection and Tab that leaves the text, which are named only while they are on.
    modes: Option<[usize; 2]>,
    modes_shown: [bool; 2],
    /// The Hex Link and edit prediction items, and what they were last written with.
    link: Option<usize>,
    link_shown: Option<String>,
    predictions: Option<usize>,
    predictions_shown: Option<String>,
    /// What the indent item was last written with.
    indent_shown: Option<Indent>,
    /// The item for the selection and the zoom of code, and what it says.
    surface: SurfaceStatus,
    surface_item: Option<usize>,
    surface_shown: Option<SurfaceStatus>,
    /// What extensions have to say, behind everything else on the left, and the same while it is put together.
    note: Option<usize>,
    note_shown: String,
    note_next: String,
}

/// How the active document is indented, as the status bar says it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Indent {
    /// No document is open.
    None,
    Tabs(usize),
    Spaces(usize),
}

/// What a status bar item does when it is pressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pressed {
    Execution,
    ChatNeeds,
    ChatsWork,
    Branch,
    Message,
    Caret,
    Language,
    Encoding,
    Problems,
    Indent,
    Columns,
    TabMoves,
    Bell,
    Link,
    Predictions,
}

/// How much is wrong, in words.
#[must_use]
pub(in crate::app) fn status_problems_text(errors: usize, warnings: usize) -> String {
    match (errors, warnings) {
        (0, 0) => "No problems".to_owned(),
        (_, 0) => counted(errors, "error"),
        (0, _) => counted(warnings, "warning"),
        _ => format!("{}, {}", counted(errors, "error"), counted(warnings, "warning")),
    }
}

/// The color of these words.
#[must_use]
pub(in crate::app) const fn tone_of_problems(errors: usize, warnings: usize) -> Tone {
    match (errors, warnings) {
        (0, 0) => Tone::Success,
        (0, _) => Tone::Warning,
        _ => Tone::Danger,
    }
}

impl HexApp {
    /// Whether the status bar says anything about a document: one is open, and neither the Engine
    /// nor the agents cover it.
    pub(in crate::app) fn status_shows_document_fields(&self) -> bool {
        !self.editor.is_empty() && !self.agentic_is_active() && !self.engine_covers_workbench()
    }

    /// Makes the items pressable and gives them their tooltips, once, and tints the problems
    /// item while there are errors (C# `problemsItem.Background`). Called by
    /// [`HexApp::shell_frame`] every frame; cheap while nothing changed.
    pub(super) fn shell_arm_status_bar(&mut self) {
        let Some(bar_id) = self.status_bar else {
            return;
        };
        let slots = [
            (self.status_slots.branch, BRANCH_TIP),
            (self.status_slots.message, MESSAGE_TIP),
            (self.status_slots.cursor, CARET_TIP),
            (self.status_slots.language, LANGUAGE_TIP),
            (self.status_slots.encoding, ENCODING_TIP),
            (self.status_slots.diagnostics, PROBLEMS_TIP),
            (self.status_slots.indent, INDENT_TIP),
            (self.status_slots.execution, EXECUTION_TIP),
        ];
        let armed = self.ui.get::<StatusBar>(bar_id).is_some_and(|bar| {
            slots
                .iter()
                .all(|(index, _)| bar.items().get(*index).is_some_and(|item| item.pressable))
        });
        if !armed && let Some(bar) = self.ui.get_mut::<StatusBar>(bar_id) {
            for (index, tip) in slots {
                if let Some(item) = bar.item_mut(index) {
                    item.pressable = true;
                    item.tooltip = crate::settings::keys_shown(tip);
                }
            }
            if let Some(item) = bar.item_mut(self.status_slots.cursor) {
                item.min_width = CARET_MIN_WIDTH;
            }
            self.ui.request_redraw();
        }

        let counts = (self.status.errors, self.status.warnings);
        // Another theme has other colors.
        let ink = self.ui.theme.ink_of(tone_of_problems(counts.0, counts.1));
        let shown = Some((counts.0, counts.1, ink));
        if self.shell_state.status.problems_shown != shown {
            self.shell_state.status.problems_shown = shown;
            let index = self.status_slots.diagnostics;
            if let Some(item) = self
                .ui
                .get_mut::<StatusBar>(bar_id)
                .and_then(|bar| bar.item_mut(index))
            {
                item.color = Some(ink);
            }
        }
        self.shell_sync_agents_items(bar_id);
        self.shell_sync_execution_item(bar_id);
        self.shell_sync_extra_status_items(bar_id);
        self.shell_sync_surface_item(bar_id);
        self.shell_sync_note_item(bar_id);
        self.shell_sync_scene_items(bar_id);
    }

    /// Puts the items for the chats of agents into a new status bar.
    pub(in crate::app) fn shell_add_agents_items(&mut self, bar: &mut StatusBar) {
        self.shell_state.status.agents = [CHAT_NEEDS_TIP, CHATS_WORK_TIP].map(|tip| bar.add_item("", false, true, tip));
        self.shell_state.status.agents_shown = None;
    }

    fn shell_sync_agents_items(&mut self, bar_id: WidgetId) {
        let now = self.agentic_count();
        // Another theme has other colors.
        let ink = self.ui.theme.ink_of(Tone::Warning);
        if self.shell_state.status.agents_shown.replace((now, ink)) == Some((now, ink)) {
            return;
        }
        let [needs, works] = now;
        let says = [if needs == 1 { "1 chat needs you".to_owned() } else { format!("{needs} chats need you") }, format!("{works} at work")];
        let items = self.shell_state.status.agents;
        if let Some(bar) = self.ui.get_mut::<StatusBar>(bar_id) {
            for ((index, count), text) in items.into_iter().zip(now).zip(says) {
                bar.set_text(index, if count == 0 { "" } else { &text });
            }
            if let Some(item) = bar.item_mut(items[0]) {
                item.color = Some(ink);
            }
        }
    }

    /// `None` while nothing is debugged.
    fn shell_execution(&self) -> Option<Execution> {
        let is_past = self.engine_viewing_past();
        let debug = &self.tools.debug;
        if debug.is_running() && debug.is_game() {
            // Its debugger knows neither of Pause nor, until the link is closed, that the game has ended.
            let game = self.engine_child_id().is_some();
            game.then(|| Execution::of_game(is_past, self.engine_is_paused()))
        } else if debug.is_running() {
            Some(Execution::Running)
        } else if !debug.is_stopped() {
            is_past.then_some(Execution::Past)
        } else if debug.is_rewound() {
            Some(Execution::Past)
        } else if debug.is_trapped() {
            Some(Execution::Fault)
        } else {
            Some(Execution::Paused)
        }
    }

    fn shell_sync_execution_item(&mut self, bar_id: WidgetId) {
        // Another theme has other colors.
        let shown = self.shell_execution().map(|state| (state, self.ui.theme.ink_of(state.says().1)));
        if self.shell_state.status.execution_shown == shown {
            return;
        }
        self.shell_state.status.execution_shown = shown;
        let index = self.status_slots.execution;
        if let Some(bar) = self.ui.get_mut::<StatusBar>(bar_id) {
            bar.set_text(index, shown.map_or("", |(state, _)| state.says().0));
            if let Some(item) = bar.item_mut(index) {
                item.color = shown.map(|(_, ink)| ink);
            }
        }
    }

    /// What is chosen in the scene and how many entities it has, while the Engine workspace is what one sees.
    fn shell_sync_scene_items(&mut self, bar_id: WidgetId) {
        let says = if self.engine_covers_workbench() { self.engine_says() } else { Default::default() };
        if says != self.shell_state.status.scene_shown
            && let Some(bar) = self.ui.get_mut::<StatusBar>(bar_id)
        {
            for (index, text) in self.status_slots.scene.into_iter().zip(&says) {
                bar.set_text(index, text);
            }
            self.shell_state.status.scene_shown = says;
        }
    }

    /// The item with the notes of extensions (`hex.title_note`). It takes the room the other items on the left leave, so
    /// the tooltip has all of it.
    fn shell_sync_note_item(&mut self, bar_id: WidgetId) {
        let mut note = std::mem::take(&mut self.shell_state.status.note_next);
        note.clear();
        self.extensions_write_notes(&mut note);
        if note != self.shell_state.status.note_shown
            && let Some(bar) = self.ui.get_mut::<StatusBar>(bar_id)
        {
            let index = *self.shell_state.status.note.get_or_insert_with(|| bar.add_item("", false, false, ""));
            bar.set_text(index, &note);
            if let Some(item) = bar.item_mut(index) {
                item.tooltip.clone_from(&note);
            }
            self.shell_state.status.note_shown.clone_from(&note);
        }
        self.shell_state.status.note_next = note;
    }

    /// The items that the shell adds to the bar, made once, and how the file is indented, written when it changes.
    fn shell_sync_extra_status_items(&mut self, bar_id: WidgetId) {
        if self.shell_state.status.bell.is_none()
            && let Some(bar) = self.ui.get_mut::<StatusBar>(bar_id)
        {
            let mode = |tip| bar.add_item("", true, true, tip);
            self.shell_state.status.modes = Some([COLUMNS_TIP, TAB_TIP].map(mode));
            self.shell_state.status.link = Some(bar.add_item("", true, true, ""));
            self.shell_state.status.predictions = Some(bar.add_item("", true, true, ""));
            self.shell_state.status.bell = Some(bar.add_item("", true, true, BELL_TIP));
        }
        let has_told = self.shell_has_history();
        if let Some(index) = self.shell_state.status.bell
            && has_told != self.shell_state.status.has_told
            && let Some(bar) = self.ui.get_mut::<StatusBar>(bar_id)
        {
            bar.set_text(index, if has_told { "$(bell)" } else { "" });
            self.shell_state.status.has_told = has_told;
        }
        self.shell_sync_module_status_items(bar_id);
        self.shell_sync_modes(bar_id);
        let index = self.status_slots.indent;
        // Nothing with no document open.
        let now = if self.status_shows_document_fields() {
            self.read_active_editor(|_, widget| {
                let indent = widget.document().indent();
                if indent.starts_with('\t') {
                    Indent::Tabs(widget.tab_size())
                } else {
                    Indent::Spaces(indent.len().max(1))
                }
            })
        } else {
            None
        }
        .unwrap_or(Indent::None);
        if self.shell_state.status.indent_shown != Some(now) {
            let text = match now {
                Indent::None => String::new(),
                Indent::Tabs(width) => format!("Tabs of {width}"),
                Indent::Spaces(width) => counted(width, "space"),
            };
            if let Some(bar) = self.ui.get_mut::<StatusBar>(bar_id) {
                bar.set_text(index, &text);
            }
            self.shell_state.status.indent_shown = Some(now);
        }
    }

    fn shell_sync_modes(&mut self, bar_id: WidgetId) {
        let config = self.editor.config();
        let on = [config.column_selection, config.tab_moves_focus];
        let on = on.map(|on| on && self.status_shows_document_fields());
        let status = &mut self.shell_state.status;
        if on != status.modes_shown
            && let Some(items) = status.modes
            && let Some(bar) = self.ui.get_mut::<StatusBar>(bar_id)
        {
            for ((index, on), name) in items.into_iter().zip(on).zip(["Column Selection", "Tab Moves Focus"]) {
                bar.set_text(index, if on { name } else { "" });
            }
            status.modes_shown = on;
        }
    }

    /// The Hex Link and edit prediction items: written when what they say changes, empty when the
    /// module has nothing to show.
    fn shell_sync_module_status_items(&mut self, bar_id: WidgetId) {
        let link = self
            .hex_link_status_item()
            .map(|i| (i.text.to_owned(), i.tooltip));
        let prediction = self
            .ai_edit_status_item()
            .filter(|_| self.status_shows_document_fields())
            .map(|i| (i.text, i.tooltip));
        let rows = [
            (self.shell_state.status.link, link, true),
            (self.shell_state.status.predictions, prediction, false),
        ];
        for (index, item, is_link) in rows {
            let Some(index) = index else { continue };
            let (text, tip) = item.unwrap_or_default();
            let shown = if is_link {
                &mut self.shell_state.status.link_shown
            } else {
                &mut self.shell_state.status.predictions_shown
            };
            if shown.as_deref() == Some(text.as_str()) {
                continue;
            }
            *shown = Some(text.clone());
            if let Some(bar) = self.ui.get_mut::<StatusBar>(bar_id) {
                bar.set_text(index, &text);
                if let Some(slot) = bar.item_mut(index) {
                    slot.tooltip = tip;
                }
            }
        }
    }

    /// Runs what a press of a status bar item does. Returns `true` when `widget` is the status
    /// bar (its action is consumed).
    ///
    /// **Called by** [`HexApp::shell_route_menu_action`], so `drain_ui_actions` needs no new hook.
    pub(super) fn shell_route_status_action(&mut self, widget: WidgetId, action: &Action) -> bool {
        if self.status_bar != Some(widget) {
            return false;
        }
        let Action::Selected(index) = action else {
            return true;
        };
        let slots = &self.status_slots;
        let status = &self.shell_state.status;
        let pressed = [
            (slots.indent, Pressed::Indent),
            (status.modes.map_or(usize::MAX, |modes| modes[0]), Pressed::Columns),
            (status.modes.map_or(usize::MAX, |modes| modes[1]), Pressed::TabMoves),
            (status.bell.unwrap_or(usize::MAX), Pressed::Bell),
            (status.link.unwrap_or(usize::MAX), Pressed::Link),
            (
                status.predictions.unwrap_or(usize::MAX),
                Pressed::Predictions,
            ),
            (slots.branch, Pressed::Branch),
            (slots.message, Pressed::Message),
            (slots.cursor, Pressed::Caret),
            (slots.language, Pressed::Language),
            (slots.encoding, Pressed::Encoding),
            (slots.diagnostics, Pressed::Problems),
            (slots.execution, Pressed::Execution),
            (status.agents[0], Pressed::ChatNeeds),
            (status.agents[1], Pressed::ChatsWork),
        ]
        .into_iter()
        .find_map(|(slot, pressed)| (slot == *index).then_some(pressed));
        if let Some(pressed) = pressed {
            self.shell_status_pressed(pressed);
        }
        true
    }

    fn shell_status_pressed(&mut self, pressed: Pressed) {
        match pressed {
            Pressed::Execution => self.queue.push(AppAction::RevealSidebarView(SidebarView::Tools)),
            Pressed::ChatNeeds => self.queue.push(AppAction::RunCommand("agentic.next_needing_me".to_owned())),
            Pressed::ChatsWork => self.queue.push(AppAction::RunCommand("agentic.chats".to_owned())),
            Pressed::Branch => self.queue.push(AppAction::RunCommand("vcs.switch_branch".to_owned())),
            Pressed::Message => {
                // An error that waited for the press is let go of.
                self.status.message_is_error = false;
                self.queue.push(AppAction::ShowBottomTab(BottomTab::Output));
            }
            Pressed::Caret => {
                if !self.editor.is_empty() {
                    self.queue.push(AppAction::OpenGoToLine);
                }
            }
            Pressed::Indent => self.queue.push(AppAction::OpenSettings),
            Pressed::Columns => self.queue.push(AppAction::RunCommand("view.toggle_column_selection".to_owned())),
            Pressed::TabMoves => self.queue.push(AppAction::RunCommand("view.toggle_tab_moves_focus".to_owned())),
            Pressed::Bell => self.shell_open_notification_history(),
            Pressed::Language => {
                if self
                    .tools_status_language_item()
                    .is_some_and(|item| item.set_up.is_some())
                {
                    self.tools_open_server_setup();
                } else {
                    self.shell_open_language_picker();
                }
            }
            Pressed::Link => self
                .queue
                .push(AppAction::RunCommand("link.open".to_owned())),
            Pressed::Predictions => self
                .queue
                .push(AppAction::RunCommand("ai.toggle_predictions".to_owned())),
            Pressed::Encoding => self.shell_open_encoding_picker(),
            Pressed::Problems => {
                let showing = self.bottom_visible && self.bottom_tab == BottomTab::Problems;
                self.queue.push(if showing {
                    AppAction::ToggleBottomPanel
                } else {
                    AppAction::ShowBottomTab(BottomTab::Problems)
                });
            }
        }
    }

    /// Whether the language/encoding picker overlay is open.
    pub(super) fn shell_picker_open(&self) -> bool {
        self.shell_state.status.picker.is_open()
    }

    /// Closes the picker overlay (restores the previously focused widget).
    pub(super) fn shell_close_picker(&mut self) {
        self.shell_state.status.picker.close(&mut self.ui);
    }

    /// Routes an action emitted by the picker overlay. Returns `true` when `widget` is the picker.
    pub(super) fn shell_route_picker_action(&mut self, widget: WidgetId, action: &Action) -> bool {
        if self.shell_state.status.picker.widget_id() != Some(widget) {
            return false;
        }
        if let Some(PaletteOutcome::Executed { action, .. }) = self
            .shell_state
            .status
            .picker
            .handle_ui_action(&mut self.ui, widget, action)
        {
            self.queue.push(action);
        }
        true
    }

    /// Select Language Mode (C# `DawnScene.ChangeLanguageMode`): Auto Detect first, then every
    /// language there is, the one the file has marked.
    pub(super) fn shell_open_language_picker(&mut self) {
        let (languages, current, overridden, label) = self.with_editor(|ed| {
            let tab = ed.active_tab();
            (
                ed.available_languages(),
                ed.active_language_id(),
                tab.and_then(|t| t.language_override().map(str::to_owned)),
                ed.active_language_label(),
            )
        });
        self.mount_active_editor();
        if self.editor.is_empty() {
            return;
        }
        let run = |id: String| AppAction::RunCommand(id);
        let mark = |text: String, on: bool| {
            if on {
                format!("{text}  (current)")
            } else {
                text
            }
        };
        let mut rows = vec![PaletteCommand::new(
            "language.auto",
            format!("Auto Detect ({label})"),
            run("language.auto".to_owned()),
        )];
        rows[0].icon = "wand".to_owned();
        let mut languages = languages;
        languages.sort_by_key(|language| language.name.to_lowercase());
        for language in languages {
            let id = format!("language.set:{}", language.id);
            let on = overridden.is_none() && current == language.id
                || overridden.as_deref() == Some(language.id.as_str());
            let mut row = PaletteCommand::new(
                id.clone(),
                mark(format!("{} ({})", language.name, language.id), on),
                run(id),
            );
            row.icon = "symbol-misc".to_owned();
            rows.push(row);
        }
        self.shell_open_picker_rows(
            "Select Language Mode",
            "Select a language for this file",
            rows,
        );
    }

    /// Line endings and encoding in one list: the swap first (a press of the C# item does that),
    /// then the two lists of encodings.
    pub(in crate::app) fn shell_open_encoding_picker(&mut self) {
        let (ending, encoding) =
            self.with_editor(|ed| (ed.active_line_ending(), ed.active_encoding()));
        self.mount_active_editor();
        let (Some(ending), Some(encoding)) = (ending, encoding) else {
            return;
        };
        let other = match ending {
            LineEnding::Lf => LineEnding::CrLf,
            LineEnding::CrLf => LineEnding::Lf,
        };
        let mut rows = Vec::new();
        let mut row = PaletteCommand::new(
            "line_ending.swap",
            format!(
                "Swap Line Endings: {} to {}",
                line_ending_label(ending),
                line_ending_label(other)
            ),
            AppAction::RunCommand("line_ending.swap".to_owned()),
        );
        row.icon = "arrow-swap".to_owned();
        rows.push(row);
        for (id, text) in [("encoding.reopen", "Reopen with Encoding..."), ("encoding.save", "Save with Encoding...")] {
            let mut row = PaletteCommand::new(id, text, AppAction::RunCommand(id.to_owned()));
            row.icon = "file-binary".to_owned();
            row.detail = encoding.label().to_owned();
            rows.push(row);
        }
        self.shell_open_picker_rows("Line Endings and Encoding", "Pick one", rows);
    }

    /// The encodings, to read the file again in one of them or to save it in one from now on.
    fn shell_pick_encoding(&mut self, reopen: bool) {
        // A text that was read in the wrong encoding can't be saved. Undo brings back what was typed into it.
        let now = self.with_editor(|ed| ed.active_tab().map(|tab| (tab.encoding(), tab.is_dirty() && !tab.bytes_lost())));
        self.mount_active_editor();
        let Some((now, unsaved)) = now else { return };
        if reopen && unsaved {
            self.set_status("Save the file first. What isn't saved would be lost when it is read again.", true);
            return;
        }
        let old = legacy::all().map(TextEncoding::Legacy);
        // One that begins with a mark for its encoding is always read in that one.
        let unicode = TextEncoding::ALL.into_iter().filter(|encoding| !reopen || !encoding.has_bom());
        let row = |encoding: TextEncoding| {
            let id = format!("encoding.{}:{}", if reopen { "open" } else { "set" }, encoding.label());
            let mut row = PaletteCommand::new(id.clone(), encoding.label(), AppAction::RunCommand(id));
            row.icon = "file-binary".to_owned();
            if encoding == now {
                row.detail = "current".to_owned();
            }
            row
        };
        let rows = unicode.chain(old).map(row).collect();
        let title = if reopen { "Reopen with Encoding" } else { "Save with Encoding" };
        self.shell_open_picker_rows(title, "Pick an encoding", rows);
    }

    /// Opens the picker overlay on `rows` (a pick is queued as the row's action).
    pub(super) fn shell_open_picker_rows(
        &mut self,
        title: &str,
        placeholder: &str,
        rows: Vec<PaletteCommand>,
    ) {
        self.shell_close_command_palette();
        self.nav_close_picker();
        self.shell_state.menus.dismiss(&mut self.ui);
        let ctx = self.shell_palette_context();
        let top = self.shell_frame_insets().top + super::PALETTE_GAP;
        let picker = &mut self.shell_state.status.picker;
        picker.set_title(title);
        // The lower edge names the list.
        picker.set_hint(title);
        picker.set_only_given_rows();
        picker.set_placeholder(placeholder);
        picker.set_top_offset(top);
        picker.set_inline_calc(false);
        picker.clear_dynamic();
        picker.set_source_commands(crate::palette::CommandSource::Custom, rows);
        let widget = picker.open(&mut self.ui, &ctx);
        self.ui.set_z(widget, crate::app::navigation::PICKER_Z);
    }

    /// Runs the picker rows and the status bar's own commands: `language.auto`,
    /// `language.set:<id>`, `line_ending.swap`, `encoding.reopen`, `encoding.save`, `encoding.open:<label>`,
    /// `encoding.set:<label>`. Returns `false` for any other id.
    pub(super) fn shell_run_status_command(&mut self, command: &str) -> bool {
        if command == "language.auto" {
            self.shell_set_language(None);
            return true;
        }
        if let Some(id) = command.strip_prefix("language.set:") {
            self.shell_set_language(Some(id));
            return true;
        }
        if command == "line_ending.swap" {
            self.shell_swap_line_endings();
            return true;
        }
        if command == "encoding.reopen" || command == "encoding.save" {
            self.shell_pick_encoding(command == "encoding.reopen");
            return true;
        }
        if let Some(label) = command.strip_prefix("encoding.open:") {
            self.shell_reopen_as(label);
            return true;
        }
        if let Some(label) = command.strip_prefix("encoding.set:") {
            self.shell_set_encoding(label);
            return true;
        }
        false
    }

    fn shell_set_language(&mut self, id: Option<&str>) {
        let (done, label) = self.with_editor(|ed| {
            let done = ed.set_active_language_id(id);
            (done, ed.active_language_label())
        });
        self.mount_active_editor();
        self.tabs_dirty = true;
        if done {
            self.set_status(format!("Language mode: {label}"), false);
        } else {
            self.set_status("This file's language cannot be changed.", true);
        }
    }

    /// Swaps LF and CRLF for the file from its next save on (C# `SwapLineEndings`).
    fn shell_swap_line_endings(&mut self) {
        let swapped = self.with_editor(|ed| {
            let now = ed.active_line_ending()?;
            let next = match now {
                LineEnding::Lf => LineEnding::CrLf,
                LineEnding::CrLf => LineEnding::Lf,
            };
            let name = ed
                .active_tab()
                .map(|t| t.name().to_owned())
                .unwrap_or_default();
            ed.set_active_line_ending(next).then_some((name, next))
        });
        self.mount_active_editor();
        self.tabs_dirty = true;
        if let Some((name, next)) = swapped {
            let ending = match next {
                LineEnding::Lf => "\\n (LF)",
                LineEnding::CrLf => "\\r\\n (CRLF)",
            };
            self.set_status(
                format!("{name} is saved with its lines ended {ending} from now on, save it to keep that"),
                false,
            );
        }
    }

    fn shell_reopen_as(&mut self, label: &str) {
        let Some(encoding) = TextEncoding::from_label(label) else {
            return;
        };
        let read = self.with_editor(|ed| {
            let name = ed.active_tab().map(|tab| tab.name().to_owned()).unwrap_or_default();
            (name, ed.reopen_active_as(encoding))
        });
        self.mount_active_editor();
        self.tabs_dirty = true;
        let (text, is_error) = match read {
            (name, Ok(true)) => (format!("{name} is read as {}", encoding.label()), false),
            (name, Ok(false)) => {
                (format!("Not all of {name} can be read as {}, so it can't be saved like this", encoding.label()), true)
            }
            (name, Err(error)) => (format!("Could not read {name} again: {error}"), true),
        };
        self.set_status(text, is_error);
    }

    fn shell_set_encoding(&mut self, label: &str) {
        let Some(encoding) = TextEncoding::from_label(label) else {
            return;
        };
        let done = self.with_editor(|ed| ed.set_active_encoding(encoding));
        self.mount_active_editor();
        self.tabs_dirty = true;
        if done {
            self.set_status(
                format!(
                    "Saved as {} from now on, save the file to keep that",
                    encoding.label()
                ),
                false,
            );
        }
    }
}

/// What the surface in front of the user says about itself on the status bar (C#
/// `DawnScene.StatusBar.cs` `UpdateSurfaceItems`): the selection and zoom of code, the format and
/// size of a picture, the pointer and zoom of the designer.
#[derive(Debug, Clone, PartialEq, Default)]
pub(in crate::app) enum SurfaceStatus {
    /// Nothing worth saying (the welcome page, a table).
    #[default]
    None,
    /// Code: how many characters are selected (0 for none) and the code zoom in percent.
    Code {
        selection_chars: usize,
        zoom_percent: u32,
    },
}

impl SurfaceStatus {
    /// The text of the surface item; empty when there is nothing to say.
    #[must_use]
    pub(in crate::app) fn text(&self) -> String {
        match self {
            Self::None => String::new(),
            Self::Code {
                selection_chars,
                zoom_percent,
            } => {
                let mut parts = Vec::new();
                if *selection_chars > 0 {
                    let noun = if *selection_chars == 1 {
                        "char"
                    } else {
                        "chars"
                    };
                    parts.push(format!("{selection_chars} {noun} selected"));
                }
                if *zoom_percent != 100 {
                    parts.push(format!("Zoom {zoom_percent}%"));
                }
                parts.join("  ·  ")
            }
        }
    }

    /// The tooltip of the item.
    const fn tip(&self) -> &'static str {
        match self {
            Self::None => "",
            Self::Code { .. } => "The selection and the zoom of the code",
        }
    }
}

impl HexApp {
    /// Sets what the surface item of the status bar says. Call it when the active tab, the
    /// selection, a zoom or the designer pointer changes; it writes only when the text changed.
    #[allow(dead_code)] // for `app.rs`, where the surface state is known
    pub(in crate::app) fn shell_set_surface_status(&mut self, status: SurfaceStatus) {
        self.shell_state.status.surface = status;
    }

    /// Writes the surface item, made once with the other extra items.
    fn shell_sync_surface_item(&mut self, bar_id: WidgetId) {
        if self.shell_state.status.surface_item.is_none()
            && let Some(bar) = self.ui.get_mut::<StatusBar>(bar_id)
        {
            self.shell_state.status.surface_item = Some(bar.add_item("", true, false, ""));
        }
        let Some(index) = self.shell_state.status.surface_item else {
            return;
        };
        if self.shell_state.status.surface_shown.as_ref() == Some(&self.shell_state.status.surface)
        {
            return;
        }
        let text = self.shell_state.status.surface.text();
        let tip = self.shell_state.status.surface.tip();
        if let Some(bar) = self.ui.get_mut::<StatusBar>(bar_id) {
            bar.set_text(index, &text);
            if let Some(item) = bar.item_mut(index) {
                item.tooltip = tip.to_owned();
            }
        }
        self.shell_state.status.surface_shown = Some(self.shell_state.status.surface.clone());
    }
}

#[cfg(test)]
mod surface_tests {
    use super::SurfaceStatus;

    #[test]
    fn code_says_selection_and_zoom() {
        let status = SurfaceStatus::Code {
            selection_chars: 12,
            zoom_percent: 120,
        };
        assert_eq!(status.text(), "12 chars selected  ·  Zoom 120%");
        let quiet = SurfaceStatus::Code {
            selection_chars: 0,
            zoom_percent: 100,
        };
        assert_eq!(quiet.text(), "");
    }

}

#[cfg(test)]
mod indent_tests {
    use std::fs;

    use crate::app::shortcut_tests::{app, with_a_file};

    use super::*;

    /// It read the text of the tab, which is empty while the editor has it, so every file was said to have four.
    #[test]
    fn the_status_bar_says_how_the_file_on_screen_is_indented() {
        let (mut window, folder) = with_a_file("indent");
        for (name, text, said) in [
            ("two.ts", "function a() {\n  if (b) {\n    c();\n  }\n}\n", "2 spaces"),
            ("tabs.go", "func a() {\n\tif b {\n\t\tc()\n\t}\n}\n", "Tabs of 4"),
            ("four.rs", "fn a() {\n    if b {\n        c();\n    }\n}\n", "4 spaces"),
        ] {
            let file = folder.join("project").join(name);
            fs::write(&file, text).expect("a file");
            app(&mut window).open_file_at(file, None, None);
            for _ in 0..5 {
                window.frame();
                let app = app(&mut window);
                let bar = app.status_bar.expect("a status bar");
                let at = app.status_slots.indent;
                let bar = app.ui.get::<StatusBar>(bar).expect("a status bar");
                assert_eq!(bar.text(at), said, "{name}");
            }
        }
        drop(window);
        let _ = fs::remove_dir_all(folder);
    }
}

#[cfg(test)]
mod encoding_tests {
    use std::fs;
    use std::path::PathBuf;

    use crate::app::shortcut_tests::{app, with_a_file};
    use crate::app::typing_tests::Window;

    use horizon_input::Key;

    use super::*;

    /// `Größe`, `Tür` and a line without umlauts.
    const WESTERN: &[u8] = b"// die Gr\xf6\xdfe der T\xfcr\r\nint x;\r\n";

    fn open(name: &str, bytes: &[u8]) -> (Window, PathBuf, PathBuf) {
        let (mut window, folder) = with_a_file(name);
        let file = folder.join("project/old.c");
        fs::write(&file, bytes).expect("a file");
        app(&mut window).open_file_at(file.clone(), Some(0), Some(0));
        window.frame();
        (window, folder, file)
    }

    fn run(window: &mut Window, id: &str) -> (String, bool) {
        assert!(app(window).shell_run_status_command(id), "{id}");
        window.frame();
        let status = app(window).status_info();
        (status.message.clone(), status.message_is_error)
    }

    fn save(window: &mut Window) {
        app(window).dispatch(AppAction::SaveActive);
        app(window).editor.finish_saves();
        window.frame();
    }

    fn shown(window: &mut Window) -> (String, &'static str) {
        let app = app(window);
        let shown = app.with_editor(|ed| {
            let tab = ed.active_tab().expect("a tab");
            (tab.document().text().to_string(), tab.encoding().label())
        });
        app.mount_active_editor();
        shown
    }

    #[test]
    fn a_file_from_before_unicode_is_opened_and_saved_in_its_encoding() {
        let (mut window, folder, file) = open("old-encoding", WESTERN);
        let text = "// die Gr\u{f6}\u{df}e der T\u{fc}r\nint x;\n";
        assert_eq!(shown(&mut window), (text.to_owned(), "Western (Windows 1252)"));
        window.types("/\u{e4}");
        save(&mut window);
        assert_eq!(fs::read(&file).unwrap(), [b"/\xe4", WESTERN].concat());

        // A character that isn't in it is named and nothing is written.
        window.types("\u{2192}");
        save(&mut window);
        assert_eq!(fs::read(&file).unwrap(), [b"/\xe4", WESTERN].concat());
        let said = app(&mut window).status_info().message.clone();
        assert!(said.contains('\u{2192}') && said.contains("Western (Windows 1252)"), "{said}");

        // As UTF-8 it goes.
        run(&mut window, "encoding.set:UTF-8");
        save(&mut window);
        assert_eq!(fs::read_to_string(&file).unwrap(), format!("/\u{e4}\u{2192}{}", text.replace('\n', "\r\n")));
        drop(window);
        let _ = fs::remove_dir_all(folder);
    }

    #[test]
    fn a_file_is_read_again_in_the_encoding_that_is_picked() {
        let (mut window, folder, file) = open("pick-encoding", WESTERN);
        run(&mut window, "encoding.reopen");
        let rows = app(&mut window).shell_state.status.picker.all_commands();
        assert!(rows.iter().any(|row| row.label == "Cyrillic (KOI8-R)") && !rows.iter().any(|row| row.label == "UTF-16 LE"), "{rows:?}");
        let others: Vec<_> = rows.iter().filter(|row| !row.id.starts_with("encoding.open:")).map(|row| &row.label).collect();
        assert!(others.is_empty(), "nothing else is in the list of encodings: {others:?}");
        let current: Vec<_> = rows.iter().filter(|row| row.detail == "current").map(|row| row.label.as_str()).collect();
        assert_eq!(current, ["Western (Windows 1252)"]);
        window.types("windows 1251");
        window.key(Key::Enter, None);
        window.frame();
        assert_eq!(shown(&mut window), ("// die Gr\u{446}\u{42f}e der T\u{44c}r\nint x;\n".to_owned(), "Cyrillic (Windows 1251)"));
        window.types("x");
        save(&mut window);
        assert_eq!(fs::read(&file).unwrap(), [b"x", WESTERN].concat());

        // What isn't saved would be lost.
        window.types("y");
        let (said, failed) = run(&mut window, "encoding.reopen");
        assert!(failed && said.starts_with("Save the file first."), "{said}");
        save(&mut window);

        // Bytes that are nothing in it can't be written back.
        let (said, failed) = run(&mut window, "encoding.open:UTF-8");
        assert!(failed && said.starts_with("Not all of old.c can be read as UTF-8"), "{said}");
        window.types("z");
        save(&mut window);
        assert_eq!(fs::read(&file).unwrap(), [b"xy", WESTERN].concat());
        run(&mut window, "encoding.reopen");
        assert!(app(&mut window).shell_state.status.picker.is_open(), "it can't be saved first");
        window.key(Key::Escape, None);
        let (said, failed) = run(&mut window, "encoding.open:Western (Windows 1252)");
        assert!(!failed, "{said}");
        assert!(shown(&mut window).0.starts_with("xy// die Gr\u{f6}"));
        drop(window);
        let _ = fs::remove_dir_all(folder);
    }
}
