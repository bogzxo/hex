//! What a running game hears of scripts that go away or get another name.

use super::rights::game;
use super::*;

const TRIES: &str = "namespace Rights.Tries;\n\nbehaviour Tries() {\n    var ticks: int = 0;\n\n    on fixed_tick(dt) {\n        \
    this.ticks += 1;\n        if this.ticks % 10 == 0 {\n            print(word(this.ticks));\n        }\n    }\n}\n";
const WORD: &str = "namespace Rights.Tries;\n\nfunc word(ticks: int): text {\n    return $\"step {ticks}\";\n}\n";
const IDLE: &str = "namespace Rights.Tries;\n\nfunc idle(): int => 1\n";

fn steps(app: &HexApp) -> usize {
    said_by_the_game(app).matches("step ").count()
}

#[test]
fn a_running_game_hears_of_scripts_that_go_and_that_get_another_name() {
    alone("scripts::a_running_game_hears_of_scripts_that_go_and_that_get_another_name", &["hidl", "horizon-player"], |folder| {
        let project = folder.join("game");
        game(&project, "machine");
        let at = |name: &str| project.join("scripts").join(name);
        for (name, text) in [("Tries.hor", TRIES), ("Word.hor", WORD)] {
            fs::write(at(name), text).expect("a script");
        }
        let mut window = start(folder, &[&project.display().to_string()]);
        keys(&mut window, "F5");
        wait(&mut window, "the game", |app| steps(app) > 0);
        // The text of a script as the game runs it, an empty one for a script that is gone.
        let runs = |app: &HexApp, name: &str, text: &str| {
            app.engine_script_as_run(&format!("scripts/{name}"), &at(name)).as_deref() == Some(text)
        };
        let goes_on = |window: &mut Window, when: &str| {
            let before = steps(app(window));
            wait(window, when, |app| steps(app) > before + 2);
            assert!(app(window).engine_state.refused.is_empty(), "{when}");
        };
        // What is written there is noticed by the Code workspace, and by the Engine view while it is shown.
        for (old, new, in_the_engine) in [("Word.hor", "Speech.hor", false), ("Speech.hor", "Word.hor", true)] {
            if in_the_engine {
                app(&mut window).engine_enter();
                window.frame();
            }
            // Both names at once would be the same function twice, which the game refuses.
            fs::rename(at(old), at(new)).expect("another name");
            wait(&mut window, "the new name", |app| {
                assert!(app.engine_state.refused.is_empty(), "{:?}", app.engine_state.refused);
                runs(app, old, "") && runs(app, new, WORD)
            });
            goes_on(&mut window, "with the new name");

            // One that nobody needs comes and goes.
            fs::write(at("Idle.hor"), IDLE).expect("a script");
            wait(&mut window, "one more", |app| {
                app.engine_state.sent_scripts.get("scripts/Idle.hor").is_some_and(|text| text == IDLE)
            });
            wait(&mut window, "one more in the game", |app| runs(app, "Idle.hor", IDLE));
            fs::remove_file(at("Idle.hor")).expect("it is there");
            wait(&mut window, "one less", |app| runs(app, "Idle.hor", ""));
            goes_on(&mut window, "without it");

            // Without one that is needed it goes on with what it has, says so, and takes it when it is back.
            fs::remove_file(at(new)).expect("it is there");
            wait(&mut window, "the reason", |app| !app.engine_state.refused.is_empty());
            let before = steps(app(&mut window));
            wait(&mut window, "Running old scripts", |app| steps(app) > before + 2);
            fs::write(at(new), WORD).expect("a script");
            wait(&mut window, "it again", |app| app.engine_state.refused.is_empty());
            goes_on(&mut window, "with all of them");
        }

        // Who looks at the folder may have seen only the new name, because somebody else told of the script before.
        fs::rename(at("Word.hor"), at("Speech.hor")).expect("another name");
        app(&mut window).engine_follow_scripts(vec![(at("Speech.hor"), Some(WORD.to_owned()))]);
        wait(&mut window, "the new name alone", |app| {
            assert!(app.engine_state.refused.is_empty(), "{:?}", app.engine_state.refused);
            runs(app, "Word.hor", "") && runs(app, "Speech.hor", WORD)
        });
        assert!(app(&mut window).engine_has_child());
        end(window);
    });
}
