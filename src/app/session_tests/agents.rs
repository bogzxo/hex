//! The tools for agents, called through the pipe as `hex --mcp` does it, while the window goes on as it does for a person.

use horizon_agent::{Answer, Cancel, Door, link};
use serde_json::{Value, json};

use super::*;
use crate::agentic::driver::ToolsAccess;
use crate::agentic::lasting::tests::StandIn;
use crate::agentic::model::{ChatState, PermissionMode, ProviderInfo, ProviderKind, ProviderStatus, Role};
use crate::app::by_hand::Kind;

/// The first start of a game may take a while on a slow computer.
const PATIENT: Duration = Duration::from_secs(300);

/// Goes ten steps from door to door, and there are only three of them.
const WALKER: &str = r#"namespace Runner.Walker;

behaviour Walker() {
    var steps: int = 0;
    var passed: int = 0;
    var doors: list<int> = [10, 20, 30];

    on fixed_tick(dt) {
        if (input.axis(move_x) > 0.5) {
            this.steps += 1;
            if (this.steps % 10 == 0) {
                let door = this.doors[this.passed];
                this.passed += 1;
                println($"door {door}");
            }
        }
    }
}
"#;
const NEXT_DOOR: &str = "let door = this.doors[this.passed];";
const REPAIRED: &str = "let door = this.doors[this.passed % this.doors.length];";

pub(super) fn put(root: &Path, path: &str, text: &str) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().expect("a folder")).expect("a folder");
    fs::write(path, text).expect("a file");
}

fn runner(root: &Path) {
    put(
        root,
        "project.hor",
        "project {\n    name: \"Runner\",\n    namespace: Runner,\n    version: 0.1.0,\n    entry: Runner.Game.main,\n    typing: checked,\n    \
         entry_scene: \"scenes/Main.scene.hor\",\n}\n",
    );
    put(root, "scripts/Game.hor", "namespace Runner.Game;\n\nfunc main(): int => 0\n");
    put(root, "scripts/Walker.hor", WALKER);
    put(root, "scenes/Main.scene.hor", "scene 2d\n\nentity Camera {\n    Camera2D view { active: true, viewport: (480, 270) },\n}\n\nentity Hero {\n    Walker walker {},\n}\n");
}

/// A chat, and the way to the tools for the program behind it.
pub(super) struct Agent {
    pub(super) chat: u64,
    access: ToolsAccess,
    folder: PathBuf,
}

impl Agent {
    pub(super) fn new(window: &mut Window, folder: &Path, mode: PermissionMode) -> Self {
        let app = app(window);
        let chat = app.agentic_state.fleet.new_chat(ProviderKind::ClaudeCode, 0);
        app.agentic_state.fleet.chat_mut(chat).expect("a chat").mode = mode;
        let access = app.agent_tools_access(chat, mode).expect("a way to the tools");
        // The gate learns the mode of the chat once a frame.
        window.frame();
        Self { chat, access, folder: folder.to_path_buf() }
    }

    /// Calls a tool and lets the window go on until there is an answer.
    pub(super) fn asks(&self, window: &mut Window, tool: &str, arguments: Value, mut meanwhile: impl FnMut(&mut HexApp)) -> Answer {
        let Value::Object(asked) = arguments.clone() else { panic!("arguments are an object") };
        let (address, ticket, folder, name) = (self.access.address.clone(), self.access.ticket.clone(), self.folder.clone(), tool.to_owned());
        let call = std::thread::spawn(move || link::call(&address, &ticket, &folder, &name, asked, &Cancel::default()));
        let until = Instant::now() + PATIENT;
        while !call.is_finished() {
            assert!(Instant::now() < until, "waited for {tool} {arguments}");
            meanwhile(app(window));
            window.frame();
            std::thread::sleep(Duration::from_millis(2));
        }
        let answer = call.join().expect("no panic").expect("an answer");
        println!("> {tool} {arguments}\n{}{}\n", if answer.failed { "FAILED " } else { "" }, answer.said());
        answer
    }

    /// Calls a tool that has to work.
    #[track_caller]
    pub(super) fn call(&self, window: &mut Window, tool: &str, arguments: Value) -> String {
        let answer = self.asks(window, tool, arguments, |_| {});
        assert!(!answer.failed, "{tool}: {}", answer.said());
        answer.said()
    }
}

/// Presses `Allow` on each card, only not for commands that a program would run beside the tools of Hex.
fn allows(app: &mut HexApp) {
    if let Some(asks) = app.chat_questions().first() {
        app.chat_answers(asks.number, if asks.kind == Kind::Command { asks.answers.len() - 1 } else { 0 });
    }
}

#[track_caller]
pub(super) fn says(answer: &str, parts: &[&str]) {
    for part in parts {
        assert!(answer.contains(part), "no {part:?} in:\n{answer}");
    }
}

pub(super) fn open(folder: &Path) -> (Window, PathBuf) {
    let project = folder.join("game");
    if !project.exists() {
        runner(&project);
    }
    let mut window = start(folder, &[&project.display().to_string()]);
    app(&mut window).tools.policy.set_trust(&project, true);
    window.frame();
    (window, project)
}

/// Ends a program as if it had crashed.
fn kill(process: u32) {
    let number = process.to_string();
    let ended = match cfg!(windows) {
        true => horizon_tooling::process::hidden("taskkill").args(["/F", "/PID", &number]).status(),
        false => horizon_tooling::process::hidden("kill").args(["-9", &number]).status(),
    };
    assert!(ended.expect("a way to end it").success());
}

#[test]
fn an_agent_finds_the_reason_of_a_crash_and_repairs_it() {
    alone("agents::an_agent_finds_the_reason_of_a_crash_and_repairs_it", &["hidl", "horizon-player"], |folder| {
        let (mut window, project) = open(folder);
        let window = &mut window;
        let agent = Agent::new(window, &project, PermissionMode::Bypass);
        says(&agent.call(window, "play", json!({ "do": "start" })), &["Your game of scenes/Main.scene.hor", "tick 0"]);
        let walks = |ticks: u32| json!({ "events": [{ "at": 0, "for": ticks, "action": "move_x", "value": 1.0 }], "ticks": ticks + 5, "read": ["scene.Hero.walker.steps"] });
        says(&agent.call(window, "send_input", walks(25)), &["tick 30", "door 10", "door 20", "25"]);

        // One may look at what was, and change nothing by it.
        says(&agent.call(window, "time_travel", json!({ "do": "who_changed", "expression": "scene.Hero.walker.passed" })), &["from 1 to 2", "scripts/Walker.hor:13", "this.passed += 1"]);
        says(&agent.call(window, "time_travel", json!({ "do": "status" })), &["tick 30"]);
        says(&agent.call(window, "time_travel", json!({ "do": "back", "ticks": 10 })), &["tick 20"]);
        says(&agent.call(window, "evaluate", json!({ "code": "scene.Hero.walker.steps" })), &["20"]);
        says(&agent.call(window, "time_travel", json!({ "do": "to", "tick": 30 })), &["tick 30"]);

        // Nobody has to ask for what is known of it.
        says(&agent.call(window, "send_input", walks(20)), &["A fault stopped it", "scripts/Walker.hor:12", "this.doors[this.passed]", "What was pressed before it", "call crash with try_again"]);
        says(&agent.call(window, "crash", json!({})), &["scripts/Walker.hor:12", "this.doors[this.passed]", "What was pressed before it", "move_x"]);
        says(&agent.call(window, "crash", json!({ "do": "try_again" })), &["NOT REPAIRED", "in the same tick"]);
        says(&agent.call(window, "crash", json!({ "do": "make_test", "name": "the fourth door" })), &["test \"the fourth door\"", "CrashTests.hor", "input.press(move_x)"]);
        let answer = agent.asks(window, "run_tests", json!({ "name": "fourth door" }), |_| {});
        says(&answer.said(), &["the fourth door", "failed"]);

        agent.call(window, "edit_file", json!({ "path": "scripts/Walker.hor", "edits": [{ "old": NEXT_DOOR, "new": REPAIRED }] }));
        says(&agent.call(window, "crash", json!({ "do": "try_again" })), &["PASSED"]);
        says(&agent.call(window, "run_tests", json!({ "name": "fourth door" })), &["1 passed"]);
        says(&agent.call(window, "send_input", walks(20)), &["door 20"]);
        says(&agent.call(window, "play", json!({ "do": "stop" })), &["over"]);
        assert!(fs::read_to_string(project.join("scripts/Walker.hor")).expect("the script").contains(REPAIRED));
    });
}

/// A scene named with `run`, more ticks than a game takes at once, and values of the past, each in the one call that somebody would try.
/// Agents ask for several things in one message, and nobody waits for a file until long tests are through.
#[test]
fn files_are_read_while_tests_run() {
    alone("agents::files_are_read_while_tests_run", &["hidl"], |folder| {
        let (mut window, project) = open(folder);
        let window = &mut window;
        put(&project, "scripts/Sum.hor", "namespace Runner.Sum;\n\ntest \"a long sum\" {\n    var sum = 0;\n    for i in 0..5000000 {\n        sum += i % 2;\n    }\n    assert sum == 2500000;\n}\n");
        let agent = Agent::new(window, &project, PermissionMode::Bypass);
        let (access, of) = (agent.access.clone(), project.clone());
        let tests = std::thread::spawn(move || {
            let Value::Object(asked) = json!({ "name": "a long sum" }) else { unreachable!() };
            link::call(&access.address, &access.ticket, &of, "run_tests", asked, &Cancel::default())
        });
        let read = agent.call(window, "read_file", json!({ "paths": ["scripts/Walker.hor", "scenes/*.hor", "scripts/Sum.hor"] }));
        says(&read, &[NEXT_DOOR, "Camera2D view", "a long sum"]);
        assert!(!tests.is_finished(), "the files came after the tests");
        wait(window, "the tests", |_| tests.is_finished());
        says(&tests.join().expect("no panic").expect("an answer").said(), &["1 passed"]);
    });
}

#[test]
fn an_agent_plays_a_scene_for_as_long_as_it_says() {
    alone("agents::an_agent_plays_a_scene_for_as_long_as_it_says", &["hidl", "horizon-player"], |folder| {
        let (mut window, project) = open(folder);
        let window = &mut window;
        // It never asks the person, neither for playing nor for reading.
        let agent = Agent::new(window, &project, PermissionMode::Judged);
        let steps = ["scene.Hero.walker.steps"];
        let scene = "scenes/Main.scene.hor";
        let begun = agent.call(window, "play", json!({ "do": "run", "scene": scene, "ticks": 90, "read": steps }));
        says(&begun, &["Your game of scenes/Main.scene.hor", "tick 90", "scene.Hero.walker.steps = 0"]);
        assert!(!begun.contains("anew"), "{begun}");
        says(&agent.call(window, "play", json!({ "do": "run", "scene": scene, "ticks": 5 })), &["It began anew", "tick 5,"]);
        let long = agent.call(window, "play", json!({ "do": "run", "ticks": 40_000, "every": 10_000, "read": steps }));
        says(&long, &["tick 40005,", "\n5 | 0", "\n10005 | 0", "\n40005 | 0"]);
        assert_eq!(long.lines().filter(|line| line.ends_with(" | 0")).count(), 5, "{long}");

        let walk = json!({ "events": [{ "at": 0, "for": 15, "action": "move_x", "value": 1.0 }], "ticks": 20, "read": steps });
        says(&agent.call(window, "send_input", walk), &["tick 40025", "= 15"]);
        says(&agent.call(window, "time_travel", json!({ "do": "back", "ticks": 10, "read": steps })), &["tick 40015", "scene.Hero.walker.steps = 10"]);
        says(&agent.call(window, "evaluate", json!({ "code": "[scene.Hero.walker.steps, scene.Hero.walker.passed]" })), &["[10, 1]"]);
        says(&agent.call(window, "play", json!({ "do": "stop" })), &["over"]);
    });
}

/// The game says that it stands at a breakpoint before its debugger does, and the next question has its answer all the same.
#[test]
fn an_agent_stops_its_game_at_a_line_and_reads_at_once() {
    alone("agents::an_agent_stops_its_game_at_a_line_and_reads_at_once", &["hidl", "horizon-player"], |folder| {
        let (mut window, project) = open(folder);
        let window = &mut window;
        let agent = Agent::new(window, &project, PermissionMode::Bypass);
        agent.call(window, "play", json!({ "do": "start" }));
        agent.call(window, "debug", json!({ "do": "break", "path": "scripts/Walker.hor", "line": 13 }));
        says(&agent.call(window, "debug", json!({ "do": "attach" })), &["has a debugger now", "send_input"]);
        for passed in ["0", "1"] {
            agent.call(window, "send_input", json!({ "events": [{ "for": 15, "action": "move_x", "value": 1.0 }], "ticks": 15 }));
            says(&agent.call(window, "debug", json!({ "do": "read", "expressions": ["this.passed"] })), &["this.passed", &format!("= {passed}")]);
            says(&agent.call(window, "debug", json!({ "do": "read" })), &["stands still at scripts/Walker.hor:13"]);
            agent.call(window, "debug", json!({ "do": "continue", "ticks": 0 }));
        }
        agent.call(window, "debug", json!({ "do": "stop" }));
        says(&agent.call(window, "play", json!({ "do": "stop" })), &["over"]);
    });
}

/// Which function of its scripts costs a game the most is counted over many ticks, and the game goes on from there.
#[test]
fn an_agent_measures_the_scripts_of_a_running_game() {
    alone("agents::an_agent_measures_the_scripts_of_a_running_game", &["hidl", "horizon-player"], |folder| {
        let (mut window, project) = open(folder);
        let window = &mut window;
        let agent = Agent::new(window, &project, PermissionMode::Bypass);
        // It begins the game when none runs.
        for _ in 0..2 {
            says(&agent.call(window, "measure", json!({ "ticks": 40 })), &["over 40 ticks", "for each tick", "at scripts/Walker.hor:", "Lines that ran most often"]);
        }
        says(&agent.call(window, "play", json!({ "do": "run", "ticks": 1, "read": ["scene.Hero.position"] })), &["tick 81"]);

        // One that stands in a script says so.
        agent.call(window, "debug", json!({ "do": "break", "path": "scripts/Walker.hor", "line": 13 }));
        agent.call(window, "debug", json!({ "do": "attach" }));
        agent.call(window, "send_input", json!({ "events": [{ "for": 15, "action": "move_x", "value": 1.0 }], "ticks": 15 }));
        let refused = agent.asks(window, "measure", json!({ "ticks": 40 }), |_| {});
        assert!(refused.failed, "{}", refused.said());
        says(&refused.said(), &["stands still in a script", "scripts/Walker.hor:13"]);
        agent.call(window, "debug", json!({ "do": "stop" }));
        says(&agent.call(window, "play", json!({ "do": "stop" })), &["over"]);
    });
}

/// A row of clicks in one call, on parts by their name, their text or what stands in an empty field, although the layout only comes
/// with the first tick.
#[test]
fn an_agent_goes_through_a_menu_in_one_call() {
    alone("agents::an_agent_goes_through_a_menu_in_one_call", &["hidl", "horizon-player"], |folder| {
        let (mut window, project) = open(folder);
        let window = &mut window;
        put(&project, "scenes/Menu.scene.hor", "scene 2d\n\nentity Menu {\n    Camera2D view { active: true, viewport: (960, 600) },\n    CanvasLayer page { layout: \"layouts/menu.layout.hor\" },\n    Menu menu {},\n}\n");
        put(
            &project,
            "layouts/menu.layout.hor",
            "layout\n\nstack page {\n    anchor: top,\n    spacing: 10,\n    textbox search { text: scene.Menu.menu.words, placeholder: \"Look for\", on_changed: \"search\" },\n    \
             for row in scene.Menu.menu.rows {\n        button remove { label: \"Remove\", on_pressed: $\"remove {row}\" },\n    },\n    button undo { label: \"Undo\", on_pressed: \"undo\" },\n}\n",
        );
        put(
            &project,
            "scripts/Menu.hor",
            "namespace Runner.Menu;\n\nbehaviour Menu() {\n    var words: text = \"\";\n    var rows: list<int> = [0, 1, 2];\n    var pressed: text = \"\";\n\n    \
             func on_changed(name, value) {\n        this.words = value;\n    }\n\n    func on_pressed(name) {\n        this.pressed = $\"{this.pressed}, {name}\";\n    }\n}\n",
        );
        let agent = Agent::new(window, &project, PermissionMode::Bypass);
        says(&agent.asks(window, "crash", json!({}), |_| {}).said(), &["No game runs, neither yours nor the person's", "send_input"]);
        agent.call(window, "play", json!({ "do": "start", "scene": "scenes/Menu.scene.hor" }));
        let row = json!([{ "click_on": "look for" }, { "text": "tea" }, { "click_on": "remove#2" }, { "click_on": "Remove#3" }, { "click_on": "undo" }, { "key": "Space", "for": 4 }]);
        let read = json!(["scene.Menu.menu.words", "scene.Menu.menu.pressed"]);
        let said = agent.call(window, "send_input", json!({ "events": row, "one_by_one": true, "read": read }));
        says(&said, &["tick | scene.Menu.menu.words | scene.Menu.menu.pressed", ", remove 1, remove 2, undo", "Held and let go again: Space for 4 ticks."]);
        let rows: Vec<&str> = said.lines().filter(|line| line.contains(" | ") && !line.starts_with("tick")).collect();
        assert!(rows.len() == 6 && !rows[0].contains("tea") && rows[1].contains("tea") && !rows[1].contains("remove") && !rows[2].contains("remove 2"), "{rows:?}");

        // What isn't there is said at once if it should be clicked at once, and otherwise when its time has come.
        let missing = |at: u32| json!({ "events": [{ "at": at, "click_on": "Redo" }] });
        let parts = ["there is no entity `Redo`", "search \"tea\"", "remove \"Remove\" (3 of them)", "undo \"Undo\""];
        let refused = agent.asks(window, "send_input", missing(0), |_| {});
        assert!(refused.failed);
        says(&refused.said(), &parts);
        let late = agent.call(window, "send_input", missing(3));
        says(&late, &parts);
        says(&late, &["It stopped there, because"]);
        says(&agent.call(window, "send_input", json!({ "events": [], "ticks": 5 })), &["tick "]);
    });
}

#[test]
fn a_game_whose_program_ended_is_played_again() {
    alone("agents::a_game_whose_program_ended_is_played_again", &["hidl", "horizon-player"], |folder| {
        let (mut window, project) = open(folder);
        let window = &mut window;
        let agent = Agent::new(window, &project, PermissionMode::Bypass);
        agent.call(window, "play", json!({ "do": "start" }));
        agent.call(window, "send_input", json!({ "events": [{ "at": 70, "for": 12, "action": "move_x", "value": 1.0 }], "ticks": 90 }));
        kill(app(window).agent_tools_process(agent.chat).expect("a game"));
        let told = agent.call(window, "crash", json!({}));
        says(&told, &["The program of your game has ended by itself", "scenes/Main.scene.hor", "tick 70: move_x", "tick 82: nothing", "try_again"]);
        says(&agent.call(window, "crash", json!({ "do": "try_again" })), &["PASSED", "Your game stands at"]);
        says(&agent.call(window, "evaluate", json!({ "code": "scene.Hero.walker.steps" })), &["12"]);
        agent.call(window, "play", json!({ "do": "stop" }));

        // The same with the game of the person, who pressed nothing.
        app(window).dispatch(AppAction::RunCommand("engine.run".to_owned()));
        window.frame();
        wait(window, "the game to answer", |app| app.engine_is_connected());
        for _ in 0..200 {
            window.frame();
            std::thread::sleep(Duration::from_millis(10));
        }
        let kept = project.join(".hex/cache/last_run/inputs.jsonl");
        assert!(kept.is_file(), "what is pressed is kept");
        kill(app(window).engine_child_id().expect("a game"));
        wait(window, "the end of the game", |app| !app.engine_has_child());
        says(&agent.call(window, "crash", json!({})), &["The program of the person's game has ended by itself", "Nothing was pressed."]);
        says(&agent.call(window, "crash", json!({ "do": "try_again" })), &["PASSED"]);
    });
}

#[test]
fn a_chat_does_what_its_mode_allows_and_asks_for_the_rest() {
    alone("agents::a_chat_does_what_its_mode_allows_and_asks_for_the_rest", &[], |folder| {
        let (mut window, project) = open(folder);
        let window = &mut window;
        let script = project.join("scripts/Walker.hor");
        let edit = json!({ "path": "scripts/Walker.hor", "edits": [{ "old": NEXT_DOOR, "new": REPAIRED }] });

        let plans = Agent::new(window, &project, PermissionMode::Plan);
        says(&plans.call(window, "read_file", json!({ "path": "scripts/Walker.hor" })), &[NEXT_DOOR]);
        assert!(plans.asks(window, "edit_file", edit.clone(), |_| {}).failed, "a chat that plans changes nothing");

        let asks = Agent::new(window, &project, PermissionMode::Auto);
        let refuses = |app: &mut HexApp| {
            if let Some(asks) = app.chat_questions().first() {
                app.chat_answers(asks.number, asks.answers.len() - 1);
            }
        };
        let refused = asks.asks(window, "edit_file", edit.clone(), refuses);
        assert!(refused.failed && refused.said().contains("The person said no"), "{}", refused.said());
        assert_eq!(fs::read_to_string(&script).expect("the script"), WALKER);
        assert!(!asks.asks(window, "edit_file", edit, allows).failed);
        says(&fs::read_to_string(&script).expect("the script"), &[REPAIRED]);

        // A file goes the same way, into the trash of Hex, and not while the person writes in it.
        put(&project, "scripts/Probe.hor", "namespace Runner.Probe;\n");
        let delete = json!({ "path": "scripts/Probe.hor", "delete": true });
        assert!(asks.asks(window, "edit_file", delete.clone(), refuses).failed && project.join("scripts/Probe.hor").exists());
        assert!(!asks.asks(window, "edit_file", delete.clone(), allows).failed && !project.join("scripts/Probe.hor").exists());
        let changed = &app(window).agentic_state.fleet.chat(asks.chat).expect("the chat").changes;
        assert!(changed.last().is_some_and(|change| change.tool == "Delete" && change.old.contains("Runner.Probe") && change.new.is_empty()));
        assert!(asks.asks(window, "edit_file", delete, allows).failed, "it is gone already");

        // A program that has ended can't call any more.
        app(window).agent_tools_program_ended(asks.chat);
        let late = asks.asks(window, "read_file", json!({ "path": "scripts/Walker.hor" }), |_| {});
        assert!(late.failed && late.said().contains("may no longer use the tools of Hex"), "{}", late.said());
    });
}

#[test]
fn a_cut_written_from_the_agent_desk_keeps_only_the_accepted_file() {
    alone("agents::a_cut_written_from_the_agent_desk_keeps_only_the_accepted_file", &["hidl"], |folder| {
        let (mut window, project) = open(folder);
        let window = &mut window;
        put(&project, "models/crate.obj", "v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n");
        let path = "scenes/Cuts.scene.hor";
        let source = "scene 3d\nentity Wall { PrototypeBlock3D block { size: (3, 2, 0.3) } }\nentity Other { PrototypeBlock3D block { size: (3, 2, 0.3) } }\n";
        put(&project, path, source);
        let files = || fs::read_dir(project.join("ruins")).map_or(0, |entries| entries.count());
        let cut = |entity: &str, center: [f32; 3]| json!({
            "do": "cut_region", "entity": entity,
            "fields": { "shape": "box", "center": center, "size": [0.65, 0.65, 0.65], "jaggedness": 0.0, "removed": "vanish" }
        });
        let first = cut("Wall", [1.25, 0.85, 0.0]);
        let steps = |values| json!({ "scene": path, "steps": values });
        let accepts = Agent::new(window, &project, PermissionMode::Bypass);
        let failed = accepts.asks(window, "scene_edit", steps(vec![first.clone(), cut("Other", [40.0, 40.0, 40.0])]), |_| {});
        assert!(failed.failed && failed.said().contains("scene wasn't changed"), "{}", failed.said());
        assert_eq!(files(), 0);

        let refuses = Agent::new(window, &project, PermissionMode::Auto);
        let mut saw_question = false;
        let refused = refuses.asks(window, "scene_edit", steps(vec![first.clone()]), |app| {
            if let Some(question) = app.chat_questions().first() {
                assert_eq!(files(), 0, "no cut file may be written while the question is open");
                saw_question = true;
                app.chat_answers(question.number, question.answers.len() - 1);
            }
        });
        assert!(saw_question && refused.failed && refused.said().contains("The person said no"), "{}", refused.said());
        assert_eq!(files(), 0);
        assert_eq!(fs::read_to_string(project.join(path)).unwrap(), source);

        // The language server runs and does name a model that isn't there.
        let missing = json!({ "path": "scenes/Missing.scene.hor", "content": "scene 3d\n\nentity Lost {\n    Mesh3D mesh { asset: \"models/lost.obj\" },\n}\n" });
        let mut said = accepts.call(window, "edit_file", missing);
        let until = Instant::now() + Duration::from_secs(60);
        while !said.contains("T019") {
            assert!(Instant::now() < until, "a missing model isn't named: {said}");
            said = accepts.call(window, "problems", json!({}));
        }
        let written = accepts.asks(window, "scene_edit", steps(vec![first]), |_| {});
        assert!(!written.failed, "{}", written.said());
        assert!(!written.said().contains("Not checked") && !written.said().contains("isn't done with it"), "{}", written.said());
        assert!(!written.said().contains("T019"), "unexpected T019 after cut_region: {}", written.said());
        assert_eq!(files(), 1);
        assert!(fs::read_to_string(project.join(path)).unwrap().contains("asset: \"ruins/"));
    });
}

/// Where this process listens on the network, as the system tells it.
#[cfg(windows)]
fn ports() -> Vec<String> {
    let said = horizon_tooling::process::hidden("netstat").arg("-ano").output().expect("it runs");
    let me = std::process::id().to_string();
    let listens = |words: &[&str]| words.last() == Some(&me.as_str()) && words.get(2).is_some_and(|far| far.ends_with(":0") || *far == "*:*");
    String::from_utf8_lossy(&said.stdout).lines().map(|line| line.split_whitespace().collect::<Vec<_>>()).filter(|words| listens(words)).map(|words| words[..2].join(" ")).collect()
}

#[cfg(not(windows))]
fn ports() -> Vec<String> {
    Vec::new()
}

#[test]
fn the_way_to_the_tools_is_there_while_an_agent_runs_or_others_are_let_in() {
    alone("agents::the_way_to_the_tools_is_there_while_an_agent_runs_or_others_are_let_in", &[], |folder| {
        let (mut window, project) = open(folder);
        let window = &mut window;
        let doors = folder.join("data").join("agents").join("doors");
        let from_outside = || Door::find(&doors, &project);
        let read = json!({ "path": "scripts/Walker.hor" });
        assert!(app(window).agent_tools_way_in().is_none() && from_outside().is_none(), "nobody has asked for it");
        let before = ports();

        let first = Agent::new(window, &project, PermissionMode::Plan);
        let second = Agent::new(window, &project, PermissionMode::Plan);
        let address = app(window).agent_tools_way_in().expect("a way in").to_owned();
        assert_ne!(first.access.ticket, second.access.ticket);
        assert_eq!(ports(), before, "it isn't on the network");
        assert!(from_outside().is_none(), "others aren't let in");
        app(window).agent_tools_program_ended(first.chat);
        window.frame();
        says(&second.call(window, "read_file", read.clone()), &[NEXT_DOOR]);
        app(window).agent_tools_program_ended(second.chat);
        window.frame();
        assert!(app(window).agent_tools_way_in().is_none());
        wait(window, "the way in to close", |_| link::hello(&address, &second.access.ticket, &project).is_err());

        app(window).settings.borrow_mut().tools_for_other_programs = true;
        window.frame();
        let found = from_outside().expect("it is found");
        assert!(found.address != address && ports() == before);
        let other = Agent { chat: 0, access: ToolsAccess { address: found.address, ticket: found.ticket, ..second.access.clone() }, folder: project.clone() };
        says(&other.call(window, "read_file", read.clone()), &[NEXT_DOOR]);
        let refused = other.asks(window, "edit_file", json!({ "path": "scripts/Walker.hor", "edits": [{ "old": NEXT_DOOR, "new": REPAIRED }] }), |_| {});
        assert!(refused.failed && refused.said().contains("only reads here"), "{}", refused.said());
        assert_eq!(fs::read_to_string(project.join("scripts/Walker.hor")).expect("the script"), WALKER);

        app(window).settings.borrow_mut().tools_for_other_programs = false;
        window.frame();
        assert!(app(window).agent_tools_way_in().is_none() && fs::read_dir(&doors).expect("the folder").next().is_none());
        wait(window, "the way in to close", |_| link::hello(&other.access.address, &other.access.ticket, &project).is_err());
    });
}

/// Address and ticket for programs from outside are on the disk only while they are let in.
#[test]
fn nothing_stays_on_the_disk_for_other_programs_after_a_crash_or_when_hex_closes() {
    alone("agents::nothing_stays_on_the_disk_for_other_programs_after_a_crash_or_when_hex_closes", &[], |folder| {
        let doors = folder.join("data").join("agents").join("doors");
        let left = || fs::read_dir(&doors).expect("the folder").count();
        // As Hex makes it. On Linux it is the path of a socket, which can't be longer than 107 bytes.
        let address = || link::new_address(&std::env::temp_dir());
        // Forgotten, it stays there as after a crash.
        std::mem::forget(Door::open(&doors, &address(), "a ticket").expect("written"));
        fs::write(doors.join("1.door"), format!("{}\nanother\n", address())).expect("written");
        assert_eq!(left(), 2);
        let (mut window, project) = open(folder);
        assert_eq!(left(), 0, "the setting is off");

        app(&mut window).settings.borrow_mut().tools_for_other_programs = true;
        window.frame();
        assert!(left() == 1 && Door::find(&doors, &project).is_some());
        end(window);
        assert_eq!(left(), 0);
    });
}

/// Hex opens the program as its maker made it, so its own first questions and terms are for the person. No session begins before.
#[test]
fn a_program_without_a_sign_in_is_only_opened_in_the_terminal() {
    alone("agents::a_program_without_a_sign_in_is_only_opened_in_the_terminal", &[], |folder| {
        let (mut window, _) = open(folder);
        let window = &mut window;
        let kind = ProviderKind::ClaudeCode;
        let stand_in = StandIn::new("window", "", false);
        let app_of_it = app(window);
        app_of_it.agentic_state.looked = true;
        app_of_it.agentic_state.providers = vec![ProviderInfo { status: ProviderStatus::Ready, program: Some(stand_in.program.clone()), ..ProviderInfo::checking(kind) }];
        let chat = app_of_it.agentic_state.fleet.new_chat(kind, 0);
        app_of_it.agentic_ask("Edit".to_owned());
        wait(window, "the answer that nobody is signed in", |app| app.agentic_state.fleet.chat(chat).is_some_and(|chat| chat.state == ChatState::Failed));
        let said = app(window).agentic_state.fleet.chat(chat).and_then(|chat| chat.messages.last().cloned()).expect("a message");
        assert_eq!((said.text.as_str(), said.error), (kind.not_signed_in().as_str(), true));
        assert!(app(window).shell_cards().contains(&kind.not_signed_in()));
        let starts = stand_in.starts();
        assert!(starts.len() == 1 && starts[0].starts_with("[auth status]"), "{starts:?}");
        // The button of the card. It gets no word from Hex and none of its environment.
        app(window).dispatch(AppAction::RunCommand("agentic.sign_in.claude_code".to_owned()));
        wait(window, "the program in the terminal", |_| stand_in.starts().len() > 1);
        assert_eq!(stand_in.starts()[1], "[] tools", "nothing is answered for the person");
        assert!(app(window).agentic_state.fleet.chat(chat).is_some_and(|chat| chat.session.is_none()));
    });
}

/// The first letter of a message starts the program, so that it can listen when the message is sent. In a folder that nobody trusts
/// it waits for the message and the question.
#[test]
fn an_agent_is_started_while_the_person_writes() {
    alone("agents::an_agent_is_started_while_the_person_writes", &[], |folder| {
        let (mut window, project) = open(folder);
        let window = &mut window;
        let kind = ProviderKind::ClaudeCode;
        let stand_in = StandIn::new("while-writing", "", true);
        let hex = app(window);
        hex.agentic_state.looked = true;
        hex.agentic_state.default_provider = Some(kind);
        hex.agentic_state.providers = vec![ProviderInfo { status: ProviderStatus::Ready, program: Some(stand_in.program.clone()), ..ProviderInfo::checking(kind) }];
        hex.tools.policy.set_trust(&project, false);
        hex.dispatch(AppAction::RunCommand("agentic.write".to_owned()));
        window.comes_to_rest();
        window.types("on");
        window.comes_to_rest();
        assert!(app(window).agentic_state.programs.is_empty() && app(window).tools_state.after_trust.is_none(), "nobody is asked while they write");

        app(window).tools.policy.set_trust(&project, true);
        window.types("e");
        wait(window, "the start of the program", |_| stand_in.starts().len() == 2);
        assert!(stand_in.starts()[1].starts_with("[-p ") && !stand_in.starts()[1].ends_with("] tools"), "it has the way to the tools: {:?}", stand_in.starts());
        window.types(" more");
        window.comes_to_rest();
        let chat = app(window).agentic_state.fleet.selected.expect("a chat");
        assert!(!app(window).chat_runs(chat) && app(window).agentic_state.fleet.chat(chat).is_some_and(|chat| chat.messages.is_empty()));
        keys(window, "Enter");
        wait(window, "the answer", |app| app.agentic_state.fleet.chat(chat).is_some_and(|chat| chat.messages.len() == 2 && !chat.is_running()));
        let said = app(window).agentic_state.fleet.chat(chat).and_then(|chat| chat.messages.last().cloned()).expect("an answer");
        assert_eq!(said.text.trim(), "heard one more.");
        assert_eq!(stand_in.starts().len(), 2, "the same program goes on");
    });
}

/// All files of a project with what is in them, but not what Hex keeps there for itself.
fn everything(folder: &Path) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
    let mut found = std::collections::BTreeMap::new();
    let mut folders = vec![folder.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).expect("a folder").flatten() {
            let path = entry.path();
            match path.is_dir() {
                true if entry.file_name() == ".hex" => {}
                true => {
                    found.insert(path.clone(), Vec::new());
                    folders.push(path);
                }
                false => drop(found.insert(path.clone(), fs::read(path).expect("a file"))),
            }
        }
    }
    found
}

/// The agent says nothing about the files, as with a command of its own. Hex finds them, lists them and takes all of it back.
#[test]
fn what_a_command_of_an_agent_changed_is_listed_and_taken_back() {
    alone("agents::what_a_command_of_an_agent_changed_is_listed_and_taken_back", &[], |folder| {
        let (mut window, project) = open(folder);
        let window = &mut window;
        fs::write(project.join("icon.png"), [137_u8, 80, 78, 71, 0]).expect("an image");
        let game = fs::read_to_string(project.join("scripts/Game.hor")).expect("the script").replace('\n', "\r\n");
        fs::write(project.join("scripts/Game.hor"), game).expect("written");
        let before = everything(&project);
        let kind = ProviderKind::ClaudeCode;
        let stand_in = StandIn::new("tidies", "", true);
        let hex = app(window);
        hex.agentic_state.looked = true;
        hex.agentic_state.providers = vec![ProviderInfo { status: ProviderStatus::Ready, program: Some(stand_in.program.clone()), ..ProviderInfo::checking(kind) }];
        let chat = hex.agentic_state.fleet.new_chat(kind, 0);
        let changed = |window: &mut Window| {
            let chat = app(window).agentic_state.fleet.chat(chat).cloned().expect("the chat");
            let mut changed: Vec<_> = chat.changes.into_iter().map(|change| (change.path.replace('\\', "/"), change.tool, change.old, change.new)).collect();
            changed.sort();
            changed
        };

        hex.agentic_ask("tidy".to_owned());
        wait(window, "the end of the turn", |app| !app.chat_runs(chat));
        assert_ne!(everything(&project), before);
        let all = changed(window);
        let named: Vec<(&str, &str)> = all.iter().map(|change| (change.0.as_str(), change.1.as_str())).collect();
        assert_eq!(named, [("icon.png", "Edit"), ("new/deep/Extra.hor", "Write"), ("scripts/Game.hor", "Edit"), ("scripts/Goer.hor", "Write"), ("scripts/Walker.hor", "Delete")]);
        assert_eq!((all[2].2.as_str(), all[2].3.as_str()), ("func main(): int => 0\n", "func main(): int => 1\n"));
        // The disk is busy. The window goes on, and what was asked for happens as soon as it can.
        let disk = app(window).chat_undoes_slowly();
        window.comes_to_rest();
        assert_eq!(changed(window).len(), 5);
        drop(disk);
        wait(window, "the undo", |app| app.status.message == "Reverted 5 files.");
        assert_eq!(everything(&project), before);
        assert!(changed(window).is_empty());

        // While it still works all of that is on the disk of the computer already, in case Hex ends without a word.
        app(window).agentic_ask("tidy and go on".to_owned());
        let agents = HexApp::agentic_data_chats_dir().expect("a data folder").parent().expect("agents").to_path_buf();
        let undo = agents.parent().expect("the data folder").join("agent-undo").join(chat.to_string());
        let is_kept = |app: &mut HexApp| {
            assert!(app.chat_runs(chat), "it goes on");
            let chats = fs::read_to_string(agents.join("chats/chats.json")).unwrap_or_default();
            let kept = fs::read_dir(&undo).into_iter().flatten().flatten().filter_map(|turn| fs::read_to_string(turn.path().join("turn.json")).ok());
            chats.contains("heard tidy and go on") && kept.into_iter().any(|turn| turn.contains("tidy and go on") && turn.contains("Goer.hor"))
        };
        wait(window, "what is kept in the middle of a turn", is_kept);
        app(window).chat_stops();
        wait(window, "the end of the turn", |app| !app.chat_runs(chat));
        assert_eq!(changed(window).len(), 5);
        assert_eq!(app(window).chat_rejects_all(), "Reverted the changes to 5 files");
        assert_eq!(everything(&project), before);
    });
}

/// The person types in a script that a command of the agent changes at the same moment. Neither the change nor its undo takes a letter
/// of theirs, and nothing of theirs comes to the disk before they save it.
#[test]
fn what_the_person_types_beside_an_agent_stays() {
    alone("agents::what_the_person_types_beside_an_agent_stays", &[], |folder| {
        let (mut window, project) = open(folder);
        let window = &mut window;
        fs::write(project.join("icon.png"), [137_u8, 80, 78, 71, 0]).expect("an image");
        let script = project.join("scripts/Game.hor");
        let saved = fs::read_to_string(&script).expect("the script");
        let before = everything(&project);
        app(window).dispatch(AppAction::OpenFile(script.clone()));
        window.comes_to_rest();
        window.types("// mine ");
        let typed = window.text();
        assert_eq!(typed, format!("// mine {saved}"));

        let stand_in = StandIn::new("tidies-beside", "", true);
        let kind = ProviderKind::ClaudeCode;
        let hex = app(window);
        hex.agentic_state.looked = true;
        hex.agentic_state.providers = vec![ProviderInfo { status: ProviderStatus::Ready, program: Some(stand_in.program.clone()), ..ProviderInfo::checking(kind) }];
        let chat = hex.agentic_state.fleet.new_chat(kind, 0);
        hex.agentic_ask("tidy".to_owned());
        wait(window, "the end of the turn", |app| !app.chat_runs(chat));
        assert!(fs::read_to_string(&script).expect("the script").contains("=> 1"), "the agent has changed it on the disk");
        // It changed another line than the person, so the open text gets both once Hex has read the file.
        let shows = |app: &mut HexApp, wanted: &str| app.with_mounted_editor(|editor| editor.document().text()).is_some_and(|text| text == wanted);
        let both = typed.replace("=> 0", "=> 1");
        wait(window, "the change of the agent beside that of the person", |app| shows(app, &both));
        assert_eq!(app(window).chat_undoes(), "Reverted 5 files.");
        wait(window, "the text of the person alone", |app| shows(app, &typed));
        assert_eq!(everything(&project), before);
    });
}

/// A program that stands in for the agent repairs the game. What it does first doesn't hold, which Hex sees by itself and tells it.
#[test]
fn a_game_that_stopped_is_repaired_after_a_yes_and_hex_looks_whether_it_holds() {
    alone("agents::a_game_that_stopped_is_repaired_after_a_yes_and_hex_looks_whether_it_holds", &["hidl", "horizon-player"], |folder| {
        let (mut window, project) = open(folder);
        let window = &mut window;
        // It walks by itself and stops at the fourth door.
        let broken = WALKER.replace("input.axis(move_x) > 0.5", "true");
        put(&project, "scripts/Walker.hor", &broken);
        let stand_in = StandIn::new("mends", "mend", true);
        let hex = app(window);
        hex.agentic_state.looked = true;
        hex.agentic_state.providers = vec![ProviderInfo { status: ProviderStatus::Ready, program: Some(stand_in.program.clone()), ..ProviderInfo::checking(ProviderKind::ClaudeCode) }];
        let play = |window: &mut Window| {
            app(window).dispatch(AppAction::RunCommand("engine.run".to_owned()));
            window.frame();
        };
        let repaired = |window: &mut Window, wanted: usize| {
            wait(window, "the end of the repair", |app| {
                let chats = &app.agentic_state.fleet.chats;
                let is_over = |chat: &crate::agentic::model::Chat| !chat.is_running() && !app.agentic_repairs(chat.id);
                chats.len() == wanted && chats.last().is_some_and(is_over)
            });
            app(window).agentic_state.fleet.chats.last().cloned().expect("a chat")
        };
        play(window);
        wait(window, "the question", |app| app.shell_cards().iter().any(|card| card.starts_with("The game stopped: ")));
        assert!(stand_in.starts().is_empty() && app(window).agentic_state.fleet.chats.is_empty(), "nothing begins before the yes");
        app(window).dispatch(AppAction::RunCommand("agentic.repair".to_owned()));
        let chat = repaired(window, 1);
        let asked: Vec<&str> = chat.messages.iter().filter(|message| message.role == Role::User).map(|message| message.text.as_str()).collect();
        assert_eq!(asked.len(), 2, "{asked:#?}");
        says(asked[0], &["scripts/Walker.hor", "this.doors[this.passed]", "try_again"]);
        says(asked[1], &["NOT REPAIRED"]);
        assert_eq!(chat.messages.last().map(|message| message.text.as_str()), Some("Repaired. The recorded input no longer stops the game."));
        says(&fs::read_to_string(project.join("scripts/Walker.hor")).expect("the script"), &[REPAIRED]);

        // From now on nobody is asked in this project.
        app(window).dispatch(AppAction::RunCommand("agentic.repair_always".to_owned()));
        window.frame();
        put(&project, "scripts/Walker.hor", &broken);
        app(window).dispatch(AppAction::RunCommand("engine.stop".to_owned()));
        wait(window, "the end of the game", |app| !app.engine_has_child());
        play(window);
        wait(window, "the second repair", |app| app.agentic_state.fleet.chats.len() == 2);
        repaired(window, 2);
        says(&fs::read_to_string(project.join("scripts/Walker.hor")).expect("the script"), &[REPAIRED]);
    });
}

/// What an agent presses goes to its game over the bridge. Nothing here can press a key or move the mouse of the computer, so no
/// other window can ever get it.
#[test]
fn nothing_presses_the_real_keys_or_moves_the_real_mouse() {
    let own = Path::new(env!("CARGO_MANIFEST_DIR"));
    let ways = [["Send", "Input"], ["keybd_", "event"], ["SetCursor", "Pos"], ["CGEvent", "Post"], ["XTest", "Fake"], ["en", "igo"], ["rd", "ev::"]].map(|parts| parts.concat());
    let mut folders = vec![own.join("src"), own.join("../horizon/rust/src"), own.join("../horizon/rust/crates")];
    let mut seen = 0;
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|end| end == "rs") {
                seen += 1;
                let text = fs::read_to_string(&path).expect("a source file");
                // Looking at each line by itself took most of a minute.
                for way in ways.iter().filter(|way| text.contains(way.as_str())) {
                    let at = text.lines().position(|line| line.contains(&format!("{way}(")) || line.contains(&format!("use {way}")));
                    assert_eq!(at, None, "{way} in {}", path.display());
                }
            }
        }
    }
    assert!(seen > 100, "the sources weren't found");
    let locked = fs::read_to_string(own.join("Cargo.lock")).expect("the list of crates");
    for name in ["enigo", "rdev", "autopilot", "inputbot", "mouse-rs"] {
        assert!(!locked.contains(&format!("name = \"{name}\"")), "{name} can press the real keys");
    }
}
