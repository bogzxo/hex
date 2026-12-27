//! The list overlay the workflows share (C# `ChooseFrom`): a title, rows, a filter box, Enter on a
//! row. It is the same `CommandPalette` widget Go to File uses, with rows of its own.

use horizon::layout::Style;
use horizon::prelude::*;
use horizon::ui::commands::Choice;
use horizon::ui::menus::CommandPalette;
use horizon::ui::{Action, WidgetId};

use super::super::HexApp;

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

impl HexApp {
    /// Opens the overlay with `rows`; each row is its `Choice` (the id is replaced) and what
    /// choosing it does.
    pub(in crate::app) fn dawn_pick(&mut self, title: &str, rows: Vec<(Choice, DawnPick)>) {
        if rows.is_empty() {
            return;
        }
        self.dawn_close_picker(false);
        self.nav_close_picker();
        self.shell_close_command_palette();

        let mut choices = Vec::with_capacity(rows.len());
        let mut targets = Vec::with_capacity(rows.len());
        for (i, (mut choice, target)) in rows.into_iter().enumerate() {
            choice.id = format!("dawn:{i}");
            choices.push(choice);
            targets.push(target);
        }

        let screen = self.ui.viewport();
        let size = vec2(
            620.0_f32.min(screen.width.max(320.0_f32)),
            // Ten rows below the field, or fewer: the list is never taller than what it has to show.
            (56.0_f32 + 36.0 * 10.0).min(screen.height.max(200.0_f32)),
        );
        let previous_focus = self.ui.focused();
        let top = self.shell_frame_insets().top + 12.0;
        let mut palette = CommandPalette::new(choices);
        palette.set_placeholder(title);
        let widget = self.ui.add(palette);
        self.ui.set_style(
            widget,
            Style {
                anchor: Origin::Top,
                pivot: Some(Origin::Top),
                position: vec2(0.0, top),
                size,
                ..Default::default()
            },
        );
        let z = self.popup_next_z();
        self.ui.set_z(widget, z);
        self.ui.set_modal(widget, true);
        self.ui.set_keyboard_focus(Some(widget));
        self.dawn_state.picker.open = Some(Open {
            widget,
            previous_focus,
            targets,
        });
    }

    /// What the empty field of the open list says.
    #[cfg(test)]
    pub(in crate::app) fn dawn_picker_placeholder(&self) -> &str {
        let open = self.dawn_state.picker.open.as_ref().expect("a list");
        self.ui.get::<CommandPalette>(open.widget).expect("a list").placeholder()
    }

    /// The rows of the open list, with its headings.
    #[cfg(test)]
    pub(in crate::app) fn dawn_picker_rows(&self) -> Vec<String> {
        let open = self.dawn_state.picker.open.as_ref().expect("a list");
        let list = self.ui.get::<CommandPalette>(open.widget).expect("a list");
        list.shown().map(|row| row.text.clone()).collect()
    }

    /// Closes the overlay and gives the keyboard back to what had it.
    pub(in crate::app) fn dawn_close_picker(&mut self, restore_focus: bool) {
        let Some(open) = self.dawn_state.picker.open.take() else {
            return;
        };
        self.ui.dismiss(open.widget);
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
                let target = id
                    .strip_prefix("dawn:")
                    .and_then(|n| n.parse::<usize>().ok())
                    .and_then(|i| open.targets.get(i).cloned());
                self.dawn_close_picker(true);
                if let Some(target) = target {
                    self.dawn_picked(target);
                }
            }
            Action::Custom(name) if name == "close" || name == "dismiss" => {
                self.dawn_close_picker(true);
            }
            _ => {}
        }
        true
    }

    /// Carries out the row that was chosen.
    fn dawn_picked(&mut self, target: DawnPick) {
        match target {
            DawnPick::OpenFile(path) => self.queue.push(crate::bridge::AppAction::OpenFile(path)),
            DawnPick::OpenFolder(path) => self.queue.push(crate::bridge::AppAction::OpenFolder(path)),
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
            DawnPick::Run(command) => self.queue.push(crate::bridge::AppAction::RunCommand(command)),
            DawnPick::Nothing => {}
        }
    }
}
