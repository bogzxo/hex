//! Typing, along the path a window takes it: what winit makes of `WM_CHAR` and of the input
//! method goes through the engine's own translation into a real frame of the app.
//!
//! A character message posted to the window on its own is not typing. winit reads `WM_CHAR`
//! only as the second half of the `WM_KEYDOWN` before it and drops one that stands alone
//! (`platform_impl/windows/keyboard.rs`), so a test or a tool has to send the key, or come in
//! here.

use std::fs;
use std::sync::Arc;

use horizon::{GameEngine, Typed};
use horizon_core::Vec2;
use horizon_input::{InputEvent, Key, Modifiers, MouseButton, Phase, Pointer};

use crate::HexApp;
use crate::app::args::LaunchOptions;
use crate::bridge::AppAction;

pub(super) struct Window(pub(super) GameEngine);

impl Window {
    pub(super) fn frame(&mut self) {
        self.0.tick(0.016);
    }

    /// Until no panel is on its way any more. A place on the screen that a test reads before that is another one later.
    pub(super) fn comes_to_rest(&mut self) {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
        self.frame();
        while self.0.top_scene_mut::<HexApp>().expect("the app").panes_move() {
            assert!(std::time::Instant::now() < end, "the panels don't come to rest");
            self.frame();
        }
        self.frame();
    }

    /// A key that types `text`, down and up again.
    pub(super) fn key(&mut self, key: Key, text: Option<&str>) {
        for down in [true, false] {
            let text = text.filter(|_| down);
            self.0.push_typed(Typed::Key {
                key,
                down,
                repeat: false,
                text,
            });
            self.frame();
        }
    }

    pub(super) fn types(&mut self, text: &str) {
        for c in text.chars() {
            self.key(Key::Unknown, Some(c.encode_utf8(&mut [0; 4])));
        }
    }

    /// Presses and lets go of the left button, which gives what is under it the keyboard.
    pub(super) fn click(&mut self, x: f32, y: f32) {
        for phase in [Phase::Down, Phase::Up] {
            self.0.push_input(InputEvent::Pointer(Pointer::mouse(
                phase,
                Vec2::new(x, y),
                MouseButton::Left,
            )));
            self.frame();
        }
    }

    fn holding(&mut self, control: bool, alt: bool) {
        self.0.push_input(InputEvent::Modifiers(Modifiers {
            control,
            alt,
            ..Modifiers::default()
        }));
        self.frame();
    }

    /// Holds the key this system gives its shortcuts, Command on macOS and Control elsewhere.
    pub(super) fn holding_shortcut_key(&mut self) {
        let mac = cfg!(target_os = "macos");
        self.0.push_input(InputEvent::Modifiers(Modifiers {
            control: !mac,
            super_key: mac,
            ..Modifiers::default()
        }));
        self.frame();
    }

    pub(super) fn text(&mut self) -> String {
        let app = self.0.top_scene_mut::<HexApp>().expect("the app");
        app.with_mounted_editor(|editor| editor.document().text())
            .expect("an editor")
    }
}

#[test]
fn what_is_typed_and_composed_reaches_the_editor() {
    let folder = std::env::temp_dir().join(format!("hex-typing-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).expect("a temporary folder");
    let file = folder.join("typed.rs");
    fs::write(&file, "").expect("an empty file");

    let mut app = HexApp::new(LaunchOptions::default());
    app.test_data_dir = Some(folder.join("data"));
    let mut window = Window(GameEngine::new(Default::default()));
    window.0.set_scene(app);
    window.frame();
    let app = window.0.top_scene_mut::<HexApp>().expect("the app");
    app.open_file_at(file, None, None);
    window.frame();
    window.frame();

    // Letters, then a bracket that brings its partner, which typing it steps over.
    window.types("f(");
    assert_eq!(window.text(), "f()");
    window.types("a)");
    assert_eq!(window.text(), "f(a)");

    // A dead key types nothing until the letter after it, which arrives with the accent.
    window.key(Key::Unknown, None);
    assert_eq!(window.text(), "f(a)");
    window.key(Key::E, Some("é"));
    // An umlaut has a key of its own; AltGr is Control and Alt together and still types.
    window.types(" ü");
    window.holding(true, true);
    window.key(Key::Q, Some("@"));
    window.holding(false, false);
    assert_eq!(window.text(), "f(a)é ü@");

    // The input method composes outside the document until it commits.
    window.0.push_typed(Typed::Preedit("にほ", Some((6, 6))));
    window.frame();
    assert_eq!(window.text(), "f(a)é ü@");
    window.0.push_typed(Typed::Preedit("", None));
    window.0.push_typed(Typed::Commit("日本"));
    window.frame();
    assert_eq!(window.text(), "f(a)é ü@日本");

    // Emoji: from the input method, and as the pair of code units of a key.
    window.0.push_typed(Typed::Commit("🎉"));
    window.frame();
    window.key(Key::Unknown, Some("😀"));
    let typed = "f(a)é ü@日本🎉😀";
    assert_eq!(window.text(), typed);

    // Undo takes typing back, redo brings it again. Neither key types its letter.
    window.holding_shortcut_key();
    window.key(Key::Z, Some("\u{1a}"));
    let undone = window.text();
    assert!(
        undone.len() < typed.len() && typed.starts_with(&undone),
        "{undone}"
    );
    window.key(Key::Y, Some("\u{19}"));
    assert_eq!(window.text(), typed);
    // The other key for Redo, the one a Mac shows, works everywhere too.
    window.key(Key::Z, Some("\u{1a}"));
    assert_eq!(window.text(), undone);
    let mac = cfg!(target_os = "macos");
    window.0.push_input(InputEvent::Modifiers(Modifiers {
        control: !mac,
        super_key: mac,
        shift: true,
        ..Modifiers::default()
    }));
    window.frame();
    window.key(Key::Z, Some("\u{1a}"));
    window.holding(false, false);
    assert_eq!(window.text(), typed);
    let shown = if mac { "Ctrl+Shift+Z" } else { "Ctrl+Y" };
    let keys = crate::settings::Keybindings::default();
    assert_eq!(keys.shortcut_of("edit.redo"), Some(shown));
    assert_eq!(crate::settings::REDO, shown);

    let _ = fs::remove_dir_all(&folder);
}

#[test]
fn a_command_that_opens_a_side_panels_box_gives_it_the_keyboard() {
    use crate::search::SearchPanel;
    use crate::testing::panel::TestExplorerPanel;

    let folder = std::env::temp_dir().join(format!("hex-typing-panel-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    let project = folder.join("project");
    fs::create_dir_all(&project).expect("a temporary folder");
    let file = project.join("note.txt");
    fs::write(&file, "text\n").expect("a file");

    let mut app = HexApp::new(LaunchOptions::default());
    app.test_data_dir = Some(folder.join("data"));
    let mut window = Window(GameEngine::new(Default::default()));
    window.0.set_scene(app);
    window.frame();
    let app = window.0.top_scene_mut::<HexApp>().expect("the app");
    app.open_folder(project.clone());
    window.frame();

    fn searched(window: &mut Window) -> (String, String) {
        let app = window.0.top_scene_mut::<HexApp>().expect("the app");
        let id = app.search_panel.expect("a search panel");
        app.with_sidebar_ui(|ui| {
            let state = ui.get::<SearchPanel>(id).expect("mounted").state();
            (state.query().to_owned(), state.include_glob().to_owned())
        })
        .expect("a side bar")
    }
    fn run(window: &mut Window, action: AppAction) {
        let app = window.0.top_scene_mut::<HexApp>().expect("the app");
        app.dispatch(action);
        window.frame();
        window.frame();
    }

    // No file open, the keyboard last on the start screen, whose corner has nothing to press. While the side bar slides in,
    // the first of its cards goes past the middle of the window, and a click there opens the lesson.
    window.comes_to_rest();
    let app = window.0.top_scene_mut::<HexApp>().expect("the app");
    let corner = app.welcome.root().and_then(|root| app.ui.bounds(root)).expect("the start screen").min();
    window.click(corner.x + 4.0, corner.y + 4.0);
    run(&mut window, AppAction::OpenFindInFiles);
    window.types("jump");
    assert_eq!(searched(&mut window).0, "jump", "with no file open");

    // A file open and typed into, then the command again.
    let app = window.0.top_scene_mut::<HexApp>().expect("the app");
    app.open_file_at(file, None, None);
    window.frame();
    window.frame();
    window.click(800.0, 300.0);
    window.types("a");
    run(&mut window, AppAction::OpenFindInFiles);
    window.types("s");
    assert!(
        !window.text().contains('s'),
        "the letter went into the file"
    );
    assert!(searched(&mut window).0.contains('s'));

    // Find in Folder, with the search already showing, keeps it showing.
    window.click(800.0, 300.0);
    let app = window.0.top_scene_mut::<HexApp>().expect("the app");
    app.workspace_find_in_folder(&project, "sub/**");
    window.frame();
    window.frame();
    window.types("x");
    let app = window.0.top_scene_mut::<HexApp>().expect("the app");
    assert!(app.sidebar_visible, "the search was closed");
    let (query, include) = searched(&mut window);
    assert!(query.contains('x'), "{query}");
    assert_eq!(include, "sub/**");

    // The test explorer's filter.
    window.click(800.0, 300.0);
    let app = window.0.top_scene_mut::<HexApp>().expect("the app");
    app.testing_run_command("test.filter");
    window.frame();
    window.types("q");
    let app = window.0.top_scene_mut::<HexApp>().expect("the app");
    let id = app.testing_state.panel.expect("a test explorer");
    let filter = app
        .with_sidebar_ui(|ui| {
            let panel = ui.get::<TestExplorerPanel>(id).expect("mounted");
            panel.filter().to_owned()
        })
        .expect("a side bar");
    assert_eq!(filter, "q");
    assert!(
        !window.text().contains('q'),
        "the letter went into the file"
    );

    let _ = fs::remove_dir_all(&folder);
}

#[test]
fn the_search_keeps_to_the_open_files_when_told_to() {
    use crate::search::SearchPanel;

    let folder = std::env::temp_dir().join(format!("hex-typing-open-files-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    let project = folder.join("project");
    fs::create_dir_all(&project).expect("a temporary folder");
    for name in ["open.txt", "closed.txt"] {
        fs::write(project.join(name), "needle\n").expect("a file");
    }
    let mut app = HexApp::new(LaunchOptions::default());
    app.test_data_dir = Some(folder.join("data"));
    let mut window = Window(GameEngine::new(Default::default()));
    window.0.set_scene(app);
    window.frame();
    let app = window.0.top_scene_mut::<HexApp>().expect("the app");
    app.open_folder(project.clone());
    app.open_file_at(project.join("open.txt"), None, None);
    app.dispatch(AppAction::OpenFindInFiles);
    window.frame();
    window.frame();
    window.types("needle");

    // The files the search found, and what it says of them, once it says so many.
    fn found(window: &mut Window, files: usize) -> String {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
        loop {
            window.frame();
            let app = window.0.top_scene_mut::<HexApp>().expect("the app");
            let id = app.search_panel.expect("a search panel");
            let (scanning, groups, said) = app
                .with_sidebar_ui(|ui| {
                    let state = ui.get::<SearchPanel>(id).expect("mounted").state();
                    (state.is_scanning(), state.file_count(), state.summary_text())
                })
                .expect("a side bar");
            if !scanning && groups == files {
                return said;
            }
            assert!(std::time::Instant::now() < end, "{groups} files, {said}");
        }
    }
    // The find bar of a file calls them hits as well.
    assert_eq!(found(&mut window, 2), "2 matches in 2 files");
    window.holding(false, true);
    window.key(Key::O, None);
    window.holding(false, false);
    assert_eq!(found(&mut window, 1), "1 match in 1 open file");
    window.holding(false, true);
    window.key(Key::O, None);
    window.holding(false, false);
    assert_eq!(found(&mut window, 2), "2 matches in 2 files");
    let _ = fs::remove_dir_all(&folder);
}

#[test]
fn typing_above_counted_lines_moves_their_counts() {
    let folder = std::env::temp_dir().join(format!("hex-typing-heat-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).expect("a temporary folder");
    let file = folder.join("paused.hor");
    fs::write(&file, "var a = 0;\nvar b = 0;\n").expect("a script");

    let mut app = HexApp::new(LaunchOptions::default());
    app.test_data_dir = Some(folder.join("data"));
    let mut window = Window(GameEngine::new(Default::default()));
    window.0.set_scene(app);
    window.frame();
    let app = window.0.top_scene_mut::<HexApp>().expect("the app");
    app.open_file_at(file.clone(), None, None);
    window.frame();
    window.frame();
    let app = window.0.top_scene_mut::<HexApp>().expect("the app");
    app.tools_take_debug_heat(&file, vec![horizon_ui::LineHeat::new(1, 7, 0)]);
    app.focus_editor_slot();
    window.frame();
    window.key(Key::Enter, Some("\r"));
    window.frame();
    assert_eq!(window.text(), "\nvar a = 0;\nvar b = 0;\n");
    let app = window.0.top_scene_mut::<HexApp>().expect("the app");
    let rows = app.tools_state.extras.line_heat(&file).expect("counts");
    assert_eq!(rows[0].line, 2);
    let _ = fs::remove_dir_all(&folder);
}

/// The page before an opened file is prose in the interface font. Painting the file once in that
/// one shows it wrong for a frame and measures all its lines for nothing.
#[test]
fn the_first_frame_of_an_opened_file_is_in_the_code_font() {
    let folder = std::env::temp_dir().join(format!("hex-first-frame-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).expect("a temporary folder");
    let file = folder.join("first.rs");
    fs::write(&file, "fn main() {}\n").expect("a file");

    let mut app = HexApp::new(LaunchOptions::default());
    app.test_data_dir = Some(folder.join("data"));
    let mut window = Window(GameEngine::new(Default::default()));
    window.0.set_scene(app);
    for _ in 0..3 {
        window.frame();
    }
    let app = window.0.top_scene_mut::<HexApp>().expect("the app");
    let code = app.theme.code_font_face().id();
    assert_ne!(app.read_center_ui(|center| center.font.id()), Some(code));
    app.enqueue(AppAction::OpenFile(file));
    window.frame();
    let app = window.0.top_scene_mut::<HexApp>().expect("the app");
    assert_eq!(app.read_center_ui(|center| center.font.id()), Some(code));
    let _ = fs::remove_dir_all(&folder);
}

/// A copy of a long file for each extension and each key took longer than the frame has.
#[test]
fn a_key_changes_the_lines_the_extensions_share_and_copies_none_of_the_others() {
    let folder = std::env::temp_dir().join(format!("hex-typing-shared-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).expect("a temporary folder");
    let file = folder.join("typed.rs");
    fs::write(&file, "let a = 1;\n".repeat(1000)).expect("a file");

    let mut app = HexApp::new(LaunchOptions::default());
    app.test_data_dir = Some(folder.join("data"));
    let mut window = Window(GameEngine::new(Default::default()));
    window.0.set_scene(app);
    window.frame();
    let app = window.0.top_scene_mut::<HexApp>().expect("the app");
    app.open_file_at(file, None, None);
    window.frame();
    window.frame();
    // The only one that listens to the keys starts last.
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while !window.0.top_scene_mut::<HexApp>().expect("the app").extensions.listens_to("on_change") {
        assert!(std::time::Instant::now() < end, "no extension listens to the keys");
        std::thread::sleep(std::time::Duration::from_millis(5));
        window.frame();
    }
    window.types("a");

    // The list of all of them, and the text of a line far from the caret.
    let given = |window: &mut Window| {
        let app = window.0.top_scene_mut::<HexApp>().expect("the app");
        let given = app.extensions.given_lines();
        assert!(given.len() > 1, "{} extensions run", given.len());
        assert!(given.iter().all(|lines| Arc::ptr_eq(lines, &given[0])));
        let lines = &given[0];
        assert_eq!(lines.join("\n"), window.text());
        (Arc::as_ptr(lines), lines[900].as_ptr())
    };
    let before = given(&mut window);
    window.types("bc");
    assert_eq!(given(&mut window), before);

    let _ = fs::remove_dir_all(&folder);
}

/// Unsaved text comes back at the next start with nothing selected, or the first letter typed would take its place.
#[test]
fn a_letter_typed_after_unsaved_text_came_back_is_added_to_it() {
    const SAVED: &str = "fn main() {}\n";
    let folder = std::env::temp_dir().join(format!("hex-typing-restored-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).expect("a temporary folder");
    let file = folder.join("kept.rs");
    fs::write(&file, SAVED).expect("a file");
    let start = || {
        let mut app = HexApp::new(LaunchOptions::default());
        app.test_data_dir = Some(folder.join("data"));
        let mut window = Window(GameEngine::new(Default::default()));
        window.0.set_scene(app);
        window.frame();
        window
    };
    // As choosing the file with the keyboard does, without a click that would move the caret.
    let choose = |window: &mut Window| {
        let app = window.0.top_scene_mut::<HexApp>().expect("the app");
        app.open_file_at(file.clone(), None, None);
        app.focus_editor_slot();
        window.frame();
        window.frame();
    };

    let mut window = start();
    choose(&mut window);
    window.types("ab");
    let unsaved = format!("ab{SAVED}");
    assert_eq!(window.text(), unsaved);
    let copied = || {
        crate::app::recovery_tests::copies(&folder.join("data"))
            .iter()
            .any(|copy| fs::read_to_string(copy).is_ok_and(|text| text.contains(&unsaved)))
    };
    for _ in 0..1000 {
        if copied() {
            break;
        }
        window.frame();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(copied(), "no copy of the unsaved text");
    // Ended without being asked, as by a crash.
    drop(window);

    let mut window = start();
    choose(&mut window);
    assert_eq!(window.text(), unsaved, "what came back");
    window.types("z");
    let typed = window.text();
    assert_eq!(
        typed.replacen('z', "", 1),
        unsaved,
        "with a letter: {typed:?}"
    );

    // Taking back what was typed and what came back leaves nothing selected either.
    window.holding_shortcut_key();
    window.key(Key::Z, Some("\u{1a}"));
    assert_eq!(window.text(), unsaved, "undone once");
    window.key(Key::Z, Some("\u{1a}"));
    window.holding(false, false);
    assert_eq!(window.text(), SAVED, "undone twice");
    window.types("z");
    let typed = window.text();
    assert_eq!(
        typed.replacen('z', "", 1),
        SAVED,
        "after the undo: {typed:?}"
    );
    let _ = fs::remove_dir_all(&folder);
}

/// macOS puts its three buttons at the left of the bar, everywhere else Hex draws its own at the right.
#[test]
fn the_title_bar_has_the_buttons_of_the_system() {
    use horizon::desktop::{DesktopSnapshot, FrameInsets};
    use horizon_ui::panels::TitleBar;

    let folder = std::env::temp_dir().join(format!("hex-typing-bar-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    let mut app = HexApp::new(LaunchOptions::default());
    app.test_data_dir = Some(folder.join("data"));
    let mut window = Window(GameEngine::new(Default::default()));
    window.0.set_scene(app);
    let mut bar = |fullscreen| {
        window.0.resources.insert(DesktopSnapshot {
            fullscreen,
            ..DesktopSnapshot::default()
        });
        window.frame();
        window.frame();
        let app = window.0.top_scene_mut::<HexApp>().expect("the app");
        let bar = app.ui.get::<TitleBar>(app.title_bar.expect("a title bar"));
        let bar = bar.expect("mounted");
        (bar.buttons_room() > 0.0, bar.leading_inset)
    };
    let mac = cfg!(target_os = "macos");
    let (own, left) = bar(false);
    assert_eq!(own, !mac);
    // The mark has a square of the bar for itself, and the bar is 44 high now.
    let buttons = if mac { FrameInsets::MACOS_TRAFFIC_LIGHTS.leading } else { 0.0 };
    assert_eq!(left, 44.0 + buttons);
    // In full screen the system takes its buttons away.
    assert_eq!(bar(true).1, 44.0);
    assert_eq!(bar(false).1, left);
    let _ = fs::remove_dir_all(&folder);
}

/// A window nobody touches draws nothing: no part of the bars asks for another frame every frame.
#[test]
fn a_window_at_rest_asks_for_no_frames() {
    let folder = std::env::temp_dir().join(format!("hex-typing-rest-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    let mut app = HexApp::new(LaunchOptions::default());
    app.test_data_dir = Some(folder.join("data"));
    let mut window = Window(GameEngine::new(Default::default()));
    window.0.set_scene(app);
    let (mut quiet, mut before) = (0, 0);
    for _ in 0..600 {
        window.frame();
        let app = window.0.top_scene_mut::<HexApp>().expect("the app");
        // Counted up by everything that asks for a frame.
        let now = app.ui.generation();
        quiet = if now == before { quiet + 1 } else { 0 };
        before = now;
    }
    assert!(
        quiet > 60,
        "still drawing after 600 frames, {quiet} quiet ones"
    );
    let _ = fs::remove_dir_all(&folder);
}
