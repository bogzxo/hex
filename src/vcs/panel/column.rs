//! What stands above the lines of the panel, and where: the branch and how far it is from its remote, the message and the button
//! that commits. While git is in the middle of a merge or a rebase, it says how that goes on instead.

use std::sync::LazyLock;

use horizon_core::Rect;
use horizon_graphics::Font;
use horizon_syntax::SyntaxKind;
use horizon_ui::controls::Tool;
use horizon_ui::look::parts::{self, Face};
use horizon_ui::look::{Family, Icon, Ink, Variant, height, icon, line, space, text};
use horizon_ui::theme::Tone;

use super::entries::active;
use crate::vcs::merge::GitOperation;
use crate::vcs::status::GitStatus;
use crate::vcs::view::count_changes;
use crate::vcs::{RepositoryState, SourceControl, merged_name};
use crate::words::counted;

pub(super) static WORDS: LazyLock<Font> = LazyLock::new(Font::ui);

/// The ids of the icons in the head.
pub(super) const SYNC: &str = "sync";
pub(super) const REFRESH: &str = "refresh";
pub(super) const MORE: &str = "more";

/// How high the row of the branch is.
const BRANCH: f32 = 28.0;
/// The same while git is in the middle of something, which takes two rows that belong together.
const ROW: f32 = 22.0;
/// The ink of the names.
const NAME: Ink = Ink::Code(SyntaxKind::Name);
/// The keys that commit.
pub(super) const COMMIT_KEYS: &str = "Ctrl+Enter";
/// The files below keep the larger part of the panel.
const MESSAGE_SHARE: f32 = 0.4;

/// A button in words where there is no repository.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Offer {
    Initialize,
    Clone,
}

impl Offer {
    pub(super) const fn text(self) -> &'static str {
        match self {
            Self::Initialize => "Initialize Repository",
            Self::Clone => "Clone Repository...",
        }
    }
}

/// The button that commits, or goes on with what git is in the middle of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Commit {
    pub(super) text: String,
    pub(super) is_off: bool,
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
            let sync = Tool::new(SYNC, "").with_icon(Some(Icon::CLOUD)).with_tip(sync_tip(status)).off(busy.is_some());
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
        let tip = match (commit.conflict_count, ways.is_empty()) {
            (1.., _) => "Resolve the conflicts first".to_owned(),
            (0, true) => String::new(),
            (0, false) => format!("Commits {}", ways.join(" and ")),
        };
        self.commit = Some(Commit {
            text: if has_message { commit.button_label } else { operation.continue_label().to_owned() },
            is_off: if has_message { !commit.ready } else { commit.conflict_count > 0 },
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

/// What the places depend on beside the column.
pub(super) struct Room<'a> {
    pub(super) bounds: Rect,
    /// How high the message wants to be at a width, and at most.
    pub(super) message: &'a dyn Fn(f32, f32) -> f32,
    /// Whether there is something to say about the message, below it.
    pub(super) has_note: bool,
    pub(super) has_search: bool,
    /// How high the card at the bottom is at a width.
    pub(super) card: Option<&'a dyn Fn(f32) -> f32>,
    pub(super) tools: f32,
}

/// Where everything is. What isn't there has no size.
#[derive(Clone, Debug, Default)]
pub(super) struct Places {
    pub(super) head: Rect,
    pub(super) tools: Rect,
    pub(super) branch: Rect,
    pub(super) notes: Vec<(Rect, String)>,
    pub(super) offers: Vec<(Offer, Rect)>,
    pub(super) message: Rect,
    pub(super) message_note: Rect,
    pub(super) commit: Rect,
    pub(super) ways: Rect,
    pub(super) abort: Rect,
    /// The line above the list.
    pub(super) rule: Option<f32>,
    pub(super) search: Rect,
    pub(super) list: Rect,
    pub(super) card: Rect,
}

impl Column {
    pub(super) fn places(&self, room: &Room) -> Places {
        let bounds = room.bounds;
        let (x, wide) = (bounds.x + space::EDGE, (bounds.width - space::EDGE * 2.0).max(0.0));
        let mut places = Places { head: Rect::new(bounds.x, bounds.y, bounds.width, height::HEAD), ..Places::default() };
        let tools = room.tools.min(wide);
        let above = (height::HEAD - height::BUTTON) * 0.5;
        places.tools = Rect::new(bounds.right() - space::INNER - tools, bounds.y + above, tools, height::BUTTON);
        let mut y = places.head.bottom();
        if self.aborts.is_some() {
            places.branch = Rect::new(x, y, wide, ROW * 2.0);
            y += ROW * 2.0 + space::NEAR;
        } else if !self.branch.is_empty() {
            // Its hover reaches a little out of the text, so that the text itself stands below the title.
            places.branch = Rect::new(x - space::INNER, y, wide + space::INNER * 2.0, BRANCH);
            y += BRANCH;
        }
        let high = WORDS.line_height(text::SIDE).round();
        for note in &self.notes {
            y += space::TIGHT;
            for line in WORDS.wrap(note, text::SIDE, wide.max(60.0)) {
                places.notes.push((Rect::new(x, y, wide, high), note[line].trim_end().to_owned()));
                y += high;
            }
            y += space::TIGHT;
        }
        for &offer in &self.offers {
            y += space::NEAR;
            places.offers.push((offer, Rect::new(x, y, wide, height::BUTTON)));
            y += height::BUTTON;
        }
        if self.message.is_some() {
            y += space::TIGHT;
            places.message = Rect::new(x, y, wide, (room.message)(wide, bounds.height * MESSAGE_SHARE));
            y = places.message.bottom();
            if room.has_note {
                places.message_note = Rect::new(x, y + space::TIGHT, wide, high);
                y = places.message_note.bottom();
            }
        }
        if let Some(commit) = &self.commit {
            y += if self.message.is_some() { space::GAP } else { space::NEAR };
            let mut end = x + wide;
            if commit.has_ways {
                places.ways = Rect::new(end - height::BUTTON, y, height::BUTTON, height::BUTTON);
                end = places.ways.x - line::THIN;
            }
            if self.aborts.is_some() {
                let abort = parts::button_width(&WORDS, Face::text("Abort"), Variant::Secondary).min(wide * 0.4);
                places.abort = Rect::new(end - abort, y, abort, height::BUTTON);
                end = places.abort.x - space::NEAR;
            }
            places.commit = Rect::new(x, y, (end - x).max(0.0), height::BUTTON);
            y += height::BUTTON + space::EDGE - 1.0;
            places.rule = Some(y);
            y += space::NEAR;
        }
        if room.has_search {
            y += space::TIGHT;
            places.search = Rect::new(x, y, wide, height::BUTTON);
            y += height::BUTTON + space::TIGHT;
        }
        let mut bottom = bounds.bottom();
        if let Some(card) = room.card {
            let wide = (bounds.width - space::INNER * 2.0).max(0.0);
            let high = card(wide).min((bottom - y - space::INNER).max(0.0));
            places.card = Rect::new(bounds.x + space::INNER, bottom - space::INNER - high, wide, high);
            bottom = places.card.y - space::INNER;
        }
        places.list = Rect::new(bounds.x, y, bounds.width, (bottom - y).max(0.0));
        places
    }
}

/// The icon and the words in the row of the branch.
pub(super) fn branch_parts(branch: Rect) -> [Rect; 2] {
    let sign = Rect::new(branch.x + space::INNER, branch.y, icon::USUAL, branch.height);
    let x = sign.right() + space::INNER;
    [sign, Rect::new(x, branch.y, (branch.right() - space::INNER - x).max(0.0), branch.height)]
}

/// The two rows of what git is in the middle of.
pub(super) fn rows(branch: Rect) -> [Rect; 2] {
    [0.0, ROW].map(|down| Rect::new(branch.x, branch.y + down, branch.width, ROW))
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
