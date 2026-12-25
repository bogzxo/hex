//! What the mouse and the trackpad do in the code and in the scenes, sent through the window like the real thing.

use std::path::Path;
use std::time::{Duration, Instant};

use horizon_core::Vec2;
use horizon_input::{InputEvent, Modifiers, MouseButton, Phase, Pointer, Scroll};
use horizon_text::TextPosition;

use super::HexApp;
use super::reveal::Feature;
use super::shortcut_tests::{app, with_a_file};
use super::typing_tests::Window;

pub(super) fn pointer(window: &mut Window, phase: Phase, at: Vec2, button: MouseButton) {
    window.0.push_input(InputEvent::Pointer(Pointer::mouse(phase, at, button)));
    window.frame();
}

/// A move as both systems send it, first how far the mouse itself went and then where the pointer is. Which button is
/// held they don't say.
fn move_by(window: &mut Window, from: Vec2, to: Vec2) {
    window.0.push_input(InputEvent::MouseMotion(to - from));
    window.0.push_input(InputEvent::moved(to));
}

pub(super) fn move_to(window: &mut Window, from: Vec2, to: Vec2) {
    move_by(window, from, to);
    window.frame();
}

/// The lines from which to which text is chosen in the code.
fn chosen(window: &mut Window) -> (TextPosition, TextPosition) {
    let read = |code: &mut horizon_ui::editor::CodeEditor| (code.document().anchor(), code.document().caret());
    app(window).with_mounted_editor(read).expect("code")
}

/// Where a place in the text stands in the window.
pub(super) fn place(window: &mut Window, line: usize, column: usize) -> Vec2 {
    let read = |code: &mut horizon_ui::editor::CodeEditor| code.place_of(TextPosition::new(line, column));
    let at = app(window).with_mounted_editor(read).flatten().expect("in view");
    at.center()
}

/// Code with blocks in blocks, whose headers stay at the top while it scrolls.
fn nested() -> String {
    let mut text = String::new();
    for part in 0..12 {
        text += &format!("mod part{part} {{\n    impl Thing{part} {{\n        fn run(&self) {{\n            if self.on {{\n");
        for line in 0..24 {
            text += &format!("                let value{line} = self.one({line}, \"some words\");\n");
        }
        text += "            }\n        }\n    }\n}\n\n";
    }
    text
}

/// The window with some code, scrolled so that a line is in the middle.
fn code(name: &str, text: &str, scale: f32, line: usize) -> (Window, std::path::PathBuf) {
    let (mut window, folder) = with_a_file(name);
    window.0.resize([(1600.0 * scale) as u32, (1000.0 * scale) as u32], scale);
    let hex = app(&mut window);
    hex.with_mounted_editor(|code| code.set_text(text));
    hex.with_editor(|editor| editor.go_to_position(line, 0));
    hex.mount_active_editor();
    for _ in 0..60 {
        window.frame();
    }
    (window, folder)
}

fn scrolled(window: &mut Window) -> f32 {
    app(window).with_mounted_editor(|code| code.scroll_pixels()).expect("code")
}

/// Goes on until a line has stood still for a tenth of a second. How many frames that takes depends on the computer,
/// since the text glides to its place by the clock.
fn at_rest(window: &mut Window, line: usize) {
    let end = Instant::now() + Duration::from_secs(60);
    let (mut since, mut at) = (Instant::now(), place(window, line, 0));
    while since.elapsed() < Duration::from_millis(100) {
        assert!(Instant::now() < end, "the text never comes to rest");
        std::thread::sleep(Duration::from_millis(4));
        window.frame();
        let now = place(window, line, 0);
        if now != at {
            (since, at) = (Instant::now(), now);
        }
    }
}

/// Brings a line to the middle and presses beside or on it, then moves by so many rows with the button held.
fn drag(window: &mut Window, line: usize, x: f32, rows: f32, steps: usize, each: usize) -> f32 {
    let hex = app(window);
    hex.with_editor(|editor| editor.go_to_position(line, 0));
    hex.mount_active_editor();
    for _ in 0..60 {
        window.frame();
    }
    at_rest(window, line);
    let row = place(window, line + 1, 0).y - place(window, line, 0).y;
    let from = place(window, line, 0) + Vec2::new(x, 0.0);
    let to = from + Vec2::new(-10.0, rows * row);
    let before = scrolled(window);
    move_to(window, from, from);
    pointer(window, Phase::Down, from, MouseButton::Left);
    for step in 1..=steps {
        let part = |step: usize| from.lerp(to, step as f32 / steps as f32);
        move_by(window, part(step - 1), part(step));
        // Several moves come in one frame.
        if step % each == 0 {
            window.frame();
        }
    }
    window.frame();
    scrolled(window) - before
}

fn let_go(window: &mut Window) {
    window.0.push_input(InputEvent::Pointer(Pointer::mouse(Phase::Up, Vec2::ZERO, MouseButton::Left)));
    window.frame();
}

#[test]
fn a_drag_chooses_lines_upwards_as_well_as_downwards() {
    let flat = "    let a = one(1);\n".repeat(400);
    for (name, text, scale) in [("flat", &flat, 1.0), ("nested", &nested(), 1.0), ("nested-large", &nested(), 2.0)] {
        let (mut window, folder) = code(&format!("drag-{name}"), text, scale, 170);
        for folded in [false, true] {
            if folded {
                app(&mut window).with_mounted_editor(|code| {
                    let above = (0..150).rev().find(|line| code.can_fold(*line));
                    above.into_iter().for_each(|line| code.toggle_fold_at(line));
                });
            }
            // On the text, behind the end of the line, and with the tiny moves of a trackpad.
            for (x, rows, steps, each) in [(60.0, 1, 6, 1), (60.0, 7, 20, 1), (500.0, 7, 20, 3), (60.0, 7, 400, 4)] {
                for way in [1, -1] {
                    let moved = drag(&mut window, 170, x, (rows * way) as f32, steps, each);
                    let (anchor, caret) = chosen(&mut window);
                    let what = format!("{name}, {rows} rows {way}, {steps} steps, folded {folded}");
                    assert_eq!((anchor.line, caret.line as i32), (170, 170 + rows * way), "{what}");
                    assert_eq!(moved, 0.0, "{what}, it stays where it is");
                    let_go(&mut window);
                    move_to(&mut window, Vec2::new(500.0, 300.0), Vec2::new(520.0, 420.0));
                    assert_eq!(chosen(&mut window), (anchor, caret), "{what}, nothing follows a pointer let go");
                }
            }
        }
        let _ = std::fs::remove_dir_all(&folder);
    }
}

/// Something that opens a row above the code or between its lines by itself.
struct Row {
    name: &'static str,
    /// Makes sure that it isn't there yet.
    away: fn(&mut HexApp),
    open: fn(&mut HexApp),
    is_open: fn(&mut HexApp) -> bool,
}

const ROWS: [Row; 4] = [
    Row {
        name: "tools",
        away: |hex| hex.guidance_found(Path::new("main.rs"), true),
        open: |hex| hex.guidance_found(Path::new("main.rs"), false),
        is_open: |hex| hex.guidance_bar_height() > 0.0,
    },
    Row {
        name: "breadcrumbs",
        away: |hex| hex.guidance_found(Path::new("main.rs"), true),
        open: |hex| hex.guidance_reveal(Feature::Breadcrumbs),
        is_open: |hex| hex.outline_crumbs_height() > 0.0,
    },
    Row {
        name: "history",
        away: |hex| hex.guidance_found(Path::new("main.rs"), true),
        open: |hex| hex.tools_state.panel_ids.test_history = Some((1, 100, 50)),
        is_open: |hex| hex.tools_ribbon_height() > 0.0,
    },
    Row {
        name: "lens",
        away: |hex| hex.guidance_found(Path::new("main.rs"), true),
        open: |hex| hex.intelligence_answer_lens(95),
        is_open: |hex| hex.with_mounted_editor(|code| !code.lenses().is_empty()).expect("code"),
    },
];

/// A window with numbered lines, too few for the tools that a long file brings, and with none of the rows open.
fn before_a_row(row: &Row, what: &str) -> (Window, std::path::PathBuf) {
    let text: String = (0..190).map(|line| format!("    let a{line:03} = one(1);\n")).collect();
    let (mut window, folder) = code(&format!("row-{}-{what}", row.name), &text, 1.0, 100);
    let end = Instant::now() + Duration::from_secs(60);
    while app(&mut window).guidance_is_looking() {
        assert!(Instant::now() < end, "Hex still looks for the tools");
        std::thread::sleep(Duration::from_millis(5));
        window.frame();
    }
    (row.away)(app(&mut window));
    window.frame();
    at_rest(&mut window, 100);
    for other in &ROWS {
        assert!(!(other.is_open)(app(&mut window)), "{} is open before {}", other.name, row.name);
    }
    (window, folder)
}

/// Opens the row while the button is held and looks for a while that no line moves.
fn open_while_held(window: &mut Window, row: &Row) {
    let before = (place(window, 90, 0), place(window, 110, 0));
    (row.open)(app(window));
    for _ in 0..30 {
        window.frame();
        assert_eq!((place(window, 90, 0), place(window, 110, 0)), before, "{} moved the text", row.name);
    }
    assert!(!(row.is_open)(app(window)), "{} waits for the button", row.name);
}

/// The row comes by itself once the button is up, and then the text does move.
fn comes_afterwards(window: &mut Window, row: &Row, before: Vec2) {
    for _ in 0..30 {
        window.frame();
    }
    assert!((row.is_open)(app(window)), "{} never came", row.name);
    assert!(place(window, 110, 0).y > before.y + 10.0, "{} takes no room", row.name);
}

#[test]
fn a_row_that_opens_during_a_drag_waits_until_the_button_is_up() {
    for row in &ROWS {
        let (mut window, folder) = before_a_row(row, "choose");
        let below = place(&mut window, 110, 0);
        let from = place(&mut window, 100, 8);
        let (half, to) = (place(&mut window, 97, 8), place(&mut window, 94, 8));
        pointer(&mut window, Phase::Down, from, MouseButton::Left);
        move_to(&mut window, from, half);
        let chosen_at_half = chosen(&mut window);
        assert_eq!((chosen_at_half.0.line, chosen_at_half.1.line), (100, 97));
        open_while_held(&mut window, row);
        assert_eq!(chosen(&mut window), chosen_at_half, "{}", row.name);
        move_to(&mut window, half, to);
        let all = chosen(&mut window);
        assert_eq!((all.0.line, all.1.line), (100, 94), "{}", row.name);
        pointer(&mut window, Phase::Up, to, MouseButton::Left);
        comes_afterwards(&mut window, row, below);
        assert_eq!(chosen(&mut window), all, "{} changes nothing that was chosen", row.name);
        drop(window);
        let _ = std::fs::remove_dir_all(&folder);
    }
}

#[test]
fn carried_text_lands_where_it_is_let_go_when_a_row_opens_on_the_way() {
    for row in &ROWS {
        let (mut window, folder) = before_a_row(row, "carry");
        let below = place(&mut window, 110, 0);
        let (start, end) = (TextPosition::new(100, 8), TextPosition::new(100, 12));
        app(&mut window).with_mounted_editor(|code| code.document_mut().select(start, end));
        window.frame();
        let (from, to) = (place(&mut window, 100, 10), place(&mut window, 105, 8));
        pointer(&mut window, Phase::Down, from, MouseButton::Left);
        move_to(&mut window, from, to);
        open_while_held(&mut window, row);
        pointer(&mut window, Phase::Up, to, MouseButton::Left);
        let lines = |code: &mut horizon_ui::editor::CodeEditor| {
            [100, 104, 105, 106].map(|line| code.document().line_at(line).to_owned())
        };
        let lines = app(&mut window).with_mounted_editor(lines).expect("code");
        assert_eq!(lines[0], "    let  = one(1);", "{}", row.name);
        assert_eq!(lines[1], "    let a104 = one(1);", "{}", row.name);
        assert!(lines[2].contains("a100") && lines[2].ends_with(" = one(1);"), "{}, {}", row.name, lines[2]);
        assert_eq!(lines[3], "    let a106 = one(1);", "{}", row.name);
        comes_afterwards(&mut window, row, below);
        drop(window);
        let _ = std::fs::remove_dir_all(&folder);
    }
}

#[test]
fn a_drag_past_an_edge_scrolls_and_goes_on_choosing() {
    let (mut window, folder) = code("drag-edge", &nested(), 1.0, 170);
    for way in [1.0, -1.0] {
        drag(&mut window, 170, 60.0, 40.0 * way, 20, 1);
        let (first, before) = (chosen(&mut window).1.line as f32, scrolled(&mut window));
        for _ in 0..40 {
            window.frame();
        }
        let (anchor, caret) = chosen(&mut window);
        assert_eq!(anchor.line, 170);
        assert!((caret.line as f32 - first) * way > 4.0, "{first} to {caret:?}, {way}");
        assert!((scrolled(&mut window) - before) * way > 60.0);
        let_go(&mut window);
        let rests = scrolled(&mut window);
        for _ in 0..20 {
            window.frame();
        }
        assert_eq!(scrolled(&mut window), rests);
    }
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn a_pinch_changes_the_size_of_the_text() {
    let (mut window, folder) = code("pinch", &nested(), 2.0, 100);
    let size = |window: &mut Window| app(window).with_mounted_editor(|code| code.font_size()).expect("code");
    let at = place(&mut window, 100, 8);
    move_to(&mut window, at, at);
    let before = size(&mut window);
    for _ in 0..12 {
        window.0.push_input(InputEvent::Magnify(0.03));
        window.frame();
    }
    let larger = size(&mut window);
    assert!((before * 1.25..before * 1.6).contains(&larger), "{before} to {larger}");
    for _ in 0..12 {
        window.0.push_input(InputEvent::Magnify(-0.03));
        window.frame();
    }
    assert!((size(&mut window) - before).abs() <= 1.0);
    let _ = std::fs::remove_dir_all(&folder);
}

/// The menu of the code opens over code and nowhere else.
#[test]
fn a_right_click_on_code_opens_the_menu_of_the_code() {
    let (mut window, folder) = code("menu", &nested(), 1.0, 100);
    let at = place(&mut window, 104, 20);
    pointer(&mut window, Phase::Down, at, MouseButton::Right);
    pointer(&mut window, Phase::Up, at, MouseButton::Right);
    assert!(app(&mut window).shell_tab_menu_open());
    assert_eq!(chosen(&mut window).1.line, 104);
    let _ = std::fs::remove_dir_all(&folder);
}

/// Behind a scene nobody sees the code, so nothing may change it there, whichever way the command came.
#[test]
fn nothing_changes_code_behind_a_scene() {
    use crate::bridge::AppAction;
    use horizon_input::Key;

    let (mut window, folder) = code("hidden", &nested(), 1.0, 100);
    window.key(Key::X, Some("x"));
    app(&mut window).with_mounted_editor(|code| {
        code.document_mut().move_to(TextPosition::new(100, 0), false);
        code.document_mut().move_to(TextPosition::new(103, 0), true);
    });
    app(&mut window).engine_enter();
    window.frame();
    let text = |window: &mut Window| app(window).with_mounted_editor(|code| code.document().text().to_string());
    let before = text(&mut window).expect("code");
    assert_ne!(before, nested(), "there is something to undo");
    let commands = ["edit.cut", "edit.toggle_comment", "edit.undo", "edit.copy_line_down", "lsp.format_document"];
    let commands = commands.map(|id| AppAction::RunCommand(id.to_owned()));
    for action in [AppAction::Undo, AppAction::Redo, AppAction::FormatActive].into_iter().chain(commands) {
        let what = format!("{action:?}");
        app(&mut window).dispatch(action);
        window.frame();
        window.frame();
        assert_eq!(text(&mut window).as_ref(), Some(&before), "{what}");
    }
    let _ = std::fs::remove_dir_all(&folder);
}

/// The size counts for every file and stays until the next start, wherever the wheel was turned.
#[test]
fn control_and_the_wheel_zoom_the_text_of_every_file() {
    let (mut window, folder) = with_a_file("wheel-zoom");
    let at = place(&mut window, 1, 4);
    move_to(&mut window, at, at);
    let size = |window: &mut Window| app(window).with_mounted_editor(|code| code.font_size()).expect("code");
    let before = size(&mut window);
    let turn = |window: &mut Window, lines: f32| {
        window.0.push_input(InputEvent::Modifiers(Modifiers { control: true, ..Modifiers::default() }));
        window.0.push_input(InputEvent::Scroll(Scroll::lines(Vec2::new(0.0, lines))));
        window.frame();
        window.0.push_input(InputEvent::Modifiers(Modifiers::default()));
        window.frame();
    };
    for _ in 0..3 {
        turn(&mut window, 1.0);
    }
    assert_eq!(size(&mut window), before + 3.0);
    let zoom = app(&mut window).editor.zoom();
    assert!(zoom > 1.0);
    assert_eq!(app(&mut window).settings.borrow().code_zoom, zoom, "it is kept");

    let other = folder.join("project/other.rs");
    std::fs::write(&other, "fn other() {}\n").expect("a file");
    app(&mut window).open_file_at(other, None, None);
    window.frame();
    assert_eq!(size(&mut window), before + 3.0, "another file has the same size");
    for _ in 0..3 {
        turn(&mut window, -1.0);
    }
    assert_eq!(size(&mut window), before);
    drop(window);
    let _ = std::fs::remove_dir_all(&folder);
}
