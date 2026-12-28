//! Whether anything looks for mistakes in a file. The list of problems, its tab and the status bar all ask here, so that none
//! of them calls a file clean that nothing has looked at.

use super::lsp::{ServerCheck, doc_key};
use super::{DocumentLifecycleOutcome, Tools};
use crate::words::counted;
use horizon_ui::theme::Tone;
use std::path::Path;
use std::time::Duration;

/// What is known about the mistakes in a file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Checked {
    /// There is no file with code on screen.
    #[default]
    NoFile,
    /// Nothing looks at it, and why that is. The guided setup may change it.
    No { why: String, can_set_up: bool },
    /// Something is about to, or reads the project before.
    Soon(String),
    /// Something looks at it, so where no problem is said there is none.
    Yes,
}

impl Checked {
    /// The problems of the project in a few words and the color of them. Green says that the file on screen is clean, which
    /// takes something that has looked at it.
    #[must_use]
    pub fn words(&self, errors: usize, warnings: usize) -> (String, Tone) {
        let says = match (errors, warnings, self) {
            (0, 0, Self::Yes | Self::NoFile) => "No problems".to_owned(),
            (0, 0, Self::Soon(_)) => "Checking".to_owned(),
            (0, 0, Self::No { .. }) => "Not checked".to_owned(),
            (0, _, _) => counted(warnings, "warning"),
            (_, 0, _) => counted(errors, "error"),
            _ => format!("{}, {}", counted(errors, "error"), counted(warnings, "warning")),
        };
        (says, self.tone(errors, warnings))
    }

    /// The color of these words alone.
    #[must_use]
    pub const fn tone(&self, errors: usize, warnings: usize) -> Tone {
        match (errors, warnings, self) {
            (0, 0, Self::Yes) => Tone::Success,
            (0, 0, _) => Tone::Neutral,
            (0, ..) => Tone::Warning,
            _ => Tone::Danger,
        }
    }

    /// The same as a word behind the name of the tab.
    #[must_use]
    pub const fn word(&self) -> &'static str {
        match self {
            Self::Yes | Self::NoFile => "none",
            Self::Soon(_) => "checking",
            Self::No { .. } => "not checked",
        }
    }
}

/// Why no server has a file, from what came of opening it. `None` when one has it, or when that isn't decided yet.
fn unserved(outcome: &DocumentLifecycleOutcome, is_enabled: impl Fn(&str) -> bool) -> Option<Checked> {
    let no = |why: String, can_set_up: bool| Some(Checked::No { why, can_set_up });
    match outcome {
        DocumentLifecycleOutcome::Started { .. } | DocumentLifecycleOutcome::SkippedDeferred => None,
        DocumentLifecycleOutcome::NeedsTrust { notice } => no(format!("{} waits until this folder is trusted", notice.server_name), true),
        DocumentLifecycleOutcome::Missing(notice) if notice.failure.is_some() => no(format!("{} doesn't run", notice.command), true),
        DocumentLifecycleOutcome::Missing(notice) => no(format!("{} is not installed", notice.command), true),
        DocumentLifecycleOutcome::MissingAlreadyNotified { server_name } => no(format!("{server_name} is not installed"), true),
        DocumentLifecycleOutcome::SkippedDisabled { server_name } if is_enabled(server_name) => no(format!("{server_name} is not installed"), true),
        DocumentLifecycleOutcome::SkippedDisabled { server_name } => no(format!("{server_name} is switched off in the settings"), false),
        DocumentLifecycleOutcome::SkippedMissingProject { server_name, .. } => {
            no(format!("{server_name} needs a project, and this file belongs to none"), false)
        }
        DocumentLifecycleOutcome::SkippedNoServer => no("There is nothing in Hex that checks files of this kind".to_owned(), false),
        DocumentLifecycleOutcome::Asking { server_name } => Some(Checked::Soon(format!("Asking whether {server_name} is installed"))),
    }
}

impl Tools {
    /// Remembers what came of opening a file.
    pub(super) fn note_opened(&mut self, path: &Path, outcome: &DocumentLifecycleOutcome) {
        match unserved(outcome, |server| self.policy.is_server_enabled(server)) {
            Some(why) => self.unserved.insert(doc_key(path), why),
            None => self.unserved.remove(&doc_key(path)),
        };
    }

    /// What is known about the mistakes in a file, and after how long to ask again where only time decides.
    #[must_use]
    pub fn checked(&self, path: &Path) -> (Checked, Option<Duration>) {
        let name = || self.lsp.server_label(path).unwrap_or("The language server").to_owned();
        let known = match self.lsp.check_of(path) {
            Some(ServerCheck::Done) => Checked::Yes,
            Some(ServerCheck::Fails) => Checked::No { why: format!("{} doesn't run", name()), can_set_up: true },
            Some(ServerCheck::Starts) => Checked::Soon(format!("{} is starting", name())),
            Some(ServerCheck::Works(at)) => Checked::Soon(format!("{}, {at}", name())),
            Some(ServerCheck::Waits(left)) => return (Checked::Soon(format!("{} looks at it", name())), Some(left)),
            None => {
                let unknown = || Checked::No { why: "No language server has it yet".to_owned(), can_set_up: false };
                self.unserved.get(&doc_key(path)).cloned().unwrap_or_else(unknown)
            }
        };
        (known, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Green is only for a file that something has looked at.
    #[test]
    fn a_file_that_nothing_has_looked_at_is_not_called_clean() {
        let no = Checked::No { why: "pyright is not installed".to_owned(), can_set_up: true };
        let of = |checked: &Checked, errors, warnings| {
            let (says, tone) = checked.words(errors, warnings);
            (says, tone == Tone::Success)
        };
        assert_eq!(of(&no, 0, 0), ("Not checked".to_owned(), false));
        assert_eq!(of(&Checked::Soon(String::new()), 0, 0), ("Checking".to_owned(), false));
        assert_eq!(of(&Checked::NoFile, 0, 0), ("No problems".to_owned(), false));
        assert_eq!(of(&Checked::Yes, 0, 0), ("No problems".to_owned(), true));
        // What a build has said counts, whether a server runs or not.
        assert_eq!(of(&no, 1, 2), ("1 error, 2 warnings".to_owned(), false));
        assert_eq!(of(&no, 0, 1), ("1 warning".to_owned(), false));
    }

    #[test]
    fn a_file_without_a_server_says_why() {
        let mut tools = Tools::default();
        let notes = Path::new("yard/notes.unknown");
        let outcome = tools.on_document_opened(notes, Vec::new, None, true);
        assert!(matches!(outcome, DocumentLifecycleOutcome::SkippedNoServer), "{outcome:?}");
        let (checked, again) = tools.checked(notes);
        assert_eq!(checked, Checked::No { why: "There is nothing in Hex that checks files of this kind".to_owned(), can_set_up: false });
        assert_eq!(again, None);
        tools.on_document_closed(notes);
        assert!(matches!(tools.checked(notes).0, Checked::No { why, .. } if why == "No language server has it yet"));
    }
}
