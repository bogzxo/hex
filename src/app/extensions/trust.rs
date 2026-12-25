//! Asks whether an extension of the user may run.

use horizon::prelude::*;
use horizon::ui::dialogs::{Dialog, DialogChoice};
use horizon::ui::{Action, WidgetId};

use super::super::HexApp;
use super::super::shell::{NoticeAction, NoticeSeverity};
use crate::bridge::AppAction;
use crate::extensions::{ASK_FOR_TRUST, ExtensionError, Look};

const YES: &str = "Trust and Start";
const NO: &str = "Don't Trust";
const WHAT_IT_MAY: &str = "It can read and change files in the folders you have open and the text on screen, put text on the \
                           clipboard, and show menus and questions. It can't start programs and it can't use the network.";
const WIDTH: f32 = 520.0;
/// A name is written by whoever made the extension, so it must not look like a sentence of Hex.
const LONGEST_NAME: usize = 60;

pub(super) struct Question {
    widget: WidgetId,
    look: Look,
    /// What had the keyboard before.
    previous: Option<WidgetId>,
}

impl HexApp {
    pub(super) fn ask_for_extension_trust(&mut self, id: &str) {
        if self.extensions_state.trust_question.is_some() {
            return;
        }
        let look = match self.extensions.look_at(id) {
            Ok(look) => look,
            Err(why) => return self.set_status(why.to_string(), true),
        };
        let name = on_one_line(&look.manifest.name);
        let folder = dunce::canonicalize(look.files.folder()).unwrap_or_else(|_| look.files.folder().to_path_buf());
        let (heading, before) = match look.was_trusted {
            true => (format!("\"{name}\" has changed"), "You trusted it, but its files are others now, so Hex hasn't started it. "),
            false => (format!("Trust \"{name}\"?"), "Only trust an extension if you know who made it. "),
        };
        let message = format!(
            "{before}It is in {}.\n\n{WHAT_IT_MAY}\n\nIf you trust it, it starts with Hex until one of its files changes.",
            folder.display(),
        );
        // The first choice is marked, so that Enter and Space say no.
        let choices = vec![DialogChoice::new(YES).risky(true), DialogChoice::new(NO)];
        let previous = self.ui.focused();
        let widget = self.ui.add(Dialog::new(heading, message, choices).with_card_width(WIDTH));
        let z = self.popup_next_z();
        self.ui.set_z(widget, z);
        self.ui.set_modal(widget, true);
        self.ui.set_keyboard_focus(Some(widget));
        self.extensions_state.trust_question = Some(Question { widget, look, previous });
    }

    /// The answer to the question. Whether `widget` was it. Everything but the one button is a no.
    pub(super) fn extension_trust_answered(&mut self, widget: WidgetId, action: &Action) -> bool {
        let Some(question) = self.extensions_state.trust_question.take_if(|question| question.widget == widget) else {
            return false;
        };
        let says_yes = match action {
            Action::Submitted(button) => button == YES,
            Action::Custom(name) if name == "dialog.cancel" || name == "dialog.closed" => false,
            _ => {
                self.extensions_state.trust_question = Some(question);
                return true;
            }
        };
        self.ui.dismiss(question.widget);
        self.ui.set_keyboard_focus(question.previous);
        if says_yes {
            let name = on_one_line(&question.look.manifest.name);
            self.sync_extensions_snapshot();
            let started = self.extensions.trust(question.look);
            self.drain_extension_effects();
            match started {
                Ok(()) => self.set_status(format!("{name} is trusted and runs."), false),
                Err(why) => self.set_status(why.to_string(), true),
            }
            self.preferences_sync_extension_keys();
        }
        self.extensions_state.manager_dirty = true;
        true
    }

    /// Says that an extension isn't started because it was changed, if that is why.
    pub(super) fn extension_has_changed(&mut self, id: &str, why: &ExtensionError) -> bool {
        if !matches!(why, ExtensionError::Changed(_)) {
            return false;
        }
        let name = self.extensions.get(id).map_or_else(|| id.to_owned(), |entry| on_one_line(entry.name()));
        self.shell_notify(
            NoticeSeverity::Warning,
            format!("The extension \"{name}\" has changed since you trusted it, so it isn't running."),
            vec![NoticeAction::new("Look at It…", AppAction::RunCommand(format!("{ASK_FOR_TRUST}{id}")))],
        );
        true
    }
}

fn on_one_line(name: &str) -> String {
    let words: Vec<&str> = name.split(|c: char| c.is_whitespace() || c.is_control()).filter(|word| !word.is_empty()).collect();
    let name = words.join(" ").replace('"', "'");
    match name.char_indices().nth(LONGEST_NAME) {
        Some((end, _)) => format!("{}…", &name[..end]),
        None => name,
    }
}
