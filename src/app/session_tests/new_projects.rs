//! Every kind of project of HIDL as somebody makes it in the window: made, opened, stopped at a breakpoint with F5, and its tests
//! run. What the table of New Project says was proven is what passes here.

use super::*;
use horizon::graphics::{Filter, Image};
use crate::engine::publish::{Event, Options, publish};

/// The finished games to take apart: the type, a script and a line of it that runs in every step.
const FINISHED: [(&str, &str, &str); 3] = [
    ("super_solstice", "scripts/HeroController.hor", "var grounded = me.body.on_floor();"),
    ("rad_horizon_racer", "scripts/RadCarController.hor", "if input.pressed(sunset_toggle) {"),
    ("solstice_dungeon", "scripts/DungeonAi.hor", "let hero = scene.Hero;"),
];

/// Makes a project of `one` in the window and returns its folder.
fn made(window: &mut Window, folder: &Path, one: &str) -> PathBuf {
    named(window, folder, one, "Tide Table", "TideTable")
}

/// The same with a name, and the word that its folder has from it.
fn named(window: &mut Window, folder: &Path, one: &str, name: &str, word: &str) -> PathBuf {
    let project = made_of(window, folder, "hidl", one, name);
    assert_eq!(project, folder.join("work").join(word));
    project
}

/// The same in any language.
pub(super) fn made_of(window: &mut Window, folder: &Path, language: &str, one: &str, name: &str) -> PathBuf {
    let parent = folder.join("work");
    fs::create_dir_all(&parent).expect("a folder for it");
    let hex = app(window);
    hex.new_project_state.shows_all = true;
    hex.new_project_open(Some((language, one)));
    window.frame();
    let form = app(window).new_project_form().expect("the form");
    assert_eq!(form.chosen_type().map(|chosen| chosen.id.as_str()), Some(one));
    form.begin(name, &parent.display().to_string());
    form.open_at(language, Some(one));
    wait(window, "the look at the folder", |app| app.new_project_form().is_some_and(|form| form.place().says == "available"));
    let project = PathBuf::from(app(window).new_project_form().expect("the form").folder());
    keys(window, "Enter");
    wait(window, "the project", |app| {
        let failed = app.new_project_form().and_then(|form| form.failure()).map(|(why, _)| why.to_owned());
        assert_eq!(failed, None);
        app.primary_root().is_some_and(|root| root == project)
    });
    wait(window, "its first file", |app| app.notebooks_is_active() || app.editor.active_path().is_some_and(|file| file.starts_with(&project)));
    project
}

/// Sets a breakpoint at the line of `file` with `text`, and presses F5 until it stops there.
fn stops_with_f5(window: &mut Window, file: &Path, text: &str) {
    app(window).dispatch(AppAction::OpenFile(file.to_path_buf()));
    wait(window, "the file", |app| app.editor.active_path() == Some(file));
    window.frame();
    let line = window.text().lines().position(|line| line.contains(text)).unwrap_or_else(|| panic!("no line has {text}")) as u32;
    app(window).tools.debug.toggle_breakpoint(file, line);
    keys(window, "F5");
    // How long the game takes until its first tick is a question of the computer. From then on it stops at once.
    wait(window, "its answer to the debugger", |app| app.tools.debug.is_running() || app.tools.debug.is_stopped());
    wait(window, "the stop", |app| {
        let debug = &app.tools.debug;
        debug.is_stopped() && debug.active_location().is_some_and(|at| at.line == line as usize)
    });
    keys(window, "Shift+F5");
    wait(window, "the end of it", |app| !app.engine_has_child() && !app.tools.debug.is_debugging());
}

fn tests_pass(window: &mut Window, count: usize) {
    app(window).dispatch(AppAction::RunCommand("test.run_all".to_owned()));
    wait(window, "the tests", |app| {
        let (passed, failed) = app.testing_ran();
        assert_eq!(failed, 0, "{:?}", app.shell_said());
        passed == count
    });
}

#[test]
fn a_new_terminal_program_stops_at_a_breakpoint_and_its_test_passes() {
    alone("new_projects::a_new_terminal_program_stops_at_a_breakpoint_and_its_test_passes", &["hidl"], |folder| {
        let mut window = start(folder, &[]);
        let project = made(&mut window, folder, "terminal");
        stops_with_f5(&mut window, &project.join("src/main.hor"), "println(greeting(name));");
        tests_pass(&mut window, 1);
        end(window);
    });
}

#[test]
fn the_test_of_a_new_library_passes() {
    alone("new_projects::the_test_of_a_new_library_passes", &["hidl"], |folder| {
        let mut window = start(folder, &[]);
        made(&mut window, folder, "library");
        tests_pass(&mut window, 1);
        end(window);
    });
}

/// It has nothing to start, so its test is what stops.
#[test]
fn the_test_of_a_new_library_stops_at_a_breakpoint() {
    alone("new_projects::the_test_of_a_new_library_stops_at_a_breakpoint", &["hidl"], |folder| {
        let mut window = start(folder, &[]);
        let project = made(&mut window, folder, "library");
        // Which tests there are is known then.
        tests_pass(&mut window, 1);
        let library = project.join("src/lib.hor");
        let line = window.text().lines().position(|line| line.contains("a + b")).expect("the sum") as u32;
        app(&mut window).tools.debug.toggle_breakpoint(&library, line);
        app(&mut window).dispatch(AppAction::OpenFile(project.join("tests/smoke.hor")));
        window.frame();
        app(&mut window).dispatch(AppAction::RunCommand("test.debug_context".to_owned()));
        wait(&mut window, "the stop", |app| {
            let debug = &app.tools.debug;
            debug.is_stopped() && debug.active_location().is_some_and(|at| at.line == line as usize)
        });
        keys(&mut window, "Shift+F5");
        end(window);
    });
}

#[test]
fn a_new_2d_game_stops_at_a_breakpoint_and_its_test_passes() {
    alone("new_projects::a_new_2d_game_stops_at_a_breakpoint_and_its_test_passes", &["hidl", "horizon-player"], |folder| {
        let mut window = start(folder, &[]);
        let project = made(&mut window, folder, "game_2d");
        assert!(app(&mut window).engine_active(), "the scene is in the Engine");
        stops_with_f5(&mut window, &project.join("scripts/PlayerController.hor"), "let walk = input.axis");
        tests_pass(&mut window, 1);
        end(window);
    });
}

/// F5 brings the Engine workspace, a breakpoint brings the code, and afterwards every tab still leads to its workspace.
#[test]
fn every_workspace_is_there_after_a_game_was_debugged_and_after_it_ran() {
    alone("new_projects::every_workspace_is_there_after_a_game_was_debugged_and_after_it_ran", &["hidl", "horizon-player"], |folder| {
        let mut window = start(folder, &[]);
        let project = made(&mut window, folder, "game_2d");
        stops_with_f5(&mut window, &project.join("scripts/PlayerController.hor"), "let walk = input.axis");
        crate::app::shell::ways_tests::goes_everywhere(&mut window);
        keys(&mut window, "Ctrl+F5");
        wait(&mut window, "the game", |app| app.engine_has_child());
        keys(&mut window, "Shift+F5");
        wait(&mut window, "the end of it", |app| !app.engine_has_child());
        crate::app::shell::ways_tests::goes_everywhere(&mut window);
        end(window);
    });
}

#[test]
fn a_new_3d_game_stops_at_a_breakpoint_and_its_tests_pass() {
    alone("new_projects::a_new_3d_game_stops_at_a_breakpoint_and_its_tests_pass", &["hidl", "horizon-player"], |folder| {
        let mut window = start(folder, &[]);
        let project = made(&mut window, folder, "game_3d");
        assert!(app(&mut window).engine_active(), "the scene is in the Engine");
        stops_with_f5(&mut window, &project.join("scripts/Coin.hor"), "me.transform.rotation.y += ");
        tests_pass(&mut window, 2);
        end(window);
    });
}

#[test]
fn the_finished_games_stop_at_a_breakpoint() {
    alone("new_projects::the_finished_games_stop_at_a_breakpoint", &["hidl", "horizon-player"], |folder| {
        let mut window = start(folder, &[]);
        for (one, script, text) in FINISHED {
            // Each in a folder of its own. The language server works in the one that is open, which can't be moved meanwhile.
            let project = made(&mut window, &folder.join(one), one);
            stops_with_f5(&mut window, &project.join(script), text);
        }
        end(window);
    });
}

/// The name is a text for people, and what has to be a word is made from it. From New Project to the first Play, and as a finished
/// game.
#[test]
fn a_game_has_any_name_that_somebody_gives_it() {
    alone("new_projects::a_game_has_any_name_that_somebody_gives_it", &["hidl", "horizon-player"], |folder| {
        let mut window = start(folder, &[]);
        for (name, word) in [("Ada's Yard", "AdasYard"), ("My First Game", "MyFirstGame"), ("Caf\u{e9} Solstice", "CafeSolstice"), ("\u{65e5}\u{672c}\u{306e}\u{5ead}", "MyProject")] {
            let project = named(&mut window, folder, "game_2d", name, word);
            let manifest = fs::read_to_string(project.join("project.hor")).expect("its project.hor");
            assert!(manifest.contains(&format!("name: \"{name}\",")) && manifest.contains(&format!("namespace: {word},")), "{manifest}");
            stops_with_f5(&mut window, &project.join("scripts/PlayerController.hor"), "let walk = input.axis");
            let options = Options { light: false, ..Options::for_project(&project) };
            let mut said = Vec::new();
            let report = publish(&options, &mut |event| if let Event::Log(line) = event { said.push(line) });
            let finished = report.unwrap_or_else(|why| panic!("{name}, {why}\n{}", said.join("\n"))).output;
            assert!(finished.exists() && finished.file_name().is_some_and(|file| file.to_string_lossy().starts_with(word)), "{}", finished.display());
        }
        end(window);
    });
}

/// What a window of a program shows once it has a frame.
fn frame_of(file: &Path) -> Option<[u32; 2]> {
    // It is there before all of it is written.
    let image = Image::decode(&fs::read(file).ok()?, Filter::Linear).ok()?;
    let _ = fs::remove_file(file);
    Some(image.size().to_array().map(|length| length as u32))
}

/// Makes a project of `one` with all that the window suggests, as most people do.
fn suggested(window: &mut Window, one: &str) -> PathBuf {
    app(window).new_project_open(Some(("hidl", one)));
    window.frame();
    let form = app(window).new_project_form().expect("the form");
    assert_eq!(form.chosen_type().map(|chosen| chosen.id.as_str()), Some(one), "it is offered");
    // Until it is known what is there, the form still says what it said of the folder before.
    wait(window, "a free folder", |app| {
        app.new_project_form().is_some_and(|form| form.place().says == "available" && !Path::new(&form.folder()).exists())
    });
    let project = PathBuf::from(app(window).new_project_form().expect("the form").folder());
    keys(window, "Enter");
    wait(window, "the project", |app| {
        let failed = app.new_project_form().and_then(|form| form.failure()).map(|(why, _)| why.to_owned());
        assert_eq!(failed, None);
        app.primary_root().is_some_and(|root| root == project)
    });
    wait(window, "its first file", |app| app.editor.active_path().is_some_and(|file| file.starts_with(&project)));
    // It keeps the keyboard until it is out of sight.
    wait(window, "the form to go", |app| !app.shell_command_context().modal_open);
    project
}

/// Where the new app keeps its tasks here. The home of a test has none of the folders that the system makes for a person.
const KEPT: (&str, &str) = ("HIDL_DATA_DIR", "kept");

/// Who sits before the window of the new app: writes a task down and closes the window.
const ADDS_A_TASK: &str = "press title\ntype Milk\npress add\nshot FRAME\nclose\n";

fn before_the_window(folder: &Path) {
    let steps = ADDS_A_TASK.replace("FRAME", &folder.join("frame.png").display().to_string());
    fs::write(folder.join("steps.txt"), steps).expect("the steps");
}

fn no_mistake(app: &HexApp) {
    assert!(!app.tools.debug.is_trapped(), "{:?}", app.tools.debug.trap_text());
}

/// F5 on the desktop app of 5.0 ended with "No window available".
#[test]
fn f5_opens_the_window_of_a_new_desktop_app_and_its_buttons_stop_at_a_breakpoint() {
    let test = "new_projects::f5_opens_the_window_of_a_new_desktop_app_and_its_buttons_stop_at_a_breakpoint";
    alone_with(test, &["hidl", "horizon-app"], &[("HORIZON_STEPS", "steps.txt"), KEPT], |folder| {
        before_the_window(folder);
        let mut window = start(folder, &[]);
        let project = named(&mut window, &folder.join("with spaces"), "desktop_app", "My Tasks", "MyTasks");
        let script = project.join("scripts/Main.hor");
        app(&mut window).dispatch(AppAction::OpenFile(script.clone()));
        window.frame();
        let line = window.text().lines().position(|line| line.contains("this.tasks.push(")).expect("the line") as u32;
        app(&mut window).tools.debug.toggle_breakpoint(&script, line);
        keys(&mut window, "F5");
        wait(&mut window, "the stop", |app| {
            no_mistake(app);
            app.tools.debug.is_stopped() && app.tools.debug.active_location().is_some_and(|at| at.line == line as usize)
        });
        keys(&mut window, "F5");
        wait(&mut window, "the end of it", |app| {
            no_mistake(app);
            !app.tools.debug.is_debugging()
        });
        assert_eq!(frame_of(&folder.join("frame.png")), Some([480, 560]));
        // Without the debugger it is the same window.
        keys(&mut window, "Ctrl+F5");
        let frame = folder.join("frame.png");
        wait(&mut window, "the window", |_| frame_of(&frame) == Some([480, 560]));
        tests_pass(&mut window, 1);
        end(window);
    });
}

/// Every type of HIDL as it is offered, with nothing changed about it: F5 shows a window with something in it, or runs the program
/// to its end.
#[test]
fn f5_starts_every_new_project_of_hidl_as_it_is_suggested() {
    let test = "new_projects::f5_starts_every_new_project_of_hidl_as_it_is_suggested";
    let files = [("HORIZON_STEPS", "steps.txt"), ("HORIZON_SCREENSHOT", "frame.png@1"), KEPT];
    alone_with(test, &["hidl", "horizon-app", "horizon-player"], &files, |folder| {
        before_the_window(folder);
        let mut window = start(folder, &[]);
        let frame = folder.join("frame.png");
        let mut offered = crate::new_project::table().shown();
        offered.keep_samples(crate::hidl_project::samples::is_installed);
        for one in offered.language("hidl").expect("HIDL").types.clone() {
            // A library has nothing to start, and an extension starts in Hex itself.
            if matches!(one.id.as_str(), "library" | "extension") {
                continue;
            }
            let project = suggested(&mut window, &one.id);
            if one.id == "server" {
                let entry = project.join("src/main.hor");
                let source = fs::read_to_string(&entry).expect("the server entry point");
                fs::write(&entry, source.replace("127.0.0.1:8080", "127.0.0.1:0")).expect("use an available loopback port");
                window.frame();
            }
            keys(&mut window, "F5");
            // These two have no window.
            let prints = match one.id.as_str() {
                "terminal" => Some("Hello"),
                "server" => Some("Listening on http://127.0.0.1:"),
                _ => None,
            };
            if let Some(prints) = prints {
                wait(&mut window, &format!("what {} prints", one.id), |app| {
                    no_mistake(app);
                    app.tools.debug.console().text().contains(prints)
                });
            } else {
                let mut size = None;
                wait(&mut window, &format!("the window of {}", one.id), |app| {
                    no_mistake(app);
                    size = frame_of(&frame);
                    size.is_some()
                });
                assert!(size.is_some_and(|size| size[0] > 100 && size[1] > 100), "{}, {size:?}", one.id);
            }
            // A program that has printed its lines stands at its last step, so that its values can still be looked at.
            if app(&mut window).engine_has_child() || app(&mut window).tools.debug.is_debugging() {
                keys(&mut window, "Shift+F5");
            }
            wait(&mut window, &format!("the end of {}", one.id), |app| {
                no_mistake(app);
                !app.engine_has_child() && !app.tools.debug.is_debugging()
            });
        }
        end(window);
    });
}
