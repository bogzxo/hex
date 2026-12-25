//! The keyboard is where a person looks for it: in what was opened last, and after Escape in the text.

use std::fs;
use std::sync::Arc;

use horizon::ui::platform::{InjectableDialogs, PlatformDialogs};
use horizon_input::InputEvent;

use crate::app::safety_tests::{ESCAPE, PLACES, go_to, text};
use crate::app::shortcut_tests::{LEAVE_ALONE, TEXT, app, begin_again, press, with_a_file};
use crate::app::typing_tests::Window;
use crate::bridge::{AppAction, BottomTab, SidebarView};

/// Types a letter and says whether the file in front has it.
fn typing_arrives(window: &mut Window) -> bool {
    window.0.push_input(InputEvent::Text("\u{e9}".to_owned()));
    window.frame();
    window.frame();
    text(window).is_some_and(|text| text.contains('\u{e9}'))
}

#[test]
fn escape_leads_back_to_the_text_from_everything_a_command_opens() {
    let dialogs = Arc::new(InjectableDialogs::default());
    let _scope = PlatformDialogs::use_on_this_thread(dialogs);
    let (mut window, mut folder) = with_a_file("escape-commands");
    let commands = app(&mut window).commands.clone();
    let mut wrong = Vec::new();
    let mut left = 0;
    for command in commands {
        let id = command.id;
        // Escape is the shell's in a terminal, and with the last file closed there is no text.
        let none = ["file.close_tab", "documents.close_all", "panel.terminal"];
        if LEAVE_ALONE.iter().any(|start| id.starts_with(start)) || none.contains(&&*id) {
            continue;
        }
        begin_again(&mut window);
        app(&mut window).dispatch(command.action.clone());
        window.frame();
        window.frame();
        let mut presses = 0;
        while !app(&mut window).shell_command_context().editor_focused && presses < 3 {
            presses += 1;
            press(&mut window, ESCAPE);
        }
        left += usize::from(presses > 0);
        let arrives = typing_arrives(&mut window);
        if !arrives {
            let ctx = app(&mut window).shell_command_context();
            wrong.push(format!("{id} after {presses}: {ctx:?}"));
        } else if presses > 2 {
            wrong.push(format!("{id} takes {presses} times Escape"));
        }
        let _ = fs::remove_dir_all(&folder);
        (window, folder) = with_a_file("escape-commands");
    }
    let _ = fs::remove_dir_all(&folder);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(left > 20, "some take the keyboard, {left}");
}

#[test]
fn a_file_that_is_opened_by_a_key_has_the_keyboard() {
    let mut wrong = Vec::new();
    for place in PLACES {
        // These are closed first.
        if ["rename", "settings"].contains(&place.name) {
            continue;
        }
        for what in ["new", "open", "again", "next tab", "line"] {
            let (mut window, folder) = with_a_file("opened");
            let other = folder.join("project/other.rs");
            fs::write(&other, TEXT).expect("a file");
            let main = folder.join("project/main.rs");
            if what == "next tab" {
                app(&mut window).dispatch(AppAction::OpenFile(other.clone()));
                window.frame();
                app(&mut window).dispatch(AppAction::OpenFile(main.clone()));
                window.frame();
            }
            go_to(&mut window, &folder, place);
            if app(&mut window).shell_command_context().palette_open {
                press(&mut window, ESCAPE);
            }
            app(&mut window).dispatch(match what {
                "new" => AppAction::NewFile,
                "open" => AppAction::OpenFile(other),
                "again" => AppAction::OpenFile(main),
                "next tab" => AppAction::NextTab,
                _ => AppAction::GoToLine(3),
            });
            window.frame();
            window.frame();
            if !typing_arrives(&mut window) {
                wrong.push(format!("{what} from {}", place.name));
            }
            drop(window);
            let _ = fs::remove_dir_all(&folder);
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn what_is_typed_after_opening_the_search_is_looked_for() {
    for action in [AppAction::FindInFile, AppAction::ReplaceInFile] {
        for from in ["text", "sidebar"] {
            let (mut window, folder) = with_a_file("search-typed");
            begin_again(&mut window);
            if from == "sidebar" {
                app(&mut window).dispatch(AppAction::ShowSidebarView(SidebarView::Explorer));
                window.frame();
                window.frame();
            }
            assert_eq!(keyboard(&mut window), from);
            app(&mut window).dispatch(action.clone());
            // The first letters come before the search was ever painted.
            window.0.push_input(InputEvent::Text("tw".to_owned()));
            window.frame();
            window.0.push_input(InputEvent::Text("o".to_owned()));
            window.frame();
            let query = app(&mut window).with_mounted_editor(|code| code.find_texts().0.to_owned());
            assert_eq!(query.as_deref(), Some("two"), "{action:?} from {from}");
            assert_eq!(text(&mut window).as_deref(), Some(TEXT));
            drop(window);
            let _ = fs::remove_dir_all(&folder);
        }
    }
}

/// Which panel has the keyboard, `text` when the text has it and `none` for a window or a box.
fn keyboard(window: &mut Window) -> String {
    let app = app(window);
    let pane = app.keyboard_pane();
    let text = app.shell_command_context().editor_focused;
    pane.unwrap_or_else(|| if text { "text" } else { "none" }.to_owned())
}

#[test]
fn a_panel_that_is_closed_or_only_brought_up_leaves_the_keyboard_with_the_text() {
    let dialogs = Arc::new(InjectableDialogs::default());
    let _scope = PlatformDialogs::use_on_this_thread(dialogs);
    // Who has the keyboard after a command ran once, twice and three times.
    let steps = [
        ("view.toggle_sidebar", ["text", "text", "text"]),
        ("view.toggle_bottom", ["bottom", "text", "bottom"]),
        ("view.explorer", ["sidebar", "text", "sidebar"]),
        ("view.search", ["sidebar", "text", "sidebar"]),
        ("view.vcs", ["sidebar", "text", "sidebar"]),
        ("view.tools", ["sidebar", "text", "sidebar"]),
        ("panel.problems", ["bottom", "bottom", "bottom"]),
        ("panel.output", ["bottom", "bottom", "bottom"]),
        ("vcs.refresh", ["text", "text", "text"]),
        ("dawn.zen", ["text", "text", "text"]),
        ("dawn.focus", ["text", "text", "text"]),
    ];
    let mut wrong = Vec::new();
    for (id, expected) in steps {
        let (mut window, folder) = with_a_file("panels");
        begin_again(&mut window);
        let commands = &app(&mut window).commands;
        let action = commands.iter().find(|command| command.id == id);
        let action = action.expect(id).action.clone();
        let mut had = Vec::new();
        for _ in expected {
            app(&mut window).dispatch(action.clone());
            window.frame();
            window.frame();
            had.push(keyboard(&mut window));
        }
        if had != expected {
            wrong.push(format!("{id} {had:?}"));
        }
        drop(window);
        let _ = fs::remove_dir_all(&folder);
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_build_that_fails_takes_no_keyboard_from_the_text() {
    let (mut window, folder) = with_a_file("brought-up");
    for action in [
        AppAction::RevealBottomTab(BottomTab::Problems),
        AppAction::RevealBottomTab(BottomTab::Output),
        AppAction::RevealSidebarView(SidebarView::Tools),
        AppAction::RevealSidebarView(SidebarView::Tools),
    ] {
        app(&mut window).dispatch(action.clone());
        window.frame();
        window.frame();
        assert_eq!(keyboard(&mut window), "text", "{action:?}");
    }
    assert!(app(&mut window).sidebar_visible);
    assert!(app(&mut window).bottom_visible);
    assert!(typing_arrives(&mut window));
    drop(window);
    let _ = fs::remove_dir_all(&folder);
}

#[test]
fn a_folder_opened_with_the_left_side_closed_shows_its_files() {
    let (mut window, folder) = with_a_file("left-closed");
    let other = folder.join("other");
    fs::create_dir_all(&other).expect("a folder");
    fs::write(other.join("notes.md"), "words\n").expect("a file");
    for view in [SidebarView::Explorer, SidebarView::Tools] {
        let hex = app(&mut window);
        hex.open_folder(folder.join("project"));
        hex.dispatch(AppAction::RevealSidebarView(view));
        window.frame();
        app(&mut window).dispatch(AppAction::ToggleSidebar);
        window.frame();
        assert!(!app(&mut window).sidebar_visible);
        app(&mut window).open_folder(other.clone());
        window.frame();
        let hex = app(&mut window);
        assert!(hex.sidebar_visible && hex.sidebar_view == SidebarView::Explorer, "{view:?}");
        assert_eq!(hex.primary_root().as_deref(), Some(other.as_path()));
    }
    drop(window);
    let _ = fs::remove_dir_all(&folder);
}
