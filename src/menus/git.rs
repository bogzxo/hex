//! Git: how the repository stands, and what can be done with it.

use horizon_ui::theme::Tone;

use super::row::{Row, does, head, line, opens, run};
use super::state::{GitState, MenuState};
use super::{NO_FILE, NO_REPOSITORY};
use crate::bridge::{AppAction, SidebarView};
use crate::vcs::GitOperation;
use crate::words::counted;

pub(super) fn rows(state: &MenuState) -> Vec<Row> {
    let nowhere = GitState::default();
    let git = state.git.as_ref().unwrap_or(&nowhere);
    let here = |row: Row| row.off_unless(state.git.is_some(), NO_REPOSITORY);
    let remote = |row: Row| here(row).off_unless(git.has_remote, "no remote");
    let commits = |count: u32, none: &str| if count == 0 { none.to_owned() } else { counted(count as usize, "commit") };
    let changes = match (git.staged, git.changed) {
        (0, 0) => String::new(),
        (0, changed) => format!("{changed} changed"),
        (staged, _) => format!("{staged} staged"),
    };
    let to_push = if git.ahead == 0 { Tone::Neutral } else { Tone::Accent };
    let mut rows = Vec::new();
    if git.operation != GitOperation::None {
        rows.extend(underway(git));
    }
    rows.extend([
        does("Show Changes", AppAction::ShowSidebarView(SidebarView::SourceControl)).only_here(),
        here(run("Commit...", "vcs.commit")).off_unless(git.changed > 0, "nothing changed").end(changes),
        line(),
        remote(run("Pull", "vcs.pull")).end(commits(git.behind, "nothing new")),
        remote(run("Push", "vcs.push")).end_in(commits(git.ahead, "nothing new"), to_push),
        remote(run("Sync", "vcs.sync").named("Sync (Pull then Push)")),
        remote(run("Fetch", "vcs.fetch")),
        line(),
        here(run("Switch Branch...", "vcs.switch_branch")).end(git.branch.as_deref().unwrap_or("no branch")),
        here(run("New Branch...", "vcs.new_branch")),
        here(opens("Branches", branches())),
        line(),
        here(opens("This File", this_file(state)).off_unless(state.file.has_path, NO_FILE)),
        here(opens("Last Commit", last_commit())),
        here(opens("Stashes", stashes(git))).end(if git.stashes == 0 { String::new() } else { git.stashes.to_string() }),
        here(opens("Tags", tags())),
    ]);
    rows
}

/// What Git is in the middle of. These rows are only there while it is.
fn underway(git: &GitState) -> Vec<Row> {
    let left = git.conflicts;
    let conflict = |row: Row| row.off_unless(left > 0, "none is left");
    let what = match git.operation {
        GitOperation::Merging => "Merge",
        GitOperation::Rebasing => "Rebase",
        GitOperation::CherryPicking => "Cherry-Pick",
        GitOperation::Reverting => "Revert",
        GitOperation::None => "",
    };
    let of = git.other.as_deref().map_or_else(String::new, |other| format!(" of {}", other.replace('&', "&&")));
    let stands = if left == 0 { "no conflicts left".to_owned() } else { format!("{} left", counted(left, "conflict")) };
    vec![
        head(format!("{what}{of}, {stands}")),
        conflict(run("Next Conflict", "vcs.merge.next")),
        conflict(run("Previous Conflict", "vcs.merge.prev")),
        conflict(run("Accept Current Change", "vcs.merge.accept_current").keys("Alt+1")),
        conflict(run("Accept Incoming Change", "vcs.merge.accept_incoming").keys("Alt+2")),
        conflict(run("Accept Both Changes", "vcs.merge.accept_both").keys("Alt+3")),
        run("Open Merge Editor", "vcs.show_merge"),
        run(git.operation.continue_label(), "vcs.continue").named("Continue Merge or Rebase").off_unless(left == 0, "conflicts are left"),
        run(git.operation.abort_label(), "vcs.abort").named("Abort Merge or Rebase").risky(),
        line(),
    ]
}

fn branches() -> Vec<Row> {
    vec![
        run("Rename...", "vcs.rename_branch").named("Rename Branch..."),
        run("Delete...", "vcs.delete_branch").named("Delete Branch..."),
        line(),
        run("Merge a Branch...", "vcs.merge_branch"),
        run("Rebase onto a Branch...", "vcs.rebase_branch"),
        run("Interactive Rebase...", "vcs.interactive_rebase"),
    ]
}

fn this_file(state: &MenuState) -> Vec<Row> {
    vec![
        run("History", "vcs.file_history").named("Show File History"),
        run("Blame", "vcs.toggle_blame").named("Toggle Inline Blame").checked(state.shows.blame),
        run("Commit of This Line", "vcs.show_line_commit").named("Show Commit of Current Line"),
        line(),
        run("Stage Change at Cursor", "vcs.stage_change"),
        run("Revert Change at Cursor", "vcs.revert_change"),
        line(),
        run("Copy Permalink", "vcs.copy_permalink").named("Copy Permalink to Line"),
        run("Open Permalink", "vcs.open_permalink").named("Open Permalink to Line"),
    ]
}

fn last_commit() -> Vec<Row> {
    vec![
        run("Amend", "vcs.toggle_amend").named("Toggle Amend Last Commit"),
        run("Undo", "vcs.undo_commit").named("Undo Last Commit"),
    ]
}

fn stashes(git: &GitState) -> Vec<Row> {
    vec![
        run("Stash Changes", "vcs.stash_push").off_unless(git.changed > 0, "nothing changed"),
        run("Pop Latest Stash", "vcs.stash_pop").off_unless(git.stashes > 0, "nothing is stashed"),
    ]
}

fn tags() -> Vec<Row> {
    vec![run("New Tag...", "vcs.new_tag"), run("Delete Tag...", "vcs.delete_tag")]
}
