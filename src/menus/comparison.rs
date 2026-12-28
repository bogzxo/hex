//! The menus of a comparison and of a merge.

use std::path::PathBuf;

use horizon_ui::compare::CompareLook;
use horizon_ui::menus::MenuEntries;

use super::row::{KeysOf, Row, does, entries_of, line, run};
use crate::bridge::AppAction;
use crate::editor::ChangeAction;

/// What the menu of a right click in a comparison depends on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ComparisonMenu {
    /// What can be done with one change here, and whether the click was on one.
    pub actions: Vec<ChangeAction>,
    pub on_change: bool,
    pub has_selection: bool,
    /// The side that was clicked can be edited.
    pub can_type: bool,
    pub look: CompareLook,
    pub has_file: bool,
}

/// What the menu at the end of the row of tabs depends on while a comparison is in the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ComparisonOptions {
    pub look: CompareLook,
    /// The row has no room for the two ways to show it.
    pub is_narrow: bool,
    pub has_file: bool,
    /// Whether there is something to save, `None` where neither side can be edited.
    pub can_save: Option<bool>,
}

/// What the same menu depends on while a merge is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeOptions {
    /// What the own side and the other one are called.
    pub sides: [String; 2],
    /// How many conflicts aren't decided.
    pub open: usize,
    pub shows_base: bool,
    /// The row of tabs has no room for all of the tools.
    pub is_narrow: bool,
    pub has_changes: bool,
    pub file: PathBuf,
}

fn look(look: CompareLook, with_unified: bool) -> [Row; 3] {
    [
        run("Unified View", "diff.toggle_mode").checked(look.unified).only_if(with_unified),
        run("Ignore Whitespace at Line Ends", "diff.toggle_whitespace").checked(look.ignore_space),
        run("Collapse Unchanged Lines", "diff.toggle_unchanged").checked(look.hide_unchanged),
    ]
}

fn open_file(has_file: bool) -> Row {
    run("Open File", "diff.open_file").off_unless(has_file, "it has no file")
}

#[must_use]
pub fn of_comparison_options(facts: &ComparisonOptions, keys_of: KeysOf<'_, AppAction>) -> MenuEntries<AppAction> {
    let mut rows = Vec::from(look(facts.look, facts.is_narrow));
    rows.extend([
        line(),
        open_file(facts.has_file),
        does("Save", AppAction::SaveActive).only_if(facts.can_save.is_some()).off_unless(facts.can_save == Some(true), "nothing to save"),
    ]);
    entries_of(rows, keys_of)
}

#[must_use]
pub fn of_merge_options(facts: &MergeOptions, keys_of: KeysOf<'_, AppAction>) -> MenuEntries<AppAction> {
    let [mine, theirs] = &facts.sides;
    let rest = |side: &str, id: &str| run(format!("Take {side} for the Rest"), id).off_unless(facts.open > 0, "no conflicts left");
    let rows = vec![
        run("Show Base", "vcs.merge.base").checked(facts.shows_base).only_if(facts.is_narrow),
        line(),
        run(format!("Both, {mine} First"), "vcs.merge.accept_both").keys("Alt+3"),
        run(format!("Both, {theirs} First"), "vcs.merge.accept_both_theirs_first").keys("Alt+4"),
        run("Start This Conflict Over", "vcs.merge.reset"),
        line(),
        rest(mine, "vcs.merge.rest_current"),
        rest(theirs, "vcs.merge.rest_incoming"),
        run("Start the File Over", "vcs.merge.start_over").off_unless(facts.has_changes, "nothing is decided yet"),
        line(),
        does("Open File", AppAction::OpenFile(facts.file.clone())),
    ];
    entries_of(rows, keys_of)
}

#[must_use]
pub fn of_comparison(facts: &ComparisonMenu, keys_of: KeysOf<'_, AppAction>) -> MenuEntries<AppAction> {
    let selected = |row: Row| row.off_unless(facts.has_selection, "nothing is selected");
    let typed = |row: Row| row.off_unless(facts.can_type, "this side can't be changed");
    let mut rows: Vec<_> = facts.actions.iter().map(|action| {
        let (label, command) = match action {
            ChangeAction::Stage => ("Stage Change", "vcs.stage_change"),
            ChangeAction::Unstage => ("Unstage Change", "vcs.unstage_change"),
            ChangeAction::Revert => ("Revert Change", "vcs.revert_change"),
        };
        run(label, command).off_unless(facts.on_change, "there is no change here")
    }).collect();
    rows.extend([
        line(),
        run("Previous Change", "diff.prev_change"),
        run("Next Change", "diff.next_change"),
        line(),
        typed(selected(run("Cut", "edit.cut").keys("Ctrl+X"))),
        selected(run("Copy", "edit.copy").keys("Ctrl+C")),
        typed(run("Paste", "edit.paste").keys("Ctrl+V")),
        run("Select All", "edit.select_all"),
        line(),
    ]);
    rows.extend(look(facts.look, true));
    rows.extend([line(), open_file(facts.has_file)]);
    entries_of(rows, keys_of)
}
