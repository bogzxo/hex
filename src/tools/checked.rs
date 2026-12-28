//! Whether anything looks for mistakes in a file. The list of problems, its tab and the status bar all ask here, so that none
//! of them calls a file clean that nothing has looked at.

use super::lsp::{ServerCheck, doc_key};
use super::{DocumentLifecycleOutcome, Tools};
use crate::words::counted;
use horizon_tooling::lsp_features::CodeDiagnostic;
use horizon_ui::theme::Tone;
use std::path::Path;
use std::time::Duration;

/// What is known about the mistakes in a file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Checked {
    /// There is no file with code on screen.
    #[default]
    NoFile,
    /// Nothing looks at it, why that is, and what changes it.
    No { why: String, helps: Option<Help> },
    /// Something is about to, or reads the project before.
    Soon(String),
    /// Something looks at it, so where no problem is said there is none.
    Yes,
}

/// What makes something look at a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Help {
    /// The guided setup, for a program that is missing or broken.
    SetUp,
    /// A yes for the folder.
    Trust,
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

/// Why no server has a file. The servers in it are named as in the catalog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unserved {
    NeedsTrust(String),
    Broken(String),
    Missing(String),
    SwitchedOff(String),
    NoProject(String),
    /// It is being found out whether it is installed.
    Asking(String),
    NothingChecks,
}

impl Unserved {
    /// From what came of opening a file. `None` when a server has it, or when that isn't decided yet.
    fn of(outcome: &DocumentLifecycleOutcome, is_enabled: impl Fn(&str) -> bool) -> Option<Self> {
        Some(match outcome {
            DocumentLifecycleOutcome::Started { .. } | DocumentLifecycleOutcome::SkippedDeferred => return None,
            DocumentLifecycleOutcome::NeedsTrust { notice } => Self::NeedsTrust(notice.server_name.clone()),
            DocumentLifecycleOutcome::Missing(notice) if notice.failure.is_some() => Self::Broken(notice.server_name.clone()),
            DocumentLifecycleOutcome::Missing(notice) => Self::Missing(notice.server_name.clone()),
            DocumentLifecycleOutcome::MissingAlreadyNotified { server_name } => Self::Missing(server_name.clone()),
            DocumentLifecycleOutcome::SkippedDisabled { server_name } if is_enabled(server_name) => Self::Missing(server_name.clone()),
            DocumentLifecycleOutcome::SkippedDisabled { server_name } => Self::SwitchedOff(server_name.clone()),
            DocumentLifecycleOutcome::SkippedMissingProject { server_name, .. } => Self::NoProject(server_name.clone()),
            DocumentLifecycleOutcome::SkippedNoServer => Self::NothingChecks,
            DocumentLifecycleOutcome::Asking { server_name } => Self::Asking(server_name.clone()),
        })
    }
}

/// How far the look at a file is, before it is put into words. It is cheap to ask for in every frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Look {
    Served { server: String, check: ServerCheck },
    /// Its server is through with it and says why it couldn't look at all of it.
    HeldUp(String),
    Unserved(Unserved),
    /// No server was asked yet.
    Unknown,
}

/// What stands behind the words of HIDL about a script whose types it didn't check, as another one can't be read.
const UNCHECKED: &str = " (T026)";

impl Look {
    fn served(server: String, check: ServerCheck, says: &[CodeDiagnostic]) -> Self {
        let held_up = says.iter().find_map(|said| said.message.strip_suffix(UNCHECKED)).filter(|_| check == ServerCheck::Done);
        held_up.map_or(Self::Served { server, check }, |why| Self::HeldUp(why.to_owned()))
    }

    /// After how long to ask again where only time decides.
    #[must_use]
    pub const fn asks_again(&self) -> Option<Duration> {
        match self {
            Self::Served { check: ServerCheck::Waits(left), .. } => Some(*left),
            _ => None,
        }
    }

    /// The same for people. `name` is what they know a server by, `Python language server`, and `program` what runs, which
    /// is only said where it is about the program.
    pub fn words(&self, name: impl Fn(&str) -> String, program: impl Fn(&str) -> String) -> Checked {
        let the = |server: &str| format!("The {}", name(server));
        let the_program = |server: &str| format!("The {} ({})", name(server), program(server));
        let no = |why: String, helps: Option<Help>| Checked::No { why, helps };
        match self {
            Self::Served { server, check } => match check {
                ServerCheck::Done => Checked::Yes,
                ServerCheck::Fails => no(format!("{} doesn't start", the_program(server)), Some(Help::SetUp)),
                ServerCheck::Starts => Checked::Soon(format!("{} is starting", the(server))),
                ServerCheck::Works(at) => Checked::Soon(format!("{} is busy: {at}", the(server))),
                ServerCheck::Waits(_) => Checked::Soon(format!("{} is analyzing the file", the(server))),
            },
            Self::Unserved(why) => match why {
                Unserved::NeedsTrust(server) => no(format!("{} is blocked until you trust this folder", the(server)), Some(Help::Trust)),
                Unserved::Broken(server) => no(format!("{} doesn't start", the_program(server)), Some(Help::SetUp)),
                Unserved::Missing(server) => no(format!("{} is not installed", the_program(server)), Some(Help::SetUp)),
                Unserved::SwitchedOff(server) => no(format!("{} is disabled in the settings", the(server)), None),
                Unserved::NoProject(server) => no(format!("{} requires a project, and this file isn't part of one", the(server)), None),
                Unserved::Asking(server) => Checked::Soon(format!("Checking whether the {} is installed", name(server))),
                Unserved::NothingChecks => no("No language server is available for this file type".to_owned(), None),
            },
            Self::HeldUp(why) => no(why.clone(), None),
            Self::Unknown => no("The file isn't open in a language server yet".to_owned(), None),
        }
    }
}

impl Tools {
    /// Remembers what came of opening a file.
    pub(crate) fn note_opened(&mut self, path: &Path, outcome: &DocumentLifecycleOutcome) {
        match Unserved::of(outcome, |server| self.policy.is_server_enabled(server)) {
            Some(why) => self.unserved.insert(doc_key(path), why),
            None => self.unserved.remove(&doc_key(path)),
        };
    }

    /// What is known about the mistakes in a file.
    #[must_use]
    pub fn look_at(&self, path: &Path) -> Look {
        match (self.lsp.check_of(path), self.lsp.server_name_of_document(path)) {
            (Some(check), Some(server)) => Look::served(server, check, self.lsp.diagnostics_for(path)),
            _ => self.unserved.get(&doc_key(path)).cloned().map_or(Look::Unknown, Look::Unserved),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Green is only for a file that something has looked at.
    #[test]
    fn a_file_that_nothing_has_looked_at_is_not_called_clean() {
        let no = Checked::No { why: "pyright isn't installed".to_owned(), helps: Some(Help::SetUp) };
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
        assert_eq!(tools.look_at(notes), Look::Unserved(Unserved::NothingChecks));
        let (why, helps) = said(&tools.look_at(notes));
        assert_eq!((why.as_str(), helps), ("No language server is available for this file type", None));
        tools.on_document_closed(notes);
        assert_eq!(said(&tools.look_at(notes)).0, "The file isn't open in a language server yet");
    }

    /// Its server is through with it and has nothing against it, and yet nothing has looked at its types.
    #[test]
    fn a_script_whose_types_nobody_checked_is_not_called_clean() {
        let of = |code: &str| {
            let range = serde_json::json!({ "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 0 } });
            let told = serde_json::json!([{ "range": range, "severity": 3, "code": code, "message": "Types aren't checked until b.hor can be read" }]);
            let says = horizon_tooling::lsp_features::parse_diagnostics(&told);
            assert_eq!(says.len(), 1);
            Look::served("hidl".to_owned(), ServerCheck::Done, &says)
        };
        assert_eq!(said(&of("T026")).0, "Types aren't checked until b.hor can be read");
        assert_eq!(of("S001"), Look::Served { server: "hidl".to_owned(), check: ServerCheck::Done });
    }

    fn said(look: &Look) -> (String, Option<Help>) {
        match look.words(|_| "Python language server".to_owned(), |_| "pyright-langserver".to_owned()) {
            Checked::No { why, helps } => (why, helps),
            other => panic!("{other:?}"),
        }
    }

    /// The setup was offered for a server that is there and only waits for a yes, and it had the name of its program.
    #[test]
    fn a_server_has_the_name_that_people_know_and_the_help_that_helps() {
        let of = |why: fn(String) -> Unserved| said(&Look::Unserved(why("python".to_owned())));
        let trust = "The Python language server is blocked until you trust this folder".to_owned();
        assert_eq!(of(Unserved::NeedsTrust), (trust, Some(Help::Trust)));
        let missing = "The Python language server (pyright-langserver) isn't installed".to_owned();
        assert_eq!(of(Unserved::Missing), (missing, Some(Help::SetUp)));
        assert_eq!(of(Unserved::SwitchedOff).1, None);
    }
}
