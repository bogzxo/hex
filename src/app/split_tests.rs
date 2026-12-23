//! One file shown twice, side by side.

use horizon_text::TextPosition;

use crate::HexApp;
use crate::app::shortcut_tests::{app, with_a_file};
use crate::app::typing_tests::Window;
use crate::bridge::AppAction;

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
