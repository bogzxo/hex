//! Go: to a file, a name, a problem, or back to where one was.

use super::NO_FILE;
use super::row::{Row, does, line, opens, run};
use super::state::MenuState;
use crate::bridge::AppAction;

pub(super) fn rows(state: &MenuState) -> Vec<Row> {
    let in_file = |row: Row| row.off_unless(state.file.is_open, NO_FILE);
    let to_problem = |row: Row| row.off_unless(state.problems > 0, "no problems");
    let to_change = |row: Row| in_file(row).off_unless(state.git.is_some(), super::NO_REPOSITORY);
    let to_tab = |row: Row| row.off_unless(state.open_tabs > 1, "no other tabs");
    let [back, forward] = state.can_go;
    vec![
        run("Back", "places.back").off_unless(back, "no previous location"),
        run("Forward", "places.forward").off_unless(forward, "no next location"),
        run("Last Edit Location", "places.last_edit"),
        line(),
        does("Go to File...", AppAction::OpenQuickOpen),
        in_file(does("Go to Line...", AppAction::OpenGoToLine)),
        in_file(does("Go to Symbol...", AppAction::OpenGoToSymbol)),
        does("Go to All...", AppAction::GoToAll),
        line(),
        in_file(does("Go to Definition", AppAction::GoToDefinition)),
        in_file(run("Peek Definition", "editor.peek_definition")),
        in_file(does("Find All References", AppAction::FindReferences)),
        in_file(run("Go to Implementation", "lsp.go_to_implementation")),
        in_file(opens("Call and Type Hierarchy", hierarchy())),
        line(),
        to_problem(run("Next Problem", "dawn.next_problem")),
        to_problem(run("Previous Problem", "dawn.prev_problem")),
        to_change(run("Next Change", "diff.next_change")),
        to_change(run("Previous Change", "diff.prev_change")),
        line(),
        to_tab(does("Next Tab", AppAction::NextTab)),
        to_tab(does("Previous Tab", AppAction::PrevTab)),
        opens("Bookmarks", bookmarks(state)),
    ]
}

fn hierarchy() -> Vec<Row> {
    vec![
        run("Declaration", "lsp.go_to_declaration").named("Go to Declaration"),
        run("Type Definition", "lsp.go_to_type_definition").named("Go to Type Definition"),
        line(),
        run("Incoming Calls", "editor.callers").named("Show Incoming Calls"),
        run("Outgoing Calls", "editor.called").named("Show Outgoing Calls"),
        run("Supertypes", "editor.supertypes").named("Show Supertypes"),
        run("Subtypes", "editor.subtypes").named("Show Subtypes"),
        line(),
        run("Show Hover", "lsp.hover"),
    ]
}

fn bookmarks(state: &MenuState) -> Vec<Row> {
    vec![
        run("Toggle", "dawn.bookmark_toggle").named("Toggle Bookmark").off_unless(state.file.has_path, NO_FILE),
        run("Next", "dawn.bookmark_next").named("Next Bookmark"),
        run("Previous", "dawn.bookmark_prev").named("Previous Bookmark"),
        run("List...", "dawn.bookmark_list").named("List Bookmarks"),
        line(),
        run("Clear All", "dawn.bookmark_clear").named("Clear Bookmarks"),
    ]
}
