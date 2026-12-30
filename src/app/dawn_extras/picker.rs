//! A list to choose one of a few things from, such as a branch, a language or a theme. It is the card of the list for everything
//! (`navigation/list.rs`) with rows of its own, which it looks through by itself.

use horizon::ui::commands::Choice;
use horizon::ui::palette::CommandPalette;
use horizon::ui::{Action, WidgetId};

use super::super::HexApp;
use crate::app::navigation::list_place;
use crate::bridge::AppAction;
use crate::palette::{PaletteCommand, is_previewable};

/// What choosing a row does.
#[derive(Debug, Clone)]
pub(in crate::app) enum DawnPick {
    /// Open a file (a scratchpad of the list).
    OpenFile(std::path::PathBuf),
    OpenFolder(std::path::PathBuf),
    /// Make a scratchpad with this extension (`.rs`).
    NewScratch(String),
    /// A bookmark of the list, by index.
    Bookmark(usize),
    /// A clipboard history entry, by index: paste it.
    ClipPaste(usize),
    /// A clipboard history entry, by index: pin or unpin it.
    ClipPin(usize),
    /// A local history snapshot (its file): compare it with the buffer.
    HistoryCompare(std::path::PathBuf),
    /// A local history snapshot (its file): put it in the buffer.
    HistoryRestore(std::path::PathBuf),
    /// A language mode, `None` for the one the file name says.
    Language(Option<String>),
    /// A saved macro, by index: replay it.
    Macro(usize),
    /// A row of the menu an extension asked for.
    Extension(usize),
    /// A repository or a folder with hooks that isn't trusted any more.
    StopTrusting(crate::vcs::trust::About, String),
    /// A branch or a tag, and what picking it does with it.
    Git(crate::vcs::SourceControlAction),
    /// An open file the one on screen is compared with, `None` for one of the disk.
    Compare(Option<crate::editor::TabId>),
    /// A snippet that is written at the caret.
    Snippet(String),
    /// A command of Hex.
    Run(String),
    /// Anything else that Hex can do.
    Do(AppAction),
    /// The heading of a group, or a row that only says something.
    Nothing,
}

/// The open overlay: its widget, what had the keyboard before, and what each row does.
#[derive(Default)]
pub(super) struct PickerState {
    open: Option<Open>,
}

struct Open {
    widget: WidgetId,
    previous_focus: Option<WidgetId>,
    targets: Vec<DawnPick>,
}

impl PickerState {
    pub(super) fn is_open(&self) -> bool {
        self.open.is_some()
    }

    pub(super) fn widget(&self) -> Option<WidgetId> {
        self.open.as_ref().map(|open| open.widget)
    }
}

fn row_id(at: usize) -> String {
    format!("row:{at}")
}

fn row_at(id: &str) -> Option<usize> {
    id.strip_prefix("row:")?.parse().ok()
}

/// What a row says that stands for how it is now. It is the chosen one when the list opens.
pub(in crate::app) const CURRENT: &str = "current";

impl HexApp {
    /// Opens the list with `hint` in its empty line. Each row is its `Choice`, whose id is replaced, and what choosing it does.
    pub(in crate::app) fn dawn_pick(&mut self, hint: &str, rows: Vec<(Choice, DawnPick)>) {
        if rows.is_empty() {
            return;
        }
        self.nav_close_picker();
        self.dawn_close_picker(true);
        self.shell_close_menus();

        let is_current = |(choice, _): &(Choice, DawnPick)| [&choice.quiet, &choice.detail].iter().any(|words| *words == CURRENT);
        let current = rows.iter().position(is_current).map(row_id);
        let (mut choices, targets): (Vec<_>, Vec<_>) = rows.into_iter().unzip();
        for (at, choice) in choices.iter_mut().enumerate() {
            choice.id = row_id(at);
        }

        let mut list = CommandPalette::new(choices);
        list.set_hint(hint);
        list.set_answers(false);
        if let Some(at) = current.and_then(|id| list.rows().iter().position(|row| row.id == id)) {
            list.choose(at);
        }
        let place = list_place(self.shell_frame_insets().top, self.ui.viewport());
        let z = self.popup_next_z();
        let previous_focus = self.ui.focused();
        let widget = self.ui.add(list);
        self.ui.set_style(widget, place);
        self.ui.set_z(widget, z);
        self.ui.set_modal(widget, true);
        self.ui.set_keyboard_focus(Some(widget));
        self.dawn_state.picker.open = Some(Open { widget, previous_focus, targets });
    }

    /// Opens the list with rows that are commands.
    pub(in crate::app) fn dawn_pick_command(&mut self, hint: &str, rows: Vec<PaletteCommand>) {
        let row = |command: PaletteCommand| (command.to_choice(), DawnPick::Do(command.action));
        self.dawn_pick(hint, rows.into_iter().map(row).collect());
    }

    /// The card of the open list.
    #[cfg(test)]
    pub(in crate::app) fn dawn_picker(&self) -> &CommandPalette {
        let open = self.dawn_state.picker.open.as_ref().expect("a list");
        self.ui.get::<CommandPalette>(open.widget).expect("a list")
    }

    /// The rows of the open list, with its headings.
    #[cfg(test)]
    pub(in crate::app) fn dawn_picker_rows(&self) -> Vec<String> {
        self.dawn_picker().rows().iter().map(|row| row.name.clone()).collect()
    }

    /// Closes the overlay and gives the keyboard back to what had it.
    pub(in crate::app) fn dawn_close_picker(&mut self, restore_focus: bool) {
        self.agentic_close_models(restore_focus);
        self.databases_close(restore_focus);
        let Some(open) = self.dawn_state.picker.open.take() else {
            return;
        };
        self.ui.dismiss(open.widget);
        self.preferences_preview_end();
        if restore_focus {
            self.ui.set_keyboard_focus(open.previous_focus);
        }
    }

    /// The overlay's actions. `true` when `widget` is the overlay.
    pub(super) fn dawn_picker_action(&mut self, widget: WidgetId, action: &Action) -> bool {
        let Some(open) = self.dawn_state.picker.open.as_ref() else {
            return false;
        };
        if open.widget != widget {
            return false;
        }
        match action {
            Action::Submitted(id) => {
                let target = row_at(id).and_then(|at| open.targets.get(at).cloned());
                self.dawn_close_picker(true);
                if let Some(target) = target {
                    self.dawn_picked(target);
                }
            }
            // Somebody went to the row, so it shows what it would do if that can be taken back.
            Action::Selected(_) => {
                let list = self.ui.get::<CommandPalette>(widget);
                let at = list.and_then(CommandPalette::chosen).and_then(|row| row_at(&row.id));
                match at.and_then(|at| open.targets.get(at)) {
                    Some(DawnPick::Do(AppAction::RunCommand(id))) if is_previewable(id) => self.preferences_preview(id.clone()),
                    _ => self.preferences_preview_end(),
                }
            }
            Action::Changed => self.preferences_preview_end(),
            Action::Custom(name) if name == "dismiss" => {
                self.dawn_close_picker(true);
            }
            _ => {}
        }
        true
    }

    /// Carries out the row that was chosen.
    fn dawn_picked(&mut self, target: DawnPick) {
        match target {
            DawnPick::OpenFile(path) => self.queue.push(AppAction::OpenFile(path)),
            DawnPick::OpenFolder(path) => self.queue.push(AppAction::OpenFolder(path)),
            DawnPick::NewScratch(extension) => self.dawn_new_scratchpad(&extension),
            DawnPick::Bookmark(i) => self.dawn_bookmark_go(i),
            DawnPick::ClipPaste(i) => self.dawn_clipboard_paste(i),
            DawnPick::ClipPin(i) => self.dawn_clipboard_pin(i),
            DawnPick::HistoryCompare(snapshot) => self.dawn_history_compare(&snapshot),
            DawnPick::HistoryRestore(snapshot) => self.dawn_history_restore(&snapshot),
            DawnPick::Language(id) => {
                let changed = self.with_editor(|ed| ed.set_active_language_id(id.as_deref()));
                self.mount_active_editor();
                self.tabs_dirty = true;
                if changed {
                    let label = self.with_editor(|ed| ed.active_language_label());
                    self.mount_active_editor();
                    self.set_status(format!("Language mode: {label}"), false);
                }
            }
            DawnPick::Macro(i) => self.dawn_macro_replay_saved(i),
            DawnPick::Extension(at) => self.extension_picked(at),
            DawnPick::StopTrusting(about, place) => self.vcs_stop_trusting(about, &place),
            DawnPick::Git(action) => self.vcs_do(action),
            DawnPick::Compare(other) => self.compare_with_tab(other),
            DawnPick::Snippet(body) => self.snippets_insert(&body),
            DawnPick::Run(command) => self.queue.push(AppAction::RunCommand(command)),
            DawnPick::Do(action) => self.queue.push(action),
            DawnPick::Nothing => {}
        }
    }
}
