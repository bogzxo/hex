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
        let app = self.app();
        if let Some(making) = &app.new_project_state.making {
            let result = making.result.recv_timeout(Duration::from_secs(20)).unwrap_or_else(|error| {
                panic!("waiting for project creation in {}: {error}", making.wanted.folder)
            });
            app.new_project_finish(result);
        }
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
    // Past the word that is made from the name.
    assert_eq!(desk.form().word(), "TideTable");
    desk.press(Key::Tab);
    desk.press(Key::Tab);
    desk.window.types(&work.join("tides").to_string_lossy());
    desk.wait("the look at the folder", |app| app.new_project_form().is_some_and(|form| form.place().says == "available"));
    // Back past the name to the types, and to the package beside the first one.
    desk.window.0.push_input(InputEvent::Modifiers(Modifiers { shift: true, ..Modifiers::default() }));
    for _ in 0..3 {
        desk.press(Key::Tab);
    }
    desk.window.0.push_input(InputEvent::Modifiers(Modifiers::default()));
    desk.press(Key::Right);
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

    // The next one goes beside it, and HIDL is the first language again whatever was used last.
    desk.open();
    let form = desk.form();
    assert!(form.chosen_language().is_none(), "the language is asked for each time");
    assert_eq!(form.folder(), work.join("my_project").to_string_lossy());
    desk.press(Key::Down);
    desk.press(Key::Enter);
    assert_eq!(desk.form().chosen_language().map(|one| one.id.as_str()), Some("hidl"));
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
    desk.wait("the free name", |app| app.new_project_form().is_some_and(|form| form.name() == "my_project_2" && form.place().says == "available"));
    desk.window.types("sail");
    desk.wait("the refusal", |app| app.new_project_form().is_some_and(|form| form.place().refuses));
    assert_eq!(desk.form().name(), "sail", "a name that somebody wrote stays");
    assert_eq!(desk.form().place().instead.as_deref(), Some(work.join("sail_2").to_string_lossy().as_ref()));
    desk.press(Key::Enter);
    assert!(desk.is_made().is_none() && desk.is_open(), "nothing was begun");
    assert_eq!(fs::read_dir(work.join("sail")).expect("the folder").count(), 1);
    desk.window.types(":x");
    desk.window.frame();
    assert_eq!(desk.form().place().says, "Project names can't contain ':'");
    // A folder that is counted from another one could be anywhere.
    desk.form().set_parent("games/new");
    desk.form().set_name("sail");
    desk.wait("the other refusal", |app| app.new_project_form().is_some_and(|form| form.place().says.contains("absolute path")));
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
        word: "sail".to_owned(),
        folder: work.join("sail").to_string_lossy().into_owned(),
    };
    desk.app().new_project_make(wanted);
    let why = desk.is_made().expect("it says no");
    assert!(why.contains("never overwritten"), "{why}");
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
        let says = OptionValue::Says("inside the repository work".to_owned());
        app.new_project_form().is_some_and(|form| form.option(GIT) == Some(&says))
    });
    desk.press(Key::Enter);
    assert_eq!(desk.is_made(), None);
    assert!(work.join("my_project/CMakeLists.txt").is_file() && !work.join("my_project/.git").exists());
}

#[test]
fn a_project_gets_the_skills_for_agents_only_with_the_switch() {
    let has_skills = !crate::skills::shipped().is_empty();
    for is_on in [false, true] {
        let mut desk = Desk::new(if is_on { "with-skills" } else { "without-skills" });
        let work = desk.folder.0.join("work");
        desk.app().new_project_open(Some(("hidl", "library")));
        desk.form().set_parent(&work.to_string_lossy());
        desk.window.frame();
        let one = desk.form().chosen_type().expect("a type").clone();
        assert_eq!(one.options.iter().any(|id| id == SKILLS), has_skills);
        assert_eq!(desk.form().option(SKILLS), Some(&OptionValue::Switch(false)), "off until somebody wants it");
        if is_on {
            let value = OptionValue::Switch(true);
            let (id, name) = (SKILLS.to_owned(), "Agent Skills".to_owned());
            desk.form().set_option(ProjectOption { id, name, value, short: String::new(), is_own: true });
        }
        desk.window.types("words");
        desk.press(Key::Enter);
        assert_eq!(desk.is_made(), None);
        assert_eq!(work.join("words/.agents/skills").is_dir(), is_on && has_skills);
        assert_eq!(work.join("words/.claude/skills").is_dir(), is_on && has_skills);
    }
}

#[test]
fn only_types_that_were_tried_are_there() {
    let mut desk = Desk::new("tried");
    desk.app().new_project_state.shows_all = false;
    let ids = |table: &Table| table.languages.iter().flat_map(|one| one.types.iter().map(|of| (one.id.clone(), of.id.clone()))).collect::<Vec<_>>();
    let shown = desk.app().new_project_table();
    assert!(shown.languages.iter().flat_map(|one| &one.types).all(|one| !one.proven.is_empty() || one.id == "empty"));
    let mut tried = projects::table().shown();
    tried.keep_samples(is_installed);
    assert_eq!(ids(&shown), ids(&tried));
}

/// Whoever finds a sample in a menu, a command or the installer comes to New Project, and it has to be there.
#[test]
fn new_project_offers_every_sample_that_hex_names() {
    use crate::hidl_project::samples::{SAMPLES, find_sample_by_command};

    let shown = projects::table().shown();
    let commands = HexApp::engine_commands();
    let by_command = commands.iter().filter(|command| command.id.starts_with("sample.open_"));
    let by_command = by_command.map(|command| find_sample_by_command(&command.id).unwrap_or_else(|| panic!("{} opens nothing", command.id)));
    let modules: serde_json::Value = serde_json::from_str(include_str!("../../../packaging/modules.json")).expect("the list of the release");
    let modules: Vec<_> = modules["modules"].as_array().expect("its modules").iter().filter_map(|module| module["id"].as_str()).collect();
    let by_module = SAMPLES.iter().filter(|sample| modules.contains(&sample.module_id));
    let named: Vec<_> = SAMPLES.iter().chain(by_command).chain(by_module).map(|sample| sample.slug).collect();
    assert!(named.contains(&"forest") && named.contains(&"super_solstice") && named.contains(&"bistro"), "{named:?}");
    for slug in named {
        assert!(shown.find("hidl", slug).is_some(), "New Project hides {slug}: its `proven` in table.json is empty");
    }
}

/// The large sample has a command even before its module can be downloaded.
#[test]
fn bistro_has_a_command_before_its_module_is_available() {
    let mut desk = Desk::new("no-list");
    desk.app().new_project_state.shows_all = false;
    assert!(!is_installed("bistro") && projects::table().shown().find("hidl", "bistro").is_some());
    assert!(desk.app().new_project_table().find("hidl", "bistro").is_none());
    assert!(HexApp::engine_commands().iter().any(|command| command.id == "sample.open_bistro"));
    let app = desk.app();
    let offered = crate::menus::palette_commands(&app.shell_menu_state(), &app.shell_menu_keys());
    assert!(offered.iter().any(|command| command.label.contains("Bistro")));
}

/// Its size stands beside the button, and creating the project asks the installer for the module first.
#[cfg(windows)]
#[test]
fn a_sample_that_the_list_names_is_downloaded_with_its_first_project() {
    let mut desk = Desk::new("list");
    desk.app().new_project_state.shows_all = false;
    let (installer, asked) = (desk.folder.0.join("setup.cmd"), desk.folder.0.join("asked.txt"));
    fs::write(&installer, "@echo off\r\necho %*>>\"%~dp0asked.txt\"\r\necho no connection 1>&2\r\nexit /b 24\r\n").expect("written");
    let module = Offered { id: "bistro".to_owned(), name: "Bistro Sample".to_owned(), load: 287_400_000 };
    desk.app().updates.answered(installer, vec![module]);
    let work = desk.folder.0.join("work");
    desk.app().new_project_open(Some(("hidl", "bistro")));
    desk.form().set_parent(&work.to_string_lossy());
    desk.window.frame();
    let one = desk.form().chosen_type().expect("the sample").clone();
    assert_eq!(one.name, "Bistro");
    let download = one.download.expect("its module isn't installed");
    assert_eq!(download.says, "Installs the module Bistro Sample, 288 MB. Remove it in Help > Modules and Updates.");
    assert!(!asked.exists(), "nothing is loaded before somebody wants it");
    desk.window.types("street");
    desk.press(Key::Enter);
    assert_eq!(desk.is_made().as_deref(), Some("Can't download Bistro Sample: no connection"));
    assert_eq!(fs::read_to_string(asked).expect("asked").trim(), "--quiet --add bistro");
    assert!(!work.join("street").exists());
}

/// Windows has a program for it that waits and one that ends well.
#[cfg(windows)]
#[test]
fn a_download_that_is_stopped_ends_at_once() {
    let run = |line: &str, is_stopped: bool| {
        let mut command = horizon_tooling::process::hidden("cmd");
        command.args(["/c", line]).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::piped());
        add_module(command, "Bistro Sample", &AtomicBool::new(is_stopped))
    };
    assert_eq!(run("exit /b 0", false), Ok(()));
    let since = Instant::now();
    assert_eq!(run("ping -n 20 127.0.0.1", true), Err(projects::STOPPED.to_owned()));
    assert!(since.elapsed() < Duration::from_secs(5));
    assert_eq!(run("exit /b 3", false), Err("Can't download Bistro Sample: the installer failed".to_owned()));
}

/// For a language of which nothing was tried yet.
#[test]
fn an_empty_project_is_made_for_another_language() {
    let mut desk = Desk::new("of-a-language");
    desk.app().new_project_state.shows_all = false;
    let work = desk.folder.0.join("work");
    desk.app().new_project_open(Some((projects::OTHER, "empty")));
    desk.form().set_parent(&work.to_string_lossy());
    desk.window.frame();
    assert_eq!(desk.form().chosen_type().map(|one| one.name.clone()).as_deref(), Some("Empty Project"));
    desk.window.types("drafts");
    desk.press(Key::Enter);
    assert_eq!(desk.is_made(), None);
    assert!(work.join("drafts").is_dir());
}

/// The window is there in the next frame, and the tools of thirteen languages don't hold it up.
#[test]
fn it_opens_at_once() {
    let mut desk = Desk::new("quickly");
    for _ in 0..10 {
        desk.window.frame();
    }
    let started = Instant::now();
    desk.open();
    let elapsed = started.elapsed();
    assert!(desk.is_open());
    let limit = Duration::from_millis(if cfg!(debug_assertions) { 1_000 } else { 300 });
    assert!(elapsed < limit, "New Project opened after {elapsed:?} (limit {limit:?})");
}

/// Its folder is the one that Hex starts extensions from, and F5 starts it there with its files as they are now.
#[test]
fn a_new_extension_starts_with_f5_in_this_hex() {
    let mut desk = Desk::new("extension");
    let own = desk.folder.0.join("data").join("extensions");
    let chooses = |desk: &mut Desk, one: &str| {
        desk.app().new_project_open(Some(("hidl", one)));
        desk.window.frame();
        desk.form().folder().to_owned()
    };
    let usual = chooses(&mut desk, "library");
    assert_eq!(chooses(&mut desk, "extension"), own.join(NAME).to_string_lossy());
    assert_eq!(chooses(&mut desk, "library"), usual, "anything else goes where it went before");
    chooses(&mut desk, "extension");
    desk.window.types("Word Count");
    desk.press(Key::Enter);
    assert_eq!(desk.is_made(), None);
    let script = own.join("WordCount").join("main.hor");
    assert_eq!(desk.app().editor.active_path(), Some(script.as_path()));
    assert_eq!(chooses(&mut desk, "library"), usual, "the next project doesn't go beside it");
    desk.press(Key::Escape);

    let offers = |desk: &mut Desk| {
        let all = desk.app().extensions.commands().into_iter().filter(|one| one.extension_id == "WordCount");
        all.map(|one| one.title).collect::<Vec<_>>()
    };
    assert!(offers(&mut desk).is_empty(), "nothing of it runs before somebody starts it");
    desk.app().tools_start_debugging();
    assert_eq!(offers(&mut desk), ["Count Words"], "{:?}", desk.app().shell_said());
    let text = fs::read_to_string(&script).expect("the script");
    fs::write(&script, text.replace("Count Words", "Count Every Word")).expect("the script is changed");
    desk.app().tools_start_debugging();
    assert_eq!(offers(&mut desk), ["Count Every Word"], "{:?}", desk.app().shell_said());

    // F5 was for this Hex. The next one starts it only after somebody has said that it may.
    let begins = |desk: &mut Desk| {
        desk.app().session_shutdown();
        let mut hex = HexApp::new(LaunchOptions::default());
        hex.test_data_dir = Some(desk.folder.0.join("data"));
        desk.window = Window(horizon::GameEngine::new(Default::default()));
        desk.window.0.set_scene(hex);
        desk.wait("the extensions", |app| app.extensions.get("WordCount").is_some() && !app.extensions_still_start());
    };
    begins(&mut desk);
    assert!(offers(&mut desk).is_empty(), "nobody has trusted it");
    let look = desk.app().extensions.look_at("WordCount").expect("it is in the list");
    assert!(!look.was_trusted);
    desk.app().extensions.trust(look).expect("it starts");
    begins(&mut desk);
    assert_eq!(offers(&mut desk), ["Count Every Word"], "it was trusted once");
}

/// Elsewhere Hex doesn't start it, and says where it belongs.
#[test]
fn an_extension_in_another_folder_says_where_it_belongs() {
    let mut desk = Desk::new("astray");
    let work = desk.folder.0.join("work");
    desk.app().new_project_open(Some(("hidl", "extension")));
    desk.form().set_parent(&work.to_string_lossy());
    desk.window.frame();
    desk.press(Key::Enter);
    assert_eq!(desk.is_made(), None);
    assert!(work.join(NAME).join("project.hor").is_file(), "a folder that somebody chose stays");
    desk.app().tools_start_debugging();
    assert!(desk.app().extensions.commands().iter().all(|one| one.extension_id != NAME));
    let said = desk.app().shell_said();
    assert!(said.contains("loads extensions only from the extensions folder"), "{said}");
}
