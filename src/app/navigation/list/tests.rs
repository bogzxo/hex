//! The list for everything in a window: what it finds, what its rows do, and what it leaves as it was.

use std::fs;

use horizon_input::Key;

use super::*;
use crate::app::shortcut_tests::{app, with_a_file};
use crate::app::typing_tests::Window;

/// Frames until this holds, 20 s at most.
fn until(window: &mut Window, what: &str, holds: impl Fn(&HexApp) -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while !holds(app(window)) {
        assert!(Instant::now() < end, "{what}: {:?}", app(window).nav_picker_rows());
        std::thread::sleep(Duration::from_millis(2));
        window.frame();
    }
}

fn open(window: &mut Window, action: AppAction) {
    app(window).dispatch(action);
    window.frame();
    assert!(app(window).nav_picker_open());
}

/// Types it and waits for its rows.
fn look_for(window: &mut Window, typed: &str) {
    window.types(typed);
    until(window, typed, |app| !app.nav_list_due());
}

fn chosen(window: &mut Window) -> String {
    app(window).nav_picker_chosen().map(|row| row.name).unwrap_or_default()
}

/// Goes down to the row with this name.
fn go_to(window: &mut Window, name: &str) {
    for _ in 0..300 {
        if chosen(window) == name {
            return;
        }
        window.key(Key::Down, None);
    }
    panic!("no row {name}: {:?}", app(window).nav_picker_rows());
}

#[test]
fn commands_names_files_settings_and_text_are_in_one_list() {
    let (mut window, folder) = with_a_file("one-list");
    let project = folder.join("project");
    fs::write(project.join("cursor_pad.rs"), "fn cursor_high() {}\n\n// cursor\n").expect("a file");
    app(&mut window).nav_invalidate_index();
    open(&mut window, AppAction::ToggleCommandPalette);
    window.types("cursor");
    let has = |app: &HexApp, name: &str| app.nav_picker_rows().iter().any(|row| row == name);
    until(&mut window, "names and files", |app| has(app, "cursor_high") && has(app, "cursor_pad.rs"));
    until(&mut window, "the text", |app| has(app, "In the text of 1 file"));
    let rows = app(&mut window).nav_picker_rows();
    let place = |name: &str| rows.iter().position(|row| row == name).unwrap_or_else(|| panic!("no {name}: {rows:?}"));
    assert!(place("Commands") < place("Names") && place("Names") < place("Files") && place("Files") < place("Settings"), "{rows:?}");
    assert_eq!(rows.last().map(String::as_str), Some("\u{201c}cursor\u{201d}, 2 hits"));
    assert!(app(&mut window).nav_picker_chosen().is_some_and(|row| row.id.starts_with("command:")), "the first command is chosen");

    // The name leads to its line, and the file in front before is where going back leads.
    go_to(&mut window, "cursor_high");
    window.key(Key::Enter, None);
    until(&mut window, "the file", |app| app.editor.active_path().is_some_and(|path| path.ends_with("cursor_pad.rs")));
    assert!(!app(&mut window).nav_picker_open());

    // Files come first where somebody looks for files.
    open(&mut window, AppAction::OpenQuickOpen);
    look_for(&mut window, "cursor");
    assert_eq!(app(&mut window).nav_picker_rows()[..2], ["Files", "cursor_pad.rs"]);
    // The last row looks for it in the text of all files. It gets another name once the hits are counted.
    until(&mut window, "the text again", |app| has(app, "In the text of 1 file"));
    let last = app(&mut window).nav_picker_rows().pop().expect("a row");
    go_to(&mut window, &last);
    window.key(Key::Enter, None);
    window.frame();
    assert_eq!(app(&mut window).sidebar_view, crate::SidebarView::Search);
    let panel = app(&mut window).search_panel.expect("the search");
    let query = app(&mut window).with_sidebar_ui(|ui| ui.get::<crate::search::SearchPanel>(panel).map(|panel| panel.state().query().to_owned()));
    assert_eq!(query.flatten().as_deref(), Some("cursor"));
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn an_empty_list_has_what_was_used_and_what_the_signs_do() {
    let (mut window, folder) = with_a_file("first-rows");
    open(&mut window, AppAction::ToggleCommandPalette);
    look_for(&mut window, "Toggle Word Wrap");
    let name = chosen(&mut window);
    window.key(Key::Enter, None);
    window.frame();
    assert!(!app(&mut window).nav_picker_open());

    open(&mut window, AppAction::ToggleCommandPalette);
    let rows = app(&mut window).nav_picker_rows();
    assert_eq!(rows[..2], ["Last used", name.as_str()]);
    assert_eq!(rows[rows.len() - 3..], ["More", "All Commands", "What the Signs Do"]);
    let many = app(&mut window).nav_picker_hint().expect("a list");
    assert!(many.ends_with(" commands"), "{many}");

    // The signs only narrow the same list.
    go_to(&mut window, "What the Signs Do");
    window.key(Key::Enter, None);
    window.frame();
    assert_eq!(app(&mut window).nav_picker_query().as_deref(), Some("?"));
    go_to(&mut window, "Commands");
    window.key(Key::Enter, None);
    window.frame();
    assert_eq!(app(&mut window).nav_picker_query().as_deref(), Some(">"));
    let all = app(&mut window).nav_picker_rows();
    assert!(all.len() > 300 && all.iter().any(|row| row == "Edit") && app(&mut window).nav_picker_open(), "{}", all.len());

    // Its keys close it again.
    app(&mut window).dispatch(AppAction::ToggleCommandPalette);
    window.frame();
    assert!(!app(&mut window).nav_picker_open());
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn the_rest_of_a_group_is_shown_in_its_place() {
    let (mut window, folder) = with_a_file("rest-of-a-group");
    open(&mut window, AppAction::ToggleCommandPalette);
    look_for(&mut window, "show");
    let before = app(&mut window).nav_picker_rows();
    let at = before.iter().position(|row| row.ends_with(" more commands")).expect("more than there is room for");
    go_to(&mut window, &before[at]);
    window.key(Key::Enter, None);
    window.frame();
    let after = app(&mut window).nav_picker_rows();
    assert_eq!(after[..at], before[..at]);
    assert_eq!(chosen(&mut window), after[at], "the first of the others is chosen");
    assert!(after.len() > before.len() && !after.iter().any(|row| row.ends_with(" more commands")), "{after:?}");
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn a_setting_opens_where_it_is_changed() {
    let (mut window, folder) = with_a_file("found-setting");
    open(&mut window, AppAction::ToggleCommandPalette);
    look_for(&mut window, "repeat delay");
    let row = app(&mut window).nav_picker_rows();
    let id = |app: &HexApp| app.nav_picker_chosen().map(|row| row.id).unwrap_or_default();
    for _ in 0..row.len() {
        if id(app(&mut window)).starts_with("setting:") {
            break;
        }
        window.key(Key::Down, None);
    }
    assert!(id(app(&mut window)).starts_with("setting:"), "{row:?}");
    window.key(Key::Enter, None);
    window.frame();
    assert!(app(&mut window).settings_window().is_some());
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn a_theme_is_only_tried_out_until_the_list_closes() {
    let (mut window, folder) = with_a_file("tried-out");
    let theme = |window: &mut Window| app(window).theme.key().to_owned();
    let before = theme(&mut window);
    app(&mut window).dispatch(AppAction::RunCommand("preferences.color_theme".to_owned()));
    window.frame();
    assert_eq!(app(&mut window).dawn_picker().chosen().map(|row| row.says.clone()).as_deref(), Some("current"));
    assert_eq!(theme(&mut window), before);
    window.key(Key::Down, None);
    window.frame();
    let other = theme(&mut window);
    assert_ne!(other, before, "the row that somebody went to shows itself");
    window.key(Key::Escape, None);
    window.frame();
    assert_eq!(theme(&mut window), before);

    // In the list for everything the same, and there the first row that fits doesn't show itself yet.
    open(&mut window, AppAction::ToggleCommandPalette);
    look_for(&mut window, "theme mode");
    look_for(&mut window, ": ");
    assert_eq!(theme(&mut window), before);
    window.key(Key::Escape, None);
    window.frame();
    assert_eq!(theme(&mut window), before);
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn a_calculation_is_answered_and_copied() {
    let (mut window, folder) = with_a_file("calculated");
    open(&mut window, AppAction::ToggleCommandPalette);
    window.types("=6*7");
    window.frame();
    assert_eq!(chosen(&mut window), "= 42");
    window.key(Key::Enter, None);
    window.frame();
    assert!(!app(&mut window).nav_picker_open());
    assert_eq!(app(&mut window).status.message, "Copied 42");
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn renaming_means_the_name_that_the_caret_is_at() {
    let (mut window, folder) = with_a_file("rename-what");
    let near = |window: &mut Window, line: usize, column: usize| {
        app(window).with_editor(|ed| ed.go_to_position(line, column));
        app(window).mount_active_editor();
        app(window).nav_read_sources().near.contains(&"lsp.rename")
    };
    assert!(near(&mut window, 1, 5), "in the name of a function");
    assert!(!near(&mut window, 1, 1), "in front of the line");
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn names_of_large_files_are_read_when_somebody_wants_them() {
    let (mut window, folder) = with_a_file("large-names");
    let text = format!("fn kept_in_a_large_file() {{}}\n{}", "// a line of a file that is long\n".repeat(40_000));
    fs::write(folder.join("project").join("large.rs"), text).expect("a file");
    app(&mut window).nav_invalidate_index();
    open(&mut window, AppAction::OpenQuickOpen);
    look_for(&mut window, "#kept_in_a");
    let says = ["No name fits", "1 file over 1 MB not searched for symbols", "Search them too"];
    until(&mut window, "what is missing", |app| app.nav_picker_rows() == says);
    assert_eq!(chosen(&mut window), "Search them too");
    window.key(Key::Enter, None);
    until(&mut window, "the name", |app| app.nav_picker_rows() == ["kept_in_a_large_file"]);
    window.key(Key::Enter, None);
    until(&mut window, "the file", |app| app.editor.active_path().is_some_and(|path| path.ends_with("large.rs")));
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn an_open_file_with_errors_says_how_many() {
    let (mut window, folder) = with_a_file("list-errors");
    let hex = app(&mut window);
    let path = hex.editor.active_path().expect("a file").to_path_buf();
    let item = |line, severity| crate::bridge::DiagnosticItem {
        path: path.clone(),
        line,
        column: 0,
        length: 1,
        message: "wrong".to_owned(),
        severity,
        source: String::new(),
    };
    use crate::bridge::Severity::{Error, Warning};
    let items = [item(0, Error), item(1, Warning), item(2, Error)];
    hex.with_editor(|ed| ed.set_diagnostics(&items));
    let roots = hex.nav_roots();
    assert_eq!(hex.nav_tab_rows("", &roots)[0].shown.says, "2 errors");
    drop(window);
    let _ = fs::remove_dir_all(folder);
}
