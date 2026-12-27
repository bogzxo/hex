//! A game that runs in the window of the Engine workspace, while its scripts are in the window with the code.

use super::rights::{game, script};
use super::*;
use crate::app::engine_mode::window::workspace;
use crate::app::engine_window_tests::Both;

fn until(both: &mut Both, what: &str, done: impl Fn(&HexApp) -> bool) {
    let end = Instant::now() + LONG;
    while !done(&both.app()) {
        let app = both.app();
        let said = app.shell_said() + "\nGAME " + &said_by_the_game(&app);
        assert!(Instant::now() < end, "waited for {what}; HexRS says {said}");
        drop(app);
        both.frames(1);
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn keys_in(window: &mut Window, keys: &str) {
    press(window, parse_chord(keys).expect("keys").first);
}

/// What the window of the Engine says about a game that a breakpoint stopped.
fn stop_shown(both: &mut Both) -> Option<String> {
    let app = both.app();
    workspace!(app).expect("the workspace").stop_shown().map(str::to_owned)
}

#[test]
fn a_breakpoint_shows_its_line_beside_the_game_and_a_saved_script_reaches_it() {
    alone(
        "two_windows::a_breakpoint_shows_its_line_beside_the_game_and_a_saved_script_reaches_it",
        &["hidl", "horizon-player"],
        |folder| {
            let project = folder.join("game");
            game(&project, "machine");
            let file = script(&project, "print(\"ready\")", "this.ticks += 1");
            let options = parse_args([project.display().to_string()].into_iter(), folder).expect("arguments");
            let mut both = Both::with(HexApp::new(options), folder.to_path_buf());
            both.app().dispatch(AppAction::OpenFile(project.join("scenes/Main.scene.hor")));
            both.frames(2);
            both.run("engine.pop_out");
            assert!(both.engine.is_some());
            assert_eq!(stop_shown(&mut both), None);

            // The game is started where it is seen. The script isn't even open.
            let text = fs::read_to_string(&file).expect("the script");
            let line = text.lines().position(|line| line.contains("this.ticks += 1")).expect("the line") as u32;
            both.app().tools.debug.toggle_breakpoint(&file, line);
            keys_in(both.engine(), "F5");
            until(&mut both, "the stop", |app| app.tools.debug.is_stopped() && app.tools.debug.active_location().is_some());
            both.frames(3);
            assert_eq!(both.app().editor.active_path(), Some(file.as_path()), "the code window shows the script");
            assert_eq!(both.app().with_editor(|ed| ed.active_tab().map(|tab| tab.caret().line)), Some(line as usize));
            assert!(both.engine.is_some() && !both.app().engine_active(), "the game stays in its window");
            assert_eq!(stop_shown(&mut both), Some(format!("Tries.hor, line {}", line + 1)));

            // F5 there goes on. A script that is saved in the one window runs in the game of the other.
            both.app().tools.debug.toggle_breakpoint(&file, line);
            keys_in(both.engine(), "F5");
            until(&mut both, "the game to go on", |app| !app.tools.debug.is_stopped());
            both.frames(2);
            assert_eq!(stop_shown(&mut both), None);
            both.app().with_mounted_editor(|code| {
                code.document_mut().move_to(TextPosition::new(line as usize, 1000), false);
                code.insert_text("\n        println(\"as it was saved\");");
            });
            both.frames(1);
            keys_in(&mut both.code, "Ctrl+S");
            until(&mut both, "the game to run the saved script", |app| {
                assert!(app.engine_has_child(), "the game ended: {}", said_by_the_game(app));
                said_by_the_game(app).contains("as it was saved")
            });

            // The workspace goes back with the game that runs in it, and out again.
            both.run("engine.pop_out");
            assert!(both.engine.is_none() && both.app().engine_active() && both.app().engine_has_child());
            both.run("engine.pop_out");
            until(&mut both, "the game to answer", |app| app.engine_is_connected());

            // Hex ends with its first window, and the game with it.
            assert!(both.code.0.close_requested(), "HexRS does not close");
            assert!(!both.app().engine_has_child(), "the game still runs");
        },
    );
}
