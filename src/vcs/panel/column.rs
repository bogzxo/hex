//! What stands above the lines of the panel: the branch and how far it is from its remote, the message and the button that commits.
//! While git is in the middle of a merge or a rebase, it says how that goes on instead.

use horizon_syntax::SyntaxKind;
use horizon_ui::controls::{RowFace, Tool};
use horizon_ui::look::{Family, Icon, Ink, Variant};
use horizon_ui::theme::Tone;

use super::entries::active;
use crate::vcs::merge::GitOperation;
use crate::vcs::status::GitStatus;
use crate::vcs::view::count_changes;
use crate::settings::keys_shown;
use crate::vcs::{RepositoryState, SourceControl, merged_name};
use crate::words::counted;

/// The ids of the icons in the head.
pub(super) const SYNC: &str = "sync";
pub(super) const REFRESH: &str = "refresh";
pub(super) const MORE: &str = "more";
/// Those of the buttons below the message.
pub(super) const COMMIT: &str = "commit";
pub(super) const WAYS: &str = "ways";
pub(super) const ABORT: &str = "abort";

/// The ink of the names.
const NAME: Ink = Ink::Code(SyntaxKind::Name);
/// The keys that commit.
const COMMIT_KEYS: &str = "Ctrl+Enter";

/// A button in words where there is no repository.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Offer {
    Initialize,
    Clone,
}

impl Offer {
    /// The part of the panel that it is.
    pub(super) const fn part(self) -> &'static str {
        match self {
            Self::Initialize => "initialize",
            Self::Clone => "clone",
        }
    }

    pub(super) fn of(part: &str) -> Option<Self> {
        [Self::Initialize, Self::Clone].into_iter().find(|offer| offer.part() == part)
    }

    pub(super) fn button(self) -> Tool {
        let says = match self {
            Self::Initialize => "Initialize Repository",
            Self::Clone => "Clone Repository...",
        };
        Tool::new(self.part(), says).with_variant(Variant::Secondary)
    }
}

/// The button that commits, or goes on with what git is in the middle of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Commit {
    pub(super) text: String,
    pub(super) is_off: bool,
    /// Why it is off, empty as long as it isn't.
    pub(super) why_not: &'static str,
    pub(super) tip: String,
    /// What it goes on with, where that isn't a commit with the message.
    pub(super) goes_on: Option<GitOperation>,
    /// Whether the arrow with the other ways stands beside it.
    pub(super) has_ways: bool,
}

/// What stands there, worked out again only when git or the user changed something.
#[derive(Debug, Default)]
pub(super) struct Column {
    pub(super) tools: Vec<Tool>,
    /// The name of the branch, or what git is in the middle of.
    pub(super) branch: Vec<(String, Ink)>,
    /// What is to say about it, behind it or below it.
    pub(super) says: (String, Tone),
    /// The same in fewer words, for a long name of a branch or a narrow panel. Empty where there are none.
    pub(super) says_in_short: String,
    /// Whether another branch can be chosen now.
    pub(super) can_switch: bool,
    /// What to know before a push or after a switch, and why there is nothing else.
    pub(super) notes: Vec<String>,
    pub(super) offers: Vec<Offer>,
    /// What the empty message says, `None` without a place to write one.
    pub(super) message: Option<String>,
    pub(super) commit: Option<Commit>,
    pub(super) aborts: Option<GitOperation>,
}

impl Column {
    pub(super) fn of(vcs: &SourceControl) -> Self {
        let mut column = Self::default();
        let Some(repository) = active(vcs) else {
            column.has_no_repository(vcs);
            return column;
        };
        let refresh = Tool::new(REFRESH, "").with_icon(Some(Icon::REFRESH)).with_tip("Read All Repositories Again");
        let more = Tool::new(MORE, "").with_icon(Some(Icon::MORE)).with_tip("More of Git");
        let Some(status) = &repository.status else {
            column.tools = vec![refresh];
            column.branch = vec![(repository.name(), NAME)];
            // The question has a card of its own.
            column.says = (if repository.asks.is_some() { "not trusted yet" } else { "..." }.to_owned(), Tone::Neutral);
            return column;
        };
        let busy = vcs.busy_with(&repository.root);
        let operation = repository.operation;
        let is_at_it = operation != GitOperation::None;
        if repository.has_remote && status.branch.is_some() && !is_at_it {
            let sync = Tool::new(SYNC, "").with_icon(Some(Icon::CLOUD)).with_tip(sync_tip(status)).off_because(busy.unwrap_or_default());
            column.tools.push(sync);
        }
        column.tools.extend([refresh, more]);
        column.can_switch = !is_at_it;
        if is_at_it {
            column.goes_on(vcs, repository, status);
        } else {
            column.branch = vec![(status.branch_display(), NAME)];
            column.says = (busy.map_or_else(|| distance(repository, status), str::to_owned), Tone::Neutral);
            if busy.is_none() && repository.has_remote && status.branch.is_some() && status.upstream.is_some() {
                column.says_in_short = distance_in_short(status);
            }
        }
        let notes = [repository.before_push.as_ref().filter(|_| repository.has_remote), repository.after_switch.as_ref()];
        column.notes = notes.into_iter().flatten().cloned().collect();
        column.commits(vcs, operation);
        column
    }

    /// The branch and the way to its remote, or what git is in the middle of.
    pub(super) fn row(&self) -> RowFace {
        let is_at_it = self.aborts.is_some();
        RowFace {
            icon: (!is_at_it).then_some(Icon::BRANCH),
            words: self.branch.clone(),
            says: self.says.clone(),
            says_in_short: self.says_in_short.clone(),
            has_two_rows: is_at_it,
            is_live: self.can_switch,
            tip: if self.can_switch { "Switch Branch".to_owned() } else { String::new() },
        }
    }

    pub(super) fn has_ways(&self) -> bool {
        self.commit.as_ref().is_some_and(|commit| commit.has_ways)
    }

    /// The buttons below the message, the one that commits first.
    pub(super) fn buttons(&self) -> Vec<Tool> {
        let Some(commit) = &self.commit else { return Vec::new() };
        let keys = if commit.is_off { String::new() } else { keys_shown(COMMIT_KEYS) };
        let mut buttons = vec![
            Tool::new(COMMIT, &commit.text).with_variant(Variant::Primary).with_tip(&commit.tip).with_keys(keys).off_because(commit.why_not),
        ];
        if commit.has_ways {
            // With nothing to commit there still are ways to mend the last one, but none of them is the main thing here.
            let variant = if commit.is_off { Variant::Secondary } else { Variant::Primary };
            buttons.push(Tool::arrow(WAYS).with_variant(variant).with_tip("Other Ways to Commit"));
        }
        if let Some(operation) = self.aborts {
            buttons.push(Tool::new(ABORT, "Abort").with_variant(Variant::Secondary).with_tip(operation.abort_label()));
        }
        buttons
    }

    fn has_no_repository(&mut self, vcs: &SourceControl) {
        let note = match (vcs.is_enabled(), vcs.is_available()) {
            (false, _) => "Git support is turned off in Hex.",
            (true, Some(false)) => "Git is not installed or not on PATH.",
            (true, None) => "Looking for a repository...",
            (true, Some(true)) if vcs.first_root().is_none() => {
                self.offers = vec![Offer::Clone];
                "Open a folder to see its repository here, or clone one that is somewhere else."
            }
            (true, Some(true)) => {
                self.offers = vec![Offer::Initialize, Offer::Clone];
                "There is no Git repository here yet. Initialize one to keep every version of your files, or clone one that is somewhere else."
            }
        };
        self.notes = vec![note.to_owned()];
    }

    /// What git is in the middle of, and how much of it is left.
    fn goes_on(&mut self, vcs: &SourceControl, repository: &RepositoryState, status: &GitStatus) {
        let operation = repository.operation;
        // The two sides have the colors that they have in the merge editor.
        let here = (status.branch_display(), Ink::Tone(Tone::Info));
        let word = |said: &str| (said.to_owned(), NAME);
        self.branch = match (operation, repository.merge_message.as_deref().and_then(merged_name)) {
            (GitOperation::Merging, Some(name)) => {
                vec![word("Merging "), (name.to_owned(), Ink::Kind(Family::Script)), word(" into "), here]
            }
            (GitOperation::Merging, None) => vec![word("Merging into "), here],
            (GitOperation::Rebasing, _) => vec![word("Rebasing")],
            (GitOperation::CherryPicking, _) => vec![word("Cherry-picking onto "), here],
            (GitOperation::Reverting, _) => vec![word("Reverting a commit on "), here],
            (GitOperation::None, _) => vec![here],
        };
        let (_, all, left) = count_changes(status);
        // How many a file has isn't known for one that isn't a text.
        let counts: Option<usize> = vcs.conflicts_left(repository).into_iter().map(|(_, count)| count.map(|(left, _)| left)).sum();
        let place = format!("in {left} of {}", counted(all, "file"));
        self.says = match (left, counts) {
            (0, _) => ("All conflicts are resolved".to_owned(), Tone::Neutral),
            (_, Some(0)) => ("Everything is decided and not saved yet".to_owned(), Tone::Warning),
            (_, Some(count)) => (format!("{} left {place}", counted(count, "conflict")), Tone::Warning),
            (_, None) => (format!("Conflicts left {place}"), Tone::Warning),
        };
        self.aborts = Some(operation);
    }

    fn commits(&mut self, vcs: &SourceControl, operation: GitOperation) {
        let commit = vcs.commit_box();
        let is_plain = operation == GitOperation::None;
        // Git has the messages of the commits that it takes over.
        let has_message = is_plain || operation == GitOperation::Merging;
        if has_message && commit.conflict_count == 0 {
            self.message = Some(commit.placeholder.clone());
        }
        let without = [(commit.no_verify, "without hooks"), (commit.sign_off, "with a sign-off")];
        let ways: Vec<&str> = without.into_iter().filter(|(is_so, _)| *is_so).map(|(_, said)| said).collect();
        let tip = if ways.is_empty() { String::new() } else { format!("Commits {}", ways.join(" and ")) };
        let is_off = if has_message { !commit.ready } else { commit.conflict_count > 0 };
        let why_not = match (commit.conflict_count, commit.change_count) {
            _ if !is_off => "",
            (1.., _) => "Resolve the conflicts first",
            (0, 0) => "Nothing has changed since the last commit",
            _ => "Stage the files first that belong into it",
        };
        self.commit = Some(Commit {
            text: if has_message { commit.button_label } else { operation.continue_label().to_owned() },
            is_off,
            why_not,
            tip,
            goes_on: (!has_message).then_some(operation),
            has_ways: is_plain,
        });
    }
}

/// How far the branch is from what it follows.
fn distance(repository: &RepositoryState, status: &GitStatus) -> String {
    let (ahead, behind) = (status.ahead as usize, status.behind as usize);
    match (status.branch.is_some(), repository.has_remote, status.upstream.is_some()) {
        _ if status.commit.is_none() => "no commits yet".to_owned(),
        (false, ..) => "not on a branch".to_owned(),
        (true, false, _) => String::new(),
        (true, true, false) => "not published yet".to_owned(),
        (true, true, true) => match (ahead, behind) {
            (0, 0) => "nothing to push or pull".to_owned(),
            (_, 0) => format!("{} to push, none to pull", counted(ahead, "commit")),
            (0, _) => format!("{} to pull, none to push", counted(behind, "commit")),
            _ => format!("{} to push, {behind} to pull", counted(ahead, "commit")),
        },
    }
}

fn distance_in_short(status: &GitStatus) -> String {
    match (status.ahead, status.behind) {
        (0, 0) => "up to date".to_owned(),
        (ahead, 0) => format!("{ahead} to push"),
        (0, behind) => format!("{behind} to pull"),
        (ahead, behind) => format!("{ahead} to push, {behind} to pull"),
    }
}

fn sync_tip(status: &GitStatus) -> String {
    let (ahead, behind) = (status.ahead as usize, status.behind as usize);
    match (status.upstream.is_some(), ahead, behind) {
        (false, ..) => "Publish the Branch".to_owned(),
        (_, 0, 0) => "Pull and Push".to_owned(),
        (_, _, 0) => format!("Push {}", counted(ahead, "Commit")),
        (_, 0, _) => format!("Pull {}", counted(behind, "Commit")),
        _ => format!("Pull {} and Push {ahead}", counted(behind, "Commit")),
    }
}

/// What is wrong with the length of the line that has the caret, for a first line and for the others.
pub(super) fn too_long(message: &str, caret: usize, [subject, line]: [usize; 2]) -> Option<String> {
    let most = if caret == 0 { subject } else { line };
    let over = message.split('\n').nth(caret)?.trim_end().chars().count().checked_sub(most).filter(|&over| over > 0)?;
    let characters = if over == 1 { "character" } else { "characters" };
    Some(format!("{over} {characters} over {most} in this line"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_way_to_the_remote_is_said_in_words() {
        let mut repository = RepositoryState::new("yard".into());
        repository.has_remote = true;
        let mut status = GitStatus::empty("yard");
        assert_eq!(distance(&repository, &status), "no commits yet");
        status.commit = Some("1".to_owned());
        assert_eq!(distance(&repository, &status), "not on a branch");
        status.branch = Some("main".to_owned());
        assert_eq!((distance(&repository, &status), sync_tip(&status)), ("not published yet".into(), "Publish the Branch".into()));
        status.upstream = Some("origin/main".to_owned());
        for (ahead, behind, says, in_short, tip) in [
            (0, 0, "nothing to push or pull", "up to date", "Pull and Push"),
            (2, 0, "2 commits to push, none to pull", "2 to push", "Push 2 Commits"),
            (0, 1, "1 commit to pull, none to push", "1 to pull", "Pull 1 Commit"),
            (1, 3, "1 commit to push, 3 to pull", "1 to push, 3 to pull", "Pull 3 Commits and Push 1"),
        ] {
            (status.ahead, status.behind) = (ahead, behind);
            assert_eq!([distance(&repository, &status), distance_in_short(&status), sync_tip(&status)], [says, in_short, tip]);
        }
        repository.has_remote = false;
        assert_eq!(distance(&repository, &status), "");
    }
}
