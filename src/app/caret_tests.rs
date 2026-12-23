//! What opens at the caret: the menu of fixes and the box for a new name.

use std::fs;
use std::path::Path;

use horizon_input::Key;
use horizon_tooling::{LspPosition, LspRange, TextEdit};

use crate::app::shortcut_tests::{app, with_a_file};
use crate::app::tab_tests::tap;
use crate::app::tools::CodeActionsSession;
use crate::app::typing_tests::Window;
use crate::tools::LspCodeAction;

fn action(title: &str, kind: &str, file: &Path, new_text: &str) -> LspCodeAction {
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

/// Offers fixes for `one(1);` in the second line, as the answer of a server does.
fn offer(window: &mut Window, folder: &Path) {
    let file = folder.join("project/main.rs");
    let app = app(window);
    app.focus_editor_slot();
    app.open_file_at(file.clone(), Some(2), Some(5));
    window.frame();
    let app = self::app(window);
    let mark = app.tools_request_origin(None).expect("a caret");
    let actions = vec![
        action("Extract into a function", "refactor.extract", &file, "ten"),
        action("Borrow with `&mut`", "quickfix", &file, "six"),
        action("Change to `two`", "quickfix", &file, "two"),
    ];
    app.tools_state.intelligence.code_actions = Some(CodeActionsSession { mark, actions });
    app.mount_active_editor();
    for _ in 0..3 {
        window.frame();
    }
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
    offer(&mut window, &second);
    tap(&mut window, Key::Enter);
    window.frame();
    assert_eq!(window.text(), before.replacen("one", "six", 1));
    for folder in [folder, second] {
        let _ = fs::remove_dir_all(folder);
    }
}
