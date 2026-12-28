//! "Turn Off All AI Features" the whole way, from the settings file to what leaves Hex. The model is a server that only counts who
//! asks it, and the agent is a stand-in that writes down each of its starts.

use std::io::Read as _;
use std::net::{TcpListener, TcpStream};

use super::subagents::{ask, chat, chat_with, heard, start_agent};
use super::*;
use crate::agentic::lasting::tests::StandIn;
use crate::agentic::model::ChatState;
use crate::app::agentic::agentic_commands;
use crate::app::ai_edit::ai_edit_commands;

/// Longer than a prediction waits for the next letter and than Hex takes to look at something again.
const A_WHILE: Duration = Duration::from_millis(1000);

/// A model that never answers.
struct Model {
    server: TcpListener,
    calls: Vec<TcpStream>,
    asked: usize,
}

impl Model {
    fn new() -> Self {
        let server = TcpListener::bind("127.0.0.1:0").expect("a port");
        server.set_nonblocking(true).expect("a server that nobody waits for");
        Self { server, calls: Vec::new(), asked: 0 }
    }

    /// The settings of somebody who uses all of it, and `more`.
    fn settings(&self, more: &str) -> String {
        let port = self.server.local_addr().expect("an address").port();
        format!(
            "let settings = {{\n    editor: {{\n        edit_predictions: true,\n        edit_predictions_provider: \"openai\",\n        \
             edit_predictions_api_url: \"http://127.0.0.1:{port}\",\n        edit_predictions_model: \"counts\",\n        \
             llamacpp_port: {port},\n        tools_for_other_programs: true,\n{more}    }},\n}};\n"
        )
    }

    /// How often somebody has asked so far.
    fn asked(&mut self) -> usize {
        while let Ok((call, _)) = self.server.accept() {
            self.calls.push(call);
            self.asked += 1;
        }
        self.asked
    }

    /// Whether everybody who has asked has given up.
    fn is_left_alone(&mut self) -> bool {
        self.asked();
        self.calls.retain_mut(|call| {
            call.set_nonblocking(true).expect("a call that nobody waits for");
            loop {
                match call.read(&mut [0; 4096]) {
                    Ok(0) => return false,
                    Ok(_) => {}
                    Err(error) => return error.kind() == std::io::ErrorKind::WouldBlock,
                }
            }
        });
        self.calls.is_empty()
    }
}

fn goes_on(window: &mut Window, time: Duration) {
    let until = Instant::now() + time;
    while Instant::now() < until {
        window.frame();
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn command(window: &mut Window, command: &str) {
    app(window).dispatch(AppAction::RunCommand(command.to_owned()));
    window.frame();
}

/// Hex with these settings on the text of a project that says that AI is on.
fn hex(folder: &Path, settings: &str, more: &[&str]) -> Window {
    let project = project(folder);
    fs::create_dir_all(project.join(".hex")).expect("a folder");
    fs::write(project.join(".hex/settings.hor"), "let settings = {\n    editor: {\n        no_ai: false,\n    },\n};\n").expect("written");
    fs::create_dir_all(folder.join("data")).expect("a folder");
    fs::write(folder.join("data/settings.hor"), settings).expect("written");
    let (place, root) = (format!("{}:2:5", project.join("main.rs").display()), project.display().to_string());
    let mut window = start(folder, &[&[root.as_str(), "--goto", &place], more].concat());
    app(&mut window).tools.policy.set_trust(&project, true);
    window.frame();
    window
}

/// Every way in which somebody comes to a model in an ordinary day. With AI each of them has to ask it, or start the agent.
fn uses_all_of_it(window: &mut Window, model: &mut Model, agent: &StandIn, is_on: bool) {
    let mut was = model.asked();
    let mut asks = |window: &mut Window, model: &mut Model, way: &str| {
        if is_on {
            wait(window, way, |_| model.asked() > was);
            // The next one isn't to be taken for a late call of this one.
            goes_on(window, Duration::from_millis(200));
            was = model.asked();
        }
    };
    // Whoever types gets a prediction, once nothing more comes.
    window.types("zero");
    if !is_on {
        goes_on(window, A_WHILE);
    }
    asks(window, model, "a prediction");
    command(window, "ai.action_fix");
    asks(window, model, "an AI edit");
    app(window).ai_edit_escape();
    // The page of the local model looks whether it runs.
    command(window, "ai.setup_llamacpp");
    asks(window, model, "the page of the local model");
    let top = chat_with(window, agent);
    ask(window, top, "one");
    if is_on {
        wait(window, "the agent", |_| !agent.starts().is_empty());
    }
}

#[test]
fn without_ai_nothing_starts_an_agent_or_asks_a_model() {
    alone("no_ai::without_ai_nothing_starts_an_agent_or_asks_a_model", &[], |folder| {
        let mut model = Model::new();
        // With AI all of it happens, or the rest would prove nothing.
        let agent = StandIn::new("with-ai", "", true);
        let mut window = hex(folder, &model.settings(""), &[]);
        assert!(!app(&mut window).ai_is_off());
        uses_all_of_it(&mut window, &mut model, &agent, true);
        assert!(app(&mut window).agent_tools_are_open());
        drop(window);

        let off = "        no_ai: true,\n";
        let ways: [(&str, String, &[&str]); 4] = [
            ("the setting", model.settings(off), &[]),
            ("the flag", model.settings(""), &["--no-ai"]),
            ("a file with a mistake behind it", model.settings(&format!("{off}        rulers: [80,\n")), &[]),
            ("a file with a mistake before it", model.settings(&format!("        tab_size: ,\n{off}")), &[]),
        ];
        for (how, settings, args) in ways {
            let agent = StandIn::new("without-ai", "", true);
            let before = model.asked();
            let mut window = hex(folder, &settings, args);
            let window = &mut window;
            assert!(app(window).ai_is_off() && !app(window).agentic_state.looked, "{how}");
            uses_all_of_it(window, &mut model, &agent, false);
            // Every command of agents and of Local AI, from the palette or a key. One of them would open a dialog of the system.
            for known in agentic_commands().into_iter().chain(ai_edit_commands()) {
                assert!(app(window).ai_command_off(known.id).is_some(), "{how}: {}", known.id);
                if known.id != "ai.pick_gguf" {
                    command(window, known.id);
                }
            }
            for id in ["agentic.repair", "agentic.sign_in.claude_code", "agentic.write", "shell.mode.agentic"] {
                command(window, id);
                assert!(app(window).shell_said().contains("AI features are off"), "{how}: {id} says {}", app(window).shell_said());
            }
            goes_on(window, A_WHILE);
            assert!(!app(window).agentic_state.looked, "{how}: nobody looks for the programs");
            assert_eq!((model.asked() - before, agent.starts()), (0, Vec::new()), "{how}");
            let hex = app(window);
            assert!(!hex.agent_tools_are_open(), "{how}: nobody else gets the tools either");
            assert!(hex.agentic_state.programs.is_empty() && !hex.agentic_is_active() && !hex.ai_edit_busy(), "{how}");
            assert!(!crate::agentic::driver::has_local(), "{how}");
            let doors = fs::read_dir(folder.join("data/agents/doors")).into_iter().flatten().count();
            assert_eq!(doors, 0, "{how}: no address stands on the disk");
        }
    });
}

#[test]
fn whoever_switches_ai_off_ends_what_works_and_keeps_the_chats() {
    alone("no_ai::whoever_switches_ai_off_ends_what_works_and_keeps_the_chats", &[], |folder| {
        let mut model = Model::new();
        let mut window = hex(folder, &model.settings(""), &[]);
        let agent = StandIn::new("goes-off", "", true);
        command(&mut window, "ai.action_fix");
        wait(&mut window, "the edit", |_| model.asked() > 0);
        let top = chat_with(&mut window, &agent);
        ask(&mut window, top, "hold");
        heard(&mut window, top, "heard hold");
        let below = start_agent(&mut window, top, "hold").expect("an agent");
        heard(&mut window, below, "heard hold");
        let hex = app(&mut window);
        hex.agentic_state.fleet.chat_mut(top).expect("the chat").queued.push("later".to_owned());
        assert!(hex.agentic_is_active() && hex.agent_tools_are_open() && hex.ai_edit_busy());
        assert_eq!(hex.agentic_state.programs.len(), 2);

        hex.settings.borrow_mut().no_ai = true;
        window.frame();
        let hex = app(&mut window);
        assert!(hex.shell_said().contains("AI features are off. 2 agents stopped."), "{}", hex.shell_said());
        assert!(!hex.agentic_is_active() && !hex.agent_tools_are_open() && !hex.ai_edit_busy());
        assert!(hex.agentic_state.programs.is_empty() && hex.ai_edit_status_item().is_none());
        assert_eq!([top, below].map(|id| chat(&mut window, id).state), [ChatState::Stopped; 2]);
        wait(&mut window, "the last words of the agents", |hex| !hex.agentic_is_ending());
        wait(&mut window, "the end of their programs", |hex| hex.farewell.is_done());
        wait(&mut window, "the end of the question to the model", |_| model.is_left_alone());
        let (asked, started) = (model.asked(), agent.starts().len());
        goes_on(&mut window, A_WHILE);
        assert_eq!((model.asked(), agent.starts().len()), (asked, started), "nothing goes on by itself");
        assert_eq!(chat(&mut window, top).queued, ["later"], "what waited still waits");
        end(window);

        // It is off at the next start as well, and the chats are there once somebody wants them again.
        let mut window = start(folder, &[]);
        goes_on(&mut window, A_WHILE);
        let hex = app(&mut window);
        assert!(hex.ai_is_off() && !hex.agent_tools_are_open());
        hex.settings.borrow_mut().no_ai = false;
        wait(&mut window, "the chats", |hex| hex.agentic_state.fleet.chat(top).is_some());
        let kept = chat(&mut window, top);
        assert!(kept.messages.iter().any(|message| message.text.contains("heard hold")) && kept.queued == ["later"]);
        assert!(chat(&mut window, below).messages.iter().any(|message| message.text.contains("heard hold")));
        chat_with(&mut window, &agent);
        ask(&mut window, top, "one");
        heard(&mut window, top, "heard one");
    });
}

/// Only the agents are switched off, by their module. Then they don't go on unseen either, and the rest stays.
#[test]
fn whoever_switches_the_module_of_agents_off_stops_them() {
    alone("no_ai::whoever_switches_the_module_of_agents_off_stops_them", &[], |folder| {
        let model = Model::new();
        let mut window = hex(folder, &model.settings(""), &[]);
        let agent = StandIn::new("module-off", "", true);
        let top = chat_with(&mut window, &agent);
        ask(&mut window, top, "hold");
        heard(&mut window, top, "heard hold");
        app(&mut window).settings.borrow_mut().set_module_enabled("agentic", false);
        window.frame();
        let hex = app(&mut window);
        assert!(hex.shell_said().contains("Agents are off. 1 agent stopped."), "{}", hex.shell_said());
        assert!(!hex.agent_tools_are_open() && hex.agentic_state.programs.is_empty());
        assert!(!hex.ai_is_off() && hex.ai_edit_status_item().is_some(), "Local AI is still there");
        wait(&mut window, "the end", |hex| !hex.agentic_is_ending() && hex.farewell.is_done());
        assert_eq!(chat(&mut window, top).state, ChatState::Stopped);
    });
}
