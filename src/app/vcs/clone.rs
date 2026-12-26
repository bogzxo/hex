//! Clone Repository: asks for the address and for the folder to put it in, says how far git is, and offers to open what
//! came of it.

use std::path::Path;
use std::sync::Arc;

use horizon::ui::file_browser::FileDialogRequest;
use horizon::ui::platform::PlatformDialogs;

use super::super::HexApp;
use super::super::shell::{NoticeAction, NoticeSeverity};
use crate::bridge::AppAction;
use crate::vcs::clone::{Cloning, address};

/// How many lines of git's words a card has room for.
const MOST_LINES: usize = 6;

#[derive(Default)]
pub(super) struct Clones {
    running: Option<Cloning>,
    /// What the card says while it runs.
    card: String,
    /// The address that was asked for last. It stands in the field again after a mistake.
    typed: String,
}

/// What happens when a card is closed that only told something.
fn nothing() -> AppAction {
    AppAction::StatusMessage { text: String::new(), is_error: false }
}

fn button(label: &str, command: &str) -> NoticeAction {
    NoticeAction::new(label, AppAction::RunCommand(command.to_owned()))
}

impl HexApp {
    pub(super) fn vcs_run_clone_command(&mut self, id: &str) -> bool {
        match id {
            "vcs.clone" => self.vcs_ask_what_to_clone(),
            "vcs.cancel_clone" => match &self.vcs_state.clones.running {
                Some(cloning) => cloning.stop(),
                None => self.set_status("Nothing is being cloned.", false),
            },
            _ => return false,
        }
        true
    }

    pub(super) fn vcs_ask_what_to_clone(&mut self) {
        if let Some(cloning) = &self.vcs_state.clones.running {
            let text = format!("{} is still being cloned.", cloning.name());
            self.shell_notify(NoticeSeverity::Info, text, vec![button("Cancel Cloning", "vcs.cancel_clone")]);
            return;
        }
        let typed = self.vcs_state.clones.typed.clone();
        self.terminal_ask_what_to_clone(typed);
    }

    /// The address is known, so the folder comes next.
    pub(in crate::app) fn vcs_clone_from(&mut self, typed: &str) {
        if let Err(why) = address(typed) {
            self.vcs_state.clones.typed = typed.trim().to_owned();
            return self.vcs_clone_failed(&why);
        }
        // Projects tend to lie side by side.
        let beside = self.primary_root().and_then(|root| root.parent().map(Path::to_path_buf)).or_else(std::env::home_dir);
        let start = beside.unwrap_or_default().to_string_lossy().into_owned();
        if let Some(folder) = PlatformDialogs::open_folder(&FileDialogRequest::folder("Choose a Folder to Clone Into", start)) {
            self.vcs_clone_into(typed, Path::new(&folder));
        }
    }

    /// Copies the repository at `typed` into a new folder in `beside`.
    pub(super) fn vcs_clone_into(&mut self, typed: &str, beside: &Path) {
        self.vcs_state.clones.typed = typed.trim().to_owned();
        let wake = self.vcs.borrow().wake_callback().unwrap_or_else(|| Arc::new(|| {}));
        let cloning = match Cloning::start(typed, beside, wake) {
            Ok(cloning) => cloning,
            Err(why) => return self.vcs_clone_failed(&why),
        };
        let card = format!("Cloning {} into {}", cloning.name(), beside.display());
        self.shell_ask(NoticeSeverity::Info, card.clone(), vec![button("Cancel", "vcs.cancel_clone")], nothing());
        self.vcs_state.clones.card = card;
        self.vcs_state.clones.running = Some(cloning);
    }

    /// What the status bar says while something is cloned.
    pub(in crate::app) fn vcs_cloning(&self) -> Option<String> {
        let cloning = self.vcs_state.clones.running.as_ref()?;
        let at = if cloning.at.is_empty() { String::new() } else { format!(": {}", cloning.at) };
        Some(format!("Cloning {}{at}", cloning.name()))
    }

    pub(super) fn vcs_follow_clone(&mut self) {
        let clones = &mut self.vcs_state.clones;
        let Some(done) = clones.running.as_mut().and_then(Cloning::poll) else { return };
        let Some(cloning) = clones.running.take() else { return };
        let card = std::mem::take(&mut clones.card);
        self.shell_take_back(&[card]);
        match done {
            Ok(()) => {
                self.vcs_state.clones.typed.clear();
                let folder = cloning.into.clone();
                let mut buttons = vec![NoticeAction::new("Open", AppAction::OpenFolder(folder.clone()))];
                if self.primary_root().is_some() {
                    buttons.push(NoticeAction::new("Open in New Window", AppAction::OpenFolderInNewWindow(folder.clone())));
                }
                let text = format!("{} was cloned into {}", cloning.name(), folder.display());
                self.shell_ask(NoticeSeverity::Info, text, buttons, nothing());
            }
            Err(_) if cloning.is_stopped() => self.set_status(format!("Cloning {} was cancelled.", cloning.name()), false),
            Err(why) => self.vcs_clone_failed(&format!("{} couldn't be cloned.\n{why}", cloning.name())),
        }
    }

    fn vcs_clone_failed(&mut self, why: &str) {
        let mut lines: Vec<&str> = Vec::new();
        for line in why.lines() {
            let line = ["remote: ", "fatal: ", "error: "].iter().fold(line.trim(), |line, start| line.strip_prefix(start).unwrap_or(line));
            if !line.is_empty() && !lines.contains(&line) {
                lines.push(line);
            }
        }
        lines.truncate(MOST_LINES);
        self.shell_ask(NoticeSeverity::Error, lines.join("\n"), vec![button("Try Again", "vcs.clone")], nothing());
    }

    /// Hex closes and doesn't leave half a copy behind.
    pub(in crate::app) fn vcs_end_clone(&mut self) {
        self.vcs_state.clones.running = None;
    }
}
