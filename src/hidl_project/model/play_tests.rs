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
