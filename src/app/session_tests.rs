//! Whole sessions of Hex: started like from a command line, used with the keys, ended and started
//! again. Each runs in a process of its own with its own settings, with `hidl` and the player of
//! games beside it as in an installed Hex.
//!
//! They need both programs, best as release builds in one folder that `HEX_TEST_PROGRAMS` names:
//! `cargo build --release -p hidl-cli` in `hidl/rust` and
//! `cargo build --release -p horizon --features nanite --bin horizon-player` in `horizon/rust`.
//! Without that variable they are looked for in the target folder of this build.

use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Once};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use horizon::GameEngine;
use horizon::ui::lists::TabStripView;
use horizon_core::Vec2;
use horizon_input::{InputEvent, Key, MouseButton, Phase};
use horizon_text::TextPosition;
use horizon_ui::commands::{KeyStroke, parse_chord};
use horizon_ui::panels::StatusBar;

use crate::HexApp;
use crate::app::args::parse_args;
use crate::app::pointer_tests::{move_to, place, pointer};
use crate::app::shortcut_tests::{app, press};
use crate::app::typing_tests::Window;
use crate::bridge::{AppAction, BottomTab, SidebarView};
use crate::tools::output::OutputChannelId;

mod agents;
mod designs;
mod network;
mod new_projects;
mod no_ai;
mod programs;
mod rights;
mod scripts;
mod stacks;
mod subagents;
mod two_windows;

const SANDBOX: &str = "HEX_TEST_SESSION";
/// Where the browser of a test writes the address it was started with.
const OPENED: &str = "opened.txt";
const TEXT: &str = "fn main() {\n    one();\n    two();\n}\n";
/// Only for what never happens. A game is there within a few seconds. It is less than what nextest gives a test, which would end it
/// before it could say what it waited for. A machine without a graphics card of its own makes the pipelines of a 3D game for longer
/// than that, so `packaging/tests.sh` has four times as much for both.
const LONG: Duration = Duration::from_secs(if option_env!("HEX_TEST_SLOW").is_some() { 180 } else { 45 });

/// Runs `body` in a process of its own, with a folder that is its whole world.
fn alone(test: &str, programs: &[&str], body: fn(&Path)) {
    alone_with(test, programs, &[], body);
}

/// The same with variables for the programs that it starts, each of which names a file in that folder.
fn alone_with(test: &str, programs: &[&str], files: &[(&str, &str)], body: fn(&Path)) {
    if let Some(folder) = std::env::var_os(SANDBOX) {
        return body(Path::new(&folder));
    }
    static OLD: Once = Once::new();
    OLD.call_once(clear_old_runs);
    let folder = std::env::temp_dir().join(format!("hex-session-{}-{}", test.replace("::", "-"), std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(folder.join("bin")).expect("a temporary folder");
    // The way the system gives it, not through a link.
    let folder = folder.canonicalize().expect("the folder");
    // Windows writes it in a long form that Hex can not keep with forward slashes, and nobody types it.
    let folder = match folder.to_str().and_then(|text| text.strip_prefix(r"\\?\")) {
        Some(short) => PathBuf::from(short),
        None => folder,
    };
    let own = std::env::current_exe().expect("this program");
    let exe = folder.join("bin").join(own.file_name().expect("a name"));
    take_along(&own, &exe);
    for program in programs {
        let name = format!("{program}{}", std::env::consts::EXE_SUFFIX);
        let program = built(program);
        take_along(&program, &folder.join("bin").join(name));
        // Without the compiler for its shaders beside it, the player of a 3D game takes a slower one.
        let compiler = program.with_file_name("dxcompiler.dll");
        if compiler.is_file() && !folder.join("bin/dxcompiler.dll").exists() {
            take_along(&compiler, &folder.join("bin/dxcompiler.dll"));
        }
    }
    let home = folder.join("home");
    // Without this folder Edge waits forever, and programs in the terminal have no place for temporary files.
    fs::create_dir_all(home.join("AppData/Local/Temp")).expect("a home");
    // What the engine compiles and cooks once is kept by what it was made from. In a new home every 3D game would begin with
    // nothing, which takes it 50 of the 69 seconds to its first frame on a busy computer.
    let kept = std::env::temp_dir().join("hex-tests-kept");
    let kept = [("HORIZON_SHADERS", "shaders"), ("HORIZON_COOK_CACHE", "cooked")]
        .map(|(name, folder)| (name, std::env::var_os(name).unwrap_or_else(|| kept.join(folder).into_os_string())));
    let homes = ["HOME", "USERPROFILE", "LOCALAPPDATA", "APPDATA"].map(|name| (name, &home));
    let status = horizon_tooling::process::hidden(&exe)
        .args(["--exact", &format!("app::session_tests::{test}")])
        // Whoever starts a test that is ignored wants it to run. Its process would leave it out and end well.
        .args(["--nocapture", "--test-threads=1", "--include-ignored"])
        .env(SANDBOX, &folder)
        .env("HEX_RUST_DATA_DIR", folder.join("data"))
        .env("HEX_NO_SINGLE_INSTANCE", "1")
        .env("HORIZON_WINDOW", "background")
        .env_remove("HORIZON_PLAYER")
        // No test opens the browser of who runs it.
        .env("BROWSER", std::env::var_os("HEX_TEST_BROWSER").map_or_else(|| stand_in_browser(&folder), PathBuf::from))
        .env("HEX_TEST_OPENED", folder.join(OPENED))
        .envs(homes)
        .envs(kept)
        .envs(files.iter().map(|(name, file)| (name, folder.join(file))))
        .status()
        .expect("a process of its own");
    if !status.success() {
        // What it wrote is there to be read. Its programs are those of the build and take 350 MB each time.
        for program in fs::read_dir(folder.join("bin")).into_iter().flatten().flatten() {
            let _ = fs::remove_file(program.path());
        }
        panic!("{test} failed in {}", folder.display());
    }
    let _ = fs::remove_dir_all(&folder);
}

/// Takes away what runs left in the folder for temporary files that failed or were stopped more than a day ago. A program
/// that is ended from outside can't do it itself.
fn clear_old_runs() {
    const DAY: Duration = Duration::from_secs(24 * 60 * 60);
    for entry in fs::read_dir(std::env::temp_dir()).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let ours = name.to_str().is_some_and(|name| ["hex-session-", "hex-test-data-"].iter().any(|start| name.starts_with(start)));
        let age = entry.metadata().and_then(|about| about.modified()).ok().and_then(|at| at.elapsed().ok());
        if ours && age.is_some_and(|age| age > DAY) {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

fn take_along(from: &Path, to: &Path) {
    if fs::hard_link(from, to).is_err() {
        fs::copy(from, to).expect("a copy");
    }
}

/// The folder with a finished `hidl` and `horizon-player` for the tests, so that nobody has to build them for it. Release builds are the quicker ones.
const PROGRAMS: &str = "HEX_TEST_PROGRAMS";

/// `hidl` or `horizon-player`, out of the folder that [`PROGRAMS`] names. Without one it is the program that stands beside this
/// one, in its target folder or in that of a repository beside this.
#[track_caller]
pub(crate) fn built(program: &str) -> PathBuf {
    let name = format!("{program}{}", std::env::consts::EXE_SUFFIX);
    match std::env::var_os(PROGRAMS) {
        Some(folder) => {
            let path = PathBuf::from(folder).join(name);
            assert!(path.is_file(), "{PROGRAMS} names a folder without {}", path.display());
            path
        }
        None => beside(&name).unwrap_or_else(|| panic!("{name} is not built, and {PROGRAMS} names no folder with it")),
    }
}

fn beside(name: &str) -> Option<PathBuf> {
    let own = std::env::current_exe().expect("this program");
    let beside = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let targets = ["hidl/rust/target", "horizon/rust/target"].map(|path| beside.join(path));
    // The programs stand in the target folder also when cargo keeps what lies between in a build folder.
    let target = std::env::var_os("CARGO_TARGET_DIR").map(|folder| PathBuf::from(folder).join(if cfg!(debug_assertions) { "debug" } else { "release" }));
    let folders = target.as_deref().into_iter().chain(own.ancestors().skip(1).take(6));
    folders
        .flat_map(|folder| {
            let profile = folder.file_name();
            let others = targets.iter().filter_map(move |t| Some(t.join(profile?)));
            std::iter::once(folder.to_path_buf()).chain(others)
        })
        .map(|folder| folder.join(name))
        .find(|path| path.is_file())
}

/// Hex as `hex-ide <args>` starts it, on the screen and with the keyboard.
fn start(folder: &Path, args: &[&str]) -> Window {
    let args = args.iter().map(|arg| (*arg).to_owned());
    let options = parse_args(args, folder).expect("arguments");
    let mut window = Window(GameEngine::new(Default::default()));
    window.0.resize([1440, 900], 1.0);
    window.0.set_scene(HexApp::new(options));
    window.0.push_input(InputEvent::Focus(true));
    window.frame();
    window
}

/// Closes the window like the button in its corner.
fn end(mut window: Window) {
    assert!(window.0.close_requested(), "Hex does not close");
}

fn keys(window: &mut Window, keys: &str) {
    press(window, parse_chord(keys).expect("keys").first);
}

/// Goes on frame by frame until `done`.
fn wait(window: &mut Window, what: &str, mut done: impl FnMut(&mut HexApp) -> bool) {
    let until = Instant::now() + LONG;
    while !done(app(window)) {
        let said = app(window).shell_said() + "\nGAME " + &said_by_the_game(app(window));
        let chat = app(window).agentic_state.fleet.chats.last();
        let chat: Vec<_> = chat.iter().flat_map(|chat| &chat.messages).map(|message| message.text.as_str()).collect();
        assert!(Instant::now() < until, "waited for {what}; Hex says {said}\nCHAT {}", chat.join("\n"));
        window.frame();
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn caret(window: &mut Window) -> TextPosition {
    app(window)
        .with_editor(|ed| ed.active_tab().map(|tab| tab.caret()))
        .expect("a tab")
}

fn project(folder: &Path) -> PathBuf {
    let project = folder.join("project");
    fs::create_dir_all(&project).expect("a folder");
    fs::write(project.join("main.rs"), TEXT).expect("a file");
    fs::write(project.join("other.rs"), TEXT).expect("a file");
    project
}

#[test]
fn a_file_of_the_command_line_takes_what_is_typed_at_once() {
    alone(
        "a_file_of_the_command_line_takes_what_is_typed_at_once",
        &[],
        |folder| {
            let project = project(folder);
            let place = format!("{}:2:5", project.join("main.rs").display());
            let project = project.display().to_string();
            // The very first start of all, then ones with a session of before.
            let starts: [&[&str]; 4] = [
                &["--goto", &place],
                &["--goto", &place, "--fresh"],
                &[&project, "--goto", &place],
                &["--goto", &place],
            ];
            for args in starts {
                let mut window = start(folder, args);
                assert_eq!(caret(&mut window), TextPosition::new(1, 4), "{args:?}");
                // Not a click and not a moment to wait.
                window.types("zero");
                assert_eq!(
                    window.text(),
                    TEXT.replace("one", "zeroone"),
                    "{args:?} typed at once"
                );
                for _ in 0..90 {
                    window.frame();
                }
                window.types("0");
                assert_eq!(
                    window.text(),
                    TEXT.replace("one", "zero0one"),
                    "{args:?} typed later"
                );
                assert!(!app(&mut window).confirm_and_shutdown());
                app(&mut window).answer("Don't Save");
                end(window);
            }
        },
    );
}

#[test]
fn work_goes_on_where_it_was_left() {
    alone("work_goes_on_where_it_was_left", &[], |folder| {
        let project = project(folder);
        let file = project.join("main.rs");
        let mut window = start(folder, &[&project.display().to_string()]);
        app(&mut window).dispatch(AppAction::OpenFile(project.join("other.rs")));
        app(&mut window).dispatch(AppAction::OpenFileAt {
            path: file.clone(),
            line: 1,
            column: 10,
        });
        window.frame();
        window.types("a");
        keys(&mut window, "Ctrl+S");
        wait(&mut window, "the save", |app| !app.editor.is_writing());
        assert_eq!(
            fs::read_to_string(&file).expect("the file"),
            TEXT.replace("one();", "one();a")
        );
        end(window);

        // Three times over, so that what the restart itself does cannot add up unseen.
        let mut expected = "one();a".to_owned();
        for letter in ["b", "c", "d"] {
            let mut window = start(folder, &[]);
            let shown = app(&mut window).with_editor(|ed| {
                let names = ed.tabs().iter().map(|tab| tab.name().to_owned());
                (
                    names.collect::<Vec<_>>(),
                    ed.active_path().map(Path::to_path_buf),
                )
            });
            app(&mut window).mount_active_editor();
            assert_eq!(shown.0, ["other.rs", "main.rs"]);
            assert_eq!(shown.1.as_deref(), Some(file.as_path()));
            // The file is shown twice from the first restart to the end of the second.
            let split = app(&mut window).editor.is_split();
            assert_eq!(split, letter == "c", "before {letter}");
            assert_eq!(app(&mut window).editor.is_twin(), split);
            if letter != "d" {
                app(&mut window).dispatch(AppAction::RunCommand("editor.split".to_owned()));
                window.frame();
                window.frame();
            }
            window.types(letter);
            expected.push_str(letter);
            assert_eq!(window.text(), TEXT.replace("one();", &expected));
            keys(&mut window, "Ctrl+S");
            wait(&mut window, "the save", |app| !app.editor.is_writing());
            assert_eq!(
                fs::read_to_string(&file).expect("the file"),
                TEXT.replace("one();", &expected)
            );
            end(window);
        }
        assert_eq!(
            fs::read_to_string(project.join("other.rs")).expect("the file"),
            TEXT,
            "the file that nobody touched"
        );
    });
}

#[test]
fn a_game_comes_back_in_the_engine_and_another_takes_its_place() {
    alone("a_game_comes_back_in_the_engine_and_another_takes_its_place", &[], |folder| {
        let first = project(folder);
        let second = folder.join("second");
        fs::create_dir_all(&second).expect("a folder");
        fs::write(second.join("main.rs"), TEXT).expect("a file");
        let mut window = start(folder, &[&first.display().to_string()]);
        app(&mut window).dispatch(AppAction::OpenFile(first.join("main.rs")));
        app(&mut window).dispatch(AppAction::ShowBottomTab(BottomTab::Problems));
        app(&mut window).dispatch(AppAction::RunCommand("shell.mode.engine".to_owned()));
        wait(&mut window, "the Engine", |app| app.engine_active());
        end(window);

        let mut window = start(folder, &[]);
        wait(&mut window, "the Engine as it was left", |app| app.engine_active());
        app(&mut window).engine_leave();
        window.frame();
        // The strip marks the tab whose content is shown.
        let marked = |app: &mut HexApp| {
            let strip = app.bottom_tabs.expect("mounted");
            app.with_bottom_ui(|ui| ui.get::<TabStripView>(strip).and_then(|view| view.strip.active())).flatten()
        };
        assert_eq!(app(&mut window).bottom_tab, BottomTab::Problems);
        let problems = BottomTab::ALL.iter().position(|tab| *tab == BottomTab::Problems);
        assert_eq!(marked(app(&mut window)), problems);

        // The files of a project go with it, and what isn't saved stays.
        app(&mut window).dispatch(AppAction::OpenFile(first.join("other.rs")));
        window.frame();
        window.types("x");
        app(&mut window).dispatch(AppAction::OpenFolder(second.clone()));
        window.frame();
        app(&mut window).dispatch(AppAction::OpenFile(second.join("main.rs")));
        window.frame();
        let open = app(&mut window).with_editor(|editor| {
            editor.tabs().iter().filter_map(|tab| tab.path().map(Path::to_path_buf)).collect::<Vec<_>>()
        });
        assert_eq!(open, [first.join("other.rs"), second.join("main.rs")]);
        app(&mut window).dispatch(AppAction::SaveAll);
        wait(&mut window, "the save", |app| !app.editor.is_writing());
        end(window);
    });
}

fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("a folder");
    for entry in fs::read_dir(from).expect("the sample").flatten() {
        let to = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy(&entry.path(), &to);
        } else {
            fs::copy(entry.path(), to).expect("a copy");
        }
    }
}

/// How much there is in a folder, or in a file.
fn size(path: &Path) -> u64 {
    match fs::read_dir(path) {
        Ok(entries) => entries.flatten().map(|entry| size(&entry.path())).sum(),
        Err(_) => fs::metadata(path).map_or(0, |data| data.len()),
    }
}

/// Writes a line into a script of the running game and saves it. The game has to run that line.
fn save_into(window: &mut Window, script: &Path) {
    app(window).engine_leave();
    app(window).dispatch(AppAction::OpenFile(script.to_owned()));
    window.frame();
    let at = "on fixed_tick(dt) {";
    let line = window.text().lines().position(|line| line.contains(at));
    let line = line.expect("the script runs in every step");
    app(window).with_mounted_editor(|code| {
        code.document_mut()
            .move_to(TextPosition::new(line, 1000), false);
        code.insert_text("\n println(\"as it was saved\");");
    });
    assert!(!said_by_the_game(app(window)).contains("as it was saved"));
    keys(window, "Ctrl+S");
    wait(window, "the game to run the saved script", |app| {
        let said = said_by_the_game(app);
        assert!(app.engine_has_child(), "the game ended: {said}");
        said_by_the_game(app).contains("as it was saved")
    });
}

fn said_by_the_game(app: &HexApp) -> String {
    let tasks = app.tools.output.channel(&OutputChannelId::Tasks);
    tasks.map(|tasks| tasks.joined_text()).unwrap_or_default()
}

#[test]
fn a_game_is_opened_played_stopped_and_published() {
    alone(
        "a_game_is_opened_played_stopped_and_published",
        &["hidl", "horizon-player"],
        |folder| {
            let sample = Path::new(env!("CARGO_MANIFEST_DIR")).join("samples/super_solstice");
            let project = folder.join("game");
            copy(&sample, &project);
            let scene = project.join("scenes/Level1.scene.hor");
            let mut window = start(folder, &[&project.display().to_string()]);
            app(&mut window).dispatch(AppAction::OpenFile(scene.clone()));
            window.frame();
            app(&mut window).engine_enter();
            window.frame();
            assert!(app(&mut window).engine_active());

            // Twice, for what is left of a game that was stopped.
            for round in 0..2 {
                keys(&mut window, "F5");
                let said = app(&mut window).shell_said();
                assert!(app(&mut window).engine_has_child(), "{said}");
                wait(&mut window, "the game to answer", |app| {
                    assert!(app.engine_has_child(), "the game ended in round {round}");
                    app.engine_is_connected()
                });
                for _ in 0..60 {
                    window.frame();
                    std::thread::sleep(Duration::from_millis(10));
                }
                if round == 0 {
                    save_into(&mut window, &project.join("scripts/HeroController.hor"));
                }
                app(&mut window).dispatch(AppAction::RunCommand("engine.stop".to_owned()));
                window.frame();
                assert!(!app(&mut window).engine_has_child(), "it still runs");
            }
            let same = fs::read(sample.join("scenes/Level1.scene.hor")).expect("the scene");
            assert_eq!(
                fs::read(&scene).expect("the scene"),
                same,
                "playing changes nothing"
            );

            app(&mut window).dispatch(AppAction::RunCommand("engine.publish_game".to_owned()));
            window.frame();
            window.frame();
            press(&mut window, KeyStroke::new(Key::Enter, false, false, false));
            // Done is what is there with all the pictures and has not grown for two seconds.
            let least = size(&project.join("assets"));
            let dist = project.join("dist");
            let (mut most, mut since) = (0, Instant::now());
            wait(&mut window, "the game to be published", |_| {
                let now = size(&dist);
                if now != most {
                    (most, since) = (now, Instant::now());
                }
                most > least && since.elapsed() > Duration::from_secs(2)
            });
            let mut made = fs::read_dir(&dist).expect("the output").flatten();
            let name = made.next().expect("a game").file_name();
            // A name of two words gives the files the namespace of the project, as New Project does.
            assert!(
                name.to_string_lossy().starts_with("SuperSolstice"),
                "{name:?}"
            );
            end(window);
        },
    );
}

/// Publishes a game for the browser and plays it there, with the buttons of the dialog. The page and the browser are small
/// stand-ins. `HEX_TEST_PAGE=<folder of horizon-page>` and `HEX_TEST_BROWSER=<program>` name real ones. Hex stays open
/// and serves the game until the program has written the address into the file that `HEX_TEST_OPENED` names.
#[test]
fn a_game_is_published_for_the_browser_and_played_there() {
    alone(
        "a_game_is_published_for_the_browser_and_played_there",
        &["hidl"],
        |folder| {
            let sample = Path::new(env!("CARGO_MANIFEST_DIR")).join("samples/super_solstice");
            let project = folder.join("game");
            copy(&sample, &project);
            let page = folder.join("bin/targets/web");
            match std::env::var_os("HEX_TEST_PAGE") {
                Some(real) => copy(Path::new(&real), &page),
                None => {
                    fs::create_dir_all(&page).expect("a folder");
                    for (file, text) in [("game.html", "<title>Horizon Game</title>"), ("horizon-page.js", "js"), ("horizon-page_bg.wasm", "wasm")] {
                        fs::write(page.join(file), text).expect("a file of the page");
                    }
                }
            }
            let mut window = start(folder, &[&project.display().to_string()]);
            app(&mut window).engine_enter();
            window.frame();
            app(&mut window).dispatch(AppAction::RunCommand("engine.publish_game".to_owned()));
            // The window moves while it opens, and a click would go beside the row.
            let mut before = None;
            wait(&mut window, "the choice of the browser", |app| {
                let now = app.publish_button("browser");
                now.is_some() && std::mem::replace(&mut before, now) == now
            });
            let web = before.expect("the browser");
            window.click(web.x, web.y);
            wait(&mut window, "the browser to be chosen", |app| app.publish_how_far().starts_with("browser"));
            press(&mut window, KeyStroke::new(Key::Enter, false, false, false));
            let mut far = String::new();
            wait(&mut window, "the button that plays", |app| {
                let now = app.publish_how_far();
                if now != far {
                    eprintln!("published: {now}");
                    far = now;
                }
                app.publish_button("play").is_some()
            });
            assert!(project.join("dist/SuperSolstice-web/index.html").is_file());
            let play = app(&mut window).publish_button("play").expect("the button");
            window.click(play.x, play.y);
            wait(&mut window, "the browser to be started", |_| {
                let opened = fs::read_to_string(folder.join(OPENED));
                opened.is_ok_and(|said| said.contains("http://127.0.0.1:") && said.ends_with('\n'))
            });
            end(window);
        },
    );
}

/// A program that only writes down the address it is to open.
fn stand_in_browser(folder: &Path) -> PathBuf {
    let opened = folder.join(OPENED);
    let opened = opened.display();
    if cfg!(windows) {
        let program = folder.join("browser.cmd");
        fs::write(&program, format!("@echo %1> \"{opened}\"\r\n")).expect("a program");
        return program;
    }
    let program = folder.join("browser");
    fs::write(&program, format!("#!/bin/sh\necho \"$1\" > \"{opened}\"\n")).expect("a program");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).expect("a program that runs");
    }
    program
}

#[test]
fn a_script_has_the_colours_of_its_server_in_a_folder_nobody_trusted() {
    alone(
        "a_script_has_the_colours_of_its_server_in_a_folder_nobody_trusted",
        &["hidl"],
        |folder| {
            let sample = Path::new(env!("CARGO_MANIFEST_DIR")).join("samples/super_solstice");
            let project = folder.join("game");
            copy(&sample, &project);
            let mut window = start(folder, &[&project.display().to_string()]);
            assert!(!app(&mut window).tools.policy.trusts(&project));
            let script = project.join("scripts/HeroController.hor");
            app(&mut window).dispatch(AppAction::OpenFile(script));
            wait(&mut window, "the colours", |app| {
                let coloured = |code: &mut horizon::ui::editor::CodeEditor| {
                    !code.services().semantic_tokens().is_empty()
                };
                app.with_mounted_editor(coloured).unwrap_or(false)
            });
            end(window);
        },
    );
}

#[test]
fn half_a_word_is_not_called_wrong_while_it_is_written() {
    alone(
        "half_a_word_is_not_called_wrong_while_it_is_written",
        &["hidl"],
        |folder| {
            let sample = Path::new(env!("CARGO_MANIFEST_DIR")).join("samples/super_solstice");
            let project = folder.join("game");
            copy(&sample, &project);
            let script = project.join("scripts/Chain.hor");
            let text = "func lowest(): int => 1;\nfunc middle(): int {\n    return lowest();\n}\n";
            std::fs::write(&script, text).expect("a script");
            let mut window = start(folder, &[&project.display().to_string()]);
            app(&mut window).dispatch(AppAction::OpenFile(script.clone()));
            wait(&mut window, "the colours", |app| {
                let coloured = |code: &mut horizon::ui::editor::CodeEditor| {
                    !code.services().semantic_tokens().is_empty()
                };
                app.with_mounted_editor(coloured).unwrap_or(false)
            });
            let wrong = |app: &mut HexApp| app.with_editor(|ed| ed.shared_diagnostics().len());
            assert_eq!(wrong(app(&mut window)), 0);
            let there = app(&mut window).with_mounted_editor(|code| {
                let at = TextPosition::new(2, "    return ".len());
                code.document_mut().move_to(at, false);
            });
            there.expect("the script is in front");
            // Every letter is checked before the next one, and most of what is there is wrong. Hex says so once nothing was typed for a
            // moment. The clock of Hex stands still here and only goes on by what the test says, however long a check takes.
            let mut now = app(&mut window).now_ms();
            let mut found = 0;
            for letter in "lowest(); let that = lowest() + lowes".chars() {
                now += crate::tools::lsp::NEW_PROBLEM_MS - 1;
                app(&mut window).test_clock = Some(now);
                assert_eq!(wrong(app(&mut window)), 0, "before the letter {letter}");
                window.0.push_input(InputEvent::Text(letter.to_string()));
                window.frame();
                // What is typed is formatted by the server as well, and that changes the text once more.
                wait(&mut window, "the check of a letter", |app| {
                    app.tools.lsp.flush_document(&script);
                    !app.tools.lsp.being_checked(&script)
                });
                found += usize::from(!app(&mut window).tools.all_diagnostics().is_empty());
                assert_eq!(wrong(app(&mut window)), 0, "after the letter {letter}");
            }
            assert!(found > 5, "the server found something wrong after {found} letters, so this proves nothing");
            app(&mut window).test_clock = Some(now + crate::tools::lsp::NEW_PROBLEM_MS - 1);
            window.frame();
            assert_eq!(wrong(app(&mut window)), 0, "a moment too early");
            app(&mut window).test_clock = Some(now + crate::tools::lsp::NEW_PROBLEM_MS);
            window.frame();
            assert!(wrong(app(&mut window)) > 0, "nothing was typed for long enough");
            app(&mut window).test_clock = None;
            for _ in 0..40 {
                app(&mut window).with_editor(|ed| ed.undo());
            }
            wait(&mut window, "nothing wrong", |app| wrong(app) == 0);
            end(window);
        },
    );
}

/// The script of the wizard's 3D game knows about a prefab that another program writes, wrong and right again.
#[test]
fn a_script_is_told_when_its_prefab_is_right_again() {
    alone(
        "a_script_is_told_when_its_prefab_is_right_again",
        &["hidl"],
        |folder| {
            use crate::hidl_project::{ProjectTemplate, TypingMode, scaffold_project};
            let made = scaffold_project(ProjectTemplate::Scene3d, &folder.join("yard"), "yard", "Yard", TypingMode::Checked);
            let (project, _) = made.expect("a project");
            let prefab = project.join("prefabs/coin.prefab.hor");
            let right = std::fs::read_to_string(&prefab).expect("the prefab");
            let mut window = start(folder, &[&project.display().to_string()]);
            app(&mut window).dispatch(AppAction::OpenFile(project.join("scripts/Coin.hor")));
            let wrong = |app: &mut HexApp| app.with_editor(|ed| ed.shared_diagnostics().len());
            wait(&mut window, "the colours", |app| {
                let coloured = |code: &mut horizon::ui::editor::CodeEditor| {
                    !code.services().semantic_tokens().is_empty()
                };
                app.with_mounted_editor(coloured).unwrap_or(false)
            });
            assert_eq!(wrong(app(&mut window)), 0);
            for _ in 0..2 {
                std::fs::write(&prefab, right.replace("    Coin coin {},\n", "")).expect("written");
                wait(&mut window, "that it is not attached", |app| wrong(app) > 0);
                std::fs::write(&prefab, &right).expect("written");
                wait(&mut window, "that it is attached", |app| wrong(app) == 0);
            }
            end(window);
        },
    );
}

#[test]
fn the_parameters_of_a_call_follow_the_caret_and_go_with_its_end() {
    alone(
        "the_parameters_of_a_call_follow_the_caret_and_go_with_its_end",
        &["hidl"],
        |folder| {
            let sample = Path::new(env!("CARGO_MANIFEST_DIR")).join("samples/super_solstice");
            let project = folder.join("game");
            copy(&sample, &project);
            let script = project.join("scripts/Chain.hor");
            std::fs::write(&script, "func low(): int {\n    let a = \n}\n").expect("a script");
            let mut window = start(folder, &[&project.display().to_string()]);
            app(&mut window).dispatch(AppAction::OpenFile(script));
            window.frame();
            app(&mut window).with_mounted_editor(|code| {
                code.document_mut().move_to(TextPosition::new(1, 12), false);
            });
            let marked = |app: &mut HexApp| {
                let marked = |code: &mut horizon::ui::editor::CodeEditor| {
                    let help = code.services().signature_help();
                    help.map(|help| help.parameters.first().cloned().unwrap_or_default())
                };
                app.with_mounted_editor(marked).flatten()
            };
            let server = |app: &mut HexApp| !app.tools.lsp.running_servers().is_empty();
            wait(&mut window, "the server", server);
            // A bracket is closed as it is written, and written over at the end.
            for letter in "clamp(1,2,3".chars() {
                window.0.push_input(InputEvent::Text(letter.to_string()));
                window.frame();
            }
            wait(&mut window, "the third", |app| {
                marked(app).is_some_and(|it| it.starts_with("hi"))
            });
            keys(&mut window, "Left");
            keys(&mut window, "Left");
            wait(&mut window, "the second", |app| {
                marked(app).is_some_and(|it| it.starts_with("lo"))
            });
            keys(&mut window, "End");
            wait(&mut window, "no call", |app| marked(app).is_none());
            keys(&mut window, "Left");
            window.0.push_input(InputEvent::Text(",".to_owned()));
            wait(&mut window, "a call", |app| marked(app).is_some());
            window.0.push_input(InputEvent::Text(")".to_owned()));
            window.0.push_input(InputEvent::Text(";".to_owned()));
            wait(&mut window, "the end of the call", |app| {
                marked(app).is_none()
            });
            app(&mut window).dispatch(AppAction::SaveActive);
            end(window);
        },
    );
}

#[test]
fn the_callers_of_a_function_open_row_by_row() {
    alone(
        "the_callers_of_a_function_open_row_by_row",
        &["hidl"],
        |folder| {
            let sample = Path::new(env!("CARGO_MANIFEST_DIR")).join("samples/super_solstice");
            let project = folder.join("game");
            copy(&sample, &project);
            let script = project.join("scripts/Chain.hor");
            let text = "func lowest(): int => 1;
func middle(): int {
    let one = lowest();
    return one + lowest();
}
func highest(): int => middle();
";
            std::fs::write(&script, text).expect("a script");
            let mut window = start(folder, &[&project.display().to_string()]);
            app(&mut window).dispatch(AppAction::OpenFile(script.clone()));
            window.frame();
            app(&mut window).with_mounted_editor(|code| {
                code.document_mut().move_to(TextPosition::new(0, 7), false);
            });
            // The names and the places in the list of the peek.
            let room = |app: &mut HexApp| {
                let listed = |code: &mut horizon::ui::editor::CodeEditor| {
                    let parts = code.room_content::<horizon::ui::editor::PeekView>()?.parts();
                    let places = parts.iter().flat_map(|part| &part.places);
                    Some(places.map(|place| format!("{}, {}", place.code, place.says)).collect::<Vec<_>>())
                };
                app.with_mounted_editor(listed).flatten().unwrap_or_default()
            };
            keys(&mut window, "Alt+Shift+H");
            wait(&mut window, "the callers", |app| !room(app).is_empty());
            let first = ["middle, line 3", "return one + lowest();, line 4"];
            assert_eq!(room(app(&mut window)), first);

            // Right opens the function and Left closes it. Its second call stands below it, and is no function of its own.
            keys(&mut window, "Right");
            wait(&mut window, "what calls middle", |app| {
                room(app).len() == 3
            });
            let opened = room(app(&mut window));
            assert_eq!(opened[2], "highest, line 6");
            keys(&mut window, "Left");
            window.frame();
            assert_eq!(room(app(&mut window)), first);

            keys(&mut window, "Down");
            window.frame();
            keys(&mut window, "Enter");
            wait(&mut window, "the second call of lowest", |app| {
                let at = app.with_editor(|ed| ed.active_tab().map(|tab| tab.caret()));
                at == Some(TextPosition::new(3, 17))
            });
            assert!(room(app(&mut window)).is_empty(), "the list is closed");
            end(window);
        },
    );
}

/// The game goes to another scene than the open one. Stopped there, it saves, and the next time it goes on from that.
#[test]
fn a_played_game_changes_its_scene_and_goes_on_from_its_save() {
    alone(
        "a_played_game_changes_its_scene_and_goes_on_from_its_save",
        &["hidl", "horizon-player"],
        |folder| {
            let project = folder.join("game");
            let put = |path: &str, text: &str| {
                let path = project.join(path);
                fs::create_dir_all(path.parent().expect("a folder")).expect("a folder");
                fs::write(path, text).expect("a file");
            };
            let menu = "scene 2d\nentity Menu {\n    Camera2D view {},\n    Menu menu {},\n}\n";
            put(
                "project.hor",
                "project {\n    name: \"Rooms\",\n    namespace: Rooms,\n    version: 0.1.0,\n    typing: checked,\n    \
                 entry_scene: \"scenes/menu.scene.hor\",\n}\n",
            );
            put("scenes/menu.scene.hor", menu);
            put("scenes/cave.scene.hor", &menu.replace("Menu menu", "Cave cave"));
            put(
                "scripts/Game.hor",
                "namespace Rooms;\n\nvar stopped: int = load(\"stopped\") ?? 0;\n\n\
                 behaviour Menu {\n    on ready {\n        println($\"the menu, stopped {stopped} times\");\n        \
                 change_scene(scenes.cave, fade: 0s);\n    }\n    on destroy {\n        println(\"left\");\n    }\n}\n\n\
                 behaviour Cave {\n    on ready { println($\"the cave, stopped {stopped} times\"); }\n    \
                 on quit {\n        save(\"stopped\", stopped + 1);\n    }\n}\n",
            );
            let scene = project.join("scenes/menu.scene.hor");
            let mut window = start(folder, &[&project.display().to_string()]);
            app(&mut window).dispatch(AppAction::OpenFile(scene.clone()));
            window.frame();
            app(&mut window).engine_enter();
            window.frame();
            for round in 0..2 {
                keys(&mut window, "F5");
                let said = app(&mut window).shell_said();
                assert!(app(&mut window).engine_has_child(), "{said}");
                wait(&mut window, "the cave", |app| {
                    said_by_the_game(app).contains(&format!("the cave, stopped {round} times"))
                });
                app(&mut window).dispatch(AppAction::RunCommand("engine.stop".to_owned()));
                window.frame();
                assert!(!app(&mut window).engine_has_child(), "it still runs");
                let kept = project.join(".hex/save.json");
                let stopped = format!("\"stopped\": {}", round + 1);
                wait(&mut window, "the save", |_| {
                    fs::read_to_string(&kept).is_ok_and(|kept| kept.contains(&stopped))
                });
            }
            // Breakpoints in what a scene and the game end with are reached, and the game isn't ended meanwhile.
            let script = project.join("scripts/Game.hor");
            let text = fs::read_to_string(&script).expect("the script");
            let line_of = |part: &str| text.lines().position(|line| line.contains(part)).expect("a line") as u32;
            let (left, save) = (line_of("println(\"left\")"), line_of("save("));
            for line in [left, save] {
                app(&mut window).tools.debug.toggle_breakpoint(&script, line);
            }
            let stops_at = |window: &mut Window, line: u32| {
                wait(window, &format!("the stop at line {line}"), |app| {
                    let debug = &app.tools.debug;
                    debug.is_stopped() && debug.active_location().is_some_and(|at| at.line == line as usize)
                });
            };
            keys(&mut window, "F5");
            stops_at(&mut window, left);
            keys(&mut window, "F5");
            wait(&mut window, "the cave", |app| said_by_the_game(app).contains("the cave, stopped 2 times"));
            app(&mut window).dispatch(AppAction::RunCommand("engine.stop".to_owned()));
            stops_at(&mut window, save);
            let since = Instant::now();
            while since.elapsed() < Duration::from_millis(2500) {
                window.frame();
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(app(&mut window).engine_has_child() && app(&mut window).tools.debug.is_stopped());
            keys(&mut window, "F5");
            wait(&mut window, "the game to end", |app| !app.engine_has_child());
            // Hex has let go of the game by then, which writes its save a moment later.
            let kept = project.join(".hex/save.json");
            wait(&mut window, "the last save", |_| fs::read_to_string(&kept).is_ok_and(|kept| kept.contains("\"stopped\": 3")));
            assert_eq!(fs::read_to_string(&scene).expect("the scene"), menu, "playing changes nothing");
            end(window);
        },
    );
}

/// A comparison is shown under the path of its file, with an empty text in the editor behind it.
#[test]
fn breakpoints_stay_while_the_changes_of_their_file_are_shown() {
    alone("breakpoints_stay_while_the_changes_of_their_file_are_shown", &[], |folder| {
        let project = folder.join("tool");
        fs::create_dir_all(&project).expect("a folder");
        let (file, text) = (project.join("main.py"), "a = 1\nb = 2\nc = 3\nd = 4\n");
        fs::write(&file, text).expect("a file");
        let mut window = start(folder, &[&project.display().to_string()]);
        app(&mut window).dispatch(AppAction::OpenFile(file.clone()));
        window.frame();
        for line in 1..4 {
            app(&mut window).tools.debug.toggle_breakpoint(&file, line);
        }
        let lines = |window: &mut Window| {
            window.frame();
            let stops = app(window).tools.debug.file_breakpoints(&file);
            stops.iter().map(|stop| stop.line).collect::<Vec<_>>()
        };
        assert_eq!(lines(&mut window), [1, 2, 3]);
        app(&mut window).with_editor(|editor| {
            editor.open_diff(&file, crate::editor::DiffKind::Changes, "main.py", "a = 1\n", text, None);
        });
        assert_eq!(lines(&mut window), [1, 2, 3], "in the comparison");
        app(&mut window).dispatch(AppAction::OpenFile(file.clone()));
        window.frame();
        // The text is out of the editor when the next frame begins.
        app(&mut window).with_editor(|editor| editor.insert_text("new = 0\n"));
        assert_eq!(lines(&mut window), [2, 3, 4], "back in the file");
        app(&mut window).dispatch(AppAction::SaveAll);
        wait(&mut window, "the saved file", |_| fs::read_to_string(&file).is_ok_and(|text| text.starts_with("new")));
        end(window);
    });
}

/// Somebody said which of several programs F5 starts, and is not asked again the next day.
#[test]
fn the_program_that_was_chosen_is_still_the_one_after_a_restart() {
    alone("the_program_that_was_chosen_is_still_the_one_after_a_restart", &[], |folder| {
        let project = folder.join("shop");
        fs::create_dir_all(project.join("src/bin")).expect("a folder");
        fs::write(project.join("Cargo.toml"), "[package]\nname = \"shop\"\n").expect("a file");
        for name in ["shop", "till"] {
            fs::write(project.join(format!("src/bin/{name}.rs")), "fn main() {}\n").expect("a file");
        }
        let mut window = start(folder, &[&project.display().to_string()]);
        let id = format!("Rust:{}#till", project.join("Cargo.toml").display());
        app(&mut window).dispatch(AppAction::RunCommand(format!("run.select_target:{id}")));
        window.frame();
        let chosen = app(&mut window).tools.selected_launch().map(str::to_owned);
        assert!(chosen.is_some(), "{}", app(&mut window).status.message);
        end(window);
        let mut window = start(folder, &[&project.display().to_string()]);
        window.frame();
        assert_eq!(app(&mut window).tools.selected_launch().map(str::to_owned), chosen);
        end(window);
    });
}

/// A file gets another name in Hex's list of files or in another program, and what names it goes along: files nobody has
/// open, a scene with unsaved changes in the Engine, and a script with unsaved changes in a tab.
#[test]
fn a_file_with_another_name_is_still_found_by_those_that_name_it() {
    alone("a_file_with_another_name_is_still_found_by_those_that_name_it", &[], |folder| {
        let project = folder.join("game");
        let put = |path: &str, text: &str| {
            let path = project.join(path);
            fs::create_dir_all(path.parent().expect("a folder")).expect("a folder");
            fs::write(path, text).expect("a file");
        };
        let scene = |name: &str| format!("scene 2d\nentity {name} {{\n    position: (0, 0),\n    Sprite2D look {{ asset: \"assets/old.png\" }},\n}}\n");
        put("project.hor", "project {\n    name: \"Names\",\n    entry_scene: \"scenes/open.scene.hor\",\n}\n");
        put("scenes/open.scene.hor", &scene("Open"));
        put("scenes/closed.scene.hor", &scene("Closed"));
        put("scripts/Look.hor", "// a script\nvar look = \"assets/old.png\";\n");
        put("assets/old.png", "not really a picture");
        let (open, closed, script) =
            (project.join("scenes/open.scene.hor"), project.join("scenes/closed.scene.hor"), project.join("scripts/Look.hor"));
        let mut window = start(folder, &[&project.display().to_string()]);
        app(&mut window).dispatch(AppAction::OpenFile(script.clone()));
        window.frame();
        app(&mut window).with_editor(|editor| editor.insert_text("// mine\n"));
        let in_tab = |window: &mut Window| {
            app(window).with_editor(|editor| editor.active_tab().map(|tab| tab.document().lines().join("\n"))).expect("a tab")
        };
        assert!(in_tab(&mut window).starts_with("// mine"));

        // In Hex.
        let (old, new) = (project.join("assets/old.png"), project.join("assets/new.png"));
        fs::rename(&old, &new).expect("another name");
        app(&mut window).engine_follow_names(&crate::engine::moved::along(&old, &new));
        assert!(fs::read_to_string(&closed).expect("a scene").contains("\"assets/new.png\""));
        assert!(in_tab(&mut window).contains("\"assets/new.png\""));
        assert!(fs::read_to_string(&script).expect("a script").contains("\"assets/old.png\""), "nobody has saved it");
        wait(&mut window, "a word about it", |app| app.shell_said().contains("assets/old.png renamed to assets/new.png"));

        // By another program, a whole folder and the open scene with it.
        app(&mut window).engine_enter();
        window.frame();
        app(&mut window).dispatch(AppAction::OpenFile(open.clone()));
        window.frame();
        let moved = project.join("scenes/first.scene.hor");
        fs::rename(project.join("assets"), project.join("pictures")).expect("another name");
        fs::rename(&open, &moved).expect("another name");
        wait(&mut window, "the new names", |_| {
            let has = |path: &Path, text: &str| fs::read_to_string(path).is_ok_and(|have| have.contains(text));
            has(&closed, "\"pictures/new.png\"")
                && has(&moved, "\"pictures/new.png\"")
                && has(&project.join("project.hor"), "\"scenes/first.scene.hor\"")
        });
        // Hex would ask about the script before it closes.
        app(&mut window).dispatch(AppAction::SaveAll);
        wait(&mut window, "the saved script", |_| fs::read_to_string(&script).is_ok_and(|text| text.starts_with("// mine")));
        end(window);
    });
}

#[test]
fn a_script_of_the_running_game_stops_at_a_breakpoint() {
    alone(
        "a_script_of_the_running_game_stops_at_a_breakpoint",
        &["hidl", "horizon-player"],
        |folder| {
            let sample = Path::new(env!("CARGO_MANIFEST_DIR")).join("samples/super_solstice");
            let project = folder.join("game");
            copy(&sample, &project);
            let script = project.join("scripts/HeroController.hor");
            let mut window = start(folder, &[&project.display().to_string()]);
            app(&mut window).dispatch(AppAction::OpenFile(script.clone()));
            window.frame();
            let line_of = |window: &mut Window, text: &str| {
                let at = window.text().lines().position(|line| line.contains(text));
                at.expect("a line of the script") as u32
            };
            let ready = line_of(
                &mut window,
                "me.sprite.asset = \"assets/sprites/hero_idle",
            );
            let tick = line_of(&mut window, "var grounded = me.body.on_floor();");
            let stopped_at = |window: &mut Window, line: u32| {
                wait(window, &format!("the stop at line {line}"), |app| {
                    let said = said_by_the_game(app);
                    assert!(app.engine_has_child(), "the game ended: {said}");
                    let debug = &app.tools.debug;
                    debug.is_stopped()
                        && debug
                            .active_location()
                            .is_some_and(|at| at.line == line as usize)
                });
            };

            // What runs before the first step is not missed.
            app(&mut window)
                .tools
                .debug
                .toggle_breakpoint(&script, ready);
            keys(&mut window, "F5");
            stopped_at(&mut window, ready);
            shows_the_stop(&mut window, ready);
            wait(&mut window, "the values", |app| {
                let debug = &app.tools.debug;
                debug.paused_value(&script, "this").is_some()
            });
            assert!(app(&mut window).tools.debug.is_game());
            let listed = app(&mut window).tools.debug.file_breakpoints(&script);
            let listed: Vec<_> = listed.iter().map(|it| (it.line, it.verified)).collect();
            assert_eq!(listed, [(ready, true)], "the game took it");

            // The mouse rests on a value, which shows what is in it, also when the panel at the bottom was never open.
            // Something in it opens with a click.
            assert!(app(&mut window).tools_state.panel_ids.console.is_none(), "the panel was open");
            let text = window.text();
            let line = text.lines().nth(ready as usize).expect("the line");
            let value = line.find("me.").expect("the value") + 1;
            window.comes_to_rest();
            let on = place(&mut window, ready as usize, value);
            move_to(&mut window, Vec2::ZERO, on);
            wait(&mut window, "the card of the value", |app| app.data_tip_card().is_some());
            let (card, _) = app(&mut window).data_tip_card().expect("a card");
            // Below the line is little room for so many values, so it stands above.
            let is_beside = card.y > on.y || card.bottom() < on.y;
            assert!(is_beside && card.height > 60.0, "{card:?} beside {on:?}");
            let look = app(&mut window).tools.debug.look().cloned().expect("a look");
            assert_eq!(look.expression, "me");
            let inside = Vec2::new(card.x + 30.0, card.y + 40.0);
            move_to(&mut window, on, inside);
            pointer(&mut window, Phase::Down, inside, MouseButton::Left);
            pointer(&mut window, Phase::Up, inside, MouseButton::Left);
            window.frame();
            assert!(app(&mut window).data_tip_card().is_some(), "the way to the card closes it");
            keys(&mut window, "Escape");
            assert!(app(&mut window).data_tip_card().is_none());
            assert!(app(&mut window).tools.debug.is_stopped());
            // It goes with the pointer that leaves the window, too.
            move_to(&mut window, inside, on);
            wait(&mut window, "the card once more", |app| app.data_tip_card().is_some());
            window.0.input.pointer_left();
            wait(&mut window, "the card to close", |app| app.data_tip_card().is_none());

            // F5 goes on, to a breakpoint that was set in the meantime, and F10 to the next line.
            app(&mut window)
                .tools
                .debug
                .toggle_breakpoint(&script, tick);
            // The call stack came up at the first stop. Somebody who goes back to the files stays there at the next one.
            assert!(app(&mut window).sidebar_shows(SidebarView::Tools));
            // Its tools stand in the row of the tabs, whether or not the panel is there. They no longer float over the code.
            let has_tools = |window: &mut Window| !app(window).chrome_debug_tools_place().is_empty();
            assert!(has_tools(&mut window), "beside the panel");
            app(&mut window).reveal_sidebar_view(SidebarView::Explorer);
            keys(&mut window, "F5");
            stopped_at(&mut window, tick);
            shows_the_stop(&mut window, tick);
            assert!(app(&mut window).sidebar_shows(SidebarView::Explorer));
            assert!(has_tools(&mut window), "without the panel");
            assert_eq!(
                app(&mut window).editor.active_path(),
                Some(script.as_path())
            );
            assert!(app(&mut window).tools.debug.stopped_in().is_some());
            keys(&mut window, "F10");
            stopped_at(&mut window, tick + 1);
            shows_the_stop(&mut window, tick + 1);

            // Without the debugger the game goes on, until another breakpoint calls it back.
            app(&mut window).dispatch(AppAction::RunCommand("debug.detach".to_owned()));
            for _ in 0..30 {
                window.frame();
                std::thread::sleep(Duration::from_millis(10));
            }
            let app_ = app(&mut window);
            assert!(app_.engine_has_child() && !app_.tools.debug.is_debugging());
            app_.tools.debug.toggle_breakpoint(&script, tick + 1);
            wait(&mut window, "the debugger to come back", |app| {
                app.tools.debug.is_stopped()
            });

            // Shift+F5 ends both, and waits for neither.
            let before = Instant::now();
            keys(&mut window, "Shift+F5");
            let took = before.elapsed();
            // Waiting for the answer to a goodbye would take 3 s.
            assert!(
                took < Duration::from_millis(2500),
                "the window stood for {took:?}"
            );
            let app_ = app(&mut window);
            assert!(!app_.engine_has_child() && !app_.tools.debug.is_debugging());
        },
    );
}

#[test]
fn a_script_that_the_running_game_refuses_is_said_until_it_is_right() {
    alone(
        "a_script_that_the_running_game_refuses_is_said_until_it_is_right",
        &["hidl", "horizon-player"],
        |folder| {
            let project = folder.join("game");
            copy(&Path::new(env!("CARGO_MANIFEST_DIR")).join("samples/super_solstice"), &project);
            let script = project.join("scripts/HeroController.hor");
            let right = fs::read_to_string(&script).expect("the script");
            let wrong = format!("{right}\nfunc never_right() {{\n    nobody_knows_this();\n}}\n");
            let line = wrong.lines().position(|line| line.contains("nobody_knows_this")).expect("the line");
            let mut window = start(folder, &[&project.display().to_string()]);
            app(&mut window).dispatch(AppAction::OpenFile(project.join("scenes/Level1.scene.hor")));
            window.frame();
            app(&mut window).engine_enter();
            window.frame();
            let listed = |app: &mut HexApp| {
                let problems = app.editor.shared_diagnostics();
                problems.iter().any(|problem| problem.path == script && problem.line == line && problem.is_error())
            };
            // The second game is a new one, which has to hear of a wrong script as well and has nothing of the first.
            for is_second in [false, true] {
                keys(&mut window, "F5");
                wait(&mut window, "the game", |app| app.engine_is_connected());
                // Another program writes it.
                fs::write(&script, &wrong).expect("a script");
                wait(&mut window, "the reason", |app| app.engine_state.refused.iter().any(|problem| problem.line == line));
                assert!(app(&mut window).shell_said().contains("still runs the old scripts"));
                wait(&mut window, "it in the list", listed);
                assert!(app(&mut window).engine_has_child(), "the game goes on");
                fs::write(&script, &right).expect("a script");
                wait(&mut window, "Scripts reloaded", |app| app.engine_state.refused.is_empty());
                wait(&mut window, "an empty list", |app| !listed(app));
                if is_second {
                    keys(&mut window, "Shift+F5");
                    wait(&mut window, "the end", |app| !app.engine_has_child());
                    break;
                }

                // One that is right by itself is taken, and the other still waits, until its file is gone.
                let other = project.join("scripts/Unfinished.hor");
                fs::write(&other, "func unfinished() {\n    nobody_knows_this();\n}\n").expect("a script");
                let waits = |app: &mut HexApp| app.engine_state.refused.iter().any(|problem| problem.path == other);
                wait(&mut window, "the unfinished one", waits);
                fs::write(&script, format!("{right}\n")).expect("a script");
                wait(&mut window, "the sending", |app| {
                    app.engine_state.sent_scripts.get("scripts/HeroController.hor").is_some_and(|text| text.len() > right.len())
                });
                for _ in 0..200 {
                    window.frame();
                    std::thread::sleep(Duration::from_millis(5));
                }
                assert!(waits(app(&mut window)), "the game has only the other one");
                fs::remove_file(&other).expect("it is there");
                wait(&mut window, "nothing to wait for", |app| app.engine_state.refused.is_empty());

                // The end of the game takes it away as well.
                fs::write(&script, &wrong).expect("a script");
                wait(&mut window, "the reason again", |app| !app.engine_state.refused.is_empty());
                fs::write(&script, &right).expect("a script");
                keys(&mut window, "Shift+F5");
                wait(&mut window, "the end", |app| !app.engine_has_child() && app.engine_state.refused.is_empty());
            }
            end(window);
        },
    );
}

#[test]
fn a_game_stops_where_a_script_fails_without_a_breakpoint() {
    alone(
        "a_game_stops_where_a_script_fails_without_a_breakpoint",
        &["hidl", "horizon-player"],
        |folder| {
            let sample = Path::new(env!("CARGO_MANIFEST_DIR")).join("samples/super_solstice");
            let project = folder.join("game");
            copy(&sample, &project);
            let script = project.join("scripts/HeroController.hor");
            let text = fs::read_to_string(&script).expect("the script");
            let tick = "var grounded = me.body.on_floor();";
            let line = text.lines().position(|line| line.contains(tick)).expect("a line");
            let fails = format!("let none = [1]; print(none[none.length]); {tick}");
            fs::write(&script, text.replacen(tick, &fails, 1)).expect("a file");
            let mut window = start(folder, &[&project.display().to_string()]);
            assert_eq!(app(&mut window).tools.debug.script_breakpoints(), 0);

            keys(&mut window, "F5");
            wait(&mut window, "the stop at the fault", |app| {
                let debug = &app.tools.debug;
                debug.is_stopped() && debug.active_location().is_some_and(|at| at.line == line)
            });
            shows_the_stop(&mut window, line as u32);
            let hex = app(&mut window);
            assert!(hex.sidebar_shows(SidebarView::Tools), "the call stack comes up at the first stop");
            let text = hex.tools.debug.trap_text().expect("the fault");
            assert!(text.starts_with("Index 1 is out of"), "{text}");
            wait(&mut window, "the fault in the status bar", |app| state_says(app) == "Error");
            keys(&mut window, "Shift+F5");
            wait(&mut window, "nothing left to say", |app| state_says(app).is_empty());

            // Without the debugger it only says what failed.
            keys(&mut window, "Ctrl+F5");
            wait(&mut window, "the word of the fault", |app| {
                assert!(!app.tools.debug.is_debugging());
                said_by_the_game(app).contains("HeroController.hor")
            });
            keys(&mut window, "Shift+F5");
        },
    );
}

/// The word of the status bar for how the program that is debugged is.
fn state_says(app: &HexApp) -> String {
    let bar = app.status_bar.and_then(|bar| app.ui.get::<StatusBar>(bar)).expect("the status bar");
    bar.items()[app.status_slots.execution].text.clone()
}

/// The line a program stopped at is marked, and can be read with what is around it.
fn shows_the_stop(window: &mut Window, line: u32) {
    wait(window, &format!("line {line} in the middle"), |app| {
        let is_shown = |code: &mut horizon::ui::editor::CodeEditor| {
            let is_in_view = |line| code.place_of(TextPosition::new(line as usize, 0)).is_some();
            code.execution_line() == Some(line) && [line - 5, line, line + 5].into_iter().all(is_in_view)
        };
        app.with_mounted_editor(is_shown) == Some(true)
    });
}

/// What the game says to the debugger, held back until it may be heard.
struct Late<R>(R, Arc<AtomicBool>);

impl<R: std::io::Read> std::io::Read for Late<R> {
    fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
        while !self.1.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(5));
        }
        self.0.read(into)
    }
}

/// Until the game has gone through some steps from now on.
fn wait_for_steps(window: &mut Window) {
    let newest = |app: &HexApp| app.engine_history().map_or(0, |(_, newest, _)| newest);
    let before = newest(app(window));
    wait(window, "the game to run", |app| {
        let said = said_by_the_game(app);
        assert!(app.engine_has_child(), "the game ended: {said}");
        newest(app) > before + 5
    });
}

#[test]
fn a_game_never_stands_still_for_a_debugger() {
    alone(
        "a_game_never_stands_still_for_a_debugger",
        &["hidl", "horizon-player"],
        |folder| {
            let sample = Path::new(env!("CARGO_MANIFEST_DIR")).join("samples/super_solstice");
            let project = folder.join("game");
            copy(&sample, &project);
            let script = project.join("scripts/HeroController.hor");
            let unused = project.join("notes/unused.hor");
            fs::create_dir_all(project.join("notes")).expect("a folder");
            fs::write(&unused, "func never(): int {\n    return 1;\n}\n").expect("a file");
            let mut window = start(folder, &[&project.display().to_string()]);

            // A breakpoint in a file that the game never loads.
            app(&mut window).tools.debug.toggle_breakpoint(&unused, 1);
            keys(&mut window, "F5");
            wait_for_steps(&mut window);
            assert!(app(&mut window).tools.debug.is_game());
            keys(&mut window, "Shift+F5");
            app(&mut window).tools.debug.toggle_breakpoint(&unused, 1);

            // One that is taken away while the game starts.
            app(&mut window).tools.debug.toggle_breakpoint(&script, 36);
            keys(&mut window, "F5");
            app(&mut window).tools.debug.toggle_breakpoint(&script, 36);
            assert_eq!(app(&mut window).tools.debug.script_breakpoints(), 0);
            wait_for_steps(&mut window);

            // A game that answers late runs in the meantime, and Hex says that it still waits.
            app(&mut window).dispatch(AppAction::RunCommand("debug.detach".to_owned()));
            let app_ = app(&mut window);
            let (input, output) = app_.engine_debugger().expect("a link to the game");
            let answers = Arc::new(AtomicBool::new(false));
            let late = Late(input, Arc::clone(&answers));
            app_.tools.debug.attach_game(late, output);
            let told = |app: &HexApp, what: &str| {
                let said = app.tools.output.channel(&OutputChannelId::Debug);
                said.is_some_and(|said| said.joined_text().contains(what))
            };
            wait(&mut window, "the word that it waits", |app| {
                told(app, "Waiting for the game to connect to the debugger")
            });
            wait_for_steps(&mut window);
            assert!(app(&mut window).tools.debug.is_game());

            // Its answer still counts, with the breakpoint that was set while it was silent.
            app(&mut window).tools.debug.toggle_breakpoint(&script, 39);
            answers.store(true, Ordering::Relaxed);
            wait(&mut window, "the stop", |app| {
                app.tools.debug.is_stopped() && told(app, "The game is connected to the debugger")
            });
            keys(&mut window, "Shift+F5");
        },
    );
}

const TO_BE_ENDED: &str = "HEX_TEST_GAME_LEFT";

fn runs(process: u32) -> bool {
    let id = process.to_string();
    #[cfg(windows)]
    let (program, args) = ("tasklist", ["/NH", "/FI", &format!("PID eq {id}")]);
    #[cfg(not(windows))]
    let (program, args) = ("ps", ["-o", "pid=,stat=", "-p", &id]);
    let said = horizon_tooling::process::hidden(program)
        .args(args)
        .output();
    let said = String::from_utf8_lossy(&said.expect("the processes").stdout).into_owned();
    // One that has ended and that nobody has asked about yet is a Z.
    said.contains(&id) && !said.contains('Z') && !has_exit_code(&id)
}

/// A game has ended once it has an exit code. Windows lists it until the graphics driver has taken back everything, which took from
/// half a second to more than twenty on a busy GPU.
#[cfg(windows)]
fn has_exit_code(process: &str) -> bool {
    let ask = format!("(Get-Process -Id {process} -ErrorAction Ignore).HasExited");
    let said = horizon_tooling::process::hidden("powershell").args(["-NoProfile", "-Command", &ask]).output();
    String::from_utf8_lossy(&said.expect("PowerShell").stdout).trim() == "True"
}

#[cfg(not(windows))]
fn has_exit_code(_: &str) -> bool {
    false
}

fn gone(process: u32, within: Duration) -> bool {
    let until = Instant::now() + within;
    while runs(process) {
        if Instant::now() > until {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    true
}

/// A game that is ended here if it is still there, so that a test that fails leaves none behind.
struct Game(u32);

impl Drop for Game {
    fn drop(&mut self) {
        if !runs(self.0) {
            return;
        }
        let id = self.0.to_string();
        // The number may belong to another program by now, so Windows is asked for the name as well.
        #[cfg(windows)]
        let (program, args) = (
            "taskkill",
            ["/F", "/FI", &format!("PID eq {id}"), "/FI", "IMAGENAME eq horizon-player.exe"],
        );
        #[cfg(not(windows))]
        let (program, args) = ("kill", ["-9", &id]);
        let _ = horizon_tooling::process::hidden(program).args(args).output();
    }
}

/// Not a test of its own: a Hex with a game, for the test below to end.
#[test]
fn a_hex_with_a_game_to_be_ended() {
    let (Some(folder), Some(at)) = (std::env::var_os(SANDBOX), std::env::var_os(TO_BE_ENDED))
    else {
        return;
    };
    let project = Path::new(&folder).join("game");
    let mut window = start(Path::new(&folder), &[&project.display().to_string()]);
    let stops = at == "breakpoint";
    if stops {
        let script = project.join("scripts/HeroController.hor");
        let text = fs::read_to_string(&script).expect("the script");
        let tick = "var grounded = me.body.on_floor();";
        let line = text.lines().position(|line| line.contains(tick));
        let debug = &mut app(&mut window).tools.debug;
        debug.toggle_breakpoint(&script, line.expect("a line") as u32);
    }
    keys(&mut window, "F5");
    if stops {
        wait(&mut window, "the stop", |app| app.tools.debug.is_stopped());
    } else {
        wait_for_steps(&mut window);
    }
    println!(
        "game {}",
        app(&mut window).engine_child_id().expect("a game")
    );
    loop {
        window.frame();
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Each has its own minute, since each starts a Hex and a game.
mod a_game_ends_with_the_hex_that_started_it {
    use super::*;

    /// Runs `body` in a process of its own with a copy of a game in the folder `game`.
    fn with_a_game(test: &str, body: fn(&Path)) {
        alone(&format!("a_game_ends_with_the_hex_that_started_it::{test}"), &["hidl", "horizon-player"], body);
    }

    fn copied(folder: &Path) -> PathBuf {
        let sample = Path::new(env!("CARGO_MANIFEST_DIR")).join("samples/super_solstice");
        let project = folder.join("game");
        copy(&sample, &project);
        project
    }

    #[test]
    fn when_hex_fails() {
        with_a_game("when_hex_fails", |folder| {
            let project = copied(folder);
            let mut window = start(folder, &[&project.display().to_string()]);
            keys(&mut window, "F5");
            wait_for_steps(&mut window);
            let game = Game(app(&mut window).engine_child_id().expect("a game"));
            assert!(runs(game.0));
            drop(window);
            assert!(!runs(game.0), "the game outlives the window");
        });
    }

    #[test]
    fn when_hex_is_ended_while_it_runs() {
        with_a_game("when_hex_is_ended_while_it_runs", |folder| ended_from_outside(folder, "running"));
    }

    #[test]
    fn when_hex_is_ended_at_a_breakpoint() {
        with_a_game("when_hex_is_ended_at_a_breakpoint", |folder| ended_from_outside(folder, "breakpoint"));
    }

    /// Hex is ended by another program and can do nothing about its game any more.
    fn ended_from_outside(folder: &Path, at: &str) {
        copied(folder);
        let mut hex = horizon_tooling::process::hidden(std::env::current_exe().expect("me"))
            .args(["--exact", "app::session_tests::a_hex_with_a_game_to_be_ended"])
            .args(["--nocapture", "--test-threads=1"])
            .env(TO_BE_ENDED, at)
            .stdout(Stdio::piped())
            .spawn()
            .expect("a Hex to end");
        let said = BufReader::new(hex.stdout.take().expect("what it says")).lines();
        let game = said
            .map_while(Result::ok)
            .find_map(|line| line.split_once("game ")?.1.trim().parse().ok());
        hex.kill().expect("ended");
        hex.wait().expect("gone");
        let game = Game(game.expect("a game was started"));
        assert!(gone(game.0, Duration::from_secs(20)), "left behind");
    }
}
