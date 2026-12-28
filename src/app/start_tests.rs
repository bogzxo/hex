use super::*;
use horizon_ui::start_page::LineEnd;
use crate::app::shortcut_tests::{app, with_a_file};
use crate::app::typing_tests::Window;

fn note() -> ProjectNote {
    ProjectNote {
        folder: "C:/games/yard".into(),
        left: now() - 2 * 60 * 60,
        front: Some("scenes/Main.scene.hor".into()),
        line: 1,
        in_engine: true,
        branch: "main".to_owned(),
        changes: 3,
        errors: 0,
    }
}

#[test]
fn a_card_says_where_somebody_left_off() {
    let [_, large] = words_of(&note());
    assert_eq!(large, "Main.scene.hor is open, 3 changes on main, 2 h ago");
    let code = ProjectNote { front: Some("src/ground.rs".into()), line: 88, in_engine: false, changes: 0, ..note() };
    let [small, large] = words_of(&code);
    assert!(small.starts_with("ground.rs, line 88, "), "{small}");
    assert_eq!(large, "ground.rs is open, line 88, no changes on main, 2 h ago");
    let broken = ProjectNote { errors: 1, branch: String::new(), ..code };
    assert_eq!(words_of(&broken)[1], "ground.rs is open, 1 error, 2 h ago");
    let empty = ProjectNote { front: None, branch: String::new(), ..note() };
    assert_eq!(words_of(&empty)[1], "2 h ago");
}

#[test]
fn a_card_goes_to_the_place_and_to_the_engine_only_if_that_is_there() {
    let path = Path::new("C:/games/yard");
    let seen = Seen { is_folder: true, note: Some(note()), ..Seen::default() };
    let front = AppAction::OpenFileAt { path: path.join("scenes/Main.scene.hor"), line: 0, column: 0 };
    let engine = AppAction::RunCommand("engine.open_in_engine".to_owned());
    let folder = AppAction::OpenFolder(path.to_path_buf());
    assert_eq!(card_of(path, &seen, true).does, Wish::Do(vec![folder.clone(), front.clone(), engine]));
    assert_eq!(card_of(path, &seen, false).does, Wish::Do(vec![folder.clone(), front]));

    let code = ProjectNote { front: Some("a.rs".into()), line: 12, in_engine: false, ..note() };
    let seen = Seen { note: Some(code), ..seen };
    let place = AppAction::OpenFileAt { path: path.join("a.rs"), line: 11, column: 0 };
    assert_eq!(card_of(path, &seen, true).does, Wish::Do(vec![folder.clone(), place]));

    // Nothing more is known of it yet, or it isn't there.
    let card = card_of(path, &Seen { is_folder: true, ..Seen::default() }, true);
    assert_eq!((card.does, card.button.as_str()), (Wish::Do(vec![folder]), "Go On"));
    let gone = card_of(path, &Seen { is_gone: true, ..Seen::default() }, true);
    assert_eq!(gone.says, "isn't there any more");
}

#[test]
fn a_file_opens_as_a_file_before_the_disk_has_answered() {
    let (mut window, folder) = with_a_file("start-early");
    let hex = app(&mut window);
    let file = folder.join("project").join("main.rs");
    hex.start.seen.clear();
    hex.start_look(std::slice::from_ref(&file));
    let card = card_of(&file, &hex.start.seen[&file], true);
    assert_eq!((card.does, card.button.as_str()), (Wish::Do(vec![AppAction::OpenFile(file.clone())]), "Open"));
    assert_eq!(card.says, folder_of(&file), "when it was changed isn't known yet");
    drop(window);
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn somebody_new_gets_something_to_begin_with() {
    let names = |has_engine| first_cards(has_engine).into_iter().map(|card| card.name).collect::<Vec<_>>();
    assert_eq!(names(true), ["Make it jump higher", "Write code", "New project", "Open a folder"]);
    assert_eq!(names(false), ["Write code", "New project", "Open a folder"]);
    // The line that the lesson is about is the one that is marked.
    let cards = first_cards(true);
    let StartArt::Code(lesson) = &cards[0].art else { panic!("it shows code") };
    let marked = lesson.line.expect("a line") - lesson.first;
    // Numbers have had their range behind the type since the tests and ranges of HIDL became part of the language.
    assert!(lesson.lines[marked].0.contains("jump_velocity: f32 in 240 to 620 = 420"), "{:?}", lesson.lines[marked]);
}

/// The names on the cards of the start screen.
fn cards(window: &mut Window) -> Vec<String> {
    let hex = app(window);
    let root = hex.welcome.root().expect("the start screen");
    hex.ui.get::<StartScreen>(root).expect("the start screen").page().cards.iter().map(|card| card.name.clone()).collect()
}

#[test]
fn the_screen_is_there_without_a_file_and_the_last_one_comes_back_with_its_line() {
    let (mut window, folder) = with_a_file("start-screen");
    window.comes_to_rest();
    let hex = app(&mut window);
    let root = hex.welcome.root().expect("the start screen");
    assert!(!hex.ui.is_visible(root), "a file is open");
    hex.dispatch(AppAction::RunCommand("documents.close_all".to_owned()));
    window.frame();
    window.comes_to_rest();
    let hex = app(&mut window);
    assert!(hex.ui.is_visible(root) && hex.editor.is_empty());
    assert_eq!(cards(&mut window).first().map(String::as_str), Some("main.rs"));

    // The keyboard is on it, so Enter opens it again.
    assert_eq!(app(&mut window).ui.focused(), Some(root));
    window.key(Key::Enter, None);
    window.comes_to_rest();
    let hex = app(&mut window);
    assert_eq!(hex.editor.active_path().map(name_of).as_deref(), Some("main.rs"));
    assert!(!hex.ui.is_visible(root));
    drop(window);
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn a_line_of_the_screen_says_the_keys_that_its_command_has() {
    let (mut window, folder) = with_a_file("start-keys");
    app(&mut window).dispatch(AppAction::RunCommand("documents.close_all".to_owned()));
    window.frame();
    window.comes_to_rest();
    let hex = app(&mut window);
    let root = hex.welcome.root().expect("the start screen");
    let page = hex.ui.get::<StartScreen>(root).expect("the start screen").page();
    let keys = |name: &str| {
        let line = page.things.iter().chain(&page.more).find(|line| line.name == name).expect(name);
        line.end.clone()
    };
    for (name, wanted) in [("Open Folder...", "Ctrl+Alt+O"), ("Open File...", "Ctrl+O"), ("Settings", "Ctrl+,")] {
        assert_eq!(keys(name), LineEnd::Keys(crate::settings::keys_shown(wanted)), "{name}");
    }
    drop(window);
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn the_first_steps_are_counted_and_can_be_hidden() {
    let (mut window, folder) = with_a_file("start-steps");
    let hex = app(&mut window);
    hex.settings.borrow_mut().welcome_checklist_hidden = false;
    hex.settings.borrow_mut().welcome_done.clear();
    let before = hex.start_steps().expect("there is something to do");
    hex.settings.borrow_mut().welcome_done = "servers".to_owned();
    let after = hex.start_steps().expect("there is something to do");
    assert_eq!((after.done, after.of), (before.done + 1, before.of));
    hex.settings.borrow_mut().welcome_checklist_hidden = true;
    assert_eq!(hex.start_steps(), None);
    drop(window);
    let _ = std::fs::remove_dir_all(&folder);
}
