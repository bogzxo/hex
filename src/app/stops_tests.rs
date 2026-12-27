//! Breakpoints as somebody who edits sees them: drawn when they are set, at their lines, and there the next day.

use std::path::Path;

use horizon_core::Vec2;
use horizon_input::Key;
use horizon_ui::Action;

use crate::HexApp;
use crate::app::pointer_tests::place;
use crate::app::shortcut_tests::{app, with_a_file};
use crate::app::tab_tests::tap;
use crate::app::typing_tests::Window;
use crate::bridge::AppAction;

/// The lines with a dot in the text that is in the window.
fn drawn(window: &mut Window) -> Vec<usize> {
    let marks = app(window)
        .with_mounted_editor(|editor| editor.breakpoint_marks().keys().copied().collect::<Vec<_>>());
    let mut marks = marks.expect("an editor");
    marks.sort_unstable();
    marks
}

/// Puts the caret in front of `line`, counted from 1.
fn go_to(window: &mut Window, file: &Path, line: usize) {
    let app = app(window);
    app.focus_editor_slot();
    app.open_file_at(file.to_owned(), Some(line), Some(1));
    window.frame();
}

#[test]
fn f9_draws_a_breakpoint_that_stays_with_its_line_and_comes_back() {
    let (mut window, folder) = with_a_file("stops");
    let file = folder.join("project/main.rs");
    go_to(&mut window, &file, 3);
    tap(&mut window, Key::F9);
    let line = app(&mut window).tools.debug.all_breakpoints()[0].line as usize;
    assert_eq!(drawn(&mut window), [line]);

    go_to(&mut window, &file, 1);
    tap(&mut window, Key::Enter);
    window.frame();
    assert_eq!(drawn(&mut window), [line + 1], "a line above it is new");

    // Another project has its own, and this one's are there when it is opened again.
    let app = app(&mut window);
    let project = app.primary_root();
    app.tools_on_workspace_opened(None, Vec::new());
    assert_eq!(app.tools.debug.breakpoint_count(), 0);
    app.tools_on_workspace_opened(project, Vec::new());
    assert_eq!(app.tools.debug.breakpoint_count(), 1);
    app.mount_active_editor();
    window.frame();
    assert_eq!(drawn(&mut window), [line + 1]);
}

#[test]
fn a_right_click_beside_a_line_has_the_menu_of_its_breakpoint() {
    let (mut window, folder) = with_a_file("stop-menu");
    let file = folder.join("project/main.rs");
    go_to(&mut window, &file, 3);
    let code = place(&mut window, 1, 0);
    let strip = |app: &mut HexApp, line: usize| {
        let find = |code: &mut horizon_ui::editor::CodeEditor| {
            let row = code.place_of(horizon_text::TextPosition::new(line, 0))?;
            (0..row.x as i32).map(|x| Vec2::new(x as f32, row.center().y)).find(|at| code.breakpoint_line_at(*at).is_some())
        };
        app.with_mounted_editor(find).flatten().expect("the strip of the breakpoints")
    };
    let app = app(&mut window);
    assert!(app.stop_menu_at(code).is_none(), "the code has its own menu");
    let at = strip(app, 1) + Vec2::new(2.0, 0.0);
    let run = |app: &mut HexApp, does: &str| {
        let (_, actions) = app.stop_menu_at(at).expect("the menu").into_parts();
        let action = actions.into_iter().find(|action| match action {
            AppAction::RunCommand(id) => id.contains(does),
            _ => false,
        });
        app.dispatch(action.expect("the entry"));
    };
    run(app, "condition");
    let input = app.tools_state.stop_prompt.as_ref().expect("the box").input();
    app.stop_handle_ui_action(input, &Action::Submitted("x > 2".to_owned()));
    assert!(app.tools_state.stop_prompt.is_none());
    let stop = app.tools.debug.all_breakpoints()[0].clone();
    assert_eq!((stop.line, stop.condition.as_deref()), (1, Some("x > 2")));
    run(app, "enable");
    assert!(!app.tools.debug.all_breakpoints()[0].enabled);
    run(app, "toggle");
    assert_eq!(app.tools.debug.breakpoint_count(), 0);
}
