//! Commands of the palette and their keys, each run once in a window.

use std::fs;

use horizon_text::TextPosition;
use horizon_ui::commands::parse_chord;

use super::shortcut_tests::{app, press, with_a_file};
use super::typing_tests::Window;
use crate::bridge::AppAction;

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
    assert!(fs::read_to_string(&file).expect("the file").contains("two  \n"));
    app(&mut window).with_mounted_editor(|code| code.insert_text("3"));
    window.frame();
    app(&mut window).dispatch(AppAction::SaveActive);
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

#[test]
fn what_the_editor_shows_is_switched_and_marked_in_the_menu() {
    let (mut window, folder) = with_a_file("view-switches");
    let shows = |window: &mut Window| {
        let shows = app(window).shell_menu_state().editor_shows;
        app(window).mount_active_editor();
        [shows.word_wrap, shows.minimap, shows.whitespace, shows.sticky_scroll]
    };
    let before = shows(&mut window);
    let commands = ["dawn.word_wrap", "view.toggle_minimap", "view.toggle_whitespace", "view.toggle_sticky_scroll"];
    for (at, command) in commands.into_iter().enumerate() {
        run(&mut window, command);
        let mut expected = before;
        expected[at] = !before[at];
        assert_eq!(shows(&mut window), expected, "{command}");
        run(&mut window, command);
        assert_eq!(shows(&mut window), before, "{command} again");
    }
    let hints = app(&mut window).settings.borrow().inlay_hints;
    run(&mut window, "view.toggle_inlay_hints");
    assert_ne!(app(&mut window).settings.borrow().inlay_hints, hints);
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
        ("edit.toggle_fold", "Ctrl+K Ctrl+L"),
        ("edit.fold_level_7", "Ctrl+K Ctrl+7"),
    ] {
        let chord = parse_chord(keys);
        assert!(chord.is_some(), "{keys}");
        let with = app.commands.iter().filter(|one| parse_chord(one.shortcut) == chord);
        assert_eq!(with.map(|one| one.id).collect::<Vec<_>>(), [command], "{keys}");
    }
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
    let left: Vec<_> = app(&mut window).editor.tab_summaries().into_iter().map(|tab| (tab.dirty, tab.path)).collect();
    assert!(matches!(&left[..], [(true, Some(path))] if path.ends_with("two.rs")), "{left:?}");
    drop(window);
    let _ = fs::remove_dir_all(folder);
}
