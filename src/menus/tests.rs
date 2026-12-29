//! Nothing that can be done is lost between the menus, and what they say is so.

use std::collections::HashSet;
use std::path::PathBuf;

use horizon_ui::commands::MenuModel;

use super::bar::{aside, menus_of};
use super::row::{Row, entries_of};
use super::*;
use crate::bridge::{AppAction, BottomTab, SidebarView};
use crate::vcs::GitOperation;

/// The commands of all menus of release 17, those of the menu bar and those of a right click. The four stages of the Agentic
/// workspace aren't among them, it has none any more.
const OF_RELEASE_17: &[&str] = &[
    "agentic.connect", "agentic.next", "agentic.next_needing_me", "agentic.parent", "agentic.previous",
    "agentic.stop", "agentic.toggle", "agents.new",
    "ai.action_document", "ai.action_errors", "ai.action_faster", "ai.action_fix", "ai.action_simplify", "ai.edit",
    "dawn.new_scratchpad", "dawn.new_scratchpad_in", "dawn.word_wrap", "debug.breakpoint.condition", "debug.continue",
    "debug.copy_call_stack", "debug.restart", "debug.run_to_cursor", "debug.show_console", "debug.step_into", "debug.step_out",
    "debug.step_over", "debug.stop", "debug.time_travel", "debug.toggle_breakpoint", "debug.toggle_breakpoint_enabled",
    "designer.deselect_all", "designer.group",
    "designer.select_all", "designer.show_all_hidden",
    "designer.unlock_all",
    "diff.compare_clipboard", "diff.compare_saved", "diff.next_change", "diff.open_file", "diff.prev_change", "diff.toggle_mode",
    "diff.toggle_unchanged", "diff.toggle_whitespace", "documents.close_all", "documents.close_others", "documents.close_right",
    "documents.keep_open", "documents.pin", "documents.reopen_closed", "edit.add_caret_above", "edit.add_caret_below",
    "edit.add_next_occurrence", "edit.collapse_carets", "edit.copy", "edit.copy_line_down", "edit.copy_line_up",
    "edit.copy_with_colors", "edit.cut", "edit.delete_line", "edit.duplicate_line", "edit.expand_selection",
    "edit.grow_selection", "edit.join_lines", "edit.move_line_down", "edit.move_line_up", "edit.open_line_above",
    "edit.open_line_below", "edit.paste", "edit.remove_brackets", "edit.remove_double_lines", "edit.select_all",
    "edit.select_all_occurrences", "edit.select_to_bracket", "edit.select_word", "edit.shrink_selection", "edit.skip_occurrence",
    "edit.sort_lines", "edit.sort_lines_backward", "edit.toggle_block_comment", "edit.toggle_comment", "edit.trim_line_ends",
    "edit.undo_caret", "editor.called", "editor.callers", "editor.split", "editor.split_down", "editor.subtypes",
    "editor.supertypes", "engine.open_in_engine", "engine.publish_game", "extensions.manager", "file.clear_recent",
    "file.close_folder", "file.close_tab", "file.copy_path", "file.copy_relative_path", "file.new_window", "file.open_recent",
    "file.reveal", "help.about", "help.check_updates", "help.extensions", "help.first_3d_game", "help.guide", "help.hidl",
    "help.modules", "help.release_notes",
    "debug.fix_and_resume", "project.new", "hidl.project_settings", "hidl.replay_record",
    "hidl.replay_verify", "debug.reverse_continue", "debug.step_back", "hidl.toggle_heatmap", "hidl.toggle_live_values",
    "lsp.code_actions", "lsp.fix_all", "lsp.go_to_declaration", "lsp.go_to_implementation", "lsp.go_to_type_definition",
    "lsp.hover", "lsp.organize_imports", "lsp.rename", "notebook.add_code", "notebook.add_code_above", "notebook.add_markdown",
    "notebook.clear_all", "notebook.clear_outputs", "notebook.copy_output", "notebook.delete_cell", "notebook.interrupt_kernel",
    "notebook.move_down", "notebook.move_up", "notebook.restart_kernel", "notebook.run_above", "notebook.run_all",
    "notebook.run_and_insert", "notebook.run_and_next", "notebook.run_below", "notebook.run_cell", "notebook.to_code",
    "notebook.to_markdown", "notebook.to_raw", "notebook.toggle_output", "places.back", "places.forward", "places.last_edit",
    "run.arguments", "run.open_address", "run.select_target", "run.without_debugging", "snippets.configure", "snippets.surround", "tasks.configure_tasks",
    "tasks.run_build_task", "tasks.run_task", "terminal.clear", "terminal.close_pane", "terminal.close_tab", "terminal.copy",
    "terminal.copy_output", "terminal.find", "terminal.new", "terminal.new_with_profile", "terminal.paste",
    "terminal.rename_tab", "terminal.run_selection", "terminal.select_all", "terminal.split", "terminal.split_down",
    "test.debug_context", "test.explorer", "test.refresh", "test.repeat", "test.run_all", "test.run_failed", "test.run_here",
    "vcs.abort", "vcs.clone", "vcs.continue", "vcs.copy_permalink", "vcs.delete_branch", "vcs.delete_tag", "vcs.fetch",
    "vcs.file_history", "vcs.merge.accept_both", "vcs.merge.accept_both_theirs_first", "vcs.merge.accept_current",
    "vcs.merge.accept_incoming", "vcs.merge.base", "vcs.merge.next", "vcs.merge.prev", "vcs.merge.reset",
    "vcs.merge.rest_current", "vcs.merge.rest_incoming", "vcs.merge.start_over", "vcs.merge_branch", "vcs.new_branch",
    "vcs.new_tag", "vcs.open_permalink", "vcs.pull", "vcs.pull_rebase", "vcs.push", "vcs.rebase_branch", "vcs.rename_branch",
    "vcs.revert_change", "vcs.show_line_commit", "vcs.show_merge", "vcs.stage_change", "vcs.stash_pop", "vcs.stash_push",
    "vcs.switch_branch", "vcs.sync", "vcs.toggle_amend", "vcs.toggle_blame", "vcs.undo_commit", "vcs.unstage_change",
    "view.full_screen", "view.toggle_breadcrumbs", "view.toggle_column_selection", "view.toggle_compact_title_bar",
    "view.toggle_minimap", "view.toggle_sticky_scroll", "view.toggle_tab_moves_focus", "view.toggle_whitespace",
];

/// Commands of release 17's menus that no menu has any more. The palette has them, which a test of the running program looks at.
pub(crate) const ONLY_IN_THE_PALETTE: &[&str] = &[
    "engine.open_in_engine", "help.extensions", "help.first_3d_game", "run.select_target", "test.debug_context",
    "vcs.pull_rebase",
];

fn no_keys<T>(_: &T) -> Option<String> {
    None
}

/// A window with everything in it, so that every row has something to work on.
fn busy() -> MenuState {
    MenuState {
        file: FileState { is_open: true, has_path: true, is_unsaved: true, is_pinned: false, can_undo: true, can_redo: true, has_selection: true, has_symbols: true },
        has_unsaved: true,
        open_tabs: 3,
        can_reopen: true,
        can_go: [true; 2],
        problems: 2,
        folder: Some("cave".to_owned()),
        recent_folders: vec![PathBuf::from("D:/games/cave")],
        recent_files: vec![PathBuf::from("D:/games/cave/src/main.rs")],
        side: Some(SidebarView::Explorer),
        panel: Some(BottomTab::Problems),
        workspaces: Workspaces { engine: true, agentic: true, terminal: true, engine_is_out: false },
        theme: "solstice".to_owned(),
        zoom: 100,
        run: RunState {
            is_debugging: true,
            is_stopped: true,
            can_go_back: true,
            launches: vec![("cargo:cave".to_owned(), "cave".to_owned()), ("cargo:tools".to_owned(), "tools".to_owned())],
            launch: Some(0),
            address: "localhost:5173".to_owned(),
            breakpoints: 2,
            can_publish: true,
            can_time_travel: true,
            ..RunState::default()
        },
        tests: TestState { is_running: false, failed: 1, has_run: true },
        terminal: TerminalState { is_open: true, has_selection: true, panes: 2, has_failed: true, runs_on_save: false, is_dropped_down: false },
        shells: vec![("pwsh".to_owned(), "PowerShell".to_owned())],
        git: Some(GitState {
            branch: Some("main".to_owned()),
            ahead: 2,
            has_remote: true,
            staged: 1,
            changed: 3,
            stashes: 1,
            ..GitState::default()
        }),
        agents: AgentState { is_set_up: true, is_running: true, has_chats: true, ..AgentState::default() },
        has_layout: true,
        has_notebook: true,
        has_installer: true,
        ..MenuState::default()
    }
}

fn merging(conflicts: usize) -> MenuState {
    let git = GitState { operation: GitOperation::Merging, other: Some("gate".to_owned()), conflicts, ..busy().git.unwrap_or_default() };
    MenuState { git: Some(git), ..busy() }
}

/// States that show every row between them.
fn all_states() -> [MenuState; 6] {
    let mut others = busy();
    others.shells.clear();
    others.tests.is_running = true;
    [MenuState::default(), busy(), merging(2), others, in_the_terminal(), in_the_engine()]
}

/// The workspace of the engine with a scene, where Run begins with the scene and the game.
fn in_the_engine() -> MenuState {
    let scene = Some(SceneState { is_open: true, can_undo: true, can_redo: true });
    MenuState { workspace: Workspace::Engine, scene, run: RunState { can_publish: true, ..RunState::default() }, ..busy() }
}

/// The workspace of the terminal with the same project open.
fn in_the_terminal() -> MenuState {
    MenuState { workspace: Workspace::Terminal, file: FileState::default(), open_tabs: 0, has_layout: false, has_notebook: false, ..busy() }
}

fn in_menus(menus: Vec<(&'static str, Vec<Row>)>) -> Vec<AppAction> {
    menus.into_iter().flat_map(|(_, rows)| entries_of(rows, &no_keys).into_parts().1).collect()
}

/// Everything that one can pick in some menu, whichever state it takes.
fn shown() -> Vec<AppAction> {
    let mut shown: Vec<_> = all_states().iter().flat_map(|state| in_menus(menus_of(state))).collect();
    for state in all_states() {
        shown.extend(of_editor(&state, &no_keys).into_parts().1);
    }
    shown.extend(of_terminal(Some(busy().terminal), true, &no_keys).into_parts().1);
    let look = horizon_ui::compare::CompareLook::default();
    let has_file = true;
    let actions = vec![crate::editor::ChangeAction::Stage, crate::editor::ChangeAction::Unstage, crate::editor::ChangeAction::Revert];
    let of_diff = ComparisonMenu { actions, on_change: true, has_selection: true, can_type: true, look, has_file };
    shown.extend(of_comparison(&of_diff, &no_keys).into_parts().1);
    shown.extend(of_comparison_options(&ComparisonOptions { look, is_narrow: true, has_file, can_save: Some(true) }, &no_keys).into_parts().1);
    let sides = ["main".to_owned(), "gate".to_owned()];
    let of_merge = MergeOptions { sides, open: 1, shows_base: false, is_narrow: true, has_changes: true, file: PathBuf::from("a.rs") };
    shown.extend(of_merge_options(&of_merge, &no_keys).into_parts().1);
    shown
}

/// Release 17 had 25 rows in groups that no menu named, so nobody ever saw them.
#[test]
fn every_row_of_the_tables_is_in_a_menu() {
    let shown = shown();
    let mut unseen = Vec::new();
    for state in &all_states() {
        for (menu, rows) in menus_of(state) {
            for row in &rows {
                row.each(true, &mut |row, action, _| {
                    if !shown.contains(action) {
                        unseen.push(format!("{menu} > {}", row.label));
                    }
                });
            }
        }
    }
    assert!(unseen.is_empty(), "{unseen:?}");
}

#[test]
fn what_the_menus_had_is_in_a_menu_or_in_the_palette() {
    let mut there: HashSet<String> = HashSet::new();
    let named = |action: AppAction| if let AppAction::RunCommand(id) = action { Some(id) } else { None };
    there.extend(shown().into_iter().filter_map(named));
    there.extend(in_menus(aside()).into_iter().filter_map(named));
    let of_a_tab = TabMenuFacts { preview: true, ..TabMenuFacts::default() };
    there.extend(of_tab(of_a_tab, &|_| None).into_parts().1.into_iter().map(|does| does.command().to_owned()));
    let lost: Vec<_> = OF_RELEASE_17.iter().filter(|id| !there.contains(**id) && !ONLY_IN_THE_PALETTE.contains(id)).collect();
    assert!(lost.is_empty(), "{lost:?}");
    // And the list of those that are gone says nothing about one that is there.
    let there_after_all: Vec<_> = ONLY_IN_THE_PALETTE.iter().filter(|id| there.contains(**id)).collect();
    assert!(there_after_all.is_empty(), "{there_after_all:?}");

    let shown = shown();
    use AppAction as Do;
    for action in [
        Do::NewFile, Do::OpenFileDialog, Do::OpenFolderDialog, Do::SaveActive, Do::SaveActiveAs, Do::SaveAll, Do::RevertActive, Do::CloseActiveTab,
        Do::OpenSettings, Do::Quit, Do::Undo, Do::Redo, Do::FindInFile, Do::ReplaceInFile, Do::OpenFindInFiles, Do::ReplaceInFiles,
        Do::FormatActive, Do::TriggerCompletion, Do::ToggleCommandPalette, Do::ToggleOrFocusTerminal, Do::ToggleSidebar, Do::ToggleBottomPanel,
        Do::ZoomIn, Do::ZoomOut, Do::ZoomReset, Do::OpenQuickOpen, Do::OpenGoToLine, Do::OpenGoToSymbol, Do::GoToAll, Do::NextTab, Do::PrevTab,
        Do::GoToDefinition, Do::FindReferences, Do::NewTerminal, Do::ShowBottomTab(BottomTab::Problems), Do::ShowBottomTab(BottomTab::Output),
        Do::ShowSidebarView(SidebarView::Explorer), Do::ShowSidebarView(SidebarView::Search), Do::ShowSidebarView(SidebarView::SourceControl),
        Do::ShowSidebarView(SidebarView::Tools),
    ] {
        assert!(shown.contains(&action), "{action:?}");
    }
    let kept = in_menus(aside());
    assert!(kept.contains(&Do::RefreshWorkspace) && kept.contains(&Do::RefreshVcs));
}

fn row<'a>(menu: &'a MenuModel, label: &str) -> &'a horizon_ui::commands::MenuItemModel {
    menu.items.iter().find(|item| item.label == label).unwrap_or_else(|| panic!("no {label}"))
}

fn menu(state: &MenuState, title: &str) -> MenuModel {
    let (_, rows) = menus_of(state).into_iter().find(|(name, _)| *name == title).expect("the menu");
    entries_of(rows, &no_keys).into_parts().0
}

fn each_item(menu: &MenuModel, look: &mut dyn FnMut(&horizon_ui::commands::MenuItemModel)) {
    for item in &menu.items {
        look(item);
        if let Some(inner) = &item.submenu {
            each_item(inner, look);
        }
    }
}

#[test]
fn a_row_that_is_off_says_why() {
    for state in all_states() {
        for (title, rows) in menus_of(&state) {
            let menu = entries_of(rows, &no_keys).into_parts().0;
            each_item(&menu, &mut |item| {
                let is_off = !item.enabled && !item.is_separator && !item.is_head;
                assert_eq!(is_off, !item.why.is_empty(), "{title} > {}", item.label);
                assert!(item.why.len() < 32, "{title} > {}: {}", item.label, item.why);
            });
        }
    }
    let nothing = MenuState::default();
    assert_eq!(row(&menu(&nothing, "File"), "Save").why, "no open file");
    assert_eq!(row(&menu(&nothing, "Edit"), "Find in Files...").why, "no folder is open");
    assert_eq!(row(&menu(&nothing, "Git"), "Pull").why, "no repository");
    assert_eq!(row(&menu(&busy(), "Edit"), "Undo").why, "");
}

/// Somebody who looks for a menu finds it where it was in the other workspace, and one without a file says so.
#[test]
fn the_workspace_of_the_terminal_has_the_menus_of_the_others() {
    let code = MenuState { workspace: Workspace::Code, ..in_the_terminal() };
    let terminal = in_the_terminal();
    assert_eq!(titles_of(&terminal), titles_of(&code));
    assert_eq!(titles_of(&terminal), ["File", "Edit", "View", "Go", "Run", "Test", "Terminal", "Git", "Agents", "Help"]);
    for (title, label) in [("File", "Save"), ("File", "Close Tab"), ("Edit", "Format Document"), ("Go", "Go to Definition"), ("View", "Split Right"), ("View", "Panel")] {
        assert_eq!(row(&menu(&terminal, title), label).why, "Code workspace only", "{title} > {label}");
    }
    // What a terminal can do works on it.
    let picks = |state: &MenuState, label: &str| {
        let (_, rows) = menus_of(state).into_iter().find(|(name, _)| *name == "Edit").expect("the menu");
        let (menu, does) = entries_of(rows, &no_keys).into_parts();
        let command = row(&menu, label).id.expect("it does something");
        does[usize::try_from(command).expect("a number") - 1].clone()
    };
    for (label, id) in [("Copy", "terminal.copy"), ("Paste", "terminal.paste"), ("Find...", "terminal.find")] {
        assert_eq!(picks(&terminal, label), AppAction::RunCommand(id.to_owned()));
        assert_ne!(picks(&busy(), label), AppAction::RunCommand(id.to_owned()));
    }
    let empty = MenuState { terminal: TerminalState::default(), ..in_the_terminal() };
    let edit = menu(&empty, "Edit");
    assert_eq!((row(&edit, "Copy").why.as_str(), row(&edit, "Paste").why.as_str()), ("no terminal open", "no terminal open"));
}

/// The button below a command that failed is only there with agents, so a menu has to say why it isn't.
#[test]
fn a_menu_says_why_no_agent_can_be_asked() {
    let ask = |state: &MenuState| row(&menu(state, "Terminal"), "Ask Agent About Error").why.clone();
    assert_eq!(ask(&busy()), "");
    let mut passed = busy();
    passed.terminal.has_failed = false;
    assert_eq!(ask(&passed), "no failed command");
    let mut off = busy();
    off.agents.is_off = true;
    assert_eq!(ask(&off), "agents are disabled");
    let mut without = busy();
    without.workspaces.agentic = false;
    assert_eq!(ask(&without), "agents are disabled");
    let of_a_click = |has_agents| of_terminal(Some(busy().terminal), has_agents, &no_keys).into_parts().0;
    assert_eq!(row(&of_a_click(false), "Ask Agent About Error").why, "agents are disabled");
    assert!(row(&of_a_click(true), "Ask Agent About Error").enabled);
}

#[test]
fn the_menus_say_how_things_are() {
    let git = menu(&busy(), "Git");
    assert_eq!((row(&git, "Push").end.as_str(), row(&git, "Pull").end.as_str()), ("2 commits", "up to date"));
    assert_eq!((row(&git, "Commit...").end.as_str(), row(&git, "Switch Branch...").end.as_str()), ("1 staged", "main"));
    assert!(!git.items[0].is_head, "no merge is underway");
    let git = menu(&merging(2), "Git");
    assert_eq!((git.items[0].is_head, git.items[0].label.as_str()), (true, "Merge of gate, 2 conflicts left"));
    assert_eq!(row(&git, GitOperation::Merging.continue_label()).why, "unresolved conflicts");
    assert!(row(&git, GitOperation::Merging.abort_label()).is_destructive);
    assert!(row(&menu(&merging(0), "Git"), GitOperation::Merging.continue_label()).enabled);

    let view = menu(&busy(), "View");
    assert!(row(&view, "Explorer").checked && !row(&view, "Search").checked && row(&view, "Problems").checked);
    assert_eq!((row(&view, "Workspace").end.as_str(), row(&view, "Zoom").end.as_str()), ("Code", "100 %"));
    let running = menu(&busy(), "Run");
    assert_eq!((row(&running, "Launch Configuration").end.as_str(), row(&running, "Breakpoints").end.as_str()), ("cave", "2"));
    assert!(running.items.iter().any(|item| item.label == "Continue"));
    assert_eq!(menu(&MenuState::default(), "Run").items[0].label, "Start Debugging");
    // The history of a run is only there for programs that have one.
    assert!(!menu(&MenuState::default(), "Run").items.iter().any(|item| item.label == "Time Travel"));
}

#[test]
fn the_keys_are_those_that_are_set_now() {
    let keys = |action: &AppAction| matches!(action, AppAction::SaveActive).then(|| "Ctrl+Alt+S".to_owned());
    let menu_with = |state: &MenuState, title: &str, keys: KeysOf<'_, AppAction>| {
        let (_, rows) = menus_of(state).into_iter().find(|(name, _)| *name == title).expect("the menu");
        entries_of(rows, keys).into_parts().0
    };
    let file = menu_with(&busy(), "File", &keys);
    assert_eq!((row(&file, "Save").shortcut.as_str(), row(&file, "Save As...").shortcut.as_str()), ("Ctrl+Alt+S", ""));
    // The keys of a cell belong to the notebook, whatever the table says.
    assert_eq!(row(&menu_with(&busy(), "Notebook", &keys), "Run Cell").shortcut, "Ctrl+Enter");
}

#[test]
fn every_row_has_a_letter_while_there_are_enough() {
    for state in all_states() {
        for (title, rows) in menus_of(&state) {
            let menu = entries_of(rows, &no_keys).into_parts().0;
            let given: Vec<char> = menu.letters().iter().flatten().map(|letter| letter.letter).collect();
            let all: HashSet<_> = given.iter().collect();
            assert_eq!(all.len(), given.len(), "{title}: two rows with one letter");
            let rows = menu.items.iter().filter(|item| item.is_row()).count();
            assert!(given.len() >= rows.min(20), "{title}: {} of {rows}", given.len());
        }
    }
}

#[test]
fn the_palette_has_every_command_once_under_a_name_that_says_enough() {
    let offered = palette_commands(&busy(), &no_keys);
    let mut names: Vec<_> = offered.iter().map(|command| command.label.trim_end_matches('.').to_owned()).collect();
    names.sort_unstable();
    let twice: Vec<_> = names.windows(2).filter(|pair| pair[0] == pair[1]).map(|pair| pair[0].clone()).collect();
    assert!(twice.is_empty(), "{twice:?}");
    // Inside its menu "All" is enough, in a list of everything it isn't.
    for said in ["All", "Line", "Word", "More", "Next", "List", "Undo Last Commit", "History"] {
        assert_eq!(names.iter().any(|name| name == said), said == "Undo Last Commit", "{said}");
    }
}

#[test]
fn help_hides_modules_without_an_installer() {
    let installed = menu(&busy(), "Help");
    assert!(installed.items.iter().any(|item| item.label == "Modules and Updates..."));
    let plain = menu(&MenuState { has_installer: false, ..busy() }, "Help");
    assert!(plain.items.iter().any(|item| item.label == "Check for Updates"));
    assert!(!plain.items.iter().any(|item| item.label == "Modules and Updates..."));
}
