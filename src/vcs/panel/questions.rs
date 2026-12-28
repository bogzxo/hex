//! What the panel asks before it goes on, and what went wrong, each as a card over the end of the list.

use std::path::PathBuf;
use std::sync::Arc;

use horizon_ui::look::Icon;
use horizon_ui::notices::{NoticeCard, Pressed, Words};
use horizon_ui::theme::Tone;

use super::entries::active;
use crate::vcs::{Asked, Failure, Notice, NoticeKind, SourceControl, SourceControlAction};
use crate::words::counted;

/// So many settings of a repository are shown. All of them are in the file that the card opens.
const SHOWN: usize = 5;
/// So many files that something is about are named.
const NAMED: usize = 5;

/// Why there is a card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Reason {
    /// Hex runs no git here before somebody says that the settings of the repository are trusted.
    Trust { repo: PathBuf, asked: Arc<Asked> },
    /// What waits for an answer.
    Question(SourceControlAction),
    /// What went wrong or stopped half way, with what can be done about it.
    Notice(Notice, Option<Failure>),
}

/// What a choice on a card does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Then {
    /// The card goes.
    Nothing,
    /// What was asked about is wanted, so it isn't asked again.
    Do(SourceControlAction),
    /// The same as if somebody had pressed it in the panel, so that it may ask in turn.
    Try(SourceControlAction),
    CloseNotice,
}

impl Reason {
    /// What there is to say now. A question that somebody just caused comes before what git has said.
    pub(super) fn of(vcs: &SourceControl, waits: Option<&SourceControlAction>) -> Option<Self> {
        if let Some(action) = waits {
            return Some(Self::Question(action.clone()));
        }
        if let Some(repository) = active(vcs)
            && let Some(asked) = &repository.asks
        {
            return Some(Self::Trust { repo: repository.root.clone(), asked: Arc::clone(asked) });
        }
        let notice = vcs.last_notice().filter(|notice| matches!(notice.kind, NoticeKind::Error | NoticeKind::Warning))?;
        Some(Self::Notice(notice.clone(), vcs.failure_told().cloned()))
    }

    /// The choices with what they do, from the left.
    fn choices(&self) -> Vec<(String, Then)> {
        match self {
            Self::Trust { repo, asked } => {
                let trust = SourceControlAction::TrustRepository { repo: repo.clone() };
                let trust = asked.can_be_trusted().then(|| ("Trust Repository".to_owned(), Then::Do(trust)));
                let show = |file: &PathBuf| ("Show Settings".to_owned(), Then::Try(SourceControlAction::OpenFile { path: file.clone() }));
                let again = ("Check Again".to_owned(), Then::Try(SourceControlAction::Refresh { repo: repo.clone() }));
                trust.into_iter().chain(asked.file.as_ref().map(show)).chain([again]).collect()
            }
            Self::Question(action) => {
                let button = question_before(action).map_or_else(String::new, |(_, button)| button);
                vec![(button, Then::Do(action.clone())), ("Cancel".to_owned(), Then::Nothing)]
            }
            Self::Notice(_, None) => Vec::new(),
            Self::Notice(_, Some(failure)) => {
                let offered = failure.actions.iter().map(|offered| (offered.label.clone(), Then::Try(offered.action.clone())));
                let details = ("Show Details".to_owned(), Then::Try(SourceControlAction::ShowFailureDetails));
                offered.chain([details]).collect()
            }
        }
    }

    /// Whether the keyboard goes to it at once, as whoever caused it waits for it.
    pub(super) const fn takes_keyboard(&self) -> bool {
        matches!(self, Self::Question(_))
    }

    pub(super) fn card(&self) -> NoticeCard {
        let labels: Vec<String> = self.choices().into_iter().map(|(label, _)| label).collect();
        match self {
            Self::Trust { asked, .. } => {
                let careful = labels.len() - 1;
                NoticeCard::new(trust_words(asked), Icon::WARNING, Tone::Warning).with_choices(labels).that_asks(Some(careful))
            }
            Self::Question(action) => {
                let said = question_before(action).map_or_else(String::new, |(said, _)| said);
                // Enter says yes to one that loses nothing.
                let careful = usize::from(!matches!(action, SourceControlAction::CommitAll { .. }));
                NoticeCard::new(Words::of(&said), Icon::WARNING, Tone::Warning).with_choices(labels).that_asks(Some(careful))
            }
            Self::Notice(notice, failure) => {
                let (sign, tone) = if notice.is_error() { (Icon::ERROR, Tone::Danger) } else { (Icon::WARNING, Tone::Warning) };
                let words = failure.as_ref().map_or_else(|| Words::of(&notice.text), failure_words);
                NoticeCard::new(words, sign, tone).with_choices(labels)
            }
        }
    }

    /// What a press on the card means.
    pub(super) fn answer(&self, pressed: Pressed) -> Then {
        match (self, pressed) {
            (_, Pressed::Choice(at)) => self.choices().into_iter().nth(at).map_or(Then::Nothing, |(_, then)| then),
            (Self::Notice(..), Pressed::Closed) => Then::CloseNotice,
            (_, Pressed::Closed) => Then::Nothing,
        }
    }
}

fn trust_words(asked: &Asked) -> Words {
    let why = asked.why.clone().unwrap_or_else(|| {
        "This repository contains settings or files in .git that Hex can't verify as safe. They can start programs.".to_owned()
    });
    let mut reason = vec![why];
    reason.extend(asked.shown.iter().take(SHOWN).cloned());
    if let Some(more) = asked.shown.len().checked_sub(SHOWN).filter(|more| *more > 0) {
        reason.push(format!("and {more} more"));
    }
    if asked.can_be_trusted() {
        reason.push("If you trust it, programs of this project can run. Trust ends when any of this changes.".to_owned());
    }
    Words {
        title: "Git is blocked for this repository".to_owned(),
        place: asked.folder.display().to_string(),
        reason: reason.join("\n"),
    }
}

fn failure_words(failure: &Failure) -> Words {
    let mut reason = failure.why.clone();
    for file in failure.files.iter().take(NAMED) {
        reason.push_str(&format!("\n{}", file.display()));
    }
    if let Some(more) = failure.files.len().checked_sub(NAMED).filter(|more| *more > 0) {
        reason.push_str(&format!("\nand {more} more"));
    }
    let title = failure.title.clone().unwrap_or_else(|| format!("{} failed", failure.doing));
    Words { title, place: String::new(), reason }
}

/// What is asked before something that can lose work, and what its button says.
pub(super) fn question_before(action: &SourceControlAction) -> Option<(String, String)> {
    let (message, button) = match action {
        SourceControlAction::Discard { paths, .. } => {
            let what = match paths.as_slice() {
                [path] => path.file_name().map_or_else(|| "the file".to_owned(), |name| name.to_string_lossy().into_owned()),
                _ => counted(paths.len(), "file"),
            };
            (format!("Discard changes in {what}?\nThis can't be undone."), "Discard")
        }
        SourceControlAction::DiscardLines { .. } => {
            ("Discard the selected lines?\nThey are reset to the staged or committed version. This can't be undone.".to_owned(), "Discard")
        }
        SourceControlAction::StashDrop { index, .. } => (format!("Drop stash@{{{index}}}?\nIts changes are lost."), "Drop"),
        SourceControlAction::AbortOperation { operation, .. } => {
            (format!("{}?\n{}", operation.abort_label(), operation.abort_warning()), "Abort")
        }
        SourceControlAction::DeleteBranch { name, force: true, .. } => {
            (format!("Delete {name}?\nCommits that exist only on this branch are lost."), "Delete")
        }
        SourceControlAction::CommitAll { paths, .. } => {
            let what = if paths.len() == 1 { "the change".to_owned() } else { format!("all {}", counted(paths.len(), "change")) };
            (format!("Commit {what}?\nNo changes are staged."), "Commit All")
        }
        _ => return None,
    };
    Some((message, button.to_owned()))
}
