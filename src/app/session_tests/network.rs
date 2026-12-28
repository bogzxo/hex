//! A game that asks for the network waits for the yes to its folder, whichever way it is started, and one that doesn't ask starts at
//! once.

use horizon_ui::Action;
use horizon_ui::dialogs::Dialog;

use super::rights::{game, script};
use super::*;
use crate::app::engine_window_tests::Both;

/// A game whose scripts may use the network, in the folder that the test may write to.
fn with_the_network(folder: &Path) -> PathBuf {
    let project = folder.join("a game");
    game(&project, "machine");
    script(&project, "print(\"ready\")", "this.ticks += 1");
    let manifest = project.join("project.hor");
    let text = fs::read_to_string(&manifest).expect("the project");
    let asks = text.replacen("    typing: checked,\n", "    typing: checked,\n    uses: [net],\n", 1);
    assert_ne!(asks, text);
    fs::write(manifest, asks).expect("written");
    project
}

/// The question is there, says what it is about and where, and neither answer stands out.
fn asks(hex: &mut HexApp, project: &Path, how: &str) {
    let asked = hex.asked().unwrap_or_else(|| panic!("{how} asks nothing, {}", hex.shell_said()));
    assert!(asked.starts_with("This game can access the network\n"), "{how}: {asked}");
    assert!(asked.contains(&project.display().to_string()), "{how}: {asked}");
    assert!(!hex.engine_has_child(), "{how}");
}

fn nothing_started(hex: &mut HexApp, project: &Path, how: &str) {
    assert!(hex.asked().is_none() && !hex.engine_has_child() && !hex.tools.policy.trusts(project), "{how}");
    assert_eq!(hex.status_info().message, "The game wasn't started.", "{how}");
}

#[test]
fn a_game_with_the_network_asks_before_it_starts_however_that_is() {
    alone("network::a_game_with_the_network_asks_before_it_starts_however_that_is", &["hidl", "horizon-player"], |folder| {
        let project = with_the_network(folder);
        let mut window = start(folder, &[&project.display().to_string()]);
        app(&mut window).dispatch(AppAction::OpenFile(project.join("scripts/Tries.hor")));
        window.frame();
        let says_no = |window: &mut Window, how: &str, answer: Key| {
            window.frame();
            window.frame();
            asks(app(window), &project, how);
            window.key(answer, None);
            for _ in 0..10 {
                window.frame();
            }
            nothing_started(app(window), &project, how);
        };
        // From the text of a script, with and without the debugger. Nothing runs that Ctrl+Shift+F5 could start again.
        for keys_there in ["F5", "Ctrl+F5"] {
            app(&mut window).engine_leave();
            window.frame();
            assert!(!app(&mut window).engine_active());
            keys(&mut window, keys_there);
            says_no(&mut window, keys_there, Key::Enter);
        }
        // From the workspace of the Engine: its keys, its commands, its buttons, and a marker.
        app(&mut window).dispatch(AppAction::OpenFile(project.join("scenes/Main.scene.hor")));
        app(&mut window).engine_enter();
        window.frame();
        for keys_there in ["F5", "Ctrl+F5"] {
            keys(&mut window, keys_there);
            says_no(&mut window, keys_there, Key::Escape);
        }
        for command in ["engine.run", "engine.run_game"] {
            app(&mut window).dispatch(AppAction::RunCommand(command.to_owned()));
            says_no(&mut window, command, Key::Enter);
        }
        for button in ["engine:run", "engine:run_game", "engine:run_from:Start"] {
            app(&mut window).engine_workspace_action(&Action::Custom(button.to_owned()));
            says_no(&mut window, button, Key::Enter);
        }

        // The yes holds for the folder, so it is asked for once.
        keys(&mut window, "F5");
        window.frame();
        asks(app(&mut window), &project, "the last time");
        app(&mut window).answer("Trust and Play");
        wait(&mut window, "the game", |app| app.engine_has_child() && said_by_the_game(app).contains("ready"));
        assert!(app(&mut window).tools.policy.trusts(&project));
        keys(&mut window, "Shift+F5");
        wait(&mut window, "its end", |app| !app.engine_has_child() && !app.engine_is_ending());
        keys(&mut window, "F5");
        wait(&mut window, "the game once more", |app| app.engine_has_child());
        assert_eq!(app(&mut window).asked(), None);

        // Without the trust a game that runs isn't started again.
        app(&mut window).tools_untrust_workspace();
        keys(&mut window, "Ctrl+Shift+F5");
        wait(&mut window, "the question", |app| app.asked().is_some());
        says_no(&mut window, "again", Key::Enter);
        end(window);
    });
}

#[test]
fn the_window_of_the_engine_asks_for_the_network_itself() {
    alone("network::the_window_of_the_engine_asks_for_the_network_itself", &["hidl", "horizon-player"], |folder| {
        let project = with_the_network(folder);
        let options = parse_args([project.display().to_string()].into_iter(), folder).expect("arguments");
        let mut both = Both::with(HexApp::new(options), folder.to_path_buf());
        both.app().dispatch(AppAction::OpenFile(project.join("scenes/Main.scene.hor")));
        both.frames(2);
        both.run("engine.pop_out");
        press(both.engine(), parse_chord("F5").expect("keys").first);
        both.frames(3);
        asks(&mut both.app(), &project, "F5 there");
        // It is where the key was pressed, over the scene.
        let is_there = |both: &mut Both| {
            let app = both.app();
            let out = app.engine_state.out.as_ref().expect("the window");
            out.ui.roots().iter().any(|id| out.ui.get::<Dialog>(*id).is_some())
        };
        assert!(is_there(&mut both));
        both.engine().key(Key::Enter, None);
        both.frames(10);
        nothing_started(&mut both.app(), &project, "Enter there");

        press(both.engine(), parse_chord("F5").expect("keys").first);
        both.frames(3);
        both.app().answer("Trust and Play");
        let until = Instant::now() + LONG;
        while !both.app().engine_has_child() {
            assert!(Instant::now() < until, "no game, {}", both.app().shell_said());
            both.frames(1);
        }
        assert!(both.app().tools.policy.trusts(&project) && both.engine.is_some());
        assert!(both.code.0.close_requested(), "Hex does not close");
    });
}
