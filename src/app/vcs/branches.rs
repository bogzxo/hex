//! Branches, tags and what git is in the middle of: the lists to pick from, the names to type, and the offers when git
//! refuses.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use horizon::ui::commands::Choice;
use horizon::ui::dialogs::{Dialog, DialogChoice};
use horizon::ui::{Action, WidgetId};

use super::super::HexApp;
use super::super::dawn_extras::DawnPick;
use super::refused::About;
use crate::vcs::{BranchPick, GitOperation, GitTag, NameFor, RefKind, Refs, RepositoryState, SourceControlAction};

/// A list that didn't come by then doesn't open any more, since the user does something else by now.
const LONGEST_WAIT: Duration = Duration::from_secs(10);
pub(super) const CANCEL: &str = "Cancel";
const WIDTH: f32 = 540.0;
/// How wide the files and git's words are in it.
const INSIDE: f32 = 484.0;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum List {
    Branches(BranchPick),
    TagsToDelete,
}

impl List {
    /// How often each part of this list was read in a repository.
    fn serials(self, repo: &RepositoryState) -> Vec<u64> {
        match self {
            Self::Branches(BranchPick::Switch) => vec![repo.branches_serial, repo.tags_serial],
            Self::Branches(_) => vec![repo.branches_serial],
            Self::TagsToDelete => vec![repo.tags_serial],
        }
    }
}

fn heading(text: &str) -> (Choice, DawnPick) {
    let mut row = Choice::new("b", text);
    row.header = true;
    (row, DawnPick::Nothing)
}

fn tag_row(tag: &GitTag, action: SourceControlAction) -> (Choice, DawnPick) {
    let mut row = Choice::new("b", tag.name.clone());
    row.detail = format!("{}  {}", tag.when, tag.subject);
    row.icon = "tag".to_owned();
    (row, DawnPick::Git(action))
}

/// A list that opens as soon as git has read it anew.
pub(super) struct Waiting {
    repo: PathBuf,
    list: List,
    serials: Vec<u64>,
    since: Instant,
}

impl Waiting {
    pub(super) fn gives_up_in(&self) -> Duration {
        LONGEST_WAIT.saturating_sub(self.since.elapsed())
    }
}

/// A card with ways to go on.
pub(super) struct Offer {
    pub(super) widget: WidgetId,
    ways: Vec<(String, SourceControlAction)>,
    /// The files it is about and git's words, with the widget they are in.
    pub(super) about: Option<(WidgetId, About)>,
    /// What had the keyboard before.
    previous: Option<WidgetId>,
}

/// What a person means by a name with spaces in it, which git doesn't take.
fn as_a_ref(typed: &str) -> String {
    typed.split_whitespace().collect::<Vec<_>>().join("-")
}

impl HexApp {
    /// Runs the commands about branches, tags and what git is in the middle of. Whether `id` was one of them.
    pub(super) fn vcs_run_branch_command(&mut self, id: &str) -> bool {
        let list = match id {
            "vcs.switch_branch" => List::Branches(BranchPick::Switch),
            "vcs.merge_branch" => List::Branches(BranchPick::Merge),
            "vcs.rebase_branch" => List::Branches(BranchPick::Rebase),
            "vcs.delete_branch" => List::Branches(BranchPick::Delete),
            "vcs.delete_tag" => List::TagsToDelete,
            "vcs.new_branch" | "vcs.rename_branch" | "vcs.new_tag" | "vcs.continue" | "vcs.abort" => {
                let Some(repo) = self.vcs_root_or_say_so() else { return true };
                match id {
                    "vcs.new_branch" => self.vcs_ask_for_name(repo, NameFor::Branch { at: None }),
                    "vcs.new_tag" => self.vcs_ask_for_name(repo, NameFor::Tag { at: None }),
                    "vcs.rename_branch" => match self.vcs_branch_of(&repo) {
                        Some(from) => self.vcs_ask_for_name(repo, NameFor::Rename { from }),
                        None => self.set_status("No branch is checked out here.", true),
                    },
                    _ => self.vcs_go_on_or_abort(repo, id == "vcs.continue"),
                }
                return true;
            }
            _ => return false,
        };
        let Some(repo) = self.vcs_root_or_say_so() else { return true };
        let mut vcs = self.vcs.borrow_mut();
        let known = vcs.repositories().iter().find(|state| state.root == repo).map(|state| list.serials(state));
        let which = match list {
            List::Branches(BranchPick::Switch) => Refs::All,
            List::Branches(_) => Refs::Branches,
            List::TagsToDelete => Refs::Tags,
        };
        vcs.request_refs(repo.clone(), which);
        drop(vcs);
        let serials = known.unwrap_or_else(|| vec![0; 2]);
        self.vcs_state.list = Some(Waiting { repo, list, serials, since: Instant::now() });
        true
    }

    fn vcs_root_or_say_so(&mut self) -> Option<PathBuf> {
        let root = self.vcs_active_repo_root();
        if root.is_none() {
            self.set_status("No Git repository is open.", true);
        }
        root
    }

    fn vcs_branch_of(&self, repo: &PathBuf) -> Option<String> {
        let vcs = self.vcs.borrow();
        let state = vcs.repositories().iter().find(|state| state.root == *repo)?;
        state.status.as_ref()?.branch.clone()
    }

    /// Opens the list that was asked for once it is there.
    pub(super) fn vcs_open_list_when_ready(&mut self) {
        let Some(waiting) = &self.vcs_state.list else { return };
        let (repo, list) = (waiting.repo.clone(), waiting.list);
        let vcs = self.vcs.borrow();
        let state = vcs.repositories().iter().find(|state| state.root == repo);
        let is_ready =
            state.is_some_and(|state| list.serials(state).iter().zip(&waiting.serials).all(|(now, before)| now != before));
        if !is_ready && waiting.since.elapsed() < LONGEST_WAIT {
            return;
        }
        let tags = state.map(|state| state.tags.clone()).unwrap_or_default();
        drop(vcs);
        self.vcs_state.list = None;
        if !is_ready {
            return;
        }

        let on = self.vcs_branch_of(&repo).unwrap_or_else(|| "HEAD".to_owned());
        let (title, none) = match list {
            List::Branches(BranchPick::Switch) => ("Select a branch or tag to switch to".to_owned(), ""),
            List::Branches(BranchPick::Merge) => (format!("Select a branch to merge into {on}"), "There is no other branch to merge."),
            List::Branches(BranchPick::Rebase) => (format!("Select a branch to rebase {on} onto"), "There is no other branch to rebase onto."),
            List::Branches(BranchPick::Delete) => ("Select a branch to delete".to_owned(), "There is no other branch to delete."),
            List::TagsToDelete => ("Select a tag to delete here, the remote keeps its own".to_owned(), "There is no tag here."),
        };
        let mut rows = Vec::new();
        if list == List::Branches(BranchPick::Switch) {
            let mut new = Choice::new("b", "New Branch...");
            new.detail = format!("starts at {on}");
            new.icon = "add".to_owned();
            let name = NameFor::Branch { at: None };
            rows.push((new, DawnPick::Git(SourceControlAction::AskForName { repo: repo.clone(), name })));
        }
        if let List::Branches(pick) = list {
            let (there, mut here): (Vec<_>, Vec<_>) =
                self.vcs.borrow_mut().branch_choices(&repo, pick).into_iter().partition(|branch| branch.remote);
            here.sort_by_key(|branch| !branch.current);
            for (name, group) in [("Branches", here), ("Remote Branches", there)] {
                if !group.is_empty() {
                    rows.push(heading(name));
                }
                for branch in group {
                    let mut row = Choice::new("b", branch.name);
                    // The heading says already where a remote one is.
                    let when = if branch.remote { String::new() } else { branch.where_ };
                    row.detail = [when, branch.subject].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join("  ");
                    row.icon = branch.icon.to_owned();
                    rows.push((row, branch.action.map_or(DawnPick::Nothing, DawnPick::Git)));
                }
            }
            if pick == BranchPick::Switch && !tags.is_empty() {
                rows.push(heading("Tags"));
                let switch = |tag: &GitTag| SourceControlAction::SwitchBranch { repo: repo.clone(), name: tag.name.clone(), kind: RefKind::Tag };
                rows.extend(tags.iter().map(|tag| tag_row(tag, switch(tag))));
            }
        } else {
            let delete = |tag: &GitTag| SourceControlAction::DeleteTag { repo: repo.clone(), name: tag.name.clone() };
            rows.extend(tags.iter().map(|tag| tag_row(tag, delete(tag))));
        }
        if rows.is_empty() {
            return self.set_status(none, false);
        }
        self.dawn_pick(&title, rows);
    }

    /// Does what was picked or commanded, and offers a way on if git refuses it.
    pub(in crate::app) fn vcs_do(&mut self, action: SourceControlAction) {
        if matches!(action, SourceControlAction::SyncNow { asks_again: false, .. }) {
            self.settings.borrow_mut().git_confirm_sync = false;
            self.session_state.controller.mark_dirty();
        }
        let mut vcs = self.vcs.borrow_mut();
        self.vcs_state.failures_before = Some(vcs.failures());
        vcs.dispatch(action);
    }

    pub(super) fn vcs_ask_to_sync(&mut self, repo: PathBuf) {
        let on = self.vcs_branch_of(&repo).unwrap_or_else(|| "HEAD".to_owned());
        let way = |label: &str, asks_again| (label.to_owned(), SourceControlAction::SyncNow { repo: repo.clone(), asks_again });
        let ways = vec![way("Sync", true), way("Sync, Don't Ask Again", false)];
        let text = "This pulls the commits of the remote, then pushes yours.";
        self.vcs_offer(&format!("Sync {on}?"), text, ways, CANCEL, None);
    }

    pub(super) fn vcs_ask_for_name(&mut self, repo: PathBuf, name: NameFor) {
        let on = self.vcs_branch_of(&repo).unwrap_or_else(|| "HEAD".to_owned());
        let start = |at: &Option<String>| at.as_ref().map_or(on, |hash| hash.chars().take(8).collect());
        let (title, message, initial) = match &name {
            NameFor::Branch { at } => ("New Branch".to_owned(), format!("It starts at {} and is switched to.", start(at)), String::new()),
            NameFor::Tag { at } => ("New Tag".to_owned(), format!("It marks {}.", start(at)), String::new()),
            NameFor::Rename { from } => (format!("Rename {from}"), "The remote keeps the old name.".to_owned(), from.clone()),
        };
        self.terminal_ask_for_git_name(repo, name, title, message, initial);
    }

    /// The name that was typed.
    pub(in crate::app) fn vcs_named(&mut self, repo: PathBuf, name: NameFor, typed: &str) {
        let typed = as_a_ref(typed);
        if typed.is_empty() {
            return;
        }
        let action = match name {
            NameFor::Branch { at } => SourceControlAction::CreateBranch { repo, name: typed, at },
            NameFor::Tag { at } => SourceControlAction::CreateTag { repo, name: typed, message: None, at },
            NameFor::Rename { from } if from == typed => return,
            NameFor::Rename { from } => SourceControlAction::RenameBranch { repo, from, to: typed },
        };
        self.vcs_do(action);
    }

    fn vcs_go_on_or_abort(&mut self, repo: PathBuf, goes_on: bool) {
        let operation = self.vcs.borrow().repositories().iter().find(|state| state.root == repo).map(|state| state.operation);
        let operation = operation.unwrap_or_default();
        if operation == GitOperation::None {
            return self.set_status("Git isn't in the middle of a merge, a rebase, a cherry-pick or a revert.", false);
        }
        if goes_on {
            return self.vcs_do(SourceControlAction::ContinueOperation { repo, operation });
        }
        let abort = (operation.abort_label().to_owned(), SourceControlAction::AbortOperation { repo, operation });
        self.vcs_offer(&format!("{}?", operation.abort_label()), operation.abort_warning(), vec![abort], CANCEL, None);
    }

    /// Git refused what the user wanted from a list or a command, and there is something to do about it. If changes are
    /// in a stash after it, the card comes wherever it was started from.
    pub(super) fn vcs_offer_when_refused(&mut self) {
        if self.vcs_state.offer.is_some() {
            return;
        }
        let vcs = self.vcs.borrow();
        let count = vcs.failures();
        if count == self.vcs_state.failures_seen {
            return;
        }
        let failure = vcs.last_failure().cloned();
        drop(vcs);
        self.vcs_state.failures_seen = count;
        let was_asked = self.vcs_state.failures_before.take_if(|before| *before != count).is_some();
        let Some(failure) = failure.filter(|failure| !failure.actions.is_empty()) else { return };
        if !was_asked && !failure.keeps_a_stash {
            return;
        }
        let ways = failure.actions.iter().map(|way| (way.label.clone(), way.action.clone())).collect();
        let heading = failure.title.clone().unwrap_or_else(|| format!("\"{}\" was refused", failure.doing));
        let no = if failure.keeps_a_stash { "Close" } else { CANCEL };
        // The card says it.
        let notice = self.vcs.borrow().last_notice().map(|notice| notice.text.clone());
        self.shell_take_back(&notice.into_iter().collect::<Vec<_>>());
        self.vcs_offer(&heading, &failure.why, ways, no, About::of(&failure));
    }

    pub(super) fn vcs_offer(
        &mut self,
        heading: &str,
        message: &str,
        ways: Vec<(String, SourceControlAction)>,
        no: &str,
        about: Option<About>,
    ) {
        if self.vcs_state.offer.is_some() {
            return;
        }
        let loses = |action: &SourceControlAction| {
            matches!(action, SourceControlAction::DeleteBranch { .. } | SourceControlAction::AbortOperation { .. } | SourceControlAction::Discard { .. })
        };
        let mut choices: Vec<_> = ways.iter().map(|(label, action)| DialogChoice::new(label.clone()).risky(loses(action))).collect();
        choices.push(DialogChoice::new(no));
        let previous = self.ui.focused();
        let mut dialog = Dialog::new(heading.to_owned(), message.to_owned(), choices).with_card_width(WIDTH);
        dialog.set_body_tab_stops(about.is_some());
        let widget = self.ui.add(dialog);
        let about = about.map(|about| (self.vcs_add_about(widget, &about, INSIDE), about));
        let z = self.popup_next_z();
        self.ui.set_z(widget, z);
        self.ui.set_modal(widget, true);
        self.ui.set_keyboard_focus(Some(widget));
        self.vcs_state.offer = Some(Offer { widget, ways, about, previous });
    }

    /// The answer to an offer. Whether `widget` was it. Everything but its buttons and links is a no.
    pub(in crate::app) fn vcs_offer_answered(&mut self, widget: WidgetId, action: &Action) -> bool {
        let is_own = |offer: &mut Offer| {
            offer.widget == widget || offer.about.as_ref().is_some_and(|(text, _)| *text == widget)
        };
        let Some(mut offer) = self.vcs_state.offer.take_if(is_own) else { return false };
        if let Some((text, about)) = offer.about.as_mut().filter(|(text, _)| *text == widget) {
            let Some(diff) = self.vcs_about_pressed(offer.widget, *text, about, INSIDE, action) else {
                self.vcs_state.offer = Some(offer);
                return true;
            };
            self.vcs_offer_close(&offer);
            self.vcs_do(diff);
            return true;
        }
        let way = match action {
            Action::Submitted(button) => offer.ways.iter().find(|(label, _)| label == button).map(|(_, way)| way.clone()),
            Action::Custom(name) if name == "dialog.cancel" || name == "dialog.closed" => None,
            _ => {
                self.vcs_state.offer = Some(offer);
                return true;
            }
        };
        self.vcs_offer_close(&offer);
        if let Some(way) = way {
            self.vcs_do(way);
        }
        true
    }

    fn vcs_offer_close(&mut self, offer: &Offer) {
        self.ui.dismiss(offer.widget);
        self.ui.set_keyboard_focus(offer.previous);
    }
}
