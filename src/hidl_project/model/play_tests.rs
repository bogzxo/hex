//! Every project the wizard makes is checked by `hidl` and played by the player, as they are
//! beside Hex, so that nobody's first game is one that doesn't start.
//!
//! Both programs are needed, see `built` in `session_tests`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output};
use std::time::{Duration, Instant};

use glam::Vec2;
use horizon::bridge::{BridgeMessage, InputEvent};

use super::{ProjectTemplate, TypingMode, scaffold_project};
use crate::app::session_tests::built;
use crate::engine::runtime::Runtime;

fn command(program: &str) -> Command {
    let mut command = horizon_tooling::process::hidden(built(program));
    command.env("HORIZON_WINDOW", "background");
    command
}

pub(crate) fn run(program: &str, args: &[&str]) -> Output {
    command(program).args(args).output().expect("it starts")
}

pub(crate) fn said(output: &Output) -> String {
    let text = |bytes| String::from_utf8_lossy(bytes).into_owned();
    text(&output.stdout) + &text(&output.stderr)
}

/// `hidl check` finds nothing in what Hex wrote.
#[track_caller]
pub(crate) fn is_in_order(file: &Path) {
    let check = run("hidl", &["check", &file.display().to_string()]);
    assert!(check.status.success() && !said(&check).contains("warning"), "{}\n{}", file.display(), said(&check));
}

/// Checks the project, and plays it if it is a game. Both have to find nothing wrong.
#[track_caller]
fn works(root: &Path) {
    let folder = root.display().to_string();
    is_in_order(root);
    // Whoever begins with it finds a test in it that passes. A finished game to take apart and a window have none yet.
    if ["scripts/Tests.hor", "tests"].iter().any(|tests| root.join(tests).exists()) {
        let tests = run("hidl", &["test", &folder]);
        assert!(tests.status.success() && said(&tests).contains(" passed"), "{folder}\n{}", said(&tests));
    }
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

pub(crate) struct Made(PathBuf);

impl Made {
    pub fn new(tag: &str) -> Self {
        let folder = std::env::temp_dir().join(format!("hex-play-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).expect("a temporary folder");
        Self(folder)
    }

    pub fn project(&self, template: ProjectTemplate, name: &str, typing: TypingMode) -> PathBuf {
        let made = scaffold_project(template, &self.0.join(name), name, "Starter", typing, "Aero Dark");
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
    for place in ["(0, 0.6, 2)", "(9, 0.6, 8)", "(-6, 2.6, -6)", "(4, 1.6, -3)", "(7, 2.6, -5)"] {
        assert_eq!(scene.matches(place).count(), 1, "{place}");
        scene = scene.replace(place, "(0, 1, 7)");
    }
    put(&root, "scenes/Main.scene.hor", &scene);
    let sinks = "once world.query(pickup).length == 0 {";
    let gate = read("scripts/Gate.hor").replace(sinks, &format!("when me.position.y < 0.8 {{ print(\"it opens\"); }}\n        {sinks}"));
    put(&root, "scripts/Gate.hor", &gate);
    let folder = root.display().to_string();
    let game = run("horizon-player", &["--project", &folder, "--headless-ticks", "60"]);
    assert!(said(&game).contains("it opens"), "{}", said(&game));
}

/// The hero begins beside the first coin.
#[test]
fn the_hero_of_the_2d_template_takes_coins() {
    let made = Made::new("coins");
    let root = made.project(ProjectTemplate::Scene2d, "Starter", TypingMode::Gradual);
    let change = |file: &str, old: &str, new: &str| {
        let text = fs::read_to_string(root.join(file)).expect(file);
        assert_eq!(text.matches(old).count(), 1, "{old}");
        put(&root, file, &text.replace(old, new));
    };
    change("scenes/Main.scene.hor", "position: (-16, -60)", "position: (-90, -60)");
    change("scripts/Coin.hor", "destroy(me);", "print(\"one is taken\"); destroy(me);");
    let folder = root.display().to_string();
    let said = said(&run("horizon-player", &["--project", &folder, "--headless-ticks", "60"]));
    assert_eq!(said.matches("one is taken").count(), 1, "{said}");
}

/// The body goes with what the player does: somebody holds the key to go on, and the one to run.
#[test]
fn the_player_of_the_3d_game_walks_with_its_legs() {
    let made = Made::new("legs");
    let root = made.project(ProjectTemplate::Scene3d, "Yard", TypingMode::Gradual);
    let mut script = fs::read_to_string(root.join("scripts/PlayerController.hor")).expect("the script");
    for (old, new) in [
        ("-input.axis(move_y)", "this.ticks > 40 ? -1 : 0"),
        ("input.held(sprint)", "this.ticks > 80"),
        ("    var pitch: f32", "    var ticks: int = 0;\n    var pitch: f32"),
        ("        this.look();\n", "        this.ticks += 1;\n        print($\"plays {nodes.Figure.animator.clip} \");\n        this.look();\n"),
    ] {
        assert_eq!(script.matches(old).count(), 1, "{old}");
        script = script.replace(old, new);
    }
    put(&root, "scripts/PlayerController.hor", &script);
    let folder = root.display().to_string();
    let game = run("horizon-player", &["--project", &folder, "--headless-ticks", "110"]);
    let said = said(&game);
    let mut from = 0;
    // `Locomotion3D` puts the clip there that does most of what one sees.
    for clip in ["plays idle ", "plays run ", "plays sprint "] {
        from += said[from..].find(clip).unwrap_or_else(|| panic!("no {clip}\n{said}"));
    }
    assert!(!said.contains("plays fall") && !said.contains("plays jump"), "{said}");
}

/// A prefab names the bone a thing hangs on, and a script gives it another one.
#[test]
fn a_thing_hangs_on_a_bone_of_the_player() {
    let made = Made::new("bone");
    let root = made.project(ProjectTemplate::Scene3d, "Yard", TypingMode::Gradual);
    let change = |file: &str, old: &str, new: &str| {
        let text = fs::read_to_string(root.join(file)).expect(file);
        assert_eq!(text.matches(old).count(), 1, "{old}");
        put(&root, file, &text.replace(old, new));
    };
    let animator = "Animator3D animator { clip: \"idle\" },";
    let hat = format!("{animator}\n        entity Hat {{ BoneAttachment3D grip {{ bone: \"Head\" }} }},");
    change("prefabs/player.prefab.hor", animator, &hat);
    let script = "scripts/PlayerController.hor";
    change(script, "    var pitch: f32", "    var ticks: int = 0;\n    var pitch: f32");
    let look = "        this.look();\n";
    let height = "print($\"height {nodes.Hat.world_position.y - me.position.y} \");";
    let moves = format!(
        "        if this.ticks > 0 || nodes.Hat.world_position.y - me.position.y > 1 {{ this.ticks += 1; }}\n        \
         if this.ticks == 30 {{ {height} }}\n        \
         if this.ticks == 31 {{ nodes.Hat.grip.bone = \"LeftFoot\"; }}\n        \
         if this.ticks == 40 {{ {height} }}\n{look}"
    );
    change(script, look, &moves);
    let folder = root.display().to_string();
    let checked = run("hidl", &["check", &folder]);
    assert!(checked.status.success(), "{}", said(&checked));
    // The hat waits for the bones, and those for the cook of the figure. The player holds the first tick back until the cook is
    // done, for up to 15 minutes, however slow an unoptimised build is.
    let mut heights: Vec<f32> = vec![];
    for ticks in ["100", "20000", "100000"] {
        let said = said(&run("horizon-player", &["--project", &folder, "--headless-ticks", ticks]));
        let numbers = said.split("height ").skip(1).map(|rest| rest.split_whitespace().next().unwrap().parse());
        heights = numbers.collect::<Result<_, _>>().expect(&said);
        if !heights.is_empty() {
            break;
        }
    }
    assert!(matches!(heights[..], [head, foot] if head > 1.3 && foot < 0.3), "{heights:?}");
}

/// What the guide says to type works in the project it says to make.
#[test]
fn the_scripts_of_the_guide_are_right() {
    let guide = crate::app::hidl_project::GUIDE_3D.replace("\r\n", "\n");
    let scripts: Vec<_> = guide.split("```hidl\n").skip(1).filter_map(|part| part.split("```").next()).collect();
    let [blend, sky, cellar, lift, door, menu, exit] = scripts[..] else { panic!("the guide has {} scripts", scripts.len()) };
    let made = Made::new("guide");
    let root = made.project(ProjectTemplate::Scene3d, "Yard", TypingMode::Gradual);
    put(&root, "scripts/Door.hor", &format!("namespace Starter;\n{door}"));
    put(&root, "scripts/Menu.hor", &format!("namespace Starter;\nbehaviour Menu {{\n{menu}}}\n"));
    put(&root, "scripts/Exit.hor", &format!("namespace Starter;\n{exit}"));
    put(&root, "scripts/Later.hor", &format!("namespace Starter;\nbehaviour Later {{\n    on ready {{\n        {blend}    }}\n}}\n"));
    put(&root, "scenes/cellar.scene.hor", &format!("scene 3d\nentity Sky {{\n    Later later {{}},\n{sky}}}\n{cellar}"));
    put(&root, "environments/after_the_rain.environment.hor", "environment AfterTheRain { weather: { clouds: 0.4, rain: 0 } }\n");
    put(&root, "environments/dark_cellar.environment.hor", include_str!("../../../assets/environments/places/dark_cellar.environment.hor"));
    put(&root, "scripts/Lift.hor", &lift.replace("namespace Yard", "namespace Starter"));
    let scene = root.join("scenes/Main.scene.hor");
    let text = fs::read_to_string(&scene).expect("the scene");
    let gate = "    Gate gate {},";
    assert_eq!(text.matches(gate).count(), 1);
    fs::write(&scene, text.replace(gate, "    Lift lift { height: 1 },")).expect("written");
    // The gate has no script then, which is what the guide's reader does with a block of their own, and nothing that a test could ask.
    fs::remove_file(root.join("scripts/Gate.hor")).expect("away");
    let tests = root.join("scripts/Tests.hor");
    let text = fs::read_to_string(&tests).expect("the tests");
    let of_the_gate = text.find("@scene(scenes.Main)\ntest \"the last coin opens the gate").expect("the test of the gate");
    fs::write(&tests, &text[..of_the_gate]).expect("written");
    works(&root);
}

/// The start screen shows it to somebody who sees HIDL for the first time.
#[test]
fn the_scripts_of_the_first_lesson_are_written_as_hidl_fmt_writes_them() {
    let made = Made::new("lesson");
    let root = made.project(ProjectTemplate::SampleSuperSolstice, "Lesson", TypingMode::Gradual);
    let checked = run("hidl", &["fmt", "--check", &root.join("scripts").display().to_string()]);
    assert!(checked.status.success(), "{}", said(&checked));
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

/// A game with its window, which stays behind the others, and the end of its bridge that Hex has.
struct Game {
    player: Child,
    link: Runtime,
    /// Where the hero is.
    hero: Vec2,
}

impl Game {
    fn start(root: &Path) -> Self {
        let link = Runtime::listen().expect("a port");
        let endpoint = link.endpoint().expect("a port");
        let mut command = command("horizon-player");
        command.args([
            "--project",
            &root.display().to_string(),
            "--bridge",
            &endpoint,
        ]);
        let player = command.spawn().expect("it starts");
        let mut game = Self {
            player,
            link,
            hero: Vec2::ZERO,
        };
        game.wait("the game", |game| game.link.connected());
        game
    }

    fn key(&mut self, key: &str, is_down: bool) {
        let event = match is_down {
            true => InputEvent::key_down(key, 0),
            false => InputEvent::key_up(key, 0),
        };
        let sent = self.link.send(&BridgeMessage::Input {
            events: vec![event],
        });
        assert!(sent, "the game takes a key");
    }

    fn wait(&mut self, what: &str, mut done: impl FnMut(&mut Self) -> bool) {
        let until = Instant::now() + Duration::from_secs(60);
        while !done(self) {
            let sample = self.link.poll();
            for change in sample
                .changes
                .iter()
                .flat_map(|all| all.as_array().into_iter().flatten())
            {
                let place = &change["properties"]["transform2D"]["position"];
                // Nothing else in this scene moves.
                if let (Some(x), Some(y)) = (place[0].as_f64(), place[1].as_f64()) {
                    self.hero = Vec2::new(x as f32, y as f32);
                }
            }
            assert!(
                Instant::now() < until,
                "waited for {what}, the hero is at {}",
                self.hero
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

impl Drop for Game {
    fn drop(&mut self) {
        let _ = self.player.kill();
        let _ = self.player.wait();
    }
}

#[test]
fn the_hero_of_the_2d_template_walks_and_jumps() {
    let made = Made::new("hero");
    let root = made.project(ProjectTemplate::Scene2d, "Starter", TypingMode::Gradual);
    // The coins turn, and here only the hero may move.
    let coin = fs::read_to_string(root.join("scripts/Coin.hor")).expect("the script of the coins");
    let turns = "me.scale = vec2(cos(this.time * 4), 1);";
    assert_eq!(coin.matches(turns).count(), 1);
    put(&root, "scripts/Coin.hor", &coin.replace(turns, ""));
    let mut game = Game::start(&root);
    // It falls from where the scene has it, onto the ground.
    game.wait("the ground", |game| game.hero.y < -63.9);
    let start = game.hero;
    game.key("D", true);
    game.wait("steps to the right", |game| game.hero.x > start.x + 40.0);
    game.key("D", false);
    game.key("A", true);
    game.wait("steps to the left", |game| game.hero.x < start.x);
    game.key("A", false);
    // The top of its jump is what the number in the scene makes of it, here some 98 pixels.
    game.key("Space", true);
    game.wait("a jump", |game| game.hero.y > start.y + 60.0);
    game.key("Space", false);
    game.wait("the ground again", |game| {
        (game.hero.y - start.y).abs() < 1.0
    });
}
