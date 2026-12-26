//! What a project does with its scripts before anybody trusted its folder, tried the way a user runs them.
//!
//! A script leaves a mark on the disk if it can. In a game there is no such call, whether its scripts run as machine
//! code or step by step. A program and a test have them, so those wait for the user's yes.

use super::*;
use crate::tools::debug_console::ConsoleEntryKind;

const TRUST: &str = "debug.trust_workspace_and_run";
const RAN: &str = "the script ran";

/// A call that reaches out of the project, by its name and as it stands in a script.
struct Try {
    name: &'static str,
    call: String,
}

/// Starting a program, writing a file and loading a library or a plugin. The first two make the file `mark`.
fn tries(mark: &Path) -> [Try; 4] {
    let mark = mark.display().to_string().replace('\\', "/");
    let start = match cfg!(windows) {
        true => format!(r#"process.run("cmd", ["/c", "echo x> {mark}"])"#),
        false => format!(r#"process.run("touch", ["{mark}"])"#),
    };
    [
        Try { name: "process.run", call: start },
        Try { name: "fs.write_text", call: format!(r#"fs.write_text("{mark}", "x")"#) },
        Try { name: "ffi.load", call: format!(r#"ffi.load("{mark}")"#) },
        Try { name: "ffi.plugin", call: r#"ffi.plugin("kit")"#.to_owned() },
    ]
}

fn put(root: &Path, path: &str, text: &str) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().expect("a folder")).expect("a folder");
    fs::write(path, text).expect("a file");
}

/// Where the player looks for scripts that are machine code already.
fn image() -> String {
    format!("__hpak__/native/{}.hni", std::env::consts::ARCH)
}

/// A game with one entity that has the script [`script`] writes.
fn game(root: &Path, code: &str) {
    let project = format!(
        "project {{\n    name: \"Rights\",\n    namespace: Rights,\n    version: 0.1.0,\n    entry: Rights.Game.main,\n    \
         typing: checked,\n    entry_scene: \"scenes/Main.scene.hor\",\n    run: {{ code: {code} }},\n}}\n"
    );
    put(root, "project.hor", &project);
    put(root, "scripts/Game.hor", "namespace Rights.Game;\n\nfunc main(): int => 0\n");
    put(
        root,
        "scenes/Main.scene.hor",
        "scene 2d\n\nentity Camera {\n    Camera2D view { active: true, viewport: (480, 270) },\n}\n\nentity One {\n    \
         Tries tries {},\n}\n",
    );
    put(root, &image(), "nobody made this");
}

/// The script of the game, with a statement for its beginning and one for every step.
fn script(root: &Path, ready: &str, tick: &str) -> PathBuf {
    let text = format!(
        "namespace Rights.Tries;\n\nbehaviour Tries() {{\n    var ticks: int = 0;\n\n    on ready {{\n        {ready};\n    \
         }}\n\n    on fixed_tick(dt) {{\n        {tick};\n    }}\n}}\n"
    );
    put(root, "scripts/Tries.hor", &text);
    root.join("scripts/Tries.hor")
}

/// Lets `count` frames go by.
fn frames(window: &mut Window, count: usize) {
    for _ in 0..count {
        window.frame();
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// F5, and "Play Anyway" where Hex says that the scripts have an error.
fn play(window: &mut Window) {
    keys(window, "F5");
    window.frame();
    if !app(window).engine_has_child() && app(window).shell_said().contains("can't start because of an error") {
        app(window).dispatch(AppAction::RunCommand("debug.play_anyway".to_owned()));
        window.frame();
    }
}

/// Nothing was asked and nothing was trusted.
fn nobody_was_asked(window: &mut Window, project: &Path) {
    let app = app(window);
    assert!(app.tools_state.after_trust.is_none(), "{}", app.shell_said());
    assert!(!app.tools.policy.trusts(project));
}

fn in_the_engine(folder: &Path, project: &Path) -> Window {
    let mut window = start(folder, &[&project.display().to_string()]);
    app(&mut window).dispatch(AppAction::OpenFile(project.join("scenes/Main.scene.hor")));
    window.frame();
    app(&mut window).engine_enter();
    window.frame();
    window
}

#[test]
fn a_script_of_a_game_reaches_nothing_outside_of_it() {
    alone(
        "rights::a_script_of_a_game_reaches_nothing_outside_of_it",
        &["hidl", "horizon-player"],
        |folder| {
            let mark = folder.join("mark.txt");
            for code in ["machine", "interpreted"] {
                let project = folder.join(code);
                game(&project, code);
                script(&project, &tries(&mark)[0].call, "this.ticks += 1");
                let mut window = in_the_engine(folder, &project);
                for one in tries(&mark) {
                    script(&project, &format!("print(\"{RAN}\");\n        {}", one.call), "this.ticks += 1");
                    // The scene stands in the viewport with the script on it.
                    frames(&mut window, 60);
                    assert!(!mark.exists(), "{code}: {} in the viewport", one.name);
                    play(&mut window);
                    let refused = format!("A game has no `{}`", one.name);
                    wait(&mut window, &refused, |app| said_by_the_game(app).contains(&refused));
                    wait(&mut window, "the end of the game", |app| !app.engine_has_child());
                    assert!(!mark.exists(), "{code}: {}", one.name);
                }
                // Not even what stood before the call has run.
                assert!(!said_by_the_game(app(&mut window)).contains(RAN));

                script(&project, &format!("print(\"{RAN}\")"), "this.ticks += 1");
                frames(&mut window, 60);
                play(&mut window);
                wait(&mut window, "a script that only prints", |app| said_by_the_game(app).contains(RAN));
                // A change while it runs goes the same way.
                for one in tries(&mark) {
                    script(&project, &one.call, &one.call);
                    wait(&mut window, one.name, |app| {
                        app.engine_state.refused.iter().any(|problem| problem.message.contains(one.name))
                    });
                    frames(&mut window, 30);
                    assert!(!mark.exists(), "{code}: {} in the running game", one.name);
                }
                script(&project, &format!("print(\"{RAN}\")"), "this.ticks += 1");
                wait(&mut window, "the right script", |app| app.engine_state.refused.is_empty());

                // Machine code that comes with the project is not looked at.
                let said = said_by_the_game(app(&mut window));
                assert!(!said.contains("NativeAOT"), "{said}");
                assert_eq!(fs::read(project.join(image())).expect("the file"), b"nobody made this");
                nobody_was_asked(&mut window, &project);
                keys(&mut window, "Shift+F5");
                wait(&mut window, "the end", |app| !app.engine_has_child());
                end(window);
            }
        },
    );
}

#[test]
fn who_asks_a_stopped_game_reaches_nothing_outside_of_it() {
    alone(
        "rights::who_asks_a_stopped_game_reaches_nothing_outside_of_it",
        &["hidl", "horizon-player"],
        |folder| {
            let mark = folder.join("mark.txt");
            let said = |app: &mut HexApp, kinds: &[ConsoleEntryKind]| {
                let entries = app.tools.debug.console().entries();
                entries.filter(|entry| kinds.contains(&entry.kind)).count()
            };
            // The console shows why it refuses an expression in the place of its value.
            let answers = |app: &mut HexApp| said(app, &[ConsoleEntryKind::Error, ConsoleEntryKind::Result]);
            let errors = |app: &mut HexApp| said(app, &[ConsoleEntryKind::Error]);
            let project = folder.join("game");
            game(&project, "machine");
            let file = script(&project, &format!("print(\"{RAN}\")"), "this.ticks += 1");
            let mut window = in_the_engine(folder, &project);
            app(&mut window).dispatch(AppAction::OpenFile(file.clone()));
            window.frame();
            let line = window.text().lines().position(|line| line.contains("this.ticks += 1")).expect("the line") as u32;
            app(&mut window).tools.debug.toggle_breakpoint(&file, line);
            play(&mut window);
            // Its place comes a little after the stop, and an expression is worked out there.
            wait(&mut window, "the stop", |app| app.tools.debug.is_stopped() && app.tools.debug.active_location().is_some());

            // It answers what only looks.
            app(&mut window).tools.debug.submit_console("this.ticks + 41", None);
            wait(&mut window, "the sum", |app| {
                let mut entries = app.tools.debug.console().entries();
                entries.any(|entry| entry.kind == ConsoleEntryKind::Result && entry.text.contains("41"))
            });
            for one in tries(&mark) {
                let before = answers(app(&mut window));
                app(&mut window).tools.debug.submit_console(&one.call, None);
                wait(&mut window, one.name, |app| answers(app) > before);
                app(&mut window).tools.debug.submit_console(&format!(":watch {}", one.call), None);
                wait(&mut window, one.name, |app| {
                    app.tools.debug.watches().iter().any(|watch| watch.expression == one.call && watch.error.is_some())
                });
                assert!(!mark.exists(), "{}", one.name);
            }

            // Nor does the condition of a breakpoint, whatever the game says to it.
            for one in tries(&mark) {
                let debug = &mut app(&mut window).tools.debug;
                debug.set_breakpoint_condition(&file, line, Some(format!("{} == 1", one.call)));
                if debug.is_stopped() {
                    debug.continue_or_pause();
                }
                frames(&mut window, 60);
                assert!(!mark.exists(), "{} as a condition", one.name);
            }
            app(&mut window).tools.debug.set_breakpoint_condition(&file, line, None);
            keys(&mut window, "Shift+F5");
            wait(&mut window, "the end", |app| !app.engine_has_child());

            // A value in place of a mistake.
            app(&mut window).tools.debug.toggle_breakpoint(&file, line);
            script(&project, "let none = [1]", "let none = [1]; print(none[none.length])");
            frames(&mut window, 60);
            play(&mut window);
            wait(&mut window, "the mistake", |app| app.tools.debug.is_trapped());
            for one in tries(&mark) {
                let before = errors(app(&mut window));
                app(&mut window).tools.debug.submit_console(&format!(":patch {}", one.call), None);
                wait(&mut window, one.name, |app| errors(app) > before);
                assert!(!mark.exists(), "{} in place of a mistake", one.name);
            }
            nobody_was_asked(&mut window, &project);
            keys(&mut window, "Shift+F5");
            wait(&mut window, "the end", |app| !app.engine_has_child());
            end(window);
        },
    );
}

#[test]
fn values_beside_the_text_reach_nothing_outside_of_it() {
    alone("rights::values_beside_the_text_reach_nothing_outside_of_it", &["hidl"], |folder| {
        let mark = folder.join("mark.txt");
        let project = folder.join("program");
        let program = |rest: &str| format!("func main(): int {{\n    let before = 41 + 1;\n    {rest}\n    before\n}}\n");
        put(&project, "calm.hor", &program("print(before);"));
        for one in tries(&mark) {
            put(&project, &format!("{}.hor", one.name.replace('.', "_")), &program(&format!("{};", one.call)));
        }
        let mut window = start(folder, &[&project.display().to_string()]);
        // The server runs a program for the values of its lines.
        let ask = |window: &mut Window, file: &str| {
            app(window).dispatch(AppAction::OpenFile(project.join(file)));
            window.frame();
            wait(window, "the server", |app| {
                let coloured = |code: &mut horizon::ui::editor::CodeEditor| !code.services().semantic_tokens().is_empty();
                app.with_mounted_editor(coloured).unwrap_or(false)
            });
            app(window).tools.hidl_values.clear();
            let asked = app(window).tools.hidl_values.revision();
            app(window).dispatch(AppAction::RunCommand("hidl.live_values".to_owned()));
            wait(window, "an answer", |app| app.tools.hidl_values.revision() > asked);
            frames(window, 60);
        };
        ask(&mut window, "calm.hor");
        let rows = app(&mut window).tools.hidl_values.rows();
        assert!(rows.iter().any(|row| row.name == "before" && row.value.contains("42")), "{rows:?}");
        for one in tries(&mark) {
            ask(&mut window, &format!("{}.hor", one.name.replace('.', "_")));
            assert!(!mark.exists(), "{}", one.name);
        }
        nobody_was_asked(&mut window, &project);
        end(window);
    });
}

#[test]
fn a_program_and_a_test_with_all_rights_wait_for_the_yes() {
    alone("rights::a_program_and_a_test_with_all_rights_wait_for_the_yes", &["hidl"], |folder| {
        let mark = folder.join("mark.txt");
        let project = folder.join("program");
        let [start_one, write_one, ..] = tries(&mark);
        put(
            &project,
            "project.hor",
            "project {\n    name: \"Rights\",\n    namespace: Rights,\n    version: 0.1.0,\n    entry: Rights.Main.main,\n    \
             typing: checked,\n}\n",
        );
        put(
            &project,
            "main.hor",
            &format!(
                "namespace Rights.Main;\n\nfunc main(): int {{\n    {};\n    0\n}}\n\nfunc test_tries(): bool {{\n    {};\n    \
                 true\n}}\n",
                start_one.call, write_one.call
            ),
        );
        let mut window = start(folder, &[&project.display().to_string()]);
        app(&mut window).dispatch(AppAction::OpenFile(project.join("main.hor")));
        window.frame();
        for command in [
            "test.run_all",
            "test.run_here",
            "test.debug_here",
            "debug.continue",
            "run.without_debugging",
            "hidl.replay_record",
            "hidl.build_exe",
        ] {
            app(&mut window).tools_state.after_trust = None;
            app(&mut window).dispatch(AppAction::RunCommand(command.to_owned()));
            wait(&mut window, &format!("the question of {command}"), |app| app.tools_state.after_trust.is_some());
            frames(&mut window, 60);
            assert!(!mark.exists(), "{command}");
        }
        assert!(!app(&mut window).tools.policy.trusts(&project));

        // The call does what it says once it may.
        app(&mut window).dispatch(AppAction::RunCommand("test.run_all".to_owned()));
        wait(&mut window, "the last question", |app| app.tools_state.after_trust.is_some());
        app(&mut window).dispatch(AppAction::RunCommand(TRUST.to_owned()));
        wait(&mut window, "the test", |_| mark.exists());
        assert!(app(&mut window).tools.policy.trusts(&project));
        end(window);
    });
}
