//! What opens at the caret: the menu of fixes and the box for a new name.

use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use horizon_input::Key;
use horizon_tooling::{LspPosition, LspRange, Place, PositionEncodingKind, TextEdit};
use horizon_ui::commands::parse_chord;

use crate::app::shortcut_tests::{app, press, with_a_file};
use crate::app::tab_tests::tap;
use crate::app::tools::CodeActionsSession;
use crate::app::tools::sessions::RenameSession;
use crate::app::typing_tests::Window;
use crate::tools::LspCodeAction;

pub(super) fn action(title: &str, kind: &str, file: &Path, new_text: &str) -> LspCodeAction {
    let start = LspPosition::new(1, 4);
    let edit = TextEdit {
        range: LspRange::new(start, LspPosition::new(1, 7)),
        new_text: new_text.to_owned(),
    };
    let mut action = LspCodeAction {
        title: title.to_owned(),
        preferred: false,
        edit: Default::default(),
        command: None,
        kind: kind.to_owned(),
        resolve_item: None,
    };
    let path = file.to_string_lossy().into_owned();
    action.edit.edits.insert(path, vec![edit]);
    action
}

/// Goes on until nothing moves the text any more. The side bar slides in, and the line above the
/// code that says which tools are missing comes when they have been looked for on another thread.
fn at_rest(window: &mut Window) {
    let until = Instant::now() + Duration::from_secs(60);
    for _ in 0..60 {
        window.frame();
    }
    while app(window).guidance_is_looking() {
        assert!(Instant::now() < until, "HexRS still looks for the tools");
        std::thread::sleep(Duration::from_millis(5));
        window.frame();
    }
    window.frame();
}

/// Offers fixes for `one(1);` in the second line, as the answer of a server does.
fn offer(window: &mut Window, folder: &Path) {
    let file = folder.join("project/main.rs");
    let app = app(window);
    app.focus_editor_slot();
    app.open_file_at(file.clone(), Some(2), Some(5));
    at_rest(window);
    let app = self::app(window);
    offer_here(app, &file);
    for _ in 0..3 {
        window.frame();
    }
}

/// The same at the caret, wherever that is.
pub(super) fn offer_here(app: &mut crate::HexApp, file: &Path) {
    let mark = app.tools_request_origin(None).expect("a caret");
    let actions = vec![
        action("Extract into a function", "refactor.extract", file, "ten"),
        action("Borrow with `&mut`", "quickfix", file, "six"),
        action("Change to `two`", "quickfix", file, "two"),
    ];
    app.tools_state.intelligence.code_actions = Some(CodeActionsSession { mark, actions });
    app.mount_active_editor();
}

#[test]
fn fixes_open_beneath_the_caret_and_take_the_keys() {
    let (mut window, folder) = with_a_file("fixes");
    let before = window.text();
    offer(&mut window, &folder);
    let app_ = app(&mut window);
    let caret = app_
        .read_active_editor(|_, code| code.place_of(code.document().caret()))
        .flatten()
        .expect("the caret is in view");
    let menu = app_.ui.focused().expect("the menu has the keys");
    let shown = app_.ui.overlay_rect(menu).expect("the menu is open");
    assert!((shown.x - caret.x).abs() < 24.0, "{shown:?} {caret:?}");
    assert!(
        (shown.y - caret.bottom()).abs() < 12.0,
        "{shown:?} {caret:?}"
    );

    // Escape changes nothing and gives the keys back to the text.
    tap(&mut window, Key::Escape);
    assert!(!app(&mut window).shell_tab_menu_open());
    assert_eq!(window.text(), before);
    window.types("a");
    assert_ne!(window.text(), before, "the text has the keys again");

    // Fixes come before what reshapes the code, the first is lit.
    let (mut window, second) = with_a_file("fixes-again");
    offer(&mut window, &second);
    tap(&mut window, Key::Down);
    tap(&mut window, Key::Enter);
    window.frame();
    assert_eq!(window.text(), before.replacen("one", "two", 1));
    // No server follows this file, so a fix for a text that isn't saved would be refused.
    press(&mut window, parse_chord("Ctrl+S").expect("a shortcut").first);
    app(&mut window).editor.finish_saves();
    window.frame();
    offer(&mut window, &second);
    tap(&mut window, Key::Enter);
    window.frame();
    assert_eq!(window.text(), before.replacen("one", "six", 1));
    for folder in [folder, second] {
        let _ = fs::remove_dir_all(folder);
    }
}

#[test]
fn a_new_name_is_typed_at_the_old_one_with_its_places_beneath() {
    let (mut window, folder) = with_a_file("rename");
    let before = window.text();
    let main = folder.join("project/main.rs");
    let other = folder.join("project/other.rs");
    fs::write(&other, "fn a() {\n    one(one(2));\n}\n").expect("a file");
    at_rest(&mut window);
    let ask = |window: &mut Window| {
        let app = app(window);
        app.open_file_at(main.clone(), Some(1), Some(6));
        app.focus_center();
        let mark = app.tools_request_origin(None).expect("a caret");
        app.tools_state.intelligence.rename = Some(RenameSession {
            mark,
            placeholder: "one".to_owned(),
            range: None,
        });
        app.mount_active_editor();
        for _ in 0..3 {
            window.frame();
        }
    };
    ask(&mut window);
    let app_ = app(&mut window);
    let name = app_.with_mounted_editor(|code| {
        let caret = code.caret_position();
        code.place_of(horizon_text::TextPosition::new(caret.line, 4))
    });
    let name = name.flatten().expect("the name is in view");
    let input = app_.ui.focused().expect("the box has the keys");
    let shown = app_.ui.bounds(input).expect("the box is there");
    assert!((shown.x - name.x).abs() < 24.0, "{shown:?} {name:?}");
    assert!((shown.y - name.bottom()).abs() < 20.0, "{shown:?} {name:?}");

    let place = |path: &Path, line, from, to| Place {
        path: path.to_string_lossy().into_owned(),
        range: LspRange::new(LspPosition::new(line, from), LspPosition::new(line, to)),
    };
    let places = [
        place(&other, 1, 8, 11),
        place(&main, 1, 4, 7),
        place(&other, 1, 4, 7),
    ];
    let mut prompt = app_.intelligence_take_prompt().expect("the prompt");
    app_.rename_take_places(&mut prompt, &places, PositionEncodingKind::Utf16, &main);
    app_.intelligence_put_prompt(prompt);
    window.frame();
    // All of the old name is selected, so the new one takes its place, in the list as well.
    window.types("ten");
    let list = app(&mut window).intelligence_prompt_list();
    assert_eq!(list, "ten(1);\nten(ten(2));");

    tap(&mut window, Key::Escape);
    assert!(!app(&mut window).intelligence_prompt_open());
    assert_eq!(window.text(), before);
    window.types("a");
    assert_ne!(window.text(), before, "the text has the keys again");
    let _ = fs::remove_dir_all(&folder);
}
