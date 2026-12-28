//! Edit: the text, and everything that changes it.

use super::row::{Row, does, line, opens, run};
use super::state::{MenuState, Workspace};
use super::{NO_FILE, NO_FOLDER, NO_SELECTION, NO_TERMINAL};
use crate::bridge::AppAction;

pub(super) fn rows(state: &MenuState) -> Vec<Row> {
    let file = &state.file;
    let in_file = |row: Row| row.off_unless(file.is_open, NO_FILE);
    let terminal = state.terminal;
    // What a terminal can do as well works on it where it has the window.
    let in_text = |row: Row, of_terminal: Row| {
        if state.workspace == Workspace::Terminal { of_terminal.off_unless(terminal.is_open, NO_TERMINAL) } else { in_file(row) }
    };
    let in_folder = |row: Row| row.off_unless(state.folder.is_some(), NO_FOLDER);
    let [can_undo, can_redo] = state.scene.map_or([file.can_undo, file.can_redo], |scene| [scene.can_undo, scene.can_redo]);
    vec![
        does("Undo", AppAction::Undo).off_unless(can_undo, "nothing to undo"),
        does("Redo", AppAction::Redo).off_unless(can_redo, "nothing to redo"),
        line(),
        in_file(run("Cut", "edit.cut").keys("Ctrl+X")),
        in_text(run("Copy", "edit.copy").keys("Ctrl+C"), run("Copy", "terminal.copy").off_unless(terminal.has_selection || !terminal.is_open, NO_SELECTION)),
        in_file(run("Copy with Syntax Highlighting", "edit.copy_with_colors")),
        in_text(run("Paste", "edit.paste").keys("Ctrl+V"), run("Paste", "terminal.paste")),
        run("Clipboard History...", "dawn.clipboard_history"),
        line(),
        in_text(does("Find...", AppAction::FindInFile), run("Find...", "terminal.find")),
        in_file(does("Replace...", AppAction::ReplaceInFile)),
        in_folder(does("Find in Files...", AppAction::OpenFindInFiles)),
        in_folder(does("Replace in Files...", AppAction::ReplaceInFiles)),
        line(),
        in_text(opens("Select", select()), opens("Select", select_in_terminal())),
        in_file(opens("Lines", lines())),
        in_file(opens("Cursors", cursors(state))),
        line(),
        in_file(run("Toggle Line Comment", "edit.toggle_comment")),
        in_file(run("Toggle Block Comment", "edit.toggle_block_comment")),
        in_file(run("Quick Fix or Refactor...", "lsp.code_actions")),
        in_file(run("Rename Symbol...", "lsp.rename")),
        in_file(does("Show Completions", AppAction::TriggerCompletion)),
        line(),
        in_file(does("Format Document", AppAction::FormatActive)),
        in_file(opens("Clean Up", clean_up())),
        opens("Snippets", snippets(state)),
    ]
}

fn select() -> Vec<Row> {
    vec![
        run("All", "edit.select_all").named("Select All"),
        run("Line", "edit.expand_selection").named("Select Line"),
        run("Word", "edit.select_word").named("Select Word"),
        run("More", "edit.grow_selection").named("Expand Selection"),
        run("Less", "edit.shrink_selection").named("Shrink Selection"),
        run("To the Bracket", "edit.select_to_bracket").named("Select to Bracket"),
    ]
}

fn select_in_terminal() -> Vec<Row> {
    vec![run("All", "terminal.select_all"), run("Output of Last Command", "terminal.select_output")]
}

fn lines() -> Vec<Row> {
    vec![
        run("Move Up", "edit.move_line_up").named("Move Line Up"),
        run("Move Down", "edit.move_line_down").named("Move Line Down"),
        run("Copy Up", "edit.copy_line_up").named("Copy Line Up"),
        run("Copy Down", "edit.copy_line_down").named("Copy Line Down"),
        run("Duplicate", "edit.duplicate_line").named("Duplicate Line"),
        run("Delete", "edit.delete_line").named("Delete Line"),
        run("Join", "edit.join_lines").named("Join Lines"),
        line(),
        run("Insert Below", "edit.open_line_below").named("Insert Line Below"),
        run("Insert Above", "edit.open_line_above").named("Insert Line Above"),
        line(),
        run("Sort Ascending", "edit.sort_lines").named("Sort Lines Ascending"),
        run("Sort Descending", "edit.sort_lines_backward").named("Sort Lines Descending"),
        run("Remove Brackets", "edit.remove_brackets"),
    ]
}

fn cursors(state: &MenuState) -> Vec<Row> {
    vec![
        run("Add Next Occurrence", "edit.add_next_occurrence"),
        run("Select All Occurrences", "edit.select_all_occurrences"),
        run("Skip Occurrence", "edit.skip_occurrence"),
        line(),
        run("Add Above", "edit.add_caret_above").named("Add Cursor Above"),
        run("Add Below", "edit.add_caret_below").named("Add Cursor Below"),
        run("Undo Cursor Move", "edit.undo_caret"),
        run("Single Cursor", "edit.collapse_carets").named("Remove Secondary Cursors"),
        line(),
        run("Column Selection", "view.toggle_column_selection").named("Toggle Column Selection Mode").checked(state.shows.column_selection),
    ]
}

fn clean_up() -> Vec<Row> {
    vec![
        run("Organize Imports", "lsp.organize_imports"),
        run("Fix All", "lsp.fix_all"),
        line(),
        run("Trim Trailing Whitespace", "edit.trim_line_ends"),
        run("Delete Duplicate Lines", "edit.remove_double_lines"),
        run("Indent with Spaces", "edit.indent_with_spaces").named("Convert Indentation to Spaces"),
        run("Indent with Tabs", "edit.indent_with_tabs").named("Convert Indentation to Tabs"),
    ]
}

fn snippets(state: &MenuState) -> Vec<Row> {
    vec![
        run("Insert...", "snippets.insert").named("Insert Snippet...").off_unless(state.file.is_open, NO_FILE),
        run("Surround With...", "snippets.surround").named("Surround with Snippet...").off_unless(state.file.is_open, NO_FILE),
        run("Edit Snippets...", "snippets.configure"),
    ]
}
