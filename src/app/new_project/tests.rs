//! A new person makes a project: with the keyboard alone, in any language, and nothing that was there before is touched.

use std::fs;

use horizon::Typed;
use horizon_input::{InputEvent, Key, Modifiers};

use super::*;
use crate::app::args::LaunchOptions;
use crate::app::shortcut_tests::app;
use crate::app::typing_tests::Window;

/// Goes with all that is in it.
struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Desk {
    window: Window,
    /// After the window, which has files of it open.
    folder: Folder,
}

impl Desk {
    fn new(name: &str) -> Self {
        let folder = std::env::temp_dir().join(format!("hex-new-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(folder.join("work")).expect("a folder");
        let mut hex = HexApp::new(LaunchOptions::default());
        hex.test_data_dir = Some(folder.join("data"));
        hex.new_project_state.shows_all = true;
        let mut window = Window(horizon::GameEngine::new(Default::default()));
        window.0.set_scene(hex);
        window.frame();
        Self { window, folder: Folder(folder) }
    }

    fn app(&mut self) -> &mut HexApp {
        app(&mut self.window)
    }

    fn form(&mut self) -> &mut ProjectForm {
        self.app().new_project_form().expect("the form")
    }

    fn press(&mut self, key: Key) {
        for down in [true, false] {
            self.window.0.push_typed(Typed::Key { key, down, repeat: false, text: None });
            self.window.frame();
        }
    }

    fn open(&mut self) {
        assert!(self.app().new_project_run_command("project.new"));
        self.window.frame();
    }

    /// Frames until something is so, since folders and files are looked after on threads.
    fn wait(&mut self, what: &str, is_so: impl Fn(&mut HexApp) -> bool) {
        for _ in 0..1500 {
            self.window.frame();
            if is_so(self.app()) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let form = self.form();
        panic!("{what} never came, the place is {:?} and it says {:?}", form.place(), form.failure());
    }

    fn is_open(&mut self) -> bool {
        let app = self.app();
        app.new_project_state.window.is_some_and(|window| app.window_is_open(window))
    }

    /// Until the project is there or it was refused.
    fn is_made(&mut self) -> Option<String> {
        self.wait("the end of it", |app| app.new_project_state.making.is_none());
        for _ in 0..5 {
            self.window.frame();
        }
        self.form().failure().map(|(why, _)| why.to_owned())
    }
}

impl Drop for Desk {
    fn drop(&mut self) {
        self.app().session_shutdown();
    }
}

/// The way of somebody who has no mouse, to a project that is the first one in no list.
#[test]
fn a_project_is_made_and_opened_with_the_keyboard_alone() {
    let mut desk = Desk::new("keys");
    desk.open();
    desk.window.types("python");
    desk.press(Key::Enter);
    desk.window.types("Tide Table");
    let work = desk.folder.0.join("work");
    desk.press(Key::Tab);
    desk.window.types(&work.join("tides").to_string_lossy());
    desk.wait("the look at the folder", |app| app.new_project_form().is_some_and(|form| form.place().says == "is free"));
    // Back to the name, down to the package.
    desk.window.0.push_input(InputEvent::Modifiers(Modifiers { shift: true, ..Modifiers::default() }));
    desk.press(Key::Tab);
    desk.window.0.push_input(InputEvent::Modifiers(Modifiers::default()));
    desk.press(Key::Down);
    desk.window.frame();
    assert_eq!(desk.form().chosen_type().map(|one| one.id.as_str()), Some("package"));
    desk.press(Key::Enter);
    assert_eq!(desk.is_made(), None);
    assert!(!desk.is_open(), "it is gone once the project is there");
    let opens = work.join("tides/tide_table/__init__.py");
    assert!(opens.is_file());
    assert_eq!(desk.app().primary_root(), Some(work.join("tides")));
    assert_eq!(desk.app().editor.active_path(), Some(opens.as_path()));
    assert!(work.join("tides/.git").exists());

    // The next one goes beside it, and its language is the first.
    desk.open();
    let form = desk.form();
    assert!(form.chosen_language().is_none(), "the language is asked for each time");
    assert_eq!(form.folder(), work.join("my_project").to_string_lossy());
    desk.press(Key::Down);
    desk.press(Key::Enter);
    assert_eq!(desk.form().chosen_language().map(|one| one.id.as_str()), Some("python"));
}

/// A game begins with its scene in the Engine workspace, also when that was open already, and a program with its code.
#[test]
fn a_new_game_shows_its_scene_and_a_new_program_its_code() {
    let mut desk = Desk::new("begin");
    let work = desk.folder.0.join("work");
    let scene = "scenes/Main.scene.hor";
    for (name, one, engine_before, entry) in [
        ("Coins", "game_2d", false, scene),
        ("Yard", "game_3d", false, scene),
        ("Second", "game_2d", true, scene),
        ("Lines", "terminal", false, "src/main.hor"),
    ] {
        if engine_before {
            desk.app().engine_enter();
        } else {
            desk.app().engine_leave();
        }
        desk.app().new_project_open(Some(("hidl", one)));
        desk.form().set_parent(&work.to_string_lossy());
        desk.window.frame();
        desk.window.types(name);
        desk.press(Key::Enter);
        assert_eq!(desk.is_made(), None, "{name}");
        let entry = work.join(name).join(entry);
        assert!(entry.is_file(), "{name}");
        let hex = desk.app();
        if one == "terminal" {
            assert!(!hex.engine_active(), "{name}");
        } else {
            assert!(hex.engine_active(), "{name}");
            assert_eq!(hex.engine_shown(), Some(entry.as_path()), "{name}");
            // Back in the code there is the text of the same scene.
            hex.engine_leave();
            desk.window.frame();
        }
        if !engine_before {
            assert_eq!(desk.app().editor.active_path(), Some(entry.as_path()), "{name}");
        }
    }
}

#[test]
fn a_folder_with_something_in_it_is_refused_and_another_name_offered() {
    let mut desk = Desk::new("taken");
    let work = desk.folder.0.join("work");
    for taken in ["my_project", "sail"] {
        fs::create_dir(work.join(taken)).expect("a folder");
        fs::write(work.join(taken).join("mine"), "mine").expect("a file");
    }
    desk.app().new_project_open(Some(("rust", "program")));
    desk.form().set_parent(&work.to_string_lossy());
    // Nobody wrote the first name, so it is another one at once.
    desk.wait("the free name", |app| app.new_project_form().is_some_and(|form| form.name() == "my_project_2" && form.place().says == "is free"));
    desk.window.types("sail");
    desk.wait("the refusal", |app| app.new_project_form().is_some_and(|form| form.place().refuses));
    assert_eq!(desk.form().name(), "sail", "a name that somebody wrote stays");
    assert_eq!(desk.form().place().instead.as_deref(), Some(work.join("sail_2").to_string_lossy().as_ref()));
    desk.press(Key::Enter);
    assert!(desk.is_made().is_none() && desk.is_open(), "nothing was begun");
    assert_eq!(fs::read_dir(work.join("sail")).expect("the folder").count(), 1);
    desk.window.types(":x");
    desk.window.frame();
    assert_eq!(desk.form().place().says, "A name can't have : in it.");
    // A folder that is counted from another one could be anywhere.
    desk.form().set_parent("games/new");
    desk.form().set_name("sail");
    desk.wait("the other refusal", |app| app.new_project_form().is_some_and(|form| form.place().says.contains("from the beginning")));
    desk.press(Key::Enter);
    assert!(!Path::new("games").exists());
}

/// Somebody writes and presses Enter before it is known what is in the folder.
#[test]
fn a_quick_enter_overwrites_nothing_either() {
    let mut desk = Desk::new("quick");
    let work = desk.folder.0.join("work");
    fs::create_dir(work.join("sail")).expect("a folder");
    fs::write(work.join("sail/main.py"), "mine").expect("a file");
    desk.app().new_project_open(Some(("python", "program")));
    let wanted = NewProject {
        language: "python".to_owned(),
        project_type: "program".to_owned(),
        name: "sail".to_owned(),
        folder: work.join("sail").to_string_lossy().into_owned(),
    };
    desk.app().new_project_make(wanted);
    let why = desk.is_made().expect("it says no");
    assert!(why.contains("never writes over"), "{why}");
    assert!(desk.is_open());
    assert_eq!(fs::read_to_string(work.join("sail/main.py")).expect("the file"), "mine");
}

#[test]
fn a_repository_around_it_is_said_and_no_other_begins_in_it() {
    let mut desk = Desk::new("around");
    let work = desk.folder.0.join("work");
    fs::create_dir(work.join(".git")).expect("a folder");
    desk.app().new_project_open(Some(("c", "program")));
    desk.form().set_parent(&work.to_string_lossy());
    desk.wait("the repository", |app| {
        let says = OptionValue::Says("in the repository work".to_owned());
        app.new_project_form().is_some_and(|form| form.option(GIT) == Some(&says))
    });
    desk.press(Key::Enter);
    assert_eq!(desk.is_made(), None);
    assert!(work.join("my_project/CMakeLists.txt").is_file() && !work.join("my_project/.git").exists());
}

#[test]
fn only_types_that_were_tried_are_there_and_none_of_a_module_that_is_off() {
    let mut desk = Desk::new("tried");
    desk.app().new_project_state.shows_all = false;
    let ids = |table: &Table| table.languages.iter().flat_map(|one| one.types.iter().map(|of| (one.id.clone(), of.id.clone()))).collect::<Vec<_>>();
    let shown = desk.app().new_project_table();
    assert!(shown.languages.iter().flat_map(|one| &one.types).all(|one| !one.proven.is_empty()));
    assert_eq!(ids(&shown), ids(&projects::table().shown()));
}

/// The window is there in the next frame, and the tools of thirteen languages don't hold it up.
#[test]
fn it_opens_at_once() {
    let mut desk = Desk::new("quickly");
    // The first frames of a window put much together that has nothing to do with this one.
    for _ in 0..10 {
        desk.window.frame();
    }
    let begin = Instant::now();
    desk.open();
    let took = begin.elapsed();
    assert!(desk.is_open());
    let most = if cfg!(debug_assertions) { 250 } else { 50 };
    assert!(took.as_millis() < most, "{took:?}");
}
