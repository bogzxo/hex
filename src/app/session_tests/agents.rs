//! The tools for agents, called through the pipe as `hex --mcp` does it, while the window goes on as it does for a person.

use horizon_agent::{Answer, Cancel, link};
use serde_json::{Value, json};

use super::*;
use crate::agentic::driver::ToolsAccess;
use crate::agentic::lasting::tests::StandIn;
use crate::agentic::model::{ChatState, PermissionMode, ProviderInfo, ProviderKind, ProviderStatus, Role};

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

fn put(root: &Path, path: &str, text: &str) {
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
struct Agent {
    chat: u64,
    access: ToolsAccess,
    folder: PathBuf,
}

impl Agent {
    fn new(window: &mut Window, folder: &Path, mode: PermissionMode) -> Self {
        let app = app(window);
        let chat = app.agentic_state.fleet.new_chat(ProviderKind::ClaudeCode, 0);
        app.agentic_state.fleet.chat_mut(chat).expect("a chat").mode = mode;
        let access = app.agent_tools_access(chat, mode).expect("a way to the tools");
        // The gate learns the mode of the chat once a frame.
        window.frame();
        Self { chat, access, folder: folder.to_path_buf() }
    }

    /// Calls a tool and lets the window go on until there is an answer.
    fn asks(&self, window: &mut Window, tool: &str, arguments: Value, mut meanwhile: impl FnMut(&mut HexApp)) -> Answer {
        let Value::Object(asked) = arguments.clone() else { panic!("arguments are an object") };
        let (address, ticket, folder, name) = (self.access.address.clone(), self.access.ticket.clone(), self.folder.clone(), tool.to_owned());
        let call = std::thread::spawn(move || link::call(&address, Some(&ticket), &folder, &name, asked, &Cancel::default()));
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
    fn call(&self, window: &mut Window, tool: &str, arguments: Value) -> String {
        let answer = self.asks(window, tool, arguments, |_| {});
        assert!(!answer.failed, "{tool}: {}", answer.said());
        answer.said()
    }
}

/// Presses `Allow` on each card, only not for commands that a program would run beside the tools of Hex.
fn allows(app: &mut HexApp) {
    if let Some((question, no, command)) = app.agent_tools_question() {
        app.dispatch(AppAction::AnswerAgent { question, answer: Some(if command.is_some() { no } else { 0 }) });
    }
}

/// Whether a command only looks, or asks `hidl` something. Anything that could be more is a no.
fn only_looks(command: &str) -> bool {
    const LOOKS: [&str; 14] = ["cat", "cd", "echo", "find", "grep", "head", "hidl", "ls", "pwd", "rg", "sort", "tail", "true", "wc"];
    let strange = ["$(", "`", ">", "<(", "-exec", "-delete", "-ok", "-fprint", "--pre"];
    let command = command.replace("2>&1", "").replace("2>/dev/null", "");
    let quiet = !strange.iter().any(|word| command.contains(word));
    let parts = command.split(['|', ';', '&', '\n']).map(str::trim).filter(|part| !part.is_empty());
    quiet && parts.clone().count() > 0 && parts.into_iter().all(|part| part.split_whitespace().next().is_some_and(|word| LOOKS.contains(&word)))
}

#[test]
fn a_trial_allows_only_commands_that_look() {
    for command in ["hidl test . 2>&1 | tail -20", "cd scripts && grep -rn left .", "ls; cat project.hor"] {
        assert!(only_looks(command), "{command}");
    }
    for command in ["", "rm -r scripts", "ls && del project.hor", "cat a > b", "find . -delete", "echo $(rm a)", "hidl test\ngit push"] {
        assert!(!only_looks(command), "{command}");
    }
}

#[track_caller]
fn says(answer: &str, parts: &[&str]) {
    for part in parts {
        assert!(answer.contains(part), "no {part:?} in:\n{answer}");
    }
}

fn open(folder: &Path) -> (Window, PathBuf) {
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

        says(&agent.call(window, "send_input", walks(20)), &["A fault stopped it", "scripts/Walker.hor:12"]);
        says(&agent.call(window, "crash", json!({})), &["scripts/Walker.hor:12", "this.doors[this.passed]", "What was pressed before it", "move_x"]);
        says(&agent.call(window, "crash", json!({ "do": "try_again" })), &["NOT REPAIRED", "in the same tick"]);
        says(&agent.call(window, "crash", json!({ "do": "make_test", "name": "the fourth door" })), &["test_the_fourth_door", "CrashTests.hor", "input.press(move_x)"]);
        let answer = agent.asks(window, "run_tests", json!({ "name": "fourth_door" }), |_| {});
        says(&answer.said(), &["test_the_fourth_door", "failed"]);

        agent.call(window, "edit_file", json!({ "path": "scripts/Walker.hor", "edits": [{ "old": NEXT_DOOR, "new": REPAIRED }] }));
        says(&agent.call(window, "crash", json!({ "do": "try_again" })), &["PASSED"]);
        says(&agent.call(window, "run_tests", json!({ "name": "fourth_door" })), &["1 passed"]);
        says(&agent.call(window, "send_input", walks(20)), &["door 20"]);
        says(&agent.call(window, "play", json!({ "do": "stop" })), &["over"]);
        assert!(fs::read_to_string(project.join("scripts/Walker.hor")).expect("the script").contains(REPAIRED));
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
            if let Some((question, no, _)) = app.agent_tools_question() {
                app.dispatch(AppAction::AnswerAgent { question, answer: Some(no) });
            }
        };
        let refused = asks.asks(window, "edit_file", edit.clone(), refuses);
        assert!(refused.failed && refused.said().contains("The person said no"), "{}", refused.said());
        assert_eq!(fs::read_to_string(&script).expect("the script"), WALKER);
        assert!(!asks.asks(window, "edit_file", edit, allows).failed);
        says(&fs::read_to_string(&script).expect("the script"), &[REPAIRED]);

        // A program that has ended can't call any more.
        app(window).agent_tools_program_ended(asks.chat);
        let late = asks.asks(window, "read_file", json!({ "path": "scripts/Walker.hor" }), |_| {});
        assert!(late.failed && late.said().contains("is over"), "{}", late.said());
    });
}

/// Hex opens the program as its maker made it, so its own first questions and terms are for the person. No session begins before.
#[test]
fn a_program_without_a_sign_in_is_only_opened_in_the_terminal() {
    alone_as("agents::a_program_without_a_sign_in_is_only_opened_in_the_terminal", &[], true, |folder| {
        let (mut window, _) = open(folder);
        let window = &mut window;
        let kind = ProviderKind::ClaudeCode;
        let stand_in = StandIn::new("window", "", false);
        let app_of_it = app(window);
        app_of_it.agentic_state.looked = true;
        app_of_it.agentic_state.providers = vec![ProviderInfo { status: ProviderStatus::Ready, program: Some(stand_in.program.clone()), ..ProviderInfo::checking(kind) }];
        let chat = app_of_it.agentic_state.fleet.new_chat(kind, 0);
        app_of_it.agentic_ask("Change it".to_owned());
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

/// A program that stands in for the agent repairs the game. What it does first doesn't hold, which Hex sees by itself and tells it.
#[test]
fn a_game_that_stopped_is_repaired_after_a_yes_and_hex_looks_whether_it_holds() {
    alone_as("agents::a_game_that_stopped_is_repaired_after_a_yes_and_hex_looks_whether_it_holds", &["hidl", "horizon-player"], true, |folder| {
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
        assert_eq!(chat.messages.last().map(|message| message.text.as_str()), Some("The same inputs don't stop the game any more."));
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
                for way in &ways {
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

/// A real agent with a real project, for whoever tries one. It uses the sign-in and the allowance of who runs it:
/// `HEX_TRIAL_PROVIDER` (`claude_code`, `codex`, `antigravity` or `local` with `HEX_TRIAL_SERVER` and `HEX_TRIAL_GGUF`), `HEX_TRIAL_PROJECT` (a folder, which is copied), `HEX_TRIAL_PROMPT` (a
/// file) and `HEX_TRIAL_OUT` (a folder for what was said and for the project as it is afterwards). `HEX_TEST_PROGRAMS` needs `hex-ide` too.
/// `HEX_TRIAL_COMMANDS` allows it commands that only look or ask `hidl`, and with `HEX_TRIAL_WITHOUT` it gets no tools of Hex.
#[test]
#[ignore = "talks to a real agent"]
fn a_real_agent_works_with_the_tools() {
    alone_as("agents::a_real_agent_works_with_the_tools", &["hidl", "horizon-player", "hex-ide"], false, |folder| {
        let given = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("{name} isn't set"));
        let (project, out) = (folder.join("game"), PathBuf::from(given("HEX_TRIAL_OUT")));
        copy(Path::new(&given("HEX_TRIAL_PROJECT")), &project);
        fs::create_dir_all(&out).expect("a folder");
        let prompt = fs::read_to_string(given("HEX_TRIAL_PROMPT")).expect("a prompt");
        let provider = ProviderKind::from_id(&given("HEX_TRIAL_PROVIDER")).expect("a provider");
        let (mut window, _) = open(folder);
        let window = &mut window;
        if provider == ProviderKind::Local {
            let app = app(window);
            let mut settings = app.settings.borrow_mut();
            (settings.llamacpp_server, settings.llamacpp_model) = (given("HEX_TRIAL_SERVER"), given("HEX_TRIAL_GGUF"));
            (settings.llamacpp_port, settings.llamacpp_context) = (18098, 24576);
        }
        app(window).agentic_set_active(true);
        window.frame();
        wait(window, "the provider", |app| app.agentic_state.providers.iter().any(|one| one.kind == provider && one.status.is_ready()));
        let chat = app(window).agentic_state.fleet.new_chat(provider, 0);
        let own = app(window).agentic_state.fleet.chat_mut(chat).expect("a chat");
        // Its own programs stay forbidden. What it wants of Hex is asked on cards.
        own.mode = PermissionMode::AcceptEdits;
        own.model = std::env::var("HEX_TRIAL_MODEL").unwrap_or_default();
        window.frame();
        if std::env::var_os("HEX_TRIAL_WITHOUT").is_some() {
            app(window).agent_tools_take_away();
        }
        app(window).agentic_ask(prompt.trim().to_owned());
        let began = Instant::now();
        let commands = std::env::var_os("HEX_TRIAL_COMMANDS").is_some();
        let answers = |app: &mut HexApp| match app.agent_tools_question() {
            Some((question, no, Some(command))) if commands => {
                let answer = Some(if only_looks(&command) { 0 } else { no });
                app.dispatch(AppAction::AnswerAgent { question, answer });
            }
            _ => allows(app),
        };
        let runs = |app: &mut HexApp| app.agentic_state.fleet.chat(chat).is_some_and(crate::agentic::model::Chat::is_running);
        while runs(app(window)) && began.elapsed() < Duration::from_secs(1500) {
            answers(app(window));
            window.frame();
            std::thread::sleep(Duration::from_millis(5));
        }
        let own = app(window).agentic_state.fleet.chat(chat).expect("a chat").clone();
        let mut said = format!("# {} after {:.0} s, {:?}, cost {}, {} tokens, context {:?}\n", provider.title(), began.elapsed().as_secs_f32(), own.state, own.cost, own.tokens, own.context);
        for message in &own.messages {
            said += &format!("\n## {:?}\n{message:#?}\n", message.role);
        }
        fs::write(out.join("chat.txt"), said).expect("the transcript");
        copy(&project, &out.join("project"));
        assert!(own.state != ChatState::Failed && own.messages.iter().any(|one| one.role == Role::Agent), "it said nothing");
    });
}
