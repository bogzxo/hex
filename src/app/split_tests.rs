//! One file shown twice, side by side or one above the other.

use horizon::GameEngine;
use horizon_core::{Rect, Vec2};
use horizon_input::{MouseButton, Phase};
use horizon_text::TextPosition;

use crate::HexApp;
use crate::app::args::LaunchOptions;
use crate::app::pointer_tests::{move_to, pointer};
use crate::app::shortcut_tests::{app, with_a_file};
use crate::app::typing_tests::Window;
use crate::bridge::AppAction;
use crate::editor::SPLIT_GAP;

fn run(window: &mut Window, command: &str) {
    app(window)
        .queue
        .push(AppAction::RunCommand(command.to_owned()));
    for _ in 0..3 {
        window.frame();
    }
}

fn beside(window: &mut Window) -> (String, TextPosition) {
    app(window)
        .documents_with_split_editor(|code| (code.document().text(), code.caret_position()))
        .expect("a second pane")
}

fn caret(window: &mut Window) -> TextPosition {
    app(window)
        .with_mounted_editor(|code| code.caret_position())
        .expect("an editor")
}

/// Where the pane is that is written in, and where the other one is.
fn panes(window: &mut Window) -> (Rect, Rect) {
    let app = app(window);
    let slots = [app.editor_slot, app.documents_secondary_slot()];
    let [active, other] = slots.map(|slot| app.read_center_ui(|ui| ui.bounds(slot?)).flatten().unwrap_or(Rect::ZERO));
    (active, other)
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1.0
}

/// Clicks before the first letter of a line in the second pane.
fn click_beside(window: &mut Window, line: usize) {
    let place = app(window)
        .documents_with_split_editor(|code| code.place_of(TextPosition::new(line, 0)))
        .flatten()
        .expect("the line is in view");
    window.click(place.x + 1.0, place.center().y);
    window.frame();
    window.frame();
}

#[test]
fn a_file_is_shown_twice_and_written_in_either_pane() {
    let (mut window, _folder) = with_a_file("twice");
    let before = window.text();
    let app_ = app(&mut window);
    app_.focus_editor_slot();
    app_.with_mounted_editor(|code| {
        code.document_mut().move_to(TextPosition::new(0, 0), false);
    });
    run(&mut window, "editor.split");
    assert!(app(&mut window).editor.is_twin());
    assert_eq!(beside(&mut window).0, before);

    // The new pane has the keyboard. What is written in it shows in the other.
    assert!(!app(&mut window).editor.active_pane_is_left());
    window.types("a");
    assert_eq!(window.text(), format!("a{before}"));
    assert_eq!(beside(&mut window).0, window.text());

    // A click goes over, and writing goes on where it was clicked, in the same text.
    click_beside(&mut window, 1);
    assert_eq!(caret(&mut window), TextPosition::new(1, 0));
    assert_eq!(beside(&mut window).1, TextPosition::new(0, 1));
    assert!(app(&mut window).editor.active_pane_is_left());
    window.types("b");
    let mut lines: Vec<String> = before.split('\n').map(str::to_owned).collect();
    lines[0].insert(0, 'a');
    lines[1].insert(0, 'b');
    assert_eq!(window.text(), lines.join("\n"));
    assert_eq!(beside(&mut window).0, window.text());

    // One history: undoing on the left takes back what was written on the right.
    run(&mut window, "edit.undo");
    run(&mut window, "edit.undo");
    assert_eq!(window.text(), before);
    assert_eq!(beside(&mut window).0, before);

    // Back again, the panes keep their sides.
    click_beside(&mut window, 0);
    assert!(!app(&mut window).editor.active_pane_is_left());

    // Joined, the pane that was written in stays.
    run(&mut window, "editor.split");
    assert!(!app(&mut window).editor.is_split());
    window.types("c");
    assert_eq!(window.text(), format!("c{before}"));
}

#[test]
fn another_file_or_closing_ends_the_second_view() {
    let (mut window, folder) = with_a_file("twice-ends");
    let other = folder.join("project/other.rs");
    std::fs::write(&other, "fn other() {}\n").expect("a second file");
    let before = window.text();
    run(&mut window, "editor.split");
    assert!(app(&mut window).editor.is_twin());
    window.types("x");

    // The file that was shown twice stays beside the new one, with what was written.
    app(&mut window).open_file_at(other, None, None);
    window.frame();
    window.frame();
    let app_ = app(&mut window);
    assert!(app_.editor.is_split() && !app_.editor.is_twin());
    assert_eq!(window.text(), "fn other() {}\n");
    assert!(beside(&mut window).0.contains('x'));
    assert!(!app(&mut window).editor.active_pane_is_left());

    // Going to the other pane moves neither, whatever the order of the tabs is.
    click_beside(&mut window, 0);
    assert!(window.text().contains('x'));
    assert!(app(&mut window).editor.active_pane_is_left());
    click_beside(&mut window, 0);

    // With two files open the command shows the one in front twice.
    run(&mut window, "editor.split");
    assert!(!app(&mut window).editor.is_split());
    run(&mut window, "editor.split");
    assert_eq!(beside(&mut window).0, "fn other() {}\n");
    let index = app(&mut window).editor.active_index().expect("a tab");
    app(&mut window).with_editor(|editor| editor.close_tab_force(index));
    app(&mut window).mount_active_editor();
    window.frame();
    let app_: &mut HexApp = app(&mut window);
    assert!(!app_.editor.is_split());
    assert_eq!(window.text().len(), before.len() + 1);
}

#[test]
fn split_editor_down_puts_the_second_pane_below() {
    let (mut window, _folder) = with_a_file("above");
    window.comes_to_rest();
    let before = window.text();
    let whole = panes(&mut window).0;
    run(&mut window, "editor.split_down");
    assert!(app(&mut window).editor.is_twin());

    // The lower one is new and has the keyboard. Both together are as large as the editor was.
    let (lower, upper) = panes(&mut window);
    assert!(near(upper.y, whole.y) && near(lower.bottom(), whole.bottom()), "{whole:?} {upper:?} {lower:?}");
    assert!(near(lower.y, upper.bottom() + SPLIT_GAP), "{upper:?} {lower:?}");
    assert!([upper, lower].iter().all(|pane| near(pane.x, whole.x) && near(pane.width, whole.width)), "{whole:?} {upper:?} {lower:?}");
    window.types("a");
    assert_eq!(beside(&mut window).0, window.text());

    // The divider between them goes up and down.
    let divider = Vec2::new(upper.center().x, upper.bottom() + SPLIT_GAP * 0.5);
    let to = divider - Vec2::new(0.0, 60.0);
    pointer(&mut window, Phase::Down, divider, MouseButton::Left);
    move_to(&mut window, divider, to);
    pointer(&mut window, Phase::Up, to, MouseButton::Left);
    window.frame();
    let (moved, shorter) = panes(&mut window);
    assert!(near(shorter.height, upper.height - 60.0), "{upper:?} {shorter:?}");
    assert!(near(moved.bottom(), whole.bottom()), "{whole:?} {moved:?}");

    run(&mut window, "view.focus_upper_editor");
    assert!(app(&mut window).editor.active_pane_is_left());
    assert!(panes(&mut window).0.y < panes(&mut window).1.y);

    // The other command turns the panes, and the same one again joins them.
    run(&mut window, "editor.split");
    assert!(app(&mut window).editor.is_twin());
    let (left, right) = panes(&mut window);
    assert!(near(left.y, right.y) && near(left.height, whole.height), "{left:?} {right:?}");
    assert!(near(right.x, left.right() + SPLIT_GAP), "{left:?} {right:?}");
    run(&mut window, "editor.split");
    assert!(!app(&mut window).editor.is_split());
    let joined = panes(&mut window).0;
    assert!(near(joined.y, whole.y) && near(joined.height, whole.height), "{whole:?} {joined:?}");
    assert_eq!(window.text().len(), before.len() + 1);
}

/// Which side a pane was on was read from the session but never written into it.
#[test]
fn a_split_is_the_same_after_a_restart() {
    let (mut window, folder) = with_a_file("split-again");
    let other = folder.join("project/other.rs");
    std::fs::write(&other, "fn other() {}\n").expect("a second file");
    run(&mut window, "editor.split_down");
    app(&mut window).open_file_at(other, None, None);
    window.frame();
    window.frame();
    let was = panes(&mut window);
    assert!(was.0.y > was.1.y, "the new file is in the lower pane, {was:?}");
    app(&mut window).session_shutdown();
    drop(window);

    let mut again = HexApp::new(LaunchOptions::default());
    again.test_data_dir = Some(folder.join("data"));
    let mut window = Window(GameEngine::new(Default::default()));
    window.0.set_scene(again);
    for _ in 0..4 {
        window.frame();
    }
    let editor = &app(&mut window).editor;
    assert!(editor.is_split() && editor.is_split_stacked() && !editor.active_pane_is_left());
    assert_eq!(window.text(), "fn other() {}\n");
    let now = panes(&mut window);
    assert!(now.0.y > now.1.y, "{now:?}");
}
