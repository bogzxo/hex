//! Commands of the palette and their keys, each run once in a window.

use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use horizon::GameEngine;
use horizon_input::Key;
use horizon_text::TextPosition;
use horizon_ui::Action;
use horizon_ui::commands::{KeyStroke, parse_chord};
use horizon_ui::panels::StatusBar;
use horizon_ui::recalled::Recalled;

use super::HexApp;
use super::args::LaunchOptions;
use super::shortcut_tests::{TEXT, app, press, with_a_file};
use super::typing_tests::Window;
use crate::bridge::AppAction;
use crate::search::SearchPanel;

fn run(window: &mut Window, command: &str) {
    app(window).dispatch(AppAction::RunCommand(command.to_owned()));
    window.frame();
    window.frame();
}

/// Presses a shortcut of two strokes.
fn chord(window: &mut Window, keys: &str) {
    let chord = parse_chord(keys).expect("a shortcut");
    press(window, chord.first);
    press(window, chord.second.expect("two strokes"));
    window.frame();
    window.frame();
}

/// Closes Hex and starts it with the same settings and session.
fn started_again(mut window: Window, folder: &Path) -> Window {
    app(&mut window).session_shutdown();
    drop(window);
    let mut hex = HexApp::new(LaunchOptions::default());
    hex.test_data_dir = Some(folder.join("data"));
    let mut window = Window(GameEngine::new(Default::default()));
    window.0.set_scene(hex);
    for _ in 0..4 {
        window.frame();
    }
    window
}

fn folded(window: &mut Window) -> Vec<usize> {
    app(window).with_mounted_editor(|code| code.folded_lines()).expect("an editor")
}

#[test]
fn ranges_are_folded_with_the_keys_of_vs_code() {
    let (mut window, folder) = with_a_file("fold-keys");
    let file = folder.join("project").join("deep.rs");
    fs::write(&file, "mod a {\n    fn b() {\n        if c {\n            d();\n        }\n    }\n    fn e() {\n        f();\n    }\n}\n")
        .expect("a file");
    app(&mut window).open_file_at(file, None, None);
    window.frame();
    window.frame();
    window.click(800.0, 300.0);
    let to = |window: &mut Window, line: usize| {
        app(window).with_mounted_editor(|code| code.document_mut().move_to(TextPosition::new(line, 0), false));
    };
    to(&mut window, 3);
    // The one the caret is in stays open.
    chord(&mut window, "Ctrl+K Ctrl+2");
    assert_eq!(folded(&mut window), [6]);
    chord(&mut window, "Ctrl+K Ctrl+J");
    assert!(folded(&mut window).is_empty());
    chord(&mut window, "Ctrl+K Ctrl+L");
    assert_eq!(folded(&mut window), [2]);
    chord(&mut window, "Ctrl+K Ctrl+L");
    assert!(folded(&mut window).is_empty());
    to(&mut window, 1);
    chord(&mut window, "Ctrl+K Ctrl+[");
    assert_eq!(folded(&mut window), [1, 2]);
    chord(&mut window, "Ctrl+K Ctrl+]");
    assert!(folded(&mut window).is_empty());
    // Any lines, up to the one that the selection only touches.
    app(&mut window).with_mounted_editor(|code| {
        code.document_mut().set_caret(TextPosition::new(2, 4), TextPosition::new(5, 0));
    });
    chord(&mut window, "Ctrl+K Ctrl+,");
    assert_eq!(folded(&mut window), [2]);
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn what_is_folded_is_still_folded_after_a_restart() {
    let (mut window, folder) = with_a_file("fold-kept");
    let file = folder.join("project").join("deep.yaml");
    let text = "a:\n  b: 1\nc:\n  d:\n    e: 1\nf: 2\n";
    fs::write(&file, text).expect("a file");
    app(&mut window).open_file_at(file.clone(), None, None);
    window.frame();
    window.frame();
    app(&mut window).with_mounted_editor(|code| [0, 3].map(|line| code.toggle_fold_at(line)));
    assert_eq!(folded(&mut window), [0, 3]);
    let again = |window: Window| {
        let mut window = started_again(window, &folder);
        assert_eq!(app(&mut window).editor.active_path(), Some(file.as_path()));
        window
    };
    let mut window = again(window);
    assert_eq!(folded(&mut window), [0, 3]);
    // Another program put a line in, and the ranges say nothing about that text.
    fs::write(&file, format!("new: 1\n{text}")).expect("a file");
    let mut window = again(window);
    assert_eq!(folded(&mut window), [0; 0]);
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

/// The search in all files and the one in a file share what was searched for, and it is kept.
#[test]
fn what_was_searched_for_comes_back() {
    /// What is in the box of the search in files, which result is selected, and the lines of the results.
    fn panel(window: &mut Window) -> (String, Option<usize>, Vec<usize>) {
        let app = app(window);
        let id = app.search_panel.expect("a search panel");
        app.with_sidebar_ui(|ui| {
            let state = ui.get::<SearchPanel>(id).expect("mounted").state();
            let lines = state.results().iter().map(|result| result.line).collect();
            (state.query().to_owned(), state.selected_index(), lines)
        })
        .expect("a side bar")
    }
    /// Enter in the box, until two results are there, both on one line or on two.
    fn search(window: &mut Window, on_one_line: bool) {
        window.key(Key::Enter, None);
        let end = Instant::now() + Duration::from_secs(30);
        while !matches!(panel(window).2[..], [one, other] if (one == other) == on_one_line) {
            assert!(Instant::now() < end, "{:?}", panel(window));
            window.frame();
        }
    }

    Recalled::Searches.restore(Vec::new());
    let (mut window, folder) = with_a_file("searched-before");
    let file = folder.join("project").join("words.txt");
    fs::write(&file, "needle
hay hay
needle
").expect("a file");
    for (query, on_one_line) in [("needle", false), ("hay", true)] {
        app(&mut window).dispatch(AppAction::OpenFindInFiles);
        window.frame();
        window.frame();
        window.types(query);
        search(&mut window, on_one_line);
    }
    window.key(Key::Up, None);
    assert_eq!(panel(&mut window).0, "needle");
    window.key(Key::Down, None);
    assert_eq!(panel(&mut window).0, "hay");
    window.key(Key::Up, None);
    search(&mut window, false);

    // Down goes on to the results and Up from the first one back to the box.
    window.key(Key::Down, None);
    let first = panel(&mut window);
    assert_eq!((first.0.as_str(), first.1), ("needle", Some(0)));
    window.key(Key::Up, None);
    window.types("needle");
    assert_eq!(panel(&mut window).0, "needle", "the box was selected");

    // The file goes on with the search, though its own box was never open.
    app(&mut window).open_file_at(file, None, None);
    window.frame();
    window.frame();
    let found = app(&mut window).with_mounted_editor(|code| code.find_next(true).then(|| code.document().selected_text()));
    assert_eq!(found.flatten().as_deref(), Some("needle"));

    app(&mut window).session_shutdown();
    Recalled::Searches.restore(Vec::new());
    let window = started_again(window, &folder);
    assert_eq!(Recalled::Searches.all(), ["hay", "needle"]);
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn a_file_is_saved_as_it_is_or_tidied() {
    let (mut window, folder) = with_a_file("save-as-it-is");
    app(&mut window).settings.borrow_mut().trim_whitespace = true;
    app(&mut window).preferences_refresh();
    let file = folder.join("project").join("ends.txt");
    fs::write(&file, "one\n").expect("a file");
    app(&mut window).open_file_at(file.clone(), None, None);
    window.frame();
    window.frame();
    window.click(800.0, 300.0);
    app(&mut window).with_mounted_editor(|code| code.insert_text("two  \n"));
    window.frame();
    chord(&mut window, "Ctrl+K Ctrl+Shift+S");
    // The file is written beside the window.
    app(&mut window).editor.finish_saves();
    window.frame();
    assert!(fs::read_to_string(&file).expect("the file").contains("two  \n"));
    app(&mut window).with_mounted_editor(|code| code.insert_text("3"));
    window.frame();
    app(&mut window).dispatch(AppAction::SaveActive);
    app(&mut window).editor.finish_saves();
    window.frame();
    let text = fs::read_to_string(&file).expect("the file");
    assert!(text.contains("two\n") && text.contains('3'), "{text}");
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn a_snippet_is_picked_from_a_list() {
    let (mut window, folder) = with_a_file("pick-snippet");
    let snippets = folder.join("project").join(".vscode");
    fs::create_dir_all(&snippets).expect("a folder");
    let text = r#"{ "Print": { "scope": "rust", "prefix": "p", "body": "print($1);$0" }, "Other": { "scope": "go", "prefix": "o", "body": "o" } }"#;
    fs::write(snippets.join("own.code-snippets"), text).expect("a file");
    run(&mut window, "snippets.insert");
    assert_eq!(app(&mut window).dawn_picker_rows(), ["Print"]);
    app(&mut window).dawn_close_picker(true);
    app(&mut window).with_mounted_editor(|code| code.document_mut().move_to(TextPosition::new(0, 0), false));
    app(&mut window).snippets_insert("print($1);$0");
    window.frame();
    let (line, caret) = app(&mut window)
        .with_mounted_editor(|code| (code.document().line_at(0).to_owned(), code.document().caret()))
        .expect("an editor");
    assert!(line.starts_with("print();"), "{line}");
    assert_eq!(caret, TextPosition::new(0, 6));
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

/// Without a project the first thing that was offered were tasks of Cargo.
#[test]
fn the_tasks_of_a_folder_are_the_commands_that_it_has() {
    let (mut window, folder) = with_a_file("configure-tasks");
    let root = folder.join("project");
    let file = root.join(".hex/tasks.hor");
    run(&mut window, "tasks.configure_tasks");
    assert!(!app(&mut window).dawn_picker_open(), "nothing is asked");
    let text = fs::read_to_string(&file).expect("the file");
    assert!(!text.contains("cargo") && text.contains("// hello: {"), "{text}");
    assert!(crate::tools::parse_tasks_hor(&text, &root).expect("it reads").is_empty(), "{text}");

    fs::remove_file(&file).expect("it goes");
    fs::write(root.join("go.mod"), "module lamp\n").expect("a project");
    fs::write(root.join("package.json"), r#"{ "scripts": { "dev": "vite" } }"#).expect("another one");
    run(&mut window, "tasks.configure_tasks");
    let text = fs::read_to_string(&file).expect("the file");
    assert!(text.contains("command: \"go build ./...\"") && text.contains("command: \"npm run dev\"") && !text.contains("npm run build"), "{text}");
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn commands_of_the_projects_are_listed_beside_the_tasks() {
    let (mut window, folder) = with_a_file("detected-tasks");
    let root = folder.join("project");
    fs::write(root.join("package.json"), r#"{ "scripts": { "dev": "vite", "lint": "eslint ." } }"#).expect("a project");
    run(&mut window, "tasks.run_task");
    assert_eq!(app(&mut window).dawn_picker_rows(), ["Detected in This Folder", "dev", "lint", "Configure Tasks..."]);
    app(&mut window).dawn_close_picker(true);
    fs::write(root.join("tasks.hor"), "let tasks = { check: { command: \"npm run lint\" } };").expect("a file");
    run(&mut window, "tasks.run_task");
    let all = ["Other", "check", "Detected in This Folder", "dev", "Configure Tasks..."];
    assert_eq!(app(&mut window).dawn_picker_rows(), all, "one that is written down is there once");
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn a_command_line_program_asks_for_its_arguments_once() {
    let (mut window, folder) = with_a_file("arguments");
    let root = folder.join("project");
    fs::create_dir_all(root.join("src")).expect("a folder");
    fs::write(root.join("src/main.rs"), "fn main() {}").expect("a program");
    fs::write(root.join("Cargo.toml"), "[package]\nname = \"notes\"\n[dependencies]\nclap = \"4\"").expect("a project");
    app(&mut window).open_file_at(root.join("src/main.rs"), None, None);
    app(&mut window).tools.trust_workspace(true);
    window.frame();
    for starts in ["run.without_debugging", "debug.continue"] {
        run(&mut window, starts);
        window.frame();
        assert!(app(&mut window).terminal_prompt_open(), "{starts} asks first");
        window.key(horizon_input::Key::Escape, None);
        window.frame();
        assert!(!app(&mut window).terminal_prompt_open() && app(&mut window).tools.launch_arguments().is_empty(), "{starts}");
    }
    run(&mut window, "run.arguments");
    window.frame();
    window.types("add 'two words'");
    window.key(horizon_input::Key::Enter, None);
    window.frame();
    let app_ = app(&mut window);
    assert_eq!(app_.tools.launch_arguments().values().collect::<Vec<_>>(), [&["add", "two words"]]);
    let summary = app_.tools.discover_project(&root);
    let config = app_.tools.chosen_launch(Some(&summary), None).expect("a program");
    assert!(!app_.tools.wants_arguments(&config), "nobody is asked again");
    let plan = app_.tools.plan_run(Some(&summary), None, false).expect("a plan");
    assert!(plan.task.command_line.ends_with("-- add 'two words'"), "{}", plan.task.command_line);
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn a_task_is_picked_from_the_list_of_everything() {
    let (mut window, folder) = with_a_file("pick-task");
    run(&mut window, "tasks.run_task");
    assert_eq!(app(&mut window).dawn_picker_rows(), ["Configure Tasks..."]);
    assert_eq!(app(&mut window).dawn_picker().rows()[0].says, "No tasks in this folder");
    app(&mut window).dawn_close_picker(true);

    let text = r#"let tasks = {
        "tests again": { command: "cargo watch -x test", group: "test" },
        "docs": { command: "cargo doc", group: "build" },
        "everything": { command: "ninja all", group: "build", default: true },
        "quick": { command: "cargo test --lib", group: "test" },
    };"#;
    fs::write(folder.join("project").join("tasks.hor"), text).expect("a file");
    run(&mut window, "tasks.run_task");
    let all = ["Build", "everything", "docs", "Test", "quick", "Watch", "tests again", "Configure Tasks..."];
    assert_eq!(app(&mut window).dawn_picker_rows(), all);
    window.types("cargo");
    window.frame();
    assert_eq!(app(&mut window).dawn_picker_rows(), ["docs", "quick", "tests again", "Configure Tasks..."]);
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn a_snippet_goes_around_what_is_selected() {
    let (mut window, folder) = with_a_file("surround");
    app(&mut window).with_mounted_editor(|code| code.document_mut().select(TextPosition::new(1, 0), TextPosition::new(3, 0)));
    run(&mut window, "snippets.surround");
    let rows = app(&mut window).dawn_picker_rows();
    assert!(rows.iter().any(|row| row == "loop") && !rows.iter().any(|row| row == "if ( )"), "{rows:?}");
    let at = rows.iter().position(|row| row == "if").expect("Rust has it");
    for _ in 0..at {
        window.key(Key::Down, None);
    }
    window.key(Key::Enter, None);
    window.frame();
    assert_eq!(window.text(), "fn main() {\n    if true {\n        one(1);\n        two(2);\n    }\n    three(3);\n}\n");
    // The condition is selected, so it is typed over at once.
    window.types("ok");
    assert!(window.text().contains("    if ok {\n"), "{}", window.text());
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

/// The file had no name, the year was 1970 and the clipboard was empty.
#[test]
fn a_snippet_knows_the_file_the_day_and_the_clipboard() {
    let (mut window, folder) = with_a_file("snippet-variables");
    app(&mut window).with_mounted_editor(|code| code.document_mut().move_to(TextPosition::new(0, 0), false));
    let before = window.text();
    let year = chrono::Datelike::year(&chrono::Local::now());
    app(&mut window).snippets_insert("// ${TM_FILENAME_BASE/(.*)/${1:/upcase}/} $RELATIVE_FILEPATH $CURRENT_YEAR $LINE_COMMENT\n");
    window.frame();
    assert_eq!(window.text(), format!("// MAIN main.rs {year} //\n{before}"));
    let before = window.text();
    app(&mut window).snippets_insert("<$CLIPBOARD>");
    window.frame();
    assert_eq!(window.text(), before, "the desktop has to hand it over first");
    app(&mut window).shell_clipboard_text("a\r\nb");
    window.frame();
    assert_eq!(window.text(), before.replacen("fn main", "<a\nb>fn main", 1));
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn what_the_editor_shows_is_switched_and_marked_in_the_menu() {
    let (mut window, folder) = with_a_file("view-switches");
    let shows = |window: &mut Window| {
        let shows = app(window).shell_menu_state().shows;
        app(window).mount_active_editor();
        let text = [shows.word_wrap, shows.minimap, shows.whitespace, shows.sticky_scroll];
        (text, shows.breadcrumbs, shows.column_selection)
    };
    let before = shows(&mut window);
    let commands = ["dawn.word_wrap", "view.toggle_minimap", "view.toggle_whitespace", "view.toggle_sticky_scroll"];
    for (at, command) in commands.into_iter().enumerate() {
        run(&mut window, command);
        let mut expected = before;
        expected.0[at] = !before.0[at];
        assert_eq!(shows(&mut window), expected, "{command}");
        run(&mut window, command);
        assert_eq!(shows(&mut window), before, "{command} again");
    }
    run(&mut window, "view.toggle_breadcrumbs");
    run(&mut window, "view.toggle_column_selection");
    assert_eq!(shows(&mut window), (before.0, !before.1, !before.2));
    let hints = app(&mut window).settings.borrow().inlay_hints;
    run(&mut window, "view.toggle_inlay_hints");
    assert_ne!(app(&mut window).settings.borrow().inlay_hints, hints);
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn a_mode_of_the_editor_is_named_in_the_status_bar_and_switched_off_there() {
    let (mut window, folder) = with_a_file("editor-modes");
    let shown = |window: &mut Window| -> Vec<String> {
        let app = app(window);
        let bar = app.status_bar.and_then(|id| app.ui.get::<StatusBar>(id)).expect("a status bar");
        bar.items().iter().map(|item| item.text.clone()).collect()
    };
    let modes = |window: &mut Window| {
        app(window).with_mounted_editor(|code| (code.column_selection(), code.tab_moves_focus())).expect("an editor")
    };
    for (command, name, on) in [
        ("view.toggle_column_selection", "Column Selection", (true, false)),
        ("view.toggle_tab_moves_focus", "Tab Moves Focus", (false, true)),
    ] {
        let named = |window: &mut Window| shown(window).iter().position(|text| text == name);
        assert_eq!((modes(&mut window), named(&mut window)), ((false, false), None));
        run(&mut window, command);
        assert_eq!(modes(&mut window), on);
        let item = named(&mut window).unwrap_or_else(|| panic!("{name} is said"));
        let app = app(&mut window);
        let bar = app.status_bar.expect("a status bar");
        assert!(app.shell_route_menu_action(bar, &Action::Selected(item)));
        window.frame();
        window.frame();
        assert_eq!((modes(&mut window), named(&mut window)), ((false, false), None));
    }
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn the_breadcrumbs_can_be_switched_off() {
    let (mut window, folder) = with_a_file("no-breadcrumbs");
    let height = |window: &mut Window| app(window).outline_crumbs_height();
    let before = height(&mut window);
    assert!(before > 0.0);
    run(&mut window, "view.toggle_breadcrumbs");
    assert_eq!(height(&mut window), 0.0);
    run(&mut window, "view.toggle_breadcrumbs");
    assert_eq!(height(&mut window), before);
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn f7_goes_through_the_places_of_the_symbol_at_the_cursor() {
    let (mut window, folder) = with_a_file("symbol-places");
    let file = folder.join("project").join("sum.rs");
    fs::write(&file, "let sum = 1;\nlet summed = sum + 2;\nprint(sum);\n").expect("a file");
    app(&mut window).open_file_at(file, None, None);
    window.frame();
    window.frame();
    window.click(800.0, 300.0);
    let caret = |window: &mut Window| app(window).with_mounted_editor(|code| code.document().caret()).expect("an editor");
    app(&mut window).with_mounted_editor(|code| code.document_mut().move_to(TextPosition::new(0, 5), false));
    for (keys, line, column) in [("F7", 1, 13), ("F7", 2, 6), ("F7", 0, 4), ("Shift+F7", 2, 6), ("Shift+F7", 1, 13)] {
        press(&mut window, parse_chord(keys).expect("a shortcut").first);
        window.frame();
        assert_eq!(caret(&mut window), TextPosition::new(line, column), "{keys}");
    }
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn go_to_declaration_asks_the_server_for_it() {
    let (mut window, folder) = with_a_file("declaration");
    let file = folder.join("project").join("main.rs");
    let lines = TEXT.split('\n').map(str::to_owned).collect();
    let _server = app(&mut window).tools.lsp.open_over_pipes(&file, lines);
    let caret = |window: &mut Window| app(window).with_mounted_editor(|code| code.document().caret());
    app(&mut window).with_mounted_editor(|code| code.document_mut().move_to(TextPosition::new(3, 6), false));
    run(&mut window, "lsp.go_to_declaration");
    let start = Instant::now();
    while caret(&mut window) != Some(TextPosition::new(1, 0)) {
        assert!(start.elapsed() < Duration::from_secs(20), "{:?}, {}", caret(&mut window), app(&mut window).status.message);
        window.frame();
    }
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn go_to_definition_on_the_definition_itself_lists_where_it_is_used() {
    let (mut window, folder) = with_a_file("on-the-definition");
    let file = folder.join("project").join("main.rs");
    let lines = TEXT.split('\n').map(str::to_owned).collect();
    let _server = app(&mut window).tools.lsp.open_over_pipes(&file, lines);
    let caret = |window: &mut Window| app(window).with_mounted_editor(|code| code.document().caret());
    let listed = |window: &mut Window| app(window).with_mounted_editor(|code| code.room_is_open()) == Some(true);
    app(&mut window).with_mounted_editor(|code| code.document_mut().move_to(TextPosition::new(3, 6), false));
    let start = Instant::now();
    for second in [false, true] {
        run(&mut window, "lsp.go_to_definition");
        while caret(&mut window) != Some(TextPosition::new(1, 0)) || listed(&mut window) != second {
            assert!(start.elapsed() < Duration::from_secs(20), "{:?}, {}", caret(&mut window), app(&mut window).status.message);
            window.frame();
        }
    }
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

/// A server that is still starting, or at work on a large project, neither answers nor reads what it is sent. A pipe holds a
/// few kilobytes, so whoever writes more into it than that waits as well.
#[test]
fn a_silent_server_keeps_no_frame_waiting() {
    let (mut window, folder) = with_a_file("silent-server");
    let file = folder.join("project").join("main.rs");
    let lines = TEXT.split('\n').map(str::to_owned).collect();
    let server = app(&mut window).tools.lsp.open_over_pipes(&file, lines);
    let held = server.hold_back();
    let long = "// A comment that the server doesn't get to read.\n".repeat(4000);
    app(&mut window).with_mounted_editor(|code| code.document_mut().replace(&format!("{TEXT}{long}")));
    let mut longest = Duration::ZERO;
    let mut timed = |window: &mut Window, does: &dyn Fn(&mut Window)| {
        let start = Instant::now();
        does(window);
        longest = longest.max(start.elapsed());
        for _ in 0..3 {
            let start = Instant::now();
            window.frame();
            longest = longest.max(start.elapsed());
        }
    };
    timed(&mut window, &|_| {});
    for command in [
        "lsp.go_to_definition", "lsp.go_to_implementation", "lsp.go_to_type_definition", "lsp.find_references", "lsp.hover",
        "lsp.trigger_completion", "lsp.code_actions", "lsp.format_document", "lsp.organize_imports", "lsp.rename",
    ] {
        timed(&mut window, &|window| run(window, command));
        timed(&mut window, &|window| window.key(Key::Escape, None));
    }
    timed(&mut window, &|window| window.types("q"));
    assert!(window.text().contains('q') && !TEXT.contains('q'), "what is typed is there at once");
    // Hex waits longer than this for an answer, so a frame that did would be longer too.
    assert!(longest < Duration::from_secs(5), "{longest:?}");
    drop(held);
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

/// Two commands with the same keys would leave one of them without any.
#[test]
fn the_shortcuts_taken_from_vs_code_belong_to_one_command_each() {
    let (mut window, folder) = with_a_file("own-keys");
    let app = app(&mut window);
    for (command, keys) in [
        ("lsp.format_selection", "Ctrl+K Ctrl+F"),
        ("diff.compare_saved", "Ctrl+K D"),
        ("diff.compare_clipboard", "Ctrl+K C"),
        ("file.save_without_formatting", "Ctrl+K Ctrl+Shift+S"),
        ("file.copy_relative_path", "Ctrl+K Ctrl+Shift+C"),
        ("file.reveal", "Shift+Alt+R"),
        ("documents.close_all", "Ctrl+K Ctrl+W"),
        ("documents.close_saved", "Ctrl+K U"),
        ("panel.output", "Ctrl+Shift+U"),
        ("debug.show_console", "Ctrl+Shift+Y"),
        ("view.focus_left_editor", "Ctrl+K Ctrl+Left"),
        ("places.last_edit", "Ctrl+K Ctrl+Q"),
        ("edit.next_subword", "Ctrl+Alt+Right"),
        ("edit.toggle_fold", "Ctrl+K Ctrl+L"),
        ("edit.fold_level_7", "Ctrl+K Ctrl+7"),
        ("edit.fold_regions", "Ctrl+K Ctrl+8"),
        ("edit.unfold_regions", "Ctrl+K Ctrl+9"),
        ("edit.fold_comments", "Ctrl+K Ctrl+/"),
        ("edit.fold_selection", "Ctrl+K Ctrl+,"),
        ("view.show_tip", "Ctrl+K Ctrl+I"),
    ] {
        let chord = parse_chord(keys);
        assert!(chord.is_some(), "{keys}");
        let with = app.commands.iter().filter(|one| parse_chord(one.shortcut) == chord);
        assert_eq!(with.map(|one| one.id).collect::<Vec<_>>(), [command], "{keys}");
    }
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

/// Without a pointer on an icon nothing said what it is.
#[test]
fn the_tooltip_of_what_has_the_keyboard_is_shown_with_the_keys() {
    let (mut window, folder) = with_a_file("tip-keys");
    // From the text to the next control that says something of itself.
    window.click(800.0, 300.0);
    app(&mut window).ui.focus_first();
    let mut said = None;
    for _ in 0..40 {
        chord(&mut window, "Ctrl+K Ctrl+I");
        said = app(&mut window).ui.tip_shown().map(str::to_owned);
        if said.is_some() {
            break;
        }
        app(&mut window).ui.focus_next();
    }
    assert!(said.is_some_and(|said| !said.trim().is_empty()), "no control says what it is");
    press(&mut window, KeyStroke::new(Key::Escape, false, false, false));
    window.frame();
    assert_eq!(app(&mut window).ui.tip_shown(), None, "it goes with the next key");
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn the_panes_of_a_split_are_reached_with_the_keys_of_vs_code() {
    let (mut window, folder) = with_a_file("pane-keys");
    let left = |window: &mut Window| app(window).editor.active_pane_is_left();
    let text = window.text();
    run(&mut window, "editor.split");
    // The new pane has the keyboard.
    assert!(app(&mut window).editor.is_split() && !left(&mut window));
    for (keys, to_left) in [("Ctrl+K Ctrl+Left", true), ("Ctrl+K Ctrl+Left", true), ("Ctrl+K Ctrl+Right", false)] {
        chord(&mut window, keys);
        assert_eq!(left(&mut window), to_left, "{keys}");
        assert!(app(&mut window).shell_command_context().editor_focused, "{keys}");
    }
    assert_eq!(window.text(), text, "the keys write nothing");
    // The same with another file beside it.
    run(&mut window, "editor.split");
    let other = folder.join("project").join("other.rs");
    fs::write(&other, "fn other() {}\n").expect("a file");
    app(&mut window).open_file_at(other, None, None);
    window.frame();
    app(&mut window).documents_open_to_side(0);
    window.frame();
    let shown = |window: &mut Window| app(window).editor.active_path().map(|path| path.file_name().unwrap().to_owned());
    chord(&mut window, "Ctrl+K Ctrl+Left");
    let on_the_left = shown(&mut window);
    chord(&mut window, "Ctrl+K Ctrl+Right");
    assert!(on_the_left.is_some() && shown(&mut window) != on_the_left);
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn commands_that_ask_for_more_end_with_three_dots() {
    let (mut window, folder) = with_a_file("dots");
    let others: Vec<_> = app(&mut window).commands.iter().filter(|command| command.label.contains('…')).map(|command| command.label).collect();
    assert!(others.is_empty(), "{others:?} have one character for the three");
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn saved_tabs_are_closed_and_unsaved_ones_stay() {
    let (mut window, folder) = with_a_file("close-saved");
    for name in ["one.rs", "two.rs", "three.rs"] {
        let file = folder.join("project").join(name);
        fs::write(&file, "fn a() {}\n").expect("a file");
        app(&mut window).open_file_at(file, None, None);
        window.frame();
        if name == "two.rs" {
            app(&mut window).with_mounted_editor(|code| code.insert_text("x"));
            window.frame();
        }
    }
    assert_eq!(app(&mut window).editor.tab_summaries().len(), 4);
    chord(&mut window, "Ctrl+K U");
    let left = app(&mut window).with_editor(|editor| editor.tab_summaries());
    let left: Vec<_> = left.into_iter().map(|tab| (tab.dirty, tab.path)).collect();
    assert!(matches!(&left[..], [(true, Some(path))] if path.ends_with("two.rs")), "{left:?}");
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

/// A search or an answer of git names a file inside the project with other slashes than Windows has.
#[cfg(windows)]
#[test]
fn an_opened_file_is_named_with_one_kind_of_slash() {
    let (mut window, folder) = with_a_file("slashes");
    let project = folder.join("project");
    fs::create_dir_all(project.join("docs")).expect("a folder");
    fs::write(project.join("docs").join("old.c"), "int a;\n").expect("a file");
    app(&mut window).open_file_at(project.join("docs/old.c"), None, None);
    let app = app(&mut window);
    let shown = app.editor.active_path().expect("a file").to_string_lossy().into_owned();
    assert!(shown.ends_with("docs\\old.c") && !shown.contains('/'), "{shown}");
    assert_eq!(app.status.message, format!("Opened {shown}"));
    drop(window);
    let _ = fs::remove_dir_all(folder);
}
