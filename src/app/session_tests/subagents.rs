//! Agents that work for a chat, with a program that stands in for the real one: who may start them, how they end, who hears their
//! answers, and that nobody takes back or writes over what another one did.

use serde_json::json;

use super::agents::{Agent, open, says};
use super::*;
use crate::agentic::lasting::tests::StandIn;
use crate::agentic::model::{Chat, ChatState, PermissionMode, ProviderInfo, ProviderKind, ProviderStatus, Role};
use crate::agentic::family::Lack;
use crate::app::agentic::agents::Wanted;

const KIND: ProviderKind = ProviderKind::ClaudeCode;
const GB: u64 = 1 << 30;

/// A chat whose program is the stand-in.
pub(super) fn chat_with(window: &mut Window, stand_in: &StandIn) -> u64 {
    let hex = app(window);
    hex.agentic_state.looked = true;
    let missing = ProviderInfo { status: ProviderStatus::Missing("Codex isn't installed.".to_owned()), ..ProviderInfo::checking(ProviderKind::Codex) };
    hex.agentic_state.providers = vec![ProviderInfo { status: ProviderStatus::Ready, program: Some(stand_in.program.clone()), ..ProviderInfo::checking(KIND) }, missing];
    // Other programs on this computer have no say in a test.
    hex.agentic_state.waits.free = Some(64 * GB);
    hex.agentic_state.fleet.new_chat(KIND, 0)
}

pub(super) fn chat(window: &mut Window, id: u64) -> Chat {
    app(window).agentic_state.fleet.chat(id).cloned().unwrap_or_else(|| panic!("chat {id} is gone"))
}

fn state(window: &mut Window, id: u64) -> ChatState {
    chat(window, id).state
}

pub(super) fn ask(window: &mut Window, chat: u64, text: &str) {
    app(window).chat_in_front(chat);
    app(window).agentic_ask(text.to_owned());
}

pub(super) fn start_agent(window: &mut Window, of: u64, task: &str) -> Result<u64, String> {
    let wanted = Wanted { task: task.to_owned(), name: format!("It does {task}"), ..Wanted::default() };
    app(window).agentic_start_agent(of, wanted, true)
}

/// What the row of an agent says.
fn note(window: &mut Window, id: u64) -> String {
    let families = app(window).agentic_state.fleet.families();
    crate::agentic::rows::note(&families.whole(id).unwrap_or_else(|| panic!("agent {id} is gone")), None)
}

/// Waits until a chat has heard its message and says so.
pub(super) fn heard(window: &mut Window, id: u64, what: &str) {
    wait(window, &format!("{what} in {id}"), |app| app.agentic_state.fleet.chat(id).is_some_and(|chat| chat.messages.iter().any(|message| message.role == Role::Agent && message.text.contains(what))));
}

/// What the person sees of the chats: how deep each stands, its name and what it says.
fn rows(window: &mut Window) -> Vec<(usize, String, String)> {
    window.frame();
    let fleet = &app(window).agentic_state.fleet;
    fleet.visible().into_iter().map(|chat| (fleet.depth(chat.id), chat.title.clone(), format!("{:?}", chat.state))).collect()
}

#[test]
fn agents_work_below_their_chat_up_to_a_limit_and_stop_at_each_depth() {
    alone("subagents::agents_work_below_their_chat_up_to_a_limit_and_stop_at_each_depth", &[], |folder| {
        let (mut window, project) = open(folder);
        let window = &mut window;
        let stand_in = StandIn::new("family", "", true);
        let top = chat_with(window, &stand_in);
        app(window).settings.borrow_mut().agents_at_once = 2;
        ask(window, top, "hold");
        heard(window, top, "heard hold");

        let first = start_agent(window, top, "hold").expect("an agent");
        let below = start_agent(window, first, "hold").expect("an agent of an agent");
        says(&start_agent(window, below, "hold").expect_err("that is too deep"), &["You work for an agent yourself"]);
        let second = start_agent(window, top, "hold").expect("another agent");
        // The first one waits for the one below it, so two are at work. One more is in the list and says that it waits.
        let third = start_agent(window, top, "hold").expect("a third agent");
        window.comes_to_rest();
        assert_eq!([first, below, second, third].map(|id| chat(window, id).lacks), [None, None, None, Some(Lack::Place)]);
        assert_eq!(note(window, third), "waits until another one is done");
        assert!(app(window).agentic_is_at_work(third), "whoever waits for its answer goes on waiting");
        app(window).agentic_tell_agent(top, third, "hold").expect("it hears that later");
        says(&app(window).agentic_agent_says(third, true), &["hasn't begun, it waits until another one is done"]);
        assert!(start_agent(window, top, " ").is_err());
        let codex = Wanted { task: "one".to_owned(), program: Some(ProviderKind::Codex), ..Wanted::default() };
        says(&app(window).agentic_start_agent(second, codex, true).expect_err("it isn't there"), &["isn't installed", "claude_code"]);
        for id in [first, below, second] {
            heard(window, id, "heard hold");
        }
        let fleet = &app(window).agentic_state.fleet;
        assert_eq!((fleet.agents_of(top), fleet.line_of(below), fleet.selected), (vec![first, below, second, third], vec![below, first, top], Some(top)));
        let started: Vec<Option<u64>> = chat(window, top).messages.iter().map(|message| message.agent).collect();
        assert_eq!(started, [None, None, Some(first), Some(second), Some(third)]);
        assert_eq!(chat(window, first).messages[0].from, Some(top), "the chat gave it the task");
        assert_eq!(rows(window).iter().map(|row| row.0).collect::<Vec<_>>(), [0, 1, 2, 1, 1]);
        // For the person that is one chat, and it needs them as soon as one of its agents does.
        assert_eq!(app(window).agentic_count(), [0, 1]);
        app(window).agentic_state.fleet.chat_mut(below).expect("the agent").state = ChatState::Waiting;
        assert_eq!(app(window).agentic_count(), [1, 0]);
        app(window).agentic_state.fleet.chat_mut(below).expect("the agent").state = ChatState::Working;

        // In a folder that nobody trusts no program works for anybody.
        app(window).tools.policy.set_trust(&project, false);
        says(&start_agent(window, top, "one").expect_err("not here"), &["isn't trusted"]);
        app(window).tools.policy.set_trust(&project, true);

        // One in the middle takes only those along that work for it.
        app(window).agentic_stop_agents(&[first]);
        wait(window, "the end of two agents", |app| [first, below].iter().all(|id| !app.agentic_is_at_work(*id)));
        assert_eq!([first, below, second, top].map(|id| state(window, id)), [ChatState::Stopped, ChatState::Stopped, ChatState::Working, ChatState::Working]);
        // There is a place again, so the one that waited has begun with its task and what was said to it after that.
        let hears = |chat: &Chat| chat.messages.iter().filter(|message| message.role == Role::Agent).map(|message| message.text.matches("heard hold").count()).sum::<usize>();
        wait(window, "both messages", |app| app.agentic_state.fleet.chat(third).is_some_and(|chat| hears(chat) == 2));
        let said: Vec<(String, Option<u64>)> = chat(window, third).messages.into_iter().filter(|message| message.role == Role::User).map(|message| (message.text, message.from)).collect();
        assert_eq!(said, [("hold".to_owned(), Some(top)), ("hold".to_owned(), Some(top))]);
        let last = start_agent(window, top, "hold").expect("one that waits");
        assert_eq!(chat(window, last).lacks, Some(Lack::Place));
        app(window).chat_stops();
        wait(window, "the end of all", |app| [top, second, third, last].iter().all(|id| !app.agentic_is_at_work(*id)));
        assert_eq!([second, third, last, top].map(|id| state(window, id)), [ChatState::Stopped; 4]);
        // The person has stopped them, so nobody goes on by itself.
        let before = chat(window, top).messages.len();
        window.comes_to_rest();
        let is_quiet = [top, second, third].iter().all(|id| !app(window).agentic_is_at_work(*id));
        assert_eq!((chat(window, top).messages.len(), is_quiet), (before, true));
    });
}

/// The computer has less free memory than an agent takes. It waits and says so, whoever is done gives its memory back, and an agent for
/// which nobody could give any back doesn't wait for ever.
#[test]
fn an_agent_waits_until_there_is_memory_for_it() {
    alone("subagents::an_agent_waits_until_there_is_memory_for_it", &[], |folder| {
        let (mut window, _) = open(folder);
        let window = &mut window;
        let stand_in = StandIn::new("memory", "", true);
        let top = chat_with(window, &stand_in);
        let answers = |app: &HexApp| app.agentic_state.fleet.chat(top).map_or(0, |chat| chat.messages.iter().filter(|message| message.role == Role::User && message.from.is_some()).count());
        ask(window, top, "one");
        wait(window, "the end of the turn", |app| !app.agentic_is_at_work(top));

        app(window).agentic_state.waits.free = Some(2 * GB);
        let first = start_agent(window, top, "two").expect("an agent");
        window.comes_to_rest();
        assert_eq!((state(window, first), note(window, first).as_str()), (ChatState::Working, "waits for memory"));
        assert_eq!(answers(app(window)), 0, "nobody hears from one that hasn't begun");
        app(window).agentic_state.waits.free = Some(8 * GB);
        wait(window, "its answer", |app| answers(app) == 1 && !app.agentic_is_at_work(top));
        assert_eq!(state(window, first), ChatState::Done);

        // Its program is still there and does nothing, so it goes when the next one needs the memory. The chat keeps its own.
        assert!(app(window).agentic_state.programs.contains_key(&first));
        app(window).agentic_state.waits.free = Some(2 * GB);
        app(window).agentic_state.waits.forget_test();
        let second = start_agent(window, top, "three").expect("another agent");
        wait(window, "the memory of the first", |app| !app.agentic_state.programs.contains_key(&first));
        assert!(app(window).agentic_state.programs.contains_key(&top));
        assert_eq!(note(window, second), "waits for memory");

        // Nobody has any more to give.
        let now = app(window).now_ms();
        app(window).test_clock = Some(now + 10_000);
        window.comes_to_rest();
        assert_eq!(state(window, second), ChatState::Working, "it waits for a while");
        app(window).test_clock = Some(now + 200_000);
        wait(window, "what it says instead of an answer", |app| answers(app) == 2);
        let said = chat(window, top).messages.into_iter().rfind(|message| message.from.is_some()).expect("the answer");
        says(&said.text, &["\u{201c}It does three\u{201d}, claude_code, failed", "too little free memory", "2.0 GB have to stay free"]);
        assert_eq!((state(window, second), chat(window, second).task().to_owned()), (ChatState::Failed, "three".to_owned()));
    });
}

#[test]
fn a_chat_that_is_done_hears_what_its_agents_say_once_all_of_them_are_done() {
    alone("subagents::a_chat_that_is_done_hears_what_its_agents_say_once_all_of_them_are_done", &[], |folder| {
        let (mut window, _) = open(folder);
        let window = &mut window;
        let stand_in = StandIn::new("answers", "", true);
        let top = chat_with(window, &stand_in);
        ask(window, top, "one");
        wait(window, "the end of the turn", |app| !app.chat_runs(top) && !app.agentic_is_at_work(top));
        let (good, bad) = (start_agent(window, top, "two").expect("an agent"), start_agent(window, top, "break").expect("an agent"));
        wait(window, "the answer to the chat", |app| app.agentic_state.fleet.chat(top).is_some_and(|chat| chat.messages.iter().filter(|message| message.role == Role::User).count() == 2 && !chat.is_running()));
        assert_eq!((state(window, good), state(window, bad)), (ChatState::Done, ChatState::Failed));
        let said = chat(window, top).messages.into_iter().rfind(|message| message.role == Role::User).expect("the answers");
        assert_eq!(said.from, Some(good));
        says(&said.text, &["Your agents are done.", "\u{201c}It does two\u{201d}, claude_code, is done", "heard two.", "\u{201c}It does break\u{201d}, claude_code, failed", "out of memory"]);
        // It hears each of them once.
        window.comes_to_rest();
        assert_eq!(chat(window, top).messages.iter().filter(|message| message.role == Role::User).count(), 2);

        // The same task once more is for the person alone.
        app(window).agentic_try_again(good);
        let again = app(window).agentic_state.fleet.agents_of(top)[2];
        wait(window, "the end of the other one", |app| !app.agentic_is_at_work(again));
        window.comes_to_rest();
        assert_eq!((chat(window, again).task(), chat(window, again).title.as_str(), state(window, again)), ("two", "It does two", ChatState::Done));
        assert_eq!(chat(window, top).messages.iter().filter(|message| message.role == Role::User).count(), 2);

        // What is deleted comes back as it was, with those that work for it.
        let there = rows(window);
        assert_eq!(there.len(), 4);
        app(window).agentic_delete(&[top]);
        assert!(app(window).shell_open_cards_test().contains(&vec!["Bring Them Back".to_owned()]), "{:?}", app(window).shell_open_cards_test());
        assert!(rows(window).is_empty());
        app(window).dispatch(AppAction::RunCommand("agentic.bring_back".to_owned()));
        assert_eq!(rows(window), there);
        app(window).agentic_delete(&[bad]);
        assert_eq!(rows(window).len(), 3);
    });
}

/// An agent has a program of its own, so it goes on when the one of its chat ends in the middle. Its answer waits for the person, the
/// chat doesn't begin again by itself.
#[test]
fn a_program_that_ends_in_the_middle_takes_no_agent_along() {
    alone("subagents::a_program_that_ends_in_the_middle_takes_no_agent_along", &[], |folder| {
        let (mut window, project) = open(folder);
        let window = &mut window;
        let stand_in = StandIn::new("ends", "", true);
        let top = chat_with(window, &stand_in);
        ask(window, top, "break when told");
        heard(window, top, "heard break");
        let going = start_agent(window, top, "hold").expect("an agent");
        heard(window, going, "heard hold");
        fs::write(project.join("break.txt"), "").expect("written");
        wait(window, "the end of the program", |app| !app.agentic_is_at_work(top));
        assert_eq!([top, going].map(|id| state(window, id)), [ChatState::Failed, ChatState::Working]);
        assert_eq!(app(window).agentic_count()[1], 1, "somebody is still at work for the chat");
        assert_eq!(rows(window).iter().map(|row| row.0).collect::<Vec<_>>(), [0, 1]);

        // The other one ends in the same way, and nobody is told anything.
        app(window).agentic_state.fleet.selected = Some(going);
        app(window).chat_stops();
        wait(window, "the end of the agent", |app| !app.agentic_is_at_work(going));
        let falls = start_agent(window, top, "break when told").expect("a chat that failed can still have agents");
        wait(window, "the end of the other agent", |app| !app.agentic_is_at_work(falls));
        window.comes_to_rest();
        assert_eq!([top, going, falls].map(|id| state(window, id)), [ChatState::Failed, ChatState::Stopped, ChatState::Failed]);
        assert_eq!(chat(window, top).messages.iter().filter(|message| message.role == Role::User).count(), 1);
        // The chat works again as soon as the person says something.
        fs::remove_file(project.join("break.txt")).expect("removed");
        ask(window, top, "one");
        wait(window, "the answer", |app| app.agentic_state.fleet.chat(top).is_some_and(|chat| chat.state == ChatState::Done));
    });
}

#[test]
fn a_chat_starts_agents_with_the_tool_and_reads_what_they_say() {
    alone("subagents::a_chat_starts_agents_with_the_tool_and_reads_what_they_say", &[], |folder| {
        let (mut window, project) = open(folder);
        let window = &mut window;
        let stand_in = StandIn::new("tool", "", true);
        chat_with(window, &stand_in);
        let agent = Agent::new(window, &project, PermissionMode::Auto);
        let all = agent.call(window, "agents", json!({ "tasks": [{ "task": "one", "name": "First" }, { "task": "two", "name": "Second" }] }));
        says(&all, &["\u{201c}First\u{201d}, claude_code, is done", "heard one.", "\u{201c}Second\u{201d}", "heard two."]);
        let ids = app(window).agentic_state.fleet.agents_of(agent.chat);
        assert_eq!(ids.len(), 2);
        // The end of a call is shown in the frame after its answer.
        let shows = |window: &mut Window, row: &str| wait(window, row, |app| app.agentic_state.fleet.chat(agent.chat).and_then(|chat| chat.messages.iter().rev().find_map(|message| message.step.as_ref())).is_some_and(|step| step.says == row));
        shows(window, "Started 2 agents");

        let going = agent.call(window, "agents", json!({ "tasks": [{ "task": "hold" }], "wait": false }));
        says(&going, &["is at work", "do wait"]);
        let last = app(window).agentic_state.fleet.agents_of(agent.chat)[2];
        heard(window, last, "heard hold");
        says(&agent.call(window, "agents", json!({ "do": "stop", "agents": [last] })), &["was stopped"]);
        shows(window, "Stopped an agent");
        says(&agent.call(window, "agents", json!({ "do": "send", "agents": [ids[0]], "message": "three" })), &["heard three."]);
        let all = agent.call(window, "agents", json!({ "do": "read" }));
        says(&all, &["heard three.", "heard two."]);
        for (wrong, why) in [(json!({ "tasks": [] }), "Give tasks"), (json!({ "do": "read", "agents": [agent.chat] }), "There is no agent"), (json!({ "tasks": [{ "task": "one", "program": "emacs" }] }), "Hex knows"), (json!({ "do": "send", "message": "x" }), "To which one?")] {
            let answer = agent.asks(window, "agents", wrong, |_| {});
            assert!(answer.failed && answer.said().contains(why), "{}", answer.said());
        }
    });
}

/// A service reads the beginning of a conversation only once if the next one begins with the same letters. Several agents
/// cost little only for that reason, so nothing of a single one may stand before its task.
#[test]
fn agents_of_one_chat_begin_with_the_same_letters() {
    alone("subagents::agents_of_one_chat_begin_with_the_same_letters", &[], |folder| {
        let (mut window, project) = open(folder);
        let window = &mut window;
        let stand_in = StandIn::new("alike", "", true);
        let top = chat_with(window, &stand_in);
        let ids = ["one", "two"].map(|task| start_agent(window, top, task).expect("an agent"));
        for (id, task) in ids.into_iter().zip(["one", "two"]) {
            heard(window, id, &format!("heard {task}."));
        }
        assert!(chat(window, ids[0]).title != chat(window, ids[1]).title);
        let hello = ids.map(|id| {
            let access = app(window).agent_tools_access(id, PermissionMode::Auto).expect("a way to the tools");
            horizon_agent::link::hello(&access.address, &access.ticket, &project).expect("an answer")
        });
        assert!(hello[0].open && hello[0].tools.len() > 20 && !hello[0].about.is_empty(), "{:?}", hello[0]);
        assert_eq!(hello[0], hello[1], "the same tools in the same order, and the same words about the project");
    });
}

/// A program needs a moment until it has stopped, and whoever writes in it doesn't have to do that twice.
#[test]
fn what_is_written_while_it_stops_is_heard_after_that() {
    alone("subagents::what_is_written_while_it_stops_is_heard_after_that", &[], |folder| {
        let (mut window, _) = open(folder);
        let window = &mut window;
        let stand_in = StandIn::new("stops", "", true);
        let id = chat_with(window, &stand_in);
        ask(window, id, "hold");
        heard(window, id, "heard hold");
        app(window).agentic_state.fleet.chat_mut(id).expect("the chat").queued.push("for later".to_owned());
        app(window).chat_stops();
        app(window).agentic_ask("one".to_owned());
        app(window).agentic_ask("two".to_owned());
        assert_eq!(chat(window, id).queued, ["one", "two", "for later"]);
        heard(window, id, "heard one");
        heard(window, id, "heard two");
        // What was meant for the time after a good end comes after that one.
        heard(window, id, "heard for later");
        let said: Vec<String> = chat(window, id).messages.into_iter().filter(|message| message.role == Role::User).map(|message| message.text).collect();
        assert_eq!((said, chat(window, id).queued.len()), (["hold", "one", "two", "for later"].map(str::to_owned).to_vec(), 0));
    });
}

/// Two chats change one file, each with a command that says nothing about it. What they did stands side by side, nobody can know for
/// certain whose is whose, and so the person is asked with the whole path before anything is taken back.
#[test]
fn two_chats_that_write_one_file_lose_nothing_of_each_other() {
    alone("subagents::two_chats_that_write_one_file_lose_nothing_of_each_other", &[], |folder| {
        let (mut window, project) = open(folder);
        let window = &mut window;
        let file = project.join("both.txt");
        let lines: String = (1..=12).map(|line| format!("line {line}\n")).collect();
        fs::write(&file, &lines).expect("written");
        let there = || fs::read_to_string(&file).expect("the file").replace("\r\n", "\n");
        let stand_in = StandIn::new("both", "", true);
        let one = chat_with(window, &stand_in);
        let two = app(window).agentic_state.fleet.new_chat(KIND, 0);
        ask(window, two, "hello");
        wait(window, "the first turn of the second", |app| !app.agentic_is_at_work(two));

        ask(window, one, "put first and go on");
        heard(window, one, "heard put first");
        wait(window, "the first line", |_| there().starts_with("first\n"));
        ask(window, two, "put last");
        wait(window, "the end of the second", |app| !app.agentic_is_at_work(two));
        assert_eq!(there(), format!("first\n{lines}last\n"));
        app(window).chat_in_front(one);
        app(window).chat_stops();
        wait(window, "the end of the first", |app| !app.agentic_is_at_work(one));
        let marks = |window: &mut Window, id: u64| chat(window, id).changes.iter().map(|change| (change.path.clone(), change.others.clone())).collect::<Vec<_>>();
        assert_eq!((marks(window, one), marks(window, two)), (vec![("both.txt".to_owned(), vec![two])], vec![("both.txt".to_owned(), vec![one])]));

        app(window).chat_in_front(two);
        let says = app(window).agentic_unsure_test();
        assert!(says.len() == 1 && says[0].0 == "both.txt" && says[0].1.starts_with("A command wrote this while \u{201c}put first and go on\u{201d} was at work too"), "{says:?}");
        app(window).chat_rejects_all();
        // A card comes with the next frame.
        window.comes_to_rest();
        let whole = file.display().to_string();
        let card = app(window).shell_cards().into_iter().find(|card| card.contains(&whole)).unwrap_or_else(|| panic!("no card names {whole}"));
        assert_eq!(app(window).shell_open_cards_test().last(), Some(&vec!["Leave It".to_owned(), "Take It Back".to_owned()]), "{card}");
        assert!(there().ends_with("last\n"), "nothing is taken back before the answer");
        app(window).dispatch(AppAction::RunCommand("agentic.leave_it".to_owned()));
        window.comes_to_rest();
        assert!(there().ends_with("last\n") && marks(window, two).len() == 1);

        app(window).chat_rejects_all();
        app(window).dispatch(AppAction::RunCommand("agentic.take_it_back".to_owned()));
        window.comes_to_rest();
        assert_eq!(there(), format!("first\n{lines}"), "what the other one wrote stays");
        assert!(marks(window, two).is_empty());
    });
}

/// The same with changes that the programs tell of. There it is known whose each is, so nobody is asked.
#[test]
fn a_change_that_was_told_belongs_to_the_one_that_told_it() {
    alone("subagents::a_change_that_was_told_belongs_to_the_one_that_told_it", &[], |folder| {
        let (mut window, project) = open(folder);
        let window = &mut window;
        let file = project.join("both.txt");
        let lines: String = (1..=12).map(|line| format!("line {line}\n")).collect();
        fs::write(&file, &lines).expect("written");
        let there = || fs::read_to_string(&file).expect("the file").replace("\r\n", "\n");
        let stand_in = StandIn::new("told", "", true);
        let one = chat_with(window, &stand_in);
        ask(window, one, "put first openly and go on");
        wait(window, "the first line", |_| there().starts_with("first\n"));
        heard(window, one, "heard put first");
        let agent = start_agent(window, one, "put last openly").expect("an agent");
        wait(window, "the end of the agent", |app| !app.agentic_is_at_work(agent));
        app(window).chat_stops();
        wait(window, "the end of the chat", |app| !app.agentic_is_at_work(one));
        assert_eq!(there(), format!("first\n{lines}last\n"));

        // The agent shows only its own, the chat both.
        app(window).chat_in_front(agent);
        app(window).chat_rejects_all();
        window.comes_to_rest();
        assert_eq!(there(), format!("first\n{lines}"));
        app(window).chat_in_front(one);
        app(window).chat_rejects_all();
        window.comes_to_rest();
        assert_eq!(there(), lines);
    });
}

/// A turn whose agents did all the work can be taken back like every other one.
#[test]
fn a_turn_in_which_only_its_agents_changed_files_can_be_taken_back() {
    alone("subagents::a_turn_in_which_only_its_agents_changed_files_can_be_taken_back", &[], |folder| {
        let (mut window, project) = open(folder);
        let window = &mut window;
        let file = project.join("both.txt");
        let lines: String = (1..=12).map(|line| format!("line {line}\n")).collect();
        fs::write(&file, &lines).expect("written");
        let there = || fs::read_to_string(&file).expect("the file").replace("\r\n", "\n");
        let stand_in = StandIn::new("only", "", true);
        let one = chat_with(window, &stand_in);
        ask(window, one, "hold");
        heard(window, one, "heard hold");
        let agent = start_agent(window, one, "put last openly").expect("an agent");
        wait(window, "the end of the agent", |app| !app.agentic_is_at_work(agent));
        app(window).chat_stops();
        wait(window, "the end of the chat", |app| !app.agentic_is_at_work(one));
        app(window).chat_in_front(one);
        assert_eq!((there(), app(window).agentic_turns_back_test()), (format!("{lines}last\n"), vec![(1, 0, 1)]));
        // The next turn isn't mixed up with that one, also after a restart.
        app(window).agentic_forget_numbers_test();
        ask(window, one, "put first openly");
        wait(window, "the end of the second turn", |app| !app.agentic_is_at_work(one));
        assert_eq!((there(), app(window).agentic_turns_back_test()), (format!("first\n{lines}last\n"), vec![(2, 1, 0), (1, 0, 1)]));
        app(window).agentic_undo_test(1);
        wait(window, "the undo", |_| !there().contains("last"));
        assert_eq!((there(), app(window).agentic_turns_back_test()), (format!("first\n{lines}"), vec![(2, 1, 0)]));
    });
}

/// After Hex was closed each agent stands below its chat again, and nobody goes on where nobody has asked.
#[test]
fn a_restart_keeps_each_agent_below_its_chat_and_nobody_goes_on() {
    alone("subagents::a_restart_keeps_each_agent_below_its_chat_and_nobody_goes_on", &[], |folder| {
        let stand_in = StandIn::new("restart", "", true);
        let (mut window, _) = open(folder);
        let top = chat_with(&mut window, &stand_in);
        ask(&mut window, top, "hold");
        heard(&mut window, top, "heard hold");
        let first = start_agent(&mut window, top, "hold").expect("an agent");
        let below = start_agent(&mut window, first, "hold").expect("an agent of an agent");
        let done = start_agent(&mut window, top, "one").expect("another agent");
        for id in [first, below] {
            heard(&mut window, id, "heard hold");
        }
        wait(&mut window, "the end of one", |app| !app.agentic_is_at_work(done));
        let tree = |window: &mut Window| rows(window).into_iter().map(|(depth, name, _)| (depth, name)).collect::<Vec<_>>();
        let before = tree(&mut window);
        assert_eq!(before.iter().map(|row| row.0).collect::<Vec<_>>(), [0, 1, 2, 1]);
        end(window);

        let (mut window, _) = open(folder);
        let window = &mut window;
        app(window).agentic_state.looked = true;
        wait(window, "the chats", |app| !app.agentic_state.fleet.chats.is_empty());
        assert_eq!(tree(window), before);
        assert_eq!([top, first, below, done].map(|id| state(window, id)), [ChatState::Stopped, ChatState::Stopped, ChatState::Stopped, ChatState::Done]);
        assert_eq!((chat(window, first).task(), chat(window, done).answer()), ("hold", Some("heard one.")));
        let messages = |window: &mut Window| [top, first, below, done].map(|id| chat(window, id).messages.len());
        let there = messages(window);
        window.comes_to_rest();
        assert_eq!((messages(window), app(window).agentic_state.fleet.chats.iter().any(Chat::is_running)), (there, false));
    });
}

/// Whoever wants to change what another agent has changed since it looked hears that first, once.
#[test]
fn an_agent_hears_that_another_one_changed_its_file() {
    alone("subagents::an_agent_hears_that_another_one_changed_its_file", &[], |folder| {
        let (mut window, project) = open(folder);
        let window = &mut window;
        let one = Agent::new(window, &project, PermissionMode::AcceptEdits);
        let two = Agent::new(window, &project, PermissionMode::AcceptEdits);
        app(window).agentic_state.fleet.chat_mut(two.chat).expect("the chat").title = "The other one".to_owned();
        let script = "scripts/Game.hor";
        says(&one.call(window, "read_file", json!({ "path": script })), &["=> 0"]);
        two.call(window, "edit_file", json!({ "path": script, "edits": [{ "old": "=> 0", "new": "=> 1" }] }));
        let edit = json!({ "path": script, "edits": [{ "old": "namespace Runner.Game;", "new": "namespace Runner.Game;\n// mine" }] });
        let answer = one.asks(window, "edit_file", edit.clone(), |_| {});
        assert!(answer.failed);
        says(&answer.said(), &["\u{201c}The other one\u{201d} changed scripts/Game.hor in the meantime.", "in line 3", "func main(): int => 1", "Nothing was changed."]);
        assert!(!fs::read_to_string(project.join(script)).expect("the script").contains("mine"));
        one.call(window, "edit_file", edit);
        let text = fs::read_to_string(project.join(script)).expect("the script");
        assert!(text.contains("// mine") && text.contains("=> 1"), "{text}");
        // Its own changes are no news.
        one.call(window, "edit_file", json!({ "path": script, "edits": [{ "old": "// mine", "new": "// ours" }] }));
    });
}
