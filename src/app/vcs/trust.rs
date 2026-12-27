//! The questions before git runs programs of a project, and the list of what was answered with yes.

use std::path::PathBuf;

use horizon::ui::commands::Choice;
use horizon::ui::dialogs::{Dialog, DialogChoice};
use horizon::ui::{Action, WidgetId};

use super::super::HexApp;
use super::super::dawn_extras::DawnPick;
use super::super::shell::NoticeSeverity;
use crate::vcs::trust::{self, About};
use crate::vcs::{Answer, Asked, Question};

const CANCEL: &str = "Cancel";
const TRUST: &str = "Trust and Continue";
const WIDTH: f32 = 540.0;
/// How many names the question has room for.
const MOST_NAMED: usize = 8;

pub(super) struct Shown {
    widget: WidgetId,
    without: Option<String>,
    /// What had the keyboard before.
    previous: Option<WidgetId>,
}

impl HexApp {
    /// Opens these folders in Source Control, which asks git about them at once. So what was trusted is read before.
    pub(in crate::app) fn vcs_attach(&mut self, folders: Vec<PathBuf>) {
        self.vcs_read_trusted();
        self.vcs.borrow_mut().attach_workspace(folders);
    }

    pub(super) fn vcs_read_trusted(&mut self) {
        // A test must not see the record of whoever runs it.
        if self.vcs_state.has_read_trusted || cfg!(test) {
            return;
        }
        self.vcs_state.has_read_trusted = true;
        let Some(folder) = super::super::session::rust_hex_data_dir() else { return };
        for why in trust::keep_in(&folder) {
            let text = format!("HexRS can't read which repositories you trust, so it asks again. {why}");
            self.shell_notify(NoticeSeverity::Warning, text, vec![]);
        }
        // A single file can have been opened before.
        self.vcs.borrow_mut().request_refresh_all();
    }

    /// Shows the question that waits, unless one is there already.
    pub(super) fn vcs_show_question(&mut self) {
        if self.vcs_state.question.is_some() {
            return;
        }
        let vcs = self.vcs.borrow();
        let Some(question) = vcs.question() else { return };
        let (heading, message) = text_of(question);
        let mut choices = Vec::new();
        if question.can_be_trusted() {
            choices.push(DialogChoice::new(TRUST).risky(true));
        }
        let without = question.can_go_without().then(|| match question.doing() {
            "Continue" => "Continue without the Project's Hooks".to_owned(),
            doing => format!("{doing} without the Project's Hooks"),
        });
        choices.extend(without.clone().map(DialogChoice::new));
        choices.push(DialogChoice::new(CANCEL));
        drop(vcs);

        let previous = self.ui.focused();
        let widget = self.ui.add(Dialog::new(heading, message, choices).with_card_width(WIDTH));
        let z = self.popup_next_z();
        self.ui.set_z(widget, z);
        self.ui.set_modal(widget, true);
        self.ui.set_keyboard_focus(Some(widget));
        self.vcs_state.question = Some(Shown { widget, without, previous });
    }

    /// The answer to the question. Whether `widget` was it. Everything but the two buttons is a no.
    pub(in crate::app) fn vcs_question_answered(&mut self, widget: WidgetId, action: &Action) -> bool {
        let Some(shown) = self.vcs_state.question.take_if(|shown| shown.widget == widget) else { return false };
        let answer = match action {
            Action::Submitted(button) if button == TRUST => Answer::Trust,
            Action::Submitted(button) if Some(button) == shown.without.as_ref() => Answer::WithoutHooks,
            Action::Submitted(_) => Answer::Cancel,
            Action::Custom(name) if name == "dialog.cancel" || name == "dialog.closed" => Answer::Cancel,
            _ => {
                self.vcs_state.question = Some(shown);
                return true;
            }
        };
        self.ui.dismiss(shown.widget);
        self.ui.set_keyboard_focus(shown.previous);
        self.vcs.borrow_mut().answer(answer);
        true
    }

    /// Lists what was trusted. A row takes it back.
    pub(super) fn vcs_list_trusted(&mut self) {
        let rows = trust::trusted().into_iter().map(|(about, place)| {
            let mut choice = Choice::new("t", format!("Revoke trust of  {place}"));
            choice.detail = match about {
                About::Settings => "its settings may start programs",
                About::Hooks => "its files may run as hooks",
            }
            .to_owned();
            choice.icon = "git-branch".to_owned();
            (choice, DawnPick::StopTrusting(about, place))
        });
        let rows: Vec<_> = rows.collect();
        if rows.is_empty() {
            return self.set_status("You haven't trusted any repository.", false);
        }
        self.dawn_pick("Trusted Repositories", rows);
    }

    pub(in crate::app) fn vcs_stop_trusting(&mut self, about: About, place: &str) {
        match trust::take_back(about, place) {
            Ok(()) => self.set_status(format!("{place} isn't trusted any more."), false),
            Err(why) => self.set_status(format!("It is trusted again when HexRS starts the next time. {why}"), true),
        }
        self.vcs.borrow_mut().request_refresh_all();
    }
}

fn text_of(question: &Question) -> (String, String) {
    let name = |asked: &Asked| asked.folder.file_name().unwrap_or(asked.folder.as_os_str()).to_string_lossy().into_owned();
    let is_about_hooks = question.asked.iter().all(|asked| asked.about == About::Hooks);
    let heading = match question.asked.as_slice() {
        [asked] if is_about_hooks => format!("Run the hooks of \"{}\"?", name(asked)),
        [asked] => format!("Trust \"{}\"?", name(asked)),
        _ => "Trust what git would run?".to_owned(),
    };
    let mut message = String::new();
    for asked in &question.asked {
        let mut names = asked.shown.iter().take(MOST_NAMED).cloned().collect::<Vec<_>>().join("\n");
        if asked.shown.len() > MOST_NAMED {
            names += &format!("\nand {} more", asked.shown.len() - MOST_NAMED);
        }
        let what = match (&asked.why, asked.about) {
            (Some(why), _) => why.clone(),
            (None, About::Hooks) => format!("Git runs these files as hooks when something changes there.\n{names}"),
            (None, About::Settings) => format!("Git would go by these settings and files, and some of them can start programs.\n{names}"),
        };
        message += &format!("{}\n{what}\n\n", asked.folder.display());
    }
    message += match (question.can_be_trusted(), is_about_hooks) {
        (true, true) => {
            "If you trust them, programs of this project may run, also ones that these files start. It holds until one of \
             these files changes."
        }
        (true, false) => "If you trust it, programs of this project may run. It holds until something of this changes.",
        (false, _) => "HexRS can't ask you to trust this, since it can't tell what would run.",
    };
    (heading, message)
}
