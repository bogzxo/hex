use std::fs;

use horizon::prelude::GameEngine;
use horizon_input::Key;
use horizon_ui::commands::parse_chord;

use super::*;
use crate::app::args::{LaunchOptions, parse_args};
use crate::app::shortcut_tests::{TEXT, app, press, with_a_file};
use crate::app::typing_tests::Window;

fn keys(window: &mut Window, keys: &str) {
    press(window, parse_chord(keys).expect("keys").first);
}

fn run(window: &mut Window, command: &str) {
    app(window).dispatch(AppAction::RunCommand(command.to_owned()));
    window.frame();
    window.frame();
}

/// Hex with the data of `folder`, as the command line starts it.
fn hex(folder: &Path, options: LaunchOptions) -> Window {
    let mut app = HexApp::new(options);
    app.test_data_dir = Some(folder.join("data"));
    let mut window = Window(GameEngine::new(Default::default()));
    window.0.set_scene(app);
    window.frame();
    window.frame();
    window
}

fn end(mut window: Window) {
    assert!(window.0.close_requested(), "Hex does not close");
}

/// The folders and the files that are open, by their names.
fn open(window: &mut Window) -> (Vec<String>, Vec<String>) {
    let app = app(window);
    let name = |path: &Path| path.file_name().expect("a name").to_string_lossy().into_owned();
    let folders = app.workspace_folders().iter().map(|folder| name(folder)).collect();
    (folders, app.editor.tabs().iter().filter_map(|tab| tab.path()).map(name).collect())
}

fn names(folders: &[&str], files: &[&str]) -> (Vec<String>, Vec<String>) {
    let owned = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect();
    (owned(folders), owned(files))
}

#[test]
fn a_window_beside_another_starts_empty_and_goes_on_when_that_is_gone() {
    let (window, folder) = with_a_file("two-windows");
    let second = folder.join("second");
    fs::create_dir_all(&second).expect("a folder");
    fs::write(second.join("b.rs"), TEXT).expect("a file");
    end(window);

    let beside = || LaunchOptions { own_window: true, ..LaunchOptions::default() };
    let mut one = hex(&folder, LaunchOptions::default());
    assert_eq!(open(&mut one), names(&["project"], &["main.rs"]));
    let mut two = hex(&folder, beside());
    assert_eq!(open(&mut two), names(&[], &[]), "what is open belongs to the first window");
    app(&mut two).dispatch(AppAction::OpenFolder(second.clone()));
    app(&mut two).dispatch(AppAction::OpenFile(second.join("b.rs")));
    two.frame();
    assert_eq!(open(&mut two), names(&["second"], &["b.rs"]));
    end(two);
    // The second window has changed nothing for the first, except what was opened lately.
    end(one);
    let mut one = hex(&folder, LaunchOptions::default());
    assert_eq!(open(&mut one), names(&["project"], &["main.rs"]));
    let recent = app(&mut one).session_state.controller.recent_folders().entries().to_vec();
    assert_eq!(recent.iter().map(|path| path.ends_with("second")).collect::<Vec<_>>(), [true, false], "{recent:?}");

    // The first window is closed before the other.
    let mut two = hex(&folder, LaunchOptions { folder: Some(second.clone()), ..beside() });
    app(&mut two).dispatch(AppAction::OpenFile(second.join("b.rs")));
    two.frame();
    end(one);
    end(two);
    let mut last = hex(&folder, LaunchOptions::default());
    assert_eq!(open(&mut last), names(&["second"], &["b.rs"]));
    drop(last);
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn another_window_is_started_with_its_folder() {
    let here = std::env::temp_dir();
    let read = |folder: Option<&Path>| {
        let args = another_window(folder).into_iter().map(|arg| arg.into_string().expect("a text"));
        parse_args(args, &here).expect("arguments")
    };
    let empty = read(None);
    assert!(empty.own_window && empty.folder.is_none());
    let with_folder = read(Some(&here));
    assert!(with_folder.own_window);
    assert!(crate::workspace::paths_same(with_folder.folder.as_deref().expect("a folder"), &here));
}

#[test]
fn a_closed_folder_takes_its_files_and_settings_along_and_leaves_what_is_not_saved() {
    let (mut window, folder) = with_a_file("close-folder");
    let project = folder.join("project");
    fs::write(project.join("typed.rs"), TEXT).expect("a file");
    let with_settings = folder.join("with-settings");
    fs::create_dir_all(with_settings.join(".hex")).expect("a folder");
    fs::write(with_settings.join("a.rs"), TEXT).expect("a file");
    fs::write(with_settings.join("typed.rs"), TEXT).expect("a file");
    let usual = app(&mut window).settings.borrow().wrap_code;
    let settings = format!("let editor = {{ wrap_code: {} }};\n", !usual);
    fs::write(with_settings.join(".hex/settings.hor"), settings).expect("settings");
    app(&mut window).dispatch(AppAction::OpenFolder(with_settings.clone()));
    app(&mut window).dispatch(AppAction::OpenFile(with_settings.join("a.rs")));
    app(&mut window).dispatch(AppAction::OpenFile(with_settings.join("typed.rs")));
    window.frame();
    window.types("x");
    assert_eq!(open(&mut window), names(&["with-settings"], &["a.rs", "typed.rs"]));
    assert_eq!(app(&mut window).settings.borrow().wrap_code, !usual, "the settings of the project count");

    keys(&mut window, "Ctrl+K");
    keys(&mut window, "F");
    window.frame();
    assert_eq!(open(&mut window), names(&[], &["typed.rs"]));
    assert!(app(&mut window).status.message.starts_with("Closed "), "{}", app(&mut window).status.message);
    assert_eq!(app(&mut window).settings.borrow().wrap_code, usual, "and no longer without it");

    // Of two folders the second one's settings count once the first is gone.
    app(&mut window).dispatch(AppAction::OpenFolder(project.clone()));
    app(&mut window).workspace_add_folder(with_settings.clone());
    window.frame();
    assert_eq!(app(&mut window).settings.borrow().wrap_code, usual);
    app(&mut window).workspace_remove_folder(&project);
    window.frame();
    assert_eq!(app(&mut window).settings.borrow().wrap_code, !usual);
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn the_recent_list_opens_a_folder_and_forgets_one_that_is_gone() {
    let (mut window, folder) = with_a_file("open-recent");
    let (first, gone) = (folder.join("project"), folder.join("gone"));
    fs::create_dir_all(&gone).expect("a folder");
    fs::write(gone.join("old.rs"), TEXT).expect("a file");
    app(&mut window).dispatch(AppAction::OpenFolder(gone.clone()));
    app(&mut window).dispatch(AppAction::OpenFile(gone.join("old.rs")));
    app(&mut window).dispatch(AppAction::OpenFolder(first.clone()));
    window.frame();
    fs::remove_dir_all(&gone).expect("removed");

    run(&mut window, "file.open_recent");
    assert_eq!(app(&mut window).dawn_picker_rows(), ["Folders", "gone", "Files", "old.rs", "main.rs"]);
    window.types("gone");
    window.key(Key::Enter, None);
    window.frame();
    window.frame();
    let app_now = app(&mut window);
    assert!(app_now.status.message.ends_with("not found"), "{}", app_now.status.message);
    assert_eq!(open(&mut window).0, ["project"], "the open folder stays");
    run(&mut window, "file.open_recent");
    assert_eq!(app(&mut window).dawn_picker_rows(), ["Files", "old.rs", "main.rs"]);
    window.key(Key::Escape, None);

    app(&mut window).dispatch(AppAction::OpenFolder(folder.join("data")));
    window.frame();
    run(&mut window, "file.open_recent");
    window.types("project");
    window.key(Key::Enter, None);
    window.frame();
    window.frame();
    assert_eq!(open(&mut window).0, ["project"]);

    run(&mut window, "file.clear_recent");
    run(&mut window, "file.open_recent");
    assert_eq!(app(&mut window).status.message, "No other recent files or folders");
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn f6_walks_through_the_parts_that_are_open() {
    let (mut window, folder) = with_a_file("parts");
    let now = |window: &mut Window| match app(window).keyboard_pane().as_deref() {
        Some(SIDEBAR_ID) => Part::SideBar,
        Some(BOTTOM_ID) => Part::Panel,
        _ => Part::Editor,
    };
    app(&mut window).dispatch(AppAction::ShowSidebarView(SidebarView::Explorer));
    app(&mut window).dispatch(AppAction::ShowBottomTab(crate::bridge::BottomTab::Problems));
    keys(&mut window, "Ctrl+1");
    assert_eq!(now(&mut window), Part::Editor);
    let mut seen = Vec::new();
    for step in ["F6", "F6", "F6", "Shift+F6", "Shift+F6", "Shift+F6"] {
        keys(&mut window, step);
        seen.push(now(&mut window));
    }
    assert_eq!(seen, [Part::Panel, Part::SideBar, Part::Editor, Part::SideBar, Part::Panel, Part::Editor]);
    // What is closed is left out, and typing goes on where it was.
    app(&mut window).dispatch(AppAction::ToggleBottomPanel);
    window.frame();
    keys(&mut window, "Ctrl+1");
    keys(&mut window, "F6");
    assert_eq!(now(&mut window), Part::SideBar);
    keys(&mut window, "F6");
    assert_eq!(now(&mut window), Part::Editor);
    window.types("x");
    assert_eq!(window.text().len(), TEXT.len() + 1);
    // A part that is closed opens when it is asked for.
    run(&mut window, "view.focus_panel");
    assert!(app(&mut window).bottom_visible);
    assert_eq!(now(&mut window), Part::Panel);
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn full_screen_has_two_keys_and_says_how_to_leave_it() {
    let (mut window, folder) = with_a_file("full-screen");
    for step in ["F11", "Shift+Alt+Enter"] {
        app(&mut window).set_status("", false);
        keys(&mut window, step);
        assert_eq!(app(&mut window).status.message, crate::settings::keys_shown("Shift+Alt+Enter exits full screen"), "{step}");
    }
    assert_eq!(window.text(), TEXT);
    drop(window);
    let _ = fs::remove_dir_all(folder);
}
