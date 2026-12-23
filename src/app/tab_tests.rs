//! Going from tab to tab with the keys, and the tree of files that goes along.

use std::fs;
use std::path::PathBuf;

use horizon_input::{InputEvent, Key, Modifiers};

use crate::app::shortcut_tests::{app, with_a_file};
use crate::app::typing_tests::Window;
use crate::bridge::AppAction;
use crate::workspace::ExplorerPanel;

/// `main.rs`, `one.rs`, `two.rs` and `deep/three.rs`, opened in this order.
fn with_four_files(name: &str) -> (Window, PathBuf) {
    let (mut window, folder) = with_a_file(name);
    let project = folder.join("project");
    fs::create_dir_all(project.join("deep")).expect("a folder");
    for file in ["one.rs", "two.rs", "deep/three.rs"] {
        fs::write(project.join(file), "fn a() {}\n").expect("a file");
        app(&mut window).open_file_at(project.join(file), None, None);
        window.frame();
    }
    window.frame();
    (window, folder)
}

fn front(window: &mut Window) -> String {
    let path = app(window).editor.active_path().expect("a file in front");
    path.file_name()
        .expect("a name")
        .to_string_lossy()
        .into_owned()
}

fn hold(window: &mut Window, control: bool, shift: bool) {
    window.0.push_input(InputEvent::Modifiers(Modifiers {
        control,
        shift,
        ..Modifiers::default()
    }));
    window.frame();
}

fn tap(window: &mut Window, key: Key) {
    for down in [true, false] {
        window.0.push_input(InputEvent::Key {
            key,
            down,
            repeat: false,
        });
        window.frame();
    }
}

fn in_the_tree(window: &mut Window) -> Option<String> {
    let app = app(window);
    let panel = app.explorer_panel?;
    app.with_sidebar_ui(|ui| ui.get::<ExplorerPanel>(panel)?.selected_file_path())??
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
}

#[test]
fn control_tab_goes_through_the_tabs_in_the_order_of_use() {
    let (mut window, folder) = with_four_files("walk");
    // A short press goes to the file before, another one back.
    for expected in ["two.rs", "three.rs"] {
        hold(&mut window, true, false);
        tap(&mut window, Key::Tab);
        assert!(
            !app(&mut window).nav_picker_open(),
            "no list for a short press"
        );
        hold(&mut window, false, false);
        assert_eq!(front(&mut window), expected);
    }
    // While Control is down every press goes one further back, and nothing is opened on the way.
    hold(&mut window, true, false);
    tap(&mut window, Key::Tab);
    tap(&mut window, Key::Tab);
    assert_eq!(front(&mut window), "three.rs");
    std::thread::sleep(std::time::Duration::from_millis(160));
    window.frame();
    assert!(app(&mut window).nav_picker_open(), "the list is up");
    tap(&mut window, Key::Tab);
    // With Shift it goes the other way.
    hold(&mut window, true, true);
    tap(&mut window, Key::Tab);
    hold(&mut window, false, false);
    assert_eq!(front(&mut window), "one.rs");
    assert!(!app(&mut window).nav_picker_open());
    // The text has the keyboard again.
    window.types("x");
    assert!(window.text().starts_with('x'), "{}", window.text());

    // Shift+Control+Tab starts at the file used longest ago, and goes round.
    hold(&mut window, true, true);
    tap(&mut window, Key::Tab);
    hold(&mut window, false, false);
    assert_eq!(front(&mut window), "main.rs");
    // Escape leaves everything as it was.
    hold(&mut window, true, false);
    tap(&mut window, Key::Tab);
    tap(&mut window, Key::Escape);
    hold(&mut window, false, false);
    assert_eq!(front(&mut window), "main.rs");

    // From the palette no key is held: the list waits, and takes letters.
    app(&mut window).dispatch(AppAction::RunCommand("go.recent_tab".to_owned()));
    window.frame();
    assert!(app(&mut window).nav_picker_open());
    let app_ = app(&mut window);
    let roots = app_.nav_roots();
    let rows = app_.nav_tab_rows("", &roots);
    let details: Vec<&str> = rows.iter().map(|row| row.detail.as_str()).collect();
    assert_eq!(
        details,
        ["", "not saved", "deep", ""],
        "only what was changed is not saved"
    );
    app_.mount_active_editor();
    window.types("thr");
    tap(&mut window, Key::Enter);
    window.frame();
    assert_eq!(front(&mut window), "three.rs");

    // The commands for the strip still go by the strip.
    app(&mut window).dispatch(AppAction::PrevTab);
    assert_eq!(front(&mut window), "two.rs");
    // A closed tab leaves the one that was used before it.
    app(&mut window).dispatch(AppAction::CloseActiveTab);
    window.frame();
    assert_eq!(front(&mut window), "three.rs");
    let _ = fs::remove_dir_all(&folder);
}

#[test]
fn the_palette_changes_between_light_and_dark() {
    let (mut window, folder) = with_a_file("modes");
    let mut title = |mode: &str| {
        app(&mut window).dispatch(AppAction::ToggleCommandPalette);
        window.frame();
        window.types(&format!("theme mode {mode}"));
        tap(&mut window, Key::Enter);
        window.frame();
        app(&mut window).theme.title().to_owned()
    };
    let (light, dark) = (title("light"), title("dark"));
    assert_eq!(
        (light.as_str(), dark.as_str()),
        ("Solstice Day", "Solstice")
    );
    let _ = fs::remove_dir_all(&folder);
}

#[test]
fn the_tree_shows_the_file_in_front() {
    let (mut window, folder) = with_four_files("follow");
    assert_eq!(in_the_tree(&mut window).as_deref(), Some("three.rs"));
    let app_ = app(&mut window);
    let panel = app_.explorer_panel.expect("the tree");
    let scrolled =
        app_.with_sidebar_ui(|ui| ui.get::<ExplorerPanel>(panel).map(ExplorerPanel::scroll_y));
    assert_eq!(
        scrolled,
        Some(Some(0.0)),
        "all of it fits, so it does not move"
    );
    hold(&mut window, true, false);
    tap(&mut window, Key::Tab);
    hold(&mut window, false, false);
    window.frame();
    assert_eq!(in_the_tree(&mut window).as_deref(), Some("two.rs"));
    window.types("y");
    assert!(
        window.text().starts_with('y'),
        "the text keeps the keyboard"
    );

    // Hidden, it is not opened, and is right when it comes back.
    app(&mut window).dispatch(AppAction::ToggleSidebar);
    app(&mut window).dispatch(AppAction::PrevTab);
    window.frame();
    assert!(!app(&mut window).sidebar_visible);
    app(&mut window).dispatch(AppAction::ToggleSidebar);
    window.frame();
    window.frame();
    assert_eq!(in_the_tree(&mut window).as_deref(), Some("one.rs"));

    // Whoever turned it off keeps the tree where it is.
    let app_ = app(&mut window);
    app_.settings.borrow_mut().explorer_auto_reveal = false;
    app_.dispatch(AppAction::NextTab);
    window.frame();
    window.frame();
    assert_eq!(in_the_tree(&mut window).as_deref(), Some("one.rs"));
    let _ = fs::remove_dir_all(&folder);
}
