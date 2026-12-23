//! Every project the wizard makes is checked by `hidl` and played by the player, as they are
//! beside Hex, so that nobody's first game is one that doesn't start.
//!
//! Both programs of this build are needed, see `session_tests`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

use super::{ProjectTemplate, TypingMode, scaffold_project};
use crate::app::session_tests::built;

fn run(program: &str, args: &[&str]) -> Output {
    let name = format!("{program}{}", std::env::consts::EXE_SUFFIX);
    let own = std::env::current_exe().expect("this program");
    let exe = built(&own, &name).unwrap_or_else(|| panic!("{name} is not built, see above"));
    let mut command = horizon_tooling::process::hidden(&exe);
    command.args(args).env("HORIZON_WINDOW", "background");
    command.output().expect("it starts")
}

fn said(output: &Output) -> String {
    let text = |bytes| String::from_utf8_lossy(bytes).into_owned();
    text(&output.stdout) + &text(&output.stderr)
}

/// Checks the project, and plays it if it is a game. Both have to find nothing wrong.
#[track_caller]
fn works(root: &Path) {
    let folder = root.display().to_string();
    let check = run("hidl", &["check", &folder]);
    assert!(check.status.success(), "{folder}\n{}", said(&check));
    let manifest = fs::read_to_string(root.join("project.hor")).expect("project.hor");
    if manifest.contains("entry_scene:") {
        let game = run(
            "horizon-player",
            &["--project", &folder, "--headless-ticks", "60"],
        );
        let said = said(&game);
        assert!(game.status.success(), "{folder}\n{said}");
        assert!(
            said.contains("and ran 60 headless ticks"),
            "{folder}\n{said}"
        );
        for bad in ["error", "fault", "R0", "not used"] {
            assert!(!said.contains(bad), "{folder} says {bad}\n{said}");
        }
    }
}

struct Made(PathBuf);

impl Made {
    fn new(tag: &str) -> Self {
        let folder = std::env::temp_dir().join(format!("hex-play-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).expect("a temporary folder");
        Self(folder)
    }

    fn project(&self, template: ProjectTemplate, name: &str, typing: TypingMode) -> PathBuf {
        let made = scaffold_project(template, &self.0, name, "Starter", typing, "Aero Dark");
        made.expect("a project").0
    }
}

impl Drop for Made {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn put(root: &Path, path: &str, text: &str) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().expect("a folder")).expect("a folder");
    fs::write(path, text).expect("a file");
}

#[test]
fn every_template_is_checked_and_played() {
    let made = Made::new("templates");
    for template in ProjectTemplate::ALL {
        for typing in TypingMode::ALL {
            let name = format!("{template:?} {}", typing.as_str());
            let root = made.project(template, &name, typing);
            works(&root);
            let does = match template {
                ProjectTemplate::CliScript => "run",
                ProjectTemplate::Library => "test",
                // One that opens a window, and a game, which the player has run.
                _ => continue,
            };
            let output = run("hidl", &[does, &root.display().to_string()]);
            assert!(output.status.success(), "{name}\n{}", said(&output));
        }
    }
}

/// The player begins on all five coins. They have to be taken and the gate has to go down.
#[test]
fn the_last_coin_opens_the_gate_of_the_3d_game() {
    let made = Made::new("gate");
    let root = made.project(ProjectTemplate::Scene3d, "Yard", TypingMode::Gradual);
    let read = |file: &str| fs::read_to_string(root.join(file)).expect(file);
    let mut scene = read("scenes/Main.scene.hor");
    for place in ["(0, 1, 2)", "(9, 1, 8)", "(-6, 3, -6)", "(4, 2, -3)", "(7, 3, -5)"] {
        assert_eq!(scene.matches(place).count(), 1, "{place}");
        scene = scene.replace(place, "(0, 1, 7)");
    }
    put(&root, "scenes/Main.scene.hor", &scene);
    let sinks = "this.sunk += this.speed * dt;";
    let gate = read("scripts/Gate.hor").replace(sinks, &format!("{sinks} if (this.sunk > 0.5) print(\"it opens\");"));
    put(&root, "scripts/Gate.hor", &gate);
    let folder = root.display().to_string();
    let game = run("horizon-player", &["--project", &folder, "--headless-ticks", "60"]);
    assert!(said(&game).contains("it opens"), "{}", said(&game));
}

/// What the guide says to type works in the project it says to make.
#[test]
fn the_script_of_the_guide_is_right() {
    let guide = crate::app::hidl_project::GUIDE_3D.replace("\r\n", "\n");
    let scripts: Vec<_> = guide.split("```hidl\n").skip(1).filter_map(|part| part.split("```").next()).collect();
    assert_eq!(scripts.len(), 1);
    let made = Made::new("guide");
    let root = made.project(ProjectTemplate::Scene3d, "Yard", TypingMode::Gradual);
    put(&root, "scripts/Lift.hor", &scripts[0].replace("namespace Yard", "namespace Starter"));
    let scene = root.join("scenes/Main.scene.hor");
    let text = fs::read_to_string(&scene).expect("the scene");
    let gate = "    Gate gate {},";
    assert_eq!(text.matches(gate).count(), 1);
    fs::write(&scene, text.replace(gate, "    Lift lift { height: 1 },")).expect("written");
    // The gate has no script then, which is what the guide's reader does with a block of their own.
    fs::remove_file(root.join("scripts/Gate.hor")).expect("away");
    works(&root);
}

#[test]
fn every_sample_is_checked_and_played() {
    let made = Made::new("samples");
    for template in ProjectTemplate::SAMPLES {
        works(&made.project(template, &format!("{template:?}"), TypingMode::Gradual));
    }
}

/// The game in `dist` is an older one, whose scripts say something else or are broken by now.
#[test]
fn what_was_published_or_built_is_not_part_of_the_game() {
    let made = Made::new("published");
    let root = made.project(ProjectTemplate::Scene2d, "Starter", TypingMode::Gradual);
    let world = fs::read_to_string(root.join("scripts/WorldGen.hor")).expect("the script");
    let folders = [
        "dist/windows-x64/Starter",
        "dist",
        "target/old",
        "Build",
        ".hex/old",
        "out",
    ];
    for folder in folders {
        put(&root, &format!("{folder}/scripts/WorldGen.hor"), &world);
        put(
            &root,
            &format!("{folder}/scripts/Broken.hor"),
            "namespace Starter;\nfunc broken( {",
        );
        put(
            &root,
            &format!("{folder}/scenes/Main.scene.hor"),
            "scene Main { broken",
        );
    }
    // One with a project of its own in the middle of this one.
    put(
        &root,
        "tools/maker/project.hor",
        "project { name: \"Maker\", namespace: Starter }",
    );
    put(&root, "tools/maker/WorldGen.hor", &world);
    works(&root);
}

/// Names are found wherever the files of a namespace are and in whatever order they come.
#[test]
fn scripts_find_each_other_in_any_order_and_folder() {
    let made = Made::new("order");
    let root = made.project(ProjectTemplate::Scene2d, "Starter", TypingMode::Gradual);
    let uses = "func half(level: Level): Level => Level { depth: level.depth / LEVELS };\n\
                func deepest(): int => half(Level { depth: 8 }).depth;\n";
    let has = "struct Level {\n    depth: int\n}\nvar LEVELS = 2;\n";
    // Before `horizon.hor`, which the player adds, and behind it. One says no namespace.
    put(&root, "Again.hor", &format!("namespace Starter;\n{uses}"));
    put(&root, "zone/Zone.hor", has);
    works(&root);
}
