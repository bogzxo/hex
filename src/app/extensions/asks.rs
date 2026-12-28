//! What extensions ask of the window: to change a text, to go somewhere, to choose from a list, and for a word.

use std::collections::VecDeque;
use std::path::Path;

use horizon::glam::vec2;
use horizon::layout::Style;
use horizon::prelude::*;
use horizon::ui::commands::Choice;
use horizon::ui::controls::TextBox;
use horizon::ui::dialogs::{Dialog, DialogChoice, DialogMode};
use horizon::ui::look::Icon;
use horizon::ui::palette::CommandPalette;
use horizon::ui::{Action, WidgetId};
use horizon_text::TextEdit;

use super::super::HexApp;
use super::super::dawn_extras::DawnPick;
use super::{advance_position_by_chars, ext_pos_to_text};
use crate::editor::{Editor, TabId};
use crate::extensions::{Answer, Ask, Asked, Waits};

const CANCEL: &str = "Cancel";
/// Stands after the name of an extension wherever one asks, so that nobody takes it for a question of Hex.
const AN_EXTENSION: &str = "an extension";
const BOX: Vec2 = vec2(420.0, 34.0);

/// The menus and questions of extensions, one on the screen at a time.
#[derive(Default)]
pub(in crate::app) struct Dialogs {
    waiting: VecDeque<Asked>,
    shown: Option<Shown>,
}

struct Shown {
    asked: Asked,
    waits: Waits,
    widget: WidgetId,
    /// The box of a question, and what had the keyboard before it. A menu has none.
    input: Option<(WidgetId, Option<WidgetId>)>,
}

impl HexApp {
    /// Carries out what the extensions asked for since the last time.
    pub(in crate::app) fn extension_asks(&mut self) {
        // Everything that is changed in one text here is taken back in one step.
        let mut texts: Vec<TabId> = Vec::new();
        for asked in self.extensions.take_asked() {
            match &asked.ask {
                Ask::Menu { .. } | Ask::Prompt { .. } => self.extensions_state.dialogs.waiting.push_back(asked),
                Ask::Open(path) => {
                    let path = path.clone();
                    self.open_file_at(path, None, None);
                }
                ask => {
                    let done = self.with_editor(|editor| change(editor, ask, &mut texts));
                    if let Err(why) = done {
                        self.set_status(format!("{}: {why}", asked.extension_name), true);
                    }
                }
            }
        }
        if !texts.is_empty() {
            self.with_editor(|editor| {
                for id in texts {
                    if let Some(tab) = editor.tab_by_id_mut(id) {
                        tab.document_mut().end_undo_group();
                    }
                }
            });
            self.tabs_dirty = true;
        }
    }

    /// Notices a menu that was closed, and shows the next menu or question.
    pub(in crate::app) fn extension_dialogs_go_on(&mut self) {
        let picker = self.dawn_picker_widget();
        let extensions = &self.extensions;
        let is_gone = |shown: &mut Shown| match shown.input {
            None => picker != Some(shown.widget),
            Some(_) => !extensions.still_asks(&shown.asked),
        };
        if let Some(shown) = self.extensions_state.dialogs.shown.take_if(is_gone) {
            self.extension_dialog_close(&shown);
            let nothing = if shown.input.is_some() { Answer::Typed(None) } else { Answer::Picked(None) };
            self.extension_answer(&shown.asked, shown.waits, nothing);
        }
        while self.extensions_state.dialogs.shown.is_none() && !self.dawn_picker_open() && self.palette.is_none() {
            let Some(asked) = self.extensions_state.dialogs.waiting.pop_front() else { return };
            if self.extensions.still_asks(&asked) {
                self.extension_dialog_show(asked);
            }
        }
    }

    fn extension_dialog_show(&mut self, asked: Asked) {
        match asked.ask.clone() {
            Ask::Menu { waits, choices } => {
                let rows = choices.into_iter().enumerate().map(|(at, (name, about))| {
                    let mut choice = Choice::new("", name);
                    choice.quiet = about;
                    (choice, DawnPick::Extension(at))
                });
                self.dawn_pick(&asked.extension_name, rows.collect());
                match self.dawn_picker_widget() {
                    Some(widget) => {
                        if let Some(list) = self.ui.get_mut::<CommandPalette>(widget) {
                            let says = format!("{}, {AN_EXTENSION}", asked.extension_name);
                            list.set_foot([("Enter", "take"), ("Escape", "leave")], says);
                        }
                        self.extensions_state.dialogs.shown = Some(Shown { asked, waits, widget, input: None });
                    }
                    // There was nothing to choose from.
                    None => self.extension_answer(&asked, waits, Answer::Picked(None)),
                }
            }
            Ask::Prompt { waits, title, message, value, button } => {
                let previous = self.ui.focused();
                let choices = vec![DialogChoice::new(button), DialogChoice::new(CANCEL)];
                let mut dialog =
                    Dialog::new(title, message, choices).with_mode(DialogMode::Popup).with_body_size(BOX);
                if let Some(icon) = Icon::named("extensions") {
                    dialog = dialog.asked_by(icon, &asked.extension_name, AN_EXTENSION);
                }
                dialog.set_body_tab_stops(true);
                let widget = self.ui.add(dialog);
                let mut input = TextBox::new(value);
                input.set_max_length(10_000);
                input.select(0, usize::MAX);
                let input = self.ui.add_child(widget, input);
                self.ui.set_style(input, Style { anchor: Origin::TopLeft, size: BOX, ..Default::default() });
                let z = self.popup_next_z();
                self.ui.set_z(widget, z);
                self.ui.set_modal(widget, true);
                self.ui.set_keyboard_focus(Some(input));
                let input = Some((input, previous));
                self.extensions_state.dialogs.shown = Some(Shown { asked, waits, widget, input });
            }
            _ => {}
        }
    }

    /// The row of a menu that was picked.
    pub(in crate::app) fn extension_picked(&mut self, at: usize) {
        if let Some(shown) = self.extensions_state.dialogs.shown.take() {
            self.extension_answer(&shown.asked, shown.waits, Answer::Picked(Some(at)));
        }
    }

    /// Enter, Escape and the buttons of a question. Whether `widget` belongs to one.
    pub(in crate::app) fn extension_dialog_action(&mut self, widget: WidgetId, action: &Action) -> bool {
        if self.extension_trust_answered(widget, action) {
            return true;
        }
        let is_own =
            |shown: &mut Shown| shown.input.is_some_and(|(input, _)| widget == input || widget == shown.widget);
        let Some(shown) = self.extensions_state.dialogs.shown.take_if(is_own) else { return false };
        let input = shown.input.map_or(shown.widget, |(input, _)| input);
        let typed = match action {
            Action::Submitted(text) if widget == input => Some(text.clone()),
            Action::Submitted(button) if button != CANCEL => {
                self.ui.get::<TextBox>(input).map(|input| input.text().to_owned())
            }
            Action::Submitted(_) => None,
            Action::Custom(name) if name == "dialog.cancel" || name == "dialog.closed" => None,
            _ => {
                self.extensions_state.dialogs.shown = Some(shown);
                return true;
            }
        };
        self.extension_dialog_close(&shown);
        self.extension_answer(&shown.asked, shown.waits, Answer::Typed(typed));
        true
    }

    fn extension_dialog_close(&mut self, shown: &Shown) {
        if let Some((_, previous)) = shown.input {
            self.ui.dismiss(shown.widget);
            self.ui.set_keyboard_focus(previous);
        }
    }

    fn extension_answer(&mut self, asked: &Asked, waits: Waits, answer: Answer) {
        self.sync_extensions_snapshot();
        self.extensions.answer(asked, waits, answer);
        self.drain_extension_effects();
    }
}

/// The text that `file` names, the one on screen if it has no file yet.
fn text_of(editor: &Editor, file: Option<&Path>) -> Option<usize> {
    match file {
        Some(file) => editor.index_of_path(file),
        None => editor.active_index().filter(|_| editor.active_path().is_none()),
    }
}

fn change(editor: &mut Editor, ask: &Ask, texts: &mut Vec<TabId>) -> Result<(), String> {
    let (file, from, to) = match ask {
        Ask::Replace { file, from, to, .. } | Ask::Select { file, from, to } => (file, *from, *to),
        _ => return Ok(()),
    };
    let at = text_of(editor, file.as_deref()).ok_or("the file it wanted to change isn't open any more")?;
    let Some(tab) = editor.tab_mut(at) else { return Ok(()) };
    let document = tab.document();
    let [from, to] = [from, to].map(|place| document.clamp(ext_pos_to_text(document.lines(), place)));
    let Ask::Replace { written, caret, .. } = ask else {
        tab.document_mut().select(from, to);
        return Ok(());
    };
    if tab.is_diff() || tab.is_placeholder() {
        return Err("a comparison can't be changed".to_owned());
    }
    if tab.is_read_only() {
        return Err("the file can only be read".to_owned());
    }
    if !texts.contains(&tab.id()) {
        texts.push(tab.id());
        tab.document_mut().begin_undo_group();
    }
    let (start, end) = (from.min(to), from.max(to));
    tab.editor_mut().apply_edit(&TextEdit { start, end, text: written.clone() });
    let document = tab.document_mut();
    let caret = document.clamp(advance_position_by_chars(start, written, caret.unwrap_or(usize::MAX)));
    document.move_to(caret, false);
    Ok(())
}
