//! One file shown twice, side by side or one above the other.

use horizon::GameEngine;
use horizon_core::{Rect, Vec2};
use horizon_input::{MouseButton, Phase};
use horizon_text::TextPosition;
use horizon_ui::commands::parse_chord;

use crate::HexApp;
use crate::app::args::LaunchOptions;
use crate::app::pointer_tests::{move_to, pointer};
use crate::app::shortcut_tests::{app, press, with_a_file};
use crate::app::typing_tests::Window;
use crate::bridge::AppAction;
use crate::dock::DockWorkbenchHost;
use horizon_ui::containers::Splitter;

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

    // The lower one is new and has the keyboard. Both together are as large as the editor was, with the tabs and the
    // breadcrumbs of the lower one between them, since each says which file it has. The upper one had its breadcrumbs before.
    let (lower, upper) = panes(&mut window);
    let crumbs = app(&mut window).outline_crumbs_height();
    assert!(crumbs > 0.0 && near(upper.y, whole.y), "{whole:?} {upper:?} {crumbs}");
    assert!(near(lower.bottom(), whole.bottom()), "{whole:?} {lower:?}");
    let tabs = host(&mut window).tab_rows()[1];
    assert!(near(tabs.y, upper.bottom() + Splitter::GAP), "{upper:?} {tabs:?}");
    assert!(near(lower.y, tabs.bottom() + crumbs), "{tabs:?} {lower:?}");
    assert!([upper, lower].iter().all(|pane| near(pane.x, whole.x) && near(pane.width, whole.width)), "{whole:?} {upper:?} {lower:?}");
    window.types("a");
    assert_eq!(beside(&mut window).0, window.text());

    // The divider between them goes up and down.
    let divider = Vec2::new(upper.center().x, upper.bottom() + Splitter::GAP * 0.5);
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
    // Each has its breadcrumbs above it, as the one editor had, so they are as high as that was.
    assert!(near(left.y, right.y) && near(left.y, whole.y) && near(left.height, whole.height), "{whole:?} {left:?} {right:?}");
    assert!(near(right.x, left.right() + Splitter::GAP), "{left:?} {right:?}");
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
    assert_eq!(rows(&mut window), ["[main.rs]", "main.rs [other.rs]"]);
}

fn host(window: &mut Window) -> &mut DockWorkbenchHost {
    let app = app(window);
    let host = app.workbench_host.expect("the workbench");
    app.ui.get_mut::<DockWorkbenchHost>(host).expect("the workbench")
}

/// The tabs of both groups, the one in front of each in brackets.
fn rows(window: &mut Window) -> [String; 2] {
    let host = host(window);
    let is_there = host.tab_rows().map(|row| !row.is_empty());
    [0, 1].map(|row| {
        let strip = &host.tabs_of_mut(row).expect("the row").strip;
        let front = strip.active();
        let name = |(place, label): (usize, String)| if Some(place) == front { format!("[{label}]") } else { label };
        // One that isn't saved has a dot at its end.
        let label = |tab: &horizon_ui::choices::TabItem| format!("{}{}", tab.label, if tab.unsaved { " *" } else { "" });
        let names: Vec<_> = strip.tabs().iter().map(label).enumerate().map(name).collect();
        assert!(is_there[row] || names.is_empty(), "tabs without a place, {names:?}");
        names.join(" ")
    })
}

fn tab(window: &mut Window, row: usize, place: usize) -> Rect {
    let font = app(window).ui.font.clone();
    host(window).place_of_tab(&font, row, place)
}

/// A bit into a tab, before its icon and its name.
fn on_tab(window: &mut Window, row: usize, place: usize) -> Vec2 {
    let tab = tab(window, row, place);
    Vec2::new(tab.x + 8.0, tab.center().y)
}

/// Opens `other.rs` and `third.rs` beside `main.rs` and splits the editor, with the third one on both sides.
fn with_two_groups(name: &str) -> (Window, std::path::PathBuf) {
    let (mut window, folder) = with_a_file(name);
    for (file, text) in [("other.rs", "fn other() {}\n"), ("third.rs", "fn third() {}\n")] {
        let path = folder.join("project").join(file);
        std::fs::write(&path, text).expect("a file");
        app(&mut window).open_file_at(path, None, None);
        window.frame();
    }
    run(&mut window, "editor.split");
    window.comes_to_rest();
    (window, folder)
}

/// Lets a tab go where it was dragged to.
fn drag(window: &mut Window, from: Vec2, to: Vec2) {
    pointer(window, Phase::Down, from, MouseButton::Left);
    let half = from + (to - from) * 0.5;
    move_to(window, from, half);
    move_to(window, half, to);
    move_to(window, to, to);
    pointer(window, Phase::Up, to, MouseButton::Left);
    window.frame();
    window.comes_to_rest();
}

/// Two editors in view and one row of tabs said nothing about which file is in which.
#[test]
fn each_editor_of_a_split_has_its_own_tabs_and_breadcrumbs() {
    let (mut window, folder) = with_two_groups("groups");
    assert_eq!(rows(&mut window), ["main.rs other.rs [third.rs]", "[third.rs]"]);

    // A tab of the other row comes to the front over there, and its file is written in.
    let at = on_tab(&mut window, 0, 0);
    window.click(at.x, at.y);
    window.frame();
    assert_eq!(rows(&mut window), ["[main.rs] other.rs third.rs", "[third.rs]"]);
    assert!(app(&mut window).editor.active_pane_is_left());
    let before = window.text();
    window.types("x");
    assert_eq!(window.text().len(), before.len() + 1, "{before}");
    assert_eq!(beside(&mut window).0, "fn third() {}\n");
    window.frame();
    assert_eq!(rows(&mut window)[0], "[main.rs *] other.rs third.rs");

    // Each row stands over its editor, and so does the name of the file.
    for stacked in [false, true] {
        if stacked {
            run(&mut window, "editor.split_down");
        }
        window.comes_to_rest();
        let (left, right) = panes(&mut window);
        let tabs = host(&mut window).tab_rows();
        for (group, (pane, file)) in [(left, "main.rs"), (right, "third.rs")].into_iter().enumerate() {
            let (says, crumbs) = app(&mut window).outline_crumbs_of(group);
            assert!(says.contains(file), "{says} over {file}");
            assert!(near(crumbs.x, pane.x) && near(crumbs.width, pane.width), "{crumbs:?} {pane:?}");
            assert!(near(crumbs.bottom(), pane.y), "{crumbs:?} {pane:?}");
            assert!(near(tabs[group].bottom(), crumbs.y), "{:?} {crumbs:?}", tabs[group]);
            assert!(near(tabs[group].x, pane.x), "{:?} {pane:?}", tabs[group]);
        }
        assert!(!left.intersects(tabs[1]) && !right.intersects(tabs[0]), "{left:?} {right:?} {tabs:?}");
    }
    let _ = std::fs::remove_dir_all(folder);
}

#[test]
fn a_tab_is_dragged_into_the_other_group() {
    let (mut window, folder) = with_two_groups("groups-drag");
    // Into the other row, before the tab there. The one that stays is what its group shows then.
    let (from, to) = (on_tab(&mut window, 0, 1), on_tab(&mut window, 1, 0));
    drag(&mut window, from, to);
    assert_eq!(rows(&mut window), ["main.rs [third.rs]", "[other.rs] third.rs"]);
    assert_eq!(window.text(), "fn other() {}\n");

    // Onto the text of the other editor, where it goes behind the others as a file that is opened does.
    let from = on_tab(&mut window, 1, 0);
    let to = panes(&mut window).1.center();
    drag(&mut window, from, to);
    assert_eq!(rows(&mut window), ["main.rs third.rs [other.rs]", "[third.rs]"]);

    // Let go nowhere, it stays where it was, and nothing else comes to the front, as no tab was clicked.
    let from = on_tab(&mut window, 0, 0);
    drag(&mut window, from, Vec2::new(from.x, 2.0));
    assert_eq!(rows(&mut window), ["main.rs third.rs [other.rs]", "[third.rs]"]);

    // Along its own row and back in one go, past two others.
    let (from, over) = (on_tab(&mut window, 0, 0), on_tab(&mut window, 0, 2));
    pointer(&mut window, Phase::Down, from, MouseButton::Left);
    let over = over + Vec2::new(60.0, 0.0);
    move_to(&mut window, from, over);
    move_to(&mut window, over, from);
    pointer(&mut window, Phase::Up, from, MouseButton::Left);
    window.comes_to_rest();
    assert_eq!(rows(&mut window)[0].replace(['[', ']'], ""), "main.rs third.rs other.rs");

    // The last one takes its group along.
    let from = on_tab(&mut window, 1, 0);
    let to = panes(&mut window).0.center();
    drag(&mut window, from, to);
    assert!(!app(&mut window).editor.is_split());
    assert_eq!(rows(&mut window), ["main.rs other.rs [third.rs]", ""]);

    // At an edge of the editor it makes a group of its own.
    let whole = panes(&mut window).0;
    for (to, stacked, second) in [
        (Vec2::new(whole.right() - 20.0, whole.center().y), false, true),
        (Vec2::new(whole.center().x, whole.bottom() - 20.0), true, true),
        (Vec2::new(whole.x + 20.0, whole.center().y), false, false),
    ] {
        let from = on_tab(&mut window, 0, 0);
        let name = rows(&mut window)[0].split(' ').next().expect("a tab").replace(['[', ']'], "");
        drag(&mut window, from, to);
        let editor = &app(&mut window).editor;
        assert!(editor.is_split() && editor.is_split_stacked() == stacked && editor.active_pane_is_left() != second);
        assert_eq!(rows(&mut window)[usize::from(second)], format!("[{name}]"));
        run(&mut window, if stacked { "editor.split_down" } else { "editor.split" });
        assert!(!app(&mut window).editor.is_split());
    }
    let _ = std::fs::remove_dir_all(folder);
}

/// The room for the buttons at the right end was taken off the row twice, and the tabs beside them heard nothing of the
/// mouse. In a narrow row those were all of them.
#[test]
fn every_tab_of_a_narrow_row_can_be_clicked() {
    let (mut window, folder) = with_two_groups("groups-narrow");
    for file in ["main.rs", "other.rs"] {
        app(&mut window).editor.aim_at_group(1);
        app(&mut window).open_file_at(folder.join("project").join(file), None, None);
        window.frame();
    }
    window.comes_to_rest();
    let mut clicked = 0;
    for (place, shown) in ["[main.rs] other.rs third.rs", "main.rs [other.rs] third.rs", "main.rs other.rs [third.rs]"].into_iter().enumerate() {
        let (whole, at) = (tab(&mut window, 1, place), on_tab(&mut window, 1, place));
        let font = app(&mut window).ui.font.clone();
        let host = host(&mut window);
        let row = host.tab_rows()[1];
        // One that has no room is reached by scrolling.
        if whole.x < row.x || whole.right() > row.right() - host.tab_trailing_reserve() {
            continue;
        }
        assert_eq!(host.tab_at(&font, at), Some((1, place)), "a click with the right button asks for it");
        window.click(at.x, at.y);
        window.comes_to_rest();
        assert_eq!(rows(&mut window)[1], shown);
        clicked += 1;
    }
    assert!(clicked > 0, "no tab has room");
    let _ = std::fs::remove_dir_all(folder);
}

#[test]
fn a_tab_is_closed_in_its_group_only() {
    let (mut window, folder) = with_two_groups("groups-close");
    // The button of a tab that both groups have.
    let close = tab(&mut window, 0, 2);
    window.click(close.right() - 14.0, close.center().y);
    window.frame();
    window.frame();
    assert_eq!(rows(&mut window), ["main.rs [other.rs]", "[third.rs]"]);
    assert_eq!(app(&mut window).editor.tab_count(), 3);

    // The keyboard is on the right there. The last tab of the group ends the split.
    run(&mut window, "view.focus_right_editor");
    assert_eq!(window.text(), "fn third() {}\n");
    press(&mut window, parse_chord("Ctrl+W").expect("a shortcut").first);
    window.frame();
    window.frame();
    assert_eq!(rows(&mut window), ["main.rs [other.rs]", ""]);
    assert_eq!(app(&mut window).editor.tab_count(), 2);

    // Without a mouse a tab goes there and back.
    run(&mut window, "editor.move_to_next_group");
    assert_eq!(rows(&mut window), ["[main.rs]", "[other.rs]"]);
    assert!(!app(&mut window).editor.active_pane_is_left());
    run(&mut window, "editor.move_to_previous_group");
    assert_eq!(rows(&mut window), ["main.rs [other.rs]", ""]);
    let _ = std::fs::remove_dir_all(folder);
}

/// A comparison or a picture on one side leaves the text on the other where it is.
#[test]
fn a_comparison_stands_beside_a_text() {
    let (mut window, folder) = with_two_groups("groups-diff");
    let (_, left) = panes(&mut window);
    window.types("x");
    run(&mut window, "diff.compare_saved");
    window.comes_to_rest();
    let slots = |window: &mut Window| {
        let app = app(window);
        let slots = [app.documents_diff_slot(), app.documents_secondary_slot(), app.documents_second_diff_slot(), app.editor_slot];
        slots.map(|slot| {
            app.read_center_ui(|ui| ui.bounds(slot?).filter(|_| slot.is_some_and(|slot| ui.is_visible(slot)))).flatten()
        })
    };
    let [diff, text, second, front] = slots(&mut window);
    let (diff, text) = (diff.expect("the comparison"), text.expect("the text beside it"));
    assert!((second, front) == (None, None), "{second:?} {front:?}");
    assert!(near(text.x, left.x) && near(text.width, left.width) && diff.x > text.right(), "{diff:?} {text:?}");

    // With the keyboard in the text the comparison stays, and it has it again after a click.
    run(&mut window, "view.focus_left_editor");
    window.comes_to_rest();
    let [none, no_text, second, front] = slots(&mut window);
    assert!((none, no_text) == (None, None), "{none:?} {no_text:?}");
    // The two ways to work out a half differ by less than a pixel.
    for (now, before) in [(second, diff), (front, text)] {
        let now = now.expect("both halves are shown");
        assert!(near(now.x, before.x) && near(now.width, before.width), "{now:?} {before:?}");
    }
    window.click(diff.center().x + diff.width * 0.25, diff.center().y);
    window.frame();
    window.frame();
    assert!(!app(&mut window).editor.active_pane_is_left());
    assert!(app(&mut window).documents_with_shown_diff(|_| ()).is_some());
    let _ = std::fs::remove_dir_all(folder);
}

/// Whoever reads one file and needs another for it doesn't have to lose the first.
#[test]
fn a_file_opens_beside_the_one_in_use() {
    let (mut window, folder) = with_a_file("beside");
    let project = folder.join("project");
    std::fs::write(project.join("other.rs"), "fn other() {}\n").expect("a file");
    // Ctrl+Enter in Go to File.
    app(&mut window).dispatch(AppAction::OpenQuickOpen);
    window.frame();
    app(&mut window).nav_picker_type("other");
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !app(&mut window).nav_listed().first().is_some_and(|path| path.ends_with("other.rs")) {
        assert!(std::time::Instant::now() < until, "the file is never listed");
        window.frame();
    }
    press(&mut window, parse_chord("Ctrl+Enter").expect("a shortcut").first);
    window.comes_to_rest();
    assert_eq!(rows(&mut window), ["[main.rs]", "[other.rs]"]);
    assert_eq!(window.text(), "fn other() {}\n");
    assert!(!app(&mut window).editor.active_pane_is_left(), "the keyboard went along");

    // From there the file on the left is the one beside, and it is shown once.
    let beside_at = |window: &mut Window, file: &str, line: usize| {
        app(window).dispatch(AppAction::OpenBeside { path: project.join(file), at: Some((line, 4)) });
        window.comes_to_rest();
        let editor = &app(window).editor;
        let left = editor.active_pane_is_left();
        let caret = app(window).with_mounted_editor(|code| code.caret_position()).expect("a text");
        (rows(window), left, caret)
    };
    let shown = ["[main.rs]".to_owned(), "[other.rs]".to_owned()];
    assert_eq!(beside_at(&mut window, "main.rs", 1), (shown, true, TextPosition::new(1, 4)));
    // A place in the file itself comes up in the other half, and this one stays where it is. Both rows have the order
    // of the open files.
    let shown = ["[main.rs]".to_owned(), "[main.rs] other.rs".to_owned()];
    assert_eq!(beside_at(&mut window, "main.rs", 3), (shown.clone(), false, TextPosition::new(3, 4)));
    assert_eq!(beside(&mut window).1, TextPosition::new(1, 4));
    assert_eq!(beside_at(&mut window, "main.rs", 2), (shown, true, TextPosition::new(2, 4)));
    assert_eq!(beside(&mut window).1, TextPosition::new(3, 4));

    // A file that was open already stays where it was too.
    run(&mut window, "editor.split");
    assert_eq!(rows(&mut window)[1], "");
    let (rows, left, _) = beside_at(&mut window, "other.rs", 0);
    assert_eq!((rows, left), (["[main.rs] other.rs".to_owned(), "[other.rs]".to_owned()], false));
    // What isn't there changes nothing for the next file.
    run(&mut window, "editor.split");
    app(&mut window).dispatch(AppAction::OpenBeside { path: project.join("nothing.rs"), at: None });
    window.frame();
    app(&mut window).open_file_at(project.join("main.rs"), None, None);
    window.frame();
    assert!(!app(&mut window).editor.is_split());
    let _ = std::fs::remove_dir_all(folder);
}

#[test]
fn a_definition_comes_up_beside_its_use() {
    let (mut window, folder) = with_a_file("definition-beside");
    let project = folder.join("project");
    std::fs::write(project.join("steps.rs"), "// first\npub fn two(step: u32) {}\n").expect("a file");
    app(&mut window).with_mounted_editor(|code| code.document_mut().move_to(TextPosition::new(2, 5), false));
    for keys in ["Ctrl+K", "F12"] {
        press(&mut window, parse_chord(keys).expect("a shortcut").first);
    }
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !app(&mut window).editor.is_split() {
        assert!(std::time::Instant::now() < until, "{}", app(&mut window).status.message);
        window.frame();
    }
    window.comes_to_rest();
    assert_eq!(rows(&mut window), ["[main.rs]", "[steps.rs]"]);
    assert_eq!(app(&mut window).with_mounted_editor(|code| code.caret_position().line), Some(1));
    assert_eq!(beside(&mut window).1, TextPosition::new(2, 5));
    let _ = std::fs::remove_dir_all(folder);
}

fn wait_for_results(window: &mut Window, wanted: usize) {
    let found = |window: &mut Window| {
        let app = app(window);
        let panel = app.search_panel.expect("a search panel");
        app.with_sidebar_ui(|ui| ui.get::<crate::search::SearchPanel>(panel).map(|panel| panel.state().results().len()))
    };
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while found(window).flatten() != Some(wanted) {
        assert!(std::time::Instant::now() < until, "it isn't found");
        window.frame();
    }
}

#[test]
fn the_search_results_are_gone_through_from_the_code() {
    use horizon_input::Key;

    let (mut window, folder) = with_a_file("results-by-key");
    std::fs::write(folder.join("project").join("words.txt"), "needle\nhay needle\nneedle hay\n").expect("a file");
    assert!(!app(&mut window).shell_command_context().has_results);
    app(&mut window).dispatch(AppAction::OpenFindInFiles);
    window.frame();
    window.frame();
    window.types("needle");
    window.key(Key::Enter, None);
    wait_for_results(&mut window, 3);

    let mut goes = |keys: &str| {
        press(&mut window, parse_chord(keys).expect("a shortcut").first);
        window.comes_to_rest();
        let at = app(&mut window).with_mounted_editor(|code| {
            (code.document().selected_text(), code.document().caret().line)
        });
        at.map(|(marked, line)| (marked == "needle").then_some(line))
    };
    // The first one is lit before anybody went to it.
    assert_eq!(goes("F4"), Some(Some(0)));
    assert_eq!(goes("F4"), Some(Some(1)));
    assert_eq!(goes("F4"), Some(Some(2)));
    assert_eq!(goes("Shift+F4"), Some(Some(1)));
    // The keyboard is in the code, where one types on.
    app(&mut window).focus_editor_slot();
    window.frame();
    assert!(app(&mut window).shell_command_context().editor_focused);
    press(&mut window, parse_chord("F4").expect("a shortcut").first);
    window.comes_to_rest();
    assert_eq!(app(&mut window).with_mounted_editor(|code| code.document().caret().line), Some(2));
    let _ = std::fs::remove_dir_all(folder);
}

#[test]
fn a_search_result_opens_beside_the_file_in_use() {
    use horizon_input::Key;

    let (mut window, folder) = with_a_file("result-beside");
    std::fs::write(folder.join("project").join("words.txt"), "hay\nhay needle\n").expect("a file");
    app(&mut window).dispatch(AppAction::OpenFindInFiles);
    window.frame();
    window.frame();
    window.types("needle");
    window.key(Key::Enter, None);
    wait_for_results(&mut window, 1);
    window.key(Key::Down, None);
    press(&mut window, parse_chord("Ctrl+Enter").expect("a shortcut").first);
    window.comes_to_rest();
    assert_eq!(rows(&mut window), ["[main.rs]", "[words.txt]"]);
    let marked = app(&mut window).with_mounted_editor(|code| code.document().selected_text());
    assert_eq!(marked.as_deref(), Some("needle"));
    let _ = std::fs::remove_dir_all(folder);
}
